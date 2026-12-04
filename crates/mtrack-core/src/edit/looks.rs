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
//! A song's sections lit by looks: a few named ways of lighting a section
//! (Glow, Steady, Pulse, Lift, Sweep, Full, Strobe, Fade out), each a recipe
//! of ordinary effects over the parts of a rig ([`LookRig`]), in the song's
//! colours (its palette's `primary` and `accent`) or one of the section's
//! own, timed in bars and beats so it follows the song's tempo.
//!
//! A look is nothing but its cue. [`apply_look`] answers the light show
//! operations ([`LightShowOp`]) that write it, one cue at the section's
//! start, which apply and take back as any other; [`recognise`] reads which
//! look each section has from the cues themselves, so a show written by
//! hand that happens to be a look reads as one, and a look edited by hand
//! reads as hand-made. A section whose cues are no look is hand-made, and
//! no look rewrites it: [`apply_look`] refuses it. [`first_pass`] lights
//! every unlit section of a song at once, from what each is.

use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::config::Section;
use crate::config::lighting::{GroupConstraint, LogicalGroup};
use crate::lighting::parser::document::{
    Cue, CueEffect, Document, DurationUnit, EffectKind, EffectParams, LightShow, Param, Remarks,
    Timestamp, TimestampKind,
};
use crate::lighting::parser::palette_edit::{PaletteEdit, written_color};
use crate::lighting::parser::utils::parse_color_string;
use crate::lighting::parser::writer::length_text;
use crate::project::changes::{section_at, section_ref};
use crate::tempo::TempoMap;

use super::light_show::{LightShowOp, Timeline, apply_all};

/// A way of lighting a section.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Look {
    Glow,
    Steady,
    Pulse,
    Lift,
    Sweep,
    Full,
    Strobe,
    FadeOut,
}

impl Look {
    /// Every look, from the quietest.
    pub const ALL: [Look; 8] = [
        Look::Glow,
        Look::Steady,
        Look::Pulse,
        Look::Lift,
        Look::Sweep,
        Look::Full,
        Look::Strobe,
        Look::FadeOut,
    ];

    /// Its name, as a person reads it.
    pub fn name(self) -> &'static str {
        match self {
            Look::Glow => "Glow",
            Look::Steady => "Steady",
            Look::Pulse => "Pulse",
            Look::Lift => "Lift",
            Look::Sweep => "Sweep",
            Look::Full => "Full",
            Look::Strobe => "Strobe",
            Look::FadeOut => "Fade out",
        }
    }

    /// What it does, in a line.
    pub fn meaning(self) -> &'static str {
        match self {
            Look::Glow => "Low and still, in the section's colour: for the quiet parts.",
            Look::Steady => "Lit and still, in the section's colour.",
            Look::Pulse => "The front lights breathe on every beat.",
            Look::Lift => "Everything builds from low to full across the section.",
            Look::Sweep => "The two colours move across the lights, in time.",
            Look::Full => "Everything up, in both colours.",
            Look::Strobe => "Everything up, flashing in time at the rate chosen.",
            Look::FadeOut => "Fades to dark across the section.",
        }
    }
}

/// How often a [`Look::Strobe`] flashes, in beats, so it keeps time with
/// the song.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum StrobeRate {
    EveryTwoBeats,
    Beat,
    HalfBeat,
    QuarterBeat,
}

impl StrobeRate {
    pub const ALL: [StrobeRate; 4] = [
        StrobeRate::EveryTwoBeats,
        StrobeRate::Beat,
        StrobeRate::HalfBeat,
        StrobeRate::QuarterBeat,
    ];

    /// Flashes a beat.
    pub fn per_beat(self) -> f64 {
        match self {
            StrobeRate::EveryTwoBeats => 0.5,
            StrobeRate::Beat => 1.0,
            StrobeRate::HalfBeat => 2.0,
            StrobeRate::QuarterBeat => 4.0,
        }
    }

    /// Flashes a second at `bpm`: what the strobe lint holds against
    /// [`crate::lighting::lint::MAX_SAFE_FLASH_RATE`].
    pub fn hz(self, bpm: f64) -> f64 {
        bpm / 60.0 * self.per_beat()
    }

    /// As a strobe's `frequency:` writes it: the beats between flashes.
    fn written(self) -> String {
        length_text(1.0 / self.per_beat(), DurationUnit::Beats)
    }
}

/// The palette slot a song's main colour is.
pub const MAIN_SLOT: &str = "primary";
/// The palette slot a song's second colour is.
pub const SECOND_SLOT: &str = "accent";
/// The colour a file given its main slot by a look starts with.
const MAIN_DEFAULT: &str = "#2060FF";
/// The colour a file given its second slot by a look starts with.
const SECOND_DEFAULT: &str = "#FF8A20";

/// The colour a section is lit in: one of the song's, which its palette
/// sets and a song or a setlist can recolour, or one of its own.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Colour {
    /// The palette's `primary`.
    Main,
    /// The palette's `accent`.
    Second,
    /// A colour as an effect's `color:` takes one (`#FF2010`, `red`,
    /// `rgb(255, 32, 16)`), for this section only.
    Own(String),
}

impl Colour {
    /// The colour a look lights the rest of the rig in, beside this one.
    fn other(&self) -> Colour {
        match self {
            Colour::Second => Colour::Main,
            Colour::Main | Colour::Own(_) => Colour::Second,
        }
    }

    /// The palette slot it is, with the colour a file given it starts with.
    fn slot(&self) -> Option<(&'static str, &'static str)> {
        match self {
            Colour::Main => Some((MAIN_SLOT, MAIN_DEFAULT)),
            Colour::Second => Some((SECOND_SLOT, SECOND_DEFAULT)),
            Colour::Own(_) => None,
        }
    }

    /// As a `color:` writes it.
    fn written(&self) -> Result<String, LookError> {
        match self {
            Colour::Main => Ok(format!("palette.{MAIN_SLOT}")),
            Colour::Second => Ok(format!("palette.{SECOND_SLOT}")),
            Colour::Own(colour) => {
                written_color(colour).ok_or_else(|| LookError::BadColour(colour.clone()))
            }
        }
    }

    /// The colour a `color:` as written is, when it is one a look writes.
    fn read(written: &str) -> Option<Colour> {
        let written = written.trim();
        match written.strip_prefix("palette.") {
            Some(MAIN_SLOT) => Some(Colour::Main),
            Some(SECOND_SLOT) => Some(Colour::Second),
            Some(_) => None,
            None => parse_color_string(written)
                .map(|_| Colour::Own(written.trim_matches('"').to_string())),
        }
    }
}

/// How a section is lit: a look, its colour, and for a strobe how fast.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Lit {
    pub look: Look,
    pub colour: Colour,
    /// A strobe's rate; a strobe given none flashes once a beat. Any other
    /// look has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strobe: Option<StrobeRate>,
}

impl Lit {
    /// As it is written and read back: a strobe's rate said, and no other
    /// look's.
    fn settled(&self) -> Lit {
        Lit {
            strobe: (self.look == Look::Strobe).then(|| self.strobe.unwrap_or(StrobeRate::Beat)),
            ..self.clone()
        }
    }
}

/// The parts of a rig a look lights, each by the groups a show targets:
/// the lights that carry the section's colour (`front`), those behind in
/// the other colour (`back`), moving lights, and strobes. A look needs a
/// `front`; the others it does without.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct LookRig {
    pub front: Vec<String>,
    #[serde(default)]
    pub back: Vec<String>,
    #[serde(default)]
    pub movers: Vec<String>,
    #[serde(default)]
    pub strobes: Vec<String>,
}

/// The words a group's name or tags say it is a part of a rig by.
const STROBE_WORDS: &[&str] = &["strobe", "strobes"];
const MOVER_WORDS: &[&str] = &[
    "mover",
    "movers",
    "moving",
    "moving_head",
    "spot",
    "spots",
    "beam",
    "beams",
    "head",
    "heads",
];
const BACK_WORDS: &[&str] = &["back", "rear", "backlight"];
const FRONT_WORDS: &[&str] = &["front", "wash", "washes", "par", "pars", "key"];
const ALL_WORDS: &[&str] = &["all", "everything", "everyone"];

/// What part of a rig a group is, by the words of its name and its tags.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Strobes,
    Movers,
    Back,
    Front,
}

impl LookRig {
    /// The parts of the rig `groups` (a profile's logical groups, by the
    /// name a show targets) make, by the words of each group's name and of
    /// the tags it asks for: `strobe`; a moving head, spot or beam; `back`;
    /// a front light or a wash. A group that takes several kinds of light
    /// (`all_lights`, or one whose `AnyOf` names several) lights the front
    /// when no group does, as the back does when there is neither, and any
    /// group at all when there is none of those.
    pub fn from_groups(groups: &HashMap<String, LogicalGroup>) -> LookRig {
        let mut names: Vec<&String> = groups.keys().collect();
        names.sort();
        let mut rig = LookRig::default();
        let (mut all, mut other) = (Vec::new(), Vec::new());
        for name in names {
            let group = &groups[name];
            let words = |text: &str| -> Vec<String> {
                let text = text.to_lowercase();
                text.split(|c: char| !c.is_ascii_alphanumeric())
                    .filter(|w| !w.is_empty())
                    .map(str::to_string)
                    .chain(std::iter::once(text.clone()))
                    .collect()
            };
            let part_of = |words: &[String]| -> BTreeSet<Part> {
                let has = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
                [
                    (Part::Strobes, STROBE_WORDS),
                    (Part::Movers, MOVER_WORDS),
                    (Part::Back, BACK_WORDS),
                    (Part::Front, FRONT_WORDS),
                ]
                .into_iter()
                .filter(|(_, list)| has(list))
                .map(|(part, _)| part)
                .collect()
            };
            let mut named = words(name);
            let mut any_of = BTreeSet::new();
            for constraint in group.constraints() {
                match constraint {
                    GroupConstraint::AllOf(tags) => {
                        named.extend(tags.iter().flat_map(|t| words(t)));
                    }
                    GroupConstraint::AnyOf(tags) => {
                        for tag in tags {
                            any_of.extend(part_of(&words(tag)));
                        }
                    }
                    _ => {}
                }
            }
            let parts = part_of(&named);
            let catch_all =
                named.iter().any(|w| ALL_WORDS.contains(&w.as_str())) || any_of.len() > 1;
            let part = if catch_all {
                None
            } else {
                parts.iter().next().or(any_of.iter().next()).copied()
            };
            let into = match part {
                Some(Part::Strobes) => &mut rig.strobes,
                Some(Part::Movers) => &mut rig.movers,
                Some(Part::Back) => &mut rig.back,
                Some(Part::Front) => &mut rig.front,
                None if catch_all => &mut all,
                None => &mut other,
            };
            into.push(name.clone());
        }
        if rig.front.is_empty() {
            rig.front = if !all.is_empty() {
                all
            } else if !rig.back.is_empty() {
                std::mem::take(&mut rig.back)
            } else {
                other
            };
        }
        rig
    }
}

/// How a section is lit now.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Lighting {
    /// No cue starts in it.
    Unlit,
    /// One cue at its start, which is a look.
    Look(Lit),
    /// Cues that are no look: made by hand, and left as they are.
    HandMade,
}

/// A section's lighting, and the cues of the show that start in it, by
/// their places among the show's cues.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SectionLights {
    pub lighting: Lighting,
    pub cues: Vec<usize>,
}

/// Why a look could not be read or written.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum LookError {
    #[error("the file has no show {0}")]
    NoShow(usize),
    #[error("the song has no section {0}")]
    NoSection(usize),
    #[error("{0} has no length")]
    EmptySection(String),
    #[error("{section} is made by hand ({cues} cues): a look leaves it as it is")]
    HandMade { section: String, cues: usize },
    #[error("{0} has no look to recolour")]
    NotLit(String),
    #[error("the rig has no group to light a section with")]
    NoFront,
    #[error("{0} starts or ends inside a bar, which needs the song's tempo to measure")]
    NeedsTempo(String),
    #[error(
        "the show has no tempo to count bars by: give the song a tempo, or a click to read one from"
    )]
    NoTempo,
    #[error("{0} starts before the bars the show's offsets number from")]
    BeforeOffset(String),
    #[error("{0:?} is not a colour mtrack reads")]
    BadColour(String),
    #[error("an operation was refused: {0}")]
    Refused(String),
}

/// A position in bars and beats: a measure, and a beat within it.
type Bar = (u32, f64);

fn before(a: Bar, b: Bar) -> bool {
    a.0 < b.0 || (a.0 == b.0 && a.1 < b.1)
}

fn bounds(section: &Section) -> (Bar, Bar) {
    let measure = |m: usize| u32::try_from(m).unwrap_or(u32::MAX);
    (
        (
            measure(section.start_measure),
            section.start_beat.unwrap_or(1.0),
        ),
        (
            measure(section.end_measure),
            section.end_beat.unwrap_or(1.0),
        ),
    )
}

/// What a section is called in a message: `Chorus 2`.
fn label(sections: &[Section], at: usize) -> String {
    section_ref(sections, at).to_string()
}

/// Where each of a show's cues plays, in bars and beats, and the measure
/// offset in force after each: a cue at `@M/B` plays at `M` plus the
/// offsets of the cues before it, as the player numbers it; a cue in
/// seconds where `tempo` puts it, and nowhere without one.
fn placed(cues: &[Cue], tempo: Option<&TempoMap>) -> (Vec<Option<Bar>>, Vec<u32>) {
    let mut offset = 0u32;
    let mut at = Vec::with_capacity(cues.len());
    let mut after = Vec::with_capacity(cues.len());
    for cue in cues {
        let ts = &cue.timestamp;
        at.push(match ts.kind {
            TimestampKind::MeasureBeat => Some((
                ts.measure.unwrap_or(1).saturating_add(offset),
                ts.beat.unwrap_or(1.0),
            )),
            TimestampKind::Absolute => tempo.zip(ts.ms).map(|(map, ms)| {
                map.time_to_measure_beat(std::time::Duration::from_secs_f64(ms.max(0.0) / 1000.0))
            }),
        });
        if cue.reset_measures == Some(true) {
            offset = 0;
        }
        offset = offset.saturating_add(cue.offset_measures.unwrap_or(0));
        after.push(offset);
    }
    (at, after)
}

/// Which look each of the song's `sections` has in the show at place
/// `show` of `document`, read from its cues: in the order of `sections`.
/// `tempo` is the map the file plays to (its own `tempo` block's, else the
/// song's), which places a cue written in seconds; without one such a cue
/// is counted in every section, so none reads as a look or as unlit while
/// it could be there.
pub fn recognise(
    document: &Document,
    show: usize,
    sections: &[Section],
    tempo: Option<&TempoMap>,
) -> Result<Vec<SectionLights>, LookError> {
    let cues = &document
        .shows
        .get(show)
        .ok_or(LookError::NoShow(show))?
        .cues;
    let (at, _) = placed(cues, tempo);
    let within: Vec<Option<Option<usize>>> = at
        .iter()
        .map(|p| p.map(|p| section_at(sections, p)))
        .collect();
    Ok(sections
        .iter()
        .enumerate()
        .map(|(i, section)| {
            let (start, _) = bounds(section);
            let inside: Vec<usize> = (0..cues.len())
                .filter(|&c| within[c].is_none_or(|s| s == Some(i)))
                .collect();
            let lighting = match inside.as_slice() {
                [] => Lighting::Unlit,
                [one]
                    if at[*one] == Some(start)
                        && cues[*one].timestamp.kind == TimestampKind::MeasureBeat =>
                {
                    read_look(&cues[*one]).map_or(Lighting::HandMade, Lighting::Look)
                }
                _ => Lighting::HandMade,
            };
            SectionLights {
                lighting,
                cues: inside,
            }
        })
        .collect())
}

/// The operations that light the section at place `section` of the song's
/// `sections` as `lit`, on `rig`, in the show at place `show` of
/// `document`: one cue at the section's start, its effects lasting the
/// section, with the palette slots its colours name added to the file
/// when it has none, each at a colour to start from (but not to a file
/// with `include`s, which may declare them). An unlit section gets the
/// cue; a section with a look has it rewritten, its comments kept; one
/// already lit so gets nothing. A hand-made section is refused.
/// `tempo` as for [`recognise`]; a section that starts or ends inside a
/// bar needs it to be measured. Refused with no tempo at all, given or the
/// file's own, as a file of bars with none does not load.
pub fn apply_look(
    document: &Document,
    show: usize,
    sections: &[Section],
    section: usize,
    lit: &Lit,
    rig: &LookRig,
    tempo: Option<&TempoMap>,
) -> Result<Vec<LightShowOp>, LookError> {
    let target = sections.get(section).ok_or(LookError::NoSection(section))?;
    // A look is written in bars, which the parser resolves at load against
    // the file's own tempo, else the song's: with neither, the player would
    // refuse the file, and the song with it.
    if tempo.is_none()
        && document.tempo.is_none()
        && document.includes.as_ref().is_none_or(Vec::is_empty)
    {
        return Err(LookError::NoTempo);
    }
    let name = label(sections, section);
    let lights = recognise(document, show, sections, tempo)?;
    let now = &lights[section];
    if now.lighting == Lighting::HandMade {
        return Err(LookError::HandMade {
            section: name,
            cues: now.cues.len(),
        });
    }
    let lit = lit.settled();
    let effects = recipe(&lit, rig, &length(target, &name, tempo)?)?;

    let mut ops = palette_ops(document, &lit);
    let on = Timeline::Show(show);
    let cues = &document.shows[show].cues;
    if let Lighting::Look(_) = now.lighting {
        let at = now.cues[0];
        let was = &cues[at];
        if was.effects.iter().map(bare).eq(effects.iter().map(bare)) {
            return Ok(ops);
        }
        let mut cue = was.clone();
        cue.effects = effects;
        cue.lines = None;
        ops.push(LightShowOp::RemoveCue { on, cue: at });
        ops.push(LightShowOp::InsertCue { on, at, cue });
    } else {
        let (start, _) = bounds(target);
        let (placed, offsets) = placed(cues, tempo);
        let at = placed
            .iter()
            .position(|p| p.is_some_and(|p| before(start, p)))
            .unwrap_or(cues.len());
        let offset = at.checked_sub(1).map_or(0, |i| offsets[i]);
        let measure = start
            .0
            .checked_sub(offset)
            .filter(|m| *m >= 1)
            .ok_or_else(|| LookError::BeforeOffset(name.clone()))?;
        let mut cue = Cue::at(Timestamp {
            kind: TimestampKind::MeasureBeat,
            text: None,
            ms: None,
            measure: Some(measure),
            beat: Some(start.1),
        });
        cue.effects = effects;
        ops.push(LightShowOp::InsertCue { on, at, cue });
    }
    Ok(ops)
}

/// The operations that light the section at place `section` in `colour`,
/// in the look it has: [`apply_look`] with the colour changed. Refused for
/// a section with no look, unlit or hand-made.
pub fn set_colour(
    document: &Document,
    show: usize,
    sections: &[Section],
    section: usize,
    colour: Colour,
    rig: &LookRig,
    tempo: Option<&TempoMap>,
) -> Result<Vec<LightShowOp>, LookError> {
    let lights = recognise(document, show, sections, tempo)?;
    let now = lights.get(section).ok_or(LookError::NoSection(section))?;
    match &now.lighting {
        Lighting::Look(lit) => apply_look(
            document,
            show,
            sections,
            section,
            &Lit {
                colour,
                ..lit.clone()
            },
            rig,
            tempo,
        ),
        Lighting::Unlit => Err(LookError::NotLit(label(sections, section))),
        Lighting::HandMade => Err(LookError::HandMade {
            section: label(sections, section),
            cues: now.cues.len(),
        }),
    }
}

/// How long the section lasts, as an effect's `duration:` writes it: in
/// bars when it starts and ends on a bar line, else in beats.
fn length(section: &Section, name: &str, tempo: Option<&TempoMap>) -> Result<String, LookError> {
    let (start, end) = bounds(section);
    let empty = || LookError::EmptySection(name.to_string());
    if start.1 == 1.0 && end.1 == 1.0 {
        let bars = end
            .0
            .checked_sub(start.0)
            .filter(|n| *n > 0)
            .ok_or_else(empty)?;
        return Ok(length_text(f64::from(bars), DurationUnit::Measures));
    }
    let map = tempo.ok_or_else(|| LookError::NeedsTempo(name.to_string()))?;
    let time = |(m, b): Bar| map.measure_to_time_with_offset(m, b, 0, 0.0);
    let (Some(from), Some(to)) = (time(start), time(end)) else {
        return Err(empty());
    };
    let beats = map.beats_between(from, to);
    if beats <= 0.0 {
        return Err(empty());
    }
    Ok(length_text(beats, DurationUnit::Beats))
}

/// The palette slots `lit` names that the file does not have, added. None
/// in a file with `include`s: an included file may declare the slot, and
/// one added here would take its colour over the shared one; when none
/// does, the file does not load, which [`super::light_show::checked`] says.
fn palette_ops(document: &Document, lit: &Lit) -> Vec<LightShowOp> {
    if document.includes.as_ref().is_some_and(|i| !i.is_empty()) {
        return Vec::new();
    }
    let has = |slot: &str| {
        document
            .palette
            .as_ref()
            .is_some_and(|p| p.slots.iter().any(|s| s.name == slot))
    };
    [lit.colour.slot(), lit.colour.other().slot()]
        .into_iter()
        .flatten()
        .filter(|(slot, _)| !has(slot))
        .map(|(slot, value)| LightShowOp::EditPalette {
            edit: PaletteEdit::Add {
                name: slot.to_string(),
                value: value.to_string(),
            },
        })
        .collect()
}

/// An effect line of a look: `kind` on `groups`, with `params` and lasting
/// `length`.
fn line(groups: &[String], kind: EffectKind, params: &[(&str, &str)], length: &str) -> CueEffect {
    let param = |name: &str, value: &str| Param {
        name: name.to_string(),
        value: value.to_string(),
        is_ref: None,
        remarks: Remarks::default(),
    };
    CueEffect {
        groups: groups.to_vec(),
        group_remarks: None,
        effect: EffectParams {
            kind,
            params: params
                .iter()
                .map(|(n, v)| param(n, v))
                .chain(std::iter::once(param("duration", length)))
                .collect(),
            no_comma: None,
        },
        comments_before: None,
        comment: None,
        comments_after: None,
    }
}

/// `a`'s groups and then those of `b` it does not have.
fn together(a: &[String], b: &[String]) -> Vec<String> {
    let mut all = a.to_vec();
    all.extend(b.iter().filter(|g| !a.contains(g)).cloned());
    all
}

/// The effect lines `lit` is on `rig`, each lasting `length`: the lines of
/// a part the rig lacks left out. Everything runs on the bottom layer; what
/// shapes a colour (a pulse, a ramp, a strobe) multiplies it, so no line
/// overrides another and no layer need be named.
fn recipe(lit: &Lit, rig: &LookRig, length: &str) -> Result<Vec<CueEffect>, LookError> {
    if rig.front.is_empty() {
        return Err(LookError::NoFront);
    }
    let c = lit.colour.written()?;
    let o = lit.colour.other().written()?;
    let (front, back, movers, strobes) = (&rig.front, &rig.back, &rig.movers, &rig.strobes);
    let lit_by = |groups: &[String], colour: &str, level: &str| {
        line(
            groups,
            EffectKind::Static,
            &[("color", colour), ("dimmer", level)],
            length,
        )
    };
    let ramp = |from: &str, to: &str| {
        line(
            &together(front, back),
            EffectKind::Dimmer,
            &[
                ("start_level", from),
                ("end_level", to),
                ("blend_mode", "multiply"),
            ],
            length,
        )
    };
    let lines = match lit.look {
        Look::Glow => vec![lit_by(front, &c, "40%"), lit_by(back, &o, "25%")],
        Look::Steady => vec![lit_by(front, &c, "80%"), lit_by(back, &o, "50%")],
        Look::Pulse => vec![
            lit_by(front, &c, "100%"),
            line(
                front,
                EffectKind::Pulse,
                &[
                    ("base_level", "30%"),
                    ("pulse_amplitude", "70%"),
                    ("frequency", "1beat"),
                    ("blend_mode", "multiply"),
                ],
                length,
            ),
            lit_by(back, &o, "40%"),
        ],
        Look::Lift => vec![
            lit_by(front, &c, "100%"),
            lit_by(back, &o, "70%"),
            ramp("20%", "100%"),
        ],
        Look::Sweep => {
            let cycle = |groups: &[String], first: &str, then: &str, speed: &str| {
                line(
                    groups,
                    EffectKind::Cycle,
                    &[
                        ("color", first),
                        ("color", then),
                        ("speed", speed),
                        ("transition", "fade"),
                        ("spread", "180deg"),
                    ],
                    length,
                )
            };
            vec![
                cycle(front, &c, &o, "1measure"),
                lit_by(back, &o, "40%"),
                cycle(movers, &o, &c, "2measures"),
            ]
        }
        Look::Full => vec![
            lit_by(front, &c, "100%"),
            lit_by(back, &o, "90%"),
            lit_by(movers, &o, "90%"),
        ],
        Look::Strobe => {
            let rate = lit.strobe.unwrap_or(StrobeRate::Beat).written();
            vec![
                lit_by(front, &c, "100%"),
                lit_by(back, &o, "70%"),
                line(strobes, EffectKind::Static, &[("dimmer", "100%")], length),
                line(
                    &together(front, strobes),
                    EffectKind::Strobe,
                    &[("frequency", &rate), ("blend_mode", "multiply")],
                    length,
                ),
            ]
        }
        Look::FadeOut => vec![
            lit_by(front, &c, "80%"),
            lit_by(back, &o, "40%"),
            ramp("100%", "0%"),
        ],
    };
    Ok(lines.into_iter().filter(|l| !l.groups.is_empty()).collect())
}

/// How lively a section is by its tempo, which the first pass lights it by.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Feel {
    Calm,
    Steady,
    Driving,
}

impl Feel {
    /// The feel of a tempo: calm under 90 beats a minute, driving over 130.
    pub fn of(bpm: f64) -> Feel {
        if bpm < 90.0 {
            Feel::Calm
        } else if bpm > 130.0 {
            Feel::Driving
        } else {
            Feel::Steady
        }
    }
}

/// What a section's name says it is, by the words songs name sections with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Role {
    Intro,
    Verse,
    Build,
    Chorus,
    Bridge,
    Solo,
    Breakdown,
    Outro,
}

/// Each role and the words of a section's name that say it, in the order
/// they are tried: a "pre-chorus" builds before it is a chorus.
const ROLES: &[(Role, &[&str])] = &[
    (
        Role::Build,
        &[
            "pre",
            "prechorus",
            "build",
            "buildup",
            "climb",
            "lift",
            "rise",
        ],
    ),
    (Role::Breakdown, &["breakdown", "break"]),
    (Role::Intro, &["intro", "opening"]),
    (Role::Verse, &["verse"]),
    (Role::Chorus, &["chorus", "refrain", "hook", "drop"]),
    (Role::Bridge, &["bridge", "middle"]),
    (Role::Solo, &["solo", "instrumental", "interlude"]),
    (Role::Outro, &["outro", "ending", "end", "coda", "tag"]),
];

fn role(name: &str) -> Option<Role> {
    let name = name.to_lowercase();
    let words: Vec<&str> = name
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| !w.is_empty())
        .collect();
    ROLES
        .iter()
        .find(|(_, said)| words.iter().any(|w| said.contains(w)))
        .map(|(role, _)| *role)
}

/// The look the first pass gives a section that is the `role` its name
/// says (none: a name it does not know), at `feel`, of `energy` (0 to 1,
/// against the song's loudest section, when known), and whether it is the
/// song's last. Never a strobe; a fade to dark only at the end.
fn suggested(role: Option<Role>, feel: Feel, energy: Option<f64>, last: bool) -> (Look, Colour) {
    let look = match role {
        Some(Role::Intro | Role::Breakdown) => Look::Glow,
        Some(Role::Verse) => match feel {
            Feel::Calm => Look::Glow,
            Feel::Steady => Look::Steady,
            Feel::Driving => Look::Pulse,
        },
        Some(Role::Build) => Look::Lift,
        Some(Role::Chorus) => match feel {
            Feel::Calm => Look::Steady,
            Feel::Steady | Feel::Driving => Look::Full,
        },
        Some(Role::Bridge | Role::Solo) => Look::Sweep,
        Some(Role::Outro) if last => Look::FadeOut,
        Some(Role::Outro) => Look::Glow,
        None => match energy {
            Some(e) if e >= 0.75 => Look::Full,
            Some(e) if e < 0.4 => Look::Glow,
            _ => Look::Steady,
        },
    };
    let colour = match role {
        Some(Role::Bridge | Role::Solo) => Colour::Second,
        _ => Colour::Main,
    };
    (look, colour)
}

/// A first pass at a song's lights: the operations, as one change, and
/// the look each section was given (none: one left as it was).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FirstPass {
    pub ops: Vec<LightShowOp>,
    pub looks: Vec<Option<Lit>>,
}

/// The name a show the first pass adds to a file with none is given.
const FIRST_SHOW: &str = "Main";

/// An operation a look made refused by the document it was made for.
fn refused((_, error): (usize, super::light_show::OpError)) -> LookError {
    LookError::Refused(error.to_string())
}

/// A first pass at lighting the song's `sections` in the show at place
/// `show` of `document` (show 0 of a file with none is added), on `rig`: a look
/// for each unlit section, from what its name says it is, how lively the
/// song is there by `tempo` (steady without one), and how loud it is against the rest
/// (`energy`, one a section, from [`section_energy`], when known). Safe by
/// default: never a strobe, never dark before the end (a fade out only for
/// a last section named as an ending), in the song's colours. A section
/// with a look or made by hand is left as it is; one with no length is
/// skipped; with nothing to light, there are no operations. The
/// operations are one change: applied with
/// [`super::light_show::apply_all`], undone with what it answers.
pub fn first_pass(
    document: &Document,
    show: usize,
    sections: &[Section],
    rig: &LookRig,
    tempo: Option<&TempoMap>,
    energy: Option<&[f64]>,
) -> Result<FirstPass, LookError> {
    let mut doc = document.clone();
    let mut ops = Vec::new();
    if doc.shows.is_empty() && show == 0 {
        let op = LightShowOp::InsertShow {
            at: 0,
            show: LightShow::named(FIRST_SHOW),
            item: None,
        };
        apply_all(&mut doc, std::slice::from_ref(&op)).map_err(refused)?;
        ops.push(op);
    }
    let lights = recognise(&doc, show, sections, tempo)?;
    let mut looks = vec![None; sections.len()];
    for (i, section) in sections.iter().enumerate() {
        if lights[i].lighting != Lighting::Unlit {
            continue;
        }
        let (start, _) = bounds(section);
        let bpm = tempo
            .and_then(|map| {
                map.measure_to_time_with_offset(start.0, start.1, 0, 0.0)
                    .map(|t| map.bpm_at_time(t, 0.0))
            })
            .unwrap_or(crate::tempo::DEFAULT_BPM);
        let (look, colour) = suggested(
            role(&section.name),
            Feel::of(bpm),
            energy.and_then(|e| e.get(i).copied()),
            i + 1 == sections.len(),
        );
        let lit = Lit {
            look,
            colour,
            strobe: None,
        };
        let these = match apply_look(&doc, show, sections, i, &lit, rig, tempo) {
            Err(LookError::EmptySection(_)) => continue,
            other => other?,
        };
        apply_all(&mut doc, &these).map_err(refused)?;
        ops.extend(these);
        looks[i] = Some(lit);
    }
    if looks.iter().all(Option::is_none) {
        // Nothing lit: not even the show it would have gone in.
        ops.clear();
    }
    Ok(FirstPass { ops, looks })
}

/// How loud each of `sections` is against the song's loudest, 0 to 1: the
/// mean, over the section, of the tracks' waveform peaks summed
/// ([`crate::audio::peaks`], each track's peaks spread evenly over
/// `length`, the song's), the sections placed by `tempo`. What
/// [`first_pass`] takes as `energy`. A section that cannot be placed, or
/// covers no peak, is 0.
pub fn section_energy(
    peaks: &[Vec<f32>],
    length: std::time::Duration,
    sections: &[Section],
    tempo: &TempoMap,
) -> Vec<f64> {
    let secs = length.as_secs_f64();
    let loudness = |from: f64, to: f64| -> f64 {
        let (mut sum, mut n) = (0.0, 0usize);
        for track in peaks.iter().filter(|t| !t.is_empty()) {
            let at =
                |t: f64| ((t / secs) * track.len() as f64).clamp(0.0, track.len() as f64) as usize;
            let (a, b) = (at(from), at(to));
            for peak in &track[a..b.max(a)] {
                sum += f64::from(*peak);
            }
            n = n.max(b.saturating_sub(a));
        }
        if n == 0 { 0.0 } else { sum / n as f64 }
    };
    let raw: Vec<f64> = sections
        .iter()
        .map(|section| {
            let (start, end) = bounds(section);
            let time = |(m, b): Bar| tempo.measure_to_time_with_offset(m, b, 0, 0.0);
            match (time(start), time(end)) {
                (Some(from), Some(to)) if secs > 0.0 && to > from => {
                    loudness(from.as_secs_f64(), to.as_secs_f64())
                }
                _ => 0.0,
            }
        })
        .collect();
    let loudest = raw.iter().copied().fold(0.0, f64::max);
    raw.into_iter()
        .map(|e| if loudest > 0.0 { e / loudest } else { 0.0 })
        .collect()
}

/// An effect line as a look is told by: its kind and its parameters as
/// written, but for its length, which follows the section; not its groups,
/// so a look reads the same on whichever groups it was written for.
type Shape = (&'static str, Vec<(String, String)>);

/// The parameters a look's shape leaves out.
const LENGTHS: &[&str] = &["duration", "hold_time"];

fn shape(effect: &CueEffect) -> Shape {
    (
        effect.effect.kind.keyword(),
        effect
            .effect
            .params
            .iter()
            .filter(|p| !LENGTHS.contains(&p.name.as_str()))
            .map(|p| (p.name.clone(), p.value.trim().to_string()))
            .collect(),
    )
}

fn shapes(effects: &[CueEffect]) -> Vec<Shape> {
    let mut all: Vec<Shape> = effects.iter().map(shape).collect();
    all.sort();
    all
}

/// The look a cue is, if it is one: its effect lines, on any groups, are
/// those of a look on a rig with or without each part but the front, in
/// one of the colours its lines name, and nothing else is written under
/// it.
pub(crate) fn read_look(cue: &Cue) -> Option<Lit> {
    let plain = cue.commands.is_empty()
        && cue.sequences.is_empty()
        && cue.loops.as_ref().is_none_or(Vec::is_empty)
        && cue.offset_measures.is_none()
        && cue.reset_measures != Some(true);
    if !plain || cue.effects.is_empty() || cue.effects.iter().any(|e| e.groups.is_empty()) {
        return None;
    }
    let found = shapes(&cue.effects);
    let params = || cue.effects.iter().flat_map(|e| e.effect.params.iter());
    let mut colours: Vec<Colour> = Vec::new();
    for colour in params()
        .filter(|p| p.name == "color")
        .filter_map(|p| Colour::read(&p.value))
    {
        if !colours.contains(&colour) {
            colours.push(colour);
        }
    }
    let rates: Vec<StrobeRate> = StrobeRate::ALL
        .into_iter()
        .filter(|r| {
            let written = r.written();
            params().any(|p| p.name == "frequency" && p.value.trim() == written)
        })
        .collect();
    let part = |on: bool, name: &str| {
        if on {
            vec![name.to_string()]
        } else {
            Vec::new()
        }
    };
    for colour in &colours {
        for look in Look::ALL {
            let strobes: Vec<Option<StrobeRate>> = if look == Look::Strobe {
                rates.iter().copied().map(Some).collect()
            } else {
                vec![None]
            };
            for strobe in strobes {
                let lit = Lit {
                    look,
                    colour: colour.clone(),
                    strobe,
                };
                for parts in 0..8u8 {
                    let rig = LookRig {
                        front: part(true, "front"),
                        back: part(parts & 1 != 0, "back"),
                        movers: part(parts & 2 != 0, "movers"),
                        strobes: part(parts & 4 != 0, "strobes"),
                    };
                    let Ok(effects) = recipe(&lit, &rig, "1measure") else {
                        continue;
                    };
                    if shapes(&effects) == found {
                        return Some(lit);
                    }
                }
            }
        }
    }
    None
}

/// An effect line without its comments or how its punctuation was
/// written: what a look's line is compared by.
fn bare(effect: &CueEffect) -> CueEffect {
    CueEffect {
        groups: effect.groups.clone(),
        group_remarks: None,
        effect: EffectParams {
            kind: effect.effect.kind,
            params: effect
                .effect
                .params
                .iter()
                .map(|p| Param {
                    name: p.name.clone(),
                    value: p.value.trim().to_string(),
                    is_ref: None,
                    remarks: Remarks::default(),
                })
                .collect(),
            no_comma: None,
        },
        comments_before: None,
        comment: None,
        comments_after: None,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::time::Duration;

    use super::*;
    use crate::edit::light_show::{apply_all, checked};
    use crate::lighting::effects::LayerSet;
    use crate::lighting::evaluate::evaluate_show;
    use crate::lighting::lint::{LintContext, lint_shows};
    use crate::lighting::parser::document::document;
    use crate::lighting::parser::{parse_light_file, writer};
    use crate::tempo::TimeSignature;
    use crate::testutil::lighting::{create_test_fixture, rgb};

    fn section(name: &str, start: usize, end: usize) -> Section {
        Section {
            name: name.to_string(),
            start_measure: start,
            end_measure: end,
            start_beat: None,
            end_beat: None,
            color: None,
        }
    }

    /// Verse, chorus, verse, chorus: eight bars each from bar 1.
    fn song() -> Vec<Section> {
        vec![
            section("Verse", 1, 9),
            section("Chorus", 9, 17),
            section("Verse", 17, 25),
            section("Chorus", 25, 33),
        ]
    }

    fn tempo() -> TempoMap {
        TempoMap::new(Duration::ZERO, 120.0, TimeSignature::new(4, 4), vec![])
    }

    fn rig() -> LookRig {
        LookRig {
            front: vec!["front".to_string()],
            back: vec!["back".to_string()],
            movers: vec!["movers".to_string()],
            strobes: vec!["strobes".to_string()],
        }
    }

    fn read(text: &str) -> Document {
        let result = document(text, None);
        result
            .document
            .unwrap_or_else(|| panic!("reads: {:?}", result.error))
    }

    const EMPTY: &str = "show \"S\" {\n}\n";

    /// A file with a tempo of its own, and one empty show.
    const TIMED: &str = "tempo {\n    start: 0.0s\n    bpm: 96\n    time_signature: 3/4\n}\n\
                         show \"S\" {\n}\n";

    fn lit(look: Look, colour: Colour) -> Lit {
        Lit {
            look,
            colour,
            strobe: None,
        }
    }

    /// `document` with the section at `at` lit as `lit` on `rig`.
    fn lit_up(document: &Document, at: usize, lit: &Lit, rig: &LookRig) -> Document {
        let ops = apply_look(document, 0, &song(), at, lit, rig, Some(&tempo())).unwrap();
        let mut next = document.clone();
        apply_all(&mut next, &ops).unwrap();
        next
    }

    fn lighting(document: &Document) -> Vec<Lighting> {
        recognise(document, 0, &song(), Some(&tempo()))
            .unwrap()
            .into_iter()
            .map(|s| s.lighting)
            .collect()
    }

    /// Every look, in each kind of colour and at each strobe rate, on a
    /// rig with or without each part but the front, reads back as itself
    /// and as no other: the eight are told apart by their cues alone.
    #[test]
    fn every_look_reads_back_as_itself() {
        let empty = read(EMPTY);
        for look in Look::ALL {
            for colour in [Colour::Main, Colour::Second, Colour::Own("#FF2010".into())] {
                let rates: Vec<Option<StrobeRate>> = if look == Look::Strobe {
                    StrobeRate::ALL
                        .into_iter()
                        .map(Some)
                        .chain([None])
                        .collect()
                } else {
                    vec![None]
                };
                for strobe in rates {
                    for parts in 0..8u8 {
                        let mut rig = rig();
                        if parts & 1 == 0 {
                            rig.back.clear();
                        }
                        if parts & 2 == 0 {
                            rig.movers.clear();
                        }
                        if parts & 4 == 0 {
                            rig.strobes.clear();
                        }
                        let lit = Lit {
                            look,
                            colour: colour.clone(),
                            strobe,
                        };
                        let doc = lit_up(&empty, 1, &lit, &rig);
                        assert_eq!(
                            lighting(&doc)[1],
                            Lighting::Look(lit.settled()),
                            "{lit:?} on {rig:?}"
                        );
                    }
                }
            }
        }
    }

    /// Each look, written into a file, is one the player loads against
    /// the song's tempo, lights the rig through its section and goes dark
    /// at its end, and draws no lint finding but a strobe's that flashes
    /// faster than three times a second.
    #[test]
    fn every_look_plays() {
        let fixtures = vec![
            rgb("front", 1),
            rgb("back", 4),
            create_test_fixture("movers", 1, 10),
            create_test_fixture("strobes", 1, 20),
        ];
        let layers = LayerSet::default();
        let map = tempo();
        for look in Look::ALL {
            for strobe in [None, Some(StrobeRate::HalfBeat)] {
                if strobe.is_some() && look != Look::Strobe {
                    continue;
                }
                let lit = Lit {
                    look,
                    colour: Colour::Main,
                    strobe,
                };
                let doc = lit_up(&read(EMPTY), 1, &lit, &rig());
                let text = checked(EMPTY, &doc, &layers, None, Some(&map))
                    .unwrap_or_else(|e| panic!("{look:?}: {e}"));
                let shows: Vec<_> = parse_light_file(&layers, &text, None, Some(&map))
                    .unwrap()
                    .into_values()
                    .collect();
                // The chorus is bars 9 to 17: 16 to 32 seconds at 120.
                let times: Vec<Duration> = [15.9, 17.0, 20.1, 24.3, 28.0, 32.1]
                    .iter()
                    .map(|&t| Duration::from_secs_f64(t))
                    .collect();
                let seen = evaluate_show(
                    shows.clone(),
                    &fixtures,
                    &HashMap::new(),
                    None,
                    &times,
                    |e| e,
                );
                let dark: Vec<Option<bool>> = seen.iter().map(|e| e.is_dark()).collect();
                assert_eq!(dark[0], Some(true), "{look:?} before its section");
                assert!(
                    dark[1..5].iter().filter(|d| **d == Some(false)).count() >= 3,
                    "{look:?} lights its section: {dark:?}\n{text}"
                );
                assert_eq!(dark[5], Some(true), "{look:?} after its section");

                let found: Vec<&str> = lint_shows(&shows, &LintContext::default())
                    .iter()
                    .map(|w| w.kind)
                    .collect();
                let fast = strobe.is_some_and(|r| r.hz(120.0) > 3.0);
                let expected: &[&str] = if fast { &["fast-strobe"] } else { &[] };
                assert_eq!(found, expected, "{look:?} {strobe:?}\n{text}");
            }
        }
    }

    /// The colours: the section's carried by the front, the other by the
    /// rest, read off the bytes the player sends.
    #[test]
    fn a_look_lights_the_front_in_its_colour_and_the_back_in_the_other() {
        let fixtures = vec![rgb("front", 1), rgb("back", 4)];
        let layers = LayerSet::default();
        let map = tempo();
        let rig = LookRig {
            front: vec!["front".into()],
            back: vec!["back".into()],
            ..LookRig::default()
        };
        let source =
            "palette {\n    primary: \"#FF0000\"\n    accent: \"#0000FF\"\n}\n\nshow \"S\" {\n}\n";
        for (colour, front, back) in [
            (Colour::Main, "red", "blue"),
            (Colour::Second, "blue", "red"),
            (Colour::Own("#00FF00".into()), "green", "blue"),
        ] {
            let doc = lit_up(&read(source), 0, &lit(Look::Full, colour.clone()), &rig);
            let text = checked(source, &doc, &layers, None, Some(&map)).unwrap();
            let shows: Vec<_> = parse_light_file(&layers, &text, None, Some(&map))
                .unwrap()
                .into_values()
                .collect();
            let seen = evaluate_show(
                shows,
                &fixtures,
                &HashMap::new(),
                None,
                &[Duration::from_secs(4)],
                |e| e,
            );
            let byte = |fixture: &str, channel: &str| {
                seen[0]
                    .fixtures
                    .iter()
                    .find(|f| f.name == fixture)
                    .and_then(|f| f.channels.get(channel).copied())
                    .unwrap_or(0)
            };
            assert_eq!(byte("front", front), 255, "{colour:?}\n{text}");
            assert!(byte("back", back) > 200, "{colour:?}\n{text}");
        }
    }

    /// A look's cue, as the file writes it.
    #[test]
    fn a_look_is_written_as_one_cue_at_its_section() {
        let doc = lit_up(&read(EMPTY), 1, &lit(Look::Pulse, Colour::Main), &rig());
        assert_eq!(
            writer::write_over(EMPTY, None, &doc),
            "palette {\n    primary: \"#2060FF\"\n    accent: \"#FF8A20\"\n}\n\n\
             show \"S\" {\n    @9/1\n    \
             front: static, color: palette.primary, dimmer: 100%, duration: 8measures\n    \
             front: pulse, base_level: 30%, pulse_amplitude: 70%, frequency: 1beat, \
             blend_mode: multiply, duration: 8measures\n    \
             back: static, color: palette.accent, dimmer: 40%, duration: 8measures\n}\n"
        );
    }

    /// A cue written by hand that is a look, on whatever groups, reads as
    /// that look; one a look's line was changed in, or with another cue in
    /// its section, or a line more, is hand-made, and no look rewrites it.
    #[test]
    fn hand_made_sections_are_left_as_they_are() {
        let shows = |chorus: &str| {
            format!(
                "palette {{\n    primary: \"red\"\n    accent: \"blue\"\n}}\n\
                 show \"S\" {{\n    @9/1\n{chorus}\n}}\n"
            )
        };
        let glow = "    wash_a, wash_b: static color: palette.primary, dimmer: 40%, duration: 8measures\n    \
                    rear: static color: palette.accent, dimmer: 25%, duration: 4measures";
        let doc = read(&shows(glow));
        assert_eq!(
            lighting(&doc)[1],
            Lighting::Look(lit(Look::Glow, Colour::Main))
        );

        for hand in [
            // A level changed.
            "    wash: static color: palette.primary, dimmer: 45%, duration: 8measures",
            // A fade added.
            "    wash: static color: palette.primary, dimmer: 40%, up_time: 1beat, duration: 8measures",
            // A layer named.
            "    wash: static color: palette.primary, dimmer: 40%, layer: midground, duration: 8measures",
            // A line no look has.
            "    wash: static color: palette.primary, dimmer: 40%, duration: 8measures\n    \
             wash: chase speed: 1beat, duration: 8measures",
            // A second cue in the section.
            "    wash: static color: palette.primary, dimmer: 40%, duration: 8measures\n    \
             @12/1\n    wash: static color: palette.primary, dimmer: 40%, duration: 4measures",
            // A colour of a slot no look writes.
            "    wash: static color: palette.lead, dimmer: 40%, duration: 8measures",
            // Not at the section's start.
            "    @9/2\n    wash: static color: palette.primary, dimmer: 40%, duration: 8measures",
            // A command.
            "    clear(layer: foreground)\n    wash: static color: palette.primary, dimmer: 40%, duration: 8measures",
        ] {
            let text = shows(hand);
            let doc = read(&text);
            let lights = recognise(&doc, 0, &song(), Some(&tempo())).unwrap();
            assert_eq!(lights[1].lighting, Lighting::HandMade, "{hand}");
            assert!(!lights[1].cues.is_empty());
            assert_eq!(
                apply_look(
                    &doc,
                    0,
                    &song(),
                    1,
                    &lit(Look::Full, Colour::Main),
                    &rig(),
                    Some(&tempo())
                ),
                Err(LookError::HandMade {
                    section: "Chorus 1".into(),
                    cues: lights[1].cues.len()
                }),
                "{hand}"
            );
            assert!(matches!(
                set_colour(&doc, 0, &song(), 1, Colour::Second, &rig(), Some(&tempo())),
                Err(LookError::HandMade { .. })
            ));
            // The sections around it are unlit, and may be lit.
            assert_eq!(lighting(&doc)[0], Lighting::Unlit);
            lit_up(&doc, 0, &lit(Look::Glow, Colour::Main), &rig());
        }
    }

    /// Another look on a section with one rewrites its cue, keeping the
    /// cue's comments; the operations' inverses give the file back byte
    /// for byte; the same look again changes nothing.
    #[test]
    fn a_new_look_rewrites_the_old_and_comes_back() {
        let first = lit_up(&read(EMPTY), 1, &lit(Look::Glow, Colour::Main), &rig());
        let text = writer::write_over(EMPTY, None, &first)
            .replace("    @9/1\n", "    # the big one\n    @9/1  # chorus\n");
        let doc = read(&text);
        assert_eq!(
            lighting(&doc)[1],
            Lighting::Look(lit(Look::Glow, Colour::Main))
        );

        let again = apply_look(
            &doc,
            0,
            &song(),
            1,
            &lit(Look::Glow, Colour::Main),
            &rig(),
            Some(&tempo()),
        )
        .unwrap();
        assert_eq!(again, vec![]);

        let ops = apply_look(
            &doc,
            0,
            &song(),
            1,
            &lit(Look::Sweep, Colour::Second),
            &rig(),
            Some(&tempo()),
        )
        .unwrap();
        assert!(matches!(
            ops.as_slice(),
            [
                LightShowOp::RemoveCue { cue: 0, .. },
                LightShowOp::InsertCue { at: 0, .. }
            ]
        ));
        let mut next = doc.clone();
        let inverses = apply_all(&mut next, &ops).unwrap();
        assert_eq!(
            lighting(&next)[1],
            Lighting::Look(lit(Look::Sweep, Colour::Second))
        );
        let written = writer::write_over(&text, None, &next);
        assert!(
            written.contains("    # the big one\n    @9/1  # chorus\n"),
            "{written}"
        );
        assert!(!written.contains("dimmer: 25%"), "{written}");

        apply_all(&mut next, &inverses).unwrap();
        assert_eq!(writer::write_over(&written, None, &next), text);
    }

    /// The colours a look names are the file's palette slots: added, at a
    /// colour to start from, when the file has none, and once.
    #[test]
    fn a_looks_palette_slots_are_added_when_the_file_has_none() {
        let adds = |source: &str, colour: Colour| -> Vec<String> {
            apply_look(
                &read(source),
                0,
                &song(),
                0,
                &lit(Look::Steady, colour),
                &rig(),
                Some(&tempo()),
            )
            .unwrap()
            .into_iter()
            .filter_map(|op| match op {
                LightShowOp::EditPalette {
                    edit: PaletteEdit::Add { name, .. },
                } => Some(name),
                _ => None,
            })
            .collect()
        };
        assert_eq!(adds(EMPTY, Colour::Main), ["primary", "accent"]);
        assert_eq!(adds(EMPTY, Colour::Own("red".into())), ["accent"]);
        let primary = "palette {\n    primary: \"red\"\n}\nshow \"S\" {\n}\n";
        assert_eq!(adds(primary, Colour::Second), ["accent"]);
        let both = "palette {\n    primary: \"red\"\n    accent: \"blue\"\n}\nshow \"S\" {\n}\n";
        assert!(adds(both, Colour::Main).is_empty());
        let included = "include \"common.light\"\nshow \"S\" {\n}\n";
        let included = document(included, Some(std::path::Path::new("/song/show.light")))
            .document
            .unwrap();
        let ops = apply_look(
            &included,
            0,
            &song(),
            0,
            &lit(Look::Steady, Colour::Main),
            &rig(),
            None,
        )
        .unwrap();
        assert!(
            !ops.iter()
                .any(|op| matches!(op, LightShowOp::EditPalette { .. }))
        );
    }

    /// A new cue goes among the show's cues in time order, numbered under
    /// the measure offsets in force where it goes; a section the offsets
    /// number past is refused.
    #[test]
    fn a_new_cue_goes_in_time_order_under_the_offsets_in_force() {
        let text = "show \"S\" {\n    @1/1\n    offset 4 measures\n    \
                    other: static color: \"red\", duration: 1measure\n    \
                    @16/1\n    other: static color: \"red\", duration: 1measure\n}\n";
        let doc = read(text);
        // The second cue plays at bar 20, in the second verse.
        let lights = recognise(&doc, 0, &song(), None).unwrap();
        assert_eq!(lights[0].cues, [0]);
        assert_eq!(lights[2].cues, [1]);
        assert_eq!(lights[1].lighting, Lighting::Unlit);

        let next = lit_up(&doc, 1, &lit(Look::Glow, Colour::Main), &rig());
        let cue = &next.shows[0].cues[1];
        assert_eq!(
            (cue.timestamp.measure, cue.timestamp.beat),
            (Some(5), Some(1.0))
        );
        assert_eq!(
            lighting(&next)[1],
            Lighting::Look(lit(Look::Glow, Colour::Main))
        );

        let early = vec![section("Intro", 1, 2), section("Count", 2, 4)];
        let offset_first = "show \"S\" {\n    @1/1\n    offset 4 measures\n}\n";
        assert_eq!(
            apply_look(
                &read(offset_first),
                0,
                &early,
                1,
                &lit(Look::Glow, Colour::Main),
                &rig(),
                Some(&tempo())
            ),
            Err(LookError::BeforeOffset("Count".into()))
        );
    }

    /// A cue written in seconds is placed by the tempo map; without one it
    /// could be in any section, so none reads as unlit or as a look.
    #[test]
    fn a_cue_in_seconds_is_placed_by_the_tempo() {
        let text =
            "show \"S\" {\n    @00:17.000\n    wash: static color: \"red\", duration: 2s\n}\n";
        let doc = read(text);
        assert_eq!(
            lighting(&doc),
            [
                Lighting::Unlit,
                Lighting::HandMade,
                Lighting::Unlit,
                Lighting::Unlit
            ]
        );
        let lights = recognise(&doc, 0, &song(), None).unwrap();
        assert!(lights.iter().all(|s| s.lighting == Lighting::HandMade));
    }

    /// Recolouring keeps a section's look, strobe rate and all; a section
    /// with no look has nothing to recolour.
    #[test]
    fn set_colour_keeps_the_look() {
        let strobe = Lit {
            look: Look::Strobe,
            colour: Colour::Main,
            strobe: Some(StrobeRate::EveryTwoBeats),
        };
        let doc = lit_up(&read(EMPTY), 3, &strobe, &rig());
        let ops = set_colour(
            &doc,
            0,
            &song(),
            3,
            Colour::Own("#123456".into()),
            &rig(),
            Some(&tempo()),
        )
        .unwrap();
        let mut next = doc.clone();
        apply_all(&mut next, &ops).unwrap();
        assert_eq!(
            lighting(&next)[3],
            Lighting::Look(Lit {
                colour: Colour::Own("#123456".into()),
                ..strobe
            })
        );
        assert_eq!(
            set_colour(&doc, 0, &song(), 0, Colour::Second, &rig(), None),
            Err(LookError::NotLit("Verse 1".into()))
        );
        assert_eq!(
            set_colour(
                &doc,
                0,
                &song(),
                3,
                Colour::Own("nope".into()),
                &rig(),
                Some(&tempo())
            ),
            Err(LookError::BadColour("nope".into()))
        );
    }

    /// A section that starts or ends inside a bar lasts its beats, which
    /// the tempo counts; without one it cannot be measured.
    #[test]
    fn a_section_inside_bars_lasts_its_beats() {
        let mut sections = song();
        sections[1].start_beat = Some(3.0);
        let ops = apply_look(
            &read(EMPTY),
            0,
            &sections,
            1,
            &lit(Look::Glow, Colour::Main),
            &rig(),
            Some(&tempo()),
        )
        .unwrap();
        let Some(LightShowOp::InsertCue { cue, .. }) = ops.last() else {
            panic!("{ops:?}");
        };
        assert_eq!(cue.timestamp.beat, Some(3.0));
        assert!(
            cue.effects[0]
                .effect
                .params
                .iter()
                .any(|p| p.name == "duration" && p.value == "30beats"),
            "{cue:?}"
        );
        // The file's own tempo lets bars be written, but not measured here.
        assert_eq!(
            apply_look(
                &read(TIMED),
                0,
                &sections,
                1,
                &lit(Look::Glow, Colour::Main),
                &rig(),
                None
            ),
            Err(LookError::NeedsTempo("Chorus 1".into()))
        );
        // With no tempo at all, nothing is written in bars.
        assert_eq!(
            apply_look(
                &read(EMPTY),
                0,
                &song(),
                0,
                &lit(Look::Glow, Colour::Main),
                &rig(),
                None
            ),
            Err(LookError::NoTempo)
        );
    }

    /// A rig's parts read from a profile's groups by their names and tags.
    #[test]
    fn a_rig_is_read_from_its_groups() {
        let group = |name: &str, constraints: Vec<GroupConstraint>| {
            (
                name.to_string(),
                LogicalGroup::new(name.to_string(), constraints),
            )
        };
        let tags = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let groups: HashMap<String, LogicalGroup> = [
            group(
                "front_wash",
                vec![GroupConstraint::AllOf(tags(&["wash", "front"]))],
            ),
            group(
                "back_wash",
                vec![GroupConstraint::AllOf(tags(&["wash", "back"]))],
            ),
            group(
                "heads",
                vec![GroupConstraint::AnyOf(tags(&["moving_head", "spot"]))],
            ),
            group("blinders", vec![GroupConstraint::AllOf(tags(&["strobe"]))]),
            group(
                "all_lights",
                vec![GroupConstraint::AnyOf(tags(&[
                    "wash",
                    "moving_head",
                    "strobe",
                ]))],
            ),
            group("pixel_bars", vec![]),
        ]
        .into_iter()
        .collect();
        assert_eq!(
            LookRig::from_groups(&groups),
            LookRig {
                front: vec!["front_wash".into()],
                back: vec!["back_wash".into()],
                movers: vec!["heads".into()],
                strobes: vec!["blinders".into()],
            }
        );

        let only = |names: &[(&str, Vec<GroupConstraint>)]| {
            let groups: HashMap<String, LogicalGroup> =
                names.iter().map(|(n, c)| group(n, c.clone())).collect();
            LookRig::from_groups(&groups)
        };
        assert_eq!(only(&[("all_lights", vec![])]).front, ["all_lights"]);
        let back = only(&[("back_truss", vec![])]);
        assert_eq!((back.front, back.back), (vec!["back_truss".into()], vec![]));
        assert_eq!(only(&[("bars", vec![])]).front, ["bars"]);
        assert_eq!(only(&[]), LookRig::default());
        assert_eq!(
            apply_look(
                &read(EMPTY),
                0,
                &song(),
                0,
                &lit(Look::Glow, Colour::Main),
                &LookRig::default(),
                Some(&tempo())
            ),
            Err(LookError::NoFront)
        );
    }

    /// The forms a look and a section's lighting take as JSON.
    #[test]
    fn looks_as_json() {
        let strobe = Lit {
            look: Look::Strobe,
            colour: Colour::Main,
            strobe: Some(StrobeRate::HalfBeat),
        };
        assert_eq!(
            serde_json::to_value(&strobe).unwrap(),
            serde_json::json!({"look": "strobe", "colour": "main", "strobe": "half_beat"})
        );
        let own = Lighting::Look(lit(Look::FadeOut, Colour::Own("#FF2010".into())));
        let json =
            serde_json::json!({"state": "look", "look": "fade_out", "colour": {"own": "#FF2010"}});
        assert_eq!(serde_json::to_value(&own).unwrap(), json);
        assert_eq!(serde_json::from_value::<Lighting>(json).unwrap(), own);
        assert_eq!(
            serde_json::to_value(Lighting::HandMade).unwrap(),
            serde_json::json!({"state": "hand_made"})
        );
    }

    /// A strobe's rate in flashes a second, at a tempo.
    #[test]
    fn a_strobe_rate_in_flashes_a_second() {
        assert_eq!(StrobeRate::Beat.hz(120.0), 2.0);
        assert_eq!(StrobeRate::HalfBeat.hz(120.0), 4.0);
        assert_eq!(StrobeRate::EveryTwoBeats.hz(120.0), 1.0);
        assert_eq!(StrobeRate::QuarterBeat.written(), "0.25beats");
        assert_eq!(StrobeRate::EveryTwoBeats.written(), "2beats");
    }

    fn song_of(names: &[&str]) -> Vec<Section> {
        names
            .iter()
            .enumerate()
            .map(|(i, n)| section(n, 1 + 8 * i, 9 + 8 * i))
            .collect()
    }

    fn at_bpm(bpm: f64) -> TempoMap {
        TempoMap::new(Duration::ZERO, bpm, TimeSignature::new(4, 4), vec![])
    }

    fn looks_of(pass: &FirstPass) -> Vec<Option<Look>> {
        pass.looks
            .iter()
            .map(|l| l.as_ref().map(|l| l.look))
            .collect()
    }

    /// A song's sections, by their names and its tempo, get the looks a
    /// first pass gives them: never a strobe, a fade to dark only at the
    /// end, a pre-chorus building rather than a chorus.
    #[test]
    fn a_first_pass_lights_each_section_by_what_it_is() {
        let sections = song_of(&[
            "Intro",
            "Verse 1",
            "Pre-Chorus",
            "Chorus",
            "Bridge",
            "Guitar solo",
            "Outro",
            "Chorus",
            "Outro",
        ]);
        let expected = |verse, chorus| {
            vec![
                Some(Look::Glow),
                Some(verse),
                Some(Look::Lift),
                Some(chorus),
                Some(Look::Sweep),
                Some(Look::Sweep),
                Some(Look::Glow),
                Some(chorus),
                Some(Look::FadeOut),
            ]
        };
        for (bpm, verse, chorus) in [
            (72.0, Look::Glow, Look::Steady),
            (110.0, Look::Steady, Look::Full),
            (150.0, Look::Pulse, Look::Full),
        ] {
            let map = at_bpm(bpm);
            let pass = first_pass(&read(EMPTY), 0, &sections, &rig(), Some(&map), None).unwrap();
            assert_eq!(looks_of(&pass), expected(verse, chorus), "at {bpm}");
            let mut doc = read(EMPTY);
            apply_all(&mut doc, &pass.ops).unwrap();
            let read_back: Vec<Lighting> = recognise(&doc, 0, &sections, Some(&map))
                .unwrap()
                .into_iter()
                .map(|s| s.lighting)
                .collect();
            let given: Vec<Lighting> = pass
                .looks
                .iter()
                .cloned()
                .map(|l| Lighting::Look(l.unwrap()))
                .collect();
            assert_eq!(read_back, given);
            assert!(pass.looks.iter().flatten().all(|l| l.look != Look::Strobe));
        }
    }

    /// A first pass written into an empty file plays: the parser loads it,
    /// every section is lit and nothing is dark before the end, and the
    /// lint finds nothing, not even a section left unlit.
    /// What a first pass writes loads as the player loads a song's show:
    /// parsed against the song's tempo map, for sections on bar lines or
    /// inside bars, at any tempo and metre, into a file or a new one; and
    /// against none when the file has its own tempo. With no tempo
    /// anywhere it writes nothing, as nothing could time its bars.
    #[test]
    fn every_first_pass_loads_as_the_player_loads_it() {
        let layers = LayerSet::default();
        let named = song_of(&["Intro", "Verse", "Chorus", "Outro"]);
        let mut inside = named.clone();
        inside[1].start_beat = Some(3.0);
        let tapped = vec![section("Section 1", 1, 5), section("Section 2", 5, 9)];
        let maps = [
            tempo(),
            at_bpm(72.0),
            TempoMap::new(
                Duration::from_millis(500),
                140.0,
                TimeSignature::new(7, 8),
                vec![],
            ),
        ];
        for sections in [&named, &inside, &tapped] {
            for map in &maps {
                for source in ["", EMPTY] {
                    let doc = if source.is_empty() {
                        Document::default()
                    } else {
                        read(source)
                    };
                    let pass = first_pass(&doc, 0, sections, &rig(), Some(map), None).unwrap();
                    let mut next = doc.clone();
                    apply_all(&mut next, &pass.ops).unwrap();
                    if let Err(e) = checked(source, &next, &layers, None, Some(map)) {
                        panic!("{sections:?} at {map:?}: {e}");
                    }
                }
            }
            let doc = read(TIMED);
            match first_pass(&doc, 0, sections, &rig(), None, None) {
                Ok(pass) => {
                    let mut next = doc.clone();
                    apply_all(&mut next, &pass.ops).unwrap();
                    if let Err(e) = checked(TIMED, &next, &layers, None, None) {
                        panic!("{sections:?} by its own tempo: {e}");
                    }
                }
                // A section inside a bar is measured by a tempo given.
                Err(LookError::NeedsTempo(_)) => assert!(std::ptr::eq(sections, &inside)),
                Err(e) => panic!("{e}"),
            }
            for doc in [Document::default(), read(EMPTY)] {
                assert_eq!(
                    first_pass(&doc, 0, sections, &rig(), None, None),
                    Err(LookError::NoTempo)
                );
            }
        }
    }

    #[test]
    fn a_first_pass_plays_and_is_never_dark_before_the_end() {
        let sections = song_of(&["Intro", "Verse", "Chorus", "Verse", "Chorus", "Outro"]);
        let map = tempo();
        let layers = LayerSet::default();
        let pass =
            first_pass(&Document::default(), 0, &sections, &rig(), Some(&map), None).unwrap();
        assert!(matches!(pass.ops[0], LightShowOp::InsertShow { at: 0, .. }));
        let mut doc = Document::default();
        apply_all(&mut doc, &pass.ops).unwrap();
        let text = checked("", &doc, &layers, None, Some(&map)).unwrap();
        let shows: Vec<_> = parse_light_file(&layers, &text, None, Some(&map))
            .unwrap()
            .into_values()
            .collect();
        // Six sections of eight bars at 120: 96 seconds.
        let times: Vec<Duration> = (0..95)
            .map(|s| Duration::from_secs_f64(s as f64 + 0.5))
            .collect();
        let fixtures = vec![
            rgb("front", 1),
            rgb("back", 4),
            create_test_fixture("movers", 1, 10),
        ];
        let seen = evaluate_show(
            shows.clone(),
            &fixtures,
            &HashMap::new(),
            None,
            &times,
            |e| e,
        );
        let dark: Vec<f64> = seen
            .iter()
            .filter(|e| e.is_dark() == Some(true))
            .map(|e| e.time.as_secs_f64())
            .collect();
        assert!(dark.iter().all(|t| *t > 94.0), "dark at {dark:?}\n{text}");

        let ctx = LintContext {
            sections: sections
                .iter()
                .enumerate()
                .map(|(i, s)| crate::lighting::lint::SongSection {
                    name: label(&sections, i),
                    start: map
                        .measure_to_time_with_offset(s.start_measure as u32, 1.0, 0, 0.0)
                        .unwrap(),
                    end: map
                        .measure_to_time_with_offset(s.end_measure as u32, 1.0, 0, 0.0)
                        .unwrap(),
                })
                .collect(),
            ..LintContext::default()
        };
        let found: Vec<&str> = lint_shows(&shows, &ctx).iter().map(|w| w.kind).collect();
        assert!(found.is_empty(), "{found:?}");
    }

    /// A first pass leaves a section with a look and one made by hand as
    /// they are, lights the rest, and is taken back by its inverses.
    #[test]
    fn a_first_pass_lights_only_what_is_unlit_and_comes_back() {
        let text = "palette {\n    primary: \"red\"\n    accent: \"blue\"\n}\n\nshow \"S\" {\n    \
                    @9/1\n    wash: static, color: \"red\", duration: 8measures\n}\n";
        let mut doc = read(text);
        doc = lit_up(&doc, 0, &lit(Look::Full, Colour::Second), &rig());
        let before = writer::write_over(text, None, &doc);
        let pass = first_pass(&doc, 0, &song(), &rig(), Some(&tempo()), None).unwrap();
        assert_eq!(
            looks_of(&pass),
            [None, None, Some(Look::Steady), Some(Look::Full)]
        );
        // The palette was there: nothing added to it.
        assert!(
            !pass
                .ops
                .iter()
                .any(|op| matches!(op, LightShowOp::EditPalette { .. }))
        );
        let mut next = doc.clone();
        let inverses = apply_all(&mut next, &pass.ops).unwrap();
        assert_eq!(lighting(&next)[1], Lighting::HandMade);
        assert_eq!(
            lighting(&next)[0],
            Lighting::Look(lit(Look::Full, Colour::Second))
        );
        apply_all(&mut next, &inverses).unwrap();
        assert_eq!(writer::write_over(&before, None, &next), before);
    }

    /// Sections a name says nothing of are lit by how loud they are; with
    /// no loudness, steadily. A section with no length is skipped.
    #[test]
    fn a_first_pass_lights_unnamed_sections_by_their_energy() {
        let mut sections = song_of(&["A", "B", "C", "D"]);
        sections[3].end_measure = sections[3].start_measure;
        let pass = first_pass(
            &read(EMPTY),
            0,
            &sections,
            &rig(),
            Some(&tempo()),
            Some(&[0.2, 0.5, 1.0, 1.0]),
        )
        .unwrap();
        assert_eq!(
            looks_of(&pass),
            [Some(Look::Glow), Some(Look::Steady), Some(Look::Full), None]
        );
        let pass = first_pass(&read(EMPTY), 0, &sections, &rig(), Some(&tempo()), None).unwrap();
        assert_eq!(looks_of(&pass)[..3], [Some(Look::Steady); 3]);
        let none = first_pass(&Document::default(), 0, &[], &rig(), None, None).unwrap();
        assert_eq!(
            none,
            FirstPass {
                ops: vec![],
                looks: vec![]
            }
        );
    }

    /// A section's energy is the mean of its tracks' peaks summed, against
    /// the loudest section's.
    #[test]
    fn section_energy_is_against_the_loudest() {
        // 32 bars at 120: 64 seconds; 64 buckets, one a second.
        let quiet_then_loud: Vec<f32> = (0..64).map(|s| if s < 16 { 0.1 } else { 0.5 }).collect();
        let flat = vec![0.5f32; 64];
        let energy = section_energy(
            &[quiet_then_loud, flat],
            Duration::from_secs(64),
            &song(),
            &tempo(),
        );
        assert_eq!(energy.len(), 4);
        assert!((energy[0] - 0.6).abs() < 1e-6, "{energy:?}");
        assert_eq!(energy[1..], [1.0, 1.0, 1.0]);
        assert_eq!(
            section_energy(&[], Duration::from_secs(64), &song(), &tempo()),
            [0.0; 4]
        );
    }

    #[test]
    fn a_sections_role_is_read_from_its_name() {
        for (name, expected) in [
            ("Pre-Chorus", Some(Role::Build)),
            ("prechorus 2", Some(Role::Build)),
            ("CHORUS", Some(Role::Chorus)),
            ("Middle 8", Some(Role::Bridge)),
            ("Breakdown", Some(Role::Breakdown)),
            ("Verse", Some(Role::Verse)),
            ("Tag", Some(Role::Outro)),
            ("Weird bit", None),
        ] {
            assert_eq!(role(name), expected, "{name}");
        }
    }
}
