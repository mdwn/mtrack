// Copyright (C) 2026 Michael Wilson <mike@mdwn.dev>
//
// This program is free software: you can redistribute it and/or modify it under
// the terms of the GNU General Public License as published by the Free Software
// Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
// FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License along with
// this program. If not, see <https://www.gnu.org/licenses/>.
//

//! Reading an untrusted zip archive (a GDTF, an MVR) held in memory, under
//! hard caps: a bounded archive size and entry count, and a bounded
//! decompressed size per entry, read through a limit so an entry lying
//! about its size cannot decompress past it either. Nothing is extracted
//! by the archive's own names. The GDTF and MVR layers set their caps and
//! wrap the messages in their own error types.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

use zip::ZipArchive;

/// An archive opened from memory.
pub(crate) type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;

/// Opens `bytes` as a `kind` ("GDTF", "MVR") archive, refusing one larger
/// than `max_bytes` or with more than `max_entries` entries.
pub(crate) fn open<'a>(
    bytes: &'a [u8],
    kind: &str,
    max_bytes: usize,
    max_entries: usize,
) -> Result<Archive<'a>, String> {
    if bytes.len() > max_bytes {
        return Err(format!(
            "archive is {} bytes; refusing more than {max_bytes}",
            bytes.len()
        ));
    }
    let archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| format!("not a readable {kind} archive: {e}"))?;
    if archive.len() > max_entries {
        return Err(format!(
            "archive has {} entries; refusing more than {max_entries}",
            archive.len()
        ));
    }
    Ok(archive)
}

/// Every entry name the archive can decode. zip reports a name it cannot
/// decode as an error per entry; such an entry cannot be looked up by name
/// either, so it is left out rather than failing the whole listing.
pub(crate) fn entry_names(archive: &Archive) -> Vec<String> {
    archive
        .file_names()
        .filter_map(Result::ok)
        .map(|name| name.into_owned())
        .collect()
}

/// Reads the entry called `name` under `cap` bytes.
pub(crate) fn read_capped(archive: &mut Archive, name: &str, cap: u64) -> Result<Vec<u8>, String> {
    let index = archive
        .index_for_name(name)
        .ok_or_else(|| format!("archive has no {name}"))?;
    read_capped_at(archive, index, name, cap)
}

/// Reads an entry by a name taken from [`entry_names`]. A name the archive
/// lists but cannot look up (a non-ASCII name stored without the UTF-8
/// flag decodes one way in the listing and another in the lookup) is found
/// by scanning for the one entry with the same ASCII skeleton.
pub(crate) fn read_listed(archive: &mut Archive, name: &str, cap: u64) -> Result<Vec<u8>, String> {
    if let Some(index) = archive.index_for_name(name) {
        return read_capped_at(archive, index, name, cap);
    }
    let wanted = ascii_skeleton(name);
    let mut matching = (0..archive.len()).filter(|&i| {
        archive
            .by_index_raw(i)
            .ok()
            .and_then(|e| e.name().ok().map(|n| ascii_skeleton(&n) == wanted))
            .unwrap_or(false)
    });
    match (matching.next(), matching.next()) {
        (Some(index), None) => read_capped_at(archive, index, name, cap),
        (Some(_), Some(_)) => Err(format!("{name} matches more than one archive entry")),
        _ => Err(format!("archive has no {name}")),
    }
}

fn read_capped_at(
    archive: &mut Archive,
    index: usize,
    name: &str,
    cap: u64,
) -> Result<Vec<u8>, String> {
    let mut entry = archive
        .by_index(index)
        .map_err(|e| format!("archive entry {name}: {e}"))?;
    if entry.size() > cap {
        return Err(format!(
            "{name} claims {} bytes; refusing more than {cap}",
            entry.size()
        ));
    }
    let mut content = Vec::new();
    entry
        .by_ref()
        .take(cap + 1)
        .read_to_end(&mut content)
        .map_err(|e| format!("failed to read {name}: {e}"))?;
    if content.len() as u64 > cap {
        return Err(format!("{name} decompressed past the {cap}-byte cap"));
    }
    Ok(content)
}

/// An XML entry's bytes as text: UTF-8, with the BOM some tools write
/// stripped rather than left to poison the first tag name.
pub(crate) fn xml_text(content: Vec<u8>, name: &str) -> Result<String, String> {
    let content = match content.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        Some(rest) => rest.to_vec(),
        None => content,
    };
    String::from_utf8(content).map_err(|_| format!("{name} is not valid UTF-8"))
}

/// A name reduced to its lowercase ASCII letters and digits — what two
/// spellings of one non-ASCII name agree on.
pub(crate) fn ascii_skeleton(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// What a file name a document refers to is among an archive's entries.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Resolved<'a> {
    Found(&'a str),
    Ambiguous,
    Missing,
}

/// An archive's entry names, indexed for resolving the file names a
/// document refers to: as written, then case-folded, then by ASCII
/// skeleton. An archive that stores UTF-8 names without the UTF-8 flag
/// reads back as cp437 ("B├╝hnenpodest"), and the document spells it
/// "Bühnenpodest". Two entries with the skeleton are an ambiguity, not a
/// coin to flip. Built once, so a scene that refers to a name a million
/// times does not scan the archive a million times.
pub(crate) struct EntryIndex<'a> {
    exact: HashSet<&'a str>,
    /// Lowercased name → the first entry, in the order given, with it.
    folded: HashMap<String, &'a str>,
    /// Skeleton → the one entry with it, or `None` when several have it.
    skeleton: HashMap<String, Option<&'a str>>,
}

impl<'a> EntryIndex<'a> {
    pub(crate) fn new(entries: &'a [String]) -> EntryIndex<'a> {
        let mut index = EntryIndex {
            exact: HashSet::new(),
            folded: HashMap::new(),
            skeleton: HashMap::new(),
        };
        for entry in entries {
            index.exact.insert(entry);
            index
                .folded
                .entry(entry.to_ascii_lowercase())
                .or_insert(entry);
            index
                .skeleton
                .entry(ascii_skeleton(entry))
                .and_modify(|one| *one = None)
                .or_insert(Some(entry));
        }
        index
    }

    pub(crate) fn resolve(&self, file: &str) -> Resolved<'a> {
        if let Some(exact) = self.exact.get(file) {
            return Resolved::Found(exact);
        }
        if let Some(folded) = self.folded.get(&file.to_ascii_lowercase()) {
            return Resolved::Found(folded);
        }
        match self.skeleton.get(&ascii_skeleton(file)) {
            Some(Some(one)) => Resolved::Found(one),
            Some(None) => Resolved::Ambiguous,
            None => Resolved::Missing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::gdtf::build_zip;

    #[test]
    fn skeleton_keeps_ascii_letters_and_digits() {
        assert_eq!(ascii_skeleton("Bühnenpodest_1.glb"), "bhnenpodest1glb");
    }

    #[test]
    fn entries_resolve_exact_then_folded_then_by_skeleton() {
        let entries: Vec<String> = ["a/Truss.glb", "B├╝hnenpodest.glb", "x1.glb", "x_1.glb"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let index = EntryIndex::new(&entries);
        assert_eq!(index.resolve("a/Truss.glb"), Resolved::Found("a/Truss.glb"));
        assert_eq!(index.resolve("A/TRUSS.GLB"), Resolved::Found("a/Truss.glb"));
        assert_eq!(
            index.resolve("Bühnenpodest.glb"),
            Resolved::Found("B├╝hnenpodest.glb")
        );
        assert_eq!(index.resolve("x-1.glb"), Resolved::Ambiguous);
        assert_eq!(index.resolve("nope.glb"), Resolved::Missing);
    }

    #[test]
    fn an_entry_past_its_cap_is_refused() {
        let bytes = build_zip(&[("big.bin", vec![0u8; 1000].as_slice())]);
        let mut archive = open(&bytes, "test", usize::MAX, 10).unwrap();
        let err = read_capped(&mut archive, "big.bin", 999).unwrap_err();
        assert!(err.contains("refusing more than 999"), "{err}");
        assert_eq!(
            read_capped(&mut archive, "big.bin", 1000).unwrap().len(),
            1000
        );
    }

    #[test]
    fn archive_size_and_entry_caps_refuse() {
        let bytes = build_zip(&[("a", b"1".as_slice()), ("b", b"2".as_slice())]);
        let err = open(&bytes, "test", bytes.len() - 1, 10).unwrap_err();
        assert!(err.contains("refusing more than"), "{err}");
        let err = open(&bytes, "test", usize::MAX, 1).unwrap_err();
        assert!(err.contains("2 entries"), "{err}");
    }

    #[test]
    fn xml_text_strips_a_bom_and_refuses_non_utf8() {
        assert_eq!(xml_text(b"\xEF\xBB\xBF<a/>".to_vec(), "x").unwrap(), "<a/>");
        assert!(
            xml_text(vec![0xFF, 0xFE], "x.xml")
                .unwrap_err()
                .contains("x.xml is not valid UTF-8")
        );
    }
}
