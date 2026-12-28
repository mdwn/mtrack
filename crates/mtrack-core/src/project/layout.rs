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
//! The static layout, format 1: a published show as plain files that any web
//! server, folder, copy tool or USB stick can hold, and any rig can pull.
//!
//! ```text
//! <root>/project.json          the current version: Published
//! <root>/manifests/<n>.json    version n's files: VersionManifest
//! <root>/blobs/<sha256>        one file's bytes, named by their hash
//! ```
//!
//! A reader asks for nothing but those three kinds of file, and never lists
//! a directory. A writer never rewrites a blob, and writes in the order
//! blobs, manifest, `project.json`, so a reader that sees a `project.json`
//! finds everything it names (unless a copy tool broke that order, which a
//! reader meets as a missing file and waits out). The user docs
//! (`docs/src/deployment/publishing.md`) describe the same, for someone
//! writing a publisher or a reader in another language; the rules are kept
//! here once.

use std::collections::BTreeMap;
use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{FileEntry, Manifest, ManifestProblem, PathProblem, hex, valid_path};
use crate::steady::SteadyWrites;

/// The format this code reads and writes.
pub const FORMAT: u64 = 1;

/// The current version's file, at the root.
pub const PROJECT_FILE: &str = "project.json";

/// The directory of the manifests, and of the blobs.
pub const MANIFESTS: &str = "manifests";
pub const BLOBS: &str = "blobs";

/// Where version `version`'s manifest is put, from the root. A reader goes
/// where `project.json`'s `manifest` says, which need not be here.
pub fn manifest_path(version: u64) -> String {
    format!("{MANIFESTS}/{version}.json")
}

/// Where the file with this hash is, from the root.
pub fn blob_path(sha256: &str) -> String {
    format!("{BLOBS}/{sha256}")
}

/// `project.json`. Keys it does not know are passed over, so a later
/// format-1 writer may add some.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Published {
    pub format: u64,
    /// The show's name, for display only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Counted from 1; each published version's is greater than the last.
    pub version: u64,
    /// Its manifest's path, from the root.
    pub manifest: String,
    /// When it was published (RFC 3339), and by whom: for display only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

/// `manifests/<n>.json`: one version's files, by path, as [`Manifest`] has
/// them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionManifest {
    pub format: u64,
    pub version: u64,
    pub files: BTreeMap<String, FileEntry>,
}

impl VersionManifest {
    pub fn manifest(&self) -> Manifest {
        Manifest {
            files: self.files.clone(),
        }
    }
}

/// Why a file of the layout cannot be read as format 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutProblem {
    /// Not JSON, or not of the shape format 1 gives it.
    Unreadable(String),
    /// A `format` other than 1, or none.
    Format(String),
    /// A version of 0.
    Version,
    /// A `manifest` path that is not one under the root.
    ManifestPath(String, PathProblem),
    /// A manifest's file list breaks a rule ([`Manifest::validate`]).
    Files(ManifestProblem),
    /// A manifest of another version than `project.json` names.
    OtherVersion { named: u64, found: u64 },
}

impl fmt::Display for LayoutProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LayoutProblem::Unreadable(e) => write!(f, "it does not read: {e}"),
            LayoutProblem::Format(format) => write!(
                f,
                "it is of format {format}, and this mtrack reads format {FORMAT}"
            ),
            LayoutProblem::Version => f.write_str("its version is 0, and versions start at 1"),
            LayoutProblem::ManifestPath(path, problem) => {
                write!(f, "its manifest, {path:?}, {problem}")
            }
            LayoutProblem::Files(problem) => write!(f, "it names a file wrongly: {problem}"),
            LayoutProblem::OtherVersion { named, found } => write!(
                f,
                "project.json names v{named}, and its manifest is of v{found}"
            ),
        }
    }
}

impl std::error::Error for LayoutProblem {}

/// The `format` of a JSON document, checked before anything else in it is:
/// a later format may change every other key.
fn check_format(value: &serde_json::Value) -> Result<(), LayoutProblem> {
    match value.get("format") {
        Some(format) if format.as_u64() == Some(FORMAT) => Ok(()),
        Some(format) => Err(LayoutProblem::Format(format.to_string())),
        None => Err(LayoutProblem::Format("none".to_string())),
    }
}

fn parse<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, LayoutProblem> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| LayoutProblem::Unreadable(e.to_string()))?;
    check_format(&value)?;
    serde_json::from_value(value).map_err(|e| LayoutProblem::Unreadable(e.to_string()))
}

impl Published {
    /// Reads `project.json`, with every rule of format 1 checked.
    pub fn read(bytes: &[u8]) -> Result<Published, LayoutProblem> {
        let published: Published = parse(bytes)?;
        if published.version == 0 {
            return Err(LayoutProblem::Version);
        }
        valid_path(&published.manifest)
            .map_err(|p| LayoutProblem::ManifestPath(published.manifest.clone(), p))?;
        Ok(published)
    }
}

impl VersionManifest {
    /// Reads the manifest `published` names, with every rule of format 1
    /// checked, its paths and hashes among them: a manifest that breaks one
    /// is refused whole.
    pub fn read(bytes: &[u8], published: &Published) -> Result<VersionManifest, LayoutProblem> {
        let manifest: VersionManifest = parse(bytes)?;
        if manifest.version != published.version {
            return Err(LayoutProblem::OtherVersion {
                named: published.version,
                found: manifest.version,
            });
        }
        manifest
            .manifest()
            .validate()
            .map_err(LayoutProblem::Files)?;
        Ok(manifest)
    }
}

/// What [`publish`] is asked to do.
#[derive(Clone, Debug, Default)]
pub struct PublishOptions {
    /// The version to publish as; else one more than the root's current one,
    /// or 1.
    pub version: Option<u64>,
    /// Remove the blobs none of the newest this many manifests names, and
    /// those manifests' elders. None removes nothing.
    pub prune_keep: Option<usize>,
    /// `project.json`'s `published` and `by`. Its `name` is kept from the
    /// one there, if any.
    pub published: Option<String>,
    pub by: Option<String>,
}

/// What [`publish`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PublishOutcome {
    /// The version the root's `project.json` names after it.
    pub version: u64,
    /// Whether that version was written now, rather than found there.
    pub published: bool,
    /// The blobs written, and their bytes.
    pub blobs_written: usize,
    pub bytes_written: u64,
    /// What pruning removed.
    pub blobs_removed: usize,
    pub manifests_removed: usize,
}

/// Why [`publish`] did not.
#[derive(Debug, thiserror::Error)]
pub enum PublishError {
    /// The root has this show already, as its current version.
    #[error("{0}")]
    Nothing(String),
    /// A version rigs would refuse, or a root this cannot write over.
    #[error("{0}")]
    Refused(String),
    #[error("{0}: {1}")]
    Io(PathBuf, std::io::Error),
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> PublishError + '_ {
    move |e| PublishError::Io(path.to_path_buf(), e)
}

/// Writes `bytes` to `path` whole or not at all: under a name of its own,
/// beside it, then renamed over it.
fn write_whole(path: &Path, bytes: &[u8]) -> Result<(), PublishError> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(io(dir))?;
    let mut staged = tempfile::Builder::new()
        .prefix(".publish-")
        .tempfile_in(dir)
        .map_err(io(dir))?;
    staged.write_all(bytes).map_err(io(path))?;
    staged.as_file().sync_all().map_err(io(path))?;
    staged
        .persist(path)
        .map_err(|e| PublishError::Io(path.to_path_buf(), e.error))?;
    Ok(())
}

/// Copies the project's file at `from` to the blob `entry` names, whole or
/// not at all, checking on the way that it is still the file that was
/// hashed.
fn write_blob(from: &Path, to: &Path, entry: &FileEntry) -> Result<(), PublishError> {
    let dir = to.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(io(dir))?;
    let mut staged = tempfile::Builder::new()
        .prefix(".publish-")
        .tempfile_in(dir)
        .map_err(io(dir))?;
    let mut file = std::fs::File::open(from).map_err(io(from))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    let mut size = 0u64;
    let mut writes = SteadyWrites::default();
    loop {
        let read = file.read(&mut buffer).map_err(io(from))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        staged.write_all(&buffer[..read]).map_err(io(to))?;
        if writes.wrote(read) {
            staged.as_file().sync_data().map_err(io(to))?;
        }
        size += read as u64;
    }
    if size != entry.size || hex(&hasher.finalize()) != entry.sha256 {
        return Err(PublishError::Refused(format!(
            "{} was written while it was being published. Nothing names what was copied; \
             publish again.",
            from.display()
        )));
    }
    staged.as_file().sync_all().map_err(io(to))?;
    staged
        .persist(to)
        .map_err(|e| PublishError::Io(to.to_path_buf(), e.error))?;
    Ok(())
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, PublishError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(PublishError::Io(path.to_path_buf(), e)),
    }
}

/// Publishes `manifest`, the project in `project_dir` as it was read, into
/// the layout at `root`: the blobs the root lacks, then the version's
/// manifest, then `project.json`. Nothing is removed unless
/// [`PublishOptions::prune_keep`] asks.
///
/// A version that rigs would refuse is not written: one lower than the
/// root's current, or equal to it with other files. Equal to it with the
/// same files is [`PublishError::Nothing`].
pub fn publish(
    manifest: &Manifest,
    project_dir: &Path,
    root: &Path,
    options: &PublishOptions,
) -> Result<PublishOutcome, PublishError> {
    manifest
        .validate()
        .map_err(|e| PublishError::Refused(format!("The project names a file wrongly: {e}")))?;
    let project_file = root.join(PROJECT_FILE);
    let current = match read_optional(&project_file)? {
        None => None,
        Some(bytes) => {
            let published = Published::read(&bytes).map_err(|e| {
                PublishError::Refused(format!(
                    "{} is there and is not one this mtrack writes over: {e}",
                    project_file.display()
                ))
            })?;
            let files = read_optional(&root.join(&published.manifest))?
                .and_then(|bytes| VersionManifest::read(&bytes, &published).ok())
                .map(|m| m.files);
            Some((published, files))
        }
    };
    let current_version = current.as_ref().map(|(p, _)| p.version);
    let version = options
        .version
        .unwrap_or_else(|| current_version.map_or(1, |v| v + 1));
    if version == 0 {
        return Err(PublishError::Refused(
            "Versions start at 1, so a show can't be published as v0.".to_string(),
        ));
    }
    let mut outcome = PublishOutcome {
        version,
        ..PublishOutcome::default()
    };
    let same_files = current
        .as_ref()
        .is_some_and(|(_, files)| files.as_ref() == Some(&manifest.files));
    match current_version {
        Some(at) if version < at => {
            return Err(PublishError::Refused(format!(
                "{} has v{at}, and a rig takes only a greater version from it, so v{version} \
                 is not published.",
                root.display()
            )));
        }
        Some(at) if version == at && !same_files => {
            return Err(PublishError::Refused(format!(
                "{} has a different v{at}, and a rig that took it would refuse this one, so \
                 it is not published. Publish it as v{}.",
                root.display(),
                at + 1
            )));
        }
        Some(at) if same_files && (options.version.is_none() || version == at) => {
            outcome.version = at;
        }
        _ => {
            for (path, entry) in &manifest.files {
                let blob = root.join(blob_path(&entry.sha256));
                let there = std::fs::metadata(&blob).ok().filter(|m| m.is_file());
                if there.is_some_and(|m| m.len() == entry.size) {
                    continue;
                }
                write_blob(&super::file_at(project_dir, path), &blob, entry)?;
                outcome.blobs_written += 1;
                outcome.bytes_written += entry.size;
            }
            let manifest_path = manifest_path(version);
            let listed = VersionManifest {
                format: FORMAT,
                version,
                files: manifest.files.clone(),
            };
            write_whole(
                &root.join(&manifest_path),
                &serde_json::to_vec_pretty(&listed).expect("a manifest serializes"),
            )?;
            let published = Published {
                format: FORMAT,
                name: current.as_ref().and_then(|(p, _)| p.name.clone()),
                version,
                manifest: manifest_path,
                published: options.published.clone(),
                by: options.by.clone(),
            };
            write_whole(
                &project_file,
                &serde_json::to_vec_pretty(&published).expect("project.json serializes"),
            )?;
            outcome.published = true;
        }
    }
    if let Some(keep) = options.prune_keep {
        prune(root, keep, &mut outcome)?;
    }
    if !outcome.published && outcome.blobs_removed == 0 && outcome.manifests_removed == 0 {
        return Err(PublishError::Nothing(format!(
            "{} has this show already, as v{}.",
            root.display(),
            outcome.version
        )));
    }
    Ok(outcome)
}

/// Removes the blobs that none of the newest `keep` manifests names, and
/// the manifests older than those. Every kept manifest is read before
/// anything goes: one that does not read stops it.
fn prune(root: &Path, keep: usize, outcome: &mut PublishOutcome) -> Result<(), PublishError> {
    let keep = keep.max(1);
    let manifests_dir = root.join(MANIFESTS);
    let mut versions: Vec<(u64, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(&manifests_dir).map_err(io(&manifests_dir))? {
        let entry = entry.map_err(io(&manifests_dir))?;
        let name = entry.file_name();
        let Some(version) = name
            .to_str()
            .and_then(|name| name.strip_suffix(".json"))
            .and_then(|n| n.parse::<u64>().ok())
        else {
            continue;
        };
        versions.push((version, entry.path()));
    }
    versions.sort_by_key(|(version, _)| std::cmp::Reverse(*version));
    let (kept, older) = versions.split_at(keep.min(versions.len()));
    let mut named = std::collections::BTreeSet::new();
    for (version, path) in kept {
        let bytes = std::fs::read(path).map_err(io(path))?;
        let listed: VersionManifest = parse(&bytes).map_err(|e| {
            PublishError::Refused(format!(
                "{} does not read ({e}), so nothing was pruned.",
                path.display()
            ))
        })?;
        if listed.version != *version {
            return Err(PublishError::Refused(format!(
                "{} is of v{}, so nothing was pruned.",
                path.display(),
                listed.version
            )));
        }
        named.extend(listed.files.into_values().map(|entry| entry.sha256));
    }
    for (_, path) in older {
        std::fs::remove_file(path).map_err(io(path))?;
        outcome.manifests_removed += 1;
    }
    let blobs_dir = root.join(BLOBS);
    let entries = match std::fs::read_dir(&blobs_dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(PublishError::Io(blobs_dir, e)),
    };
    for entry in entries {
        let entry = entry.map_err(io(&blobs_dir))?;
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let is_blob = name.len() == 64
            && name
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if is_blob && !named.contains(&name) {
            let path = entry.path();
            std::fs::remove_file(&path).map_err(io(&path))?;
            outcome.blobs_removed += 1;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, path: &str, contents: &str) {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, contents).unwrap();
    }

    fn published(root: &Path) -> Published {
        Published::read(&std::fs::read(root.join(PROJECT_FILE)).unwrap()).unwrap()
    }

    fn publish_dir(
        project: &Path,
        root: &Path,
        options: &PublishOptions,
    ) -> Result<PublishOutcome, PublishError> {
        publish(&Manifest::of_dir(project).unwrap(), project, root, options)
    }

    #[test]
    fn project_json_reads_with_unknown_keys_and_only_format_1() {
        let read = Published::read(
            br#"{"format": 1, "version": 15, "manifest": "manifests/15.json", "later": [1]}"#,
        )
        .unwrap();
        assert_eq!(read.version, 15);
        assert_eq!(read.name, None);
        assert!(matches!(
            Published::read(br#"{"format": 2, "anything": true}"#),
            Err(LayoutProblem::Format(f)) if f == "2"
        ));
        assert!(matches!(
            Published::read(br#"{"version": 1, "manifest": "m.json"}"#),
            Err(LayoutProblem::Format(_))
        ));
        assert_eq!(
            Published::read(br#"{"format": 1, "version": 0, "manifest": "m.json"}"#),
            Err(LayoutProblem::Version)
        );
        assert!(matches!(
            Published::read(br#"{"format": 1, "version": 3, "manifest": "../m.json"}"#),
            Err(LayoutProblem::ManifestPath(..))
        ));
        assert!(matches!(
            Published::read(br#"{"format": 1, "version": 3}"#),
            Err(LayoutProblem::Unreadable(_))
        ));
    }

    #[test]
    fn a_manifest_is_refused_whole_for_one_bad_hash_or_path() {
        let project =
            Published::read(br#"{"format": 1, "version": 2, "manifest": "m.json"}"#).unwrap();
        let good = format!(
            r#"{{"format": 1, "version": 2, "extra": 1, "files": {{"mtrack.yaml": {{"sha256": "{}", "size": 3}}}}}}"#,
            "a".repeat(64)
        );
        assert_eq!(
            VersionManifest::read(good.as_bytes(), &project)
                .unwrap()
                .files["mtrack.yaml"]
                .size,
            3
        );
        let upper = good.replace(&"a".repeat(64), &"A".repeat(64));
        assert!(matches!(
            VersionManifest::read(upper.as_bytes(), &project),
            Err(LayoutProblem::Files(ManifestProblem::Hash(_)))
        ));
        let dotted = good.replace("mtrack.yaml", ".hidden");
        assert!(matches!(
            VersionManifest::read(dotted.as_bytes(), &project),
            Err(LayoutProblem::Files(ManifestProblem::Path(..)))
        ));
        let other = good.replace("\"version\": 2", "\"version\": 1");
        assert_eq!(
            VersionManifest::read(other.as_bytes(), &project),
            Err(LayoutProblem::OtherVersion { named: 2, found: 1 })
        );
    }

    #[test]
    fn publishing_writes_blobs_then_the_manifest_then_project_json() {
        let project = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        write(project.path(), "mtrack.yaml", "songs: songs\n");
        write(project.path(), "songs/a/song.yaml", "name: a\n");
        write(project.path(), ".mtrack/delivered.json", "{}");
        let options = PublishOptions {
            by: Some("Alex".into()),
            ..PublishOptions::default()
        };
        let outcome = publish_dir(project.path(), root.path(), &options).unwrap();
        assert_eq!((outcome.version, outcome.blobs_written), (1, 2));
        let first = published(root.path());
        assert_eq!(first.manifest, "manifests/1.json");
        assert_eq!(first.by.as_deref(), Some("Alex"));
        let listed = VersionManifest::read(
            &std::fs::read(root.path().join(&first.manifest)).unwrap(),
            &first,
        )
        .unwrap();
        assert_eq!(listed.manifest(), Manifest::of_dir(project.path()).unwrap());
        for entry in listed.files.values() {
            let blob = std::fs::read(root.path().join(blob_path(&entry.sha256))).unwrap();
            assert_eq!(hex(&Sha256::digest(&blob)), entry.sha256);
        }

        // Unchanged: nothing to do.
        assert!(matches!(
            publish_dir(project.path(), root.path(), &options),
            Err(PublishError::Nothing(_))
        ));
        // One file changed: one blob more, the next version.
        write(project.path(), "songs/a/song.yaml", "name: a, again\n");
        let second = publish_dir(project.path(), root.path(), &options).unwrap();
        assert_eq!((second.version, second.blobs_written), (2, 1));
        assert!(
            root.path().join("manifests/1.json").exists(),
            "nothing removed"
        );
    }

    #[test]
    fn a_version_rigs_would_refuse_is_not_published() {
        let project = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        write(project.path(), "mtrack.yaml", "songs: songs\n");
        let at = |version| PublishOptions {
            version: Some(version),
            ..PublishOptions::default()
        };
        publish_dir(project.path(), root.path(), &at(5)).unwrap();
        assert!(matches!(
            publish_dir(project.path(), root.path(), &at(5)),
            Err(PublishError::Nothing(_))
        ));
        write(project.path(), "mtrack.yaml", "songs: other\n");
        assert!(matches!(
            publish_dir(project.path(), root.path(), &at(5)),
            Err(PublishError::Refused(_))
        ));
        assert!(matches!(
            publish_dir(project.path(), root.path(), &at(4)),
            Err(PublishError::Refused(_))
        ));
        assert_eq!(published(root.path()).version, 5);
        assert_eq!(
            publish_dir(project.path(), root.path(), &at(9))
                .unwrap()
                .version,
            9
        );
    }

    #[test]
    fn pruning_keeps_the_blobs_of_the_newest_manifests_only() {
        let project = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        write(project.path(), "mtrack.yaml", "songs: songs\n");
        let mut hashes = Vec::new();
        for n in 1..=3 {
            write(
                project.path(),
                "songs/a/song.yaml",
                &format!("name: a{}\n", "!".repeat(n)),
            );
            publish_dir(project.path(), root.path(), &PublishOptions::default()).unwrap();
            hashes.push(
                Manifest::of_dir(project.path()).unwrap().files["songs/a/song.yaml"]
                    .sha256
                    .clone(),
            );
        }
        write(root.path(), "blobs/README", "not a blob");
        write(project.path(), "songs/a/song.yaml", "name: a!!!!\n");
        let outcome = publish_dir(
            project.path(),
            root.path(),
            &PublishOptions {
                prune_keep: Some(2),
                ..PublishOptions::default()
            },
        )
        .unwrap();
        assert_eq!(outcome.version, 4);
        assert_eq!((outcome.manifests_removed, outcome.blobs_removed), (2, 2));
        assert!(!root.path().join(blob_path(&hashes[0])).exists());
        assert!(!root.path().join(blob_path(&hashes[1])).exists());
        assert!(root.path().join(blob_path(&hashes[2])).exists());
        assert!(root.path().join("blobs/README").exists());
        assert!(root.path().join("manifests/3.json").exists());
        assert!(!root.path().join("manifests/2.json").exists());
    }
}
