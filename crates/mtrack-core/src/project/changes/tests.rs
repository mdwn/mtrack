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
use std::path::Path;

use super::*;
use crate::project::Manifest;

/// A project on disk: written, copied, changed and read back.
struct Project(tempfile::TempDir);

impl Project {
    /// Two bands' songs, a set, and a profile routing them.
    fn show() -> Project {
        let project = Project(tempfile::tempdir().unwrap());
        project.write(
            "mtrack.yaml",
            "songs: songs\nplaylists_dir: playlists\nprofiles_dir: profiles\n",
        );
        project.write(
            "profiles/club.yaml",
            "kind: hardware_profile\nhostname: club-rig\naudio:\n  device: mock\n  track_mappings:\n    click: [1]\n    bass: [2]\n    keys: [5, 6]\n",
        );
        project.write(
            "playlists/harbor-club-set.yaml",
            "kind: playlist\nsongs:\n  - Undertow\n  - Signal Fire\n  - Low Tide Choir\n  - Breakwater\n",
        );
        for (folder, name) in [
            ("Glass Harbor/undertow", "Undertow"),
            ("Glass Harbor/signal-fire", "Signal Fire"),
            ("Glass Harbor/low-tide-choir", "Low Tide Choir"),
        ] {
            project.wav(&format!("songs/{folder}/bass.wav"), 1.0);
            project.write(
                &format!("songs/{folder}/song.yaml"),
                &format!(
                    "kind: song\nname: {name}\ntempo:\n  bpm: 128\ntracks:\n  - name: bass\n    file: bass.wav\n"
                ),
            );
        }
        project.wav("songs/Glass Harbor/breakwater/bass.wav", 1.0);
        project.wav("songs/Glass Harbor/breakwater/keys.wav", 1.0);
        project.write("songs/Glass Harbor/breakwater/song.yaml", BREAKWATER);
        project.write("songs/Glass Harbor/breakwater/breakwater.light", LIGHTS);
        project
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn wav(&self, path: &str, seconds: f64) {
        let path = self.0.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let samples = (44100.0 * seconds) as usize;
        crate::testutil::write_wav(path, vec![vec![1_i32; samples]], 44100).unwrap();
    }

    fn edit(&self, path: &str, from: &str, to: &str) {
        let at = self.0.path().join(path);
        let text = std::fs::read_to_string(&at).unwrap();
        assert!(text.contains(from), "{path} has no {from:?}");
        std::fs::write(at, text.replacen(from, to, 1)).unwrap();
    }

    fn remove(&self, path: &str) {
        std::fs::remove_file(self.0.path().join(path)).unwrap();
    }

    fn copy(&self) -> Project {
        let copy = Project(tempfile::tempdir().unwrap());
        copy_dir(self.0.path(), copy.0.path());
        copy
    }

    fn snapshot(&self) -> Snapshot {
        let manifest = Manifest::of_dir(self.0.path()).unwrap();
        Snapshot::read(&self.0.path().join("mtrack.yaml"), manifest).unwrap()
    }
}

fn copy_dir(from: &Path, to: &Path) {
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            std::fs::create_dir_all(&target).unwrap();
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

const BREAKWATER: &str = "kind: song
name: Breakwater
tempo:
  bpm: 128
sections:
  - name: Intro
    start_measure: 1
    end_measure: 9
  - name: Verse
    start_measure: 9
    end_measure: 17
  - name: Chorus
    start_measure: 17
    end_measure: 25
  - name: Verse
    start_measure: 25
    end_measure: 33
  - name: Chorus
    start_measure: 33
    end_measure: 41
lighting:
  - file: breakwater.light
tracks:
  - name: bass
    file: bass.wav
  - name: keys
    file: keys.wav
";

const LIGHTS: &str = r#"palette {
    primary: "blue"
}
show "Breakwater" {
    @1/1
    front_wash: static color: palette.primary, duration: 4s
    @17/1
    front_wash: static color: "blue", duration: 4s
    @33/1
    front_wash: static color: "blue", duration: 4s
    @00:09.000
    movers: static color: "red", duration: 4s
}
"#;

fn describe(old: &Project, new: &Project) -> Vec<Change> {
    describe_changes(&old.snapshot(), &new.snapshot())
}

/// The changes `at` the song, playlist or other thing named `name`.
fn of<'a>(changes: &'a [Change], name: &str) -> Vec<&'a What> {
    changes
        .iter()
        .filter(|c| match &c.at {
            At::Song { song, .. } => song == name,
            At::Playlist { playlist, .. } => playlist == name,
            At::Profile { profile, .. } => profile == name,
            At::Venue { venue, .. } => venue == name,
            At::Config { file } | At::File { file } => file == name,
        })
        .map(|c| &c.what)
        .collect()
}

fn section(name: &str, number: Option<usize>) -> SectionRef {
    SectionRef {
        name: name.to_string(),
        number,
    }
}

fn span(start_bar: usize, end_bar: usize) -> Span {
    Span {
        start_bar,
        end_bar,
        bars: end_bar - start_bar,
        start_beat: None,
        end_beat: None,
    }
}

#[test]
fn the_same_project_has_no_changes() {
    let project = Project::show();
    assert_eq!(describe(&project, &project.copy()), Vec::new());
}

#[test]
fn a_setlist_reordered_and_shortened_is_said_as_the_band_would() {
    let old = Project::show();
    let new = old.copy();
    new.write(
        "playlists/harbor-club-set.yaml",
        "kind: playlist\nsongs:\n  - Breakwater\n  - Undertow\n  - Signal Fire\n",
    );
    let changes = describe(&old, &new);
    assert_eq!(
        of(&changes, "harbor-club-set"),
        [
            &What::Setlist {
                from: ["Undertow", "Signal Fire", "Low Tide Choir", "Breakwater"]
                    .map(String::from)
                    .to_vec(),
                to: ["Breakwater", "Undertow", "Signal Fire"]
                    .map(String::from)
                    .to_vec(),
            },
            &What::PlaylistSongRemoved {
                song: "Low Tide Choir".into(),
                position: 3
            },
            &What::PlaylistSongMoved {
                song: "Breakwater".into(),
                from: 4,
                to: 1
            },
        ]
    );
    assert_eq!(changes.len(), 3, "{changes:#?}");
}

#[test]
fn a_song_played_twice_is_two_entries_and_an_entrys_settings_are_its_own() {
    let old = Project::show();
    let new = old.copy();
    new.write(
        "playlists/harbor-club-set.yaml",
        "kind: playlist\nsongs:\n  - Undertow\n  - Signal Fire\n  - Low Tide Choir\n  - song: Breakwater\n    auto_play: true\n  - Undertow\n",
    );
    let changes = describe(&old, &new);
    let set = of(&changes, "harbor-club-set");
    assert!(
        set.contains(&&What::PlaylistSongAdded {
            song: "Undertow".into(),
            position: 5
        }),
        "{set:#?}"
    );
    assert!(
        set.contains(&&What::PlaylistEntryChanged {
            song: "Breakwater".into(),
            position: 4,
            parts: vec!["auto_play".into()]
        }),
        "{set:#?}"
    );
    assert!(
        !set.iter()
            .any(|w| matches!(w, What::PlaylistSongMoved { .. })),
        "{set:#?}"
    );
}

#[test]
fn tempo_sections_and_a_colour_are_said_in_bars_and_names() {
    let old = Project::show();
    let new = old.copy();
    let song = "songs/Glass Harbor/breakwater/song.yaml";
    new.edit(song, "bpm: 128", "bpm: 124\n  start: 1.875");
    // The intro four bars shorter, and everything after it four bars on.
    new.write(
        song,
        &std::fs::read_to_string(new.0.path().join(song))
            .unwrap()
            .replace("end_measure: 9\n", "end_measure: 5\n")
            .replace(
                "start_measure: 9\n    end_measure: 17",
                "start_measure: 5\n    end_measure: 13",
            )
            .replace(
                "start_measure: 17\n    end_measure: 25",
                "start_measure: 13\n    end_measure: 21",
            )
            .replace(
                "start_measure: 25\n    end_measure: 33",
                "start_measure: 21\n    end_measure: 29",
            )
            .replace(
                "start_measure: 33\n    end_measure: 41",
                "start_measure: 29\n    end_measure: 37",
            ),
    );
    // The cues that were on a section's first bar moved with it, and the
    // second chorus's is purple now.
    let lights = "songs/Glass Harbor/breakwater/breakwater.light";
    new.write(
        lights,
        &LIGHTS.replace("@17/1", "@13/1").replace(
            "@33/1\n    front_wash: static color: \"blue\"",
            "@29/1\n    front_wash: static color: \"purple\"",
        ),
    );
    let changes = describe(&old, &new);
    let breakwater = of(&changes, "Breakwater");
    assert!(
        breakwater.contains(&&What::Tempo {
            from: Some(128.0),
            to: Some(124.0)
        }),
        "{breakwater:#?}"
    );
    assert!(
        breakwater.contains(&&What::CountIn {
            from_s: 0.0,
            to_s: 1.875,
            from_beats: 0.0,
            to_beats: 3.875,
        }),
        "{breakwater:#?}"
    );
    assert!(
        breakwater.contains(&&What::SectionResized {
            section: section("Intro", None),
            from: span(1, 9),
            to: span(1, 5),
        }),
        "{breakwater:#?}"
    );
    // The sections after it only followed it.
    assert!(
        !breakwater
            .iter()
            .any(|w| matches!(w, What::SectionMoved { .. })),
        "{breakwater:#?}"
    );
    // The first chorus's cue moved with its section: nothing to say.
    let cues: Vec<_> = breakwater
        .iter()
        .filter(|w| {
            matches!(
                w,
                What::CueChanged { .. }
                    | What::CueMoved { .. }
                    | What::CueAdded { .. }
                    | What::CueRemoved { .. }
            )
        })
        .collect();
    assert_eq!(cues.len(), 1, "{breakwater:#?}");
    let What::CueChanged {
        at, effects, show, ..
    } = cues[0]
    else {
        panic!("{cues:#?}");
    };
    assert_eq!(show, "Breakwater");
    assert_eq!(at.section, Some(section("Chorus", Some(2))));
    assert_eq!(at.bar, Some(29));
    assert_eq!(at.anchor, Anchor::Bars);
    assert_eq!(effects.len(), 1);
    let colour = |e: &Option<Effect>| e.as_ref().unwrap().colours[0].clone();
    assert_eq!(
        colour(&effects[0].from),
        Colour {
            written: "blue".into(),
            slot: None,
            hex: Some("#0000FF".into())
        }
    );
    assert_eq!(colour(&effects[0].to).written, "purple");
    assert!(colour(&effects[0].to).hex.is_some());
}

#[test]
fn a_cue_set_in_seconds_is_said_to_land_elsewhere_when_the_tempo_moves_under_it() {
    let old = Project::show();
    let new = old.copy();
    let song = "songs/Glass Harbor/breakwater/song.yaml";
    // At 128, nine seconds is bar 5 of the intro; the intro is four bars
    // now, and at 124 it falls in the verse.
    new.write(
        song,
        &BREAKWATER
            .replace("bpm: 128", "bpm: 124")
            .replace("end_measure: 9\n", "end_measure: 5\n")
            .replace("start_measure: 9\n", "start_measure: 5\n"),
    );
    let changes = describe(&old, &new);
    let shifted: Vec<_> = of(&changes, "Breakwater")
        .into_iter()
        .filter_map(|w| match w {
            What::CueShifted { from, to, .. } => Some((from, to)),
            _ => None,
        })
        .collect();
    assert_eq!(shifted.len(), 1, "{changes:#?}");
    let (from, to) = shifted[0];
    assert_eq!(from.anchor, Anchor::Seconds);
    assert_eq!(from.ms, Some(9000.0));
    assert_eq!(to.ms, Some(9000.0));
    assert_eq!(from.section, Some(section("Intro", None)));
    assert_eq!(to.section, Some(section("Verse", Some(1))));
    assert_eq!(from.bar, Some(5));
}

#[test]
fn tracks_audio_routing_and_a_new_song_are_said_by_name() {
    let old = Project::show();
    let new = old.copy();
    // Undertow's bass is a longer take now; Breakwater's keys are called
    // piano; Club rig sends the keys to output 7.
    new.wav("songs/Glass Harbor/undertow/bass.wav", 2.0);
    new.edit(
        "songs/Glass Harbor/breakwater/song.yaml",
        "name: keys",
        "name: piano",
    );
    new.edit("profiles/club.yaml", "keys: [5, 6]", "keys: [7]");
    new.wav("songs/The Lantern Rite/paper-moon/bass.wav", 1.0);
    new.write(
        "songs/The Lantern Rite/paper-moon/song.yaml",
        "kind: song\nname: Paper Moon\ntracks:\n  - name: bass\n    file: bass.wav\n",
    );
    let changes = describe(&old, &new);
    assert_eq!(
        of(&changes, "Undertow"),
        [
            &What::Length {
                from_ms: 1000.0,
                to_ms: 2000.0
            },
            &What::AudioReplaced {
                track: "bass".into(),
                from_ms: Some(1000.0),
                to_ms: Some(2000.0)
            }
        ]
    );
    assert_eq!(
        of(&changes, "Breakwater"),
        [&What::TrackRenamed {
            from: "keys".into(),
            to: "piano".into()
        }]
    );
    assert_eq!(
        of(&changes, "club-rig"),
        [&What::Routing {
            track: "keys".into(),
            from: Some(vec![5, 6]),
            to: Some(vec![7])
        }]
    );
    assert_eq!(
        of(&changes, "Paper Moon"),
        [&What::SongAdded {
            tracks: vec!["bass".into()],
            length_ms: Some(1000.0),
            bpm: None
        }]
    );
    let paper_moon = changes
        .iter()
        .find(|c| matches!(&c.at, At::Song { song, .. } if song == "Paper Moon"))
        .unwrap();
    assert_eq!(
        paper_moon.at,
        At::Song {
            song: "Paper Moon".into(),
            file: "songs/The Lantern Rite/paper-moon/song.yaml".into()
        }
    );
}

#[test]
fn a_song_renamed_moved_or_taken_out_is_one_change_each() {
    let old = Project::show();
    let new = old.copy();
    new.edit(
        "songs/Glass Harbor/signal-fire/song.yaml",
        "name: Signal Fire",
        "name: Signal Fires",
    );
    new.remove("songs/Glass Harbor/low-tide-choir/song.yaml");
    std::fs::create_dir_all(new.0.path().join("songs/The Lantern Rite")).unwrap();
    std::fs::rename(
        new.0.path().join("songs/Glass Harbor/undertow"),
        new.0.path().join("songs/The Lantern Rite/undertow"),
    )
    .unwrap();
    // A song with lights, moved to the other band, keeps them.
    std::fs::rename(
        new.0.path().join("songs/Glass Harbor/breakwater"),
        new.0.path().join("songs/The Lantern Rite/breakwater"),
    )
    .unwrap();
    let changes = describe(&old, &new);
    assert_eq!(
        of(&changes, "Breakwater"),
        [&What::SongMoved {
            from: "songs/Glass Harbor/breakwater/song.yaml".into(),
            to: "songs/The Lantern Rite/breakwater/song.yaml".into()
        }]
    );
    assert_eq!(
        of(&changes, "Signal Fires"),
        [&What::SongRenamed {
            from: "Signal Fire".into(),
            to: "Signal Fires".into()
        }]
    );
    assert_eq!(of(&changes, "Low Tide Choir"), [&What::SongRemoved]);
    assert_eq!(
        of(&changes, "Undertow"),
        [&What::SongMoved {
            from: "songs/Glass Harbor/undertow/song.yaml".into(),
            to: "songs/The Lantern Rite/undertow/song.yaml".into()
        }]
    );
    // Low Tide Choir's audio is left behind, named by nothing now: it is
    // said with the song, not as a file of its own.
    assert!(
        changes.iter().all(|c| !matches!(c.at, At::File { .. })),
        "a file both states account for is not a file's change: {changes:#?}"
    );
}

#[test]
fn what_cannot_be_read_is_said_for_what_it_is() {
    let old = Project::show();
    let new = old.copy();
    new.write(
        "songs/Glass Harbor/undertow/song.yaml",
        "kind: song\nname: Undertow\ntracks:\n  - name: bass\n    file: missing.wav\n",
    );
    new.write("notes.txt", "bring the spare cable");
    let changes = describe(&old, &new);
    let undertow = of(&changes, "Undertow");
    assert!(
        matches!(
            undertow[..],
            [What::SongUnreadable {
                old: None,
                new: Some(_)
            }]
        ),
        "{undertow:#?}"
    );
    assert_eq!(of(&changes, "notes.txt"), [&What::FileAdded]);
}

#[test]
fn a_light_shows_palette_and_cues_added_or_taken_out() {
    let old = Project::show();
    let new = old.copy();
    new.write(
        "songs/Glass Harbor/breakwater/breakwater.light",
        &LIGHTS
            .replace("primary: \"blue\"", "primary: \"purple\"")
            .replace(
                "    @00:09.000\n    movers: static color: \"red\", duration: 4s\n",
                "    @41/1\n    front_wash, back_wash: strobe frequency: 8, duration: 2s\n",
            ),
    );
    let changes = describe(&old, &new);
    let breakwater = of(&changes, "Breakwater");
    assert!(
        matches!(
            breakwater[0],
            What::PaletteColour { slot, from: Some(from), to: Some(to), .. }
                if slot == "primary" && from.written == "blue" && to.written == "purple"
        ),
        "{breakwater:#?}"
    );
    // The palette's colour is the palette's change; the cue using it is
    // still the same cue.
    assert!(
        breakwater.iter().any(|w| matches!(
            w,
            What::CueRemoved { at, cue, .. }
                if at.anchor == Anchor::Seconds && cue.effects[0].groups == ["movers"]
        )),
        "{breakwater:#?}"
    );
    assert!(
        breakwater.iter().any(|w| matches!(
            w,
            What::CueAdded { at, cue, .. }
                if at.bar == Some(41) && at.section.is_none()
                    && cue.effects[0].effect == EffectKind::Strobe
        )),
        "{breakwater:#?}"
    );
    assert_eq!(breakwater.len(), 3, "{breakwater:#?}");
}

#[test]
fn changes_read_back_as_they_were_written() {
    let old = Project::show();
    let new = old.copy();
    new.edit(
        "songs/Glass Harbor/breakwater/breakwater.light",
        "@1/1\n    front_wash: static color: palette.primary,",
        "@1/1\n    front_wash: static color: \"red\",",
    );
    let changes = describe(&old, &new);
    assert!(!changes.is_empty());
    let json = serde_json::to_string(&changes).unwrap();
    let back: Vec<Change> = serde_json::from_str(&json).unwrap();
    assert_eq!(back, changes);
    let first = serde_json::to_value(&changes[0]).unwrap();
    assert_eq!(first["at"]["area"], "song");
    assert_eq!(first["what"]["kind"], "cue_changed");
}

#[test]
fn a_section_moved_renamed_or_added_and_a_tempo_change_by_its_bar() {
    let old = Project::show();
    let new = old.copy();
    let song = "songs/Glass Harbor/breakwater/song.yaml";
    // The second verse is a bridge; the last chorus starts a bar later,
    // after a bar of nothing; an outro is added; it slows to 100 at bar 33.
    new.write(
        song,
        &BREAKWATER
            .replacen("  - name: Verse\n    start_measure: 25", "  - name: Bridge\n    start_measure: 25", 1)
            .replace(
                "start_measure: 33\n    end_measure: 41",
                "start_measure: 34\n    end_measure: 42\n  - name: Outro\n    start_measure: 42\n    end_measure: 46",
            )
            .replace("bpm: 128\n", "bpm: 128\n  changes:\n    - measure: 33\n      bpm: 100\n"),
    );
    let changes = describe(&old, &new);
    let breakwater = of(&changes, "Breakwater");
    let expected = [
        What::TempoChange {
            bar: 33,
            beat: 1.0,
            from: None,
            to: Some(TempoPoint {
                bpm: Some(100.0),
                time_signature: None,
                transition: None,
            }),
        },
        What::SectionRenamed {
            from: section("Verse", Some(2)),
            to: section("Bridge", None),
            span: span(25, 33),
        },
        What::SectionAdded {
            section: section("Outro", None),
            span: span(42, 46),
        },
        What::SectionMoved {
            section: section("Chorus", Some(2)),
            from: span(33, 41),
            to: span(34, 42),
        },
    ];
    for what in &expected {
        assert!(
            breakwater.contains(&what),
            "{what:#?} not in {breakwater:#?}"
        );
    }
    // Its cue on the chorus's first bar stayed at bar 33, which is in no
    // section now.
    let shifted: Vec<_> = breakwater
        .iter()
        .filter_map(|w| match w {
            What::CueShifted { from, to, .. } => Some((from, to)),
            _ => None,
        })
        .collect();
    assert_eq!(shifted.len(), 1, "{breakwater:#?}");
    assert_eq!(shifted[0].0.section, Some(section("Chorus", Some(2))));
    assert_eq!((shifted[0].1.bar, &shifted[0].1.section), (Some(33), &None));
}

#[test]
fn a_profiles_and_the_configs_other_settings_are_named_by_key() {
    let old = Project::show();
    let new = old.copy();
    new.edit("profiles/club.yaml", "device: mock", "device: other");
    new.edit(
        "mtrack.yaml",
        "songs: songs\n",
        "songs: songs\nactive_playlist: harbor-club-set\n",
    );
    let changes = describe(&old, &new);
    assert_eq!(
        of(&changes, "club-rig"),
        [&What::ProfileSettings {
            parts: vec!["audio".into()]
        }]
    );
    assert_eq!(
        of(&changes, "mtrack.yaml"),
        [&What::ConfigSettings {
            parts: vec!["active_playlist".into()]
        }]
    );
}

#[test]
fn the_example_project_reads_and_matches_itself() {
    let dir = Path::new("../../examples");
    let manifest = Manifest::of_dir(dir).unwrap();
    let snapshot = Snapshot::read(&dir.join("mtrack.yaml"), manifest).unwrap();
    assert!(!snapshot.songs.is_empty());
    assert!(!snapshot.venues.is_empty());
    assert_eq!(describe_changes(&snapshot, &snapshot), Vec::new());
}

/// `changes` made to `project`, each file's contents found by its hash in
/// one of `stores`.
fn apply(project: &Project, changes: &[crate::edit::song::FileChange], stores: &[&Project]) {
    for change in changes {
        let at = project.0.path().join(&change.path);
        match &change.to {
            None => std::fs::remove_file(at).unwrap(),
            Some(entry) => {
                let bytes = stores
                    .iter()
                    .flat_map(|store| Manifest::of_dir(store.0.path()).unwrap().files)
                    .find(|(_, e)| e == entry)
                    .map(|(path, _)| path)
                    .and_then(|path| {
                        stores
                            .iter()
                            .find_map(|store| std::fs::read(store.0.path().join(&path)).ok())
                    })
                    .expect("stored");
                std::fs::create_dir_all(at.parent().unwrap()).unwrap();
                std::fs::write(at, bytes).unwrap();
            }
        }
    }
}

#[test]
fn a_song_brought_back_is_as_it_was_and_its_inverse_takes_it_back() {
    use crate::edit::song::restore;
    let old = Project::show();
    let new = old.copy();
    let song = "songs/Glass Harbor/breakwater/song.yaml";
    new.edit(song, "bpm: 128", "bpm: 124");
    new.edit(
        "songs/Glass Harbor/breakwater/breakwater.light",
        "@17/1",
        "@18/1",
    );
    new.wav("songs/Glass Harbor/breakwater/keys.wav", 3.0);
    // Another song's change, which bringing Breakwater back leaves alone.
    new.edit(
        "songs/Glass Harbor/undertow/song.yaml",
        "bpm: 128",
        "bpm: 90",
    );
    let before = new.copy();
    let restoration = restore(&old.snapshot(), &new.snapshot(), "Breakwater").unwrap();
    let mut paths: Vec<&str> = restoration
        .changes
        .iter()
        .map(|c| c.path.as_str())
        .collect();
    paths.sort();
    assert_eq!(
        paths,
        [
            "songs/Glass Harbor/breakwater/breakwater.light",
            "songs/Glass Harbor/breakwater/keys.wav",
            "songs/Glass Harbor/breakwater/song.yaml",
        ]
    );
    assert!(restoration.shared.is_empty());
    apply(&new, &restoration.changes, &[&old]);
    let changes = describe(&old, &new);
    assert_eq!(of(&changes, "Breakwater"), Vec::<&What>::new());
    assert_eq!(changes.len(), 1, "{changes:#?}");
    assert_eq!(
        of(&changes, "Undertow"),
        [&What::Tempo {
            from: Some(128.0),
            to: Some(90.0)
        }]
    );
    // Already as it was: nothing to do.
    let again = restore(&old.snapshot(), &new.snapshot(), "Breakwater").unwrap();
    assert!(again.changes.is_empty(), "{again:#?}");
    // Taken back.
    apply(&new, &restoration.inverse, &[&before]);
    assert_eq!(
        Manifest::of_dir(new.0.path()).unwrap(),
        Manifest::of_dir(before.0.path()).unwrap()
    );
}

#[test]
fn a_song_removed_or_moved_since_comes_back_where_it_was() {
    use crate::edit::song::restore;
    let old = Project::show();
    let new = old.copy();
    new.remove("songs/Glass Harbor/low-tide-choir/song.yaml");
    std::fs::create_dir_all(new.0.path().join("songs/The Lantern Rite")).unwrap();
    std::fs::rename(
        new.0.path().join("songs/Glass Harbor/breakwater"),
        new.0.path().join("songs/The Lantern Rite/breakwater"),
    )
    .unwrap();
    let current = new.snapshot();
    let removed = restore(&old.snapshot(), &current, "Low Tide Choir").unwrap();
    assert_eq!(
        removed.changes,
        [crate::edit::song::FileChange {
            path: "songs/Glass Harbor/low-tide-choir/song.yaml".into(),
            to: old
                .snapshot()
                .manifest
                .files
                .get("songs/Glass Harbor/low-tide-choir/song.yaml")
                .cloned(),
        }]
    );
    assert_eq!(removed.inverse[0].to, None);
    let moved = restore(&old.snapshot(), &current, "Breakwater").unwrap();
    assert!(
        moved.changes.contains(&crate::edit::song::FileChange {
            path: "songs/The Lantern Rite/breakwater/song.yaml".into(),
            to: None
        }),
        "{moved:#?}"
    );
    apply(&new, &removed.changes, &[&old]);
    apply(&new, &moved.changes, &[&old]);
    let changes = describe(&old, &new);
    // Back where it was, as it was; what it left in the other band's
    // folder is named by nothing.
    assert!(
        changes.iter().all(|c| matches!(c.at, At::File { .. })),
        "{changes:#?}"
    );
}

#[test]
fn a_song_is_not_brought_back_over_a_name_in_use() {
    use crate::edit::song::{RestoreError, restore};
    let old = Project::show();
    let new = old.copy();
    new.edit(
        "songs/Glass Harbor/signal-fire/song.yaml",
        "name: Signal Fire",
        "name: Signal Fires",
    );
    new.edit(
        "playlists/harbor-club-set.yaml",
        "Signal Fire\n",
        "Signal Fires\n",
    );
    assert_eq!(
        restore(&old.snapshot(), &new.snapshot(), "Signal Fire"),
        Err(RestoreError::Renamed {
            from: "Signal Fires".into(),
            to: "Signal Fire".into(),
            playlists: vec!["harbor-club-set".into()],
        })
    );
    // Another song took Undertow's name.
    let other = old.copy();
    other.edit(
        "songs/Glass Harbor/undertow/song.yaml",
        "name: Undertow",
        "name: Undertow (old)",
    );
    other.edit(
        "songs/Glass Harbor/signal-fire/song.yaml",
        "name: Signal Fire",
        "name: Undertow",
    );
    assert_eq!(
        restore(&old.snapshot(), &other.snapshot(), "Undertow"),
        Err(RestoreError::Taken {
            song: "Undertow".into(),
            path: "songs/Glass Harbor/signal-fire/song.yaml".into(),
        })
    );
    assert_eq!(
        restore(&old.snapshot(), &new.snapshot(), "Nowhere"),
        Err(RestoreError::NotThere("Nowhere".into()))
    );
}

#[test]
fn one_edit_of_a_file_is_said_as_the_whole_comparison_says_it() {
    let layers = crate::lighting::effects::LayerSet::default();
    let song_file = "songs/Glass Harbor/breakwater/song.yaml";
    let lights = "songs/Glass Harbor/breakwater/breakwater.light";
    let changed = LIGHTS.replace(
        "@33/1\n    front_wash: static color: \"blue\"",
        "@33/1\n    front_wash: static color: \"purple\"",
    );
    let edit = describe_edit(
        lights,
        Edited::LightShow {
            song_file,
            song_text: BREAKWATER,
            layers: &layers,
        },
        Some(LIGHTS),
        Some(&changed),
    );
    assert_eq!(edit.len(), 1, "{edit:#?}");
    assert_eq!(
        edit[0].at,
        At::Song {
            song: "Breakwater".into(),
            file: song_file.into()
        }
    );
    let What::CueChanged { at, effects, .. } = &edit[0].what else {
        panic!("{edit:#?}");
    };
    assert_eq!(at.section, Some(section("Chorus", Some(2))));
    assert_eq!(effects[0].to.as_ref().unwrap().colours[0].written, "purple");

    // The same as the whole project's comparison of it.
    let old = Project::show();
    let new = old.copy();
    new.write(lights, &changed);
    let whole = describe(&old, &new);
    assert_eq!(whole, edit);

    let slower = BREAKWATER.replace("bpm: 128", "bpm: 124").replace(
        "  - name: keys\n    file: keys.wav\n",
        "  - name: keys\n    file: keys-2.wav\n",
    );
    assert_eq!(
        describe_edit(song_file, Edited::Song, Some(BREAKWATER), Some(&slower))
            .into_iter()
            .map(|c| c.what)
            .collect::<Vec<_>>(),
        [
            What::Tempo {
                from: Some(128.0),
                to: Some(124.0)
            },
            What::AudioReplaced {
                track: "keys".into(),
                from_ms: None,
                to_ms: None
            }
        ]
    );
    let set = describe_edit(
        "playlists/harbor-club-set.yaml",
        Edited::Playlist {
            name: "harbor-club-set",
        },
        Some("kind: playlist\nsongs: [A, B, C]\n"),
        Some("kind: playlist\nsongs: [C, A, B]\n"),
    );
    assert_eq!(
        set.last().map(|c| &c.what),
        Some(&What::PlaylistSongMoved {
            song: "C".into(),
            from: 3,
            to: 1
        })
    );
    assert_eq!(
        describe_edit(song_file, Edited::Song, None, Some(BREAKWATER))[0].what,
        What::SongAdded {
            tracks: vec!["bass".into(), "keys".into()],
            length_ms: None,
            bpm: Some(128.0)
        }
    );
    let unreadable = describe_edit(song_file, Edited::Song, Some(BREAKWATER), Some("name: ["));
    assert!(
        matches!(
            &unreadable[..],
            [Change {
                at: At::Song { song, .. },
                what: What::SongUnreadable { old: None, new: Some(_) },
            }] if song == "Breakwater"
        ),
        "{unreadable:#?}"
    );
}

#[test]
fn two_neighbours_swapped_are_said_as_the_one_that_went_up() {
    let moved = |before: &str, after: &str| -> Vec<What> {
        describe_edit(
            "playlists/set.yaml",
            Edited::Playlist { name: "set" },
            Some(&format!("kind: playlist\nsongs: [{before}]\n")),
            Some(&format!("kind: playlist\nsongs: [{after}]\n")),
        )
        .into_iter()
        .map(|c| c.what)
        .filter(|w| matches!(w, What::PlaylistSongMoved { .. }))
        .collect()
    };
    // Undertow to the top of a two-song set.
    assert_eq!(
        moved("Breakwater, Undertow", "Undertow, Breakwater"),
        [What::PlaylistSongMoved {
            song: "Undertow".into(),
            from: 2,
            to: 1
        }]
    );
    // Vigil up one place.
    assert_eq!(
        moved("A, B, Vigil, D", "A, Vigil, B, D"),
        [What::PlaylistSongMoved {
            song: "Vigil".into(),
            from: 3,
            to: 2
        }]
    );
    // A song taken further than one place is said as itself, either way.
    assert_eq!(
        moved("A, B, C, D, E", "B, C, D, A, E"),
        [What::PlaylistSongMoved {
            song: "A".into(),
            from: 1,
            to: 4
        }]
    );
}

#[test]
fn a_new_song_comes_with_its_sections_and_light_shows() {
    let old = Project::show();
    let new = old.copy();
    let folder = "songs/The Lantern Rite/tide-clock";
    new.wav(&format!("{folder}/bass.wav"), 1.0);
    new.write(
        &format!("{folder}/song.yaml"),
        "kind: song\nname: Tide Clock\ntempo:\n  bpm: 120\nsections:\n  - name: Verse\n    start_measure: 1\n    end_measure: 5\n  - name: Chorus\n    start_measure: 5\n    end_measure: 9\nlighting:\n  - file: show.light\ntracks:\n  - name: bass\n    file: bass.wav\n",
    );
    new.write(
        &format!("{folder}/show.light"),
        "show \"Tide Clock\" {\n    @1/1\n    front_wash: static color: \"blue\", duration: 4s\n    @5/1\n    front_wash: static color: \"red\", duration: 4s\n}\n",
    );
    let said = of(&describe(&old, &new), "Tide Clock")
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    assert!(matches!(said[0], What::SongAdded { .. }), "{said:#?}");
    assert_eq!(
        &said[1..],
        [
            What::SectionAdded {
                section: section("Verse", None),
                span: span(1, 5)
            },
            What::SectionAdded {
                section: section("Chorus", None),
                span: span(5, 9)
            },
            What::LightShowAdded {
                file: format!("{folder}/show.light"),
                cues: 2
            },
        ]
    );
    // An edit making the song says its sections too, from its text alone.
    let made = describe_edit(
        &format!("{folder}/song.yaml"),
        Edited::Song,
        None,
        Some(BREAKWATER),
    );
    assert_eq!(
        made.iter()
            .filter(|c| matches!(c.what, What::SectionAdded { .. }))
            .count(),
        5,
        "{made:#?}"
    );
}

#[test]
fn a_cue_written_at_a_bar_is_placed_there_with_no_tempo_and_says_its_look() {
    use crate::edit::looks::{Colour, Lit, Look, LookRig, apply_look};
    let layers = crate::lighting::effects::LayerSet::default();
    let song_file = "songs/Glass Harbor/breakwater/song.yaml";
    let lights = "songs/Glass Harbor/breakwater/breakwater.light";
    // The chorus at bar 17 lit as a look, in the song with its tempo; then
    // read in the song as one whose beats come from its click: no tempo.
    let song = crate::edit::song::read(BREAKWATER).unwrap();
    let tempo = song.tempo().and_then(|t| t.to_tempo_map().ok());
    let rig = LookRig {
        front: vec!["front_wash".into()],
        ..LookRig::default()
    };
    let lit = |look| {
        let empty = "show \"Breakwater\" {\n}\n";
        let document = crate::lighting::parser::document::document(empty, None)
            .document
            .unwrap();
        let lit = Lit {
            look,
            colour: Colour::Own("#F0A033".into()),
            strobe: None,
        };
        let ops = apply_look(&document, 0, song.sections(), 2, &lit, &rig, tempo.as_ref()).unwrap();
        let mut next = document.clone();
        crate::edit::light_show::apply_all(&mut next, &ops).unwrap();
        crate::lighting::parser::writer::write(&next)
    };
    let (before, after) = (lit(Look::Pulse), lit(Look::Glow));
    let untimed = BREAKWATER.replace("tempo:\n  bpm: 128\n", "");
    let said = |after: &str| {
        describe_edit(
            lights,
            Edited::LightShow {
                song_file,
                song_text: &untimed,
                layers: &layers,
            },
            Some(&before),
            Some(after),
        )
    };
    let edit = said(&after);
    let [
        Change {
            what: What::CueChanged { at, from, to, .. },
            ..
        },
    ] = &edit[..]
    else {
        panic!("{edit:#?}");
    };
    assert_eq!((at.bar, at.beat, at.ms), (Some(17), Some(1.0), None));
    assert_eq!(at.section, Some(section("Chorus", Some(1))));
    assert!(at.starts_section);
    let look = |cue: &CueSummary| cue.look.as_ref().map(|lit| lit.look);
    assert_eq!(look(from), Some(Look::Pulse), "{from:#?}");
    assert_eq!(look(to), Some(Look::Glow), "{to:#?}");
    // A cue moved inside the section neither starts it nor is a look's place.
    let moved = said(&before.replace("@17/1", "@18/3"));
    assert!(
        !moved.iter().any(|c| match &c.what {
            What::CueMoved { to, .. } => to.starts_section,
            What::CueAdded { at, .. } => at.starts_section,
            _ => false,
        }),
        "{moved:#?}"
    );
}
