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
//! The lighting exchange's operations: a GDTF imported into the library, an
//! MVR imported (its archive, its embedded GDTFs, a record per type it pins
//! and the venue it seeds or merges into), and a venue exported as an MVR.
//!
//! These write whole files, binary ones among them, so their inverse is not
//! a text operation: it is a [`TakeBack`], every file the operation made,
//! rewrote or removed, as it was before (nothing, for a file it made),
//! newest change first, named relative to the project. [`take_back`]
//! applies one: each file made is removed and each other holds its old
//! bytes again, all or nothing, and it answers the take-back that makes the
//! changes again. The importer's every write goes through the one rule for
//! lighting writes ([`crate::lighting::writes`]), which records them as it
//! makes them.
//!
//! Everything an import or an export reads is checked before anything is
//! written; GDTF and MVR archives are untrusted, and read within the caps
//! [`crate::lighting::capped_zip`] holds them to.

use std::error::Error;
use std::path::Path;

use crate::lighting::export::{MvrExport, MvrExportOptions};
use crate::lighting::import::{GdtfImport, MvrImport, MvrImportOptions};
pub use crate::lighting::writes::{TakeBack, Was, WriteError};

use super::Operation;

/// The exchange's operations, by name.
pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "exchange.import_gdtf",
        area: "exchange",
    },
    Operation {
        name: "exchange.import_mvr",
        area: "exchange",
    },
    Operation {
        name: "exchange.export_mvr",
        area: "exchange",
    },
    Operation {
        name: "exchange.take_back",
        area: "exchange",
    },
];

/// What an operation did: its report, and what takes it back.
#[derive(Debug, Clone)]
pub struct Done<T> {
    pub report: T,
    pub take_back: TakeBack,
}

/// Imports the GDTF `bytes`, named `archive_file_name` (a bare file name),
/// into `project`'s library as the fixture type `name` (the archive's own
/// name when `None`): the archive copied to `lighting/library/` when it is
/// not there, and a record in `fixture_types_dir` when the name must be
/// pinned. Importing the same archive again changes nothing.
pub fn import_gdtf(
    project: &Path,
    bytes: &[u8],
    archive_file_name: &str,
    name: Option<&str>,
    fixture_types_dir: &str,
) -> Result<Done<GdtfImport>, Box<dyn Error>> {
    let (report, take_back) = crate::lighting::import::import_gdtf_taken(
        bytes,
        archive_file_name,
        name,
        project,
        fixture_types_dir,
    )?;
    Ok(Done { report, take_back })
}

/// Imports the MVR `bytes`, named `archive_file_name`, into `project` as
/// `options` say: the archive and every embedded GDTF its patch uses into
/// the library, a record per type it pins, and the venue seeded, or merged
/// into the one it seeded before.
pub fn import_mvr(
    project: &Path,
    bytes: &[u8],
    archive_file_name: &str,
    options: &MvrImportOptions,
) -> Result<Done<MvrImport>, Box<dyn Error>> {
    let (report, take_back) =
        crate::lighting::import::import_mvr_taken(bytes, archive_file_name, options, project)?;
    Ok(Done { report, take_back })
}

/// [`import_gdtf`] of the GDTF at `gdtf_path`, named in the library by its
/// file name.
pub fn import_gdtf_file(
    project: &Path,
    gdtf_path: &Path,
    name: Option<&str>,
    fixture_types_dir: &str,
) -> Result<Done<GdtfImport>, Box<dyn Error>> {
    let (bytes, file_name) = crate::lighting::import::read_gdtf(gdtf_path)?;
    import_gdtf(project, &bytes, &file_name, name, fixture_types_dir)
}

/// [`import_mvr`] of the MVR at `mvr_path`, named in the library by its
/// file name.
pub fn import_mvr_file(
    project: &Path,
    mvr_path: &Path,
    options: &MvrImportOptions,
) -> Result<Done<MvrImport>, Box<dyn Error>> {
    let (bytes, file_name) = crate::lighting::import::read_mvr(mvr_path)?;
    import_mvr(project, &bytes, &file_name, options)
}

/// Exports the venue `options` name as an MVR into `project`'s export
/// directory, each fixture type's GDTF embedded. Without `overwrite`, a
/// file already there is left alone and the export refused
/// ([`crate::lighting::export::ExportExists`]).
pub fn export_mvr(
    project: &Path,
    options: &MvrExportOptions,
    overwrite: bool,
) -> Result<Done<MvrExport>, Box<dyn Error>> {
    let (bytes, report) = crate::lighting::export::export_mvr_bytes(options, project)?;
    let (report, take_back) =
        crate::lighting::export::write_export_taken(options, project, &bytes, report, overwrite)?;
    Ok(Done { report, take_back })
}

/// Applies `take_back` in `project`: every file it names put back as it
/// was. What makes the changes again, when it succeeds.
pub fn take_back(project: &Path, take_back: &TakeBack) -> Result<TakeBack, WriteError> {
    take_back.apply(project)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::lighting::synthetic_gdtf;

    /// Every file under `dir`, with its bytes, by path.
    fn tree(dir: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
        fn walk(root: &Path, dir: &Path, into: &mut std::collections::BTreeMap<String, Vec<u8>>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                // The distill cache is rebuildable and not the project's.
                if path.file_name().is_some_and(|n| n == ".cache") {
                    continue;
                }
                if path.is_dir() {
                    walk(root, &path, into);
                } else {
                    let rel = path.strip_prefix(root).unwrap().display().to_string();
                    into.insert(rel, std::fs::read(&path).unwrap());
                }
            }
        }
        let mut files = std::collections::BTreeMap::new();
        walk(dir, dir, &mut files);
        files
    }

    #[test]
    fn every_operation_is_listed() {
        let names: Vec<&str> = OPERATIONS.iter().map(|o| o.name).collect();
        assert_eq!(
            names,
            [
                "exchange.import_gdtf",
                "exchange.import_mvr",
                "exchange.export_mvr",
                "exchange.take_back"
            ]
        );
    }

    #[test]
    fn a_gdtf_import_is_taken_back_and_made_again() {
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(project.path().join("lighting/fixture_types")).unwrap();
        let before = tree(project.path());
        // A pinned name writes a record as well as the copy.
        let done = import_gdtf(
            project.path(),
            &synthetic_gdtf(),
            "synth.gdtf",
            Some("Brick"),
            "lighting/fixture_types",
        )
        .unwrap();
        assert_eq!(done.report.type_name, "Brick");
        let after = tree(project.path());
        assert!(
            after.contains_key("lighting/library/synth.gdtf"),
            "{after:?}"
        );
        assert!(after.len() == before.len() + 2, "{after:?}");
        // Named in the project, so it holds in any copy of it.
        assert!(done.take_back.files.iter().all(|w| w.file.is_relative()));
        let redo = take_back(project.path(), &done.take_back).unwrap();
        assert_eq!(tree(project.path()), before);
        take_back(project.path(), &redo).unwrap();
        assert_eq!(tree(project.path()), after);
        // It travels as JSON, as a hub would hold it.
        let json = serde_json::to_string(&done.take_back).unwrap();
        assert_eq!(
            serde_json::from_str::<TakeBack>(&json).unwrap(),
            done.take_back
        );
    }

    #[test]
    fn an_mvr_import_and_its_export_are_taken_back() {
        let project = tempfile::tempdir().unwrap();
        let gdtf = synthetic_gdtf();
        let mvr = crate::lighting::gdtf::build_zip(&[
            (
                "GeneralSceneDescription.xml",
                crate::lighting::mvr::SYNTHETIC_SCENE.as_bytes(),
            ),
            ("pb15.gdtf", &gdtf),
        ]);
        let options = MvrImportOptions {
            name: Some("house".into()),
            ..MvrImportOptions::default()
        };
        let before = tree(project.path());
        let imported = import_mvr(project.path(), &mvr, "house.mvr", &options).unwrap();
        let after = tree(project.path());
        assert!(
            after.keys().any(|k| k.ends_with("house.venue")),
            "{after:?}"
        );
        assert!(
            after.contains_key("lighting/library/house.mvr"),
            "{after:?}"
        );

        let exported =
            export_mvr(project.path(), &MvrExportOptions::for_venue("house"), false).unwrap();
        assert_ne!(tree(project.path()), after);
        take_back(project.path(), &exported.take_back).unwrap();
        assert_eq!(tree(project.path()), after);

        take_back(project.path(), &imported.take_back).unwrap();
        // Directories an import made may stay; no file does.
        assert_eq!(tree(project.path()), before);
    }

    #[test]
    fn a_take_back_puts_back_a_file_it_rewrote_and_one_it_removed() {
        let project = tempfile::tempdir().unwrap();
        std::fs::write(project.path().join("a.venue"), "now").unwrap();
        let back = TakeBack {
            files: vec![
                Was {
                    file: "a.venue".into(),
                    bytes: Some(b"was".to_vec()),
                },
                Was {
                    file: "b.venue".into(),
                    bytes: Some(b"gone".to_vec()),
                },
            ],
        };
        let redo = take_back(project.path(), &back).unwrap();
        assert_eq!(
            std::fs::read(project.path().join("a.venue")).unwrap(),
            b"was"
        );
        assert_eq!(
            std::fs::read(project.path().join("b.venue")).unwrap(),
            b"gone"
        );
        take_back(project.path(), &redo).unwrap();
        assert_eq!(
            std::fs::read(project.path().join("a.venue")).unwrap(),
            b"now"
        );
        assert!(!project.path().join("b.venue").exists());
    }

    #[test]
    fn a_take_back_naming_a_file_outside_the_project_changes_nothing() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("a.venue"), "now").unwrap();
        std::fs::write(root.path().join("outside"), "theirs").unwrap();
        let outside = root.path().join("outside");
        for file in [
            std::path::PathBuf::from("../outside"),
            outside.clone(),
            std::path::PathBuf::new(),
        ] {
            let back = TakeBack {
                files: vec![
                    Was {
                        file: "a.venue".into(),
                        bytes: Some(b"was".to_vec()),
                    },
                    Was { file, bytes: None },
                ],
            };
            assert!(take_back(&project, &back).is_err());
            assert_eq!(std::fs::read(project.join("a.venue")).unwrap(), b"now");
            assert_eq!(std::fs::read(&outside).unwrap(), b"theirs");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.path(), project.join("link")).unwrap();
            let back = TakeBack {
                files: vec![Was {
                    file: "link/outside".into(),
                    bytes: None,
                }],
            };
            assert!(take_back(&project, &back).is_err());
            assert_eq!(std::fs::read(&outside).unwrap(), b"theirs");
        }
    }
}
