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
//! A project read for comparing: everything [`super::describe_changes`]
//! needs of one state, worked out once. A cue's place among its song's
//! sections and a colour's slot depend on the state the cue is in, so they
//! are read here, with that state's tempo map and palette.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::path::{Component, Path};
use std::time::Duration;

use super::{Anchor, Colour, CueSummary, Effect, Place, SectionRef, Setting};
use crate::config::{self, Player, Profile};
use crate::lighting::effects::LayerSet;
use crate::lighting::parser::DiskReader;
use crate::lighting::parser::document::{
    self, Cue, CueEffect, Document, LayerCommandParam, TimestampKind,
};
use crate::lighting::parser::edit::{Field, field};
use crate::lighting::parser::layout::{Layout, layout};
use crate::lighting::parser::palette::{hex, slot_of};
use crate::lighting::parser::utils::{parse_color_string, unquoted};
use crate::lighting::types::Venue;
use crate::project::Manifest;
use crate::tempo::TempoMap;

/// One state of a project, read as the player loads it.
pub struct Snapshot {
    pub(super) config_file: String,
    pub(super) player: Player,
    pub(crate) manifest: Manifest,
    /// The songs that load, by name.
    pub(crate) songs: Vec<SongState>,
    /// The songs that do not: their config's path, their name as the
    /// player gives it, and why.
    pub(crate) failed: Vec<(String, String, String)>,
    pub(crate) playlists: Vec<PlaylistState>,
    pub(super) profiles: Vec<ProfileState>,
    pub(super) venues: Vec<VenueState>,
    /// The files a song, a playlist, a profile, a venue or the config
    /// accounts for: a change to any other is told as a file's.
    pub(super) accounted: BTreeSet<String>,
}

pub(crate) struct SongState {
    pub file: String,
    /// Every file of the project it is made of: its `song.yaml`, its
    /// tracks' audio, its MIDI files and its light shows.
    pub files: Vec<String>,
    pub name: String,
    pub config: config::Song,
    pub length_ms: f64,
    pub tracks: Vec<TrackState>,
    pub shows: Vec<ShowState>,
    /// Its MIDI file and its MIDI light shows' files, by their paths from
    /// the song's folder (so a song moved to another folder keeps them),
    /// with their hashes.
    pub midi: Vec<(String, Option<String>)>,
}

pub(crate) struct TrackState {
    pub name: String,
    /// Its file in the project; `None` for one outside it.
    pub file: Option<String>,
    pub channel: u16,
    pub sha256: Option<String>,
    /// How long its file plays; `None` where only the song's text is read.
    pub duration_ms: Option<f64>,
}

impl TrackState {
    /// A track as a `song.yaml` names it, its file read no further: its file
    /// as written, from the song's folder.
    pub(super) fn named(track: &config::Track) -> TrackState {
        TrackState {
            name: track.name().to_string(),
            file: Some(track.file().to_string()),
            channel: track.file_channel().unwrap_or(1),
            sha256: None,
            duration_ms: None,
        }
    }
}

pub(crate) struct ShowState {
    /// Its path from the song's folder: the same show in a song moved to
    /// another folder.
    pub named: String,
    pub file: String,
    pub sha256: Option<String>,
    /// The file as a document, or why it does not read as one.
    pub read: Result<ShowRead, String>,
}

pub(crate) struct ShowRead {
    /// Each show's cues, by the show's name.
    pub shows: BTreeMap<String, Vec<CueState>>,
    pub tempo: Option<document::TempoSection>,
    /// The file's palette slots and the default colour of each.
    pub palette: BTreeMap<String, Colour>,
}

pub(crate) struct CueState {
    /// Where it is written: a cue at the same key in two states is the
    /// same cue.
    pub key: String,
    /// For one written at a bar, where it is in its section: the section,
    /// and the bars and beat from its start. A cue at the same place in the
    /// same section is the same cue, however far the section moved.
    pub within: Option<String>,
    pub place: Place,
    pub summary: CueSummary,
}

pub(crate) struct PlaylistState {
    pub name: String,
    pub file: String,
    /// The playlist, or why it does not read.
    pub read: Result<config::Playlist, String>,
}

pub(super) struct ProfileState {
    /// The same profile in two states: its file in the profiles folder,
    /// else its hostname, else its place in the config.
    pub id: String,
    /// What it is called: its hostname, else its file's name, else its
    /// place (`#1`).
    pub key: String,
    pub file: String,
    pub profile: Profile,
}

pub(super) struct VenueState {
    pub file: String,
    pub name: String,
    pub venue: Venue,
}

impl Snapshot {
    /// Reads the project whose player config is at `config_path`, whose
    /// files are `manifest`'s (as the caller has them: a manifest is not
    /// made again here, which would read every audio file through). An error
    /// is a config the player cannot start with at all.
    pub fn read(config_path: &Path, manifest: Manifest) -> Result<Snapshot, Box<dyn Error>> {
        let dir = crate::util::project_dir_of(config_path);
        let root = dir.canonicalize().unwrap_or(dir);
        let name = config_path.file_name().ok_or("the config has no name")?;
        let config_path = root.join(name);
        let player = Player::deserialize(&config_path)?;
        let layers = player.layer_set();
        let default_metronome = player.metronome().is_some_and(|m| m.enabled);
        let loaded = crate::songs::get_all_songs_with_defaults(
            &player.songs(&config_path),
            default_metronome,
            &layers,
        )?;

        let mut accounted = BTreeSet::new();
        let config_file = relative(&root, &config_path).unwrap_or_default();
        accounted.insert(config_file.clone());

        let mut songs = Vec::new();
        let mut failed = Vec::new();
        for song in loaded.sorted_list() {
            match SongState::read(&root, &manifest, &layers, &song, &mut accounted) {
                Some(Ok(song)) => songs.push(song),
                Some(Err(unread)) => failed.push(unread),
                None => {}
            }
        }
        failed.extend(loaded.failures().iter().filter_map(|failure| {
            let file = relative(&root, failure.config_path())?;
            accounted.insert(file.clone());
            // Paths in it from the project, so that the same failure
            // reads the same wherever the state was read.
            let why = failure.error().replace(
                &format!("{}{}", root.display(), std::path::MAIN_SEPARATOR),
                "",
            );
            Some((file, failure.name().to_string(), why))
        }));

        let mut playlists = Vec::new();
        let legacy = player.legacy_playlist(&config_path);
        let mut loaded_legacy_name = false;
        let listed = crate::playlist::files_of(
            Some(&player.playlists_dir_or_default(&config_path)),
            legacy.as_deref(),
        )?;
        for file in listed {
            // Where the player reads it from, as `project::check` does.
            if legacy.as_deref() == Some(file.path.as_path())
                && (!crate::playlist::legacy_wanted(loaded_legacy_name) || !file.path.exists())
            {
                continue;
            }
            let Some(path) = relative(&root, &file.path) else {
                continue;
            };
            let read = config::Playlist::deserialize(&file.path).map_err(|e| e.to_string());
            loaded_legacy_name |= read.is_ok() && file.name == crate::playlist::LEGACY_NAME;
            accounted.insert(path.clone());
            playlists.push(PlaylistState {
                name: file.name,
                file: path,
                read,
            });
        }

        let profiles_dir = player.resolved_profiles_dir(&config_path);
        let profiles = player
            .all_profiles()
            .iter()
            .enumerate()
            .map(|(i, profile)| {
                let file = match (profile.source_file(), &profiles_dir) {
                    (Some(source), Some(dir)) => {
                        relative(&root, &dir.join(source)).unwrap_or_else(|| source.to_string())
                    }
                    _ => config_file.clone(),
                };
                accounted.insert(file.clone());
                let place = format!("#{}", i + 1);
                let key = profile
                    .hostname()
                    .or(profile.source_file())
                    .unwrap_or(&place)
                    .to_string();
                let id = match profile.source_file() {
                    Some(source) => format!("file:{source}"),
                    None => format!("host:{}", profile.hostname().unwrap_or(&place)),
                };
                ProfileState {
                    id,
                    key,
                    file,
                    profile: profile.clone(),
                }
            })
            .collect();

        // Every profile's venues directory, as each would load its lighting.
        let mut dirs: Vec<String> = player
            .all_profiles()
            .iter()
            .map(|p| p.dmx().and_then(|dmx| dmx.lighting()))
            .chain([None])
            .map(|lighting| crate::config::lighting::venues_dir(lighting).to_string())
            .collect();
        dirs.sort();
        dirs.dedup();
        let mut venues = Vec::new();
        for dir in dirs {
            for declared in crate::lighting::project_files::venues(&root.join(dir)).items {
                let Some(file) = relative(&root, &declared.file) else {
                    continue;
                };
                accounted.insert(file.clone());
                if venues.iter().any(|v: &VenueState| v.name == declared.name) {
                    continue;
                }
                venues.push(VenueState {
                    file,
                    name: declared.name,
                    venue: declared.item,
                });
            }
        }

        Ok(Snapshot {
            config_file,
            player,
            manifest,
            songs,
            failed,
            playlists,
            profiles,
            venues,
            accounted,
        })
    }

    pub(super) fn sha256(&self, file: &str) -> Option<String> {
        self.manifest.files.get(file).map(|e| e.sha256.clone())
    }
}

impl SongState {
    fn read(
        root: &Path,
        manifest: &Manifest,
        layers: &LayerSet,
        song: &crate::songs::Song,
        accounted: &mut BTreeSet<String>,
    ) -> Option<Result<SongState, (String, String, String)>> {
        let config_path = song.config_path()?;
        let file = relative(root, config_path)?;
        accounted.insert(file.clone());
        let config = match config::Song::deserialize(config_path) {
            Ok(config) => config,
            Err(e) => return Some(Err((file, song.name().to_string(), e.to_string()))),
        };
        let folder = config_path.parent().unwrap_or(root);
        let mut files = vec![file.clone()];
        let mut sha = |path: &Path| {
            let file = relative(root, path)?;
            let entry = manifest.files.get(&file).map(|e| e.sha256.clone());
            accounted.insert(file.clone());
            if !files.contains(&file) {
                files.push(file.clone());
            }
            Some((file, entry))
        };
        let named = |path: &Path, file: &str| relative(folder, path).unwrap_or(file.to_string());
        let tracks = song
            .tracks()
            .iter()
            .map(|track| {
                let (file, sha256) = sha(track.file()).unzip();
                TrackState {
                    name: track.name().to_string(),
                    file,
                    channel: track.file_channel(),
                    sha256: sha256.flatten(),
                    duration_ms: Some(ms(track.duration())),
                }
            })
            .collect();
        let midi = song
            .midi_playback()
            .map(|midi| midi.file_path())
            .into_iter()
            .chain(song.light_shows().iter().map(|show| show.dmx_file_path()))
            .filter_map(|path| {
                let (file, entry) = sha(path)?;
                Some((named(path, &file), entry))
            })
            .collect();
        let tempo = song.lighting_tempo_map();
        let length = song.length();
        let shows = song
            .dsl_lighting_shows()
            .iter()
            .filter_map(|show| {
                let (file, sha256) = sha(show.file_path())?;
                let read = crate::util::read_to_string(show.file_path())
                    .map_err(|e| e.to_string())
                    .and_then(|text| {
                        ShowRead::of_text(
                            layers,
                            &text,
                            Some(show.file_path()),
                            tempo.as_ref(),
                            length,
                            &config,
                        )
                    });
                Some(ShowState {
                    named: named(show.file_path(), &file),
                    file,
                    sha256,
                    read,
                })
            })
            .collect();
        Some(Ok(SongState {
            file,
            files,
            name: song.name().to_string(),
            length_ms: ms(length),
            tracks,
            shows,
            midi,
            config,
        }))
    }
}

impl ShowRead {
    /// The light show `text`, at `path` (which its `include`s are read
    /// from), as a document, its cues placed with its song's `tempo` and
    /// sections.
    pub(super) fn of_text(
        layers: &LayerSet,
        text: &str,
        path: Option<&Path>,
        tempo: Option<&TempoMap>,
        length: Duration,
        song: &config::Song,
    ) -> Result<ShowRead, String> {
        let read = document::document(text, path);
        let document = read
            .document
            .ok_or_else(|| read.error.unwrap_or_default())?;
        let laid = layout(layers, text, path, tempo, &DiskReader, length);
        let palette = palette(&document, song);
        let shows = document
            .shows
            .iter()
            .map(|show| {
                let times = laid_out(&laid, &show.name);
                let written = written_bars(&show.cues);
                let cues = show
                    .cues
                    .iter()
                    .enumerate()
                    .map(|(i, cue)| {
                        let (place, within) = place(
                            cue,
                            times.get(i).copied().flatten(),
                            written[i],
                            tempo,
                            song,
                        );
                        CueState {
                            key: key(cue),
                            within,
                            place,
                            summary: summary(cue, &palette),
                        }
                    })
                    .collect();
                (show.name.clone(), cues)
            })
            .collect();
        Ok(ShowRead {
            shows,
            tempo: document.tempo.clone(),
            palette: document
                .palette
                .iter()
                .flat_map(|p| p.slots.iter())
                .map(|slot| (slot.name.clone(), colour(&slot.value, &BTreeMap::new())))
                .collect(),
        })
    }
}

/// The colour each slot plays in for the song: the song's override, else
/// the file's default, as written.
fn palette(document: &Document, song: &config::Song) -> BTreeMap<String, String> {
    let mut slots: BTreeMap<String, String> = document
        .palette
        .iter()
        .flat_map(|p| p.slots.iter())
        .map(|slot| (slot.name.clone(), unquoted(&slot.value).to_string()))
        .collect();
    for (slot, colour) in song.palette() {
        if slots.contains_key(slot) {
            slots.insert(slot.clone(), colour.clone());
        }
    }
    slots
}

/// When each of the show `name`'s written cues fires, by its place among
/// them; `None` for one the layout does not have.
fn laid_out(laid: &Layout, name: &str) -> Vec<Option<f64>> {
    let Some(show) = laid.shows.iter().find(|show| show.name == name) else {
        return Vec::new();
    };
    let mut times = Vec::new();
    for cue in &show.cues {
        let i = cue.index as usize;
        if times.len() <= i {
            times.resize(i + 1, None);
        }
        times[i] = Some(cue.ms);
    }
    times
}

fn key(cue: &Cue) -> String {
    let at = &cue.timestamp;
    match at.kind {
        TimestampKind::MeasureBeat => format!(
            "@{}/{}+{}",
            at.measure.unwrap_or_default(),
            at.beat.unwrap_or(1.0),
            cue.offset_measures.unwrap_or_default()
        ),
        TimestampKind::Absolute => format!("@{}ms", at.ms.unwrap_or_default()),
    }
}

/// The bar and beat each of `cues` is written at, as the player numbers
/// it (`@M/B` plus the measure offsets of the cues before it); `None` for
/// one written in seconds.
fn written_bars(cues: &[Cue]) -> Vec<Option<(u32, f64)>> {
    let mut offset = 0u32;
    cues.iter()
        .map(|cue| {
            let ts = &cue.timestamp;
            let at = (ts.kind == TimestampKind::MeasureBeat).then(|| {
                (
                    ts.measure.unwrap_or(1).saturating_add(offset),
                    ts.beat.unwrap_or(1.0),
                )
            });
            if cue.reset_measures == Some(true) {
                offset = 0;
            }
            offset = offset.saturating_add(cue.offset_measures.unwrap_or(0));
            at
        })
        .collect()
}

/// Where `cue`, firing at `ms`, is in its song, and where in its section
/// for one written at a bar ([`CueState::within`]). One written at a bar
/// is at that bar whether or not the song's tempo is known (`written`):
/// only its time needs the tempo.
fn place(
    cue: &Cue,
    ms: Option<f64>,
    written: Option<(u32, f64)>,
    tempo: Option<&TempoMap>,
    song: &config::Song,
) -> (Place, Option<String>) {
    let anchor = match cue.timestamp.kind {
        TimestampKind::MeasureBeat => Anchor::Bars,
        TimestampKind::Absolute => Anchor::Seconds,
    };
    let at = ms
        .zip(tempo)
        .map(|(ms, tempo)| {
            tempo.time_to_measure_beat(Duration::from_secs_f64(ms.max(0.0) / 1000.0))
        })
        .or(written);
    let sections = song.sections();
    let i = at.and_then(|at| section_at(sections, at));
    let section = i.map(|i| section_ref(sections, i));
    let starts_section = i.zip(at).is_some_and(|(i, (bar, beat))| {
        sections[i].start_measure as u32 == bar
            && (sections[i].start_beat.unwrap_or(1.0) - beat).abs() < 1e-6
    });
    let within = match (anchor, &section, i, at) {
        (Anchor::Bars, Some(section), Some(i), Some((bar, beat))) => Some(format!(
            "{}#{}+{}/{:.3}",
            section.name,
            section.number.unwrap_or(1),
            bar as i64 - sections[i].start_measure as i64,
            beat
        )),
        _ => None,
    };
    let place = Place {
        anchor,
        ms,
        bar: at.map(|(bar, _)| bar),
        beat: at.map(|(_, beat)| beat),
        section,
        starts_section,
    };
    (place, within)
}

/// Which of `sections` a bar and beat is in: the last that starts at or
/// before it and ends after it.
pub(crate) fn section_at(sections: &[config::Section], (bar, beat): (u32, f64)) -> Option<usize> {
    let at = (bar as f64, beat);
    let before = |(m, b): (f64, f64), (n, c): (f64, f64)| m < n || (m == n && b <= c);
    sections.iter().rposition(|s| {
        let start = (s.start_measure as f64, s.start_beat.unwrap_or(1.0));
        let end = (s.end_measure as f64, s.end_beat.unwrap_or(1.0));
        before(start, at) && !before(end, at)
    })
}

/// The `i`th section by its name, numbered among those that share it.
pub(crate) fn section_ref(sections: &[config::Section], i: usize) -> SectionRef {
    let name = &sections[i].name;
    let shared = sections.iter().filter(|s| &s.name == name).count() > 1;
    SectionRef {
        name: name.clone(),
        number: shared.then(|| sections[..=i].iter().filter(|s| &s.name == name).count()),
    }
}

fn summary(cue: &Cue, palette: &BTreeMap<String, String>) -> CueSummary {
    CueSummary {
        effects: cue.effects.iter().map(|e| effect(e, palette)).collect(),
        commands: cue
            .commands
            .iter()
            .map(|command| {
                let params: Vec<String> = LayerCommandParam::ALL
                    .iter()
                    .filter_map(|(param, name)| {
                        command
                            .param(*param)
                            .map(|value| format!("{name}: {value}"))
                    })
                    .collect();
                format!("{}({})", command.command.keyword(), params.join(", "))
            })
            .collect(),
        sequences: cue
            .sequences
            .iter()
            .map(|reference| {
                let mut text = String::new();
                if reference.stop == Some(true) {
                    text.push_str("stop ");
                }
                text.push_str(&reference.name);
                for arg in reference.args.iter().flatten() {
                    if let Some(value) = &arg.value {
                        text.push_str(&format!(" {}: {value}", arg.name));
                    }
                }
                if let Some(count) = reference.loop_.as_deref().filter(|l| !l.is_empty()) {
                    text.push_str(&format!(" loop: {count}"));
                }
                text
            })
            .collect(),
        look: crate::edit::looks::read_look(cue),
    }
}

fn effect(written: &CueEffect, palette: &BTreeMap<String, String>) -> Effect {
    let kind = written.effect.kind;
    let mut colours = Vec::new();
    let mut params = Vec::new();
    for param in &written.effect.params {
        if matches!(field(kind, &param.name), Some(Field::Color { .. })) {
            colours.push(colour(&param.value, palette));
        } else {
            params.push(Setting {
                name: param.name.clone(),
                value: param.value.clone(),
            });
        }
    }
    Effect {
        groups: written.groups.clone(),
        effect: kind,
        colours,
        params,
    }
}

/// A colour as written, the slot it refers to, and what it plays as with
/// `palette`'s slots.
pub(super) fn colour(written: &str, palette: &BTreeMap<String, String>) -> Colour {
    let written = unquoted(written.trim()).to_string();
    let slot = slot_of(&written).map(str::to_string);
    let plays = match &slot {
        Some(slot) => palette.get(slot).map(String::as_str),
        None => Some(written.as_str()),
    };
    Colour {
        hex: plays.and_then(parse_color_string).map(|c| hex(&c)),
        slot,
        written,
    }
}

pub(super) fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// `path` as a path in the project at `root`: its components after
/// `root`'s, `..` taken back. `None` for one outside it.
fn relative(root: &Path, path: &Path) -> Option<String> {
    let rest = path.strip_prefix(root).ok()?;
    let mut parts: Vec<&str> = Vec::new();
    for component in rest.components() {
        match component {
            Component::Normal(name) => parts.push(name.to_str()?),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            _ => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}
