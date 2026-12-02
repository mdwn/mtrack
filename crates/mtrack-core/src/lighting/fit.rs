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

//! Fitting a project's shows to a venue (design `lighting_ui_design.md` §9).
//!
//! An imported venue arrives untagged, so every group a show uses finds
//! nothing. This module answers "which fixtures should carry which tags?" as a
//! *suggestion* a user can check: a set of fixtures, the tags that would put
//! them in the group, and a structured reason. The rules are pure functions
//! over plain data ([`suggest`]) so they are unit-testable and so the web UI
//! and the MCP `suggest_group_tags` tool, which both go through
//! [`FitReport::gather`], cannot disagree.

mod types;

use std::collections::{BTreeMap, BTreeSet};

use crate::config::lighting::{GroupConstraint, LogicalGroup};
use crate::lighting::effects::{FixtureCapabilities, FixtureInfo};
use crate::lighting::lint::{GroupCapabilities, focus_targets};
use crate::lighting::parser::LightShow;

pub use crate::lighting::lint::Want;
pub use types::*;

use crate::lighting::readiness::Dmx;

/// What the shows ask of each group they target, by lint's rules.
pub fn wants_by_group(shows: &[LightShow]) -> BTreeMap<String, BTreeSet<Want>> {
    let mut out: BTreeMap<String, BTreeSet<Want>> = BTreeMap::new();
    for effect in shows
        .iter()
        .flat_map(|s| s.cues.iter())
        .flat_map(|c| c.effects.iter())
    {
        let mut wants = BTreeSet::new();
        wants.extend(Want::of(&effect.effect_type));
        if effect.per_cell {
            wants.insert(Want::Cells);
        }
        for group in &effect.groups {
            out.entry(group.clone()).or_default().extend(&wants);
        }
    }
    out
}

/// Every focus point the shows aim a `move` at, with no regard to the venue,
/// keyed by name and mapped to the shows' names.
pub fn focus_names(shows: &[LightShow]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for effect in shows
        .iter()
        .flat_map(|s| s.cues.iter())
        .flat_map(|c| c.effects.iter())
    {
        out.extend(focus_targets(&effect.effect_type).map(str::to_string));
    }
    out
}

impl Needs {
    pub fn of(group: &LogicalGroup) -> Needs {
        let mut needs = Needs::default();
        for constraint in group.constraints() {
            match constraint {
                GroupConstraint::AllOf(tags) => needs.all_of.extend(tags.iter().cloned()),
                GroupConstraint::AnyOf(tags) => needs.any_of.extend(tags.iter().cloned()),
                GroupConstraint::Prefer(tags) => needs.prefer.extend(tags.iter().cloned()),
                _ => {}
            }
        }
        needs
    }

    /// The tags that would put a fixture in the group: every `AllOf` tag, plus
    /// the first of `AnyOf` (any one satisfies it; the first is the author's
    /// first choice).
    pub fn tags_to_apply(&self) -> Vec<String> {
        let mut tags = self.all_of.clone();
        if let Some(first) = self.any_of.first() {
            tags.push(first.clone());
        }
        let mut seen = BTreeSet::new();
        tags.retain(|t| seen.insert(t.clone()));
        tags
    }

    /// Nothing to tag for.
    pub fn is_empty(&self) -> bool {
        self.all_of.is_empty() && self.any_of.is_empty()
    }
}

impl Height {
    pub fn of(z: f64) -> Height {
        if z < 0.5 {
            Height::Deck
        } else if z < 2.5 {
            Height::Low
        } else {
            Height::Truss
        }
    }

    fn word(self) -> &'static str {
        match self {
            Height::Deck => "deck",
            Height::Low => "low rig",
            Height::Truss => "truss",
        }
    }
}

impl Depth {
    fn word(self) -> &'static str {
        match self {
            Depth::Downstage => "downstage",
            Depth::Mid => "midstage",
            Depth::Upstage => "upstage",
        }
    }
}

/// A venue fixture, reduced to what fitting needs.
#[derive(Clone, Debug)]
pub struct FitFixture {
    pub name: String,
    pub fixture_type: String,
    pub tags: Vec<String>,
    pub position: Option<[f64; 3]>,
    pub capabilities: FixtureCapabilities,
    /// The fixture tallied as a group of one, for what a show can ask of it.
    pub tally: GroupCapabilities,
    /// Colour comes from a wheel (`color1`, `color2`, ...) rather than a
    /// mix: the engine models no wheel, so it is not `color`.
    pub color_wheel: bool,
}

impl FitFixture {
    /// `info` from the loaded system, `tags` from the venue's fixture.
    pub fn from_info(info: &FixtureInfo, tags: &[String]) -> FitFixture {
        FitFixture {
            name: info.name.clone(),
            fixture_type: info.fixture_type.clone(),
            tags: tags.to_vec(),
            position: info.position,
            capabilities: info.capabilities(),
            tally: GroupCapabilities::from_fixtures([info]),
            color_wheel: !info.capabilities().contains(FixtureCapabilities::RGB_COLOR)
                && info.channels.keys().any(|name| is_wheel_channel(&name)),
        }
    }

    /// Whether the fixture can do what `want` asks, by lint's rules.
    pub fn can(&self, want: Want) -> bool {
        self.tally.have(want) > 0
    }

    /// Whether it pans or tilts: a mover, which the show aims, not its
    /// mounting (`lighting::aim`). The plan's `pan_tilt` capability.
    pub fn is_mover(&self) -> bool {
        self.can(Want::Move)
    }

    /// What the fixture can do of what a show asks ([`Want::ALL`], by
    /// lint's rule, `Want::met_by`), in the order a page lists them.
    pub fn wants(&self) -> Vec<Want> {
        Want::ALL
            .into_iter()
            .filter(|want| self.can(*want))
            .collect()
    }

    /// The capability names the pages show: the four shows can ask for
    /// (`color`, `pan_tilt`, `strobe`, `cells`) first, then what else the
    /// fixture has — `dimmer`, `white`, `zoom`, `focus`, `gobo` and
    /// `color_wheel`.
    pub fn capability_names(&self) -> Vec<Capability> {
        let mut out = Vec::new();
        for (want, name) in [
            (Want::Color, Capability::Color),
            // `is_mover`.
            (Want::Move, Capability::PanTilt),
            (Want::Strobe, Capability::Strobe),
            (Want::Cells, Capability::Cells),
        ] {
            if self.can(want) {
                out.push(name);
            }
        }
        for (bit, name) in [
            (FixtureCapabilities::DIMMING, Capability::Dimmer),
            (FixtureCapabilities::WHITE_COLOR, Capability::White),
            (FixtureCapabilities::ZOOMING, Capability::Zoom),
            (FixtureCapabilities::FOCUSING, Capability::Focus),
            (FixtureCapabilities::GOBO, Capability::Gobo),
        ] {
            if self.capabilities.contains(bit) {
                out.push(name);
            }
        }
        if self.color_wheel {
            out.push(Capability::ColorWheel);
        }
        out
    }
}

/// Whether a channel name is a colour wheel's: `color1`, `color2`, ... (what
/// the GDTF distiller names an attribute it has no canonical name for).
fn is_wheel_channel(name: &str) -> bool {
    name.strip_prefix("color")
        .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
}

/// Where a cluster hangs. Both `None` when the venue does not place it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Place {
    height: Option<Height>,
    depth: Option<Depth>,
}

impl Place {
    fn words(self) -> Option<String> {
        match (self.depth, self.height) {
            (Some(d), Some(h)) => Some(format!("{} {}", d.word(), h.word())),
            (None, Some(h)) => Some(h.word().to_string()),
            (Some(d), None) => Some(d.word().to_string()),
            (None, None) => None,
        }
    }
}

/// Bands the depth of `y` in thirds of `[min, max]`; `None` when the venue's
/// extent is nil, since one depth is no information.
fn depth_of(y: f64, range: Option<(f64, f64)>) -> Option<Depth> {
    let (min, max) = range?;
    let third = (max - min) / 3.0;
    if third <= 0.0 {
        return None;
    }
    Some(if y < min + third {
        Depth::Downstage
    } else if y < min + 2.0 * third {
        Depth::Mid
    } else {
        Depth::Upstage
    })
}

/// Suggests which of `fixtures` should carry `needs` for a group the shows ask
/// `wants` of.
///
/// Candidates are the fixtures able to do every want; they are clustered by
/// type, then (for fixtures the venue places) by height and depth band. The
/// largest cluster is the suggestion (ties: type name, then place, then first
/// fixture name) and the rest are `others`. `fixtures` must be the whole venue,
/// because the depth bands are thirds of *its* y-extent.
pub fn suggest(needs: &Needs, wants: &BTreeSet<Want>, fixtures: &[FitFixture]) -> Fit {
    // Nothing to tag for: an undeclared group, or one selected by count alone.
    if needs.is_empty() {
        return Fit::default();
    }
    let y_range = fixtures
        .iter()
        .filter_map(|f| f.position.map(|p| p[1]))
        .fold(None, |acc: Option<(f64, f64)>, y| match acc {
            None => Some((y, y)),
            Some((lo, hi)) => Some((lo.min(y), hi.max(y))),
        });

    let mut clusters: BTreeMap<(String, Place), Vec<String>> = BTreeMap::new();
    for fixture in fixtures.iter().filter(|f| wants.iter().all(|w| f.can(*w))) {
        let place = match fixture.position {
            Some(p) => Place {
                height: Some(Height::of(p[2])),
                depth: depth_of(p[1], y_range),
            },
            None => Place {
                height: None,
                depth: None,
            },
        };
        clusters
            .entry((fixture.fixture_type.clone(), place))
            .or_default()
            .push(fixture.name.clone());
    }

    let mut found: Vec<(Place, Cluster)> = clusters
        .into_iter()
        .map(|((fixture_type, place), mut names)| {
            names.sort();
            (
                place,
                Cluster {
                    fixtures: names,
                    fixture_type,
                    place: place.words(),
                    height: place.height,
                    depth: place.depth,
                },
            )
        })
        .collect();
    // Largest first; the BTreeMap order already broke ties by type, then place.
    found.sort_by_key(|b| std::cmp::Reverse(b.1.fixtures.len()));

    let mut clusters = found.into_iter().map(|(_, c)| c);
    let Some(first) = clusters.next() else {
        let unmet: Vec<Want> = wants
            .iter()
            .copied()
            .filter(|w| !fixtures.iter().any(|f| f.can(*w)))
            .collect();
        let together = unmet.is_empty() && !wants.is_empty();
        return Fit {
            suggestion: None,
            others: Vec::new(),
            unmet: if together {
                wants.iter().copied().collect()
            } else {
                unmet
            },
            unmet_together: together,
        };
    };
    Fit {
        suggestion: Some(Suggestion {
            fixtures: first.fixtures.clone(),
            tags: needs.tags_to_apply(),
            reason: Reason {
                count: first.fixtures.len(),
                fixture_type: first.fixture_type,
                place: first.place,
                height: first.height,
                depth: first.depth,
                can: wants.iter().copied().collect(),
            },
        }),
        others: clusters.collect(),
        unmet: Vec::new(),
        unmet_together: false,
    }
}

/// The fit of `songs`' shows to `dmx`'s current venue (`None`: the profile
/// has no DMX), as the Fit shows page and MCP's `suggest_group_tags` show
/// it: every fact the files and the loaded system can say. What only the
/// machine can say (olad's port, whether it answered, which universes it
/// has no output for) is left empty for the player to add. The lighting
/// system is locked only while the venue is read.
pub fn gather(songs: &crate::songs::Songs, dmx: Option<Dmx<'_>>) -> FitReport {
    {
        use crate::lighting::readiness::{group_names, songs_with_lighting};

        let with_lighting = songs_with_lighting(songs);
        let all_shows: Vec<LightShow> = with_lighting
            .iter()
            .flat_map(|(_, shows)| shows.iter().cloned())
            .collect();
        let names = group_names(&all_shows);
        let wants = wants_by_group(&all_shows);
        let wanted_focus = focus_names(&all_shows);

        let configured: Vec<u16> = dmx
            .as_ref()
            .map(|d| d.universes.to_vec())
            .unwrap_or_default();
        let mut report = FitReport {
            venue: None,
            groups: Vec::new(),
            focus_points_wanted: Vec::new(),
            output: FitOutput {
                unconfigured: Vec::new(),
                unpatched: Vec::new(),
                reachable: None,
                ola_http_port: None,
            },
        };
        let Some(system) = dmx.and_then(|d| d.system) else {
            return report;
        };

        let mut used_universes: BTreeSet<u16> = BTreeSet::new();
        {
            let mut guard = system.lock();
            let Some(venue) = guard.get_current_venue() else {
                return report;
            };
            let venue_name = venue.name().to_string();
            let focus_points: Vec<String> = venue.focus_points().keys().cloned().collect();
            // A venue that does not register lights nothing: the report
            // says why (`venue.error`) instead of showing an empty rig.
            let (infos, venue_error) = match guard.load_current_venue_fixtures() {
                Ok(infos) => (infos, None),
                Err(fault) => (
                    Vec::new(),
                    Some(FitVenueError {
                        fixture: fault.fixture,
                        reason: fault.reason,
                    }),
                ),
            };
            let mut fit_fixtures: Vec<FitFixture> = infos
                .iter()
                .filter_map(|info| {
                    let fixture = venue.fixtures().get(&info.name)?;
                    Some(FitFixture::from_info(info, fixture.tags()))
                })
                .collect();
            fit_fixtures.sort_by(|a, b| a.name.cmp(&b.name));
            for fixture in venue.fixtures().values() {
                used_universes.insert(fixture.universe());
            }

            report.venue = Some(FitVenue {
                name: venue_name,
                fixtures: fit_fixtures
                    .iter()
                    .map(|f| FitFixtureView {
                        name: f.name.clone(),
                        fixture_type: f.fixture_type.clone(),
                        tags: f.tags.clone(),
                        position: f.position,
                        capabilities: f.capability_names(),
                    })
                    .collect(),
                focus_points: focus_points.clone(),
                error: venue_error,
            });

            for name in &names {
                let members = guard.resolve_logical_group_graceful(name);
                let defined = guard
                    .logical_groups_iter()
                    .find(|(n, _)| n.as_str() == name)
                    .map(|(_, g)| Needs::of(g));
                let group_wants = wants.get(name).cloned().unwrap_or_default();
                let songs_using: Vec<String> = with_lighting
                    .iter()
                    .filter(|(_, shows)| group_names(shows).contains(name))
                    .map(|(song, _)| song.name().to_string())
                    .collect();
                let fit = match (&defined, members.is_empty()) {
                    (Some(needs), true) => suggest(needs, &group_wants, &fit_fixtures),
                    _ => Fit::default(),
                };
                let needs = defined.clone().unwrap_or_default();
                report.groups.push(FitGroup {
                    name: name.clone(),
                    defined: defined.is_some(),
                    tags: needs.tags_to_apply(),
                    needs,
                    fixtures: members,
                    songs: songs_using,
                    wants: group_wants.iter().copied().collect(),
                    fit,
                });
            }

            for focus in wanted_focus.iter().filter(|f| !focus_points.contains(f)) {
                let songs_aiming: Vec<String> = with_lighting
                    .iter()
                    .filter(|(_, shows)| focus_names(shows).contains(focus))
                    .map(|(song, _)| song.name().to_string())
                    .collect();
                report.focus_points_wanted.push(FocusWanted {
                    name: focus.clone(),
                    songs: songs_aiming,
                });
            }
        }

        report.output.unconfigured = used_universes
            .iter()
            .copied()
            .filter(|u| !configured.contains(u))
            .collect();
        report
    }
}

/// The fit of a project's shows from its files alone, with no hardware, as
/// [`crate::lighting::readiness::of_project`] reads them: `dmx` is the
/// running profile's DMX section (`None` when it has none), whose lighting
/// is loaded from `project` as the player's engine loads it, and `songs`
/// the project's songs as they were read.
pub fn of_project(
    project: &std::path::Path,
    dmx: Option<&crate::config::Dmx>,
    songs: &crate::songs::Songs,
) -> FitReport {
    crate::lighting::readiness::with_project_dmx(project, dmx, |dmx| gather(songs, dmx))
}

#[cfg(test)]
mod test {
    use super::*;

    /// A fixture with the channels that give it `capabilities`.
    fn fixture(
        name: &str,
        fixture_type: &str,
        position: Option<[f64; 3]>,
        capabilities: &[FixtureCapabilities],
    ) -> FitFixture {
        let channels = capabilities
            .iter()
            .flat_map(|c| match *c {
                FixtureCapabilities::RGB_COLOR => vec!["red", "green", "blue"],
                FixtureCapabilities::DIMMING => vec!["dimmer"],
                FixtureCapabilities::STROBING => vec!["strobe"],
                FixtureCapabilities::PANNING => vec!["pan"],
                FixtureCapabilities::TILTING => vec!["tilt"],
                _ => vec![],
            })
            .enumerate()
            .map(|(offset, name)| (name.to_string(), offset as u16 + 1))
            .collect();
        let mut info = FixtureInfo::new(name.into(), 1, 1, fixture_type.into(), channels, None);
        info.position = position;
        FitFixture::from_info(&info, &[])
    }

    const MOVER: &[FixtureCapabilities] = &[
        FixtureCapabilities::PANNING,
        FixtureCapabilities::TILTING,
        FixtureCapabilities::RGB_COLOR,
    ];
    const WASH: &[FixtureCapabilities] = &[FixtureCapabilities::RGB_COLOR];

    fn needs(all_of: &[&str], any_of: &[&str]) -> Needs {
        Needs {
            all_of: all_of.iter().map(|s| s.to_string()).collect(),
            any_of: any_of.iter().map(|s| s.to_string()).collect(),
            prefer: vec![],
        }
    }

    fn wants(list: &[Want]) -> BTreeSet<Want> {
        list.iter().copied().collect()
    }

    use crate::testutil::lighting::shows;

    #[test]
    fn dimmer_and_pulse_want_a_dimmer_or_colour() {
        let shows = shows(
            "show \"S\" {\n    @00:00.000\n    a: dimmer start: 100%, end: 0%, duration: 1s\n    \
             b: pulse frequency: 1, intensity: 0.5, duration: 1s\n}\n",
        );
        let wants = wants_by_group(&shows);
        assert_eq!(wants["a"], self::wants(&[Want::Dimmer]));
        assert_eq!(wants["b"], self::wants(&[Want::Dimmer]));

        let only_dimmer = fixture("d", "Dim", None, &[FixtureCapabilities::DIMMING]);
        let only_rgb = fixture("c", "Rgb", None, WASH);
        let neither = fixture("n", "Pan", None, &[FixtureCapabilities::PANNING]);
        assert!(only_dimmer.can(Want::Dimmer));
        assert!(only_rgb.can(Want::Dimmer));
        assert!(!neither.can(Want::Dimmer));

        // A candidate must satisfy it, so applying leaves no capability-gap.
        let fixtures = vec![neither, only_dimmer];
        let s = suggest(
            &needs(&["g"], &[]),
            &self::wants(&[Want::Dimmer]),
            &fixtures,
        )
        .suggestion
        .unwrap();
        assert_eq!(s.fixtures, vec!["d".to_string()]);
    }

    #[test]
    fn focus_names_come_from_both_ends_of_a_move() {
        let shows = shows(
            "show \"S\" {\n    @00:00.000\n    movers: move from: \"a\", to: \"b\", duration: 1s\n    \
             movers: move pan: 10deg, tilt: 5deg, duration: 1s\n}\n",
        );
        let names: Vec<String> = focus_names(&shows).into_iter().collect();
        assert_eq!(names, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn needs_take_all_of_and_the_first_any_of() {
        let group = LogicalGroup::new(
            "g".into(),
            vec![
                GroupConstraint::AllOf(vec!["moving_head".into(), "hero".into()]),
                GroupConstraint::AnyOf(vec!["left".into(), "right".into()]),
                GroupConstraint::Prefer(vec!["front".into()]),
                GroupConstraint::MinCount(2),
            ],
        );
        let n = Needs::of(&group);
        assert_eq!(n.prefer, vec!["front".to_string()]);
        assert_eq!(
            n.tags_to_apply(),
            vec![
                "moving_head".to_string(),
                "hero".to_string(),
                "left".to_string()
            ]
        );
    }

    #[test]
    fn candidates_must_do_everything_the_shows_ask() {
        let fixtures = vec![
            fixture("m1", "Viper", None, MOVER),
            fixture("w1", "Par", None, WASH),
        ];
        let fit = suggest(
            &needs(&["movers"], &[]),
            &wants(&[Want::Move, Want::Color]),
            &fixtures,
        );
        let s = fit.suggestion.unwrap();
        assert_eq!(s.fixtures, vec!["m1".to_string()]);
        assert_eq!(s.tags, vec!["movers".to_string()]);
        assert_eq!(s.reason.can, vec![Want::Move, Want::Color]);
        assert!(fit.others.is_empty());
    }

    #[test]
    fn an_unplaced_venue_clusters_by_type_alone() {
        let fixtures = vec![
            fixture("a", "Viper", None, MOVER),
            fixture("b", "Viper", None, MOVER),
            fixture("c", "Esprite", None, MOVER),
        ];
        let fit = suggest(&needs(&["m"], &[]), &wants(&[Want::Move]), &fixtures);
        let s = fit.suggestion.unwrap();
        assert_eq!(s.fixtures, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(s.reason.fixture_type, "Viper");
        assert_eq!(s.reason.place, None);
        assert_eq!(fit.others.len(), 1);
        assert_eq!(fit.others[0].fixture_type, "Esprite");
        assert_eq!(fit.others[0].fixtures, vec!["c".to_string()]);
    }

    #[test]
    fn a_placed_venue_clusters_by_height_and_depth_bands() {
        // y spans 0..9, so thirds split at 3 and 6.
        let fixtures = vec![
            fixture("up1", "Viper", Some([0.0, 9.0, 6.0]), MOVER),
            fixture("up2", "Viper", Some([1.0, 8.0, 6.0]), MOVER),
            fixture("up3", "Viper", Some([2.0, 7.0, 5.0]), MOVER),
            fixture("deck", "Viper", Some([0.0, 0.0, 0.0]), MOVER),
            fixture("low", "Viper", Some([0.0, 4.0, 2.0]), MOVER),
        ];
        let fit = suggest(&needs(&["m"], &[]), &wants(&[Want::Move]), &fixtures);
        let s = fit.suggestion.unwrap();
        assert_eq!(s.fixtures.len(), 3);
        assert_eq!(s.reason.count, 3);
        assert_eq!(s.reason.height, Some(Height::Truss));
        assert_eq!(s.reason.depth, Some(Depth::Upstage));
        assert_eq!(s.reason.place.as_deref(), Some("upstage truss"));
        let places: Vec<_> = fit.others.iter().map(|c| c.place.clone()).collect();
        assert_eq!(
            places,
            vec![
                Some("downstage deck".to_string()),
                Some("midstage low rig".to_string())
            ]
        );
    }

    #[test]
    fn height_band_edges() {
        assert_eq!(Height::of(0.49), Height::Deck);
        assert_eq!(Height::of(0.5), Height::Low);
        assert_eq!(Height::of(2.49), Height::Low);
        assert_eq!(Height::of(2.5), Height::Truss);
    }

    #[test]
    fn ties_break_by_type_then_place_and_are_stable() {
        let fixtures = vec![
            fixture("z1", "Zed", None, MOVER),
            fixture("a1", "Alpha", None, MOVER),
        ];
        let fit = suggest(&needs(&["m"], &[]), &wants(&[Want::Move]), &fixtures);
        assert_eq!(fit.suggestion.unwrap().reason.fixture_type, "Alpha");
        assert_eq!(fit.others[0].fixture_type, "Zed");
        let again = suggest(&needs(&["m"], &[]), &wants(&[Want::Move]), &fixtures);
        assert_eq!(
            again.suggestion.unwrap().fixtures,
            vec!["a1".to_string()],
            "same input, same suggestion"
        );
    }

    #[test]
    fn a_flat_venue_has_no_depth_band() {
        let fixtures = vec![
            fixture("a", "Viper", Some([0.0, 3.0, 6.0]), MOVER),
            fixture("b", "Viper", Some([1.0, 3.0, 6.0]), MOVER),
        ];
        let s = suggest(&needs(&["m"], &[]), &wants(&[Want::Move]), &fixtures)
            .suggestion
            .unwrap();
        assert_eq!(s.reason.depth, None);
        assert_eq!(s.reason.place.as_deref(), Some("truss"));
        assert_eq!(s.fixtures.len(), 2);
    }

    #[test]
    fn no_fitting_cluster_names_the_want_nothing_meets() {
        let fixtures = vec![fixture("w", "Par", None, WASH)];
        let fit = suggest(
            &needs(&["movers"], &[]),
            &wants(&[Want::Color, Want::Move]),
            &fixtures,
        );
        assert!(fit.suggestion.is_none());
        assert_eq!(fit.unmet, vec![Want::Move]);
        assert!(!fit.unmet_together);
    }

    #[test]
    fn wants_met_only_separately_are_reported_together() {
        let fixtures = vec![
            fixture("mono", "Spot", None, &[FixtureCapabilities::PANNING]),
            fixture("par", "Par", None, WASH),
        ];
        let fit = suggest(
            &needs(&["m"], &[]),
            &wants(&[Want::Move, Want::Color]),
            &fixtures,
        );
        assert!(fit.suggestion.is_none());
        assert_eq!(fit.unmet, vec![Want::Move, Want::Color]);
        assert!(fit.unmet_together);
    }

    #[test]
    fn a_group_with_no_tag_constraints_has_nothing_to_suggest() {
        let fixtures = vec![fixture("a", "Par", None, WASH)];
        let fit = suggest(&Needs::default(), &wants(&[Want::Color]), &fixtures);
        assert_eq!(fit, Fit::default());
    }

    #[test]
    fn cells_want_needs_a_pixel_fixture() {
        let mut bar = fixture("bar", "Bar", None, WASH);
        bar.tally.cells = 1;
        let fixtures = vec![bar, fixture("par", "Par", None, WASH)];
        let s = suggest(
            &needs(&["bars"], &[]),
            &wants(&[Want::Cells, Want::Color]),
            &fixtures,
        )
        .suggestion
        .unwrap();
        assert_eq!(s.fixtures, vec!["bar".to_string()]);
    }

    fn named(channels: &[&str]) -> FitFixture {
        let map = channels
            .iter()
            .enumerate()
            .map(|(i, n)| (n.to_string(), i as u16 + 1))
            .collect();
        let info = FixtureInfo::new("f".into(), 1, 1, "T".into(), map, None);
        FitFixture::from_info(&info, &[])
    }

    /// The PB15's modes as the web UI's mocks hold them
    /// (`e2e/mock-server/index.ts`, `lighting-capture.spec.ts`,
    /// `lighting-venue-mode.spec.ts`): pinned here, so a mock says what the
    /// player says. RGB alone is dimmed and strobed through its colour.
    #[test]
    fn the_mocked_pb15_modes_are_what_the_player_says() {
        use Capability::*;
        for (channels, capabilities, wants) in [
            (
                &["red", "green", "blue"][..],
                vec![Color, Strobe],
                vec![Want::Color, Want::Dimmer, Want::Strobe],
            ),
            (
                &["red", "green", "blue", "strobe"][..],
                vec![Color, Strobe],
                vec![Want::Color, Want::Dimmer, Want::Strobe],
            ),
            (
                &["red", "green", "blue", "white", "strobe"][..],
                vec![Color, Strobe, White],
                vec![Want::Color, Want::Dimmer, Want::Strobe],
            ),
            (
                &["dimmer", "red", "green", "blue", "amber", "white", "strobe"][..],
                vec![Color, Strobe, Dimmer, White],
                vec![Want::Color, Want::Dimmer, Want::Strobe],
            ),
        ] {
            let fixture = named(channels);
            assert_eq!(fixture.capability_names(), capabilities, "{channels:?}");
            assert_eq!(fixture.wants(), wants, "{channels:?}");
        }
    }

    #[test]
    fn capability_names_carry_what_else_the_fixture_has() {
        use Capability::*;
        assert_eq!(
            named(&["red", "green", "blue", "white", "dimmer", "zoom"]).capability_names(),
            vec![Color, Strobe, Dimmer, White, Zoom]
        );
        assert_eq!(named(&["pan", "tilt"]).capability_names(), vec![PanTilt]);
    }

    #[test]
    fn a_wheel_is_colour_only_when_nothing_mixes() {
        use Capability::*;
        assert_eq!(
            named(&["color1", "dimmer"]).capability_names(),
            vec![Strobe, Dimmer, ColorWheel]
        );
        // A mixing fixture with a wheel is a colour fixture: the wheel is extra.
        assert!(!named(&["red", "green", "blue", "color1"]).color_wheel);
        assert!(!named(&["color"]).color_wheel);
    }
}
