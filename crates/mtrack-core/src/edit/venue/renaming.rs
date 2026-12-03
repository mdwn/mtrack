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
//! A venue renamed in a project (`venue.rename_in_project`), as mtrack
//! renames one: its opening line names the new name; its file moves to the
//! new name's when it is at the old name's own place
//! ([`files::Owner::renamed_file`]); and every hardware profile whose
//! `dmx.lighting.current_venue` names it names the new name, whether the
//! profile is written in `mtrack.yaml` (its `profiles`, or the `dmx` it set
//! up before profiles) or in a file of the profiles folder. A profile left
//! naming the old name would load with no venue.
//!
//! It works on text and says what to write, so a caller that keeps a
//! project as a list of files (the Nonchord hub's draft) renames a venue as
//! the player does; the player writes what it says to disk. Each profile is
//! brought to the new name by `edit::config`'s and `edit::profile`'s
//! operations, so only its `current_venue` line changes, its comments and
//! everything else staying as written.

use std::path::{Path, PathBuf};

use crate::config::{Player, Profile};
use crate::edit::yaml::read_as;
use crate::edit::{config, profile};
use crate::lighting::files::{self, Contents, Kind, Record};
use crate::lighting::project_files::display_in;

use super::{OpError, VenueOp, apply};

/// A project's files, as a rename reads them: each file and its text.
#[derive(Clone, Copy, Debug)]
pub struct Project<'a> {
    /// The venues directory, where a venue's own file is written
    /// ([`files::canonical_path`]).
    pub venues_dir: &'a Path,
    /// Every venue file under it, at any depth (`.venue` and `.light`, as
    /// [`crate::lighting::project_files::venues`] lists them).
    pub venues: &'a [(PathBuf, String)],
    /// The player's config, `mtrack.yaml`, when there is one.
    pub config: Option<(&'a Path, &'a str)>,
    /// Each file of the profiles folder, when there is one.
    pub profiles: &'a [(PathBuf, String)],
}

/// A file a rename changes.
#[derive(Clone, Debug, PartialEq)]
pub struct FileEdit {
    /// The file, as the caller named it.
    pub path: PathBuf,
    /// Its new text: what to write.
    pub text: String,
    /// Its text as it was: what taking the rename back writes.
    pub was: String,
}

/// What renaming a venue does to a project's files.
#[derive(Clone, Debug, PartialEq)]
pub struct Renaming {
    pub from: String,
    pub to: String,
    /// The venue's file: `path` is where it is, `text` it renamed.
    pub venue: FileEdit,
    /// Where the venue's file moves, when it does: `text` is written there
    /// and `venue.path` removed.
    pub moved_to: Option<PathBuf>,
    /// `mtrack.yaml` and each profile file that named the venue, each with
    /// only its `current_venue` changed.
    pub profiles: Vec<FileEdit>,
}

impl Renaming {
    /// What to do to the files, in order: each `(path, Some(text))` written,
    /// each `(path, None)` removed. The venue's new file comes first and its
    /// old one, when it moves, last.
    pub fn writes(&self) -> Vec<(PathBuf, Option<String>)> {
        let venue_to = self.moved_to.as_ref().unwrap_or(&self.venue.path);
        let mut out = vec![(venue_to.clone(), Some(self.venue.text.clone()))];
        out.extend(
            self.profiles
                .iter()
                .map(|edit| (edit.path.clone(), Some(edit.text.clone()))),
        );
        if self.moved_to.is_some() {
            out.push((self.venue.path.clone(), None));
        }
        out
    }

    /// What taking the rename back does, as [`Self::writes`] says it: each
    /// file as it was, and the venue's new file, when it moved, removed.
    pub fn take_back(&self) -> Vec<(PathBuf, Option<String>)> {
        let mut out = vec![(self.venue.path.clone(), Some(self.venue.was.clone()))];
        out.extend(
            self.profiles
                .iter()
                .map(|edit| (edit.path.clone(), Some(edit.was.clone()))),
        );
        if let Some(moved) = &self.moved_to {
            out.push((moved.clone(), None));
        }
        out
    }
}

/// Why a venue could not be renamed. Nothing is changed.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum RenameError {
    #[error("no venue file declares venue \"{0}\"")]
    NoVenue(String),
    #[error("venue \"{0}\" is already named so")]
    Unchanged(String),
    /// The venue's file is not its alone: why, as the editor says it.
    #[error("venue \"{name}\" cannot be renamed: {reason}")]
    ReadOnly { name: String, reason: String },
    #[error("venue \"{name}\" is already declared in {file}; choose another name")]
    Taken { name: String, file: String },
    /// The new name's file is there, for another venue or none.
    #[error("{file} already exists; choose another name")]
    FileTaken { file: String },
    #[error("{0}")]
    Venue(OpError),
    /// A profile naming the venue could not be brought to the new name.
    #[error("{path}: {error}")]
    Profile { path: PathBuf, error: String },
}

/// Renames the venue `from` to `to` in `project`: its file, moved when it
/// is at the old name's own place, and every profile that names it.
/// Refused, with nothing changed, when no file declares `from`, its file is
/// not its alone (shared with another venue, a show or anything else, as
/// the editor will not write it), `to` is declared, or `to`'s own file is
/// there.
pub fn rename(from: &str, to: &str, project: Project<'_>) -> Result<Renaming, RenameError> {
    if files::same_name(from, to) {
        return Err(RenameError::Unchanged(from.to_string()));
    }
    let dir = project.venues_dir;
    let mut record = Record::default();
    for (path, text) in project.venues {
        record.push(path.clone(), Contents::parse(Kind::Venue, text));
    }
    let owner = record
        .owner(from)
        .ok_or_else(|| RenameError::NoVenue(from.to_string()))?;
    if let Some(reason) = owner.reason(Kind::Venue, dir) {
        return Err(RenameError::ReadOnly {
            name: from.to_string(),
            reason,
        });
    }
    if let Some(file) = record.file_declaring_same(to) {
        return Err(RenameError::Taken {
            name: to.to_string(),
            file: display_in(dir, file),
        });
    }
    let moved_to = owner.renamed_file(Kind::Venue, dir, from, to);
    if moved_to.is_some()
        && let Some((taken, _)) = project
            .venues
            .iter()
            .find(|(path, _)| files::at_canonical_place(path, Kind::Venue, dir, to))
    {
        return Err(RenameError::FileTaken {
            file: display_in(dir, taken),
        });
    }
    let was = project
        .venues
        .iter()
        .find(|(path, _)| *path == owner.path)
        .map(|(_, text)| text.clone())
        .ok_or_else(|| RenameError::NoVenue(from.to_string()))?;
    let mut text = was.clone();
    apply(
        &mut text,
        &VenueOp::Rename {
            from: from.to_string(),
            to: to.to_string(),
        },
    )
    .map_err(RenameError::Venue)?;
    Ok(Renaming {
        from: from.to_string(),
        to: to.to_string(),
        venue: FileEdit {
            path: owner.path,
            text,
            was,
        },
        moved_to,
        profiles: profiles_renamed(from, to, project.config, project.profiles)?,
    })
}

/// `mtrack.yaml` (`config`) and each profile file (`profiles`) whose
/// profiles name the venue `from` as their current venue, brought to name
/// `to`: only that line changes. A file that names it nowhere, or does not
/// read as a config or a profile (the loader refuses it either way), is not
/// here. What a rename changes beyond the venue's file, for a caller that
/// writes the venue's file itself.
pub fn profiles_renamed(
    from: &str,
    to: &str,
    config: Option<(&Path, &str)>,
    profiles: &[(PathBuf, String)],
) -> Result<Vec<FileEdit>, RenameError> {
    let mut out = Vec::new();
    if let Some((path, text)) = config
        && let Ok(mut player) = read_as::<Player>(text)
    {
        let mut names = false;
        for profile in player.profiles_mut().iter_mut().flatten() {
            names |= renamed_in(profile.dmx_mut().and_then(|d| d.lighting_mut()), from, to);
        }
        names |= renamed_in(player.lighting_mut(), from, to);
        if names {
            let brought = config::bring(text, &player).map_err(|e| RenameError::Profile {
                path: path.to_path_buf(),
                error: e.to_string(),
            })?;
            out.push(FileEdit {
                path: path.to_path_buf(),
                text: brought,
                was: text.to_string(),
            });
        }
    }
    for (path, text) in profiles {
        let Ok(mut read) = read_as::<Profile>(text) else {
            continue;
        };
        if !renamed_in(read.dmx_mut().and_then(|d| d.lighting_mut()), from, to) {
            continue;
        }
        let brought = profile::bring(text, &read).map_err(|e| RenameError::Profile {
            path: path.clone(),
            error: e.to_string(),
        })?;
        out.push(FileEdit {
            path: path.clone(),
            text: brought,
            was: text.clone(),
        });
    }
    Ok(out)
}

/// Whether `lighting` names `from` as its current venue, and names `to`
/// after this.
fn renamed_in(
    lighting: Option<&mut crate::config::lighting::Lighting>,
    from: &str,
    to: &str,
) -> bool {
    match lighting {
        Some(lighting) if lighting.current_venue() == Some(from) => {
            lighting.set_current_venue(Some(to.to_string()));
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLUB: &str =
        "# The club.\nvenue \"Club\" {\n  fixture \"Wash\" Par @ 1:1  # stage left\n}\n";
    const OTHER: &str = "venue \"Other\" {\n  fixture \"Spot\" Par @ 1:10\n}\n";

    const CONFIG: &str = "\
# The rig.
songs: songs
profiles:
  # The stage machine.
  - hostname: stage
    dmx:
      universes: []
      lighting:
        current_venue: Club  # tonight
        layers: [floor, top]
  - dmx:
      universes: []
      lighting:
        current_venue: Other
";

    const STAGE_PROFILE: &str = "\
# Front of house.
hostname: foh
dmx:
  universes: []
  # Where we are.
  lighting:
    current_venue: Club
";

    const OTHER_PROFILE: &str = "dmx:\n  universes: []\n  lighting:\n    current_venue: Other\n";

    fn files(entries: &[(&str, &str)]) -> Vec<(PathBuf, String)> {
        entries
            .iter()
            .map(|(path, text)| (PathBuf::from(path), text.to_string()))
            .collect()
    }

    fn venues() -> Vec<(PathBuf, String)> {
        files(&[("venues/club.venue", CLUB), ("venues/other.venue", OTHER)])
    }

    fn project<'a>(
        venues: &'a [(PathBuf, String)],
        profiles: &'a [(PathBuf, String)],
        config: &'a str,
    ) -> Project<'a> {
        Project {
            venues_dir: Path::new("venues"),
            venues,
            config: Some((Path::new("mtrack.yaml"), config)),
            profiles,
        }
    }

    #[test]
    fn the_venue_s_file_moves_and_every_profile_naming_it_follows_comments_and_all() {
        let venues = venues();
        let profiles = files(&[
            ("profiles/foh.yaml", STAGE_PROFILE),
            ("profiles/other.yaml", OTHER_PROFILE),
        ]);
        let renaming = rename("Club", "Hall", project(&venues, &profiles, CONFIG)).unwrap();

        assert_eq!(renaming.venue.path, Path::new("venues/club.venue"));
        assert_eq!(
            renaming.moved_to.as_deref(),
            Some(Path::new("venues/hall.venue"))
        );
        assert_eq!(
            renaming.venue.text,
            "# The club.\nvenue \"Hall\" {\n  fixture \"Wash\" Par @ 1:1  # stage left\n}\n"
        );

        let edited: Vec<&Path> = renaming.profiles.iter().map(|e| e.path.as_path()).collect();
        assert_eq!(
            edited,
            [Path::new("mtrack.yaml"), Path::new("profiles/foh.yaml")]
        );
        assert_eq!(
            renaming.profiles[0].text,
            CONFIG.replace(
                "current_venue: Club  # tonight",
                "current_venue: Hall  # tonight"
            )
        );
        assert_eq!(
            renaming.profiles[1].text,
            STAGE_PROFILE.replace("current_venue: Club", "current_venue: Hall")
        );

        assert_eq!(
            renaming.writes(),
            [
                (
                    PathBuf::from("venues/hall.venue"),
                    Some(renaming.venue.text.clone())
                ),
                (
                    PathBuf::from("mtrack.yaml"),
                    Some(renaming.profiles[0].text.clone())
                ),
                (
                    PathBuf::from("profiles/foh.yaml"),
                    Some(renaming.profiles[1].text.clone())
                ),
                (PathBuf::from("venues/club.venue"), None),
            ]
        );
        assert_eq!(
            renaming.take_back(),
            [
                (PathBuf::from("venues/club.venue"), Some(CLUB.to_string())),
                (PathBuf::from("mtrack.yaml"), Some(CONFIG.to_string())),
                (
                    PathBuf::from("profiles/foh.yaml"),
                    Some(STAGE_PROFILE.to_string())
                ),
                (PathBuf::from("venues/hall.venue"), None),
            ]
        );
    }

    #[test]
    fn a_venue_away_from_its_own_place_keeps_its_file() {
        let venues = files(&[("venues/tour/spring.venue", CLUB)]);
        let renaming = rename("Club", "Hall", project(&venues, &[], CONFIG)).unwrap();
        assert_eq!(renaming.venue.path, Path::new("venues/tour/spring.venue"));
        assert_eq!(renaming.moved_to, None);
        // A new name with the same stem keeps its file too.
        let venues = venues_with_club_at("venues/club.venue");
        let renaming = rename("Club", "CLUB!", project(&venues, &[], CONFIG)).unwrap();
        assert_eq!(renaming.moved_to, None);
    }

    fn venues_with_club_at(path: &str) -> Vec<(PathBuf, String)> {
        files(&[(path, CLUB)])
    }

    #[test]
    fn the_profile_set_up_before_profiles_follows_too() {
        let config = "songs: songs\ndmx:\n  universes: []\n  lighting:\n    current_venue: Club\n";
        let venues = venues();
        let renaming = rename("Club", "Hall", project(&venues, &[], config)).unwrap();
        assert_eq!(renaming.profiles.len(), 1);
        assert_eq!(
            renaming.profiles[0].text,
            config.replace("current_venue: Club", "current_venue: Hall")
        );
    }

    #[test]
    fn a_project_where_nothing_names_it_changes_only_its_file() {
        let venues = venues();
        let profiles = files(&[
            ("profiles/other.yaml", OTHER_PROFILE),
            ("profiles/bad.yaml", "dmx: ["),
        ]);
        let renaming = rename(
            "Club",
            "Hall",
            Project {
                config: None,
                ..project(&venues, &profiles, CONFIG)
            },
        )
        .unwrap();
        assert!(renaming.profiles.is_empty());
    }

    #[test]
    fn a_rename_that_cannot_be_made_is_refused() {
        let venues = venues();
        let at = |venues: &[(PathBuf, String)], from: &str, to: &str| {
            rename(from, to, project(venues, &[], CONFIG)).unwrap_err()
        };
        assert_eq!(
            at(&venues, "Nowhere", "Hall"),
            RenameError::NoVenue("Nowhere".into())
        );
        assert_eq!(
            at(&venues, "Club", "Club"),
            RenameError::Unchanged("Club".into())
        );
        assert!(matches!(
            at(&venues, "Club", "Other"),
            RenameError::Taken { .. }
        ));

        // The new name's own file holds another venue.
        let mut taken = venues.clone();
        taken.push((
            PathBuf::from("venues/hall.venue"),
            "venue \"HALL!\" {\n}\n".into(),
        ));
        assert_eq!(
            at(&taken, "Club", "Hall"),
            RenameError::FileTaken {
                file: "hall.venue".into()
            }
        );

        // A file holding two venues is not one venue's to rename.
        let shared = files(&[("venues/both.venue", &format!("{CLUB}{OTHER}"))]);
        assert!(matches!(
            at(&shared, "Club", "Hall"),
            RenameError::ReadOnly { .. }
        ));
    }
}
