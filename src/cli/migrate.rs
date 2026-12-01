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

use std::error::Error;
use std::path::{Path, PathBuf};

use crate::config;

/// Resolves the config file path from a user-provided path string.
/// If it's a file or has a YAML extension, use it directly.
/// Otherwise treat it as a project directory and look for mtrack.yaml inside.
pub(super) fn resolve_config_path(path: &str) -> PathBuf {
    let input = Path::new(path);
    if input.is_file() || input.extension().is_some_and(|e| e == "yaml" || e == "yml") {
        input.to_path_buf()
    } else {
        input.join("mtrack.yaml")
    }
}

/// A migration action to report to the user.
struct MigrationAction {
    category: &'static str,
    description: String,
}

/// What a migration writes to a file.
enum Content {
    Text(String),
    /// The content of this file, read when the plan is applied.
    CopyOf(PathBuf),
}

/// One file a migration writes.
struct FileWrite {
    path: PathBuf,
    content: Content,
    /// Made new (`create_new`), as a claimed venue file is: one there by
    /// then is refused, never written over. Otherwise a file there is
    /// backed up ([`back_up`]) before anything is written.
    new: bool,
}

use crate::util::{back_up, next_backup};

/// Collected migration results that can be applied or reported.
struct MigrationPlan {
    actions: Vec<MigrationAction>,
    files_to_write: Vec<FileWrite>,
    dirs_to_create: Vec<PathBuf>,
    files_to_delete: Vec<PathBuf>,
}

impl MigrationPlan {
    fn new() -> Self {
        Self {
            actions: Vec::new(),
            files_to_write: Vec::new(),
            dirs_to_create: Vec::new(),
            files_to_delete: Vec::new(),
        }
    }

    /// Writes `content` to `path`, backing up a file there first, which
    /// the report says (under `category`).
    fn overwrite(&mut self, category: &'static str, path: PathBuf, content: Content) {
        if path.is_file() {
            self.add_action(
                category,
                format!(
                    "Backup {} → {}",
                    path.display(),
                    next_backup(&path).display()
                ),
            );
        }
        self.files_to_write.push(FileWrite {
            path,
            content,
            new: false,
        });
    }

    /// Makes the new file `path`, refused if one is there by then.
    fn create(&mut self, path: PathBuf, content: String) {
        self.files_to_write.push(FileWrite {
            path,
            content: Content::Text(content),
            new: true,
        });
    }

    fn add_action(&mut self, category: &'static str, description: String) {
        self.actions.push(MigrationAction {
            category,
            description,
        });
    }

    fn has_changes(&self) -> bool {
        !self.actions.is_empty()
    }

    fn print_report(&self, apply: bool) {
        if apply {
            println!("mtrack migrate [applied]\n");
        } else {
            println!("mtrack migrate [dry-run]\n");
        }

        let mut current_category = "";
        for action in &self.actions {
            if action.category != current_category {
                if !current_category.is_empty() {
                    println!();
                }
                println!("{}:", action.category);
                current_category = action.category;
            }
            println!("  [migrate] {}", action.description);
        }

        if !apply {
            println!("\nRun with --apply to execute these changes.");
        }
    }

    /// Applies the plan: directories first; then the files made new (the
    /// venue that takes the inline fixtures), so a failure there leaves
    /// every file it would have rewritten (the profiles losing those
    /// fixtures) as it was; then a backup of every file about to be
    /// overwritten, before any is; then the rewrites, the config last; then
    /// the deletions. A failure after a folder or file is made or backed up
    /// names the folders and files made and the backups taken, which are
    /// left.
    fn apply(&self) -> Result<(), Box<dyn Error>> {
        let mut folders = Vec::new();
        let mut made = Vec::new();
        let mut backups = Vec::new();
        self.apply_steps(&mut folders, &mut made, &mut backups)
            .map_err(|e| {
                let list = |paths: &[PathBuf]| -> String {
                    let names: Vec<String> =
                        paths.iter().map(|p| p.display().to_string()).collect();
                    names.join(", ")
                };
                let mut left = Vec::new();
                if !folders.is_empty() {
                    left.push(format!("folders made: {}", list(&folders)));
                }
                if !made.is_empty() {
                    left.push(format!("files made: {}", list(&made)));
                }
                if !backups.is_empty() {
                    left.push(format!("backups taken: {}", list(&backups)));
                }
                if left.is_empty() {
                    e
                } else {
                    format!("{e} ({})", left.join("; ")).into()
                }
            })
    }

    /// [`MigrationPlan::apply`]'s steps, each folder made (the highest one
    /// not there before, which holds any made under it) pushed to
    /// `folders`, each file made to `made` and each backup taken to
    /// `backups`.
    fn apply_steps(
        &self,
        folders: &mut Vec<PathBuf>,
        made: &mut Vec<PathBuf>,
        backups: &mut Vec<PathBuf>,
    ) -> Result<(), Box<dyn Error>> {
        for dir in &self.dirs_to_create {
            let highest_missing = dir
                .ancestors()
                .take_while(|a| !a.as_os_str().is_empty() && !a.exists())
                .last()
                .map(Path::to_path_buf);
            crate::util::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            folders.extend(highest_missing);
        }

        // The new files, before anything is rewritten.
        for write in self.files_to_write.iter().filter(|w| w.new) {
            write.write()?;
            made.push(write.path.clone());
        }
        self.apply_rewrites(backups)
    }

    /// [`MigrationPlan::apply`] from the backups on, each backup taken
    /// pushed to `backups`.
    fn apply_rewrites(&self, backups: &mut Vec<PathBuf>) -> Result<(), Box<dyn Error>> {
        let rewrites = || self.files_to_write.iter().filter(|w| !w.new);

        // Back up every file about to be overwritten, before any is.
        for write in rewrites() {
            if write.path.is_file() {
                backups.push(back_up(&write.path)?);
            }
        }

        // Write files, the config last.
        for write in rewrites() {
            write.write()?;
        }

        // Delete files (after successful copy).
        for path in &self.files_to_delete {
            std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
        }

        Ok(())
    }
}

impl FileWrite {
    /// Writes the file: made new if [`FileWrite::new`], else made or
    /// rewritten.
    fn write(&self) -> Result<(), Box<dyn Error>> {
        let copied;
        let contents = match &self.content {
            Content::Text(text) => text.as_bytes(),
            Content::CopyOf(source) => {
                copied = crate::util::read_file(source)
                    .map_err(|e| format!("{}: {e}", source.display()))?;
                &copied
            }
        };
        let written = if self.new {
            crate::util::write_new_file(&self.path, contents)
        } else {
            crate::util::write_file(&self.path, contents)
        };
        written.map_err(|e| {
            crate::util::write_failure_message(crate::util::WriteTarget::File(&self.path), &e)
                .into()
        })
    }
}

/// Runs the migration process.
pub fn migrate(path: &str, apply: bool) -> Result<(), Box<dyn Error>> {
    let config_path = resolve_config_path(path);
    if !config_path.exists() {
        return Err(format!("Config file not found: {}", config_path.display()).into());
    }

    let config_dir = crate::util::project_dir_of(&config_path);

    // Deserialize raw (before normalize) to inspect inline fields.
    let raw_player = config::Player::deserialize_raw(&config_path)?;

    // Now deserialize with normalize to get the canonical form.
    // The load refuses retired fields; this one tolerates the one it moves.
    let mut player = config::Player::deserialize_for_migration(&config_path)?;

    let mut plan = MigrationPlan::new();

    // Step C runs before A so fixture mutations are applied to profiles before
    // they are serialized and cleared by the profiles migration step.
    // Step C: Inline fixtures → venue file
    migrate_fixtures(&raw_player, &config_path, &config_dir, &mut plan)?;

    // Step D runs before A so a top-level status_events moved into the
    // inline profiles is in them when they are written out.
    // Step D: Legacy fields → clear (implicit via normalize + step A)
    migrate_legacy_fields(&mut player, &mut plan);

    // Step A: Profiles → profiles_dir
    migrate_profiles(&raw_player, &mut player, &config_dir, &mut plan)?;

    // Step B: Playlist → playlists_dir
    migrate_playlist(
        &raw_player,
        &mut player,
        &config_dir,
        &config_path,
        &mut plan,
    )?;

    if !plan.has_changes() {
        println!("Nothing to migrate. Config is already using directory-based files.");
        return Ok(());
    }

    // Serialize the modified config.
    let yaml = config_text(&config_path, &player)?;
    plan.overwrite("Config", config_path.clone(), Content::Text(yaml));
    plan.add_action("Config", format!("Rewrite {}", config_path.display()));

    plan.print_report(apply);

    if apply {
        plan.apply()?;
    }

    Ok(())
}

/// Step A: Migrate inline profiles to profiles_dir.
fn migrate_profiles(
    raw: &config::Player,
    player: &mut config::Player,
    config_dir: &Path,
    plan: &mut MigrationPlan,
) -> Result<(), Box<dyn Error>> {
    // Skip if profiles_dir is already set and there are no inline profiles.
    if raw.profiles_dir_raw().is_some() {
        return Ok(());
    }

    let profiles = match player.inline_profiles() {
        Some(profiles) if !profiles.is_empty() => profiles.to_vec(),
        _ => return Ok(()),
    };

    let profiles_dir = config_dir.join("profiles");
    plan.dirs_to_create.push(profiles_dir.clone());

    for (i, profile) in profiles.iter().enumerate() {
        let stem = match profile.hostname() {
            Some(hostname) => hostname.to_string(),
            None => format!("profile-{}", i + 1),
        };
        // The file the profiles directory already has for it (a `.yml`
        // included), else a new `<stem>.yaml`, by the one lookup.
        let profile_path = config::profile_file(&profiles_dir, &stem)
            .map_err(|e| format!("profiles/{stem}: {e}"))?
            .path()
            .to_path_buf();
        let filename = profile_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();

        let hostname_desc = match profile.hostname() {
            Some(h) => format!("hostname: {}", h),
            None => "no hostname".to_string(),
        };

        match profile_text(&profile_path, profile) {
            Ok(yaml) => {
                plan.overwrite("Profiles", profile_path, Content::Text(yaml));
                plan.add_action(
                    "Profiles",
                    format!("Write profiles/{} ({})", filename, hostname_desc),
                );
            }
            Err(e) => {
                eprintln!("Warning: failed to serialize profile {}: {}", filename, e);
            }
        }
    }

    plan.add_action("Profiles", "Set profiles_dir: profiles/".to_string());
    plan.add_action("Profiles", "Clear inline profiles".to_string());

    player.set_profiles_dir("profiles/".to_string());
    player.clear_inline_profiles();
    Ok(())
}

/// Step B: Migrate legacy playlist to playlists_dir.
fn migrate_playlist(
    raw: &config::Player,
    player: &mut config::Player,
    config_dir: &Path,
    config_path: &Path,
    plan: &mut MigrationPlan,
) -> Result<(), Box<dyn Error>> {
    let playlist_value = match raw.playlist_raw() {
        Some(v) => v.to_string(),
        None => return Ok(()),
    };

    // Resolve the playlist file path.
    let playlist_path = crate::util::project_dir_of(config_path).join(&playlist_value);

    let playlists_dir = config_dir.join("playlists");

    // The playlist's name is its file's stem; it goes to the file the
    // playlists directory has for that name (`set.yml` there takes a
    // `set.yaml`), else a new `<name>.yaml`, by the loader's lookup.
    let name = playlist_path
        .file_stem()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_else(|| "playlist".to_string());
    let dest = crate::playlist::playlist_file(&playlists_dir, &name)
        .map_err(|e| format!("playlists/{name}: {e}"))?
        .path()
        .to_path_buf();
    let filename = dest
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();

    plan.dirs_to_create.push(playlists_dir);

    if playlist_path.exists() {
        // Already where it goes: nothing to copy, and nothing to delete.
        let same = std::fs::canonicalize(&playlist_path)
            .ok()
            .zip(std::fs::canonicalize(&dest).ok())
            .is_some_and(|(a, b)| a == b);
        if !same {
            plan.overwrite("Playlists", dest, Content::CopyOf(playlist_path.clone()));
            plan.add_action(
                "Playlists",
                format!("Copy {} → playlists/{}", playlist_value, filename),
            );
            plan.files_to_delete.push(playlist_path);
        }
    } else {
        plan.add_action(
            "Playlists",
            format!(
                "Warning: playlist file {} not found, skipping copy",
                playlist_value
            ),
        );
    }

    if raw.profiles_dir_raw().is_none() || player.playlist_raw().is_some() {
        plan.add_action("Playlists", "Set playlists_dir: playlists/".to_string());
        plan.add_action("Playlists", "Clear playlist field".to_string());
    }

    player.set_playlists_dir_value("playlists/".to_string());
    player.clear_playlist();

    Ok(())
}

/// Step C: Move the retired inline fixtures (`dmx.lighting.fixtures`) into a
/// new venue file, `inline_migrated.venue` (or the first free
/// `inline_migrated_<n>`). They are read from every place a
/// profile can carry them — the top-level `dmx`, each inline profile, and
/// each file in `profiles_dir` — since the loader now refuses the field
/// wherever it is. The field is never written back, so rewriting
/// `mtrack.yaml`'s profiles drops it; a profile file that had it has it
/// taken out by mtrack-core's operation.
fn migrate_fixtures(
    raw: &config::Player,
    config_path: &Path,
    config_dir: &Path,
    plan: &mut MigrationPlan,
) -> Result<(), Box<dyn Error>> {
    let mut fixtures: std::collections::BTreeMap<String, String> = Default::default();
    let mut venues_dir: Option<String> = None;
    let mut take = |lighting: &config::Lighting| {
        if let Some(found) = lighting.retired_inline_fixtures() {
            fixtures.extend(found.iter().map(|(k, v)| (k.clone(), v.clone())));
            venues_dir.get_or_insert_with(|| lighting.venues_dir().to_string());
            true
        } else {
            false
        }
    };
    if let Some(lighting) = raw.dmx_raw().and_then(|d| d.lighting()) {
        take(lighting);
    }
    for profile in raw.inline_profiles().unwrap_or_default() {
        if let Some(lighting) = profile.dmx().and_then(|d| d.lighting()) {
            take(lighting);
        }
    }
    // Profile files: each one that carries the field is rewritten without it.
    if let Some(dir) = raw.resolved_profiles_dir(config_path) {
        for path in config::list_profile_files(&dir).unwrap_or_default() {
            let Ok(profile) = crate::util::yaml_source(&path)
                .and_then(|source| ::config::Config::builder().add_source(source).build())
                .and_then(|c| c.try_deserialize::<config::Profile>())
            else {
                continue;
            };
            let Some(lighting) = profile.dmx().and_then(|d| d.lighting()) else {
                continue;
            };
            if !take(lighting) {
                continue;
            }
            // Taken out by mtrack-core's profile operation: the field is
            // never written back, so bringing the file to the profile it
            // reads as would leave it.
            let without = crate::util::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|text| {
                    mtrack_core::edit::profile::without_inline_fixtures(&text)
                        .map_err(|e| e.to_string())
                })
                .and_then(|text| text.ok_or_else(|| "no inline fixtures found".to_string()));
            match without {
                Ok(yaml) => {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    plan.overwrite("Lighting", path, Content::Text(yaml));
                    plan.add_action(
                        "Lighting",
                        format!("Rewrite profile {name} without its inline fixtures"),
                    );
                }
                Err(e) => eprintln!("Warning: failed to serialize {}: {e}", path.display()),
            }
        }
    }

    if fixtures.is_empty() {
        return Ok(());
    }

    // The venues directory the engine reads: the configured one, else the
    // default — no setting is needed for the default.
    let venues_dir = config_dir
        .join(venues_dir.unwrap_or_else(|| config::lighting::DEFAULT_VENUES_DIR.to_string()));
    // A new venue, by the one rule for new venue files: `inline_migrated`,
    // else the first of `inline_migrated_2`, `_3`… no venue file declares
    // and whose `<stem>.venue` is free.
    let (venue_name, venue_path) = (1u32..)
        .map(|n| match n {
            1 => "inline_migrated".to_string(),
            n => format!("inline_migrated_{n}"),
        })
        .find_map(|name| {
            use crate::lighting::files::{Kind, Refusal, claim_new};
            match claim_new(Kind::Venue, &venues_dir, &name, &[]) {
                Ok(claim) => Some(Ok((name, claim.path().to_path_buf()))),
                Err(Refusal::Declared { .. } | Refusal::Taken { .. }) => None,
                Err(refusal) => Some(Err(refusal)),
            }
        })
        .unwrap_or_else(|| unreachable!("the names run out only with the integers"))?;
    let shown = venue_path
        .strip_prefix(config_dir)
        .unwrap_or(&venue_path)
        .display()
        .to_string();
    plan.dirs_to_create.push(venues_dir);

    // Generate venue DSL; each value is "Type @ universe:channel".
    let mut lines = vec![format!("venue \"{venue_name}\" {{")];
    for (name, type_spec) in &fixtures {
        lines.push(format!("  fixture \"{}\" {}", name, type_spec));
    }
    lines.push("}".to_string());
    let venue_content = lines.join("\n") + "\n";

    plan.add_action(
        "Lighting",
        format!("Write {shown} ({} fixtures)", fixtures.len()),
    );
    plan.create(venue_path, venue_content);
    plan.add_action(
        "Lighting",
        "Clear inline fixtures (dmx.lighting.fixtures is retired)".to_string(),
    );
    Ok(())
}

/// Step D: Clear legacy top-level fields (they've already been normalized into profiles).
fn migrate_legacy_fields(player: &mut config::Player, plan: &mut MigrationPlan) {
    let cleared = player.clear_legacy_fields();
    if cleared.is_empty() {
        return;
    }
    plan.add_action(
        "Legacy Fields",
        format!("Clear legacy top-level fields ({})", cleared.join(", ")),
    );
}

/// The player's config at `path` brought to `player` by mtrack-core's
/// operations, so what the migration does not change, comments and all,
/// stays as written (decision 0402 of the hub); a new file when there is
/// none that reads.
fn config_text(
    path: &std::path::Path,
    player: &config::Player,
) -> Result<String, Box<dyn std::error::Error>> {
    let old = crate::util::read_to_string(path).ok();
    Ok(crate::config::store::brought_text(
        path,
        old.as_deref(),
        |old| mtrack_core::edit::config::bring(old, player),
        || mtrack_core::edit::config::new_file(player),
    )?)
}

/// A profile's file at `path` brought to `profile`, as [`config_text`]
/// brings the player's config; a new file when there is none.
fn profile_text(
    path: &std::path::Path,
    profile: &config::Profile,
) -> Result<String, Box<dyn std::error::Error>> {
    let old = crate::util::read_to_string(path).ok();
    Ok(crate::config::store::brought_text(
        path,
        old.as_deref(),
        |old| mtrack_core::edit::profile::bring(old, profile),
        || mtrack_core::edit::profile::new_file(profile),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Helper: create a temp dir with a config file and optional additional files.
    fn setup_migration(yaml: &str, extra_files: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("mtrack.yaml");
        std::fs::write(&config_path, yaml).unwrap();
        for (name, content) in extra_files {
            let file_path = dir.path().join(name);
            if let Some(parent) = file_path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&file_path, content).unwrap();
        }
        (dir, config_path)
    }

    #[test]
    fn test_migrate_profiles_to_dir() {
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles:
  - hostname: pi-a
    audio:
      device: device-a
      track_mappings:
        drums: [1]
  - hostname: pi-b
    audio:
      device: device-b
      track_mappings:
        drums: [11]
  - audio:
      device: fallback
      track_mappings:
        drums: [1]
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // Profile files should exist.
        assert!(dir.path().join("profiles/pi-a.yaml").exists());
        assert!(dir.path().join("profiles/pi-b.yaml").exists());
        assert!(dir.path().join("profiles/profile-3.yaml").exists());

        // Backup should exist.
        assert!(dir.path().join("mtrack.yaml.bak").exists());

        // Rewritten config should have profiles_dir set.
        let rewritten = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();
        assert!(rewritten.contains("profiles_dir"));
    }

    #[test]
    fn test_migrate_playlist_to_dir() {
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
playlist: my_playlist.yaml
"#,
            &[("my_playlist.yaml", "- song1\n- song2\n")],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // Playlist should be copied.
        assert!(dir.path().join("playlists/my_playlist.yaml").exists());
        let content =
            std::fs::read_to_string(dir.path().join("playlists/my_playlist.yaml")).unwrap();
        assert!(content.contains("song1"));

        // Original should be deleted.
        assert!(!dir.path().join("my_playlist.yaml").exists());

        // Config should have playlists_dir.
        let rewritten = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();
        assert!(rewritten.contains("playlists_dir"));
        assert!(!rewritten.contains("playlist: my_playlist"));
    }

    #[test]
    fn test_migrate_inline_fixtures() {
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles:
  - audio:
      device: device-a
      track_mappings:
        drums: [1]
    dmx:
      universes:
        - universe: 1
          name: main
      lighting:
        fixtures:
          par1: "GenericPar @ 1:1"
          mover1: "MovingHead @ 1:10"
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // Venue file should exist.
        let venue_path = dir.path().join("lighting/venues/inline_migrated.venue");
        assert!(venue_path.exists());

        let venue = std::fs::read_to_string(&venue_path).unwrap();
        assert!(venue.contains("venue \"inline_migrated\""));
        assert!(venue.contains("fixture \"mover1\" MovingHead @ 1:10"));
        assert!(venue.contains("fixture \"par1\" GenericPar @ 1:1"));
    }

    #[test]
    fn test_migrate_legacy_fields() {
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
audio:
  device: mock-device
track_mappings:
  click: [1]
midi:
  device: mock-midi
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // Profile should be created from legacy fields.
        assert!(dir.path().join("profiles").exists());

        // A profile file should exist with the legacy config.
        let profile_files: Vec<_> = std::fs::read_dir(dir.path().join("profiles"))
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(profile_files.len(), 1);

        // The profile should contain the device from the legacy config.
        let profile_content = std::fs::read_to_string(profile_files[0].path()).unwrap();
        assert!(profile_content.contains("mock-device"));

        // Config should have profiles_dir and not contain legacy device values.
        let rewritten = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();
        assert!(rewritten.contains("profiles_dir"));
        assert!(!rewritten.contains("mock-device"));
        assert!(!rewritten.contains("mock-midi"));
    }

    #[test]
    fn test_migrate_moves_a_top_level_status_events() {
        // The loader's warning tells the operator to move it, and the
        // migration used to leave it where it was.
        let (dir, _config_path) = setup_migration(
            "songs: songs\naudio:\n  device: mock-device\ntrack_mappings:\n  click: [1]\n\
             status_events:\n  off_events: []\n  idling_events: []\n  playing_events: []\n",
            &[],
        );
        migrate(dir.path().to_str().unwrap(), true).unwrap();
        let rewritten = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();
        assert!(!rewritten.contains("status_events"), "{rewritten}");
        let profile = std::fs::read_dir(dir.path().join("profiles"))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| std::fs::read_to_string(e.path()).unwrap())
            .next()
            .unwrap();
        assert!(profile.contains("status_events"), "{profile}");
    }

    #[test]
    fn test_migrate_moves_a_top_level_status_events_into_the_profiles_without() {
        // Beside profiles it is the status events of a profile with none, so
        // the migration moves it into those, not away.
        let (dir, _config_path) = setup_migration(
            "songs: songs\n\
             status_events:\n  off_events: []\n  idling_events: []\n  playing_events: []\n\
             profiles:\n  - hostname: stage\n    audio:\n      device: mock-device\n",
            &[],
        );
        migrate(dir.path().to_str().unwrap(), true).unwrap();
        let rewritten = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();
        assert!(!rewritten.contains("status_events"), "{rewritten}");
        let profile = std::fs::read_to_string(dir.path().join("profiles/stage.yaml")).unwrap();
        assert!(profile.contains("off_events"), "{profile}");
    }

    #[test]
    fn test_migrate_leaves_a_top_level_status_events_beside_a_profiles_dir() {
        // The profiles' own files are not rewritten, so it stays what a
        // profile with none of its own sends.
        let (dir, _config_path) = setup_migration(
            "songs: songs\nprofiles_dir: profiles/\n\
             status_events:\n  off_events: []\n  idling_events: []\n  playing_events: []\n",
            &[(
                "profiles/stage.yaml",
                "hostname: stage\naudio:\n  device: mock-device\n",
            )],
        );
        migrate(dir.path().to_str().unwrap(), true).unwrap();
        let rewritten = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();
        assert!(rewritten.contains("off_events"), "{rewritten}");
    }

    #[test]
    fn test_migrate_idempotent() {
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles:
  - hostname: pi-a
    audio:
      device: device-a
      track_mappings:
        drums: [1]
"#,
            &[],
        );

        // First migration.
        migrate(dir.path().to_str().unwrap(), true).unwrap();

        let config_after_first = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();

        // Second migration should be a no-op.
        migrate(dir.path().to_str().unwrap(), true).unwrap();

        let config_after_second = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();
        assert_eq!(config_after_first, config_after_second);
    }

    #[test]
    fn test_migrate_dry_run_no_writes() {
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles:
  - hostname: pi-a
    audio:
      device: device-a
      track_mappings:
        drums: [1]
"#,
            &[],
        );

        // Dry-run (default).
        migrate(dir.path().to_str().unwrap(), false).unwrap();

        // No profiles directory should be created.
        assert!(!dir.path().join("profiles").exists());

        // No backup file.
        assert!(!dir.path().join("mtrack.yaml.bak").exists());

        // Config should be unchanged.
        let config = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();
        assert!(config.contains("hostname: pi-a"));
    }

    #[test]
    fn test_migrate_nothing_to_do() {
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles_dir: profiles/
playlists_dir: playlists/
"#,
            &[],
        );

        // Create the required profiles dir (empty is ok).
        std::fs::create_dir_all(dir.path().join("profiles")).unwrap();

        // Should print nothing-to-do message and not error.
        migrate(dir.path().to_str().unwrap(), false).unwrap();

        // No backup created since nothing to do.
        assert!(!dir.path().join("mtrack.yaml.bak").exists());
    }

    #[test]
    fn test_migrate_backup_created() {
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles:
  - audio:
      device: device-a
      track_mappings:
        drums: [1]
"#,
            &[],
        );

        let original = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // Backup should contain the original config.
        let backup = std::fs::read_to_string(dir.path().join("mtrack.yaml.bak")).unwrap();
        assert_eq!(original, backup);
    }

    /// #671: a profile file already in the profiles directory is backed up
    /// before it is overwritten, and one there as `.yml` is the file the
    /// profile goes to, never a `.yaml` beside it.
    #[test]
    fn test_migrate_backs_up_existing_profile_files() {
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles:
  - hostname: pi-a
    audio:
      device: device-a
  - hostname: pi-b
    audio:
      device: device-b
"#,
            &[
                ("profiles/pi-a.yaml", "old a\n"),
                ("profiles/pi-b.yml", "old b\n"),
            ],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).ok();
        assert_eq!(read("profiles/pi-a.yaml.bak").as_deref(), Some("old a\n"));
        assert!(read("profiles/pi-a.yaml").unwrap().contains("device-a"));
        assert_eq!(read("profiles/pi-b.yml.bak").as_deref(), Some("old b\n"));
        assert!(read("profiles/pi-b.yml").unwrap().contains("device-b"));
        assert_eq!(read("profiles/pi-b.yaml"), None, "no second file for pi-b");
    }

    /// #671: the legacy playlist goes to the file the playlists directory
    /// has for its name (`set.yml` takes a `set.yaml`), backed up first.
    #[test]
    fn test_migrate_playlist_resolves_and_backs_up_the_existing_file() {
        let (dir, _config_path) = setup_migration(
            "songs: songs\nplaylist: set.yaml\n",
            &[("set.yaml", "- new\n"), ("playlists/set.yml", "- old\n")],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).ok();
        assert_eq!(read("playlists/set.yml").as_deref(), Some("- new\n"));
        assert_eq!(read("playlists/set.yml.bak").as_deref(), Some("- old\n"));
        assert_eq!(read("playlists/set.yaml"), None, "not beside set.yml");
        assert_eq!(read("set.yaml"), None);
    }

    /// A legacy playlist already in the playlists directory stays: nothing
    /// is copied over it, and it is not deleted.
    #[test]
    fn test_migrate_playlist_already_in_place_is_kept() {
        let (dir, _config_path) = setup_migration(
            "songs: songs\nplaylist: playlists/set.yaml\n",
            &[("playlists/set.yaml", "- song1\n")],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).ok();
        assert_eq!(read("playlists/set.yaml").as_deref(), Some("- song1\n"));
        assert_eq!(read("playlists/set.yaml.bak"), None);
    }

    /// #671: a venue named `inline_migrated` already there, and its file,
    /// are left alone: the fixtures go to a new venue with a free name.
    #[test]
    fn test_migrate_fixtures_take_a_free_venue_name() {
        let existing = "venue \"inline_migrated\" {\n}\n";
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
dmx:
  universes:
    - universe: 1
      name: main
  lighting:
    fixtures:
      par1: "GenericPar @ 1:1"
"#,
            &[
                ("lighting/venues/old.light", existing),
                (
                    "lighting/venues/inline_migrated_2.venue",
                    "venue \"Other\" {\n}\n",
                ),
            ],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        let venues = dir.path().join("lighting/venues");
        assert_eq!(
            std::fs::read_to_string(venues.join("old.light")).unwrap(),
            existing
        );
        let venue = std::fs::read_to_string(venues.join("inline_migrated_3.venue")).unwrap();
        assert!(
            venue.starts_with("venue \"inline_migrated_3\" {"),
            "{venue}"
        );
        assert!(
            venue.contains("fixture \"par1\" GenericPar @ 1:1"),
            "{venue}"
        );
        assert!(!venues.join("inline_migrated.venue").exists());
    }

    /// A backup never writes over an earlier one.
    #[test]
    fn test_migrate_backup_keeps_an_earlier_backup() {
        let (dir, _config_path) = setup_migration(
            "songs: songs\nplaylist: set.yaml\n",
            &[("set.yaml", "- a\n"), ("mtrack.yaml.bak", "earlier\n")],
        );
        let original = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
        assert_eq!(read("mtrack.yaml.bak"), "earlier\n");
        assert_eq!(read("mtrack.yaml.bak-2"), original);
    }

    /// The new venue is made before anything is rewritten: one refused
    /// (a file there by then) leaves every file to be rewritten as it was,
    /// with no backup taken.
    #[test]
    fn a_refused_new_file_leaves_the_rewrites_undone() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("pi.yaml");
        let venue = dir.path().join("inline_migrated.venue");
        std::fs::write(&profile, "fixtures: inline\n").unwrap();
        std::fs::write(&venue, "someone else's\n").unwrap();
        let mut plan = MigrationPlan::new();
        plan.overwrite(
            "Profiles",
            profile.clone(),
            Content::Text("stripped\n".into()),
        );
        plan.create(venue.clone(), "venue\n".into());

        assert!(plan.apply().is_err());
        assert_eq!(
            std::fs::read_to_string(&profile).unwrap(),
            "fixtures: inline\n"
        );
        assert_eq!(std::fs::read_to_string(&venue).unwrap(), "someone else's\n");
        assert!(!dir.path().join("pi.yaml.bak").exists(), "no backup taken");
    }

    /// A failure after the venue is made and the backups are taken names
    /// them, and the highest folder made: `lighting/`, not there before,
    /// made with `lighting/venues/`.
    #[test]
    fn a_failed_rewrite_names_the_files_made_and_backups_taken() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("pi.yaml");
        std::fs::write(&profile, "old\n").unwrap();
        let lighting = dir.path().join("lighting");
        let venues = lighting.join("venues");
        let venue = venues.join("inline_migrated.venue");
        let mut plan = MigrationPlan::new();
        plan.dirs_to_create.push(venues.clone());
        plan.create(venue.clone(), "venue\n".into());
        plan.overwrite("Profiles", profile.clone(), Content::Text("new\n".into()));
        // Copied from a file that is not there: the rewrite fails.
        plan.overwrite(
            "Profiles",
            dir.path().join("other.yaml"),
            Content::CopyOf(dir.path().join("missing.yaml")),
        );

        let error = plan.apply().unwrap_err().to_string();
        let backup = dir.path().join("pi.yaml.bak");
        assert!(
            error.contains(&format!(
                "(folders made: {}; files made: {}; backups taken: {})",
                lighting.display(),
                venue.display(),
                backup.display()
            )),
            "{error}"
        );
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "old\n");
    }

    #[test]
    fn test_resolve_config_path_directory() {
        // When given a directory, appends mtrack.yaml.
        let path = resolve_config_path("/some/dir");
        assert_eq!(path, PathBuf::from("/some/dir/mtrack.yaml"));
    }

    #[test]
    fn test_resolve_config_path_yaml_file() {
        let path = resolve_config_path("/some/dir/custom.yaml");
        assert_eq!(path, PathBuf::from("/some/dir/custom.yaml"));
    }

    #[test]
    fn test_resolve_config_path_yml_file() {
        let path = resolve_config_path("/some/dir/config.yml");
        assert_eq!(path, PathBuf::from("/some/dir/config.yml"));
    }

    #[test]
    fn test_migrate_playlist_missing_file() {
        // Playlist field set but file doesn't exist — should still migrate config
        // but skip the copy.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
playlist: nonexistent.yaml
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // playlists dir created but no file inside.
        assert!(dir.path().join("playlists").exists());
        assert!(!dir.path().join("playlists/nonexistent.yaml").exists());

        // Config should still be updated.
        let rewritten = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();
        assert!(rewritten.contains("playlists_dir"));
    }

    #[test]
    fn test_migrate_config_not_found() {
        let result = migrate("/nonexistent/path/to/project", false);
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("Config file not found"));
    }

    #[test]
    fn test_migrate_with_yaml_file_path() {
        // Pass a .yaml file path directly instead of a directory.
        let (dir, config_path) = setup_migration(
            r#"
songs: songs
profiles:
  - hostname: test-host
    audio:
      device: device-x
      track_mappings:
        drums: [1]
"#,
            &[],
        );

        migrate(config_path.to_str().unwrap(), true).unwrap();

        assert!(dir.path().join("profiles/test-host.yaml").exists());
        assert!(dir.path().join("mtrack.yaml.bak").exists());
    }

    #[test]
    fn test_migrate_profiles_dir_already_set_skips() {
        // When profiles_dir is already set, profile migration is skipped entirely.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles_dir: profiles/
profiles:
  - hostname: pi-a
    audio:
      device: device-a
      track_mappings:
        drums: [1]
"#,
            &[],
        );

        // Create the profiles dir so deserialize works.
        std::fs::create_dir_all(dir.path().join("profiles")).unwrap();

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // No profile files should be written (profiles_dir already set).
        let entries: Vec<_> = std::fs::read_dir(dir.path().join("profiles"))
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(entries.len(), 0);
    }

    #[test]
    fn test_migrate_no_profiles_skips() {
        // Config with no profiles at all — profile step should be a no-op.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), false).unwrap();

        // No profiles directory created.
        assert!(!dir.path().join("profiles").exists());
        // No backup since nothing to migrate.
        assert!(!dir.path().join("mtrack.yaml.bak").exists());
    }

    #[test]
    fn test_migrate_legacy_fixtures_from_dmx() {
        // Fixtures on legacy top-level dmx field (not in profiles).
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
audio:
  device: mock-device
track_mappings:
  click: [1]
dmx:
  universes:
    - universe: 1
      name: main
  lighting:
    fixtures:
      wash1: "GenericWash @ 1:20"
      spot1: "Spot @ 1:30"
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // Venue file should be created from legacy dmx fixtures.
        let venue_path = dir.path().join("lighting/venues/inline_migrated.venue");
        assert!(venue_path.exists());

        let venue = std::fs::read_to_string(&venue_path).unwrap();
        assert!(venue.contains("fixture \"spot1\" Spot @ 1:30"));
        assert!(venue.contains("fixture \"wash1\" GenericWash @ 1:20"));
    }

    #[test]
    fn test_migrate_fixtures_existing_venues_dir_preserved() {
        // A lighting config that names its venues directory keeps it, and
        // the migrated venue goes there, where the engine will read it.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles:
  - audio:
      device: device-a
      track_mappings:
        drums: [1]
    dmx:
      universes:
        - universe: 1
          name: main
      lighting:
        fixtures:
          par1: "GenericPar @ 1:1"
        directories:
          venues: custom/venues
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        assert!(
            dir.path()
                .join("custom/venues/inline_migrated.venue")
                .exists()
        );
        assert!(!dir.path().join("lighting/venues").exists());

        // The profile file should preserve the existing custom venues dir
        // (profiles are extracted to files, so the venues dir is in the profile).
        let profile_files: Vec<_> = std::fs::read_dir(dir.path().join("profiles"))
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(profile_files.len(), 1);
        let profile_content = std::fs::read_to_string(profile_files[0].path()).unwrap();
        assert!(
            profile_content.contains("custom/venues"),
            "profile should preserve existing venues dir, got:\n{}",
            profile_content
        );

        // Fixtures should be cleared from the profile.
        assert!(
            !profile_content.contains("GenericPar"),
            "fixtures should be cleared from profile"
        );
    }

    #[test]
    fn test_migrate_empty_fixtures_skips() {
        // Empty fixtures map — fixture step should be a no-op.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles:
  - audio:
      device: device-a
      track_mappings:
        drums: [1]
    dmx:
      universes:
        - universe: 1
          name: main
      lighting:
        fixtures: {}
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // No venue file should be created.
        assert!(!dir.path().join("lighting/venues").exists());
    }

    #[test]
    fn test_migrate_all_steps_combined() {
        // Config with inline profiles, legacy playlist, inline fixtures, and legacy fields.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
playlist: setlist.yaml
audio:
  device: my-interface
track_mappings:
  click: [1]
  cue: [2]
midi:
  device: my-midi
dmx:
  universes:
    - universe: 1
      name: main
  lighting:
    fixtures:
      par1: "GenericPar @ 1:1"
"#,
            &[("setlist.yaml", "- song_a\n- song_b\n")],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // Profiles extracted.
        assert!(dir.path().join("profiles").exists());
        let profile_files: Vec<_> = std::fs::read_dir(dir.path().join("profiles"))
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(profile_files.len(), 1);

        // Playlist copied.
        assert!(dir.path().join("playlists/setlist.yaml").exists());
        assert!(!dir.path().join("setlist.yaml").exists());

        // Venue file created.
        assert!(
            dir.path()
                .join("lighting/venues/inline_migrated.venue")
                .exists()
        );

        // Config rewritten with directory pointers.
        let rewritten = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();
        assert!(rewritten.contains("profiles_dir"));
        assert!(rewritten.contains("playlists_dir"));

        // Legacy values should not appear.
        assert!(!rewritten.contains("my-interface"));
        assert!(!rewritten.contains("my-midi"));

        // Backup exists.
        assert!(dir.path().join("mtrack.yaml.bak").exists());
    }

    #[test]
    fn test_migrate_absolute_playlist_path() {
        let dir = tempfile::tempdir().unwrap();
        let playlist_dir = tempfile::tempdir().unwrap();
        let abs_playlist = playlist_dir.path().join("abs_playlist.yaml");
        std::fs::write(&abs_playlist, "- song_x\n").unwrap();

        let config_path = dir.path().join("mtrack.yaml");
        std::fs::write(
            &config_path,
            format!(
                "songs: songs\nplaylist: {}\n",
                abs_playlist.to_str().unwrap()
            ),
        )
        .unwrap();

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // Playlist copied using original filename.
        assert!(dir.path().join("playlists/abs_playlist.yaml").exists());
        let content =
            std::fs::read_to_string(dir.path().join("playlists/abs_playlist.yaml")).unwrap();
        assert!(content.contains("song_x"));

        // Original should be deleted.
        assert!(!abs_playlist.exists());
    }

    #[test]
    fn test_migrate_resolve_config_path_existing_file() {
        // When the path points to an actual file, resolve_config_path returns it directly.
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("custom.yaml");
        std::fs::write(&config_path, "songs: songs\n").unwrap();

        let resolved = resolve_config_path(config_path.to_str().unwrap());
        assert_eq!(resolved, config_path);
    }

    #[test]
    fn test_migrated_config_round_trips() {
        // After migration, the rewritten config should be loadable by Player::deserialize.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles:
  - hostname: pi-a
    audio:
      device: device-a
      track_mappings:
        drums: [1]
        synth: [2]
    midi:
      device: midi-a
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // The migrated config with profiles_dir should deserialize successfully.
        let config_path = dir.path().join("mtrack.yaml");
        let player = config::Player::deserialize(&config_path).unwrap();

        // Should load profiles from the directory.
        let profiles = player.all_profiles();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].hostname(), Some("pi-a"));
        assert_eq!(
            profiles[0].audio_config().unwrap().audio().device(),
            "device-a"
        );
    }

    #[test]
    fn test_migrate_legacy_with_controllers() {
        // Legacy controller/controllers fields should be cleared.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
audio:
  device: mock-device
track_mappings:
  click: [1]
controllers:
  - kind: grpc
    port: 43234
  - kind: osc
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // Profile should contain the controllers.
        let profile_files: Vec<_> = std::fs::read_dir(dir.path().join("profiles"))
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(profile_files.len(), 1);
        let profile_content = std::fs::read_to_string(profile_files[0].path()).unwrap();
        assert!(profile_content.contains("grpc"));

        // Config should not contain the legacy controller values.
        let rewritten = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();
        assert!(!rewritten.contains("43234"));
    }

    #[test]
    fn test_migrate_legacy_with_trigger() {
        // Legacy trigger config should be normalized into profile and cleared.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
audio:
  device: mock-device
track_mappings:
  click: [1]
trigger:
  device: "UltraLite-mk5"
  inputs:
    - kind: audio
      channel: 1
      sample: "kick"
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // Profile should contain trigger config.
        let profile_files: Vec<_> = std::fs::read_dir(dir.path().join("profiles"))
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(profile_files.len(), 1);
        let profile_content = std::fs::read_to_string(profile_files[0].path()).unwrap();
        assert!(profile_content.contains("UltraLite"));

        // Config should not contain legacy trigger values.
        let rewritten = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();
        assert!(!rewritten.contains("UltraLite"));
    }

    #[test]
    fn test_migrate_legacy_sample_triggers() {
        // Legacy sample_triggers should be normalized and cleared.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
audio:
  device: mock-device
track_mappings:
  click: [1]
sample_triggers:
  - trigger:
      type: note_on
      channel: 1
      key: 60
      velocity: 127
    sample: kick
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // Profile should exist.
        assert!(dir.path().join("profiles").exists());

        // Config should not contain legacy sample_triggers values.
        let rewritten = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();
        assert!(!rewritten.contains("note_on"));
    }

    #[test]
    fn test_migrate_playlist_only() {
        // Only playlist needs migration, no profiles or fixtures.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles_dir: profiles/
playlist: show.yaml
"#,
            &[("show.yaml", "- intro\n- outro\n")],
        );

        std::fs::create_dir_all(dir.path().join("profiles")).unwrap();

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // Playlist migrated.
        assert!(dir.path().join("playlists/show.yaml").exists());
        assert!(!dir.path().join("show.yaml").exists());

        // No profiles directory changes (already set).
        let rewritten = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();
        assert!(rewritten.contains("playlists_dir"));
    }

    #[test]
    fn test_migrate_fixtures_only() {
        // Only fixtures need migration.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles_dir: profiles/
profiles:
  - audio:
      device: device-a
      track_mappings:
        drums: [1]
    dmx:
      universes:
        - universe: 1
          name: main
      lighting:
        fixtures:
          par1: "GenericPar @ 1:1"
"#,
            &[],
        );

        std::fs::create_dir_all(dir.path().join("profiles")).unwrap();
        std::fs::write(
            dir.path().join("profiles/host.yaml"),
            "audio:\n  device: device-a\n  track_mappings:\n    drums: [1]\ndmx:\n  universes:\n    - universe: 1\n      name: main\n  lighting:\n    fixtures:\n      par1: \"GenericPar @ 1:1\"\n",
        ).unwrap();

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // Venue file created.
        assert!(
            dir.path()
                .join("lighting/venues/inline_migrated.venue")
                .exists()
        );
    }

    #[test]
    fn test_migrate_preserves_songs_path() {
        // After migration, the songs path should be preserved.
        let (dir, _config_path) = setup_migration(
            r#"
songs: my_songs
profiles:
  - hostname: pi-a
    audio:
      device: device-a
      track_mappings:
        drums: [1]
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        let rewritten = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();
        assert!(rewritten.contains("my_songs"));
    }

    #[test]
    fn test_migrate_preserves_non_migrated_fields() {
        // Non-migrated fields like active_playlist and samples should survive.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
active_playlist: all_songs
samples:
  kick:
    file: kick.wav
    output_channels: [1, 2]
profiles:
  - audio:
      device: device-a
      track_mappings:
        drums: [1]
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        let rewritten = std::fs::read_to_string(dir.path().join("mtrack.yaml")).unwrap();
        assert!(rewritten.contains("all_songs"));
        assert!(rewritten.contains("kick"));
    }

    #[test]
    fn test_migrate_multiple_profiles_naming() {
        // Verify the naming convention: hostname-based and index-based.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles:
  - hostname: stage-left
    audio:
      device: device-a
      track_mappings:
        drums: [1]
  - audio:
      device: fallback-1
      track_mappings:
        drums: [1]
  - audio:
      device: fallback-2
      track_mappings:
        drums: [2]
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        assert!(dir.path().join("profiles/stage-left.yaml").exists());
        assert!(dir.path().join("profiles/profile-2.yaml").exists());
        assert!(dir.path().join("profiles/profile-3.yaml").exists());
    }

    #[test]
    fn test_resolve_config_path_non_yaml_extension() {
        // A non-yaml extension on a non-existent path appends mtrack.yaml
        // (the path isn't a file, so is_file() is false, extension check fails).
        let path = resolve_config_path("/some/dir/config.toml");
        assert_eq!(path, PathBuf::from("/some/dir/config.toml/mtrack.yaml"));
    }

    #[test]
    fn test_resolve_config_path_existing_non_yaml_file() {
        // An existing file with a non-yaml extension is returned as-is
        // (is_file() short-circuits the extension check).
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("config.toml");
        std::fs::write(&file_path, "songs: songs\n").unwrap();

        let resolved = resolve_config_path(file_path.to_str().unwrap());
        assert_eq!(resolved, file_path);
    }

    #[test]
    fn test_migrate_invalid_yaml() {
        // Invalid YAML should return an error from deserialize_raw.
        let (dir, _config_path) = setup_migration("this is not valid yaml: [[[", &[]);

        let result = migrate(dir.path().to_str().unwrap(), false);
        assert!(result.is_err());
    }

    #[test]
    fn test_migrate_explicit_empty_profiles() {
        // `profiles: []` is a valid config with an explicit empty list.
        // Should be a no-op (no profiles to extract).
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles: []
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), false).unwrap();

        // No profiles directory should be created.
        assert!(!dir.path().join("profiles").exists());
    }

    #[test]
    fn test_migrate_legacy_audio_device_string() {
        // Legacy `audio_device: "..."` (bare string) triggers migration.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
audio_device: my-card
track_mappings:
  click: [1]
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // Profile should be extracted.
        assert!(dir.path().join("profiles").exists());
        let profile_files: Vec<_> = std::fs::read_dir(dir.path().join("profiles"))
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(profile_files.len(), 1);
        let profile_content = std::fs::read_to_string(profile_files[0].path()).unwrap();
        assert!(profile_content.contains("my-card"));
    }

    #[test]
    fn test_migrate_legacy_midi_device_string() {
        // Legacy `midi_device: "..."` (bare string) triggers migration.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
midi_device: my-midi-port
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // Profile should contain the midi device.
        let profile_files: Vec<_> = std::fs::read_dir(dir.path().join("profiles"))
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(profile_files.len(), 1);
        let profile_content = std::fs::read_to_string(profile_files[0].path()).unwrap();
        assert!(profile_content.contains("my-midi-port"));
    }

    #[test]
    fn test_migrate_lighting_without_fixtures_key() {
        // Profile with lighting section but no fixtures key at all — should skip.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles:
  - audio:
      device: device-a
      track_mappings:
        drums: [1]
    dmx:
      universes:
        - universe: 1
          name: main
      lighting:
        current_venue: main_stage
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // No venue file should be created.
        assert!(!dir.path().join("lighting/venues").exists());
    }

    #[test]
    fn test_migrate_dmx_without_lighting() {
        // DMX configured but no lighting section at all.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles:
  - audio:
      device: device-a
      track_mappings:
        drums: [1]
    dmx:
      universes:
        - universe: 1
          name: main
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // No venue file should be created.
        assert!(!dir.path().join("lighting/venues").exists());
    }

    #[test]
    fn test_migrate_multi_profile_fixtures_cleared() {
        // Multiple profiles both have inline fixtures — verify both get cleared.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles:
  - hostname: pi-a
    audio:
      device: device-a
      track_mappings:
        drums: [1]
    dmx:
      universes:
        - universe: 1
          name: main
      lighting:
        fixtures:
          par1: "GenericPar @ 1:1"
  - hostname: pi-b
    audio:
      device: device-b
      track_mappings:
        drums: [11]
    dmx:
      universes:
        - universe: 2
          name: aux
      lighting:
        fixtures:
          mover1: "MovingHead @ 2:1"
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // Venue file created, with every profile's fixtures.
        let venue =
            std::fs::read_to_string(dir.path().join("lighting/venues/inline_migrated.venue"))
                .unwrap();
        assert!(
            venue.contains("fixture \"par1\" GenericPar @ 1:1"),
            "{venue}"
        );
        assert!(
            venue.contains("fixture \"mover1\" MovingHead @ 2:1"),
            "{venue}"
        );
        // And the result loads: nothing retired is left behind.
        crate::config::Player::deserialize(&dir.path().join("mtrack.yaml")).unwrap();

        // Both profile files should have fixtures cleared.
        let pi_a = std::fs::read_to_string(dir.path().join("profiles/pi-a.yaml")).unwrap();
        assert!(
            !pi_a.contains("GenericPar"),
            "fixtures should be cleared from pi-a profile"
        );

        let pi_b = std::fs::read_to_string(dir.path().join("profiles/pi-b.yaml")).unwrap();
        assert!(
            !pi_b.contains("MovingHead"),
            "fixtures should be cleared from pi-b profile"
        );
    }

    #[test]
    fn test_migrate_moves_inline_fixtures_out_of_profile_files() {
        // A profile file in profiles_dir that the loader now refuses: migrate
        // still reads it, moves its fixtures into a venue and rewrites it.
        let (dir, config_path) = setup_migration(
            "songs: songs\nprofiles_dir: profiles/\n",
            &[(
                "profiles/pi-a.yaml",
                "hostname: pi-a\naudio:\n  device: device-a\n  track_mappings:\n    drums: [1]\n\
                 dmx:\n  universes:\n    - universe: 1\n      name: main\n  lighting:\n    \
                 current_venue: house\n    fixtures:\n      emergency_light: \"Emergency @ 1:500\"\n",
            )],
        );
        assert!(crate::config::Player::deserialize(&config_path).is_err());

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        let venue =
            std::fs::read_to_string(dir.path().join("lighting/venues/inline_migrated.venue"))
                .unwrap();
        assert!(
            venue.contains("fixture \"emergency_light\" Emergency @ 1:500"),
            "{venue}"
        );
        let profile = std::fs::read_to_string(dir.path().join("profiles/pi-a.yaml")).unwrap();
        assert!(!profile.contains("emergency_light"), "{profile}");
        assert!(profile.contains("current_venue: house"), "{profile}");
        assert!(dir.path().join("profiles/pi-a.yaml.bak").exists());
        // It loads now.
        crate::config::Player::deserialize(&config_path).unwrap();
    }

    #[test]
    fn test_migrate_legacy_dmx_without_lighting_section() {
        // Legacy top-level DMX with universes but no lighting — fixtures step
        // should be skipped, but legacy fields should still be cleared.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
audio:
  device: mock-device
track_mappings:
  click: [1]
dmx:
  universes:
    - universe: 1
      name: main
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // No venue file.
        assert!(!dir.path().join("lighting/venues").exists());

        // Profile should exist with DMX config.
        let profile_files: Vec<_> = std::fs::read_dir(dir.path().join("profiles"))
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(profile_files.len(), 1);
    }

    #[test]
    fn test_migrate_playlists_dir_already_set_skips_playlist() {
        // When playlists_dir is already set but playlist field is also set,
        // playlist should still be migrated.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles_dir: profiles/
playlists_dir: playlists/
playlist: legacy.yaml
"#,
            &[("legacy.yaml", "- song1\n"), ("playlists/.gitkeep", "")],
        );

        std::fs::create_dir_all(dir.path().join("profiles")).unwrap();

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // Playlist should be copied.
        assert!(dir.path().join("playlists/legacy.yaml").exists());
        // Original deleted.
        assert!(!dir.path().join("legacy.yaml").exists());
    }

    #[test]
    fn test_migrate_venue_dsl_sorted_output() {
        // Verify fixtures in the venue file are sorted alphabetically by name.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles:
  - audio:
      device: device-a
      track_mappings:
        drums: [1]
    dmx:
      universes:
        - universe: 1
          name: main
      lighting:
        fixtures:
          zebra: "Z @ 1:100"
          alpha: "A @ 1:1"
          middle: "M @ 1:50"
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        let venue =
            std::fs::read_to_string(dir.path().join("lighting/venues/inline_migrated.venue"))
                .unwrap();

        // Verify sorted order: alpha < middle < zebra.
        let alpha_pos = venue.find("alpha").unwrap();
        let middle_pos = venue.find("middle").unwrap();
        let zebra_pos = venue.find("zebra").unwrap();
        assert!(alpha_pos < middle_pos);
        assert!(middle_pos < zebra_pos);
    }

    #[test]
    fn test_migrate_profile_content_valid_yaml() {
        // Extracted profile files should be valid YAML that can be deserialized.
        let (dir, _config_path) = setup_migration(
            r#"
songs: songs
profiles:
  - hostname: pi-a
    audio:
      device: device-a
      sample_rate: 48000
      track_mappings:
        drums: [1, 2]
        synth: [3, 4]
    midi:
      device: midi-a
    controllers:
      - kind: grpc
        port: 43234
"#,
            &[],
        );

        migrate(dir.path().to_str().unwrap(), true).unwrap();

        // The extracted profile should be valid YAML and round-trip as a Profile.
        let profile_path = dir.path().join("profiles/pi-a.yaml");
        let profile_yaml = std::fs::read_to_string(&profile_path).unwrap();
        assert!(profile_yaml.contains("pi-a"));
        assert!(profile_yaml.contains("device-a"));
        assert!(profile_yaml.contains("48000"));
        assert!(profile_yaml.contains("grpc"));
    }
}
