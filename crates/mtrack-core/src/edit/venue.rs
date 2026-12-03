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
//! A venue's operations (a `.venue` file, or a venue in a `.light`): a
//! fixture's line, a focus point or the venue's `imported from` line set,
//! added or taken out; the venue renamed; a fixture type retyped in it; and
//! the whole file put, as its text puts it. And the venue renamed across
//! its project ([`rename`]): its file, and every profile that names it.
//!
//! Each works on the file's text and changes only the entry it is about. An
//! entry is the span of lines from its keyword to the line before the next
//! entry, comment, blank line or the closing brace (the grammar lets an
//! entry wrap). A changed entry is replaced by the line mtrack writes for
//! it, keeping the trailing comments of its lines; an entry the edit does
//! not change keeps its bytes, however it is written; one taken out goes
//! with its lines; a new one goes before the closing brace (the
//! `imported from` line, right after the opening one). Everything else, a
//! header comment, the `# TODO fixture ...` lines an MVR import leaves, the
//! file's other venues, stays as written.
//!
//! Each answers its inverse, which carries an entry's text as it was
//! written and the line it was on, so that, applied to the result, it gives
//! back the text it was applied to. Each checks that the file reads back as
//! the venue it meant, the file's other venues as they were, and refuses,
//! leaving the text as it was, when it would not. [`checked`] says whether
//! the loader would take the file.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::lighting::files::{self, Kind};
use crate::lighting::parser::parse_venues;
use crate::lighting::types::{Dsl, Fixture, Vec3, Venue, VenueSource, fmt_vec3};

use super::Operation;

mod renaming;
pub use renaming::{FileEdit, Project, RenameError, Renaming, profiles_renamed, rename};

/// A venue's operations, by name.
pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "venue.set_fixture",
        area: "venue",
    },
    Operation {
        name: "venue.set_focus_point",
        area: "venue",
    },
    Operation {
        name: "venue.set_source",
        area: "venue",
    },
    Operation {
        name: "venue.rename",
        area: "venue",
    },
    Operation {
        name: "venue.retype",
        area: "venue",
    },
    Operation {
        name: "venue.set_file",
        area: "venue",
    },
    Operation {
        name: "venue.rename_in_project",
        area: "venue",
    },
];

/// One edit of a venue file.
///
/// In each `set_` operation `value` is what the entry becomes, `None` to
/// take it out. `text` and `line` are an inverse's: the entry as it was
/// written, put back as it was instead of as mtrack writes it, and, for one
/// that was taken out, the line of the file it goes back on.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum VenueOp {
    /// The venue's fixture `fixture`, whose `value` has that name.
    SetFixture {
        venue: String,
        fixture: String,
        value: Option<Fixture>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<usize>,
    },
    /// The venue's focus point `point`, in stage meters.
    SetFocusPoint {
        venue: String,
        point: String,
        value: Option<Vec3>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<usize>,
    },
    /// The MVR the venue was seeded from.
    SetSource {
        venue: String,
        value: Option<VenueSource>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<usize>,
    },
    /// The venue `from` named `to`, in its opening line.
    Rename { from: String, to: String },
    /// Every fixture of the venue whose type is `from` given the type `to`
    /// (a fixture type's rename); with `fixtures`, only those, as an
    /// inverse names the ones it retyped.
    Retype {
        venue: String,
        from: String,
        to: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixtures: Option<Vec<String>>,
    },
    /// The whole file, as a text editor saves it.
    SetFile { text: String },
}

impl VenueOp {
    /// Its name, as [`OPERATIONS`] lists it.
    pub fn name(&self) -> &'static str {
        match self {
            VenueOp::SetFixture { .. } => "venue.set_fixture",
            VenueOp::SetFocusPoint { .. } => "venue.set_focus_point",
            VenueOp::SetSource { .. } => "venue.set_source",
            VenueOp::Rename { .. } => "venue.rename",
            VenueOp::Retype { .. } => "venue.retype",
            VenueOp::SetFile { .. } => "venue.set_file",
        }
    }
}

/// What applying an operation did.
#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    /// The operation that takes it back, applied to the text as it now is.
    pub inverse: VenueOp,
}

/// Why an operation could not be applied. The text is left as it was.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OpError {
    #[error("the file does not read as venues: {0}")]
    Unreadable(String),
    #[error("the file declares no venue \"{0}\"")]
    NoVenue(String),
    #[error("the file already declares a venue \"{0}\"")]
    Taken(String),
    /// The venue's block is not written in a way an edit can place lines
    /// in: what is wrong with it.
    #[error("venue \"{0}\" cannot be edited in place: {1}")]
    Unplaceable(String, String),
    /// The operation names one thing and its value another.
    #[error("{0}")]
    Mismatched(String),
    #[error("the edited venue \"{0}\" would not read back as meant; nothing was changed")]
    NotAsMeant(String),
    /// The whole file put is not one mtrack would take.
    #[error("{}", .0.join("; "))]
    Unchecked(Vec<String>),
}

/// Applies `op` to `text`, a venue file, and answers its inverse. `text` is
/// left as it was when the operation is refused.
pub fn apply(text: &mut String, op: &VenueOp) -> Result<Applied, OpError> {
    let (done, inverse) = match op {
        VenueOp::SetFixture {
            venue,
            fixture,
            value,
            text: given,
            line,
        } => {
            if let Some(value) = value
                && value.name() != fixture
            {
                return Err(OpError::Mismatched(format!(
                    "the fixture \"{fixture}\" was given as \"{}\"",
                    value.name()
                )));
            }
            let before = venue_in(text, venue)?;
            let old = before.fixtures().get(fixture).cloned();
            let mut fixtures = before.fixtures().clone();
            match value {
                Some(value) => fixtures.insert(fixture.clone(), value.clone()),
                None => fixtures.remove(fixture),
            };
            let meant = with_parts(&before, fixtures, before.focus_points().clone());
            let wanted = value.as_ref().map(|f| format!("  {}", Dsl(f)));
            let set = set_entry(
                text,
                venue,
                Key::Fixture(fixture),
                wanted,
                given.as_deref(),
                *line,
            )?;
            let done = read_back(text, &set.text, venue, &meant)?;
            let (text, line) = set.old.unzip();
            (
                done,
                VenueOp::SetFixture {
                    venue: venue.clone(),
                    fixture: fixture.clone(),
                    value: old,
                    text,
                    line,
                },
            )
        }
        VenueOp::SetFocusPoint {
            venue,
            point,
            value,
            text: given,
            line,
        } => {
            let before = venue_in(text, venue)?;
            let old = before.focus_points().get(point).copied();
            let mut points = before.focus_points().clone();
            match value {
                Some(value) => points.insert(point.clone(), *value),
                None => points.remove(point),
            };
            let meant = with_parts(&before, before.fixtures().clone(), points);
            let wanted = value.map(|p| focus_line(point, &p));
            let set = set_entry(
                text,
                venue,
                Key::Focus(point),
                wanted,
                given.as_deref(),
                *line,
            )?;
            let done = read_back(text, &set.text, venue, &meant)?;
            let (text, line) = set.old.unzip();
            (
                done,
                VenueOp::SetFocusPoint {
                    venue: venue.clone(),
                    point: point.clone(),
                    value: old,
                    text,
                    line,
                },
            )
        }
        VenueOp::SetSource {
            venue,
            value,
            text: given,
            line,
        } => {
            let before = venue_in(text, venue)?;
            let old = before.source().cloned();
            let meant = before.clone().with_source(value.clone());
            let wanted = value.as_ref().map(source_line);
            let set = set_entry(text, venue, Key::Source, wanted, given.as_deref(), *line)?;
            let done = read_back(text, &set.text, venue, &meant)?;
            let (text, line) = set.old.unzip();
            (
                done,
                VenueOp::SetSource {
                    venue: venue.clone(),
                    value: old,
                    text,
                    line,
                },
            )
        }
        VenueOp::Rename { from, to } => {
            let done = renamed(text, from, to)?;
            (
                done,
                VenueOp::Rename {
                    from: to.clone(),
                    to: from.clone(),
                },
            )
        }
        VenueOp::Retype {
            venue,
            from,
            to,
            fixtures,
        } => {
            let before = venue_in(text, venue)?;
            let mut names: Vec<&String> = before
                .fixtures()
                .iter()
                .filter(|(name, f)| {
                    f.fixture_type() == from
                        && fixtures.as_ref().is_none_or(|only| only.contains(name))
                })
                .map(|(name, _)| name)
                .collect();
            names.sort();
            let mut done = text.clone();
            for name in &names {
                let fixture = before.fixtures()[*name].clone().with_type(to.clone());
                set_type(&mut done, venue, name, from, to, &fixture)?;
            }
            let mut retyped = before.fixtures().clone();
            for name in &names {
                let f = retyped[*name].clone().with_type(to.clone());
                retyped.insert((*name).clone(), f);
            }
            let meant = with_parts(&before, retyped, before.focus_points().clone());
            let done = read_back(text, &done, venue, &meant)?;
            (
                done,
                VenueOp::Retype {
                    venue: venue.clone(),
                    from: to.clone(),
                    to: from.clone(),
                    fixtures: Some(names.into_iter().cloned().collect()),
                },
            )
        }
        VenueOp::SetFile { text: new } => {
            checked(new).map_err(OpError::Unchecked)?;
            (new.clone(), VenueOp::SetFile { text: text.clone() })
        }
    };
    *text = done;
    Ok(Applied { inverse })
}

/// What [`tag_fixtures`] did: the venue file's new text, and the operations
/// that take it back, to apply in order to that text.
#[derive(Debug, Clone, PartialEq)]
pub struct Tagged {
    pub text: String,
    pub inverse: Vec<VenueOp>,
}

/// The venue `venue`'s `fixtures` each given `tags` (Fit shows' Apply and
/// Tag N fixtures), by the rule [`crate::lighting::fit::with_tags`]: a
/// [`VenueOp::SetFixture`] for each fixture that gains a tag, so each
/// changes only its own line, and the inverses that take them all back,
/// byte for byte, as one change. A fixture the venue does not have is
/// refused, and the text is left as it was.
pub fn tag_fixtures(
    text: &str,
    venue: &str,
    fixtures: &[String],
    tags: &[String],
) -> Result<Tagged, OpError> {
    let read = venue_in(text, venue)?;
    let mut out = text.to_string();
    let mut inverse = Vec::new();
    for name in fixtures {
        let fixture = read.fixtures().get(name).ok_or_else(|| {
            OpError::Mismatched(format!("venue \"{venue}\" has no fixture \"{name}\""))
        })?;
        let now = crate::lighting::fit::with_tags(fixture.tags(), tags);
        if now == fixture.tags() {
            continue;
        }
        let tagged = Fixture::new(
            fixture.name().to_string(),
            fixture.fixture_type().to_string(),
            fixture.universe(),
            fixture.start_channel(),
            now,
        )
        .with_mode(fixture.mode().map(str::to_string))
        .with_position(fixture.position())
        .with_rotation(fixture.rotation())
        .with_beam_angle(fixture.beam_angle());
        let applied = apply(
            &mut out,
            &VenueOp::SetFixture {
                venue: venue.to_string(),
                fixture: name.clone(),
                value: Some(tagged),
                text: None,
                line: None,
            },
        )?;
        inverse.push(applied.inverse);
    }
    inverse.reverse();
    Ok(Tagged { text: out, inverse })
}

/// What a caller wants written beside what [`bring_with`] adds: the MVR
/// importer's `# layer` notes on new fixtures and its `# TODO` lines.
#[derive(Default)]
pub struct Notes {
    /// A trailing comment (with its `#`) for a fixture the edit adds.
    pub fixture_comments: HashMap<String, String>,
    /// Whole comment lines, written before the closing brace after
    /// everything new.
    pub trailing_lines: Vec<String>,
}

/// `text`, a venue file, brought to say `to` for the venue `name`, by this
/// module's operations: the source line, each fixture and each focus point
/// that differs set, taken out or added, so the rest of the file, its
/// comments and all, stays as written. What a service that saves a venue
/// from a form writes. Refused when the result does not read back as `to`.
pub fn bring(text: &str, name: &str, to: &Venue) -> Result<String, OpError> {
    bring_with(text, name, to, &Notes::default())
}

/// [`bring`], writing `notes` beside what it adds.
pub fn bring_with(text: &str, name: &str, to: &Venue, notes: &Notes) -> Result<String, OpError> {
    if to.name() != name {
        return Err(OpError::Mismatched(format!(
            "the venue \"{name}\" was given as \"{}\"",
            to.name()
        )));
    }
    let before = venue_in(text, name)?;
    // Each entry spliced as its operation splices it; the whole result is
    // read back once at the end, so a large venue is not parsed again for
    // every fixture that changed.
    let mut out = text.to_string();
    let mut splice = |key: Key<'_>, wanted: Option<String>, given: Option<String>| {
        out = set_entry(&out, name, key, wanted, given.as_deref(), None)?.text;
        Ok::<_, OpError>(())
    };
    if before.source() != to.source() {
        splice(Key::Source, to.source().map(source_line), None)?;
    }
    // Taken out and changed first, where they are; then the new ones, in
    // patch order, before the brace.
    let mut gone: Vec<&String> = before
        .fixtures()
        .keys()
        .filter(|f| !to.fixtures().contains_key(*f))
        .collect();
    gone.sort();
    for fixture in gone {
        splice(Key::Fixture(fixture), None, None)?;
    }
    for fixture in to.fixtures_by_patch() {
        if let Some(was) = before.fixtures().get(fixture.name())
            && was != fixture
        {
            let wanted = format!("  {}", Dsl(fixture));
            splice(Key::Fixture(fixture.name()), Some(wanted), None)?;
        }
    }
    for fixture in to.fixtures_by_patch() {
        if !before.fixtures().contains_key(fixture.name()) {
            let wanted = format!("  {}", Dsl(fixture));
            let given = notes
                .fixture_comments
                .get(fixture.name())
                .map(|comment| format!("{wanted}  {comment}\n"));
            splice(Key::Fixture(fixture.name()), Some(wanted), given)?;
        }
    }
    for (point, was) in before.focus_points() {
        let now = to.focus_points().get(point);
        if now != Some(was) {
            splice(Key::Focus(point), now.map(|p| focus_line(point, p)), None)?;
        }
    }
    for (point, value) in to.focus_points() {
        if !before.focus_points().contains_key(point) {
            splice(Key::Focus(point), Some(focus_line(point, value)), None)?;
        }
    }
    if !notes.trailing_lines.is_empty() {
        out = with_comment_lines(&out, name, &notes.trailing_lines)?;
    }
    read_back(text, &out, name, to)
}

/// `text` with `lines`, each a comment, before the closing brace of the
/// venue `name`.
fn with_comment_lines(text: &str, name: &str, lines: &[String]) -> Result<String, OpError> {
    if let Some(line) = lines
        .iter()
        .find(|l| !matches!(l.trim_start().chars().next(), Some('#') | Some('/')))
    {
        return Err(OpError::Mismatched(format!(
            "a line written beside a venue's entries must be a comment: {line}"
        )));
    }
    let all: Vec<&str> = text.split_inclusive('\n').collect();
    let block = block(&all, name)?;
    let mut out: String = all[..block.close].concat();
    if !out.ends_with('\n') {
        out.push('\n');
    }
    for line in lines {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str(&all[block.close..].concat());
    Ok(out)
}

/// A new venue file that says `venue`, as mtrack writes one: what a
/// service that makes one where there was none writes. Refused when it
/// does not read back as `venue`.
pub fn new_file(venue: &Venue) -> Result<String, OpError> {
    let text = format!("{}\n", Dsl(venue));
    let read = read(&text)?;
    if read.len() != 1 || read.get(venue.name()) != Some(venue) {
        return Err(OpError::NotAsMeant(venue.name().to_string()));
    }
    Ok(text)
}

/// A new venue file `name` holding the fixtures a profile once patched
/// inline (`dmx.lighting.fixtures`: each fixture's name, and its type and
/// patch as `"<type> @ <universe>:<address>"`), which `mtrack migrate` moves
/// into a venue. Refused, naming the fixture, for one whose patch does not
/// read as a venue line.
pub fn from_inline_fixtures(
    name: &str,
    fixtures: &std::collections::BTreeMap<String, String>,
) -> Result<String, OpError> {
    let mut read = HashMap::new();
    for (fixture, patch) in fixtures {
        let line = format!("venue \"_\" {{\n  fixture \"{fixture}\" {patch}\n}}\n");
        let found = parse_venues(&line)
            .ok()
            .and_then(|mut v| v.remove("_"))
            .and_then(|v| v.fixtures().get(fixture).cloned())
            .filter(|_| !patch.contains('\n') && !fixture.contains('"'))
            .ok_or_else(|| {
                OpError::Mismatched(format!(
                    "the inline fixture \"{fixture}\" is patched as \"{patch}\", which does not \
                     read as \"<type> @ <universe>:<address>\""
                ))
            })?;
        read.insert(fixture.clone(), found);
    }
    new_file(&Venue::new(name.to_string(), read))
}

/// `text` put as the whole file of the venue `name`, as a text editor saves
/// it: the text, when mtrack would take it ([`checked`]) and it is a file of
/// that one venue and nothing else, as a venue mtrack edits must be
/// ([`files::alone`]); else what is wrong with it.
pub fn put(text: &str, name: &str) -> Result<String, Vec<String>> {
    files::alone(Kind::Venue, name, text).map_err(|e| vec![e])?;
    checked(text).map(|_| text.to_string())
}

/// `text` read as a venue file, as the loader reads one, unchecked: its
/// venues by name.
pub fn read(text: &str) -> Result<HashMap<String, Venue>, OpError> {
    parse_venues(text).map_err(|e| OpError::Unreadable(e.to_string()))
}

/// The venues `text` declares, when mtrack would take them as a save: read
/// as the loader reads them, and each fixture patched in a universe and at
/// an address that exist (both from 1), as the venue editor holds its rows
/// to. The loader itself only warns of address 0, whose first channel is
/// never sent. What is wrong with it, when it would not.
pub fn checked(text: &str) -> Result<HashMap<String, Venue>, Vec<String>> {
    let venues = read(text).map_err(|e| vec![e.to_string()])?;
    let mut wrong = Vec::new();
    let mut names: Vec<&String> = venues.keys().collect();
    names.sort();
    for name in names {
        let venue = &venues[name];
        for fixture in venue.fixtures_by_patch() {
            if fixture.universe() == 0 {
                wrong.push(format!(
                    "venue \"{name}\": fixture \"{}\": universe must be 1 or more",
                    fixture.name()
                ));
            }
            if fixture.start_channel() == 0 {
                wrong.push(format!(
                    "venue \"{name}\": fixture \"{}\": start channel must be 1 or more",
                    fixture.name()
                ));
            }
        }
    }
    if wrong.is_empty() {
        Ok(venues)
    } else {
        Err(wrong)
    }
}

/// Whether a venue uses what only a `.venue` file may say: where it was
/// imported from, focus points, or a fixture's position, rotation, beam
/// angle or GDTF mode. A `.light` holding such a venue is skipped by the
/// loader, so a save of one moves it to a `.venue`.
pub fn needs_venue_file(venue: &Venue) -> bool {
    venue.source().is_some()
        || !venue.focus_points().is_empty()
        || venue.fixtures().values().any(|f| {
            f.position().is_some()
                || f.rotation().is_some()
                || f.mode().is_some()
                || f.beam_angle().is_some()
        })
}

/// Whether venue text needs a `.venue` file ([`needs_venue_file`]).
pub fn text_needs_venue_file(text: &str) -> Result<bool, OpError> {
    Ok(read(text)?.values().any(needs_venue_file))
}

/// `venue` with these fixtures and focus points, its source as it is.
fn with_parts(
    venue: &Venue,
    fixtures: HashMap<String, Fixture>,
    points: std::collections::BTreeMap<String, Vec3>,
) -> Venue {
    Venue::new(venue.name().to_string(), fixtures)
        .with_focus_points(points)
        .with_source(venue.source().cloned())
}

/// The venue `name` as `text` declares it.
fn venue_in(text: &str, name: &str) -> Result<Venue, OpError> {
    read(text)?
        .remove(name)
        .ok_or_else(|| OpError::NoVenue(name.to_string()))
}

/// `after`, when it reads back as `meant` for the venue `name` and as
/// `before` for the file's every other venue.
fn read_back(before: &str, after: &str, name: &str, meant: &Venue) -> Result<String, OpError> {
    let not_as_meant = || OpError::NotAsMeant(name.to_string());
    let mut was = read(before)?;
    let mut now = parse_venues(after).map_err(|_| not_as_meant())?;
    if now.remove(name).as_ref() != Some(meant) {
        return Err(not_as_meant());
    }
    was.remove(name);
    if now != was {
        return Err(not_as_meant());
    }
    Ok(after.to_string())
}

fn focus_line(point: &str, at: &Vec3) -> String {
    format!("  focus \"{point}\" {}", fmt_vec3(at))
}

fn source_line(source: &VenueSource) -> String {
    format!(
        "  imported from mvr(\"{}\") origin {}",
        source.mvr,
        fmt_vec3(&source.origin)
    )
}

/// An entry an operation names.
#[derive(Clone, Copy, PartialEq)]
enum Key<'a> {
    Fixture(&'a str),
    Focus(&'a str),
    Source,
}

/// One entry of a venue block, by its lines.
struct Entry {
    kind: EntryKind,
    /// The quoted name after `fixture` / `focus`; empty for the source line.
    name: String,
    start: usize,
    /// One past the last line.
    end: usize,
}

#[derive(PartialEq, Clone, Copy)]
enum EntryKind {
    Fixture,
    Focus,
    Source,
}

impl Entry {
    fn is(&self, key: Key<'_>) -> bool {
        match key {
            Key::Fixture(name) => self.kind == EntryKind::Fixture && self.name == name,
            Key::Focus(name) => self.kind == EntryKind::Focus && self.name == name,
            Key::Source => self.kind == EntryKind::Source,
        }
    }
}

/// A venue's block: its opening and closing lines, and its entries.
struct Block {
    open: usize,
    close: usize,
    entries: Vec<Entry>,
}

/// The text before a `#` or `//` that is outside quotes, and the comment
/// from there on.
fn split_comment(line: &str) -> (&str, Option<&str>) {
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '#' if !quoted => return (&line[..i], Some(&line[i..])),
            '/' if !quoted && line[i..].starts_with("//") => return (&line[..i], Some(&line[i..])),
            _ => {}
        }
    }
    (line, None)
}

fn entry_kind(code: &str) -> Option<EntryKind> {
    let t = code.trim_start();
    let word = t.split(|c: char| c.is_whitespace() || c == '"').next()?;
    match word {
        "fixture" => Some(EntryKind::Fixture),
        "focus" => Some(EntryKind::Focus),
        "imported" => Some(EntryKind::Source),
        _ => None,
    }
}

fn quoted_name(code: &str) -> String {
    let mut parts = code.splitn(3, '"');
    parts.next();
    parts.next().unwrap_or_default().to_string()
}

/// The line that opens venue `name`'s block: the first that starts (after
/// its indent) with `venue "<name>"` and holds its `{`. With it, the
/// length of that `venue "<name>"`.
fn header_line(lines: &[&str], name: &str) -> Option<(usize, usize)> {
    let header = format!("venue \"{name}\"");
    lines
        .iter()
        .position(|l| l.trim_start().starts_with(&header) && l.contains('{'))
        .map(|at| (at, header.len()))
}

/// The block of venue `name` in `lines`, entry by entry.
fn block(lines: &[&str], name: &str) -> Result<Block, OpError> {
    let unplaceable = |why: String| OpError::Unplaceable(name.to_string(), why);
    let (open, _) = header_line(lines, name).ok_or_else(|| OpError::NoVenue(name.to_string()))?;
    if lines[open].trim_end().ends_with('}') {
        return Err(unplaceable("its block is written on one line".to_string()));
    }
    let close = lines[open + 1..]
        .iter()
        .position(|l| l.trim() == "}")
        .map(|i| i + open + 1)
        .ok_or_else(|| unplaceable("its closing brace is not on a line of its own".to_string()))?;
    let mut entries: Vec<Entry> = Vec::new();
    for (i, line) in lines.iter().enumerate().take(close).skip(open + 1) {
        let (code, _) = split_comment(line);
        if code.trim().is_empty() {
            continue;
        }
        match entry_kind(code) {
            Some(kind) => entries.push(Entry {
                kind,
                name: if kind == EntryKind::Source {
                    String::new()
                } else {
                    quoted_name(code)
                },
                start: i,
                end: i + 1,
            }),
            // A continuation of the entry above (wrapped onto more lines).
            None => match entries.last_mut() {
                Some(last) if last.end == i => last.end = i + 1,
                _ => {
                    return Err(unplaceable(format!(
                        "line {} is not a fixture, focus point or source line",
                        i + 1
                    )));
                }
            },
        }
    }
    Ok(Block {
        open,
        close,
        entries,
    })
}

/// An entry's text as the writer would state it, so a hand-written entry
/// with the same content (fields in another order, wrapped) reads as
/// unchanged. The text itself when it does not parse alone.
fn canonical(code: &str) -> String {
    let mini = format!("venue \"_\" {{\n{code}\n}}\n");
    let Some(venue) = parse_venues(&mini).ok().and_then(|mut v| v.remove("_")) else {
        return code.to_string();
    };
    if let Some(f) = venue.fixtures().values().next() {
        return format!("  {}", Dsl(f));
    }
    if let Some(source) = venue.source() {
        return source_line(source);
    }
    match venue.focus_points().iter().next() {
        Some((n, p)) => focus_line(n, p),
        None => code.to_string(),
    }
}

/// What [`set_entry`] made: the new text, and the entry it replaced or
/// took out, as written, with the line it started on.
struct Set {
    text: String,
    old: Option<(String, usize)>,
}

/// `text` with the entry `key` of venue `venue` made `wanted` (a line as
/// mtrack writes it, no newline), or taken out (`None`). `given` is an
/// inverse's: the entry's own text, written as it is. `line` is where an
/// entry the venue does not have goes, when not before the closing brace.
fn set_entry(
    text: &str,
    venue: &str,
    key: Key<'_>,
    wanted: Option<String>,
    given: Option<&str>,
    line: Option<usize>,
) -> Result<Set, OpError> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let block = block(&lines, venue)?;
    let normal = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let with_newline = |s: &str| {
        if s.ends_with('\n') {
            s.to_string()
        } else {
            format!("{s}\n")
        }
    };
    let found = block.entries.iter().find(|e| e.is(key));
    let mut out = String::with_capacity(text.len() + 128);
    let old = match (found, wanted) {
        (Some(entry), wanted) => {
            let span = &lines[entry.start..entry.end];
            let written = span.concat();
            out.push_str(&lines[..entry.start].concat());
            if let Some(wanted) = wanted {
                let code: String = span
                    .iter()
                    .map(|l| split_comment(l.trim_end_matches(['\n', '\r'])).0)
                    .collect::<Vec<_>>()
                    .join(" ");
                match given {
                    Some(given) => out.push_str(&with_newline(given)),
                    // Unchanged: its bytes stay.
                    None if normal(&canonical(&code)) == normal(&wanted) => out.push_str(&written),
                    None => {
                        out.push_str(&wanted);
                        // Every line of a wrapped entry may carry a trailing
                        // comment; all are kept, in order.
                        let comments: Vec<&str> = span
                            .iter()
                            .filter_map(|l| split_comment(l.trim_end_matches(['\n', '\r'])).1)
                            .map(str::trim_end)
                            .collect();
                        if !comments.is_empty() {
                            out.push_str("  ");
                            out.push_str(&comments.join("  "));
                        }
                        out.push('\n');
                    }
                }
            }
            if !out.ends_with('\n') && entry.end < lines.len() {
                out.push('\n');
            }
            out.push_str(&lines[entry.end..].concat());
            Some((written, entry.start))
        }
        (None, Some(wanted)) => {
            let at = match (line, key) {
                (Some(at), _) if at > block.open && at <= block.close => at,
                (Some(at), _) => {
                    return Err(OpError::Unplaceable(
                        venue.to_string(),
                        format!("line {} is not inside its block", at + 1),
                    ));
                }
                (None, Key::Source) => block.open + 1,
                (None, _) => block.close,
            };
            out.push_str(&lines[..at].concat());
            if !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&with_newline(given.unwrap_or(&wanted)));
            out.push_str(&lines[at..].concat());
            None
        }
        (None, None) => {
            out.push_str(text);
            None
        }
    };
    Ok(Set { text: out, old })
}

/// `text` with the fixture `fixture` of venue `venue` retyped `from` to
/// `to`: the type as its line writes it changed in place, every other
/// byte of the entry kept, when it is written as mtrack writes a type;
/// else the line as mtrack writes `retyped`, its comments kept.
fn set_type(
    text: &mut String,
    venue: &str,
    fixture: &str,
    from: &str,
    to: &str,
    retyped: &Fixture,
) -> Result<(), OpError> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let block = block(&lines, venue)?;
    let entry = block
        .entries
        .iter()
        .find(|e| e.is(Key::Fixture(fixture)))
        .ok_or_else(|| OpError::NotAsMeant(venue.to_string()))?;
    let first = lines[entry.start];
    let head = format!("fixture \"{fixture}\" ");
    let reference = |t: &str| crate::lighting::types::fmt_type_reference(t);
    let at = first.find(&head).map(|i| i + head.len());
    let in_place = at.and_then(|at| {
        let old = reference(from);
        first[at..].starts_with(&old).then(|| {
            format!(
                "{}{}{}",
                &first[..at],
                reference(to),
                &first[at + old.len()..]
            )
        })
    });
    let set = match in_place {
        Some(line) => {
            let mut given: String = line;
            given.push_str(&lines[entry.start + 1..entry.end].concat());
            set_entry(
                text,
                venue,
                Key::Fixture(fixture),
                Some(String::new()),
                Some(&given),
                None,
            )?
        }
        None => set_entry(
            text,
            venue,
            Key::Fixture(fixture),
            Some(format!("  {}", Dsl(retyped))),
            None,
            None,
        )?,
    };
    *text = set.text;
    Ok(())
}

/// `text` with the venue `from` named `to`: the name in its opening line;
/// everything else kept. Refused when `to` is another venue's in the file.
fn renamed(text: &str, from: &str, to: &str) -> Result<String, OpError> {
    let mut venues = read(text)?;
    let venue = venues
        .remove(from)
        .ok_or_else(|| OpError::NoVenue(from.to_string()))?;
    if from != to && venues.contains_key(to) {
        return Err(OpError::Taken(to.to_string()));
    }
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let (at, header) =
        header_line(&lines, from).ok_or_else(|| OpError::NoVenue(from.to_string()))?;
    let line = lines[at];
    let indent = line.len() - line.trim_start().len();
    let rest = &line[indent + header..];
    let mut out = String::with_capacity(text.len() + to.len());
    for (i, l) in lines.iter().enumerate() {
        if i == at {
            out.push_str(&format!("{}venue \"{to}\"{rest}", &line[..indent]));
        } else {
            out.push_str(l);
        }
    }
    let meant = Venue::new(to.to_string(), venue.fixtures().clone())
        .with_focus_points(venue.focus_points().clone())
        .with_source(venue.source().cloned());
    let mut now = parse_venues(&out).map_err(|_| OpError::NotAsMeant(to.to_string()))?;
    if now.remove(to).as_ref() != Some(&meant) || now != venues {
        return Err(OpError::NotAsMeant(to.to_string()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
