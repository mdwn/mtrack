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

//! Hardened access to an MVR archive's contents.
//!
//! Three things are read: `GeneralSceneDescription.xml`; embedded `.gdtf`
//! archives, each of which then goes through the GDTF layer's own caps, and
//! all of which together are held to a budget; and the scenery's glTF
//! meshes. Nothing is extracted by the archive's own names. MVR archives
//! run larger than GDTF (several embedded fixtures plus scene assets), so
//! the whole-archive cap is wider.

use super::MvrError;
use crate::lighting::capped_zip::{self, entry_names};
use crate::lighting::gdtf;

/// The largest whole archive accepted. Real venue files run tens to a few
/// hundred MB depending on embedded models.
pub const MAX_ARCHIVE_BYTES: usize = 512 * 1024 * 1024;

/// The most entries a plausible MVR holds.
const MAX_ARCHIVE_ENTRIES: usize = 8192;

/// The largest decompressed scene description accepted.
const MAX_SCENE_BYTES: u64 = 64 * 1024 * 1024;

/// The largest embedded GDTF accepted: the GDTF layer's own whole-archive
/// cap, applied here before the bytes are handed to it.
const MAX_EMBEDDED_GDTF_BYTES: u64 = gdtf::MAX_ARCHIVE_BYTES as u64;

/// The most bytes of embedded GDTFs read out of one archive. An honest MVR
/// stores its GDTFs (zips themselves) close to uncompressed, so together
/// they fit in the archive's own cap; more than that is decompression
/// abuse, however small each entry is.
const MAX_EMBEDDED_GDTF_BYTES_TOTAL: u64 = MAX_ARCHIVE_BYTES as u64;

/// The largest embedded mesh read out — scenery glTF runs KB to a few MB.
const MAX_MESH_BYTES: u64 = 64 * 1024 * 1024;

/// An MVR archive opened once, for reading several entries out of it.
/// Each read opens nothing again, so a scene that references many meshes
/// parses the central directory once.
pub struct MvrArchive<'a> {
    zip: capped_zip::Archive<'a>,
    entries: Vec<String>,
    /// Bytes of embedded GDTFs read so far, against `gdtf_budget`.
    gdtf_read: u64,
    gdtf_budget: u64,
}

impl<'a> MvrArchive<'a> {
    /// Opens an MVR held in memory, under the archive caps.
    pub fn open(bytes: &'a [u8]) -> Result<MvrArchive<'a>, MvrError> {
        let zip = capped_zip::open(bytes, "MVR", MAX_ARCHIVE_BYTES, MAX_ARCHIVE_ENTRIES)
            .map_err(MvrError::new)?;
        let mut entries = entry_names(&zip);
        entries.sort();
        Ok(MvrArchive {
            zip,
            entries,
            gdtf_read: 0,
            gdtf_budget: MAX_EMBEDDED_GDTF_BYTES_TOTAL,
        })
    }

    /// Every entry name in the archive, sorted.
    pub fn entries(&self) -> &[String] {
        &self.entries
    }

    /// Reads `GeneralSceneDescription.xml`.
    pub fn scene_xml(&mut self) -> Result<String, MvrError> {
        let name = "GeneralSceneDescription.xml";
        let content = capped_zip::read_capped(&mut self.zip, name, MAX_SCENE_BYTES)
            .map_err(|e| MvrError::new(format!("{e}; is this an MVR file?")))?;
        capped_zip::xml_text(content, name).map_err(MvrError::new)
    }

    /// Reads one embedded mesh by a name from [`Self::entries`], under the
    /// mesh cap.
    pub fn read_mesh(&mut self, name: &str) -> Result<Vec<u8>, MvrError> {
        capped_zip::read_listed(&mut self.zip, name, MAX_MESH_BYTES).map_err(MvrError::new)
    }

    /// Reads one embedded GDTF archive by entry name, under the per-entry
    /// cap and the budget for all of them together. The returned bytes go
    /// through the GDTF layer, which applies its own caps again.
    pub fn read_gdtf(&mut self, name: &str) -> Result<Vec<u8>, MvrError> {
        let content = capped_zip::read_capped(&mut self.zip, name, MAX_EMBEDDED_GDTF_BYTES)
            .map_err(MvrError::new)?;
        self.gdtf_read += content.len() as u64;
        if self.gdtf_read > self.gdtf_budget {
            return Err(MvrError::new(format!(
                "the embedded GDTFs come to more than {} bytes together",
                self.gdtf_budget
            )));
        }
        Ok(content)
    }

    /// The embedded `.gdtf` entry names, sorted.
    pub fn gdtf_entries(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter(|name| name.to_ascii_lowercase().ends_with(".gdtf"))
            .cloned()
            .collect()
    }
}

/// Reads `GeneralSceneDescription.xml` out of an MVR archive held in memory.
pub fn read_scene_xml(bytes: &[u8]) -> Result<String, MvrError> {
    MvrArchive::open(bytes)?.scene_xml()
}

/// Every entry name in the archive, sorted.
pub fn list_entries(bytes: &[u8]) -> Result<Vec<String>, MvrError> {
    Ok(MvrArchive::open(bytes)?.entries)
}

/// Lists the embedded `.gdtf` entry names, sorted.
pub fn list_gdtf_entries(bytes: &[u8]) -> Result<Vec<String>, MvrError> {
    Ok(MvrArchive::open(bytes)?.gdtf_entries())
}

/// Reads one embedded GDTF archive by entry name.
pub fn read_gdtf_entry(bytes: &[u8], name: &str) -> Result<Vec<u8>, MvrError> {
    MvrArchive::open(bytes)?.read_gdtf(name)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn reads_scene_and_lists_gdtfs() {
        let bytes = crate::lighting::gdtf::build_zip(&[
            (
                "GeneralSceneDescription.xml",
                b"<GeneralSceneDescription/>".as_slice(),
            ),
            ("fixtures/PB15.gdtf", b"gdtf bytes".as_slice()),
            ("fixtures/Mover.GDTF", b"more".as_slice()),
            ("scenery/truss.3ds", b"not a fixture".as_slice()),
        ]);
        assert_eq!(
            read_scene_xml(&bytes).unwrap(),
            "<GeneralSceneDescription/>"
        );
        assert_eq!(
            list_gdtf_entries(&bytes).unwrap(),
            vec![
                "fixtures/Mover.GDTF".to_string(),
                "fixtures/PB15.gdtf".to_string()
            ]
        );
        assert_eq!(
            read_gdtf_entry(&bytes, "fixtures/PB15.gdtf").unwrap(),
            b"gdtf bytes"
        );
    }

    #[test]
    fn embedded_gdtfs_stop_at_a_budget_for_all_of_them() {
        let bytes = crate::lighting::gdtf::build_zip(&[
            ("a.gdtf", [0u8; 600].as_slice()),
            ("b.gdtf", [0u8; 600].as_slice()),
        ]);
        let mut archive = MvrArchive::open(&bytes).unwrap();
        archive.gdtf_budget = 1000;
        assert_eq!(archive.read_gdtf("a.gdtf").unwrap().len(), 600);
        let err = archive.read_gdtf("b.gdtf").unwrap_err().to_string();
        assert!(err.contains("more than 1000 bytes together"), "{err}");
        assert_eq!(
            MAX_EMBEDDED_GDTF_BYTES,
            crate::lighting::gdtf::MAX_ARCHIVE_BYTES as u64,
            "an embedded GDTF is held to the GDTF layer's own cap"
        );
    }

    #[test]
    fn a_zip_without_a_scene_is_a_clear_error() {
        let bytes = crate::lighting::gdtf::build_zip(&[("x.txt", b"hi".as_slice())]);
        let err = read_scene_xml(&bytes).unwrap_err().to_string();
        assert!(err.contains("is this an MVR file?"), "{err}");
    }

    #[test]
    fn garbage_is_not_an_archive() {
        let err = read_scene_xml(b"junk").unwrap_err().to_string();
        assert!(err.contains("not a readable MVR archive"), "{err}");
    }

    #[test]
    fn missing_gdtf_entry_is_a_clear_error() {
        let bytes = crate::lighting::gdtf::build_zip(&[(
            "GeneralSceneDescription.xml",
            b"<x/>".as_slice(),
        )]);
        let err = read_gdtf_entry(&bytes, "nope.gdtf")
            .unwrap_err()
            .to_string();
        assert!(err.contains("no nope.gdtf"), "{err}");
    }
}
