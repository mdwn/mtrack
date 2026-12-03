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
//! A song made from a set of files (`song.create`), in two steps. [`propose`]
//! reads the files and says what song they make: its tracks named from the
//! files (and from the names the project's profiles route, where one
//! plainly fits), split by channel as mtrack splits a folder's, the click
//! found by its name, and the tempo guessed from the click or a MIDI file.
//! The caller shows it, has it confirmed or changed, and [`create`] writes
//! the song's `song.yaml` from what was confirmed. Its inverse is
//! `song.remove` ([`super::remove`]) of the song it made.
//!
//! A proposal guesses nothing it cannot read from the files: no sections,
//! no lighting but the light show files given, and no routing. A track no
//! profile routes keeps its name and plays nowhere until a profile does
//! (`audio::routing` says which).
//!
//! Like the other operations, it works on text and says what to write, so a
//! caller that keeps a project as a list of files (the Nonchord hub's
//! draft) makes a song as the player would; it reads the files themselves
//! from where they are on disk.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{OpError, SongOp, apply, checked, new_file};
use crate::audio::midi_tempo::{self, GuessSource};
use crate::config::{LightShow, LightingShow, Song, TempoConfig, Track};
use crate::songs::{FileKind, channel_track_names, deduplicate_names, is_hidden};

/// What a set of files makes as a song: the song [`create`] writes, once it
/// has been confirmed or changed. Each field may be changed before then.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Proposal {
    /// The song's name: the one asked for, else the start the audio files'
    /// names share (`Paper Moon` of `Paper Moon - Bass.wav` and
    /// `Paper Moon - Keys.wav`). Empty when neither says, for the caller to
    /// ask: [`create`] refuses a song with no name.
    pub name: String,
    /// The audio tracks, in the files' name order and each file's channel
    /// order.
    pub tracks: Vec<ProposedTrack>,
    /// The MIDI file the song plays, as named in its folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midi_file: Option<String>,
    /// MIDI files of DMX (named `dmx_…`), each played as a light show.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub light_shows: Vec<String>,
    /// `.light` files, the song's light shows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lighting: Vec<String>,
    /// The tempo map written as the song's `tempo:`. Proposed as the guess
    /// only when no click track gives the song its beats; with a click, it
    /// is left out and mtrack reads the beats from the click as the song
    /// plays. Set it to write a tempo of the caller's (a typed BPM).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tempo: Option<TempoConfig>,
    /// The tempo the files say, and which of them says it: what to show
    /// beside `tempo`, whether or not it is written. Never written itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guessed_tempo: Option<TempoGuess>,
    /// The files that are no part of the song, and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unused: Vec<UnusedFile>,
}

/// An audio track a proposal makes: one channel of one file.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ProposedTrack {
    /// Its name: what `track_mappings` must name for it to play.
    pub name: String,
    /// Its file, as named in the song's folder.
    pub file: String,
    /// The channel of the file it plays, 1 and up.
    pub file_channel: u16,
    /// How many channels the file has: a stereo file is two tracks (or one,
    /// for a click), which a caller may show as one.
    pub channels: u16,
    /// What its file's name says it is.
    pub role: TrackRole,
    /// Where its name came from.
    pub named: NamedFrom,
}

/// What a track's file name says it is.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrackRole {
    /// The click: a word of its name is `click`, `clk` or `metronome`.
    Click,
    /// Spoken cues for the band: a word of its name is `guide`, `guides`,
    /// `cue` or `cues`.
    Guide,
    /// Anything else: an instrument, a backing track.
    Other,
}

/// Where a proposed track's name came from.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NamedFrom {
    /// Its file's name, as mtrack names a folder's tracks: lowercase words
    /// joined by hyphens, the start the files' names share left off, and
    /// `-l`/`-r` (or `-1`, `-2`, …) for each channel of a file of more than
    /// one.
    File,
    /// A name the project's profiles route, whose words its file's name has
    /// and the only one: `bass` for `PM_Bass DI.wav` when a profile routes
    /// `bass`.
    Routed,
    /// `click`, which mtrack reads a song's beats from: the one file whose
    /// name says click, its first channel only when it has more than one.
    Click,
}

/// A tempo read from a proposal's files.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TempoGuess {
    /// What it was read from: the MIDI file (`midi`) or the click's beats
    /// (`beat_grid`).
    pub from: GuessSource,
    /// It, as a song's `tempo:` writes it.
    pub tempo: TempoConfig,
}

/// A file given to [`propose`] that the song does not use.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UnusedFile {
    /// Its name.
    pub file: String,
    /// Why it is not used, in a sentence.
    pub why: String,
}

/// The words of a file name that say it is the click.
const CLICK_WORDS: &[&str] = &["click", "clk", "metronome"];
/// The words of a file name that say it is a guide (spoken cues).
const GUIDE_WORDS: &[&str] = &["guide", "guides", "cue", "cues"];
/// The track name mtrack reads a song's beats from.
const CLICK: &str = "click";

/// What the files `files` make as a song, named `name` when given. Each
/// file is read where it is, and is named in the song's folder by its own
/// file name. `routed` is the track names the project's profiles route
/// (`audio::routing::routed_names`), which a track is named by when its
/// file's name plainly means one of them. Reads each audio file's header,
/// and the click's audio to find its beats: call it off an async worker.
pub fn propose(name: Option<&str>, files: &[PathBuf], routed: &BTreeSet<String>) -> Proposal {
    let mut proposal = Proposal {
        name: name.unwrap_or_default().to_string(),
        tracks: vec![],
        midi_file: None,
        light_shows: vec![],
        lighting: vec![],
        tempo: None,
        guessed_tempo: None,
        unused: vec![],
    };
    let mut unused_files = vec![];
    let mut unused = |file: &str, why: &str| {
        unused_files.push(UnusedFile {
            file: file.to_string(),
            why: why.to_string(),
        })
    };

    // By name, as a folder is read, so the tracks come in the same order
    // however the files were given.
    let mut named: BTreeMap<String, &Path> = BTreeMap::new();
    for path in files {
        let Some(file) = path.file_name().and_then(|n| n.to_str()) else {
            unused(&path.to_string_lossy(), "its name cannot be read");
            continue;
        };
        if named.insert(file.to_string(), path).is_some() {
            unused(file, "another file has this name");
        }
    }

    let mut audio: Vec<(String, &Path, u16)> = vec![];
    let mut midi: Option<(String, &Path)> = None;
    let mut light_shows = vec![];
    let mut lighting = vec![];
    for (file, path) in &named {
        if is_hidden(Path::new(file)) {
            unused(file, "it is a hidden file");
            continue;
        }
        match FileKind::of(Path::new(file)) {
            FileKind::Audio => match crate::songs::Track::load_tracks(&path.to_path_buf()) {
                Ok(tracks) if tracks.is_empty() => unused(file, "it has no audio channels"),
                Ok(tracks) => audio.push((file.clone(), path, tracks.len() as u16)),
                Err(e) => unused(file, &format!("it could not be read as audio: {e}")),
            },
            FileKind::Midi if crate::songs::is_dmx_light_show(stem(file)) => {
                light_shows.push(file.clone())
            }
            FileKind::Midi if midi.is_none() => midi = Some((file.clone(), path)),
            FileKind::Midi => unused(file, "a song plays one MIDI file, and this is another"),
            FileKind::Lighting => lighting.push(file.clone()),
            FileKind::Directory | FileKind::Other => {
                unused(file, "it is not an audio, MIDI or light show file")
            }
        }
    }

    let stems: Vec<&str> = audio.iter().map(|(file, _, _)| stem(file)).collect();
    let shared = shared_start(&stems);
    if proposal.name.is_empty() {
        proposal.name = shared
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_string();
    }
    // A stem that is nothing but separators once the shared start is off
    // (`Song - _`) keeps its whole name.
    let bases: Vec<String> = stems
        .iter()
        .map(
            |stem| match crate::util::to_kebab_case(&stem[shared.len()..]) {
                base if base.is_empty() => crate::util::to_kebab_case(stem),
                base => base,
            },
        )
        .collect();
    let roles: Vec<TrackRole> = bases.iter().map(|base| role_of(base)).collect();
    let clicks = roles.iter().filter(|&&r| r == TrackRole::Click).count();

    // Each file's tracks: the click by its own rule, the rest by a routed
    // name where exactly one fits and no other file takes it too.
    let mut names: Vec<Option<(String, NamedFrom)>> = audio
        .iter()
        .zip(&bases)
        .zip(&roles)
        .map(|(((_, _, channels), base), role)| {
            match (role, clicks) {
                (TrackRole::Click, 1) => {
                    let from = if *channels == 1 && base == CLICK {
                        NamedFrom::File
                    } else {
                        NamedFrom::Click
                    };
                    return Some((CLICK.to_string(), from));
                }
                // Which of several is the click is not guessed, by a
                // routed `click` or otherwise.
                (TrackRole::Click, _) => return None,
                _ => {}
            }
            routed_base(base, *channels, routed).map(|b| (b, NamedFrom::Routed))
        })
        .collect();
    // A routed name another file has too, by either rule, is given up.
    let mut taken: BTreeMap<String, usize> = BTreeMap::new();
    for (name, base) in names.iter().zip(&bases) {
        let name = name.as_ref().map_or(base, |(n, _)| n);
        *taken.entry(name.clone()).or_default() += 1;
    }
    for name in &mut names {
        if name.as_ref().is_some_and(|(n, from)| {
            *from == NamedFrom::Routed && taken.get(n).is_some_and(|&count| count > 1)
        }) {
            *name = None;
        }
    }

    let mut tracks = vec![];
    for ((((file, _, channels), base), role), name) in
        audio.iter().zip(&bases).zip(&roles).zip(names)
    {
        let (base, named) = name.unwrap_or_else(|| (base.clone(), NamedFrom::File));
        let channel_names = if named == NamedFrom::Click {
            vec![base]
        } else {
            channel_track_names(&base, *channels)
        };
        for (name, file_channel) in channel_names.into_iter().zip(1..) {
            tracks.push(ProposedTrack {
                name,
                file: file.clone(),
                file_channel,
                channels: *channels,
                role: *role,
                named,
            });
        }
    }
    let mut track_names: Vec<String> = tracks.iter().map(|t| t.name.clone()).collect();
    deduplicate_names(&mut track_names);
    for (track, name) in tracks.iter_mut().zip(track_names) {
        if track.name != name {
            track.name = name;
            track.named = NamedFrom::File;
        }
    }

    let grid = tracks
        .iter()
        .find(|track| track.name == CLICK)
        .and_then(|click| {
            let path = named.get(&click.file)?;
            crate::audio::click_analysis::analyze_click_track_default(path, click.file_channel)
        });
    if let Ok((from, guessed)) = midi_tempo::guess(midi.as_ref().map(|(_, p)| *p), grid.as_ref()) {
        let tempo = guessed.to_config();
        if grid.is_none() {
            proposal.tempo = Some(tempo.clone());
        }
        proposal.guessed_tempo = Some(TempoGuess { from, tempo });
    }

    proposal.unused = unused_files;
    proposal.tracks = tracks;
    proposal.midi_file = midi.map(|(file, _)| file);
    proposal.light_shows = light_shows;
    proposal.lighting = lighting;
    proposal
}

/// `file`'s name without its extension.
fn stem(file: &str) -> &str {
    Path::new(file)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(file)
}

/// The start every one of `stems` shares, up to and with the last character
/// in it that is not a letter or digit, so a word is never cut: `Paper Moon - `
/// of `Paper Moon - Bass` and `Paper Moon - Keys`. Empty for fewer than two,
/// or when it would leave one of them nothing.
fn shared_start<'a>(stems: &[&'a str]) -> &'a str {
    let [first, rest @ ..] = stems else {
        return "";
    };
    if rest.is_empty() {
        return "";
    }
    let mut end = first.len();
    for other in rest {
        end = first
            .char_indices()
            .zip(other.chars())
            .find(|((_, a), b)| a != b)
            .map_or(end.min(other.len()), |((i, _), _)| i.min(end));
    }
    let shared = &first[..end];
    let cut = shared
        .char_indices()
        .rev()
        .find(|(_, c)| !c.is_alphanumeric())
        .map_or(0, |(i, c)| i + c.len_utf8());
    if stems.iter().any(|stem| stem.len() <= cut) {
        return "";
    }
    &first[..cut]
}

/// The words of a track name: its parts between hyphens.
fn words(name: &str) -> Vec<&str> {
    name.split('-').filter(|w| !w.is_empty()).collect()
}

/// What a file whose name is `base` (as a track name) says it is.
fn role_of(base: &str) -> TrackRole {
    let words = words(base);
    let has = |list: &[&str]| words.iter().any(|w| list.contains(w));
    if has(CLICK_WORDS) {
        TrackRole::Click
    } else if has(GUIDE_WORDS) {
        TrackRole::Guide
    } else {
        TrackRole::Other
    }
}

/// The routed name a file of `channels` channels named `base` is better
/// named: none when `base`'s own tracks are routed, else the only name
/// whose tracks are all routed and whose words come in `base`'s, in order
/// and together (`bass` in `pm-bass-di`). None when no name or more than
/// one fits.
fn routed_base(base: &str, channels: u16, routed: &BTreeSet<String>) -> Option<String> {
    let all_routed = |b: &str| {
        channel_track_names(b, channels)
            .iter()
            .all(|n| routed.contains(n))
    };
    if all_routed(base) {
        return None;
    }
    let have = words(base);
    let suffix = match channels {
        1 => "",
        2 => "-l",
        _ => "-1",
    };
    let mut fits = routed
        .iter()
        .filter_map(|name| name.strip_suffix(suffix))
        .filter(|b| all_routed(b))
        .filter(|b| {
            let want = words(b);
            !want.is_empty() && have.windows(want.len()).any(|w| w == want)
        });
    let fit = fits.next()?;
    fits.next().is_none().then(|| fit.to_string())
}

/// A song [`create`] made: the file to write.
#[derive(Clone, Debug, PartialEq)]
pub struct Creation {
    /// The song's name.
    pub song: String,
    /// Its `song.yaml`, as the caller named it, and the text to write
    /// there. Taking it back is `song.remove` of the song, with this file.
    pub song_file: PathBuf,
    pub text: String,
}

/// Why a song could not be made.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CreateError {
    #[error("there is already a song named {0:?}")]
    Taken(String),
    #[error("{0:?} is not a file's name in the song's folder")]
    NotInFolder(String),
    #[error("two tracks are named {0:?}")]
    TwoTracks(String),
    #[error("track {track:?} plays channel {file_channel} of a file of {channels}")]
    NoChannel {
        track: String,
        file_channel: u16,
        channels: u16,
    },
    #[error("the song would not load: {}", .0.join("; "))]
    Invalid(Vec<String>),
    #[error(transparent)]
    Unwritable(#[from] OpError),
}

/// Makes the song `proposal` says, confirmed, as the file `song_file` (its
/// folder's `song.yaml`) of a project whose songs have the names `taken`:
/// refused when its name is taken, a file it names is not one in its folder
/// (a path, or one going up out of it), two of its tracks have one name, a
/// track plays a channel its file has not got, or mtrack would not load it
/// ([`checked`]). The folder, and that it has no
/// song config yet, are the caller's.
pub fn create(
    song_file: PathBuf,
    proposal: &Proposal,
    taken: &HashSet<String>,
) -> Result<Creation, CreateError> {
    if taken.contains(&proposal.name) {
        return Err(CreateError::Taken(proposal.name.clone()));
    }
    let files = proposal
        .tracks
        .iter()
        .map(|t| &t.file)
        .chain(&proposal.midi_file)
        .chain(&proposal.light_shows)
        .chain(&proposal.lighting);
    for file in files {
        let mut parts = Path::new(file).components();
        if !matches!(
            (parts.next(), parts.next()),
            (Some(Component::Normal(_)), None)
        ) {
            return Err(CreateError::NotInFolder(file.clone()));
        }
    }
    let mut names = HashSet::new();
    for track in &proposal.tracks {
        if !names.insert(&track.name) {
            return Err(CreateError::TwoTracks(track.name.clone()));
        }
        if track.file_channel > track.channels {
            return Err(CreateError::NoChannel {
                track: track.name.clone(),
                file_channel: track.file_channel,
                channels: track.channels,
            });
        }
    }
    let p = proposal;
    let song = Song::new(
        &p.name,
        None,
        p.midi_file.clone(),
        None,
        (!p.light_shows.is_empty()).then(|| {
            p.light_shows
                .iter()
                .map(|file| {
                    LightShow::new(
                        crate::songs::DMX_LIGHT_SHOW_UNIVERSE.to_string(),
                        file.clone(),
                        None,
                    )
                })
                .collect()
        }),
        (!p.lighting.is_empty()).then(|| {
            p.lighting
                .iter()
                .map(|file| LightingShow::new(file.clone()))
                .collect()
        }),
        p.tracks
            .iter()
            .map(|t| Track::new(t.name.clone(), &t.file, Some(t.file_channel)))
            .collect(),
        HashMap::new(),
        vec![],
    );
    let mut text = new_file(&song)?;
    if let Some(tempo) = &p.tempo {
        apply(
            &mut text,
            &SongOp::SetTempo {
                tempo: Some(tempo.clone()),
                text: None,
                before: None,
                gap: None,
            },
        )?;
    }
    checked(&text).map_err(CreateError::Invalid)?;
    Ok(Creation {
        song: proposal.name.clone(),
        song_file,
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::write_wav;

    /// A WAV of `channels` channels of silence, a second long.
    fn wav(dir: &Path, name: &str, channels: usize) -> PathBuf {
        let path = dir.join(name);
        write_wav(path.clone(), vec![vec![0i32; 44_100]; channels], 44_100).unwrap();
        path
    }

    /// A mono click at `bpm` for `secs` seconds, its downbeats higher.
    fn click(dir: &Path, name: &str, bpm: f64, secs: f64) -> PathBuf {
        let rate = 44_100.0;
        let mut samples = vec![0.0f32; (secs * rate) as usize];
        let mut beat = 0;
        let mut t = 0.0;
        while t < secs {
            let freq = if beat % 4 == 0 { 4000.0 } else { 1000.0 };
            for i in 0..(0.005 * rate) as usize {
                if let Some(s) = samples.get_mut((t * rate) as usize + i) {
                    *s = 0.8 * (2.0 * std::f64::consts::PI * freq * i as f64 / rate).sin() as f32;
                }
            }
            beat += 1;
            t += 60.0 / bpm;
        }
        let path = dir.join(name);
        write_wav(path.clone(), vec![samples], 44_100).unwrap();
        path
    }

    fn names(proposal: &Proposal) -> Vec<(&str, &str, u16, NamedFrom)> {
        proposal
            .tracks
            .iter()
            .map(|t| (t.name.as_str(), t.file.as_str(), t.file_channel, t.named))
            .collect()
    }

    #[test]
    fn stems_sharing_a_start_make_a_song_of_that_name_with_its_tracks() {
        let dir = tempfile::tempdir().unwrap();
        let files = vec![
            wav(dir.path(), "Paper Moon - Keys.wav", 2),
            wav(dir.path(), "Paper Moon - Bass.wav", 1),
            dir.path().join("notes.txt"),
            wav(dir.path(), "._Paper Moon - Bass.wav", 1),
        ];
        std::fs::write(&files[2], "tuning").unwrap();
        let proposal = propose(None, &files, &BTreeSet::new());
        assert_eq!(proposal.name, "Paper Moon");
        assert_eq!(
            names(&proposal),
            [
                ("bass", "Paper Moon - Bass.wav", 1, NamedFrom::File),
                ("keys-l", "Paper Moon - Keys.wav", 1, NamedFrom::File),
                ("keys-r", "Paper Moon - Keys.wav", 2, NamedFrom::File),
            ]
        );
        assert!(proposal.tracks.iter().all(|t| t.role == TrackRole::Other));
        assert_eq!(proposal.tracks[1].channels, 2);
        let unused: Vec<&str> = proposal.unused.iter().map(|u| u.file.as_str()).collect();
        assert_eq!(unused, ["._Paper Moon - Bass.wav", "notes.txt"]);
        assert_eq!(proposal.tempo, None);
        assert_eq!(proposal.guessed_tempo, None);
    }

    #[test]
    fn a_name_asked_for_is_kept_and_none_is_guessed_from_one_file() {
        let dir = tempfile::tempdir().unwrap();
        let files = vec![wav(dir.path(), "Backing Track.wav", 1)];
        assert_eq!(
            propose(Some("Undertow"), &files, &BTreeSet::new()).name,
            "Undertow"
        );
        let proposal = propose(None, &files, &BTreeSet::new());
        assert_eq!(proposal.name, "");
        assert_eq!(names(&proposal)[0].0, "backing-track");
    }

    #[test]
    fn a_file_is_named_by_the_one_routed_name_its_words_hold() {
        let dir = tempfile::tempdir().unwrap();
        let files = vec![
            wav(dir.path(), "PM_Bass DI.wav", 1),
            wav(dir.path(), "PM_Keys St.wav", 2),
            wav(dir.path(), "PM_Bass Synth.wav", 1),
            wav(dir.path(), "PM_Vox.wav", 1),
        ];
        let routed =
            BTreeSet::from(["bass", "keys-l", "keys-r", "synth", "vox"].map(str::to_string));
        let proposal = propose(None, &files, &routed);
        assert_eq!(proposal.name, "PM");
        assert_eq!(
            names(&proposal),
            [
                ("bass", "PM_Bass DI.wav", 1, NamedFrom::Routed),
                // Both `bass` and `synth` fit: neither is chosen.
                ("bass-synth", "PM_Bass Synth.wav", 1, NamedFrom::File),
                ("keys-l", "PM_Keys St.wav", 1, NamedFrom::Routed),
                ("keys-r", "PM_Keys St.wav", 2, NamedFrom::Routed),
                ("vox", "PM_Vox.wav", 1, NamedFrom::File),
            ]
        );
    }

    #[test]
    fn a_routed_name_two_files_would_take_is_given_to_neither() {
        let dir = tempfile::tempdir().unwrap();
        let files = vec![
            wav(dir.path(), "Bass DI.wav", 1),
            wav(dir.path(), "Bass Amp.wav", 1),
            wav(dir.path(), "Bass.wav", 1),
        ];
        let routed = BTreeSet::from(["bass".to_string()]);
        let proposal = propose(Some("Song"), &files, &routed);
        assert_eq!(
            names(&proposal),
            [
                ("bass-amp", "Bass Amp.wav", 1, NamedFrom::File),
                ("bass-di", "Bass DI.wav", 1, NamedFrom::File),
                ("bass", "Bass.wav", 1, NamedFrom::File),
            ]
        );
    }

    #[test]
    fn the_click_is_found_by_its_name_and_its_tempo_read_but_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let files = vec![
            click(dir.path(), "Song - CLK.wav", 120.0, 12.0),
            wav(dir.path(), "Song - Guide.wav", 1),
        ];
        let proposal = propose(None, &files, &BTreeSet::new());
        assert_eq!(
            names(&proposal),
            [
                ("click", "Song - CLK.wav", 1, NamedFrom::Click),
                ("guide", "Song - Guide.wav", 1, NamedFrom::File),
            ]
        );
        assert_eq!(proposal.tracks[0].role, TrackRole::Click);
        assert_eq!(proposal.tracks[1].role, TrackRole::Guide);
        let guess = proposal.guessed_tempo.expect("a tempo from the click");
        assert_eq!(guess.from, GuessSource::BeatGrid);
        assert!((guess.tempo.bpm - 120.0).abs() < 0.5, "{}", guess.tempo.bpm);
        // The click gives the song its beats as it plays.
        assert_eq!(proposal.tempo, None);
    }

    #[test]
    fn a_stereo_click_is_one_track_and_two_clicks_are_left_as_named() {
        let dir = tempfile::tempdir().unwrap();
        let one = vec![wav(dir.path(), "Click.wav", 2)];
        assert_eq!(
            names(&propose(Some("S"), &one, &BTreeSet::new())),
            [("click", "Click.wav", 1, NamedFrom::Click)]
        );
        let two = vec![
            wav(dir.path(), "Click.wav", 1),
            wav(dir.path(), "Click Count.wav", 1),
        ];
        let proposal = propose(Some("S"), &two, &BTreeSet::new());
        assert_eq!(
            names(&proposal),
            [
                ("click-count", "Click Count.wav", 1, NamedFrom::File),
                ("click", "Click.wav", 1, NamedFrom::File),
            ]
        );
        assert!(proposal.tracks.iter().all(|t| t.role == TrackRole::Click));
        // Nor is a routed `click` given to one of several.
        let two = vec![
            wav(dir.path(), "Click Count.wav", 1),
            wav(dir.path(), "Metronome.wav", 1),
        ];
        let routed = BTreeSet::from(["click".to_string()]);
        assert_eq!(
            names(&propose(Some("S"), &two, &routed)),
            [
                ("click-count", "Click Count.wav", 1, NamedFrom::File),
                ("metronome", "Metronome.wav", 1, NamedFrom::File),
            ]
        );
    }

    #[test]
    fn a_stem_that_is_only_the_shared_start_and_separators_keeps_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let files = vec![
            wav(dir.path(), "Song - Bass.wav", 1),
            wav(dir.path(), "Song - _.wav", 1),
        ];
        let proposal = propose(None, &files, &BTreeSet::new());
        assert_eq!(proposal.name, "Song");
        let named: Vec<&str> = proposal.tracks.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(named, ["bass", "song"]);
    }

    #[test]
    fn midi_and_light_show_files_are_the_songs_and_a_second_midi_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = vec![wav(dir.path(), "Bass.wav", 1)];
        for name in ["a.mid", "b.mid", "dmx_wash.mid", "show.light"] {
            std::fs::write(dir.path().join(name), "").unwrap();
            files.push(dir.path().join(name));
        }
        let proposal = propose(Some("S"), &files, &BTreeSet::new());
        assert_eq!(proposal.midi_file.as_deref(), Some("a.mid"));
        assert_eq!(proposal.light_shows, ["dmx_wash.mid"]);
        assert_eq!(proposal.lighting, ["show.light"]);
        assert_eq!(proposal.unused.len(), 1);
        assert_eq!(proposal.unused[0].file, "b.mid");
    }

    #[test]
    fn an_unreadable_audio_file_is_left_out_and_says_why() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Bass.wav"), "not audio").unwrap();
        let proposal = propose(Some("S"), &[dir.path().join("Bass.wav")], &BTreeSet::new());
        assert!(proposal.tracks.is_empty());
        assert!(
            proposal.unused[0]
                .why
                .starts_with("it could not be read as audio"),
            "{}",
            proposal.unused[0].why
        );
    }

    fn confirmed() -> Proposal {
        Proposal {
            name: "Paper Moon".into(),
            tracks: vec![
                ProposedTrack {
                    name: "click".into(),
                    file: "click.wav".into(),
                    file_channel: 1,
                    channels: 1,
                    role: TrackRole::Click,
                    named: NamedFrom::File,
                },
                ProposedTrack {
                    name: "keys-l".into(),
                    file: "keys.wav".into(),
                    file_channel: 1,
                    channels: 2,
                    role: TrackRole::Other,
                    named: NamedFrom::File,
                },
            ],
            midi_file: Some("song.mid".into()),
            light_shows: vec![],
            lighting: vec!["paper-moon.light".into()],
            tempo: None,
            guessed_tempo: None,
            unused: vec![],
        }
    }

    #[test]
    fn a_confirmed_proposal_is_a_song_mtrack_reads_and_removing_it_takes_it_back() {
        let creation = create(
            PathBuf::from("songs/Paper Moon/song.yaml"),
            &confirmed(),
            &HashSet::from(["Undertow".to_string()]),
        )
        .unwrap();
        assert_eq!(creation.song, "Paper Moon");
        let song = checked(&creation.text).unwrap();
        assert_eq!(song.name(), "Paper Moon");
        let tracks: Vec<(&str, &str, Option<u16>)> = song
            .tracks()
            .iter()
            .map(|t| (t.name(), t.file(), t.file_channel()))
            .collect();
        assert_eq!(
            tracks,
            [
                ("click", "click.wav", Some(1)),
                ("keys-l", "keys.wav", Some(1))
            ]
        );
        assert_eq!(song.midi_playback().unwrap().file(), "song.mid");
        assert_eq!(song.lighting().unwrap()[0].file(), "paper-moon.light");
        assert!(song.tempo().is_none() && song.sections().is_empty());
        // As the player reads a song from its folder.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("song.yaml"), &creation.text).unwrap();
        let read = Song::deserialize(&dir.path().join("song.yaml")).unwrap();
        assert_eq!(read.tracks().len(), 2);

        let removal = super::super::remove(
            &creation.song,
            (creation.song_file.clone(), creation.text.clone()),
            &[],
        );
        assert_eq!(
            removal.take_back(),
            [(creation.song_file.clone(), creation.text.clone())]
        );
    }

    #[test]
    fn a_tempo_set_on_the_proposal_is_written() {
        let mut proposal = confirmed();
        proposal.tempo = Some(TempoConfig {
            bpm: 92.0,
            time_signature: "4/4".into(),
            start: None,
            changes: vec![],
        });
        let creation = create(PathBuf::from("song.yaml"), &proposal, &HashSet::new()).unwrap();
        let song = checked(&creation.text).unwrap();
        assert_eq!(song.tempo().unwrap().bpm, 92.0);
    }

    #[test]
    fn a_song_that_could_not_be_made_is_refused_with_why() {
        let make = |change: fn(&mut Proposal)| {
            let mut proposal = confirmed();
            change(&mut proposal);
            create(
                PathBuf::from("song.yaml"),
                &proposal,
                &HashSet::from(["Taken".to_string()]),
            )
        };
        assert_eq!(
            make(|p| p.name = "Taken".into()),
            Err(CreateError::Taken("Taken".into()))
        );
        assert_eq!(
            make(|p| p.tracks[1].file = "../other/keys.wav".into()),
            Err(CreateError::NotInFolder("../other/keys.wav".into()))
        );
        assert_eq!(
            make(|p| p.lighting = vec!["/etc/show.light".into()]),
            Err(CreateError::NotInFolder("/etc/show.light".into()))
        );
        assert_eq!(
            make(|p| p.tracks[1].name = "click".into()),
            Err(CreateError::TwoTracks("click".into()))
        );
        assert_eq!(
            make(|p| p.tracks[1].file_channel = 3),
            Err(CreateError::NoChannel {
                track: "keys-l".into(),
                file_channel: 3,
                channels: 2
            })
        );
        assert!(matches!(
            make(|p| p.name = String::new()),
            Err(CreateError::Invalid(why)) if why.iter().any(|w| w.contains("name"))
        ));
    }
}
