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

//! Mutable configuration store backed by a YAML file on disk.
//!
//! Wraps a `config::Player` in a `tokio::sync::RwLock`, supports optimistic
//! concurrency via a whole-config checksum, and persists every mutation
//! atomically to the original YAML file.

use std::path::PathBuf;

use tokio::sync::{RwLock, broadcast};
use tracing::warn;

use super::audio::Audio;
use super::controller::Controller;
use super::dmx::Dmx;
use super::error::ConfigError;
use super::midi::Midi;
use super::player::Player;
use super::profile::Profile;
use crate::util::to_yaml_string;
use crate::webui::config_io::staged_write;

/// A snapshot of the current configuration with its checksum.
///
/// The `yaml` field holds the exact serialized YAML string whose SHA-256
/// produces `checksum`. Consumers must use this string directly rather
/// than re-serializing `config`, because `HashMap` iteration order is
/// non-deterministic and a second serialization may produce different
/// key ordering — breaking the checksum invariant.
/// The config as YAML for serving to a client: an MCP controller's bearer
/// token shown as [`mtrack_core::config::controller::HIDDEN_TOKEN`], since
/// the config is read on unauthenticated surfaces. A write that sends the
/// placeholder back keeps the stored token (see `mutate_inner`).
pub fn outward_yaml(config: &Player) -> Result<String, ConfigError> {
    let mut outward = config.clone();
    outward.hide_tokens();
    to_yaml_string(&outward).map_err(|e| ConfigError::StoreSerialization(e.to_string()))
}

pub struct ConfigSnapshot {
    pub config: Player,
    /// The config as it is served to a client: its secrets hidden
    /// ([`outward_yaml`]). The checksum is the whole config's.
    pub yaml: String,
    pub checksum: String,
    /// Where the file was backed up when this save folded a legacy config
    /// into the profile layout ([`ConfigSnapshot::migration_note`]).
    pub migrated: Option<PathBuf>,
}

impl ConfigSnapshot {
    /// What a save's reply says when it folded a legacy config: that it
    /// did, and where the file as it was is.
    pub fn migration_note(&self) -> Option<String> {
        self.migrated.as_ref().map(|backup| {
            format!(
                "The config was in the legacy layout and is now in the profile layout; \
                 the file as it was is kept at {}",
                backup.display()
            )
        })
    }
}

impl std::fmt::Debug for ConfigSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigSnapshot")
            .field("checksum", &self.checksum)
            .finish()
    }
}

/// Mutable configuration store.
///
/// The store wraps the full `config::Player` in a `RwLock`. Every mutation
/// validates an expected checksum (optimistic concurrency), updates the
/// in-memory config, persists to disk atomically, and broadcasts a change
/// signal.
pub struct ConfigStore {
    inner: RwLock<Player>,
    path: PathBuf,
    change_tx: broadcast::Sender<()>,
    /// What each change is held to before it is saved, beyond the config's
    /// own validation ([`Self::set_change_check`]).
    change_check: parking_lot::RwLock<Option<ChangeCheck>>,
}

/// A check a change to the config must pass, given the config before and
/// after it: what the player holds every save to (the lighting layers its
/// shows use), whichever surface makes it.
pub type ChangeCheck =
    std::sync::Arc<dyn Fn(&Player, &Player) -> Result<(), ConfigError> + Send + Sync>;

/// A config section a surface updates whole from a JSON body, through
/// [`ConfigStore::update_section`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigSection {
    Audio,
    Midi,
    Dmx,
    Controllers,
}

impl ConfigSection {
    /// The section's name in the config.
    pub fn name(self) -> &'static str {
        match self {
            ConfigSection::Audio => "audio",
            ConfigSection::Midi => "midi",
            ConfigSection::Dmx => "dmx",
            ConfigSection::Controllers => "controllers",
        }
    }
}

/// A change to one hardware subsystem, applied to the profile this host
/// runs: a profile holds an `AudioConfig` (device settings plus this
/// machine's routing and gains), so the update is carried as a value and
/// applied by the profile rather than by the caller.
enum SubsystemUpdate {
    Audio(Option<Audio>),
    Midi(Option<Midi>),
    Dmx(Box<Option<Dmx>>),
    Controllers(Vec<Controller>),
}

impl SubsystemUpdate {
    /// Applies to a hardware profile, the source of truth once `profiles:` is
    /// present.
    fn apply_to_profile(self, profile: &mut Profile) {
        match self {
            SubsystemUpdate::Audio(audio) => profile.set_audio(audio),
            SubsystemUpdate::Midi(midi) => profile.set_midi(midi),
            SubsystemUpdate::Dmx(dmx) => profile.set_dmx(*dmx),
            SubsystemUpdate::Controllers(controllers) => profile.set_controllers(controllers),
        }
    }

    /// Whether it configures anything: a removal from a config with
    /// nothing configured changes nothing.
    fn sets_anything(&self) -> bool {
        match self {
            SubsystemUpdate::Audio(audio) => audio.is_some(),
            SubsystemUpdate::Midi(midi) => midi.is_some(),
            SubsystemUpdate::Dmx(dmx) => dmx.is_some(),
            SubsystemUpdate::Controllers(controllers) => !controllers.is_empty(),
        }
    }
}

/// Each profile serialized on its own, in declaration order.
///
/// Used both to detect which profiles an edit touched and as the exact bytes
/// written back to their files, so the comparison and the write can never
/// disagree about what changed.
fn serialized_profiles(config: &Player) -> Result<Vec<String>, ConfigError> {
    config
        .profile_list()
        .unwrap_or_default()
        .iter()
        .map(|p| to_yaml_string(p).map_err(|e| ConfigError::StoreSerialization(e.to_string())))
        .collect()
}

/// Computes a deterministic hex-encoded SHA-256 hash of a YAML string.
fn compute_checksum(yaml: &str) -> String {
    use sha2::{Digest, Sha256};
    // Keyed with a secret of this process's: the checksum is served beside
    // a config whose secrets are hidden (`outward_yaml`), and a plain hash
    // of the whole config would let a reader test guesses at a hidden token
    // against it, offline. A checksum is only compared within the run that
    // made it, so a key that changes with each start costs nothing.
    static KEY: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    let key = KEY.get_or_init(rand::random);
    let mut hasher = Sha256::new();
    hasher.update(key);
    hasher.update(yaml.as_bytes());
    mtrack_core::project::hex(&hasher.finalize())
}

impl ConfigStore {
    /// Creates a new ConfigStore wrapping an already-loaded config.
    pub fn new(config: Player, path: PathBuf) -> Self {
        let (change_tx, _) = broadcast::channel(16);
        Self {
            inner: RwLock::new(config),
            path,
            change_tx,
            change_check: parking_lot::RwLock::new(None),
        }
    }

    /// Holds every change from now on to `check`: each mutation, and each
    /// profile file a [`DiskWrite`] writes.
    pub fn set_change_check(&self, check: ChangeCheck) {
        *self.change_check.write() = Some(check);
    }

    /// Whether the change from `before` to `after` passes the change check.
    fn check_change(&self, before: &Player, after: &Player) -> Result<(), ConfigError> {
        let check = self.change_check.read().clone();
        check.map_or(Ok(()), |check| check(before, after))
    }

    /// Returns a snapshot of the current config with its checksum.
    #[cfg(test)]
    pub async fn read(&self) -> Result<ConfigSnapshot, ConfigError> {
        let guard = self.inner.read().await;
        let yaml =
            to_yaml_string(&*guard).map_err(|e| ConfigError::StoreSerialization(e.to_string()))?;
        let checksum = compute_checksum(&yaml);
        Ok(ConfigSnapshot {
            config: guard.clone(),
            yaml: outward_yaml(&guard)?,
            checksum,
            migrated: None,
        })
    }

    /// A clone of the current config, without waiting: `None` while a
    /// mutation holds the store. For a synchronous caller that can retry.
    pub fn try_read_config(&self) -> Option<Player> {
        self.inner.try_read().ok().map(|guard| guard.clone())
    }

    /// A clone of the current config, for a blocking thread (never one of
    /// the runtime's workers, where it panics).
    pub fn blocking_read_config(&self) -> Player {
        self.inner.blocking_read().clone()
    }

    /// Returns a clone of the current config.
    pub async fn read_config(&self) -> Player {
        self.inner.read().await.clone()
    }

    /// Re-reads the config from disk, including any profiles in `profiles_dir`,
    /// and replaces the in-memory copy.
    ///
    /// The file-based profile endpoints write YAML straight to `profiles_dir`,
    /// and `Player::reload_hardware` re-initialises from *this* copy — which
    /// `Player::deserialize` populated from those files at startup and which a
    /// later file write does not touch. Without this, saving a profile is
    /// written, acknowledged with a 200, followed by a hardware reload, and
    /// still has no effect until the process restarts: the reload rebuilds
    /// everything from the profile as it was at boot.
    ///
    /// That is what made a disabled trigger stay live — the checkbox wrote a
    /// profile with no trigger, and the reload built one anyway from the copy
    /// that still had it.
    pub async fn reload_from_disk(&self) -> Result<(), ConfigError> {
        self.lock_for_disk_write().await.reload().await
    }

    /// Holds off every mutation of the store while the caller writes a file
    /// the config is loaded from -- the main config, or a profile in
    /// `profiles_dir` -- until [`DiskWrite::reload`] has read it back in.
    ///
    /// A mutation persists the store's copy of those files, not what is on
    /// disk. One landing between a file written outside the store and the
    /// reload that follows it wrote the copy from before the save back over
    /// it, and the save, acknowledged, was lost. Held from before the write,
    /// the mutation waits, then finds its checksum stale against the reload.
    pub async fn lock_for_disk_write(&self) -> DiskWrite<'_> {
        DiskWrite {
            store: self,
            guard: self.inner.write().await,
        }
    }

    /// Returns the path to the on-disk config file.
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// Returns the serialized YAML and checksum without cloning the config.
    pub async fn read_yaml(&self) -> Result<(String, String), ConfigError> {
        let guard = self.inner.read().await;
        let yaml =
            to_yaml_string(&*guard).map_err(|e| ConfigError::StoreSerialization(e.to_string()))?;
        let checksum = compute_checksum(&yaml);
        Ok((outward_yaml(&guard)?, checksum))
    }

    /// Subscribes to change notifications.
    pub fn subscribe(&self) -> broadcast::Receiver<()> {
        self.change_tx.subscribe()
    }

    /// Applies a fallible mutation to the config. Like `mutate`, but the closure
    /// can return an error to abort the mutation.
    async fn try_mutate<F>(
        &self,
        expected_checksum: &str,
        mutate_fn: F,
    ) -> Result<ConfigSnapshot, ConfigError>
    where
        F: FnOnce(&mut Player) -> Result<(), ConfigError>,
    {
        self.mutate_inner(expected_checksum, |config| {
            mutate_fn(config)?;
            Ok(())
        })
        .await
    }

    /// Applies an infallible mutation to the config. The expected checksum is
    /// validated before mutation, and the config is persisted and broadcast after.
    async fn mutate<F>(
        &self,
        expected_checksum: &str,
        mutate_fn: F,
    ) -> Result<ConfigSnapshot, ConfigError>
    where
        F: FnOnce(&mut Player),
    {
        self.mutate_inner(expected_checksum, |config| {
            mutate_fn(config);
            Ok(())
        })
        .await
    }

    /// Core mutation implementation. Validates checksum, applies closure,
    /// persists to disk, and broadcasts.
    ///
    /// Note: blocking I/O (write_file) is performed under the write lock.
    /// This is acceptable because config mutations are rare, user-initiated
    /// operations — not on any hot path.
    async fn mutate_inner<F>(
        &self,
        expected_checksum: &str,
        mutate_fn: F,
    ) -> Result<ConfigSnapshot, ConfigError>
    where
        F: FnOnce(&mut Player) -> Result<(), ConfigError>,
    {
        let mut guard = self.inner.write().await;

        // Compute current checksum and validate.
        let current_yaml =
            to_yaml_string(&*guard).map_err(|e| ConfigError::StoreSerialization(e.to_string()))?;
        let current_checksum = compute_checksum(&current_yaml);

        if current_checksum != expected_checksum {
            return Err(ConfigError::StaleChecksum {
                expected: expected_checksum.to_string(),
                actual: current_checksum,
            });
        }

        // Snapshot the profiles before mutating, so persistence can tell which
        // profile files (if any) actually need rewriting.
        let profiles_before = serialized_profiles(&guard)?;

        // The whole config, kept so a mutation that cannot be written is undone
        // in memory too. Persistence rejects some edits (adding a profile to a
        // `profiles_dir` layout, for one), and a rejected edit that survived in
        // memory would be served to every reader and silently lost on the next
        // restart -- the same class of bug this change exists to fix.
        let rollback = guard.clone();

        // Apply the mutation.
        if let Err(e) = mutate_fn(&mut guard) {
            *guard = rollback;
            return Err(e);
        }

        // A bearer token a client was served hidden, and sent back as it
        // was served, keeps the token stored.
        if let Err(e) = guard.restore_tokens(&rollback) {
            *guard = rollback;
            return Err(ConfigError::Validation(e));
        }

        // Checked as the next start will check it. The running player took
        // a section on its own, so two MIDI controllers in one profile, say,
        // were written, applied, and then refused at the next load (#578).
        if let Err(e) = Self::validate(&guard).and_then(|()| self.check_change(&rollback, &guard)) {
            *guard = rollback;
            return Err(e);
        }

        let migrated = match self.fold_if_legacy(&mut guard) {
            Ok(migrated) => migrated,
            Err(e) => {
                *guard = rollback;
                return Err(e);
            }
        };

        // The checksum covers the whole in-memory config, including profiles
        // loaded from a directory. That is deliberate and independent of how
        // the config is split across files: it is what `read` hashes, so
        // optimistic concurrency stays consistent.
        let new_yaml =
            to_yaml_string(&*guard).map_err(|e| ConfigError::StoreSerialization(e.to_string()))?;
        let new_checksum = compute_checksum(&new_yaml);

        if let Err(e) = self.persist(&guard, &profiles_before) {
            *guard = rollback;
            Self::unfold(migrated);
            return Err(e);
        }
        self.folded(&migrated);

        // Broadcast change (ignore error if no receivers).
        let _ = self.change_tx.send(());

        Ok(ConfigSnapshot {
            config: guard.clone(),
            yaml: outward_yaml(&guard)?,
            checksum: new_checksum,
            migrated,
        })
    }

    /// Folds a legacy-layout mtrack.yaml into the profile layout before the
    /// save that writes it, the file backed up first (design/audit.md,
    /// #843): written as it was, a save would add `profiles:` beside the
    /// legacy keys, which that makes dead. Every write to the main config
    /// comes through here. Answers the backup when it folded: what the save,
    /// once written, says it did ([`Self::folded`]), and, when it could not
    /// be written, takes away ([`Self::unfold`]).
    fn fold_if_legacy(&self, config: &mut Player) -> Result<Option<PathBuf>, ConfigError> {
        if !config.is_legacy_layout() {
            return Ok(None);
        }
        let backup = crate::util::back_up(&self.path).map_err(|e| {
            ConfigError::StoreIo(format!(
                "the config is in the legacy layout, which this save moves to profiles, and \
                 it could not be backed up first: {e}"
            ))
        })?;
        config.fold_legacy();
        Ok(Some(backup))
    }

    /// Says a save that folded a legacy config ([`Self::fold_if_legacy`])
    /// was written.
    fn folded(&self, backup: &Option<PathBuf>) {
        if let Some(backup) = backup {
            tracing::info!(
                config = %self.path.display(),
                backup = %backup.display(),
                "Moved the legacy config into the profile layout"
            );
        }
    }

    /// Takes away the backup of a fold whose save could not be written: the
    /// config is as it was, and each retry would leave another.
    fn unfold(backup: Option<PathBuf>) {
        if let Some(backup) = backup
            && let Err(e) = std::fs::remove_file(&backup)
        {
            warn!(backup = %backup.display(), error = %e, "Could not remove the unused backup");
        }
    }

    /// Validates the whole config, as [`Player::deserialize`] does at load.
    fn validate(config: &Player) -> Result<(), ConfigError> {
        config
            .validate()
            .map_err(|errors| ConfigError::Validation(errors.join("; ")))
    }

    /// Writes the config to disk, respecting how it is split across files.
    ///
    /// With `profiles_dir`, the in-memory `profiles` list is a load-time copy
    /// of the files in that directory, and those files -- not the main config
    /// -- are what the loader reads. Serializing the whole `Player` back to
    /// `mtrack.yaml` therefore inlined a duplicate of every profile into the
    /// one file the layout exists to avoid, while the edit itself still had no
    /// effect. So the main config is written without the inline copy, and each
    /// profile that actually changed is written to the file it came from.
    ///
    /// Only changed profiles are rewritten. Rewriting all of them would drop
    /// the comments from files that had nothing to do with the edit.
    ///
    /// Leaves the config warnings remembered. Every write here is a typed
    /// change to a config already loaded, which cannot bring back a legacy
    /// top-level field, so it has nothing new to warn about; forgetting here
    /// made every playlist switch repeat every legacy warning. A legacy field
    /// comes back only through raw YAML, which is read back through
    /// [`DiskWrite::read_back`], and that forgets.
    fn persist(&self, config: &Player, profiles_before: &[String]) -> Result<(), ConfigError> {
        let Some(dir) = self.directory_profiles(config) else {
            return write_config(&self.path, config);
        };

        let profiles_after = serialized_profiles(config)?;
        if profiles_after.len() != profiles_before.len() {
            // Position in the list is what identifies a profile's file, so
            // adding or removing one has no unambiguous mapping. Refused rather
            // than guessed: the alternative is writing a profile into the file
            // that belongs to a different machine.
            return Err(ConfigError::Validation(format!(
                "cannot add or remove profiles while they are loaded from '{}'; edit the profile \
                 files in that directory instead",
                dir.display()
            )));
        }

        // The indices come from load time; this listing is from now. A file
        // added, removed or renamed in between shifts every index after it --
        // `00-new.yaml` sorts first and displaces the whole list -- so a
        // mismatched count means the mapping cannot be trusted and the write
        // would land in some other machine's profile.
        let files = super::player::list_profile_files(&dir)?;
        if files.len() != profiles_after.len() {
            return Err(ConfigError::Validation(format!(
                "'{}' now holds {} profile file(s) but {} were loaded; the directory changed \
                 underneath the running player, so profiles can no longer be matched to their \
                 files. Restart to pick up the new layout.",
                dir.display(),
                files.len(),
                profiles_after.len()
            )));
        }

        // The main config first. It is usually unchanged (a subsystem edit
        // lives entirely in a profile file), and doing it first means a failure
        // here leaves every profile file untouched rather than half-applied.
        // A failure *between* profile files can still split the write; that
        // needs a real two-phase commit, which this store does not have.
        let mut main = config.clone();
        if main.profile_list().is_some() {
            self.warn_if_dropping_inline_profiles();
        }
        *main.profiles_mut() = None;
        write_config(&self.path, &main)?;

        // In turn with the web UI's profile saves, which read a file to keep
        // what their editor does not send (#578).
        let _writing = crate::webui::api::profiles::PROFILE_WRITES
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let profiles = config.profile_list().unwrap_or_default();
        for (index, (before, after)) in profiles_before.iter().zip(&profiles_after).enumerate() {
            if before == after {
                continue;
            }
            if let Some(profile) = profiles.get(index) {
                write_profile(&files[index], profile)?;
            }
        }

        Ok(())
    }

    /// Warns when the main config still carries an inline `profiles:` block
    /// that is about to be dropped.
    ///
    /// With `profiles_dir` populated the loader replaces inline profiles with
    /// the directory's and warns that it ignored them, so by the time the store
    /// holds the config the inline block exists only in the file. Writing the
    /// config back therefore deletes it, and it cannot be reconstructed. That is
    /// the right content to write -- keeping a stale duplicate would be worse --
    /// but it removes something the operator wrote, so it is not done silently.
    fn warn_if_dropping_inline_profiles(&self) {
        let Ok(current) = crate::util::read_to_string(&self.path) else {
            return;
        };
        if current.lines().any(|l| l.trim_start() == "profiles:") {
            warn!(
                path = %self.path.display(),
                "removing the inline 'profiles:' block from the config: it was already ignored in \
                 favour of 'profiles_dir', and is not preserved across a config write"
            );
        }
    }

    /// The profiles directory, but only when it is actually supplying the
    /// profiles.
    ///
    /// `load_profiles_dir` keeps inline profiles as a fallback when the
    /// directory holds no YAML files, so a configured-but-empty directory must
    /// still persist inline -- otherwise the profiles would be stripped from
    /// the main config and nothing would be left to load.
    fn directory_profiles(&self, config: &Player) -> Option<PathBuf> {
        let dir = config.resolved_profiles_dir(&self.path)?;
        match super::player::list_profile_files(&dir) {
            Ok(files) if !files.is_empty() => Some(dir),
            _ => None,
        }
    }

    /// Updates the audio configuration.
    pub async fn update_audio(
        &self,
        audio: Option<Audio>,
        checksum: &str,
    ) -> Result<ConfigSnapshot, ConfigError> {
        self.update_subsystem(SubsystemUpdate::Audio(audio), checksum)
            .await
    }

    /// Updates the MIDI configuration.
    pub async fn update_midi(
        &self,
        midi: Option<Midi>,
        checksum: &str,
    ) -> Result<ConfigSnapshot, ConfigError> {
        self.update_subsystem(SubsystemUpdate::Midi(midi), checksum)
            .await
    }

    /// Updates the DMX configuration.
    pub async fn update_dmx(
        &self,
        dmx: Option<Dmx>,
        checksum: &str,
    ) -> Result<ConfigSnapshot, ConfigError> {
        self.update_subsystem(SubsystemUpdate::Dmx(Box::new(dmx)), checksum)
            .await
    }

    /// Updates `section` from its JSON form, as MCP, gRPC and the web API
    /// take it: `null` removes the audio, MIDI or DMX section; the
    /// controllers are a list. A body that is not the section's shape, or a
    /// section that does not validate, is a validation error.
    pub async fn update_section(
        &self,
        section: ConfigSection,
        body: serde_json::Value,
        checksum: &str,
    ) -> Result<ConfigSnapshot, ConfigError> {
        fn parse<T: serde::de::DeserializeOwned>(
            section: ConfigSection,
            body: serde_json::Value,
        ) -> Result<T, ConfigError> {
            serde_json::from_value(body).map_err(|e| {
                ConfigError::Validation(format!("invalid {} JSON: {e}", section.name()))
            })
        }
        fn valid<T>(
            section: Option<T>,
            validate: impl Fn(&T) -> Result<(), Vec<String>>,
        ) -> Result<Option<T>, ConfigError> {
            if let Some(section) = &section {
                validate(section).map_err(|errors| ConfigError::Validation(errors.join("; ")))?;
            }
            Ok(section)
        }
        let update = match section {
            ConfigSection::Audio => {
                SubsystemUpdate::Audio(valid(parse(section, body)?, Audio::validate)?)
            }
            ConfigSection::Midi => {
                SubsystemUpdate::Midi(valid(parse(section, body)?, Midi::validate)?)
            }
            ConfigSection::Dmx => {
                SubsystemUpdate::Dmx(Box::new(valid(parse(section, body)?, Dmx::validate)?))
            }
            ConfigSection::Controllers => SubsystemUpdate::Controllers(parse(section, body)?),
        };
        self.update_subsystem(update, checksum).await
    }

    /// Applies a subsystem update to wherever the loader will actually read it.
    ///
    /// `Player::normalize` makes `profiles` the source of truth and *discards*
    /// the top-level `audio`/`midi`/`dmx` blocks the moment `profiles:` is
    /// present, warning as it goes. Writing to the top level therefore produced
    /// a value that the served config showed, the checksum covered, and the
    /// next restart threw away -- silently, unless someone was reading logs.
    /// So the update goes to the active profile whenever there is one, and to
    /// the legacy top-level block only on a config that has no profiles at all.
    async fn update_subsystem(
        &self,
        update: SubsystemUpdate,
        checksum: &str,
    ) -> Result<ConfigSnapshot, ConfigError> {
        let hostname = super::hostname::resolve_hostname();
        self.try_mutate(checksum, |config| {
            if config.profile_list().is_some() {
                let profile = config.active_profile_mut(&hostname).ok_or_else(|| {
                    ConfigError::Validation(format!(
                        "no profile matches hostname '{hostname}', so there is nowhere to apply \
                         this update"
                    ))
                })?;
                update.apply_to_profile(profile);
            } else if update.sets_anything() {
                // Nothing configured yet: the update starts the one profile,
                // for any host. Written to the legacy top-level keys, it
                // would read back as the legacy layout, and the next save
                // would fold it (design/audit.md, #843).
                let mut profile = Profile::new(None, None, None, None);
                update.apply_to_profile(&mut profile);
                *config.profiles_mut() = Some(vec![profile]);
            }
            Ok(())
        })
        .await
    }

    /// Updates the controllers configuration.
    ///
    /// Routed through [`Self::update_subsystem`] like audio, MIDI and DMX,
    /// rather than writing the top-level `controllers` field. Everything that
    /// *reads* controllers — `init_hardware_async`, `reload_controllers` —
    /// takes them from the active profile, and `Player::normalize` discards the
    /// top-level list whenever profiles are present, which after normalization
    /// is always. Writing there returned a fresh checksum, persisted a value,
    /// reloaded, changed nothing, and lost the value on the next restart.
    pub async fn update_controllers(
        &self,
        controllers: Vec<Controller>,
        checksum: &str,
    ) -> Result<ConfigSnapshot, ConfigError> {
        self.update_subsystem(SubsystemUpdate::Controllers(controllers), checksum)
            .await
    }

    /// Updates the inline sample definitions.
    pub async fn update_samples(
        &self,
        samples: std::collections::HashMap<String, super::samples::SampleDefinition>,
        max_sample_voices: Option<u32>,
        checksum: &str,
    ) -> Result<ConfigSnapshot, ConfigError> {
        self.mutate(checksum, |config| {
            config.set_samples(samples);
            config.set_max_sample_voices(max_sample_voices);
        })
        .await
    }

    /// Updates the player-wide metronome defaults.
    pub async fn update_metronome(
        &self,
        metronome: Option<super::player::MetronomeDefaults>,
        checksum: &str,
    ) -> Result<ConfigSnapshot, ConfigError> {
        self.mutate(checksum, |config| {
            config.set_metronome(metronome.clone());
        })
        .await
    }

    /// Adds a profile.
    pub async fn add_profile(
        &self,
        profile: Profile,
        checksum: &str,
    ) -> Result<ConfigSnapshot, ConfigError> {
        self.mutate(checksum, |config| {
            let profiles = config.profiles_mut();
            match profiles {
                Some(list) => list.push(profile),
                None => *profiles = Some(vec![profile]),
            }
        })
        .await
    }

    /// Updates a profile at the given index.
    pub async fn update_profile(
        &self,
        index: usize,
        profile: Profile,
        checksum: &str,
    ) -> Result<ConfigSnapshot, ConfigError> {
        self.try_mutate(checksum, |config| {
            let list = config
                .profiles_mut()
                .as_mut()
                .ok_or(ConfigError::InvalidProfileIndex { index, len: 0 })?;
            if index >= list.len() {
                return Err(ConfigError::InvalidProfileIndex {
                    index,
                    len: list.len(),
                });
            }
            let cleared = list[index].cleared_sections(&profile);
            if !cleared.is_empty() {
                warn!(
                    index,
                    hostname = profile.hostname().unwrap_or("<any>"),
                    sections = cleared.join(", "),
                    "profile update removes populated section(s)"
                );
            }
            // The file it was loaded from stays its own: the status links
            // the running profile by it (`hardware.profile_file`).
            let mut profile = profile;
            profile.set_source_file(list[index].source_file().map(String::from));
            list[index] = profile;
            Ok(())
        })
        .await
    }

    /// The profile a whole-profile update of `index` with `body` means,
    /// per [`Profile::from_update`]: sections `body` leaves out keep the
    /// current profile's values. The caller still passes the checksum it read
    /// at, so a profile that changed in between is refused by the update.
    pub async fn profile_from_update(
        &self,
        index: usize,
        body: serde_json::Value,
    ) -> Result<Profile, ConfigError> {
        let guard = self.inner.read().await;
        let current = guard.profile_list().and_then(|list| list.get(index));
        Profile::from_update(current, body)
            .map_err(|e| ConfigError::Validation(format!("invalid profile: {e}")))
    }

    /// Removes a profile at the given index.
    pub async fn remove_profile(
        &self,
        index: usize,
        checksum: &str,
    ) -> Result<ConfigSnapshot, ConfigError> {
        self.try_mutate(checksum, |config| {
            let list = config
                .profiles_mut()
                .as_mut()
                .ok_or(ConfigError::InvalidProfileIndex { index, len: 0 })?;
            if index >= list.len() {
                return Err(ConfigError::InvalidProfileIndex {
                    index,
                    len: list.len(),
                });
            }
            list.remove(index);
            Ok(())
        })
        .await
    }

    /// Sets the per-track gains on the active profile (first profile whose
    /// hostname matches or that has no hostname constraint) and persists them.
    /// Called internally when gains change at runtime, not from the config
    /// editor UI, so no checksum is required (same model as
    /// `set_active_playlist`): the mutation runs under the store's write
    /// lock, and a config-editor save racing it gets a StaleChecksum
    /// rejection plus a `config_changed` broadcast to re-pull.
    ///
    /// When profiles are loaded from `profiles_dir`, the owning profile file
    /// is rewritten (inline profiles in the main config are ignored at load
    /// time in that layout). Rewriting a profile file drops YAML comments.
    pub async fn set_track_gains(
        &self,
        hostname: &str,
        gains: indexmap::IndexMap<String, f32>,
    ) -> Result<(), ConfigError> {
        let mut guard = self.inner.write().await;
        let rollback = guard.clone();

        // Update the in-memory active profile so subsequent reads are current.
        let profile = guard.active_profile_mut(hostname).ok_or_else(|| {
            ConfigError::Validation(format!("no profile matches hostname '{}'", hostname))
        })?;
        let audio = profile.audio_config_mut().ok_or_else(|| {
            ConfigError::Validation("active profile has no audio config".to_string())
        })?;
        audio.set_track_gains(gains.clone());
        // A gain the next load would refuse is not written either.
        if let Err(e) = Self::validate(&guard) {
            *guard = rollback;
            return Err(e);
        }
        let migrated = match self.fold_if_legacy(&mut guard) {
            Ok(migrated) => migrated,
            Err(e) => {
                *guard = rollback;
                return Err(e);
            }
        };

        // `directory_profiles` rather than `resolved_profiles_dir`: a
        // configured-but-empty directory falls back to inline profiles at load
        // time, and looking for an owning file in it would fail with "no
        // profile file matches" on a config that loaded perfectly well.
        // A gain that could not be written is not served from memory either:
        // it would be lost at the next start, and the checksum would have
        // moved under the operator's next save.
        let written = if let Some(dir) = self.directory_profiles(&guard) {
            persist_gains_to_profile_file(&dir, hostname, &gains)
        } else {
            write_config(&self.path, &guard)
        };
        if let Err(e) = written {
            *guard = rollback;
            Self::unfold(migrated);
            return Err(e);
        }
        self.folded(&migrated);

        let _ = self.change_tx.send(());
        Ok(())
    }

    /// Sets the active playlist name without requiring a checksum.
    /// This is called internally when switching playlists, not from the
    /// config editor UI, so optimistic concurrency isn't needed.
    ///
    /// Goes through [`ConfigStore::persist`] like every other write. Writing
    /// the whole `Player` directly would inline a copy of every directory-loaded
    /// profile into the main config -- the same corruption this store was fixed
    /// to stop, on a path an operator hits every time they change playlist.
    pub async fn set_active_playlist(&self, name: String) -> Result<(), ConfigError> {
        let mut guard = self.inner.write().await;
        // The profiles are untouched here, so this is only ever "nothing
        // changed" and no profile file is rewritten.
        let profiles_before = serialized_profiles(&guard)?;
        let rollback = guard.clone();
        guard.set_active_playlist(name);
        let migrated = match self.fold_if_legacy(&mut guard) {
            Ok(migrated) => migrated,
            Err(e) => {
                *guard = rollback;
                return Err(e);
            }
        };
        // A choice that could not be written is not served from memory
        // either: it would be lost at the next start, and the checksum would
        // have moved under the operator's next save.
        if let Err(e) = self.persist(&guard, &profiles_before) {
            *guard = rollback;
            Self::unfold(migrated);
            return Err(e);
        }
        self.folded(&migrated);
        let _ = self.change_tx.send(());
        Ok(())
    }
}

/// The store held for a write of its files outside it, from
/// [`ConfigStore::lock_for_disk_write`]. Dropped without a reload, it lets
/// go with the store as it was, for a write that did not happen.
pub struct DiskWrite<'a> {
    store: &'a ConfigStore,
    guard: tokio::sync::RwLockWriteGuard<'a, Player>,
}

impl DiskWrite<'_> {
    /// Whether the change from the config as it is to `after` passes the
    /// store's change check: what a write of the files under this lock is
    /// held to before it writes, as a mutation is.
    pub fn check(&self, after: &Player) -> Result<(), ConfigError> {
        self.store.check_change(&self.guard, after)
    }

    /// The config file the store reads.
    pub fn config_path(&self) -> &std::path::Path {
        &self.store.path
    }

    /// Re-reads the config from disk into the store, and lets go of it.
    pub async fn reload(mut self) -> Result<(), ConfigError> {
        self.read_back().await?;
        self.release();
        Ok(())
    }

    /// Reads the config from disk into the store, still held.
    async fn read_back(&mut self) -> Result<(), ConfigError> {
        // Read under the lock, never before it: a mutation committing between
        // a read and the swap would be overwritten in memory by the older
        // copy, and the next persist would write that copy back over its file.
        let path = self.store.path.clone();
        // Written to disk under this lock: a new config, which gives its own
        // warnings even where the last one gave them.
        super::player::forget_config_warnings();
        let config = tokio::task::spawn_blocking(move || Player::deserialize(&path))
            .await
            .map_err(|e| ConfigError::StoreSerialization(e.to_string()))??;
        *self.guard = config;
        Ok(())
    }

    /// Lets go of the store, with what was read back in it.
    fn release(self) {
        let DiskWrite { store, guard } = self;
        drop(guard);
        // Ignored deliberately: no subscribers is normal.
        let _ = store.change_tx.send(());
    }
}

/// Persists track gains into the profile file inside `dir` that owns the
/// active profile: files are visited in the same sorted order used at load
/// time, and the first profile matching the hostname rule wins.
fn persist_gains_to_profile_file(
    dir: &std::path::Path,
    hostname: &str,
    gains: &indexmap::IndexMap<String, f32>,
) -> Result<(), ConfigError> {
    let yaml_paths = super::player::list_profile_files(dir)?;

    // Held from reading the file to writing it back, as the web UI's profile
    // saves hold it, or a save between the two would be lost (#578).
    let _writing = crate::webui::api::profiles::PROFILE_WRITES
        .lock()
        .unwrap_or_else(|e| e.into_inner());

    // A parse failure aborts (matching load behavior) rather than skipping:
    // skipping an unparseable file could write the gains into the wrong
    // profile when the broken file is the active profile's.
    for path in &yaml_paths {
        let mut profile = crate::util::yaml_source(path)
            .and_then(|source| config::Config::builder().add_source(source).build())
            .and_then(|c| c.try_deserialize::<Profile>())
            .map_err(|source| ConfigError::ProfileParse {
                path: path.clone(),
                source,
            })?;

        let matches = match profile.hostname() {
            Some(h) => h == hostname,
            None => true,
        };
        if !matches {
            continue;
        }

        let audio = profile.audio_config_mut().ok_or_else(|| {
            ConfigError::Validation("active profile has no audio config".to_string())
        })?;
        audio.set_track_gains(gains.clone());

        write_profile(path, &profile)?;
        return Ok(());
    }

    Err(ConfigError::Validation(format!(
        "no profile file in {} matches hostname '{}'",
        dir.display(),
        hostname
    )))
}

fn write_config(path: &std::path::Path, value: &Player) -> Result<(), ConfigError> {
    write_brought(
        path,
        |old| mtrack_core::edit::config::bring(old, value),
        || mtrack_core::edit::config::new_file(value),
    )
}

/// The profile file at `path` brought to `value`, as [`write_config`] brings
/// the player's config.
fn write_profile(path: &std::path::Path, value: &Profile) -> Result<(), ConfigError> {
    write_brought(
        path,
        |old| mtrack_core::edit::profile::bring(old, value),
        || mtrack_core::edit::profile::new_file(value),
    )
}

fn write_brought<E: std::fmt::Display>(
    path: &std::path::Path,
    bring: impl FnOnce(&str) -> Result<String, E>,
    new_file: impl FnOnce() -> Result<String, E>,
) -> Result<(), ConfigError> {
    let old = crate::util::read_to_string(path).ok();
    let text = brought_text(path, old.as_deref(), bring, new_file)
        .map_err(|e| ConfigError::StoreSerialization(e.to_string()))?;
    if old.as_deref() == Some(text.as_str()) {
        return Ok(());
    }
    staged_write(path, &text).map_err(ConfigError::StoreIo)
}

/// A project's file, `old` as it is at `path` (none when there is none),
/// brought to its new value by mtrack-core's operations (`bring`), so what
/// does not change stays as written, comments and all (decision 0402 of the
/// mtrack hub). Written anew (`new_file`) when there is no file, or when the
/// operations cannot bring this one, which is said: its comments, and keys
/// mtrack does not know, are not kept then.
pub(crate) fn brought_text<E: std::fmt::Display>(
    path: &std::path::Path,
    old: Option<&str>,
    bring: impl FnOnce(&str) -> Result<String, E>,
    new_file: impl FnOnce() -> Result<String, E>,
) -> Result<String, E> {
    let Some(old) = old else {
        return new_file();
    };
    bring(old).or_else(|e| {
        tracing::warn!(
            "{}: written anew, its comments and unknown keys not kept, as it could not be edited in place: {e}",
            path.display()
        );
        new_file()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn make_player(yaml: &str) -> Player {
        let mut temp = tempfile::NamedTempFile::with_suffix(".yaml").unwrap();
        temp.write_all(yaml.as_bytes()).unwrap();
        Player::deserialize(temp.path()).unwrap()
    }

    fn basic_yaml() -> &'static str {
        r#"
songs: songs
profiles:
  - audio:
      device: mock-device
      track_mappings:
        click: [1]
"#
    }

    /// A `Midi` with `beat_clock` and `persist_tempo` set, which `Midi::new`
    /// cannot express.
    fn midi_with_persist(device: &str) -> Midi {
        config::Config::builder()
            .add_source(config::File::from_str(
                &format!("device: {device}\nbeat_clock: true\npersist_tempo: true\n"),
                config::FileFormat::Yaml,
            ))
            .build()
            .and_then(|c| c.try_deserialize())
            .unwrap()
    }

    /// A write changes only what it changes: the rest of the file, its
    /// comments with it, is as it was written, as mtrack-core's operations
    /// bring it (decision 0402 of the mtrack hub). It was rewritten whole.
    #[tokio::test]
    async fn a_write_keeps_the_rest_of_the_file_and_its_comments() {
        let yaml = "# Where the songs are.\nsongs: songs # beside this file\n\n# The set we open with.\nactive_playlist: playlist\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, yaml).unwrap();
        let player = Player::deserialize(&path).unwrap();
        let store = ConfigStore::new(player, path.clone());
        store
            .set_active_playlist("Brimming Horn".to_string())
            .await
            .unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            written,
            "# Where the songs are.\nsongs: songs # beside this file\n\n# The set we open with.\nactive_playlist: Brimming Horn\n"
        );
    }

    /// A subsystem update must reach the profile that owns the setting, not the
    /// top-level block the loader discards once `profiles:` is present.
    #[tokio::test]
    async fn update_midi_inline_profiles_reaches_the_active_profile() {
        let yaml = "songs: songs\nprofiles:\n  - audio:\n      device: a\n      track_mappings:\n        click: [1]\n    midi:\n      device: old-midi\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, yaml).unwrap();
        let player = Player::deserialize(&path).unwrap();

        let store = ConfigStore::new(player, path.clone());
        let snap = store.read().await.unwrap();
        store
            .update_midi(Some(midi_with_persist("new-midi")), &snap.checksum)
            .await
            .unwrap();

        // The value has to survive a full reload, which is what the player does
        // on restart.
        let mut reloaded = Player::deserialize(&path).unwrap();
        let profile = reloaded
            .active_profile_mut(&super::super::hostname::resolve_hostname())
            .expect("a hostname-less profile matches every host");
        let midi = profile.midi().expect("the update must land on the profile");
        assert_eq!(midi.device(), "new-midi");
        assert!(midi.persist_tempo(), "persist_tempo was discarded");
    }

    /// Controllers must land on the active profile, like every other subsystem.
    ///
    /// They used to be written to the top-level `controllers` field, which
    /// nothing reads once profiles exist — `init_hardware_async` and
    /// `reload_controllers` both take them from the active profile, and
    /// `normalize` discards the top-level list. An `UpdateControllers` call
    /// therefore returned a fresh checksum, persisted a value, reloaded,
    /// changed nothing, and lost the value on the next restart.
    #[tokio::test]
    async fn update_controllers_reaches_the_active_profile() {
        let yaml = "songs: songs\nprofiles:\n  - audio:\n      device: a\n      track_mappings:\n        click: [1]\n    controllers:\n      - kind: grpc\n        port: 1111\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, yaml).unwrap();
        let player = Player::deserialize(&path).unwrap();

        let store = ConfigStore::new(player, path.clone());
        let snap = store.read().await.unwrap();
        store
            .update_controllers(
                vec![Controller::Grpc(super::super::GrpcController::new(2222))],
                &snap.checksum,
            )
            .await
            .unwrap();

        // Survives a full reload, which is what the player does on restart.
        let mut reloaded = Player::deserialize(&path).unwrap();
        let profile = reloaded
            .active_profile_mut(&super::super::hostname::resolve_hostname())
            .expect("a hostname-less profile matches every host");
        let ports: Vec<u16> = profile
            .controllers()
            .iter()
            .filter_map(|c| match c {
                Controller::Grpc(g) => Some(g.port()),
                _ => None,
            })
            .collect();
        assert_eq!(
            ports,
            vec![2222],
            "the update did not reach the profile, so nothing reads it"
        );
    }

    /// A gain that validates but cannot be written is rolled back: kept in
    /// memory, the store served gains the file did not have, lost at the
    /// next restart.
    #[tokio::test]
    async fn track_gains_that_cannot_be_written_are_rolled_back() {
        let yaml = "songs: songs\nprofiles:\n  - audio:\n      device: a\n      track_mappings:\n        click: [1]\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, yaml).unwrap();
        let player = Player::deserialize(&path).unwrap();
        // Its directory is gone, so the write fails.
        let store = ConfigStore::new(player, dir.path().join("gone").join("config.yaml"));
        let before = store.read().await.unwrap().checksum;
        let mut gains = indexmap::IndexMap::new();
        gains.insert("click".to_string(), -6.0f32);
        let result = store.set_track_gains("anyhost", gains).await;
        assert!(result.is_err(), "the write did not fail");
        assert_eq!(
            store.read().await.unwrap().checksum,
            before,
            "a gain that was never written is served from memory"
        );
    }

    /// A store mutation is checked as the next load checks it. A second
    /// MIDI controller, through `update_controllers` or a profile, was
    /// written and applied, and the config then failed to load. It is
    /// refused, and neither the file nor the store changes.
    #[tokio::test]
    async fn a_mutation_the_next_load_would_refuse_is_not_written() {
        let yaml = "songs: songs\nprofiles:\n  - audio:\n      device: a\n      track_mappings:\n        click: [1]\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, yaml).unwrap();
        let player = Player::deserialize(&path).unwrap();
        let store = ConfigStore::new(player, path.clone());
        let snap = store.read().await.unwrap();
        let midi = || {
            Controller::Midi(super::super::MidiController::new(
                super::super::midi::note_on(16, 0, 127),
                super::super::midi::note_on(16, 1, 127),
                super::super::midi::note_on(16, 2, 127),
                super::super::midi::note_on(16, 3, 127),
                super::super::midi::note_on(16, 4, 127),
                super::super::midi::note_on(16, 5, 127),
            ))
        };
        let mut two_midi = Profile::new(None, None, None, None);
        two_midi.set_controllers(vec![midi(), midi()]);

        let refusals = [
            store
                .update_controllers(vec![midi(), midi()], &snap.checksum)
                .await,
            store.add_profile(two_midi.clone(), &snap.checksum).await,
            store.update_profile(0, two_midi, &snap.checksum).await,
        ];
        for refused in refusals {
            let e = refused.expect_err("a second MIDI controller was accepted");
            assert!(
                matches!(&e, ConfigError::Validation(m) if m.contains("only one can watch")),
                "{e}"
            );
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), yaml);
        assert_eq!(store.read().await.unwrap().checksum, snap.checksum);
        Player::deserialize(&path).expect("the config still loads");
    }

    /// As `update_controllers_reaches_the_active_profile`, on a
    /// `profiles_dir` layout: the owning file is rewritten and the main
    /// config is not turned into an inline copy of the directory.
    #[tokio::test]
    async fn update_midi_profiles_dir_writes_the_owning_profile_file() {
        let dir = tempfile::tempdir().unwrap();
        let profiles_dir = dir.path().join("profiles");
        std::fs::create_dir(&profiles_dir).unwrap();

        let main_yaml = "songs: songs\nprofiles_dir: profiles\n";
        let main_path = dir.path().join("config.yaml");
        std::fs::write(&main_path, main_yaml).unwrap();
        std::fs::write(
            profiles_dir.join("01-only.yaml"),
            "kind: hardware_profile\naudio:\n  device: a\n  track_mappings:\n    click: [1]\nmidi:\n  device: old-midi\n",
        )
        .unwrap();

        let player = Player::deserialize(&main_path).unwrap();
        let store = ConfigStore::new(player, main_path.clone());
        let snap = store.read().await.unwrap();
        store
            .update_midi(Some(midi_with_persist("new-midi")), &snap.checksum)
            .await
            .unwrap();

        let profile_after = std::fs::read_to_string(profiles_dir.join("01-only.yaml")).unwrap();
        assert!(
            profile_after.contains("persist_tempo: true"),
            "the profile file that owns this setting was not updated: {profile_after}"
        );

        // The directory is the source of truth, so the main config must not be
        // rewritten with the profiles inlined -- that collapses a multi-file
        // layout into one file and silently changes which profiles load.
        let main_after = std::fs::read_to_string(&main_path).unwrap();
        assert!(
            main_after.contains("profiles_dir:"),
            "profiles_dir was dropped from the main config: {main_after}"
        );
        assert!(
            !main_after.contains("old-midi") && !main_after.contains("new-midi"),
            "the profiles were inlined into the main config: {main_after}"
        );

        let mut reloaded = Player::deserialize(&main_path).unwrap();
        let profile = reloaded
            .active_profile_mut(&super::super::hostname::resolve_hostname())
            .unwrap();
        assert!(profile.midi().unwrap().persist_tempo());
    }

    /// Position in the profile list is what identifies a profile's file, so
    /// adding one through this API has no unambiguous destination. It must be
    /// refused outright rather than half-applied.
    #[tokio::test]
    async fn add_profile_is_refused_on_a_profiles_dir_layout() {
        let dir = tempfile::tempdir().unwrap();
        let profiles_dir = dir.path().join("profiles");
        std::fs::create_dir(&profiles_dir).unwrap();
        let main_yaml = "songs: songs\nprofiles_dir: profiles\n";
        let main_path = dir.path().join("config.yaml");
        std::fs::write(&main_path, main_yaml).unwrap();
        std::fs::write(
            profiles_dir.join("01-only.yaml"),
            "kind: hardware_profile\naudio:\n  device: a\n  track_mappings:\n    click: [1]\n",
        )
        .unwrap();

        let player = Player::deserialize(&main_path).unwrap();
        let store = ConfigStore::new(player, main_path.clone());
        let snap = store.read().await.unwrap();

        let added = Profile::new(Some("new-host".to_string()), None, None, None);
        let err = store.add_profile(added, &snap.checksum).await.unwrap_err();
        assert!(
            matches!(err, ConfigError::Validation(_)),
            "expected a validation error, got {err:?}"
        );

        // Refused means refused: the in-memory config must not keep the profile
        // that could not be written, or readers would see an edit that vanishes
        // on restart.
        let after = store.read_config().await;
        assert_eq!(
            after.profile_list().map(|p| p.len()),
            Some(1),
            "the rejected profile was left in memory"
        );
        let main_after = std::fs::read_to_string(&main_path).unwrap();
        assert_eq!(main_after, main_yaml, "the main config was rewritten");
    }

    /// Builds a `profiles_dir` project with one profile file, returning the
    /// temp dir, the main config path, and the profiles directory.
    fn profiles_dir_project(
        profile_yaml: &str,
    ) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let profiles_dir = dir.path().join("profiles");
        std::fs::create_dir(&profiles_dir).unwrap();
        let main_path = dir.path().join("config.yaml");
        std::fs::write(&main_path, "songs: songs\nprofiles_dir: profiles\n").unwrap();
        std::fs::write(profiles_dir.join("01-only.yaml"), profile_yaml).unwrap();
        (dir, main_path, profiles_dir)
    }

    /// A web profile save wrote the file, then reloaded the store. A store
    /// mutation (MCP update_midi, say) landing between the two persisted its
    /// copy of the profile, from before the save, over the file. Held for
    /// the write, the store keeps the mutation waiting until the reload, and
    /// it is then refused as stale.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_store_write_during_a_profile_save_waits_for_its_reload() {
        let (_dir, main_path, profiles_dir) = profiles_dir_project(
            "kind: hardware_profile\naudio:\n  device: a\n  track_mappings:\n    click: [1]\nmidi:\n  device: old-midi\n",
        );
        let file = profiles_dir.join("01-only.yaml");
        let player = Player::deserialize(&main_path).unwrap();
        let store = std::sync::Arc::new(ConfigStore::new(player, main_path.clone()));
        let snap = store.read().await.unwrap();

        // The web save, as put_profile makes it.
        let disk_write = store.lock_for_disk_write().await;
        crate::webui::config_io::staged_write(
            &file,
            "kind: hardware_profile\naudio:\n  device: web-edit\n  track_mappings:\n    click: [1]\nmidi:\n  device: old-midi\n",
        )
        .unwrap();
        // An MCP update_midi, before the web save's reload.
        let update = tokio::spawn({
            let store = store.clone();
            async move {
                store
                    .update_midi(Some(midi_with_persist("new-midi")), &snap.checksum)
                    .await
            }
        });
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(
            !update.is_finished(),
            "the update did not wait for the save"
        );
        disk_write.reload().await.unwrap();

        let refused = update.await.unwrap();
        assert!(
            matches!(refused, Err(ConfigError::StaleChecksum { .. })),
            "the update went ahead on the copy from before the save: {refused:?}"
        );
        let written = crate::util::read_to_string(&file).unwrap();
        assert!(
            written.contains("web-edit"),
            "the acknowledged web profile save was overwritten: {written}"
        );
    }

    /// #523: a whole-profile update that names only the controllers -- the
    /// shape of an MCP `update_profile` call adding a controller -- keeps the
    /// trigger in the profile file instead of writing `trigger: ~`.
    #[tokio::test]
    async fn a_profile_update_keeps_the_trigger_it_does_not_mention() {
        let (_dir, main_path, profiles_dir) = profiles_dir_project(
            "kind: hardware_profile\naudio:\n  device: a\n  track_mappings:\n    click: [1]\ntrigger:\n  device: a\n  inputs:\n    - kind: audio\n      channel: 12\n      sample: kick\ncontrollers:\n  - kind: grpc\n",
        );
        let player = Player::deserialize(&main_path).unwrap();
        let store = ConfigStore::new(player, main_path.clone());
        let snap = store.read().await.unwrap();

        let profile = store
            .profile_from_update(
                0,
                serde_json::json!({"controllers": [{"kind": "grpc"}, {"kind": "mcp", "port": 43237}]}),
            )
            .await
            .unwrap();
        store
            .update_profile(0, profile, &snap.checksum)
            .await
            .unwrap();

        let written = std::fs::read_to_string(profiles_dir.join("01-only.yaml")).unwrap();
        assert!(
            written.contains("kind: mcp"),
            "the edit was not written: {written}"
        );
        assert!(
            written.contains("channel: 12"),
            "the trigger was dropped from the profile file: {written}"
        );
        let reloaded = Player::deserialize(&main_path).unwrap();
        assert!(reloaded.all_profiles()[0].trigger().is_some());
    }

    /// A playlist choice that could not be written was served from memory
    /// all the same: lost at the next start, with the checksum moved under
    /// the operator's next save. It is rolled back, as a gain change is.
    #[tokio::test]
    async fn set_active_playlist_that_cannot_be_written_is_rolled_back() {
        let dir = tempfile::tempdir().unwrap();
        // A config whose directory is gone: the write cannot land.
        let path = dir.path().join("gone").join("mtrack.yaml");
        let store = ConfigStore::new(Player::default(), path);
        let (_, before) = store.read_yaml().await.unwrap();
        let active = store.read_config().await.active_playlist().to_string();

        assert!(
            store
                .set_active_playlist("alternate".to_string())
                .await
                .is_err()
        );
        assert_eq!(store.read_config().await.active_playlist(), active);
        assert_eq!(
            store.read_yaml().await.unwrap().1,
            before,
            "the checksum moved"
        );
    }

    /// A playlist switch is a typed write and cannot bring back a legacy
    /// field, so it leaves the legacy warnings remembered: forgetting them made
    /// every switch repeat every one. A raw-YAML save can bring one back, and
    /// is read back with them forgotten, so the field it restores is warned
    /// about again.
    ///
    /// Counted on this thread (a current-thread runtime): the remembered
    /// warnings themselves are shared with every test running alongside.
    #[tokio::test]
    async fn a_playlist_switch_does_not_rewarn_and_a_raw_yaml_save_does() {
        use crate::config::player::config_warnings_forgotten_on_this_thread as forgotten;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mtrack.yaml");
        let legacy = "songs: songs\nprofiles:\n  - hostname: rig\nstatus_events:\n  \
                      off_events: []\n  idling_events: []\n  playing_events: []\n";
        std::fs::write(&path, legacy).unwrap();
        let store = ConfigStore::new(Player::deserialize(&path).unwrap(), path.clone());

        let before = forgotten();
        store
            .set_active_playlist("alternate".to_string())
            .await
            .unwrap();
        assert_eq!(
            forgotten(),
            before,
            "a playlist switch let every legacy warning be given again"
        );

        // The operator's raw-YAML save, putting the legacy field back.
        let disk_write = store.lock_for_disk_write().await;
        crate::webui::config_io::staged_write(&path, legacy).unwrap();
        disk_write.reload().await.unwrap();
        assert_eq!(
            forgotten(),
            before + 1,
            "a raw-YAML save that brings back a legacy field was not warned about again"
        );
        assert!(store.read_config().await.status_events().is_some());
    }

    /// Switching playlist happens constantly during a show and goes through a
    /// checksum-free path of its own, so it has to respect the split layout
    /// like every other write.
    #[tokio::test]
    async fn set_active_playlist_does_not_inline_directory_profiles() {
        let (_dir, main_path, _profiles_dir) = profiles_dir_project(
            "kind: hardware_profile\naudio:\n  device: a\n  track_mappings:\n    click: [1]\nmidi:\n  device: some-midi\n",
        );
        let player = Player::deserialize(&main_path).unwrap();
        let store = ConfigStore::new(player, main_path.clone());

        store
            .set_active_playlist("alternate".to_string())
            .await
            .unwrap();

        let main_after = std::fs::read_to_string(&main_path).unwrap();
        assert!(
            main_after.contains("active_playlist: alternate"),
            "the playlist change was not written: {main_after}"
        );
        assert!(
            main_after.contains("profiles_dir:"),
            "profiles_dir was dropped: {main_after}"
        );
        assert!(
            !main_after.contains("some-midi"),
            "the directory's profiles were inlined into the main config: {main_after}"
        );
    }

    /// Profile indices are fixed at load time but the file list is read at
    /// write time. A file appearing since load shifts every index after it, so
    /// the write must be refused rather than landing in the wrong file.
    #[tokio::test]
    async fn a_profile_file_added_since_load_blocks_the_write() {
        let (_dir, main_path, profiles_dir) = profiles_dir_project(
            "kind: hardware_profile\naudio:\n  device: a\n  track_mappings:\n    click: [1]\nmidi:\n  device: old-midi\n",
        );
        let player = Player::deserialize(&main_path).unwrap();
        let store = ConfigStore::new(player, main_path.clone());
        let snap = store.read().await.unwrap();

        // Sorts before the loaded one, so it would take index 0.
        let intruder = profiles_dir.join("00-new.yaml");
        std::fs::write(
            &intruder,
            "kind: hardware_profile\nhostname: someone-else\naudio:\n  device: z\n",
        )
        .unwrap();

        let err = store
            .update_midi(Some(midi_with_persist("new-midi")), &snap.checksum)
            .await
            .unwrap_err();
        assert!(
            matches!(err, ConfigError::Validation(_)),
            "expected a validation error, got {err:?}"
        );

        // The other machine's profile must be exactly as it was written.
        let intruder_after = std::fs::read_to_string(&intruder).unwrap();
        assert!(
            !intruder_after.contains("new-midi"),
            "the edit landed in another machine's profile file: {intruder_after}"
        );
    }

    #[tokio::test]
    async fn checksum_stable_for_same_content() {
        let player = make_player(basic_yaml());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, basic_yaml()).unwrap();

        let store = ConfigStore::new(player, path);
        let snap1 = store.read().await.unwrap();
        let snap2 = store.read().await.unwrap();
        assert_eq!(snap1.checksum, snap2.checksum);
    }

    #[tokio::test]
    async fn checksum_changes_when_content_changes() {
        let player = make_player(basic_yaml());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, basic_yaml()).unwrap();

        let store = ConfigStore::new(player, path);
        let snap1 = store.read().await.unwrap();

        let _snap2 = store
            .update_midi(Some(Midi::new("new-midi", None)), &snap1.checksum)
            .await
            .unwrap();
        let snap3 = store.read().await.unwrap();
        assert_ne!(snap1.checksum, snap3.checksum);
    }

    #[tokio::test]
    async fn update_with_correct_checksum_succeeds_and_persists() {
        let player = make_player(basic_yaml());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, basic_yaml()).unwrap();

        let store = ConfigStore::new(player, path.clone());
        let snap = store.read().await.unwrap();

        let new_snap = store
            .update_midi(Some(Midi::new("updated-midi", None)), &snap.checksum)
            .await
            .unwrap();

        // Verify in-memory state.
        let read_snap = store.read().await.unwrap();
        assert_eq!(read_snap.checksum, new_snap.checksum);

        // Verify persisted to disk.
        let on_disk = std::fs::read_to_string(&path).unwrap();
        assert!(on_disk.contains("updated-midi"));
    }

    #[tokio::test]
    async fn update_with_stale_checksum_returns_error() {
        let player = make_player(basic_yaml());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, basic_yaml()).unwrap();

        let store = ConfigStore::new(player, path);
        let result = store
            .update_midi(Some(Midi::new("new-midi", None)), "stale-checksum")
            .await;

        assert!(result.is_err());
        match result.unwrap_err() {
            ConfigError::StaleChecksum {
                expected,
                actual: _,
            } => {
                assert_eq!(expected, "stale-checksum");
            }
            other => panic!("expected StaleChecksum, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn subscribers_notified_on_mutation() {
        let player = make_player(basic_yaml());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, basic_yaml()).unwrap();

        let store = ConfigStore::new(player, path);
        let mut rx = store.subscribe();

        let snap = store.read().await.unwrap();
        store
            .update_midi(Some(Midi::new("midi-device", None)), &snap.checksum)
            .await
            .unwrap();

        // Should receive the notification.
        let result = rx.try_recv();
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn concurrent_reads_dont_block() {
        let player = make_player(basic_yaml());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, basic_yaml()).unwrap();

        let store = std::sync::Arc::new(ConfigStore::new(player, path));

        let store1 = store.clone();
        let store2 = store.clone();

        let (r1, r2) = tokio::join!(
            tokio::spawn(async move { store1.read().await.unwrap().checksum }),
            tokio::spawn(async move { store2.read().await.unwrap().checksum }),
        );
        assert_eq!(r1.unwrap(), r2.unwrap());
    }

    #[tokio::test]
    async fn add_and_remove_profile() {
        let player = make_player(basic_yaml());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, basic_yaml()).unwrap();

        let store = ConfigStore::new(player, path);
        let snap = store.read().await.unwrap();

        // Add a profile.
        let new_profile = Profile::new(Some("new-host".to_string()), None, None, None);
        let snap = store
            .add_profile(new_profile, &snap.checksum)
            .await
            .unwrap();
        assert_eq!(snap.config.all_profiles().len(), 2);

        // Remove the added profile.
        let snap = store.remove_profile(1, &snap.checksum).await.unwrap();
        assert_eq!(snap.config.all_profiles().len(), 1);
    }

    #[tokio::test]
    async fn update_profile_at_index() {
        let player = make_player(basic_yaml());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, basic_yaml()).unwrap();

        let store = ConfigStore::new(player, path);
        let snap = store.read().await.unwrap();

        let updated = Profile::new(Some("updated-host".to_string()), None, None, None);
        let snap = store
            .update_profile(0, updated, &snap.checksum)
            .await
            .unwrap();
        assert_eq!(
            snap.config.all_profiles()[0].hostname(),
            Some("updated-host")
        );
    }

    #[tokio::test]
    async fn update_profile_out_of_bounds_returns_error() {
        let player = make_player(basic_yaml());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, basic_yaml()).unwrap();

        let store = ConfigStore::new(player, path);
        let snap = store.read().await.unwrap();

        let profile = Profile::new(Some("host".to_string()), None, None, None);
        let result = store.update_profile(99, profile, &snap.checksum).await;
        match result.unwrap_err() {
            ConfigError::InvalidProfileIndex { index, len } => {
                assert_eq!(index, 99);
                assert_eq!(len, 1);
            }
            other => panic!("expected InvalidProfileIndex, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn remove_profile_out_of_bounds_returns_error() {
        let player = make_player(basic_yaml());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, basic_yaml()).unwrap();

        let store = ConfigStore::new(player, path);
        let snap = store.read().await.unwrap();

        let result = store.remove_profile(5, &snap.checksum).await;
        match result.unwrap_err() {
            ConfigError::InvalidProfileIndex { index, len } => {
                assert_eq!(index, 5);
                assert_eq!(len, 1);
            }
            other => panic!("expected InvalidProfileIndex, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn update_audio_stores_new_audio() {
        let player = make_player(basic_yaml());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, basic_yaml()).unwrap();

        let store = ConfigStore::new(player, path);
        let snap = store.read().await.unwrap();

        let snap = store
            .update_audio(
                Some(super::super::audio::Audio::new("new-audio-device")),
                &snap.checksum,
            )
            .await
            .unwrap();

        // This config declares profiles, so the update belongs to the active
        // profile -- the top-level block would be discarded on the next load.
        let (yaml, _) = store.read_yaml().await.unwrap();
        assert!(yaml.contains("new-audio-device"));

        // An audio update carries device settings only, so the profile's track
        // mappings must survive it. Losing them turns a working rig silent.
        let profile_mappings = store
            .read_config()
            .await
            .active_profile_mut(&super::super::hostname::resolve_hostname())
            .and_then(|p| p.audio_config().map(|a| a.track_mappings().clone()))
            .unwrap();
        assert!(
            profile_mappings.contains_key("click"),
            "update_audio wiped the profile's track mappings: {profile_mappings:?}"
        );

        // Clear audio.
        let snap = store.update_audio(None, &snap.checksum).await.unwrap();
        let (yaml, _) = store.read_yaml().await.unwrap();
        assert!(!yaml.contains("new-audio-device"));
        drop(snap);
    }

    #[tokio::test]
    async fn update_dmx_stores_new_dmx() {
        let player = make_player(basic_yaml());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, basic_yaml()).unwrap();

        let store = ConfigStore::new(player, path);
        let snap = store.read().await.unwrap();

        let dmx = super::super::dmx::Dmx::new(
            None,
            None,
            Some(9090),
            vec![super::super::dmx::Universe::new(1, "test".to_string())],
            None,
        );
        let snap = store.update_dmx(Some(dmx), &snap.checksum).await.unwrap();

        let (yaml, _) = store.read_yaml().await.unwrap();
        assert!(yaml.contains("9090"));

        // Clear DMX.
        let snap = store.update_dmx(None, &snap.checksum).await.unwrap();
        let (yaml, _) = store.read_yaml().await.unwrap();
        assert!(!yaml.contains("9090"));
        drop(snap);
    }

    /// The MCP bearer token of the config's MCP controller, as stored.
    async fn stored_token(store: &ConfigStore) -> Option<String> {
        store
            .read_config()
            .await
            .controllers()
            .iter()
            .find_map(|c| match c {
                Controller::Mcp(mcp) => Some(mcp.bearer_token().map(str::to_string)),
                _ => None,
            })
            .flatten()
    }

    #[tokio::test]
    async fn a_bearer_token_is_served_hidden_and_kept_when_sent_back() {
        use mtrack_core::config::controller::HIDDEN_TOKEN;
        let yaml = format!(
            "{}    controllers:\n      - kind: mcp\n        port: 43237\n        bearer_token: s3cret\n",
            basic_yaml()
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, &yaml).unwrap();
        let store = ConfigStore::new(make_player(&yaml), path.clone());

        // Served hidden, on every read; the checksum is the whole config's.
        let (served, checksum) = store.read_yaml().await.unwrap();
        assert!(!served.contains("s3cret"), "{served}");
        assert!(served.contains(HIDDEN_TOKEN), "{served}");

        // Sent back as served (the web UI saves what it read): kept.
        let mcp = |token: Option<&str>| {
            let mut controller = serde_json::json!({"kind": "mcp", "port": 43237});
            if let Some(token) = token {
                controller["bearer_token"] = token.into();
            }
            vec![serde_json::from_value::<Controller>(controller).unwrap()]
        };
        let snap = store
            .update_controllers(mcp(Some(HIDDEN_TOKEN)), &checksum)
            .await
            .unwrap();
        assert_eq!(stored_token(&store).await.as_deref(), Some("s3cret"));
        assert!(
            !snap.yaml.contains("s3cret"),
            "a write's reply hides it too"
        );
        assert!(std::fs::read_to_string(&path).unwrap().contains("s3cret"));

        // Left out: removed.
        let snap = store
            .update_controllers(mcp(None), &snap.checksum)
            .await
            .unwrap();
        assert_eq!(stored_token(&store).await, None);

        // The placeholder with no token stored to keep is refused, not saved.
        let err = store
            .update_controllers(mcp(Some(HIDDEN_TOKEN)), &snap.checksum)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("no token is stored"), "{err}");
        assert_eq!(stored_token(&store).await, None);
    }

    #[test]
    fn the_legacy_controller_keys_token_is_hidden_too() {
        for yaml in [
            "songs: songs\ncontroller:\n  kind: mcp\n  port: 4000\n  bearer_token: s3cret\n",
            "songs: songs\ncontroller:\n  kind: multi\n  a:\n    kind: mcp\n    port: 4000\n    bearer_token: s3cret\n",
        ] {
            let current = make_player(yaml);
            let served = outward_yaml(&current).unwrap();
            assert!(!served.contains("s3cret"), "{served}");
        }
    }

    #[test]
    fn two_mcp_controllers_on_one_port_keep_their_own_tokens() {
        // One on the loopback, one on the LAN, the same port: a save of
        // what was served must not give the LAN one the loopback's token.
        let yaml = "songs: songs\nprofiles:\n  - controllers:\n\
            \x20     - kind: mcp\n        port: 4000\n        bind_address: 127.0.0.1\n        bearer_token: loopback\n\
            \x20     - kind: mcp\n        port: 4000\n        bind_address: 192.168.1.20\n        bearer_token: lan\n";
        let current = make_player(yaml);
        let mut served = current.clone();
        served.hide_tokens();
        served.restore_tokens(&current).unwrap();
        assert_eq!(
            crate::util::to_yaml_string(&served).unwrap(),
            crate::util::to_yaml_string(&current).unwrap()
        );
    }

    #[test]
    fn two_machines_tokens_on_one_port_stay_their_own() {
        let yaml = "songs: songs\nprofiles:\n\
            \x20 - hostname: a\n    controllers:\n      - kind: mcp\n        bearer_token: one\n\
            \x20 - hostname: b\n    controllers:\n      - kind: mcp\n        bearer_token: two\n";
        let current = make_player(yaml);
        let mut served = current.clone();
        served.hide_tokens();
        let served_yaml = crate::util::to_yaml_string(&served).unwrap();
        assert!(!served_yaml.contains("one") && !served_yaml.contains("two"));
        // Sent back as served: each profile keeps its own.
        served.restore_tokens(&current).unwrap();
        let tokens: Vec<Option<String>> = served
            .profiles_mut()
            .iter()
            .flatten()
            .flat_map(|p| p.controllers())
            .filter_map(|c| match c {
                Controller::Mcp(mcp) => Some(mcp.bearer_token().map(str::to_string)),
                _ => None,
            })
            .collect();
        assert_eq!(tokens, vec![Some("one".into()), Some("two".into())]);
    }

    #[tokio::test]
    async fn the_first_save_to_a_legacy_config_folds_it_into_a_profile() {
        let legacy = "songs: songs\n# the interface\naudio:\n  device: mock-device\n\
            track_mappings:\n  click: [1]\nstatus_events:\n  off_events: []\n  idling_events: []\n  playing_events: []\n\
            active_playlist: main\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mtrack.yaml");
        std::fs::write(&path, legacy).unwrap();
        let store = ConfigStore::new(make_player(legacy), path.clone());

        // A playlist switch, the save an operator makes most.
        store
            .set_active_playlist("encore".to_string())
            .await
            .unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        let reread = make_player(&written);
        assert!(!reread.has_legacy_fields(), "{written}");
        assert!(!reread.is_legacy_layout(), "{written}");
        let profile = &reread.profile_list().unwrap()[0];
        assert!(profile.audio_config().is_some(), "{written}");
        assert!(
            profile.status_events().is_some(),
            "status_events kept: {written}"
        );
        assert!(written.contains("active_playlist: encore"), "{written}");
        // The profile is written as the options it sets, not every one.
        assert!(
            !written.contains('~') && !written.contains("null"),
            "{written}"
        );
        // The file as it was is kept.
        let backup = dir.path().join("mtrack.yaml.bak");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), legacy);

        // A later save folds nothing, and backs nothing up.
        let snap = store.read().await.unwrap();
        let snap = store
            .update_controllers(vec![], &snap.checksum)
            .await
            .unwrap();
        assert!(snap.migrated.is_none());
        assert!(!dir.path().join("mtrack.yaml.bak-2").exists());
    }

    #[tokio::test]
    async fn a_typed_save_to_a_legacy_config_says_it_folded_it() {
        let legacy = "songs: songs\naudio:\n  device: mock-device\ntrack_mappings:\n  click: [1]\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mtrack.yaml");
        std::fs::write(&path, legacy).unwrap();
        let store = ConfigStore::new(make_player(legacy), path.clone());
        let snap = store.read().await.unwrap();
        let snap = store
            .update_controllers(vec![], &snap.checksum)
            .await
            .unwrap();
        let note = snap.migration_note().expect("the reply says it folded");
        assert!(note.contains("mtrack.yaml.bak"), "{note}");
    }

    /// A config with nothing configured, given its audio, is given it in a
    /// profile: written to the legacy top-level keys, it read back as the
    /// legacy layout, and the next save folded what mtrack had written.
    #[tokio::test]
    async fn the_first_device_set_on_an_empty_config_starts_a_profile() {
        let empty = "songs: songs\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mtrack.yaml");
        std::fs::write(&path, empty).unwrap();
        let store = ConfigStore::new(make_player(empty), path.clone());
        let snap = store.read().await.unwrap();
        store
            .update_audio(Some(Audio::new("mock-device")), &snap.checksum)
            .await
            .unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        let reread = make_player(&written);
        assert!(!reread.has_legacy_fields(), "{written}");
        assert!(!reread.is_legacy_layout(), "{written}");
        assert!(written.contains("profiles:"), "{written}");
    }

    /// A fold whose save could not be written leaves the config as it was,
    /// and no backup: each retry used to leave another.
    #[tokio::test]
    async fn a_fold_whose_save_fails_leaves_no_backup() {
        let legacy = "songs: songs\naudio:\n  device: mock-device\ntrack_mappings:\n  click: [1]\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mtrack.yaml");
        std::fs::write(&path, legacy).unwrap();
        let store = ConfigStore::new(make_player(legacy), path.clone());
        // The write stages its file here first: a directory in its way
        // fails it.
        std::fs::create_dir(mtrack_core::util::staged_path(&path)).unwrap();

        assert!(
            store
                .set_active_playlist("encore".to_string())
                .await
                .is_err()
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), legacy);
        assert!(!dir.path().join("mtrack.yaml.bak").exists());
        assert!(store.read().await.unwrap().config.is_legacy_layout());
    }

    #[tokio::test]
    async fn legacy_keys_beside_profiles_are_not_folded() {
        // Ignored, with a warning, but the operator's: a save leaves them.
        let yaml = format!("{}audio:\n  device: old\n", basic_yaml());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mtrack.yaml");
        std::fs::write(&path, &yaml).unwrap();
        let store = ConfigStore::new(make_player(&yaml), path.clone());
        store
            .set_active_playlist("encore".to_string())
            .await
            .unwrap();
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("device: old")
        );
        assert!(!dir.path().join("mtrack.yaml.bak").exists());
    }

    #[tokio::test]
    async fn update_controllers_stores_and_clears() {
        let player = make_player(basic_yaml());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, basic_yaml()).unwrap();

        let store = ConfigStore::new(player, path);
        let snap = store.read().await.unwrap();

        let controllers = vec![Controller::Grpc(
            super::super::controller::GrpcController::new(5000),
        )];
        let snap = store
            .update_controllers(controllers, &snap.checksum)
            .await
            .unwrap();

        let (yaml, _) = store.read_yaml().await.unwrap();
        assert!(yaml.contains("5000"));

        // Empty vec clears controllers (maps to None).
        let snap = store
            .update_controllers(vec![], &snap.checksum)
            .await
            .unwrap();
        let (yaml, _) = store.read_yaml().await.unwrap();
        assert!(!yaml.contains("5000"));
        drop(snap);
    }

    #[tokio::test]
    async fn disk_persistence_round_trip() {
        let player = make_player(basic_yaml());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, basic_yaml()).unwrap();

        let store = ConfigStore::new(player, path.clone());
        let snap = store.read().await.unwrap();

        // Mutate via store — add a profile with a distinctive hostname.
        let profile = Profile::new(Some("round-trip-host".to_string()), None, None, None);
        store.add_profile(profile, &snap.checksum).await.unwrap();

        // Deserialize from disk independently.
        let reloaded = Player::deserialize(&path).unwrap();
        let hostnames: Vec<_> = reloaded
            .all_profiles()
            .iter()
            .filter_map(|p| p.hostname())
            .collect();
        assert!(
            hostnames.contains(&"round-trip-host"),
            "expected round-trip-host in {:?}",
            hostnames
        );
    }

    #[tokio::test]
    async fn set_track_gains_inline_profile_persists() {
        let yaml = r#"
songs: songs
profiles:
  - hostname: gain-host
    audio:
      device: mock-device
      track_mappings:
        click: [1]
        keys: [2, 3]
"#;
        let player = make_player(yaml);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, yaml).unwrap();

        let store = ConfigStore::new(player, path.clone());
        let gains = indexmap::IndexMap::from([("click".to_string(), -6.0f32)]);
        store.set_track_gains("gain-host", gains).await.unwrap();

        // In-memory config reflects the change.
        let mut config = store.read_config().await;
        let profile = config.active_profile_mut("gain-host").unwrap();
        let audio = profile.audio_config().unwrap();
        assert_eq!(audio.track_gains()["click"], -6.0);

        // On-disk config reflects the change after an independent reload.
        let mut reloaded = Player::deserialize(&path).unwrap();
        let profile = reloaded.active_profile_mut("gain-host").unwrap();
        assert_eq!(profile.audio_config().unwrap().track_gains()["click"], -6.0);
    }

    #[tokio::test]
    async fn set_track_gains_profiles_dir_writes_profile_file() {
        let dir = tempfile::tempdir().unwrap();
        let profiles_dir = dir.path().join("profiles");
        std::fs::create_dir(&profiles_dir).unwrap();

        let main_yaml = "songs: songs\nprofiles_dir: profiles\n";
        let main_path = dir.path().join("config.yaml");
        std::fs::write(&main_path, main_yaml).unwrap();

        // Two profile files: the first doesn't match the hostname, the second does.
        std::fs::write(
            profiles_dir.join("01-other.yaml"),
            "kind: hardware_profile\nhostname: other-host\naudio:\n  device: a\n  track_mappings:\n    cue: [1]\n",
        )
        .unwrap();
        std::fs::write(
            profiles_dir.join("02-target.yaml"),
            "kind: hardware_profile\nhostname: gain-host\naudio:\n  device: b\n  track_mappings:\n    click: [1]\n",
        )
        .unwrap();

        let player = Player::deserialize(&main_path).unwrap();
        let store = ConfigStore::new(player, main_path.clone());
        let gains = indexmap::IndexMap::from([("click".to_string(), 3.0f32)]);
        store.set_track_gains("gain-host", gains).await.unwrap();

        // The owning profile file was updated; the other one untouched.
        let target = std::fs::read_to_string(profiles_dir.join("02-target.yaml")).unwrap();
        assert!(target.contains("track_gains"), "got: {target}");
        assert!(target.contains("click: 3"), "got: {target}");
        let other = std::fs::read_to_string(profiles_dir.join("01-other.yaml")).unwrap();
        assert!(!other.contains("track_gains"));

        // The main config file was not rewritten with inlined profiles.
        let main_after = std::fs::read_to_string(&main_path).unwrap();
        assert_eq!(main_after, main_yaml);

        // A full reload through profiles_dir sees the gains.
        let mut reloaded = Player::deserialize(&main_path).unwrap();
        let profile = reloaded.active_profile_mut("gain-host").unwrap();
        assert_eq!(profile.audio_config().unwrap().track_gains()["click"], 3.0);
    }

    #[tokio::test]
    async fn set_track_gains_unknown_hostname_errors() {
        // The profile is hostname-constrained, so a different hostname matches
        // no profile and the call must fail.
        let yaml = "songs: songs\nprofiles:\n  - hostname: only-host\n    audio:\n      device: a\n      track_mappings:\n        click: [1]\n";
        let player = make_player(yaml);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, yaml).unwrap();
        let store = ConfigStore::new(player, path);

        let gains = indexmap::IndexMap::from([("click".to_string(), -6.0f32)]);
        assert!(store.set_track_gains("nope", gains).await.is_err());
    }

    #[test]
    fn sha256_checksum_deterministic() {
        let yaml = "songs: songs\nprofiles:\n  - audio:\n      device: test\n";
        let c1 = compute_checksum(yaml);
        let c2 = compute_checksum(yaml);
        assert_eq!(c1, c2);
        // SHA-256 produces a 64-char hex string.
        assert_eq!(c1.len(), 64);
        assert!(c1.chars().all(|c| c.is_ascii_hexdigit()));

        // Different content produces different checksum.
        let c3 = compute_checksum("different content");
        assert_ne!(c1, c3);
    }
}
