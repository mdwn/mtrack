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
mod ambient_source;

pub use ambient_source::AmbientSource;
use tracing::{Level, Span, info, span};

use crate::config;
use crate::songs::{Song, Songs};
use core::fmt;
use parking_lot::RwLock;
use std::path::{Path, PathBuf};

use crate::util::NamedFile;
use std::sync::Arc;
use std::time::Duration;

/// Typed error for playlist creation so callers can distinguish e.g. missing song in registry.
#[derive(Debug, thiserror::Error)]
pub enum PlaylistError {
    #[error("Song not in registry: {0}")]
    SongNotFound(String),
    #[error("Invalid transition: {0}")]
    InvalidTransition(String),
    #[error("Invalid ambient: {0}")]
    InvalidAmbient(String),
}

/// What a loop break hands over to: the song it moves to, and the fades the
/// playlist sets for the handover.
pub struct LoopBreak {
    /// The song the break moves to.
    pub target: Option<Arc<Song>>,
    /// How the looping song fades out under it.
    pub fade_out: Option<config::Fade>,
    /// How it fades in under the looping song.
    pub fade_in: Option<config::Fade>,
}

/// Where a playlist stands: on an entry, or, after an edit took away the
/// song playing, off the list just before the entry at `index` (or after
/// the last, at the list's length) while that song plays on.
#[derive(Clone, Default)]
struct Cursor {
    /// The entry the playlist is on, or the one it sits before.
    index: usize,
    /// The song playing that an edit took off the list, if one did.
    off_list: Option<Arc<Song>>,
}

/// Playlist is a playlist for use by a player.
pub struct Playlist {
    /// The name of this playlist.
    name: String,
    /// The songs that this playlist will play.
    songs: Vec<String>,
    /// How each entry hands over to the next.
    transitions: Vec<config::EntryTransitions>,
    /// Each entry's fades as written, for an editor.
    fades: Vec<config::EntryFades>,
    /// Its ambient light, as written: overriding the player's.
    ambient: Option<config::ambient::PlaylistAmbient>,
    /// Each entry's ambient light, as written: overriding the playlist's in
    /// the gap before it.
    entry_ambient: Vec<Option<config::ambient::PlaylistAmbient>>,
    /// Each entry's palette overrides as written, for an editor.
    palettes: Vec<std::collections::BTreeMap<String, String>>,
    /// The current position of the playlist.
    position: Arc<RwLock<Cursor>>,
    /// The song registry.
    registry: Arc<Songs>,
    /// The logging span.
    span: Span,
}

impl fmt::Display for Playlist {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Playlist ({} songs):", self.songs.len())?;
        for song_name in self.songs.iter() {
            match self.registry.get(song_name) {
                Ok(song) => writeln!(f, "  - {} (Channels: {})", song.name(), song.num_channels())?,
                Err(e) => writeln!(f, "  - {} ({})", song_name, e)?,
            };
        }

        Ok(())
    }
}

impl Playlist {
    /// Creates a new playlist.
    pub fn new(
        name: &str,
        config: &config::Playlist,
        registry: Arc<Songs>,
    ) -> Result<Arc<Playlist>, PlaylistError> {
        // Verify that each song in the playlist exists in the registry.
        let song_names = config.songs();
        for song_name in song_names.iter() {
            registry
                .get(song_name)
                .map_err(|_| PlaylistError::SongNotFound(song_name.clone()))?;
        }

        let transitions = validate_transitions(config, &registry)?;
        for (song_name, entry) in song_names.iter().zip(&transitions) {
            if let Ok(song) = registry.get(song_name) {
                crate::songs::warn_unknown_palette_slots(
                    song_name,
                    Some(name),
                    &entry.palette,
                    song.dsl_lighting_shows(),
                );
            }
        }

        Ok(Arc::new(Playlist {
            name: name.to_string(),
            songs: song_names,
            transitions,
            fades: config.entry_fades(),
            ambient: config.ambient().cloned(),
            entry_ambient: config.entry_ambient(),
            palettes: config.entry_palettes(),
            position: Arc::new(RwLock::new(Cursor::default())),
            registry: Arc::clone(&registry),
            span: span!(Level::INFO, "playlist"),
        }))
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Its ambient light, as written: overriding the player's.
    pub fn ambient(&self) -> Option<&config::ambient::PlaylistAmbient> {
        self.ambient.as_ref()
    }

    /// The ambient light for the gap before `entry` -- the entry's own laid
    /// over the playlist's -- or the playlist's for none.
    pub fn ambient_before(&self, entry: Option<usize>) -> Option<config::ambient::PlaylistAmbient> {
        let own = entry
            .and_then(|i| self.entry_ambient.get(i))
            .and_then(Option::as_ref);
        config::ambient::layer(self.ambient.as_ref(), own)
    }

    /// Whose settings the ambient light before `entry` plays: the entry's,
    /// the playlist's, or the player's.
    pub fn ambient_source(&self, entry: Option<usize>) -> AmbientSource {
        let own = entry
            .and_then(|i| self.entry_ambient.get(i))
            .and_then(Option::as_ref);
        match (own, &self.ambient) {
            (Some(_), _) => AmbientSource::Entry,
            (None, Some(_)) => AmbientSource::Playlist,
            (None, None) => AmbientSource::Profile,
        }
    }

    /// Returns the current position in the playlist (0-indexed). Off the
    /// list, the entry the playlist sits before.
    pub fn position(&self) -> usize {
        self.position.read().index
    }

    /// The entry the playlist is on, or `None` while the song playing is one
    /// an edit took off the list.
    pub fn entry(&self) -> Option<usize> {
        let cursor = self.position.read();
        cursor.off_list.is_none().then_some(cursor.index)
    }

    /// The entry [`Playlist::next`] moves to, or `None` at the end of the
    /// list.
    pub fn next_entry(&self) -> Option<usize> {
        let cursor = self.position.read();
        let index = match cursor.off_list {
            Some(_) => cursor.index,
            None => cursor.index + 1,
        };
        (index < self.songs.len()).then_some(index)
    }

    /// Takes up the place `old`, the playlist this one replaces, had got
    /// to: on the same song if it is still in the list, its entries matched
    /// up first to first, as an edit keeps each entry's settings with its
    /// song. A song `playing` that the edit took away stays current, off the
    /// list, until the playlist moves on; one that is not playing gives way
    /// to the entry now in its place.
    pub fn follow(&self, old: &Playlist, playing: bool) {
        let old_cursor = old.position.read().clone();
        let Some(song) = old.song_at(&old_cursor) else {
            return;
        };
        let name = song.name();
        // Which of the song's entries the old list was on: the first, the
        // second...
        let nth = match old_cursor.off_list {
            Some(_) => 0,
            None => old.songs[..old_cursor.index]
                .iter()
                .filter(|s| *s == name)
                .count(),
        };
        let entries: Vec<usize> = (0..self.songs.len())
            .filter(|&i| self.songs[i] == name)
            .collect();
        let cursor = match entries.get(nth).or(entries.last()) {
            Some(&index) => Cursor {
                index,
                off_list: None,
            },
            None if playing => Cursor {
                index: old_cursor.index.min(self.songs.len()),
                off_list: Some(song),
            },
            None => Cursor {
                index: old_cursor.index.min(self.songs.len().saturating_sub(1)),
                off_list: None,
            },
        };
        *self.position.write() = cursor;
    }

    /// Puts a playlist off the list back on an entry, for when its song
    /// is no longer playing: the entry that took the song's place, where
    /// next lands, or the last after the end of the list. Returns whether
    /// it was off the list.
    pub fn settle(&self) -> bool {
        let mut cursor = self.position.write();
        let off_list = cursor.off_list.take().is_some();
        if off_list {
            cursor.index = cursor.index.min(self.songs.len().saturating_sub(1));
        }
        off_list
    }

    /// The song at `cursor`: the one playing off the list, or its entry's.
    fn song_at(&self, cursor: &Cursor) -> Option<Arc<Song>> {
        if let Some(song) = &cursor.off_list {
            return Some(Arc::clone(song));
        }
        let name = self.songs.get(cursor.index)?;
        self.registry.get(name).ok()
    }

    pub fn songs(&self) -> &Vec<String> {
        &self.songs
    }

    /// Move to the next element of the playlist. If we're at the end of the playlist, the position will not
    /// increment. The song at the current position will be returned.
    /// Returns `None` if the playlist is empty.
    pub fn next(&self) -> Option<Arc<Song>> {
        let _enter = self.span.enter();

        if self.songs.is_empty() {
            return None;
        }

        let mut position = self.position.write();
        // Off the list, the next entry is the one it sits before; after the
        // last there is none, and it stays.
        if position.off_list.is_some() {
            if position.index < self.songs.len() {
                position.off_list = None;
            }
        } else if position.index < self.songs.len() - 1 {
            position.index += 1;
        }

        let current = self.song_at(&position)?;

        info!(
            position = position.index,
            song = current.name(),
            "Moving to next playlist position."
        );

        Some(current)
    }

    /// Move to the previous element of the playlist. If we're at the beginning of the playlist, the position
    /// will not decrement. The song at the current position will be returned.
    /// Returns `None` if the playlist is empty.
    pub fn prev(&self) -> Option<Arc<Song>> {
        if self.songs.is_empty() {
            return None;
        }

        let mut position = self.position.write();
        // Off the list, the previous entry is the one before the entry it
        // sits before.
        if position.off_list.take().is_some() {
            position.index = position.index.saturating_sub(1);
        } else if position.index > 0 {
            position.index -= 1;
        }

        let current = self.song_at(&position)?;

        info!(
            position = position.index,
            song = current.name(),
            "Moving to previous playlist position."
        );

        Some(current)
    }

    /// The song [`Playlist::next`] would move to, without moving.
    pub fn peek_next(&self) -> Option<Arc<Song>> {
        if self.songs.is_empty() {
            return None;
        }
        self.song_at(&self.target(false))
    }

    /// The song [`Playlist::prev`] would move to, without moving.
    pub fn peek_prev(&self) -> Option<Arc<Song>> {
        if self.songs.is_empty() {
            return None;
        }
        self.song_at(&self.target(true))
    }

    /// Where previous (`back`) or next would move to, clamped at either end
    /// of the list as they are.
    fn target(&self, back: bool) -> Cursor {
        let cursor = self.position.read().clone();
        let index = match (back, &cursor.off_list) {
            (true, _) => cursor.index.saturating_sub(1),
            // After the last entry there is nothing to go on to.
            (false, Some(_)) if cursor.index >= self.songs.len() => return cursor,
            (false, Some(_)) => cursor.index,
            (false, None) => (cursor.index + 1).min(self.songs.len().saturating_sub(1)),
        };
        Cursor {
            index,
            off_list: None,
        }
    }

    /// What breaking the current song's loop hands over to, moving back
    /// (previous) or on (play, next): the song it lands on and the fades for
    /// the handover -- the current entry's `fade_out` and the target's
    /// `fade_in`.
    pub fn loop_break(&self, back: bool) -> LoopBreak {
        if self.songs.is_empty() {
            return LoopBreak {
                target: None,
                fade_out: None,
                fade_in: None,
            };
        }
        // A song off the list has no entry, and so no fade out of its own.
        let from = self.entry();
        let to = self.target(back);
        let onto = to.off_list.is_none().then_some(to.index);
        LoopBreak {
            target: self.song_at(&to),
            fade_out: from.and_then(|from| self.transitions[from].fade_out.clone()),
            fade_in: onto
                .and_then(|to| self.transitions.get(to))
                .and_then(|t| t.fade_in.clone()),
        }
    }

    /// Whether there is an entry before the current one (`back`) or after
    /// it: false at either end of the list, where next and previous clamp.
    /// Off the list, previous always has an entry to land on, the one at
    /// its position included.
    pub fn can_move(&self, back: bool) -> bool {
        let cursor = self.position.read();
        match (back, &cursor.off_list) {
            (true, Some(_)) => !self.songs.is_empty(),
            (true, None) => cursor.index > 0,
            (false, Some(_)) => cursor.index < self.songs.len(),
            (false, None) => cursor.index + 1 < self.songs.len(),
        }
    }

    /// The gap before the song at the current position starts by itself,
    /// reached by the song before it ending or by next/previous while
    /// stopped; `None` when it waits for play.
    pub fn auto_play(&self) -> Option<Duration> {
        let position = self.entry()?;
        self.transitions.get(position).and_then(|t| t.auto_play)
    }

    /// Each entry's ambient light, as written, in order: `None` where the
    /// playlist's plays.
    pub fn entry_ambient(&self) -> &[Option<config::ambient::PlaylistAmbient>] {
        &self.entry_ambient
    }

    /// Each entry's `auto_play` gap, in order: `None` where it waits for
    /// play.
    pub fn entry_auto_play(&self) -> Vec<Option<Duration>> {
        self.transitions.iter().map(|t| t.auto_play).collect()
    }

    /// Each entry's palette overrides as written, in order.
    pub fn entry_palettes(&self) -> &[std::collections::BTreeMap<String, String>] {
        &self.palettes
    }

    /// The palette overrides of `entry` (a song played from this playlist's
    /// entry), their colours read; `None` for no entry or one with none.
    pub fn palette_of(
        &self,
        entry: Option<usize>,
    ) -> Option<&std::collections::HashMap<String, crate::lighting::effects::Color>> {
        entry
            .and_then(|i| self.transitions.get(i))
            .map(|t| &t.palette)
            .filter(|palette| !palette.is_empty())
    }

    /// Each entry's fades as written, in order.
    pub fn entry_fades(&self) -> &[config::EntryFades] {
        &self.fades
    }

    /// Sets the playlist position to the song matching the given name.
    /// Returns the song if found, None otherwise.
    pub fn navigate_to(&self, name: &str) -> Option<Arc<Song>> {
        let idx = self.songs.iter().position(|s| s == name)?;
        let song = self.registry.get(name).ok()?;
        *self.position.write() = Cursor {
            index: idx,
            off_list: None,
        };
        Some(song)
    }

    /// Sets the playlist position to the entry at `index`, so a song listed
    /// twice can be reached at either entry. `expected`, when given, is the
    /// song the caller believes is there: another song means the playlist
    /// changed under the caller, and nothing moves.
    ///
    /// The checks and the move happen under one hold of the position, as
    /// [`Playlist::navigate_to`]'s do. Returns the song and whether the
    /// position moved: it does not when it is already on that entry and not
    /// off the list. A paused song an edit took off the list is moved back
    /// onto it, as `navigate_to` does.
    pub fn navigate_to_entry(
        &self,
        index: usize,
        expected: Option<&str>,
    ) -> Result<(Arc<Song>, bool), EntryError> {
        let name = self.songs.get(index).ok_or(EntryError::OutOfRange {
            position: index,
            len: self.songs.len(),
        })?;
        if let Some(expected) = expected.filter(|e| !e.is_empty())
            && expected != name
        {
            return Err(EntryError::Changed {
                position: index,
                expected: expected.to_string(),
                found: name.clone(),
            });
        }
        // A playlist is built from songs that loaded, so this guards against
        // a registry that no longer has the entry's song.
        let song = self.registry.get(name).map_err(EntryError::Unloadable)?;
        let mut position = self.position.write();
        if position.off_list.is_none() && position.index == index {
            return Ok((song, false));
        }
        *position = Cursor {
            index,
            off_list: None,
        };
        Ok((song, true))
    }

    pub fn registry(&self) -> &Arc<Songs> {
        &self.registry
    }

    /// Look up a song by name from the underlying registry.
    pub fn get_song(&self, name: &str) -> Option<Arc<Song>> {
        self.registry.get(name).ok()
    }

    /// Return the song at the current position of the playlist: off the
    /// list, the song playing there. Returns `None` if the playlist is empty.
    pub fn current(&self) -> Option<Arc<Song>> {
        self.song_at(&self.position.read())
    }
}

/// Why [`Playlist::navigate_to_entry`] did not move.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EntryError {
    #[error("the playlist has no entry {position} (it has {len})")]
    OutOfRange { position: usize, len: usize },
    #[error("the playlist has changed: entry {position} is {found}, not {expected}")]
    Changed {
        position: usize,
        expected: String,
        found: String,
    },
    #[error("{0}")]
    Unloadable(crate::songs::SongLookupError),
}

/// Parses a playlist's transitions and checks each entry's `exclude` names
/// tracks its song has. A song not in `registry` is not checked.
pub fn validate_transitions(
    config: &config::Playlist,
    registry: &Songs,
) -> Result<Vec<config::EntryTransitions>, PlaylistError> {
    if let Some(ambient) = config.ambient() {
        ambient.validate().map_err(PlaylistError::InvalidAmbient)?;
    }
    for (song_name, ambient) in config.songs().iter().zip(config.entry_ambient()) {
        if let Some(ambient) = ambient {
            ambient
                .validate()
                .map_err(|e| PlaylistError::InvalidAmbient(format!("song {song_name}: {e}")))?;
        }
    }
    let transitions = config
        .entry_transitions()
        .map_err(PlaylistError::InvalidTransition)?;
    for (song_name, entry) in config.songs().iter().zip(&transitions) {
        let Ok(song) = registry.get(song_name) else {
            continue;
        };
        let fades = [
            ("fade_out", entry.fade_out.as_ref()),
            ("fade_in", entry.fade_in.as_ref()),
        ];
        for (field, fade) in fades {
            let tracks = fade.and_then(|f| f.exclude.as_deref()).unwrap_or_default();
            if let Some(track) = tracks.iter().find(|t| !song.has_track(t)) {
                return Err(PlaylistError::InvalidTransition(format!(
                    "song {song_name}: {field}.exclude names track {track:?}, \
                     which the song does not have"
                )));
            }
        }
    }
    Ok(transitions)
}

/// Checks a playlist about to be written as [`validate_transitions`] does,
/// and that no fade outlasts the song it plays under, counted on the grid
/// it will be: a fade-out under the next entry's song (its own at the end
/// of the list), a fade-in under its own. The player cuts such a fade short
/// rather than drop the playlist on load, so it is refused here, where the
/// one writing it can fix it.
///
/// Each song must be in `registry` too: the player drops a playlist naming
/// one that is not, and a save would make it vanish. And an ambient
/// show must be a path inside the project, which the player will read it
/// from and no further.
pub fn validate_for_write(
    config: &config::Playlist,
    registry: &Songs,
) -> Result<(), PlaylistError> {
    if let Some(missing) = config
        .songs()
        .iter()
        .find(|name| registry.get(name).is_err())
    {
        return Err(PlaylistError::SongNotFound(missing.clone()));
    }
    let own_show = |ambient: Option<&config::ambient::PlaylistAmbient>| match ambient {
        Some(config::ambient::PlaylistAmbient::On(ambient)) => ambient.show().map(str::to_string),
        _ => None,
    };
    let entries = config.entry_ambient();
    let shows = own_show(config.ambient())
        .into_iter()
        .chain(entries.iter().filter_map(|a| own_show(a.as_ref())));
    for show in shows {
        let show = show.as_str();
        if crate::util::escapes_project(std::path::Path::new(show)) {
            return Err(PlaylistError::InvalidAmbient(format!(
                "ambient show {show:?}: must be a path inside the project, relative to it \
                 and without \"..\""
            )));
        }
    }
    let transitions = validate_transitions(config, registry)?;
    let songs: Vec<Option<Arc<Song>>> = config
        .songs()
        .iter()
        .map(|name| registry.get(name).ok())
        .collect();
    for (i, entry) in transitions.iter().enumerate() {
        let Some(song) = &songs[i] else {
            continue;
        };
        let next = songs.get(i + 1).cloned().flatten();
        let fades = [
            ("fade_out", entry.fade_out.as_ref(), false),
            ("fade_in", entry.fade_in.as_ref(), true),
        ];
        for (field, fade, fade_in) in fades {
            let Some(fade) = fade else {
                continue;
            };
            song.check_fade(fade, next.as_deref(), fade_in)
                .map_err(|e| {
                    PlaylistError::InvalidTransition(format!("song {}: {field}: {e}", song.name()))
                })?;
        }
    }
    Ok(())
}

/// The name of the playlist of every song ([`from_songs`]), which the player
/// makes itself: no playlist file holds it.
pub const ALL_SONGS: &str = "all_songs";

/// Whether `name` is reserved for a playlist the player makes, so no file
/// in the playlists directory holds it.
pub fn is_reserved_name(name: &str) -> bool {
    name == ALL_SONGS
}

/// Why a playlist name has no file to act on.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlaylistFileError {
    /// The player's own playlist ([`is_reserved_name`]).
    #[error("'{0}' is the player's own playlist and has no file")]
    Reserved(String),
    /// A new file would be one already there but for case.
    #[error(transparent)]
    CaseClash(#[from] crate::util::CaseClash),
}

/// The file in `dir` that holds the playlist `name` (`util::yaml_file_at`:
/// `<name>.yaml`, else `<name>.yml`, as listed, else a new `<name>.yaml`):
/// the loader reads it, and every write and delete goes to it. The reserved
/// name has no file. `name` is not checked for path safety here.
pub fn playlist_file(dir: &Path, name: &str) -> Result<NamedFile, PlaylistFileError> {
    if is_reserved_name(name) {
        return Err(PlaylistFileError::Reserved(name.to_string()));
    }
    Ok(crate::util::yaml_file_at(dir, name)?)
}

/// A playlist file in the playlists directory, as [`playlist_files`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistFile {
    /// The playlist's name: the file's stem.
    pub name: String,
    /// The file that holds it ([`playlist_file`]).
    pub path: PathBuf,
    /// The name's other file, not read: a `.yml` beside its `.yaml`.
    pub unread: Option<PathBuf>,
}

/// The name the legacy single playlist file is loaded under.
pub const LEGACY_NAME: &str = "playlist";

/// The playlist files a player reads, in the order it reads them: each of
/// `dir`'s ([`playlist_files`]; none when it is not a directory), then the
/// legacy file `legacy` as [`LEGACY_NAME`]. The legacy file is listed
/// whether or not it is there, and is taken only when no playlist of its
/// name has loaded from `dir` ([`legacy_wanted`]).
pub fn files_of(dir: Option<&Path>, legacy: Option<&Path>) -> std::io::Result<Vec<PlaylistFile>> {
    let mut files = match dir {
        Some(dir) if dir.is_dir() => playlist_files(dir)?,
        _ => Vec::new(),
    };
    if let Some(legacy) = legacy {
        files.push(PlaylistFile {
            name: LEGACY_NAME.to_string(),
            path: legacy.to_path_buf(),
            unread: None,
        });
    }
    Ok(files)
}

/// Whether the legacy file of [`files_of`] is read, given whether a
/// playlist named [`LEGACY_NAME`] has already loaded from the directory.
pub fn legacy_wanted(loaded_by_that_name: bool) -> bool {
    !loaded_by_that_name
}

/// Where the player's songs and playlists are read from, resolved from the
/// config by one resolver, [`SongSources::resolve`], whichever surface asks,
/// so the surfaces cannot disagree on which songs and playlists a config
/// names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SongSources {
    /// The songs directory, resolved.
    pub songs: PathBuf,
    /// The playlists directory: the configured `playlists_dir`, else
    /// `playlists/` beside the config.
    pub playlists_dir: Option<PathBuf>,
    /// The legacy single playlist file, if one is configured (the command
    /// line's over the config's), made absolute against the config's
    /// directory.
    pub legacy_playlist: Option<PathBuf>,
}

impl SongSources {
    /// Checks the songs and playlists `config` names can be used, before a
    /// config naming them is saved or taken up, and makes the songs
    /// directory where startup would (inside the project): a config whose
    /// songs cannot be read is refused, rather than saved with the player
    /// left on songs from somewhere else. Returns the sources, resolved,
    /// and the songs directory if this made it, for a save that does not
    /// happen after all to take away again.
    pub fn prepare(
        config: &crate::config::Player,
        config_path: &Path,
        cli_playlist: Option<&Path>,
    ) -> Result<(SongSources, Option<PathBuf>), String> {
        let mut sources = SongSources::resolve(config, config_path, cli_playlist);
        let made = (!sources.songs.exists()).then(|| sources.songs.clone());
        let project = crate::util::project_dir_of(config_path);
        let created = crate::util::create_dir_within(&sources.songs, &project)
            .map_err(|e| format!("songs: {e}"))?;
        std::fs::read_dir(created.as_path())
            .map_err(|e| format!("songs: {}: {e}", created.as_path().display()))?;
        sources.songs = crate::util::resolved_dir(created.as_path());
        if let Some(dir) = &sources.playlists_dir
            && dir.exists()
        {
            std::fs::read_dir(dir).map_err(|e| format!("playlists_dir: {}: {e}", dir.display()))?;
        }
        if let Some(file) = &sources.legacy_playlist
            && file.exists()
            && !file.is_file()
        {
            return Err(format!("playlist: {} is not a file", file.display()));
        }
        let made = made.map(|_| sources.songs.clone());
        Ok((sources, made))
    }

    /// Resolves the sources from `config`, read from `config_path`: the
    /// songs directory it names, resolved as far as the filesystem allows,
    /// and the playlist named on the command line, if one is, over the
    /// config's.
    pub fn resolve(
        config: &crate::config::Player,
        config_path: &Path,
        cli_playlist: Option<&Path>,
    ) -> SongSources {
        let project_dir = crate::util::project_dir_of(config_path);
        let playlists_dir = config.playlists_dir_or_default(config_path);
        let legacy_playlist = match cli_playlist {
            Some(path) => Some(project_dir.join(path)),
            None => config.legacy_playlist(config_path),
        };
        SongSources {
            songs: crate::util::resolved_dir(&config.songs(config_path)),
            playlists_dir: Some(playlists_dir),
            legacy_playlist,
        }
    }
}

impl SongSources {
    /// Every file a song's removal takes it out of: each playlist's file in
    /// the playlists directory, as the loader reads them
    /// ([`playlist_files`]), and the legacy single playlist, when it is a
    /// file. A playlists directory that cannot be listed is said, and its
    /// playlists are left as they are.
    pub fn playlist_files(&self) -> Vec<PathBuf> {
        let mut files = Vec::new();
        if let Some(dir) = &self.playlists_dir
            && dir.is_dir()
        {
            match playlist_files(dir) {
                Ok(found) => files.extend(found.into_iter().map(|file| file.path)),
                Err(e) => tracing::warn!(
                    "{}: the playlists could not be listed, so a song removed stays on them: {e}",
                    dir.display()
                ),
            }
        }
        if let Some(legacy) = &self.legacy_playlist
            && legacy.is_file()
        {
            files.push(legacy.clone());
        }
        files
    }
}

/// The playlist files in `dir`, one for each name (`util::yaml_files_by_name`:
/// the file [`playlist_file`] takes), sorted by file name. The reserved name
/// has none, so an `all_songs.yaml` is not one.
pub fn playlist_files(dir: &Path) -> std::io::Result<Vec<PlaylistFile>> {
    Ok(crate::util::yaml_files_by_name(dir)?
        .into_iter()
        .filter_map(|(path, unread)| {
            let name = path.file_stem()?.to_str()?.to_string();
            (!name.is_empty() && !is_reserved_name(&name)).then_some(PlaylistFile {
                name,
                path,
                unread,
            })
        })
        .collect())
}

/// Creates an alphabetized playlist from all available songs.
pub fn from_songs(songs: Arc<Songs>) -> Result<Arc<Playlist>, PlaylistError> {
    // By name, through `Playlist::new`, the one constructor: it checks again
    // that each song exists, which here it always does.
    let sorted = Vec::from_iter(
        songs
            .sorted_list()
            .into_iter()
            .map(|song| song.name().to_string()),
    );
    Playlist::new(ALL_SONGS, &config::Playlist::new(&sorted), songs)
}

#[cfg(test)]
mod test {
    use std::path::Path;
    use std::sync::Arc;

    use crate::{config, songs, songs::Songs};

    fn test_registry() -> Arc<Songs> {
        songs::get_all_songs(Path::new("../../assets/songs"))
            .expect("Parse songs should have succeeded.")
    }

    /// A playlist's file is the name's YAML file; `all_songs` has none.
    #[test]
    fn playlist_file_is_the_names_yaml_file() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        use crate::util::NamedFile;
        assert_eq!(
            super::playlist_file(dir, "set"),
            Ok(NamedFile::New(dir.join("set.yaml")))
        );
        std::fs::write(dir.join("set.yml"), "songs: []\n").unwrap();
        assert_eq!(
            super::playlist_file(dir, "set"),
            Ok(NamedFile::Found(dir.join("set.yml")))
        );
        std::fs::write(dir.join("Other.yaml"), "songs: []\n").unwrap();
        assert_eq!(
            super::playlist_file(dir, "other"),
            Err(super::PlaylistFileError::CaseClash(crate::util::CaseClash(
                "Other.yaml".to_string()
            )))
        );
        std::fs::write(dir.join("all_songs.yaml"), "songs: []\n").unwrap();
        assert_eq!(
            super::playlist_file(dir, super::ALL_SONGS),
            Err(super::PlaylistFileError::Reserved("all_songs".to_string()))
        );
        assert!(super::is_reserved_name("all_songs"));
        assert!(!super::is_reserved_name("All_Songs"));
    }

    /// The playlist files are one per name, the `.yaml` over the `.yml`
    /// (named as not read), and never the reserved name's.
    #[test]
    fn playlist_files_are_one_per_name_and_not_all_songs() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        for file in [
            "set.yaml",
            "set.yml",
            "old.yml",
            "all_songs.yaml",
            "loud.YAML",
        ] {
            std::fs::write(dir.join(file), "songs: []\n").unwrap();
        }
        assert_eq!(
            super::playlist_files(dir).unwrap(),
            vec![
                super::PlaylistFile {
                    name: "old".to_string(),
                    path: dir.join("old.yml"),
                    unread: None,
                },
                super::PlaylistFile {
                    name: "set".to_string(),
                    path: dir.join("set.yaml"),
                    unread: Some(dir.join("set.yml")),
                },
            ]
        );
    }

    fn two_song_playlist(registry: Arc<Songs>) -> Arc<super::Playlist> {
        super::Playlist::new(
            "Test Playlist",
            &config::Playlist::new(&["Song 1".to_string(), "Song 2".to_string()]),
            registry,
        )
        .expect("Unable to create playlist")
    }

    #[test]
    fn test_playlist() {
        let playlist = two_song_playlist(test_registry());

        // Starts at the first element in the list.
        assert_eq!("Song 1", playlist.current().unwrap().name());

        // Previous should just stay at the beginning of the list, since it's at the start.
        playlist.prev();
        assert_eq!("Song 1", playlist.current().unwrap().name());

        // Next goes to the next entry.
        playlist.next();
        assert_eq!("Song 2", playlist.current().unwrap().name());

        // Next should just stay at the end of the list, since it's at the end.
        playlist.next();
        assert_eq!("Song 2", playlist.current().unwrap().name());

        // Prev goes to the previous entry.
        playlist.prev();
        assert_eq!("Song 1", playlist.current().unwrap().name());
    }

    #[test]
    fn position_tracking() {
        let playlist = two_song_playlist(test_registry());
        assert_eq!(playlist.position(), 0);

        playlist.next();
        assert_eq!(playlist.position(), 1);

        playlist.prev();
        assert_eq!(playlist.position(), 0);
    }

    #[test]
    fn empty_playlist() {
        let registry = test_registry();
        let playlist = super::Playlist {
            palettes: Vec::new(),
            name: "empty".to_string(),
            songs: vec![],
            transitions: vec![],
            fades: vec![],
            ambient: None,
            entry_ambient: vec![],
            position: Default::default(),
            registry,
            span: tracing::span!(tracing::Level::INFO, "test"),
        };
        assert!(playlist.current().is_none());
        assert!(playlist.next().is_none());
        assert!(playlist.prev().is_none());
    }

    #[test]
    fn name() {
        let playlist = two_song_playlist(test_registry());
        assert_eq!(playlist.name(), "Test Playlist");
    }

    #[test]
    fn songs_list() {
        let playlist = two_song_playlist(test_registry());
        assert_eq!(playlist.songs(), &["Song 1", "Song 2"]);
    }

    #[test]
    fn get_song_found() {
        let playlist = two_song_playlist(test_registry());
        let song = playlist.get_song("Song 1");
        assert!(song.is_some());
        assert_eq!(song.unwrap().name(), "Song 1");
    }

    #[test]
    fn get_song_not_found() {
        let playlist = two_song_playlist(test_registry());
        assert!(playlist.get_song("Nonexistent Song").is_none());
    }

    #[test]
    fn song_not_in_registry_error() {
        let registry = test_registry();
        let result = super::Playlist::new(
            "Bad Playlist",
            &config::Playlist::new(&["Song 1".to_string(), "No Such Song".to_string()]),
            registry,
        );
        let err = result.err().expect("should be an error");
        assert!(
            err.to_string().contains("No Such Song"),
            "error should mention missing song name: {}",
            err
        );
    }

    #[test]
    fn from_songs_all_songs_playlist() {
        let registry = test_registry();
        let all = super::from_songs(Arc::clone(&registry)).expect("from_songs");
        assert_eq!(all.name(), "all_songs");
        // Should contain all songs in the registry, sorted alphabetically.
        let names: Vec<&str> = all.songs().iter().map(|s| s.as_str()).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
        assert!(!names.is_empty());
    }

    #[test]
    fn next_returns_correct_song() {
        let playlist = two_song_playlist(test_registry());
        let song = playlist.next().unwrap();
        assert_eq!(song.name(), "Song 2");
    }

    #[test]
    fn prev_returns_correct_song() {
        let playlist = two_song_playlist(test_registry());
        playlist.next(); // move to Song 2
        let song = playlist.prev().unwrap();
        assert_eq!(song.name(), "Song 1");
    }

    #[test]
    fn display_impl() {
        let playlist = two_song_playlist(test_registry());
        let display = format!("{}", playlist);
        assert!(display.contains("Playlist (2 songs):"));
        assert!(display.contains("Song 1"));
        assert!(display.contains("Song 2"));
    }

    #[test]
    fn navigate_to_found() {
        let playlist = two_song_playlist(test_registry());
        assert_eq!(playlist.position(), 0);
        let song = playlist.navigate_to("Song 2");
        assert!(song.is_some());
        assert_eq!(song.unwrap().name(), "Song 2");
        assert_eq!(playlist.position(), 1);
        assert_eq!(playlist.current().unwrap().name(), "Song 2");
    }

    #[test]
    fn navigate_to_not_found() {
        let playlist = two_song_playlist(test_registry());
        let song = playlist.navigate_to("Nonexistent");
        assert!(song.is_none());
        // Position should not change
        assert_eq!(playlist.position(), 0);
    }

    #[test]
    fn navigate_to_entry_moves_to_an_entry() {
        let playlist = two_song_playlist(test_registry());
        let (song, moved) = playlist.navigate_to_entry(1, Some("Song 2")).unwrap();
        assert_eq!(song.name(), "Song 2");
        assert!(moved);
        assert_eq!(playlist.position(), 1);
        let (_, moved) = playlist.navigate_to_entry(0, None).unwrap();
        assert!(moved);
        assert_eq!(playlist.position(), 0);
    }

    #[test]
    fn navigate_to_entry_reaches_either_entry_of_a_repeated_song() {
        let registry = test_registry();
        let names = ["Song 1", "Song 2", "Song 1"].map(String::from);
        let playlist = super::Playlist::new("p", &config::Playlist::new(&names), registry).unwrap();
        let (song, _) = playlist.navigate_to_entry(2, Some("Song 1")).unwrap();
        assert_eq!(song.name(), "Song 1");
        assert_eq!(playlist.position(), 2);
        assert_eq!(playlist.entry(), Some(2));
    }

    #[test]
    fn navigate_to_entry_refuses_what_the_caller_did_not_expect() {
        let playlist = two_song_playlist(test_registry());
        let err = playlist.navigate_to_entry(1, Some("Song 1")).err().unwrap();
        assert!(matches!(
            err,
            super::EntryError::Changed { position: 1, .. }
        ));
        assert!(err.to_string().contains("playlist has changed"));
        assert_eq!(playlist.position(), 0);
        // An empty name expects nothing.
        assert!(playlist.navigate_to_entry(1, Some("")).is_ok());
    }

    #[test]
    fn navigate_to_entry_refuses_an_entry_past_the_end() {
        let playlist = two_song_playlist(test_registry());
        let err = playlist.navigate_to_entry(2, None).err().unwrap();
        assert_eq!(
            err,
            super::EntryError::OutOfRange {
                position: 2,
                len: 2
            }
        );
        assert_eq!(playlist.position(), 0);
    }

    #[test]
    fn navigate_to_the_entry_it_is_on_does_not_move() {
        let playlist = two_song_playlist(test_registry());
        let (_, moved) = playlist.navigate_to_entry(0, Some("Song 1")).unwrap();
        assert!(!moved);
    }

    #[test]
    fn navigate_to_entry_brings_an_off_list_song_back_on() {
        let registry = test_registry();
        let playlist = two_song_playlist(registry.clone());
        let off = registry.get("Song 2").unwrap();
        *playlist.position.write() = super::Cursor {
            index: 0,
            off_list: Some(off),
        };
        assert_eq!(playlist.entry(), None);
        let (_, moved) = playlist.navigate_to_entry(0, None).unwrap();
        assert!(moved);
        assert_eq!(playlist.entry(), Some(0));
    }

    #[test]
    fn navigate_to_first_song() {
        let playlist = two_song_playlist(test_registry());
        playlist.next(); // move to Song 2
        assert_eq!(playlist.position(), 1);
        let song = playlist.navigate_to("Song 1");
        assert!(song.is_some());
        assert_eq!(playlist.position(), 0);
    }

    #[test]
    fn display_with_missing_song_shows_error() {
        // Construct a Playlist directly (bypassing new()'s registry check)
        // to exercise the Display path for a song not in the registry.
        let registry = test_registry();
        let playlist = super::Playlist {
            palettes: Vec::new(),
            name: "broken".to_string(),
            songs: vec!["Song 1".to_string(), "Ghost Song".to_string()],
            transitions: vec![Default::default(); 2],
            fades: vec![Default::default(); 2],
            ambient: None,
            entry_ambient: vec![None, None],
            position: Default::default(),
            registry,
            span: tracing::span!(tracing::Level::INFO, "test"),
        };
        let display = format!("{}", playlist);
        assert!(
            display.contains("unable to find song"),
            "display should show error for missing song: {}",
            display
        );
        assert!(display.contains("Ghost Song"));
    }

    /// A playlist of songs with one track, `t`, written as `yaml`.
    fn playlist_from(yaml: &str) -> Result<Arc<super::Playlist>, super::PlaylistError> {
        let mut map = std::collections::HashMap::new();
        for name in ["A", "B", "C"] {
            map.insert(
                name.to_string(),
                Arc::new(songs::Song::new_for_test(name, &["t"])),
            );
        }
        let config: config::Playlist = ::config::Config::builder()
            .add_source(::config::File::from_str(yaml, ::config::FileFormat::Yaml))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();
        super::Playlist::new("p", &config, Arc::new(Songs::new(map)))
    }

    #[test]
    fn a_loop_break_hands_over_with_the_entries_fades() {
        let playlist = playlist_from(
            "songs:\n- song: A\n  fade_in: 1s\n- song: B\n  fade_out: 2s\n- song: C\n  fade_in: 3s\n",
        )
        .unwrap();
        let length = |f: Option<config::Fade>| f.map(|f| f.length.to_string());
        playlist.navigate_to("B");
        let on = playlist.loop_break(false);
        assert_eq!(on.target.unwrap().name(), "C");
        assert_eq!(length(on.fade_out), Some("2s".to_string()));
        assert_eq!(length(on.fade_in), Some("3s".to_string()));
        let back = playlist.loop_break(true);
        assert_eq!(back.target.unwrap().name(), "A");
        assert_eq!(length(back.fade_in), Some("1s".to_string()));
        // Breaking doesn't move: the cleanup does.
        assert_eq!(playlist.current().unwrap().name(), "B");
    }

    #[test]
    fn can_move_is_false_at_either_end() {
        let playlist = playlist_from("songs:\n- A\n- B\n").unwrap();
        assert!(!playlist.can_move(true));
        assert!(playlist.can_move(false));
        playlist.navigate_to("B");
        assert!(playlist.can_move(true));
        assert!(!playlist.can_move(false));
    }

    #[test]
    fn off_the_list_before_the_first_entry_previous_can_move_onto_it() {
        // Off the list at position 0, previous lands on entry 0, so
        // it is no end of the list for previous.
        let old = playlist_from("songs:\n- B\n- A\n- C\n").unwrap();
        let new = playlist_from("songs:\n- A\n- C\n").unwrap();
        new.follow(&old, true);
        assert_eq!((new.entry(), new.position()), (None, 0));
        assert!(new.can_move(true));
        assert_eq!(new.peek_prev().unwrap().name(), "A");
        assert_eq!(new.prev().unwrap().name(), "A");
        assert_eq!(new.entry(), Some(0));
        assert!(!new.can_move(true));
    }

    #[test]
    fn an_edit_keeps_the_place_by_song() {
        // The new list keeps the place by song, not at its first entry.
        let old = playlist_from("songs:\n- A\n- B\n- C\n").unwrap();
        old.navigate_to("B");
        let new = playlist_from("songs:\n- B\n- A\n- C\n").unwrap();
        new.follow(&old, true);
        assert_eq!(new.current().unwrap().name(), "B");
        assert_eq!(new.entry(), Some(0));

        // On the second of a song's entries, the second it keeps.
        let old = playlist_from("songs:\n- A\n- B\n- A\n").unwrap();
        old.next();
        old.next();
        let new = playlist_from("songs:\n- C\n- A\n- A\n").unwrap();
        new.follow(&old, true);
        assert_eq!(new.entry(), Some(2));
    }

    /// A registry of 4-second songs on disk: A loops with no grid, B has
    /// one at 120 bpm in 4/4.
    fn songs_on_disk() -> (Arc<Songs>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        for (name, extra) in [
            ("A", "loop_playback: true\n"),
            ("B", "tempo:\n  bpm: 120\n  time_signature: 4/4\n"),
        ] {
            let song_dir = dir.path().join(name);
            std::fs::create_dir_all(&song_dir).unwrap();
            crate::testutil::write_wav(song_dir.join("t.wav"), vec![vec![0_i32; 8000 * 4]], 8000)
                .unwrap();
            std::fs::write(
                song_dir.join("song.yaml"),
                format!("name: {name}\ntracks:\n  - name: t\n    file: t.wav\n{extra}"),
            )
            .unwrap();
        }
        (songs::get_all_songs(dir.path()).unwrap(), dir)
    }

    /// The playlist written as `yaml`.
    fn config_from(yaml: &str) -> config::Playlist {
        ::config::Config::builder()
            .add_source(::config::File::from_str(yaml, ::config::FileFormat::Yaml))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap()
    }

    #[test]
    fn a_write_refuses_a_fade_longer_than_the_song_under_it() {
        // A fade in measures is bounded as one in seconds is: a million
        // measures would save a 33-day ending.
        let (registry, _dir) = songs_on_disk();
        let long = config_from("songs:\n- song: A\n  fade_out: 1000000measures\n- B\n");
        let err = super::validate_for_write(&long, &registry)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("song A: fade_out") && err.contains("B"),
            "{err}"
        );
        // Loading it is another matter: the player cuts it short instead.
        assert!(super::Playlist::new("p", &long, Arc::clone(&registry)).is_ok());

        let fits =
            config_from("songs:\n- song: A\n  fade_out: 1measure\n- song: B\n  fade_in: 1s\n");
        assert!(super::validate_for_write(&fits, &registry).is_ok());
        let long_in = config_from("songs:\n- A\n- song: B\n  fade_in: 3measures\n");
        assert!(super::validate_for_write(&long_in, &registry).is_err());
    }

    #[test]
    fn a_song_playing_that_an_edit_takes_away_stays_current() {
        let old = playlist_from("songs:\n- song: A\n  fade_out: 2s\n- B\n- C\n").unwrap();
        old.navigate_to("B");
        let new = playlist_from("songs:\n- A\n- C\n").unwrap();
        new.follow(&old, true);
        assert_eq!(new.current().unwrap().name(), "B");
        assert_eq!(new.entry(), None);
        // C took its place: next goes there, previous to A, and a loop
        // break has no fade out of B's to take.
        assert_eq!(new.next_entry(), Some(1));
        assert_eq!(new.peek_next().unwrap().name(), "C");
        assert_eq!(new.peek_prev().unwrap().name(), "A");
        assert!(new.can_move(true) && new.can_move(false));
        let on = new.loop_break(false);
        assert_eq!(on.target.unwrap().name(), "C");
        assert!(on.fade_out.is_none());
        assert_eq!(new.next().unwrap().name(), "C");
        assert_eq!(new.entry(), Some(1));

        // Taken from the end: nothing after it.
        let new = playlist_from("songs:\n- A\n").unwrap();
        new.follow(&old, true);
        assert!(!new.can_move(false));
        assert_eq!(new.next_entry(), None);
        assert_eq!(new.next().unwrap().name(), "B");

        // Not playing, it gives way to the entry in its place.
        let new = playlist_from("songs:\n- A\n- C\n").unwrap();
        new.follow(&old, false);
        assert_eq!(new.current().unwrap().name(), "C");
        assert_eq!(new.entry(), Some(1));
    }

    #[test]
    fn a_song_off_the_list_no_longer_playing_gives_way() {
        // Stopped or finished, the song taken away gives way, so Play does
        // not start it again.
        let old = playlist_from("songs:\n- A\n- B\n- C\n").unwrap();
        old.navigate_to("B");
        let new = playlist_from("songs:\n- A\n- C\n").unwrap();
        new.follow(&old, true);
        assert!(new.settle());
        assert_eq!(new.current().unwrap().name(), "C");
        assert_eq!(new.entry(), Some(1));
        assert!(!new.settle(), "on an entry, it stays there");
        assert_eq!(new.entry(), Some(1));

        // Taken from the end, where next has nothing to land on: the last.
        let new = playlist_from("songs:\n- A\n").unwrap();
        new.follow(&old, true);
        assert!(new.settle());
        assert_eq!(new.current().unwrap().name(), "A");
        assert_eq!(new.entry(), Some(0));
    }

    #[test]
    fn transitions_must_name_the_songs_tracks() {
        let err = playlist_from("songs:\n- song: A\n  fade_out: {length: 2s, exclude: [click]}\n")
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("song A") && err.contains("click"), "{err}");
    }
}
