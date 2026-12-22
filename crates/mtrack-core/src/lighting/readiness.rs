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

//! Will the show reach the lights? The readiness of a project's lighting,
//! and the venue-side facts lint needs, gathered in one place.
//!
//! The player's Overview (`GetLightingReadiness`), MCP's `validate_lighting`
//! and the Nonchord hub's Setup page all ask it. They must never disagree,
//! so each builds its [`LintContext`] and its [`Readiness`] here rather than
//! resolving groups and universes on its own: [`gather`] from a loaded
//! lighting system and the songs, [`of_project`] from a project's files.
//! What only the machine itself can say (whether olad has an output patched
//! for a universe) is the player's to add ([`ReadinessOutput::olad`]).

pub mod report;

pub use crate::lighting::findings::VenueError;
pub use report::*;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use crate::lighting::effects::LayerSet;
use crate::lighting::lint::{
    GroupCapabilities, LintContext, Severity, SongSection, Warning, lint_shows, universe_coverage,
};
use crate::lighting::parser::LightShow;
use crate::lighting::system::LightingSystem;
use crate::songs::{Song, Songs};

/// Every distinct group name a set of shows targets, sorted and deduplicated.
pub fn group_names(shows: &[LightShow]) -> Vec<String> {
    let mut names: Vec<String> = shows
        .iter()
        .flat_map(|show| show.cues.iter())
        .flat_map(|cue| cue.effects.iter())
        .flat_map(|effect| effect.groups.iter().cloned())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Every song with lighting and the shows its files hold (sorted by name), in
/// the order the song list shows them.
///
/// These were parsed at song load with the song's own tempo map, the same parse
/// the player plays, so nothing here re-reads a file.
pub fn songs_with_lighting(songs: &Songs) -> Vec<(Arc<Song>, Vec<LightShow>)> {
    let mut out = Vec::new();
    for song in songs.sorted_list() {
        if song.dsl_lighting_shows().is_empty() {
            continue;
        }
        let shows = crate::songs::registered_shows(&song);
        out.push((song, shows));
    }
    out
}

/// What the loaded venue says about the groups a set of shows targets.
///
/// Everything here is empty when no venue is loaded, which makes the checks
/// that depend on it skip rather than report every group as empty.
#[derive(Default)]
pub struct VenueFacts {
    /// How many fixtures each group resolves to in the current venue.
    pub group_fixture_counts: HashMap<String, usize>,
    /// What each group's fixtures can do.
    pub group_capabilities: HashMap<String, GroupCapabilities>,
    /// The current venue's focus points; `None` without a venue.
    pub focus_points: Option<HashSet<String>>,
    /// Fixtures patched on a universe with no configured output.
    pub universe_warnings: Vec<Warning>,
    /// Fixtures of the venue patched over part of each other's addresses
    /// (kind `patch-overlap`, each pair of gangs once — fixtures at an
    /// identical span are ganged, not overlapping) and fixtures that run
    /// past address 512 (kind `patch-overrun`). A fixture whose type or mode
    /// did not load has no known footprint and is not checked.
    pub patch_warnings: Vec<Warning>,
    /// Why the current venue will not register — the first fixture that
    /// cannot be driven. The whole venue fails then (no fixture lights), so
    /// the group counts above, read from what did resolve, are empty.
    pub venue_error: Option<VenueError>,
    /// The player's lighting layers: what the lint names a layer by.
    pub layers: LayerSet,
}

impl VenueFacts {
    /// Resolves `names` against the current venue of `system`.
    ///
    /// `configured_universes` is the running profile's `dmx.universes`; `None`
    /// skips the universe check.
    pub fn collect(
        system: &mut LightingSystem,
        names: &[String],
        configured_universes: Option<&[u16]>,
    ) -> VenueFacts {
        let mut facts = VenueFacts {
            focus_points: system
                .get_current_venue()
                .map(|venue| venue.focus_points().keys().cloned().collect()),
            ..Default::default()
        };
        // Only when a venue is actually loaded. Without one every group
        // resolves to nothing, and reporting them all as empty would be noise
        // rather than a finding.
        if system.get_current_venue().is_none() {
            return facts;
        }
        // A venue that does not register lights nothing; say why rather than
        // letting it read as an empty rig.
        let fixtures = match system.load_current_venue_fixtures() {
            Ok(fixtures) => fixtures,
            Err(fault) => {
                facts.venue_error = Some(VenueError {
                    venue: fault.venue.unwrap_or_default(),
                    fixture: fault.fixture.unwrap_or_default(),
                    reason: fault.reason,
                });
                Vec::new()
            }
        };
        for name in names {
            let members = system.resolve_logical_group_graceful(name);
            facts
                .group_fixture_counts
                .insert(name.clone(), members.len());
            facts.group_capabilities.insert(
                name.clone(),
                GroupCapabilities::from_fixtures(
                    fixtures.iter().filter(|f| members.contains(&f.name)),
                ),
            );
        }
        if let Some(configured) = configured_universes {
            facts.universe_warnings = universe_coverage(&fixtures, configured);
        }
        facts.patch_warnings = system
            .current_venue_overlaps()
            .into_iter()
            .map(|overlap| Warning {
                kind: "patch-overlap",
                message: overlap.to_string(),
                severity: Severity::Attention,
            })
            .chain(
                system
                    .current_venue_overruns()
                    .into_iter()
                    .map(|overrun| Warning {
                        kind: "patch-overrun",
                        message: overrun.to_string(),
                        severity: Severity::Attention,
                    }),
            )
            .collect();
        facts
    }

    /// The lint context for shows accompanying `song` (or a bare source when
    /// `None`). Borrows the song, so it must not be held across an await.
    pub fn context<'a>(&self, song: Option<&'a Song>) -> LintContext<'a> {
        LintContext {
            song_duration: song.map(|s| s.duration()),
            beat_grid: song.and_then(|s| s.beat_grid()),
            group_fixture_counts: self.group_fixture_counts.clone(),
            group_capabilities: self.group_capabilities.clone(),
            focus_points: self.focus_points.clone(),
            palette_overrides: song
                .map(|s| s.palette().keys().cloned().collect())
                .unwrap_or_default(),
            layers: self.layers.clone(),
            sections: song.map(SongSection::of).unwrap_or_default(),
        }
    }

    /// Runs every lint check over `shows`, plus the venue-level findings:
    /// universe coverage and patch overlaps.
    pub fn lint(&self, shows: &[LightShow], song: Option<&Song>) -> Vec<Warning> {
        let mut warnings = lint_shows(shows, &self.context(song));
        warnings.extend(self.universe_warnings.iter().cloned());
        warnings.extend(self.patch_warnings.iter().cloned());
        warnings
    }
}

/// The DMX a project's running profile has: the universes it has an
/// output for, and its lighting system, loaded (none when the profile
/// configures no lighting, or its venues and types did not load). The
/// system is the player's engine's, whose lock the effects loop shares:
/// [`gather`] holds it only while it reads the venue.
pub struct Dmx<'a> {
    pub universes: &'a [u16],
    pub system: Option<&'a parking_lot::Mutex<LightingSystem>>,
}

/// The readiness of the lighting of `songs` on `dmx` (`None`: the profile
/// has no DMX), with its five checks: every fact the files and the loaded
/// system can say. `output.olad` is `None`: whether olad has an output
/// patched is the machine's to say, and the player adds it.
pub fn gather(songs: &Songs, dmx: Option<Dmx<'_>>) -> Readiness {
    // Shows are reported with or without DMX: a laptop with no DMX output is
    // where shows are written, and a show that does not load is broken there
    // too. Everything that needs a venue or an output is empty without one.
    let has_dmx = dmx.is_some();
    let configured: Vec<u16> = dmx
        .as_ref()
        .map(|d| d.universes.to_vec())
        .unwrap_or_default();

    // Every song with lighting, and the shows its files hold.
    let with_lighting = songs_with_lighting(songs);
    let all_shows: Vec<LightShow> = with_lighting
        .iter()
        .flat_map(|(_, shows)| shows.iter().cloned())
        .collect();
    let names = group_names(&all_shows);

    let mut facts = VenueFacts::default();
    let mut venue = None;
    let mut in_use: BTreeSet<String> = BTreeSet::new();
    let mut unresolved = Vec::new();
    let mut library = Vec::new();
    let mut used_universes: BTreeSet<u16> = BTreeSet::new();
    if let Some(system) = dmx.and_then(|d| d.system) {
        // Under the lock for as short a time as it takes to read what the
        // checks below need; the shows are linted once it is let go.
        let mut system = system.lock();
        let system = &mut *system;
        facts = VenueFacts::collect(system, &names, Some(&configured));
        // The library's own findings: two archives that would share a name,
        // an archive that cannot be read. Neither stops a load.
        library = system.library_findings().to_vec();
        if let Some(current) = system.get_current_venue() {
            let mut fixtures: Vec<&crate::lighting::types::Fixture> =
                current.fixtures().values().collect();
            fixtures.sort_by(|a, b| a.name().cmp(b.name()));
            for fixture in &fixtures {
                used_universes.insert(fixture.universe());
                match system.fixture_problem(current.name(), fixture) {
                    None => {
                        in_use.insert(fixture.fixture_type().to_string());
                    }
                    Some(reason) => unresolved.push(UnresolvedFixture {
                        fixture: fixture.name().to_string(),
                        fixture_type: fixture.fixture_type().to_string(),
                        reason,
                    }),
                }
            }
            venue = Some(ReadinessVenue {
                name: current.name().to_string(),
                fixtures: fixtures.len(),
                placed: fixtures.iter().filter(|f| f.position().is_some()).count(),
                focus_points: current.focus_points().keys().cloned().collect(),
            });
        }
    }

    let groups: Vec<ReadinessGroup> = names
        .iter()
        .filter(|_| has_dmx)
        .map(|name| ReadinessGroup {
            name: name.clone(),
            fixtures: facts.group_fixture_counts.get(name).copied().unwrap_or(0),
            songs: with_lighting
                .iter()
                .filter(|(_, shows)| group_names(shows).contains(name))
                .map(|(song, _)| song.name().to_string())
                .collect(),
        })
        .collect();

    let mut shows: Vec<ReadinessShow> = with_lighting
        .iter()
        .map(|(song, shows)| {
            let warnings: Vec<_> = facts
                .lint(shows, Some(song))
                .into_iter()
                // Venue-level: the Output and Venue checks already carry
                // them, and repeating them under every song would say each
                // once per song.
                .filter(|w| {
                    !matches!(
                        w.kind,
                        "unconfigured-universe" | "patch-overlap" | "patch-overrun"
                    )
                })
                .collect();
            let files: Vec<String> = song
                .dsl_lighting_shows()
                .iter()
                .map(|dsl| {
                    let path = dsl.file_path();
                    path.strip_prefix(song.base_path())
                        .unwrap_or(path)
                        .display()
                        .to_string()
                })
                .collect();
            ReadinessShow {
                song: song.name().to_string(),
                files,
                error: None,
                warnings,
            }
        })
        .collect();
    // A song whose show does not parse never loads (`Song::new` fails as a
    // whole), so it is not in the list above: the failure was recorded, with
    // the parser's own message, and that is the error.
    for failure in songs.failures() {
        if failure.concerns_lighting() {
            shows.push(ReadinessShow {
                song: failure.name().to_string(),
                files: Vec::new(),
                error: Some(failure.error().to_string()),
                warnings: Vec::new(),
            });
        }
    }
    shows.sort_by(|a, b| a.song.cmp(&b.song));

    let unconfigured: Vec<u16> = used_universes
        .iter()
        .copied()
        .filter(|u| !configured.contains(u))
        .collect();

    // The venue's own findings: whether it loads at all (one fixture that
    // cannot be driven fails the whole venue, and nothing lights), and
    // fixtures patched over each other or past the universe's end.
    let mut report = Readiness {
        dmx: has_dmx,
        venue,
        venue_error: facts.venue_error,
        patch_warnings: facts.patch_warnings,
        fixture_types: ReadinessTypes {
            in_use: in_use.into_iter().collect(),
            unresolved,
            library,
        },
        groups,
        shows,
        output: ReadinessOutput {
            universes: used_universes.into_iter().collect(),
            unconfigured,
            olad: None,
        },
        ambient: None,
        checks: Vec::new(),
    };
    report.checks = report.verdicts();
    report
}

/// The ambient light `lighting` and `playlist` give, loaded as the player
/// loads it ([`crate::lighting::ambient::load`]), and why it does not play
/// when it does not. `None` with no ambient light.
pub fn ambient_of(
    base: Option<&Path>,
    layers: &LayerSet,
    lighting: Option<&crate::config::Lighting>,
    playlist: Option<&crate::config::ambient::PlaylistAmbient>,
) -> Option<ReadinessAmbient> {
    match crate::lighting::ambient::load(base, layers, lighting, playlist) {
        Ok(None) => None,
        Ok(Some(loaded)) => Some(ReadinessAmbient {
            show: loaded.settings.show,
            error: None,
        }),
        Err(e) => Some(ReadinessAmbient {
            error: Some(e.to_string()),
            show: e.show,
        }),
    }
}

/// The readiness of a project's lighting from its files alone, with no
/// hardware: `dmx` is the running profile's DMX section (`None` when it has
/// none), whose lighting is loaded from `project` as the player's engine
/// loads it, and `songs` the project's songs as they were read
/// ([`crate::songs::get_all_songs`]).
pub fn of_project(project: &Path, dmx: Option<&crate::config::Dmx>, songs: &Songs) -> Readiness {
    with_project_dmx(project, dmx, |dmx| gather(songs, dmx))
}

/// `then` given the [`Dmx`] a project's profile has from its files: its
/// configured universes, and its lighting loaded from `project` as the
/// player's engine loads it (none when its section has no lighting, or it
/// does not load, as on the player); `None` without a DMX section.
pub fn with_project_dmx<T>(
    project: &Path,
    dmx: Option<&crate::config::Dmx>,
    then: impl FnOnce(Option<Dmx<'_>>) -> T,
) -> T {
    let Some(dmx) = dmx else {
        return then(None);
    };
    let mut universes: Vec<u16> = dmx.universes().iter().map(|u| u.universe()).collect();
    universes.sort_unstable();
    universes.dedup();
    let system = dmx.lighting().and_then(|lighting| {
        let mut system = LightingSystem::new();
        system
            .load(lighting, project)
            .ok()
            .map(|()| parking_lot::Mutex::new(system))
    });
    then(Some(Dmx {
        universes: &universes,
        system: system.as_ref(),
    }))
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::config::Lighting;

    /// A system with a two-fixture venue: one tagged `wash` on universe 1,
    /// one untagged on universe 4.
    fn system(dir: &std::path::Path) -> LightingSystem {
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::create_dir_all(dir.join("venues")).unwrap();
        std::fs::write(
            dir.join("types/par.light"),
            "fixture_type \"Par\" {\n  channels: 2\n  channel_map: { \"dimmer\": 1, \"red\": 2 }\n}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("venues/v.light"),
            "venue \"v\" {\n  fixture \"A\" Par @ 1:1 tags [\"wash\"]\n  fixture \"B\" Par @ 4:1\n}\n",
        )
        .unwrap();
        let yaml = "directories:\n  fixture_types: types\n  venues: venues\ncurrent_venue: v\n\
                    groups:\n  washes:\n    name: washes\n    constraints:\n      - AllOf: [\"wash\"]\n";
        let config: Lighting = config::Config::builder()
            .add_source(config::File::from_str(yaml, config::FileFormat::Yaml))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();
        let mut system = LightingSystem::new();
        system.load(&config, dir).unwrap();
        system
    }

    #[test]
    fn ambient_light_is_reported_with_why_it_does_not_load() {
        let dir = tempfile::tempdir().unwrap();
        let lighting = |show: &str| -> Lighting {
            let yaml = format!(
                "ambient:\n  show: {show}\ngroups:\n  wash:\n    name: wash\n    constraints:\n    - AllOf: [wash]\n"
            );
            ::config::Config::builder()
                .add_source(::config::File::from_str(&yaml, ::config::FileFormat::Yaml))
                .build()
                .unwrap()
                .try_deserialize()
                .unwrap()
        };
        let report = |show: &str| {
            ambient_of(
                Some(dir.path()),
                &LayerSet::default(),
                Some(&lighting(show)),
                None,
            )
        };
        std::fs::write(
            dir.path().join("good.light"),
            "show \"Glow\" {\n    @00:00.000\n    wash: static color: \"blue\", duration: 5s\n}\n",
        )
        .unwrap();
        assert_eq!(
            report("good.light"),
            Some(ReadinessAmbient {
                show: "good.light".to_string(),
                error: None
            })
        );
        let missing = report("missing.light").unwrap();
        assert_eq!(missing.show, "missing.light");
        assert!(missing.error.unwrap().contains("No such file"));

        let none: Lighting = ::config::Config::builder()
            .add_source(::config::File::from_str("{}", ::config::FileFormat::Yaml))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();
        assert_eq!(
            ambient_of(Some(dir.path()), &LayerSet::default(), Some(&none), None),
            None
        );
    }

    #[test]
    fn no_venue_means_no_facts() {
        let mut system = LightingSystem::new();
        let facts = VenueFacts::collect(&mut system, &["washes".to_string()], Some(&[1]));
        assert!(facts.group_fixture_counts.is_empty());
        assert!(facts.focus_points.is_none());
        assert!(facts.universe_warnings.is_empty());
    }

    #[test]
    fn groups_resolve_against_the_current_venue() {
        let dir = tempfile::tempdir().unwrap();
        let mut system = system(dir.path());
        let names = vec!["washes".to_string(), "nobody".to_string()];
        let facts = VenueFacts::collect(&mut system, &names, Some(&[1]));
        assert_eq!(facts.group_fixture_counts["washes"], 1);
        assert_eq!(facts.group_fixture_counts["nobody"], 0);
        assert_eq!(facts.group_capabilities["washes"].fixtures, 1);
        assert_eq!(facts.focus_points, Some(HashSet::new()));
        // Universe 4 has no configured output.
        assert_eq!(facts.universe_warnings.len(), 1);
        assert_eq!(facts.universe_warnings[0].kind, "unconfigured-universe");
    }

    #[test]
    fn the_universe_check_is_skipped_without_a_configured_list() {
        let dir = tempfile::tempdir().unwrap();
        let mut system = system(dir.path());
        let facts = VenueFacts::collect(&mut system, &[], None);
        assert!(facts.universe_warnings.is_empty());
    }

    #[test]
    fn fixtures_patched_over_each_other_are_a_finding() {
        let dir = tempfile::tempdir().unwrap();
        let mut system = system(dir.path());
        let facts = VenueFacts::collect(&mut system, &[], Some(&[1, 4]));
        assert!(facts.patch_warnings.is_empty(), "A and B do not overlap");

        // C starts on A's second address.
        std::fs::write(
            dir.path().join("venues/v.light"),
            "venue \"v\" {\n  fixture \"A\" Par @ 1:1 tags [\"wash\"]\n  fixture \"B\" Par @ 4:1\n  \
             fixture \"C\" Par @ 1:2\n}\n",
        )
        .unwrap();
        system.reload_venues().unwrap();
        let facts = VenueFacts::collect(&mut system, &[], Some(&[1, 4]));
        assert_eq!(facts.patch_warnings.len(), 1, "{:?}", facts.patch_warnings);
        assert_eq!(facts.patch_warnings[0].kind, "patch-overlap");
        let message = &facts.patch_warnings[0].message;
        assert!(message.contains("\"A\" and \"C\""), "{message}");
        assert!(message.contains("universe 1 at address 2"), "{message}");
        let kinds: Vec<&str> = facts.lint(&[], None).iter().map(|w| w.kind).collect();
        assert_eq!(kinds, ["patch-overlap"]);
    }

    #[test]
    fn ganged_fixtures_are_quiet_and_an_overrun_is_a_finding() {
        let dir = tempfile::tempdir().unwrap();
        let mut system = system(dir.path());
        // Three pars ganged at 1:1: deliberate, not an overlap. D runs
        // from 512 past the end of the universe.
        std::fs::write(
            dir.path().join("venues/v.light"),
            "venue \"v\" {\n  fixture \"A\" Par @ 1:1\n  fixture \"A2\" Par @ 1:1\n  \
             fixture \"A3\" Par @ 1:1\n  fixture \"D\" Par @ 1:512\n}\n",
        )
        .unwrap();
        system.reload_venues().unwrap();
        let facts = VenueFacts::collect(&mut system, &[], Some(&[1]));
        assert_eq!(facts.patch_warnings.len(), 1, "{:?}", facts.patch_warnings);
        assert_eq!(facts.patch_warnings[0].kind, "patch-overrun");
        assert!(facts.patch_warnings[0].message.contains("\"D\""));
        assert!(facts.venue_error.is_none());
    }

    #[test]
    fn a_venue_that_will_not_register_is_an_error_not_an_empty_rig() {
        let dir = tempfile::tempdir().unwrap();
        let mut system = system(dir.path());
        std::fs::write(
            dir.path().join("venues/v.venue"),
            "venue \"v\" {\n  fixture \"A\" Par @ 1:1 tags [\"wash\"]\n  \
             fixture \"B\" Par mode \"8: RGBS\" @ 1:10\n}\n",
        )
        .unwrap();
        std::fs::remove_file(dir.path().join("venues/v.light")).unwrap();
        system.reload_venues().unwrap();
        let facts = VenueFacts::collect(&mut system, &["washes".to_string()], Some(&[1]));
        let error = facts.venue_error.expect("the venue does not register");
        assert_eq!(error.venue, "v");
        assert_eq!(error.fixture, "B");
        assert!(
            error.reason.contains("is not GDTF-sourced"),
            "{}",
            error.reason
        );
    }

    #[test]
    fn lint_reports_an_empty_group_and_the_universe_finding() {
        let dir = tempfile::tempdir().unwrap();
        let mut system = system(dir.path());
        let shows: Vec<LightShow> = crate::lighting::parser::parse_light_shows_with_tempo(
            "show \"S\" {\n    @00:00.000\n    nobody: static color: \"red\", duration: 2s\n}\n",
            None,
        )
        .unwrap()
        .into_values()
        .collect();
        let names = group_names(&shows);
        assert_eq!(names, vec!["nobody".to_string()]);
        let facts = VenueFacts::collect(&mut system, &names, Some(&[1]));
        let kinds: Vec<&str> = facts.lint(&shows, None).iter().map(|w| w.kind).collect();
        assert!(kinds.contains(&"empty-group"), "{kinds:?}");
        assert!(kinds.contains(&"unconfigured-universe"), "{kinds:?}");
    }

    #[test]
    fn a_project_s_files_give_its_readiness_with_no_hardware() {
        let dir = tempfile::tempdir().unwrap();
        system(dir.path());
        std::fs::create_dir_all(dir.path().join("songs")).unwrap();
        let songs = crate::songs::get_all_songs(&dir.path().join("songs")).unwrap();
        let yaml = "universes:\n  - universe: 1\n    name: main\nlighting:\n  directories:\n    \
                    fixture_types: types\n    venues: venues\n  current_venue: v\n";
        let dmx: crate::config::Dmx = config::Config::builder()
            .add_source(config::File::from_str(yaml, config::FileFormat::Yaml))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();
        let report = of_project(dir.path(), Some(&dmx), &songs);
        assert!(report.dmx);
        assert_eq!(report.venue.as_ref().map(|v| v.fixtures), Some(2));
        assert_eq!(report.fixture_types.in_use, ["Par"]);
        // B is on universe 4, which the profile has no output for.
        assert_eq!(report.output.universes, [1, 4]);
        assert_eq!(report.output.unconfigured, [4]);
        assert_eq!(report.output.olad, None);
        let keys: Vec<CheckKey> = report.checks.iter().map(|c| c.key).collect();
        assert_eq!(
            keys,
            [
                CheckKey::Fixtures,
                CheckKey::Venue,
                CheckKey::Groups,
                CheckKey::Shows,
                CheckKey::Output
            ]
        );
        assert_eq!(report.checks[4].state, CheckState::Blocked);
        // It is what a page is sent.
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["output"]["unconfigured"], serde_json::json!([4]));

        // No DMX section: the shows can still be checked, nothing else.
        let report = of_project(dir.path(), None, &songs);
        assert!(!report.dmx && report.venue.is_none());
    }
}
