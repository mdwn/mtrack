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

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use mtrack_core::audio::routing::is_routed;

use crate::config::{self, Lighting, ambient::PlaylistAmbient};
use crate::lighting::ambient;

use crate::songs::{Song, Songs};

/// Whether `track_mappings` send the track `name` to an output channel.
fn routed(track_mappings: &HashMap<String, Vec<u16>>, name: &str) -> bool {
    is_routed(track_mappings.get(name).map(Vec::as_slice))
}

/// Severity level for a verification issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Severity {
    Warning,
    Error,
}

/// A category of checks: what `mtrack verify --check` names, and what each
/// issue is filed under. Clap refuses a name not listed here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, clap::ValueEnum)]
pub enum Check {
    /// Every song loads as the player loads it, light shows and all: one
    /// that does not is skipped whole.
    Loads,
    /// Every song track is sent to an output channel by the track mappings.
    TrackMappings,
    /// Every ambient light show a profile, a playlist or a playlist entry
    /// names loads, and its timings read: one that does not never plays.
    Ambient,
}

impl std::fmt::Display for Check {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use clap::ValueEnum;
        let value = self
            .to_possible_value()
            .expect("every check is a possible value");
        f.write_str(value.get_name())
    }
}

/// A single verification issue found during checking.
#[derive(Debug, Clone)]
pub struct Issue {
    pub severity: Severity,
    pub category: Check,
    /// What the issue is about: a song, or for a check that is not of one,
    /// what it is of (`ambient light`).
    pub subject: String,
    pub message: String,
}

/// Result of verifying a set of songs.
#[derive(Debug, Clone, Default)]
pub struct VerificationReport {
    pub issues: Vec<Issue>,
}

impl VerificationReport {
    pub fn is_clean(&self) -> bool {
        self.issues.is_empty()
    }

    pub fn has_errors(&self) -> bool {
        self.issues.iter().any(|i| i.severity == Severity::Error)
    }

    pub fn merge(&mut self, other: VerificationReport) {
        self.issues.extend(other.issues);
    }
}

/// An error for each song that does not load as the player loads it,
/// which the player then skips: its audio, MIDI and lights all.
pub fn check_loads(songs: &Songs) -> VerificationReport {
    VerificationReport {
        issues: songs
            .failures()
            .iter()
            .map(|failure| Issue {
                severity: Severity::Error,
                category: Check::Loads,
                subject: failure.name().to_string(),
                message: format!("does not load, so the player skips it: {}", failure.error()),
            })
            .collect(),
    }
}

/// Checks a single song's tracks against the provided track mappings.
/// Returns an issue for each track they send to no output channel: one
/// with no entry, or an empty one.
pub fn check_track_mappings(song: &Song, track_mappings: &HashMap<String, Vec<u16>>) -> Vec<Issue> {
    song.tracks()
        .iter()
        .filter(|track| !routed(track_mappings, track.name()))
        .map(|track| Issue {
            severity: Severity::Warning,
            category: Check::TrackMappings,
            subject: song.name().to_string(),
            message: if track_mappings.contains_key(track.name()) {
                format!(
                    "track \"{}\" is mapped to no channels in track_mappings",
                    track.name()
                )
            } else {
                format!("track \"{}\" has no entry in track_mappings", track.name())
            },
        })
        .collect()
}

/// Checks all songs in a registry against the provided track mappings.
pub fn check_all_track_mappings(
    songs: &Songs,
    track_mappings: &HashMap<String, Vec<u16>>,
) -> VerificationReport {
    let mut report = VerificationReport::default();
    for song in songs.sorted_list() {
        report
            .issues
            .extend(check_track_mappings(&song, track_mappings));
    }
    report
}

/// What `check_ambient` is told of a playlist: the file's name and what it
/// says of ambient light, the playlist's own and each entry's.
pub struct AmbientPlaylist {
    pub name: String,
    pub ambient: Option<PlaylistAmbient>,
    /// Each entry's `ambient` as written, with the song it is before, in the
    /// playlist's order.
    pub entries: Vec<(String, Option<PlaylistAmbient>)>,
}

/// An error for each ambient light show that the player would try to play
/// under `lighting` (the profile `profile` names) and could not: the
/// profile's own, each playlist's and each playlist entry's, as the player
/// loads them ([`mtrack_core::lighting::ambient::load`]). `base` is the
/// project's directory, which a show's path is relative to.
pub fn check_ambient(
    base: &Path,
    lighting: Option<&Lighting>,
    profile: &str,
    playlists: &[AmbientPlaylist],
) -> VerificationReport {
    let layers = mtrack_core::config::lighting::layer_set(lighting);
    let mut report = VerificationReport::default();
    let mut check = |setting: String, playlist: Option<&PlaylistAmbient>| {
        let Err(error) = ambient::load(Some(base), &layers, lighting, playlist) else {
            return;
        };
        let message = match &error.path {
            None => format!(
                "{setting}: ambient light is misconfigured: {}",
                error.reason
            ),
            Some(path) => format!(
                "{setting}: ambient show {} does not load: {}",
                path.display(),
                error.reason
            ),
        };
        report.issues.push(Issue {
            severity: Severity::Error,
            category: Check::Ambient,
            subject: AMBIENT_SUBJECT.to_string(),
            message,
        });
    };
    check(format!("{profile}'s lighting settings"), None);
    for playlist in playlists {
        if playlist.ambient.is_some() {
            check(
                format!("{profile}, playlist {}", playlist.name),
                playlist.ambient.as_ref(),
            );
        }
        for (song, own) in &playlist.entries {
            if own.is_some() {
                let layered = config::ambient::layer(playlist.ambient.as_ref(), own.as_ref());
                check(
                    format!("{profile}, playlist {} entry \"{song}\"", playlist.name),
                    layered.as_ref(),
                );
            }
        }
    }
    report
}

/// The subject [`check_ambient`]'s issues are filed under.
pub const AMBIENT_SUBJECT: &str = "ambient light";

/// Logs warnings for any tracks in the song that are missing from the track mappings.
/// Intended to be called right before playback starts.
pub fn warn_unmapped_tracks(song: &Song, track_mappings: &HashMap<String, Vec<u16>>) {
    let unmapped: Vec<&str> = song
        .tracks()
        .iter()
        .filter(|track| !routed(track_mappings, track.name()))
        .map(|track| track.name())
        .collect();

    if !unmapped.is_empty() {
        tracing::warn!(
            song = song.name(),
            tracks = ?unmapped,
            "Song has {} track(s) with no track mapping; these tracks will be silent",
            unmapped.len()
        );
    }
}

/// Prints a verification report grouped by song name.
pub fn print_report(report: &VerificationReport, songs: &Songs) {
    if report.is_clean() {
        if songs.is_empty() {
            println!("\u{2705} Verification passed.");
        } else {
            println!("\u{2705} All {} song(s) passed verification.", songs.len());
        }
        return;
    }

    let mut by_song: BTreeMap<&str, Vec<&Issue>> = BTreeMap::new();
    for issue in &report.issues {
        by_song.entry(&issue.subject).or_default().push(issue);
    }

    let clean_count = songs
        .sorted_list()
        .iter()
        .filter(|song| !by_song.contains_key(song.name()))
        .count();

    for (subject, issues) in &by_song {
        let has_errors = issues.iter().any(|i| i.severity == Severity::Error);
        let icon = if has_errors {
            "\u{274c}"
        } else {
            "\u{26a0}\u{fe0f} "
        };
        println!("{} {}", icon, subject);
        for issue in issues {
            let severity_icon = match issue.severity {
                Severity::Warning => "\u{26a0}\u{fe0f} ",
                Severity::Error => "\u{274c}",
            };
            println!(
                "   {} [{}] {}",
                severity_icon, issue.category, issue.message
            );
        }
    }

    if clean_count > 0 {
        println!("\n\u{2705} {} song(s) passed all checks.", clean_count);
    }

    println!("\nSummary: {} issue(s) found.", report.issues.len());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn make_song(name: &str, track_names: &[&str]) -> Arc<Song> {
        Arc::new(Song::new_for_test(name, track_names))
    }

    fn make_mappings(names: &[&str]) -> HashMap<String, Vec<u16>> {
        names
            .iter()
            .enumerate()
            .map(|(i, name)| (name.to_string(), vec![(i + 1) as u16]))
            .collect()
    }

    #[test]
    fn test_check_track_mappings_all_mapped() {
        let song = make_song("test-song", &["guitar", "bass"]);
        let mappings = make_mappings(&["guitar", "bass"]);
        let issues = check_track_mappings(&song, &mappings);
        assert!(issues.is_empty());
    }

    #[test]
    fn test_check_track_mappings_some_unmapped() {
        let song = make_song("test-song", &["guitar", "bass", "click"]);
        let mappings = make_mappings(&["guitar", "bass"]);
        let issues = check_track_mappings(&song, &mappings);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].subject, "test-song");
        assert!(issues[0].message.contains("click"));
        assert_eq!(issues[0].severity, Severity::Warning);
        assert_eq!(issues[0].category, Check::TrackMappings);
        assert_eq!(issues[0].category.to_string(), "track-mappings");
    }

    #[test]
    fn a_track_mapped_to_no_channels_is_flagged_as_silent() {
        let song = make_song("test-song", &["guitar", "keys"]);
        let mut mappings = make_mappings(&["guitar"]);
        mappings.insert("keys".to_string(), vec![]);
        let issues = check_track_mappings(&song, &mappings);
        assert_eq!(issues.len(), 1);
        assert_eq!(
            issues[0].message,
            "track \"keys\" is mapped to no channels in track_mappings"
        );
    }

    #[test]
    fn test_check_track_mappings_none_mapped() {
        let song = make_song("test-song", &["guitar", "bass"]);
        let mappings = HashMap::new();
        let issues = check_track_mappings(&song, &mappings);
        assert_eq!(issues.len(), 2);
    }

    #[test]
    fn test_check_track_mappings_empty_song() {
        let song = make_song("empty-song", &[]);
        let mappings = make_mappings(&["guitar"]);
        let issues = check_track_mappings(&song, &mappings);
        assert!(issues.is_empty());
    }

    #[test]
    fn test_check_track_mappings_extra_mappings_ok() {
        let song = make_song("test-song", &["guitar"]);
        let mappings = make_mappings(&["guitar", "bass", "click"]);
        let issues = check_track_mappings(&song, &mappings);
        assert!(issues.is_empty());
    }

    #[test]
    fn test_check_all_track_mappings() {
        let mut songs_map = HashMap::new();
        songs_map.insert(
            "song-a".to_string(),
            make_song("song-a", &["guitar", "bass"]),
        );
        songs_map.insert(
            "song-b".to_string(),
            make_song("song-b", &["guitar", "click"]),
        );
        let songs = Songs::new(songs_map);
        let mappings = make_mappings(&["guitar", "bass"]);
        let report = check_all_track_mappings(&songs, &mappings);
        // song-b has "click" unmapped
        assert_eq!(report.issues.len(), 1);
        assert_eq!(report.issues[0].subject, "song-b");
    }

    #[test]
    fn test_verification_report_is_clean() {
        let report = VerificationReport::default();
        assert!(report.is_clean());
        assert!(!report.has_errors());
    }

    #[test]
    fn test_verification_report_has_errors() {
        let mut report = VerificationReport::default();
        report.issues.push(Issue {
            severity: Severity::Warning,
            category: Check::TrackMappings,
            subject: "song".to_string(),
            message: "warning".to_string(),
        });
        assert!(!report.has_errors());

        report.issues.push(Issue {
            severity: Severity::Error,
            category: Check::TrackMappings,
            subject: "song".to_string(),
            message: "error".to_string(),
        });
        assert!(report.has_errors());
    }

    #[test]
    fn test_verification_report_merge() {
        let mut report_a = VerificationReport::default();
        report_a.issues.push(Issue {
            severity: Severity::Warning,
            category: Check::TrackMappings,
            subject: "song".to_string(),
            message: "issue a".to_string(),
        });
        let mut report_b = VerificationReport::default();
        report_b.issues.push(Issue {
            severity: Severity::Error,
            category: Check::TrackMappings,
            subject: "song".to_string(),
            message: "issue b".to_string(),
        });
        report_a.merge(report_b);
        assert_eq!(report_a.issues.len(), 2);
        assert!(report_a.has_errors());
    }

    fn make_songs(entries: &[(&str, &[&str])]) -> Songs {
        let mut map = HashMap::new();
        for (name, tracks) in entries {
            map.insert(name.to_string(), make_song(name, tracks));
        }
        Songs::new(map)
    }

    #[test]
    fn test_warn_unmapped_tracks_all_mapped() {
        let song = make_song("test-song", &["guitar", "bass"]);
        let mappings = make_mappings(&["guitar", "bass"]);
        warn_unmapped_tracks(&song, &mappings);
    }

    #[test]
    fn test_warn_unmapped_tracks_some_unmapped() {
        let song = make_song("test-song", &["guitar", "bass", "click"]);
        let mappings = make_mappings(&["guitar"]);
        warn_unmapped_tracks(&song, &mappings);
    }

    #[test]
    fn test_warn_unmapped_tracks_none_mapped() {
        let song = make_song("test-song", &["guitar", "bass"]);
        warn_unmapped_tracks(&song, &HashMap::new());
    }

    #[test]
    fn test_warn_unmapped_tracks_empty_tracks() {
        let song = make_song("test-song", &[]);
        warn_unmapped_tracks(&song, &HashMap::new());
    }

    /// A song whose light show is timed in bars with no tempo anywhere
    /// does not load, and is an error naming it; a song that loads is not.
    #[test]
    fn a_song_that_does_not_load_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        for (name, tempo) in [
            ("Timed", "tempo:\n  bpm: 120\n  time_signature: 4/4\n"),
            ("Untimed", ""),
        ] {
            let dir = tmp.path().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            crate::testutil::write_wav(dir.join("track.wav"), vec![vec![0_i32; 48000]], 48000)
                .unwrap();
            std::fs::write(
                dir.join("song.yaml"),
                format!(
                    "kind: song\nname: {name}\nlighting:\n  - file: show.light\ntracks:\n  - \
                     name: track\n    file: track.wav\n{tempo}"
                ),
            )
            .unwrap();
            std::fs::write(
                dir.join("show.light"),
                "show \"S\" {\n    @1/1\n    wash: static color: \"blue\", duration: 4measures\n}\n",
            )
            .unwrap();
        }
        let songs = crate::songs::get_all_songs(tmp.path()).unwrap();
        let report = check_loads(&songs);
        assert!(report.has_errors());
        assert_eq!(report.issues.len(), 1);
        assert_eq!(report.issues[0].subject, "Untimed");
        assert_eq!(report.issues[0].category, Check::Loads);
        assert!(
            report.issues[0]
                .message
                .contains("Measure-based timing requires a tempo section"),
            "{}",
            report.issues[0].message
        );
    }

    #[test]
    fn test_print_report_clean() {
        let songs = make_songs(&[("song-a", &["guitar"]), ("song-b", &["bass"])]);
        let report = VerificationReport::default();
        print_report(&report, &songs);
    }

    #[test]
    fn test_print_report_warnings_only() {
        let songs = make_songs(&[("song-a", &["guitar"])]);
        let report = VerificationReport {
            issues: vec![Issue {
                severity: Severity::Warning,
                category: Check::TrackMappings,
                subject: "song-a".to_string(),
                message: "track \"guitar\" has no mapping".to_string(),
            }],
        };
        print_report(&report, &songs);
    }

    #[test]
    fn test_print_report_errors_only() {
        let songs = make_songs(&[("song-a", &["guitar"])]);
        let report = VerificationReport {
            issues: vec![Issue {
                severity: Severity::Error,
                category: Check::TrackMappings,
                subject: "song-a".to_string(),
                message: "track \"guitar\" has no mapping".to_string(),
            }],
        };
        print_report(&report, &songs);
    }

    #[test]
    fn test_print_report_mixed_songs() {
        let songs = make_songs(&[("song-a", &["guitar"]), ("song-b", &["bass"])]);
        let report = VerificationReport {
            issues: vec![Issue {
                severity: Severity::Warning,
                category: Check::TrackMappings,
                subject: "song-a".to_string(),
                message: "unmapped track".to_string(),
            }],
        };
        print_report(&report, &songs);
    }

    #[test]
    fn test_print_report_mixed_severities_same_song() {
        let songs = make_songs(&[("song-a", &["guitar", "bass"])]);
        let report = VerificationReport {
            issues: vec![
                Issue {
                    severity: Severity::Warning,
                    category: Check::TrackMappings,
                    subject: "song-a".to_string(),
                    message: "warning issue".to_string(),
                },
                Issue {
                    severity: Severity::Error,
                    category: Check::TrackMappings,
                    subject: "song-a".to_string(),
                    message: "error issue".to_string(),
                },
            ],
        };
        print_report(&report, &songs);
    }

    #[test]
    fn check_ambient_reports_a_timing_that_is_not_a_duration() {
        // Config loading refuses one, so only a config built by hand has it.
        let lighting: Lighting = ::config::Config::builder()
            .add_source(::config::File::from_str(
                "ambient:\n  show: a.light\n  fade_in: soon\n",
                ::config::FileFormat::Yaml,
            ))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();
        let report = check_ambient(Path::new("/nowhere"), Some(&lighting), "the profile", &[]);
        assert_eq!(report.issues.len(), 1);
        let issue = &report.issues[0];
        assert_eq!(issue.category, Check::Ambient);
        assert_eq!(issue.severity, Severity::Error);
        assert!(issue.message.contains("misconfigured"), "{}", issue.message);
        assert!(issue.message.contains("fade_in"), "{}", issue.message);
    }
}
