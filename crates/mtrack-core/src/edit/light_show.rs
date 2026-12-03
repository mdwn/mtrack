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
//! A light show's operations: a show added or taken out; a sequence defined,
//! renamed, its parameters and length set, or taken out; a cue of a show or
//! a sequence added, moved or taken out; an effect, a layer command or a
//! sequence reference of a cue added, changed or taken out; the file's
//! palette edited as mtrack's editor edits it; its tempo set; and the whole
//! file put, as its text puts it.
//! Each works on a `.light` file's
//! [`Document`], which keeps the file as it was written, so that what
//! [`writer::write_over`] gives back differs from the file only in the lines
//! the operation changed; and each answers its inverse, which, applied to the
//! result, gives back the document it was applied to, comments and all.
//!
//! An operation names a show by its place among the file's shows, a
//! sequence by its place among the sequences the file defines, the cues it
//! works on by [`Timeline`], a cue by its place among those cues as
//! written, and an effect, a command or a
//! sequence reference by its place among the cue's effects, commands or
//! references. [`Applied::moved`] says how an operation moved
//! the places after it, for whoever keeps its own names for them.
//!
//! What an operation does not do is decide whether the file still plays:
//! [`checked`] says that, by the parser the player loads it with.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::lighting::effects::LayerSet;
use crate::lighting::parser::document::{
    Cue, CueEffect, CueLine, Document, DocumentItem, LayerCommand, LightShow, PaletteSection,
    Sequence, SequenceArg, SequenceRef, TempoSection, Timestamp,
};
use crate::lighting::parser::edit::EffectEdit;
use crate::lighting::parser::palette_edit::{
    PaletteContainer, PaletteEdit, PaletteEditCode, PaletteEditError,
};
use crate::lighting::parser::writer;

use super::Operation;

/// The light show's operations, by name.
pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "light_show.insert_cue",
        area: "light_show",
    },
    Operation {
        name: "light_show.remove_cue",
        area: "light_show",
    },
    Operation {
        name: "light_show.set_cue_time",
        area: "light_show",
    },
    Operation {
        name: "light_show.insert_effect",
        area: "light_show",
    },
    Operation {
        name: "light_show.remove_effect",
        area: "light_show",
    },
    Operation {
        name: "light_show.replace_effect",
        area: "light_show",
    },
    Operation {
        name: "light_show.edit_effect",
        area: "light_show",
    },
    Operation {
        name: "light_show.insert_command",
        area: "light_show",
    },
    Operation {
        name: "light_show.remove_command",
        area: "light_show",
    },
    Operation {
        name: "light_show.replace_command",
        area: "light_show",
    },
    Operation {
        name: "light_show.insert_sequence",
        area: "light_show",
    },
    Operation {
        name: "light_show.remove_sequence",
        area: "light_show",
    },
    Operation {
        name: "light_show.replace_sequence",
        area: "light_show",
    },
    Operation {
        name: "light_show.edit_palette",
        area: "light_show",
    },
    Operation {
        name: "light_show.set_palette",
        area: "light_show",
    },
    Operation {
        name: "light_show.set_tempo",
        area: "light_show",
    },
    Operation {
        name: "light_show.insert_show",
        area: "light_show",
    },
    Operation {
        name: "light_show.remove_show",
        area: "light_show",
    },
    Operation {
        name: "light_show.set_document",
        area: "light_show",
    },
    Operation {
        name: "light_show.define_sequence",
        area: "light_show",
    },
    Operation {
        name: "light_show.undefine_sequence",
        area: "light_show",
    },
    Operation {
        name: "light_show.rename_sequence",
        area: "light_show",
    },
    Operation {
        name: "light_show.set_sequence_head",
        area: "light_show",
    },
    Operation {
        name: "light_show.set_cue_measures",
        area: "light_show",
    },
];

/// The cues an operation works on: a show's, or a sequence's the file
/// defines, each by its place among the file's shows or sequences. A show's
/// is written as its place alone (`0`), a sequence's as `{"sequence": 0}`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(untagged)]
pub enum Timeline {
    Show(usize),
    Sequence { sequence: usize },
}

/// One edit of a light show's file.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum LightShowOp {
    /// `cue` put at place `at` among the show's cues (at the end, when `at`
    /// is their number).
    InsertCue {
        #[serde(alias = "show")]
        on: Timeline,
        at: usize,
        cue: Cue,
    },
    /// The cue at place `cue` taken out, with what was written with it.
    RemoveCue {
        #[serde(alias = "show")]
        on: Timeline,
        cue: usize,
    },
    /// The cue's time made `timestamp`. Its place among the cues as written
    /// stays: the player plays cues by their times.
    SetCueTime {
        #[serde(alias = "show")]
        on: Timeline,
        cue: usize,
        timestamp: Timestamp,
    },
    /// `effect` put at place `at` among the cue's effects. `line` is where
    /// among all the cue's lines, as written, it goes: by the inverse of a
    /// removal, which puts it back where it was; without one, after the
    /// effect before it, or first.
    InsertEffect {
        #[serde(alias = "show")]
        on: Timeline,
        cue: usize,
        at: usize,
        effect: CueEffect,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<usize>,
    },
    /// The effect at place `effect` taken out, with its comments.
    RemoveEffect {
        #[serde(alias = "show")]
        on: Timeline,
        cue: usize,
        effect: usize,
    },
    /// The effect at place `effect` made `with`, whole.
    ReplaceEffect {
        #[serde(alias = "show")]
        on: Timeline,
        cue: usize,
        effect: usize,
        with: CueEffect,
    },
    /// The effect at place `effect` changed by `edit`, as a form changes it
    /// ([`CueEffect::edited`]).
    EditEffect {
        #[serde(alias = "show")]
        on: Timeline,
        cue: usize,
        effect: usize,
        edit: EffectEdit,
    },
    /// `command` (`clear()`, `freeze(…)`, …) put at place `at` among the
    /// cue's layer commands; `line` as for [`LightShowOp::InsertEffect`].
    InsertCommand {
        #[serde(alias = "show")]
        on: Timeline,
        cue: usize,
        at: usize,
        command: LayerCommand,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<usize>,
    },
    /// The layer command at place `command` taken out, with its comments.
    RemoveCommand {
        #[serde(alias = "show")]
        on: Timeline,
        cue: usize,
        command: usize,
    },
    /// The layer command at place `command` made `with`, whole.
    ReplaceCommand {
        #[serde(alias = "show")]
        on: Timeline,
        cue: usize,
        command: usize,
        with: LayerCommand,
    },
    /// `sequence`, a reference that starts a sequence (or, with `stop`,
    /// stops one), put at place `at` among the cue's references; `line` as
    /// for [`LightShowOp::InsertEffect`].
    InsertSequence {
        #[serde(alias = "show")]
        on: Timeline,
        cue: usize,
        at: usize,
        sequence: SequenceRef,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<usize>,
    },
    /// The sequence reference at place `sequence` taken out, with its
    /// comments.
    RemoveSequence {
        #[serde(alias = "show")]
        on: Timeline,
        cue: usize,
        sequence: usize,
    },
    /// The sequence reference at place `sequence` made `with`, whole.
    ReplaceSequence {
        #[serde(alias = "show")]
        on: Timeline,
        cue: usize,
        sequence: usize,
        with: SequenceRef,
    },
    /// The file's palette edited as mtrack's editor edits it
    /// ([`Document::palette_edited`]): a slot added, recoloured, renamed
    /// (every reference to it with it) or taken out (refused while it is
    /// used). A rename is taken back by renaming back; the rest by
    /// [`LightShowOp::SetPalette`].
    EditPalette { edit: PaletteEdit },
    /// The file's `palette { }` block made `palette`, whole, comments and
    /// all (none takes the block out), at place `at` among the file's items
    /// when it keeps their order: what takes back a palette edit.
    SetPalette {
        #[serde(default)]
        palette: Option<PaletteSection>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<usize>,
    },
    /// The file's `tempo { }` block made `tempo`, whole: its start, tempo,
    /// time signature and changes (none takes the block out, and the show's
    /// times are then a song's own tempo's, or seconds). At place `at`
    /// among the file's items when it keeps their order; else where a new
    /// block goes, after the file's includes. Whether the file still plays
    /// with it is [`checked`]'s to say.
    SetTempo {
        #[serde(default)]
        tempo: Option<TempoSection>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<usize>,
    },
    /// `show` put at place `at` among the file's shows. `item` is where
    /// among all the file's items, as written, it goes: by the inverse of a
    /// removal, which puts it back where it was; without one, after the
    /// show before it, or for the first, just before the one that was
    /// first, or last of all in a file with none.
    InsertShow {
        at: usize,
        show: LightShow,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item: Option<usize>,
    },
    /// The show at place `show` taken out, its cues and comments with it.
    RemoveShow { show: usize },
    /// The whole file made `document`: what a file's text puts, read by
    /// [`document`](crate::lighting::parser::document::document) against
    /// the file's own path. Any place may have moved, and it says so
    /// ([`Moved::Everything`]).
    SetDocument { document: Box<Document> },
    /// `sequence` defined at place `at` among the file's sequences; `item`
    /// as for [`LightShowOp::InsertShow`], and without one a file's first
    /// sequence goes just before its first show, or last of all.
    DefineSequence {
        at: usize,
        sequence: Sequence,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item: Option<usize>,
    },
    /// The sequence defined at place `sequence` taken out, its cues and
    /// comments with it. What refers to it stays, and [`checked`] says the
    /// file no longer plays while anything does.
    UndefineSequence { sequence: usize },
    /// The sequence defined at place `sequence` called `to`, and every
    /// reference to it in the file with it. Refused when `to` is no name a
    /// file can write, or the file defines or refers to a sequence by it
    /// already, or another sequence of the file has the name it has now.
    RenameSequence { sequence: usize, to: String },
    /// The sequence's parameters and its `length:` made these (none, for
    /// either, takes it out).
    SetSequenceHead {
        sequence: usize,
        #[serde(default)]
        params: Option<Vec<SequenceArg>>,
        #[serde(default)]
        length: Option<String>,
    },
    /// The cue's measure numbering: `offset` the measures its `offset N
    /// measures` lines add up to (none takes them out), and
    /// `reset` whether it holds a `reset_measures`. The lines' own comments
    /// stay with the cue. `lines` is the order of all the cue's lines as
    /// written, when an inverse puts it back; without it, a line put in
    /// goes last (an offset before the reset) and the others keep theirs.
    SetCueMeasures {
        #[serde(alias = "show")]
        on: Timeline,
        cue: usize,
        #[serde(default)]
        offset: Option<u32>,
        #[serde(default)]
        reset: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<Vec<CueLine>>,
    },
}

impl LightShowOp {
    /// Its name in [`OPERATIONS`].
    pub fn name(&self) -> &'static str {
        match self {
            LightShowOp::InsertCue { .. } => "light_show.insert_cue",
            LightShowOp::RemoveCue { .. } => "light_show.remove_cue",
            LightShowOp::SetCueTime { .. } => "light_show.set_cue_time",
            LightShowOp::InsertEffect { .. } => "light_show.insert_effect",
            LightShowOp::RemoveEffect { .. } => "light_show.remove_effect",
            LightShowOp::ReplaceEffect { .. } => "light_show.replace_effect",
            LightShowOp::EditEffect { .. } => "light_show.edit_effect",
            LightShowOp::InsertCommand { .. } => "light_show.insert_command",
            LightShowOp::RemoveCommand { .. } => "light_show.remove_command",
            LightShowOp::ReplaceCommand { .. } => "light_show.replace_command",
            LightShowOp::InsertSequence { .. } => "light_show.insert_sequence",
            LightShowOp::RemoveSequence { .. } => "light_show.remove_sequence",
            LightShowOp::ReplaceSequence { .. } => "light_show.replace_sequence",
            LightShowOp::EditPalette { .. } => "light_show.edit_palette",
            LightShowOp::SetPalette { .. } => "light_show.set_palette",
            LightShowOp::SetTempo { .. } => "light_show.set_tempo",
            LightShowOp::InsertShow { .. } => "light_show.insert_show",
            LightShowOp::RemoveShow { .. } => "light_show.remove_show",
            LightShowOp::SetDocument { .. } => "light_show.set_document",
            LightShowOp::DefineSequence { .. } => "light_show.define_sequence",
            LightShowOp::UndefineSequence { .. } => "light_show.undefine_sequence",
            LightShowOp::RenameSequence { .. } => "light_show.rename_sequence",
            LightShowOp::SetSequenceHead { .. } => "light_show.set_sequence_head",
            LightShowOp::SetCueMeasures { .. } => "light_show.set_cue_measures",
        }
    }
}

/// How an operation moved the places after the one it changed.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "moved", rename_all = "snake_case")]
pub enum Moved {
    /// No place moved.
    Nothing,
    /// A cue was put at `at`: the show's cues from `at` on are one later.
    CueInserted { on: Timeline, at: usize },
    /// The cue at `at` was taken out: those after it are one earlier.
    CueRemoved { on: Timeline, at: usize },
    /// An effect was put at `at` in the cue: those from `at` on are one later.
    EffectInserted { on: Timeline, cue: usize, at: usize },
    /// The effect at `at` was taken out: those after it are one earlier.
    EffectRemoved { on: Timeline, cue: usize, at: usize },
    /// A layer command was put at `at` in the cue.
    CommandInserted { on: Timeline, cue: usize, at: usize },
    /// The layer command at `at` was taken out.
    CommandRemoved { on: Timeline, cue: usize, at: usize },
    /// A sequence reference was put at `at` in the cue.
    SequenceInserted { on: Timeline, cue: usize, at: usize },
    /// The sequence reference at `at` was taken out.
    SequenceRemoved { on: Timeline, cue: usize, at: usize },
    /// A show was put at `at`: the file's shows from `at` on are one later.
    ShowInserted { at: usize },
    /// The show at `at` was taken out: those after it are one earlier.
    ShowRemoved { at: usize },
    /// A sequence was defined at `at`: the file's sequences from `at` on
    /// are one later.
    SequenceDefined { at: usize },
    /// The sequence defined at `at` was taken out: those after it are one
    /// earlier.
    SequenceUndefined { at: usize },
    /// The file was put whole: any place may have moved, and whoever keeps
    /// its own names for them gives them again.
    Everything,
}

/// What applying an operation did.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Applied {
    /// The operation that takes it back, applied to the document as it now is.
    pub inverse: LightShowOp,
    pub moved: Moved,
}

/// Why an operation could not be applied.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OpError {
    #[error("the file has no show {0}")]
    NoShow(usize),
    #[error("a show cannot go at {0}: the file has fewer shows than that")]
    ShowOutOfRange(usize),
    #[error("the file defines no sequence {0}")]
    NoDefinition(usize),
    #[error("a sequence cannot be defined at {0}: the file defines fewer than that")]
    DefinitionOutOfRange(usize),
    #[error("{0:?} is not a name a sequence can have")]
    BadName(String),
    #[error("the file has a sequence called {0:?} already")]
    NameTaken(String),
    #[error("the file refers to a sequence called {0:?} already")]
    NameReferenced(String),
    #[error("the file defines more than one sequence called {0:?}")]
    NameTwice(String),
    #[error("the show has no cue {0}")]
    NoCue(usize),
    #[error("the cue has no effect {0}")]
    NoEffect(usize),
    #[error("a cue cannot go at {0}: the show has fewer cues than that")]
    CueOutOfRange(usize),
    #[error("an effect cannot go at {0}: the cue has fewer effects than that")]
    EffectOutOfRange(usize),
    #[error("the cue has no layer command {0}")]
    NoCommand(usize),
    #[error("a layer command cannot go at {0}: the cue has fewer than that")]
    CommandOutOfRange(usize),
    #[error("the cue has no sequence reference {0}")]
    NoSequence(usize),
    #[error("a sequence reference cannot go at {0}: the cue has fewer than that")]
    SequenceOutOfRange(usize),
    /// A palette edit refused, and why ([`PaletteEditError`]), in words.
    #[error("{0}")]
    Palette(String),
}

/// A palette edit's refusal in words: for a slot in use, where.
fn refusal(error: &PaletteEditError) -> String {
    let slot = &error.slot;
    match error.code {
        PaletteEditCode::BadName => format!("{slot} is not a name a palette slot can have"),
        PaletteEditCode::BadColor => format!("that is not a colour mtrack reads, for {slot}"),
        PaletteEditCode::Exists => format!("the palette has a slot {slot} already"),
        PaletteEditCode::Unknown => format!("the palette has no slot {slot}"),
        PaletteEditCode::InUse => {
            let uses: Vec<String> = error
                .uses
                .iter()
                .map(|u| {
                    let container = match u.container {
                        PaletteContainer::Show => "show",
                        PaletteContainer::Sequence => "sequence",
                    };
                    match &u.at {
                        Some(at) => format!("{container} \"{}\" at {at} ({})", u.name, u.param),
                        None => format!("{container} \"{}\" ({})", u.name, u.param),
                    }
                })
                .collect();
            format!("{slot} is still used: {}", uses.join("; "))
        }
    }
}

/// Where among the file's items its palette is, when it keeps their order.
fn palette_item(document: &Document) -> Option<usize> {
    item(document, DocumentItem::Palette)
}

/// Where among the file's items its `kind`, when it keeps their order.
fn item(document: &Document, kind: DocumentItem) -> Option<usize> {
    document.items.as_ref()?.iter().position(|i| *i == kind)
}

/// The file's one item of `kind` among its items, when it keeps their
/// order: at `at` when the file `has` it (where it was), else after the
/// leading items of `before` (where the writer puts one a file never had);
/// taken out when it has none.
fn place_item(
    document: &mut Document,
    kind: DocumentItem,
    has: bool,
    at: Option<usize>,
    before: &[DocumentItem],
) {
    if let Some(items) = document.items.as_mut() {
        items.retain(|i| *i != kind);
        if has {
            let place = at
                .filter(|a| *a <= items.len())
                .unwrap_or_else(|| items.iter().take_while(|i| before.contains(i)).count());
            items.insert(place, kind);
        }
    }
}

/// Applies `op` to `document`, answering its inverse and what it moved. A
/// document `op` cannot be applied to is left as it was.
pub fn apply(document: &mut Document, op: &LightShowOp) -> Result<Applied, OpError> {
    match op.clone() {
        LightShowOp::InsertCue { on, at, cue } => {
            let cues = &mut cues_mut(document, on)?;
            if at > cues.len() {
                return Err(OpError::CueOutOfRange(at));
            }
            cues.insert(at, cue);
            Ok(Applied {
                inverse: LightShowOp::RemoveCue { on, cue: at },
                moved: Moved::CueInserted { on, at },
            })
        }
        LightShowOp::RemoveCue { on, cue } => {
            let cues = &mut cues_mut(document, on)?;
            if cue >= cues.len() {
                return Err(OpError::NoCue(cue));
            }
            let gone = cues.remove(cue);
            Ok(Applied {
                inverse: LightShowOp::InsertCue {
                    on,
                    at: cue,
                    cue: gone,
                },
                moved: Moved::CueRemoved { on, at: cue },
            })
        }
        LightShowOp::SetCueTime { on, cue, timestamp } => {
            let found = cue_mut(document, on, cue)?;
            let was = std::mem::replace(&mut found.timestamp, timestamp);
            Ok(Applied {
                inverse: LightShowOp::SetCueTime {
                    on,
                    cue,
                    timestamp: was,
                },
                moved: Moved::Nothing,
            })
        }
        LightShowOp::InsertEffect {
            on,
            cue,
            at,
            effect,
            line,
        } => {
            let found = cue_mut(document, on, cue)?;
            if at > found.effects.len() {
                return Err(OpError::EffectOutOfRange(at));
            }
            let lines = found.lines.as_mut();
            insert_lined(&mut found.effects, lines, CueLine::Effect, at, effect, line);
            Ok(Applied {
                inverse: LightShowOp::RemoveEffect {
                    on,
                    cue,
                    effect: at,
                },
                moved: Moved::EffectInserted { on, cue, at },
            })
        }
        LightShowOp::RemoveEffect { on, cue, effect } => {
            let found = cue_mut(document, on, cue)?;
            if effect >= found.effects.len() {
                return Err(OpError::NoEffect(effect));
            }
            let lines = found.lines.as_mut();
            let (gone, line) = remove_lined(&mut found.effects, lines, CueLine::Effect, effect);
            Ok(Applied {
                inverse: LightShowOp::InsertEffect {
                    on,
                    cue,
                    at: effect,
                    effect: gone,
                    line,
                },
                moved: Moved::EffectRemoved {
                    on,
                    cue,
                    at: effect,
                },
            })
        }
        LightShowOp::ReplaceEffect {
            on,
            cue,
            effect,
            with,
        } => {
            let found = effect_mut(document, on, cue, effect)?;
            let was = std::mem::replace(found, with);
            Ok(Applied {
                inverse: LightShowOp::ReplaceEffect {
                    on,
                    cue,
                    effect,
                    with: was,
                },
                moved: Moved::Nothing,
            })
        }
        LightShowOp::EditEffect {
            on,
            cue,
            effect,
            edit,
        } => {
            let found = effect_mut(document, on, cue, effect)?;
            let next = found.edited(&edit);
            let was = std::mem::replace(found, next);
            Ok(Applied {
                inverse: LightShowOp::ReplaceEffect {
                    on,
                    cue,
                    effect,
                    with: was,
                },
                moved: Moved::Nothing,
            })
        }
        LightShowOp::InsertCommand {
            on,
            cue,
            at,
            command,
            line,
        } => {
            let found = cue_mut(document, on, cue)?;
            if at > found.commands.len() {
                return Err(OpError::CommandOutOfRange(at));
            }
            let lines = found.lines.as_mut();
            insert_lined(
                &mut found.commands,
                lines,
                CueLine::Command,
                at,
                command,
                line,
            );
            Ok(Applied {
                inverse: LightShowOp::RemoveCommand {
                    on,
                    cue,
                    command: at,
                },
                moved: Moved::CommandInserted { on, cue, at },
            })
        }
        LightShowOp::RemoveCommand { on, cue, command } => {
            let found = cue_mut(document, on, cue)?;
            if command >= found.commands.len() {
                return Err(OpError::NoCommand(command));
            }
            let lines = found.lines.as_mut();
            let (gone, line) = remove_lined(&mut found.commands, lines, CueLine::Command, command);
            Ok(Applied {
                inverse: LightShowOp::InsertCommand {
                    on,
                    cue,
                    at: command,
                    command: gone,
                    line,
                },
                moved: Moved::CommandRemoved {
                    on,
                    cue,
                    at: command,
                },
            })
        }
        LightShowOp::ReplaceCommand {
            on,
            cue,
            command,
            with,
        } => {
            let found = cue_mut(document, on, cue)?
                .commands
                .get_mut(command)
                .ok_or(OpError::NoCommand(command))?;
            let was = std::mem::replace(found, with);
            Ok(Applied {
                inverse: LightShowOp::ReplaceCommand {
                    on,
                    cue,
                    command,
                    with: was,
                },
                moved: Moved::Nothing,
            })
        }
        LightShowOp::InsertSequence {
            on,
            cue,
            at,
            sequence,
            line,
        } => {
            let found = cue_mut(document, on, cue)?;
            if at > found.sequences.len() {
                return Err(OpError::SequenceOutOfRange(at));
            }
            let lines = found.lines.as_mut();
            insert_lined(
                &mut found.sequences,
                lines,
                CueLine::Reference,
                at,
                sequence,
                line,
            );
            Ok(Applied {
                inverse: LightShowOp::RemoveSequence {
                    on,
                    cue,
                    sequence: at,
                },
                moved: Moved::SequenceInserted { on, cue, at },
            })
        }
        LightShowOp::RemoveSequence { on, cue, sequence } => {
            let found = cue_mut(document, on, cue)?;
            if sequence >= found.sequences.len() {
                return Err(OpError::NoSequence(sequence));
            }
            let lines = found.lines.as_mut();
            let (gone, line) =
                remove_lined(&mut found.sequences, lines, CueLine::Reference, sequence);
            Ok(Applied {
                inverse: LightShowOp::InsertSequence {
                    on,
                    cue,
                    at: sequence,
                    sequence: gone,
                    line,
                },
                moved: Moved::SequenceRemoved {
                    on,
                    cue,
                    at: sequence,
                },
            })
        }
        LightShowOp::ReplaceSequence {
            on,
            cue,
            sequence,
            with,
        } => {
            let found = cue_mut(document, on, cue)?
                .sequences
                .get_mut(sequence)
                .ok_or(OpError::NoSequence(sequence))?;
            let was = std::mem::replace(found, with);
            Ok(Applied {
                inverse: LightShowOp::ReplaceSequence {
                    on,
                    cue,
                    sequence,
                    with: was,
                },
                moved: Moved::Nothing,
            })
        }
        LightShowOp::EditPalette { edit } => {
            let (was, at) = (document.palette.clone(), palette_item(document));
            let result = document.palette_edited(&edit);
            let Some(next) = result.document else {
                let why = result
                    .error
                    .as_ref()
                    .map(refusal)
                    .unwrap_or_else(|| "the palette could not be edited".to_string());
                return Err(OpError::Palette(why));
            };
            *document = next;
            let inverse = match edit {
                PaletteEdit::Rename { from, to } => LightShowOp::EditPalette {
                    edit: PaletteEdit::Rename { from: to, to: from },
                },
                _ => LightShowOp::SetPalette { palette: was, at },
            };
            Ok(Applied {
                inverse,
                moved: Moved::Nothing,
            })
        }
        LightShowOp::SetPalette { palette, at } => {
            let (was, was_at) = (document.palette.clone(), palette_item(document));
            let has = palette.is_some();
            document.palette = palette;
            place_item(
                document,
                DocumentItem::Palette,
                has,
                at,
                &[DocumentItem::Include, DocumentItem::Tempo],
            );
            Ok(Applied {
                inverse: LightShowOp::SetPalette {
                    palette: was,
                    at: was_at,
                },
                moved: Moved::Nothing,
            })
        }
        LightShowOp::SetTempo { tempo, at } => {
            let (was, was_at) = (document.tempo.clone(), item(document, DocumentItem::Tempo));
            let has = tempo.is_some();
            document.tempo = tempo;
            place_item(
                document,
                DocumentItem::Tempo,
                has,
                at,
                &[DocumentItem::Include],
            );
            Ok(Applied {
                inverse: LightShowOp::SetTempo {
                    tempo: was,
                    at: was_at,
                },
                moved: Moved::Nothing,
            })
        }
        LightShowOp::InsertShow { at, show, item } => {
            if at > document.shows.len() {
                return Err(OpError::ShowOutOfRange(at));
            }
            // A file's first show goes last, where the writer puts one.
            let item = item.or_else(|| {
                let items = document.items.as_ref()?;
                (!items.contains(&DocumentItem::Show)).then_some(items.len())
            });
            let items = document.items.as_mut();
            insert_lined(
                &mut document.shows,
                items,
                DocumentItem::Show,
                at,
                show,
                item,
            );
            Ok(Applied {
                inverse: LightShowOp::RemoveShow { show: at },
                moved: Moved::ShowInserted { at },
            })
        }
        LightShowOp::RemoveShow { show } => {
            if show >= document.shows.len() {
                return Err(OpError::NoShow(show));
            }
            let items = document.items.as_mut();
            let (gone, item) = remove_lined(&mut document.shows, items, DocumentItem::Show, show);
            Ok(Applied {
                inverse: LightShowOp::InsertShow {
                    at: show,
                    show: gone,
                    item,
                },
                moved: Moved::ShowRemoved { at: show },
            })
        }
        LightShowOp::SetDocument { document: put } => {
            let was = std::mem::replace(document, *put);
            Ok(Applied {
                inverse: LightShowOp::SetDocument {
                    document: Box::new(was),
                },
                moved: Moved::Everything,
            })
        }
        LightShowOp::DefineSequence { at, sequence, item } => {
            if at > document.sequences.len() {
                return Err(OpError::DefinitionOutOfRange(at));
            }
            // A file's first goes before its first show, or last.
            let item = item.or_else(|| {
                let items = document.items.as_ref()?;
                (!items.contains(&DocumentItem::Sequence)).then(|| {
                    items
                        .iter()
                        .position(|i| *i == DocumentItem::Show)
                        .unwrap_or(items.len())
                })
            });
            let items = document.items.as_mut();
            insert_lined(
                &mut document.sequences,
                items,
                DocumentItem::Sequence,
                at,
                sequence,
                item,
            );
            Ok(Applied {
                inverse: LightShowOp::UndefineSequence { sequence: at },
                moved: Moved::SequenceDefined { at },
            })
        }
        LightShowOp::UndefineSequence { sequence } => {
            if sequence >= document.sequences.len() {
                return Err(OpError::NoDefinition(sequence));
            }
            let items = document.items.as_mut();
            let (gone, item) = remove_lined(
                &mut document.sequences,
                items,
                DocumentItem::Sequence,
                sequence,
            );
            Ok(Applied {
                inverse: LightShowOp::DefineSequence {
                    at: sequence,
                    sequence: gone,
                    item,
                },
                moved: Moved::SequenceUndefined { at: sequence },
            })
        }
        LightShowOp::RenameSequence { sequence, to } => {
            let was = document
                .sequences
                .get(sequence)
                .ok_or(OpError::NoDefinition(sequence))?
                .name
                .clone();
            if to.trim().is_empty() || to.contains(['"', '\\', '\n', '\r']) {
                return Err(OpError::BadName(to));
            }
            if to != was {
                if document.sequences.iter().any(|s| s.name == to) {
                    return Err(OpError::NameTaken(to));
                }
                if references_mut(document).any(|r| r.name == to) {
                    return Err(OpError::NameReferenced(to));
                }
                if document.sequences.iter().filter(|s| s.name == was).count() > 1 {
                    return Err(OpError::NameTwice(was));
                }
                for reference in references_mut(document).filter(|r| r.name == was) {
                    reference.name = to.clone();
                }
                document.sequences[sequence].name = to;
            }
            Ok(Applied {
                inverse: LightShowOp::RenameSequence { sequence, to: was },
                moved: Moved::Nothing,
            })
        }
        LightShowOp::SetSequenceHead {
            sequence,
            params,
            length,
        } => {
            let found = document
                .sequences
                .get_mut(sequence)
                .ok_or(OpError::NoDefinition(sequence))?;
            let was_params = std::mem::replace(&mut found.params, params);
            let was_length = std::mem::replace(&mut found.length, length);
            Ok(Applied {
                inverse: LightShowOp::SetSequenceHead {
                    sequence,
                    params: was_params,
                    length: was_length,
                },
                moved: Moved::Nothing,
            })
        }
        LightShowOp::SetCueMeasures {
            on,
            cue,
            offset,
            reset,
            lines,
        } => {
            let found = cue_mut(document, on, cue)?;
            let was_offset = std::mem::replace(&mut found.offset_measures, offset);
            let was_reset = std::mem::replace(&mut found.reset_measures, reset.then_some(true));
            let was_lines = found.lines.clone();
            match lines {
                Some(lines) => found.lines = Some(lines),
                None => measure_lines(found),
            }
            Ok(Applied {
                inverse: LightShowOp::SetCueMeasures {
                    on,
                    cue,
                    offset: was_offset,
                    reset: was_reset == Some(true),
                    lines: was_lines,
                },
                moved: Moved::Nothing,
            })
        }
    }
}

/// Applies `ops` in turn, all or none: what one change made of several
/// operations ([`crate::edit::looks`]'s) does to the document. Answers the
/// operations that take it back, in the order they are applied; on a
/// refusal the document is left as it was, and the error says which
/// operation, by its place in `ops`, was refused.
pub fn apply_all(
    document: &mut Document,
    ops: &[LightShowOp],
) -> Result<Vec<LightShowOp>, (usize, OpError)> {
    let mut next = document.clone();
    let mut inverses = Vec::with_capacity(ops.len());
    for (at, op) in ops.iter().enumerate() {
        inverses.push(apply(&mut next, op).map_err(|e| (at, e))?.inverse);
    }
    *document = next;
    inverses.reverse();
    Ok(inverses)
}

/// The cue's `lines`, when it keeps them, holding as many offset and reset
/// lines as the writer writes for it now: the last of a kind taken out
/// while there are too many, a new one put last (an offset just before the
/// reset) while too few. An offset's lines are written as read while they
/// add up to its sum (or, taken out, as the comments they leave), else as
/// one; a reset taken out keeps its line for its comments.
fn measure_lines(cue: &mut Cue) {
    let read = cue.offsets.as_deref().unwrap_or_default();
    let sum: u64 = read.iter().map(|l| u64::from(l.measures)).sum();
    let offsets = match cue.offset_measures {
        Some(m) if read.is_empty() || sum != u64::from(m) => 1,
        _ => read.len(),
    };
    let reset = cue.reset_measures == Some(true)
        || cue.reset_comments_before.iter().flatten().next().is_some()
        || cue.reset_comment.as_deref().is_some_and(|c| !c.is_empty());
    let Some(lines) = cue.lines.as_mut() else {
        return;
    };
    for (kind, want) in [
        (CueLine::Offset, offsets),
        (CueLine::Reset, usize::from(reset)),
    ] {
        while lines.iter().filter(|k| **k == kind).count() > want {
            let last = lines.iter().rposition(|k| *k == kind).unwrap_or_default();
            lines.remove(last);
        }
        while lines.iter().filter(|k| **k == kind).count() < want {
            let at = match kind {
                CueLine::Offset => lines
                    .iter()
                    .position(|k| *k == CueLine::Reset)
                    .unwrap_or(lines.len()),
                _ => lines.len(),
            };
            lines.insert(at, kind);
        }
    }
}

/// `item` put at place `at` among `items`, and a line of `kind` for it
/// among the cue's `lines` (or the file's items) when it keeps them: at `line`, the inverse of
/// a removal putting it back where it was; else just after the one of its
/// kind before it, or for the first, just before the one that was first,
/// or first of all.
fn insert_lined<T, K: Copy + PartialEq>(
    items: &mut Vec<T>,
    lines: Option<&mut Vec<K>>,
    kind: K,
    at: usize,
    item: T,
    line: Option<usize>,
) {
    if let Some(lines) = lines {
        let place = line.filter(|l| *l <= lines.len()).unwrap_or_else(|| {
            match at.checked_sub(1) {
                Some(before) => nth_line(lines, kind, before).map(|l| l + 1),
                None => nth_line(lines, kind, 0),
            }
            .unwrap_or(0)
        });
        lines.insert(place, kind);
    }
    items.insert(at, item);
}

/// The item at place `n` of `items` taken out, with its line of `kind`
/// among the cue's `lines` (or the file's items): the item, and where its line was.
fn remove_lined<T, K: Copy + PartialEq>(
    items: &mut Vec<T>,
    lines: Option<&mut Vec<K>>,
    kind: K,
    n: usize,
) -> (T, Option<usize>) {
    let line = lines
        .and_then(|lines| nth_line(lines, kind, n).map(|l| (lines, l)))
        .map(|(lines, l)| {
            lines.remove(l);
            l
        });
    (items.remove(n), line)
}

/// A new cue at `timestamp`, with nothing under it.
pub fn new_cue(timestamp: Timestamp) -> Cue {
    Cue::at(timestamp)
}

/// A new show called `name`, with no cues.
pub fn new_show(name: &str) -> LightShow {
    LightShow::named(name)
}

/// A new sequence called `name`, with no parameters, length or cues.
pub fn new_sequence(name: &str) -> Sequence {
    Sequence::named(name)
}

/// `document`, an edit of the file `source` (empty for a new file),
/// written over it as its file ([`writer::write_over`]: only what the edit
/// changed is changed), when the player would load that file: parsed by
/// the parser the player loads shows with, against `layers` and the song's
/// tempo map `tempo`, its `include`s resolved beside `path`. What the
/// parser says when it would not.
pub fn checked(
    source: &str,
    document: &Document,
    layers: &LayerSet,
    path: Option<&Path>,
    tempo: Option<&crate::tempo::TempoMap>,
) -> Result<String, String> {
    let text = writer::write_over(source, path, document);
    crate::lighting::parser::parse_light_file(layers, &text, path, tempo)
        .map(|_| text)
        .map_err(|e| e.to_string())
}

/// Where among a cue's lines (or a file's items), as written, its `n`th of
/// `kind` is.
fn nth_line<K: PartialEq>(lines: &[K], kind: K, n: usize) -> Option<usize> {
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| **line == kind)
        .nth(n)
        .map(|(at, _)| at)
}

/// The cues of the show or the sequence `on` names.
fn cues_mut(document: &mut Document, on: Timeline) -> Result<&mut Vec<Cue>, OpError> {
    match on {
        Timeline::Show(show) => document
            .shows
            .get_mut(show)
            .map(|s| &mut s.cues)
            .ok_or(OpError::NoShow(show)),
        Timeline::Sequence { sequence } => document
            .sequences
            .get_mut(sequence)
            .map(|s| &mut s.cues)
            .ok_or(OpError::NoDefinition(sequence)),
    }
}

fn cue_mut(document: &mut Document, on: Timeline, cue: usize) -> Result<&mut Cue, OpError> {
    cues_mut(document, on)?
        .get_mut(cue)
        .ok_or(OpError::NoCue(cue))
}

fn effect_mut(
    document: &mut Document,
    on: Timeline,
    cue: usize,
    effect: usize,
) -> Result<&mut CueEffect, OpError> {
    cue_mut(document, on, cue)?
        .effects
        .get_mut(effect)
        .ok_or(OpError::NoEffect(effect))
}

/// Every sequence reference in the file: in its shows' cues and its
/// sequences'.
fn references_mut(document: &mut Document) -> impl Iterator<Item = &mut SequenceRef> {
    let shows = document.shows.iter_mut().flat_map(|s| s.cues.iter_mut());
    let sequences = document
        .sequences
        .iter_mut()
        .flat_map(|s| s.cues.iter_mut());
    shows
        .chain(sequences)
        .flat_map(|cue| cue.sequences.iter_mut())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::parser::document::{TimestampKind, document};
    use crate::lighting::parser::edit::new_effect;

    /// Every `.light` file in the repository's examples, by path.
    fn examples() -> Vec<(std::path::PathBuf, String)> {
        fn walk(dir: &Path, into: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, into);
                } else if path.extension().is_some_and(|e| e == "light") {
                    into.push(path);
                }
            }
        }
        let mut found = Vec::new();
        walk(Path::new("../../examples"), &mut found);
        found.sort();
        assert!(!found.is_empty(), "the examples have light shows");
        found
            .into_iter()
            .map(|path| {
                let text = std::fs::read_to_string(&path).unwrap();
                (path, text)
            })
            .collect()
    }

    fn read(text: &str) -> Document {
        let result = document(text, None);
        result
            .document
            .unwrap_or_else(|| panic!("reads: {:?}", result.error))
    }

    fn at_ms(ms: f64) -> Timestamp {
        Timestamp {
            kind: TimestampKind::Absolute,
            text: None,
            ms: Some(ms),
            measure: None,
            beat: None,
        }
    }

    /// `op` applied to `before` and then taken back writes what `before` does.
    fn comes_back(before: &Document, op: LightShowOp, at: &Path) {
        let written = writer::write(before);
        let mut after = before.clone();
        let applied = apply(&mut after, &op).unwrap_or_else(|e| panic!("{at:?} {op:?}: {e}"));
        let changed = writer::write(&after);
        // What was written reads again.
        read(&changed);
        apply(&mut after, &applied.inverse).unwrap();
        assert_eq!(writer::write(&after), written, "{at:?} {op:?}");
        assert_eq!(&after, before, "{at:?} {op:?}");
        // Written over a file laid out otherwise than the writer lays it
        // out, the operation and its inverse give back that file byte for
        // byte: neither touched a line it did not change. (A file the
        // operation left with no indented line says nothing of its indent
        // to what comes back.) Each kind of operation once a file, the two
        // layouts taken in turn, which keeps the test's time near what it was.
        use std::{cell::RefCell, collections::HashSet, path::PathBuf};
        thread_local! {
            static LAID_OUT: RefCell<HashSet<(PathBuf, &'static str)>> = Default::default();
        }
        let Some(turn) = LAID_OUT.with_borrow_mut(|done| {
            done.insert((at.to_path_buf(), op.name()))
                .then_some(done.len())
        }) else {
            return;
        };
        let file = laid_out(&written)[turn % 2].clone();
        let mut doc = read(&file);
        let applied = apply(&mut doc, &op).unwrap();
        let over = writer::write_over(&file, None, &doc);
        assert_eq!(
            writer::write(&read(&over)),
            writer::write(&doc),
            "{at:?} {op:?}"
        );
        apply(&mut doc, &applied.inverse).unwrap();
        let back = writer::write_over(&over, None, &doc);
        if over
            .lines()
            .any(|l| l.starts_with([' ', '\t']) && !l.trim().is_empty())
        {
            assert_eq!(back, file, "{at:?} {op:?}\n{over}");
        } else {
            assert_eq!(
                writer::write(&read(&back)),
                writer::write(&doc),
                "{at:?} {op:?}"
            );
        }
    }

    /// `text` indented by two spaces a step, and by tabs with CRLF line
    /// ends, where the writer indents by four and ends lines with LF.
    fn laid_out(text: &str) -> [String; 2] {
        let indent = |step: &str, end: &str| {
            text.split('\n')
                .map(|line| {
                    let body = line.trim_start_matches(' ');
                    let lead = line.len() - body.len();
                    format!("{}{}{body}", step.repeat(lead / 4), " ".repeat(lead % 4))
                })
                .collect::<Vec<_>>()
                .join(end)
        };
        [indent("  ", "\n"), indent("\t", "\r\n")]
    }

    #[test]
    fn an_edit_written_over_its_file_changes_only_the_lines_it_edits() {
        let source = concat!(
            "# The band's show\n",
            "show \"Song\" {\n",
            "  @00:00.000\n",
            "  front_wash: static color:\"#cc99e6\",  dimmer: 30%, duration: 5s\n",
            "\n",
            "\n",
            "  # Back wash\n",
            "  @00:30.000\n",
            "  back_wash: static color: \"#66b3ff\",\n",
            "      dimmer: 20%, duration: 5s\n",
            "}\n",
        );
        let recolour = |cue: usize, colour: &str| {
            let mut doc = read(source);
            apply(
                &mut doc,
                &LightShowOp::EditEffect {
                    on: Timeline::Show(0),
                    cue,
                    effect: 0,
                    edit: EffectEdit::Set {
                        name: "color".into(),
                        value: Some(colour.into()),
                    },
                },
            )
            .unwrap();
            checked(source, &doc, LayerSet::standard(), None, None).unwrap()
        };
        // The one line the colour is on, written as the writer writes it at
        // the file's indent; every other byte as it was.
        assert_eq!(
            recolour(0, "\"#ff0000\""),
            source.replace(
                "  front_wash: static color:\"#cc99e6\",  dimmer: 30%, duration: 5s\n",
                "  front_wash: static color: \"#ff0000\", dimmer: 30%, duration: 5s\n",
            )
        );
        // An effect written over two lines, which the writer writes as one,
        // is that one line in their place.
        assert_eq!(
            recolour(1, "\"#00ff00\""),
            source.replace(
                "  back_wash: static color: \"#66b3ff\",\n      dimmer: 20%, duration: 5s\n",
                "  back_wash: static color: \"#00ff00\", dimmer: 20%, duration: 5s\n",
            )
        );

        // A cue put in is indented as the file is.
        let mut doc = read(source);
        let mut cue = new_cue(at_ms(60_000.0));
        cue.effects.push(doc.shows[0].cues[0].effects[0].clone());
        apply(
            &mut doc,
            &LightShowOp::InsertCue {
                on: Timeline::Show(0),
                at: 2,
                cue,
            },
        )
        .unwrap();
        let put = checked(source, &doc, LayerSet::standard(), None, None).unwrap();
        assert_eq!(
            put,
            source.replace(
                "      dimmer: 20%, duration: 5s\n}",
                "      dimmer: 20%, duration: 5s\n\n  @01:00.000\n  front_wash: static color: \"#cc99e6\", dimmer: 30%, duration: 5s\n}",
            ),
            "{put}"
        );
    }

    #[test]
    fn a_file_written_over_unedited_is_the_file() {
        let source = "show \"S\" {\r\n\t@1/1\r\n\tfront: static color:  \"red\"\r\n}";
        let doc = read(source);
        assert_eq!(writer::write_over(source, None, &doc), source);
        // A file that does not read is written as the writer writes it.
        assert_eq!(
            writer::write_over("show {", None, &doc),
            writer::write(&doc)
        );
        // A new file is the writer's.
        assert_eq!(writer::write_over("", None, &doc), writer::write(&doc));
    }

    #[test]
    fn every_operation_on_every_example_is_taken_back_text_for_text() {
        let (mut tried, mut shows) = (0, 0);
        let (mut commands, mut references) = (0, 0);
        let (mut sequences, mut renamed) = (0, 0);
        for (path, text) in examples() {
            // Fixture types and venues are files of their own kinds.
            let Some(doc) = document(&text, None).document else {
                continue;
            };
            shows += doc.shows.len();
            // The tempo: another, none, or one where there was none.
            let tempo = doc.tempo.clone().unwrap_or_else(a_tempo);
            let mut faster = tempo.clone();
            faster.bpm += 1.0;
            faster.bpm_text = None;
            for set in [Some(faster), None, Some(a_tempo())] {
                comes_back(
                    &doc,
                    LightShowOp::SetTempo {
                        tempo: set,
                        at: None,
                    },
                    &path,
                );
            }
            if doc.palette.is_none() {
                comes_back(
                    &doc,
                    LightShowOp::EditPalette {
                        edit: PaletteEdit::Add {
                            name: "accent".into(),
                            value: "#c01020".into(),
                        },
                    },
                    &path,
                );
            }
            for at in [0, doc.shows.len()] {
                comes_back(
                    &doc,
                    LightShowOp::InsertShow {
                        at,
                        show: new_show("Encore"),
                        item: None,
                    },
                    &path,
                );
            }
            comes_back(
                &doc,
                LightShowOp::SetDocument {
                    document: Box::new(read(SHOW)),
                },
                &path,
            );
            for s in 0..doc.shows.len() {
                comes_back(&doc, LightShowOp::RemoveShow { show: s }, &path);
            }
            for at in [0, doc.sequences.len()] {
                comes_back(
                    &doc,
                    LightShowOp::DefineSequence {
                        at,
                        sequence: new_sequence("Added"),
                        item: None,
                    },
                    &path,
                );
            }
            for (q, sequence) in doc.sequences.iter().enumerate() {
                comes_back(&doc, LightShowOp::UndefineSequence { sequence: q }, &path);
                comes_back(
                    &doc,
                    LightShowOp::SetSequenceHead {
                        sequence: q,
                        params: None,
                        length: Some("3measures".into()),
                    },
                    &path,
                );
                if doc
                    .sequences
                    .iter()
                    .filter(|s| s.name == sequence.name)
                    .count()
                    == 1
                {
                    comes_back(
                        &doc,
                        LightShowOp::RenameSequence {
                            sequence: q,
                            to: "Renamed".into(),
                        },
                        &path,
                    );
                    renamed += 1;
                }
                sequences += 1;
            }
            let timelines = doc
                .shows
                .iter()
                .enumerate()
                .map(|(s, show)| (Timeline::Show(s), &show.cues))
                .chain(
                    doc.sequences
                        .iter()
                        .enumerate()
                        .map(|(q, seq)| (Timeline::Sequence { sequence: q }, &seq.cues)),
                );
            for (on, cues) in timelines {
                for at in [0, cues.len()] {
                    comes_back(
                        &doc,
                        LightShowOp::InsertCue {
                            on,
                            at,
                            cue: new_cue(at_ms(1234.0)),
                        },
                        &path,
                    );
                }
                for (c, cue) in cues.iter().enumerate() {
                    comes_back(&doc, LightShowOp::RemoveCue { on, cue: c }, &path);
                    comes_back(
                        &doc,
                        LightShowOp::SetCueTime {
                            on,
                            cue: c,
                            timestamp: at_ms(4321.0),
                        },
                        &path,
                    );
                    for (offset, reset) in [(Some(3), true), (None, false)] {
                        comes_back(
                            &doc,
                            LightShowOp::SetCueMeasures {
                                on,
                                cue: c,
                                offset,
                                reset,
                                lines: None,
                            },
                            &path,
                        );
                    }
                    for at in [0, cue.effects.len()] {
                        comes_back(
                            &doc,
                            LightShowOp::InsertEffect {
                                on,
                                cue: c,
                                at,
                                effect: new_effect(None, false),
                                line: None,
                            },
                            &path,
                        );
                    }
                    for e in 0..cue.effects.len() {
                        comes_back(
                            &doc,
                            LightShowOp::RemoveEffect {
                                on,
                                cue: c,
                                effect: e,
                            },
                            &path,
                        );
                        comes_back(
                            &doc,
                            LightShowOp::EditEffect {
                                on,
                                cue: c,
                                effect: e,
                                edit: EffectEdit::Set {
                                    name: "duration".into(),
                                    value: Some("2s".into()),
                                },
                            },
                            &path,
                        );
                        comes_back(
                            &doc,
                            LightShowOp::ReplaceEffect {
                                on,
                                cue: c,
                                effect: e,
                                with: new_effect(None, true),
                            },
                            &path,
                        );
                        tried += 3;
                    }
                    for at in [0, cue.commands.len()] {
                        comes_back(
                            &doc,
                            LightShowOp::InsertCommand {
                                on,
                                cue: c,
                                at,
                                command: a_command(),
                                line: None,
                            },
                            &path,
                        );
                    }
                    for k in 0..cue.commands.len() {
                        comes_back(
                            &doc,
                            LightShowOp::RemoveCommand {
                                on,
                                cue: c,
                                command: k,
                            },
                            &path,
                        );
                        comes_back(
                            &doc,
                            LightShowOp::ReplaceCommand {
                                on,
                                cue: c,
                                command: k,
                                with: a_command(),
                            },
                            &path,
                        );
                        commands += 1;
                    }
                    for at in [0, cue.sequences.len()] {
                        comes_back(
                            &doc,
                            LightShowOp::InsertSequence {
                                on,
                                cue: c,
                                at,
                                sequence: a_reference(),
                                line: None,
                            },
                            &path,
                        );
                    }
                    for r in 0..cue.sequences.len() {
                        comes_back(
                            &doc,
                            LightShowOp::RemoveSequence {
                                on,
                                cue: c,
                                sequence: r,
                            },
                            &path,
                        );
                        comes_back(
                            &doc,
                            LightShowOp::ReplaceSequence {
                                on,
                                cue: c,
                                sequence: r,
                                with: a_reference(),
                            },
                            &path,
                        );
                        references += 1;
                    }
                    tried += 4;
                }
            }
        }
        assert!(shows > 5, "only {shows} shows were read");
        assert!(sequences > 0, "no example defines a sequence");
        assert!(renamed > 0, "no example's sequence was renamed");
        assert!(tried > 100, "only {tried} operations were tried");
        assert!(commands > 0, "no example has a layer command");
        assert!(references > 0, "no example has a sequence reference");
    }

    /// A tempo block with a change, as a file writes one.
    fn a_tempo() -> TempoSection {
        read("tempo {\n    start: 0.0s\n    bpm: 120\n    time_signature: 4/4\n    changes: [\n        @9/1 { bpm: 140, transition: 4 }\n    ]\n}\nshow \"S\" {\n    @00:00.000\n    all: static color: \"red\", duration: 1s\n}\n")
            .tempo
            .unwrap()
    }

    #[test]
    fn a_tempo_set_and_taken_back_keeps_its_place_and_is_checked() {
        // Written after its show, not where a new block goes.
        let text = "show \"S\" {\n    @1/1\n    all: static color: \"red\", duration: 1beat\n}\n\n# the tempo\ntempo {\n    start: 0.0s\n    bpm: 100\n    time_signature: 3/4\n}\n";
        let doc = read(text);
        assert_eq!(writer::write(&doc), text);
        let layers = LayerSet::standard();
        assert!(checked("", &doc, layers, None, None).is_ok());
        // Taken out: a show timed by bars no longer plays; put back, where
        // it was, comment and all.
        let mut edited = doc.clone();
        let applied = apply(
            &mut edited,
            &LightShowOp::SetTempo {
                tempo: None,
                at: None,
            },
        )
        .unwrap();
        assert!(!writer::write(&edited).contains("tempo {"));
        assert!(checked("", &edited, layers, None, None).is_err());
        apply(&mut edited, &applied.inverse).unwrap();
        assert_eq!(writer::write(&edited), text);
        // Another tempo, with a change: it plays, and the change is written.
        let mut retimed = doc.clone();
        apply(
            &mut retimed,
            &LightShowOp::SetTempo {
                tempo: Some(a_tempo()),
                at: None,
            },
        )
        .unwrap();
        let written = checked("", &retimed, layers, None, None).unwrap();
        assert!(
            written.contains("@9/1 { bpm: 140, transition: 4 }"),
            "{written}"
        );
        // One the player refuses is refused by the check, not the operation.
        let mut stopped = a_tempo();
        stopped.bpm = 0.0;
        stopped.bpm_text = None;
        let mut bad = doc.clone();
        apply(
            &mut bad,
            &LightShowOp::SetTempo {
                tempo: Some(stopped),
                at: None,
            },
        )
        .unwrap();
        assert!(checked("", &bad, layers, None, None).is_err());
    }

    /// A layer command, as a file writes one.
    fn a_command() -> LayerCommand {
        read("show \"S\" {\n    @00:00.000\n    freeze(layer: foreground)\n}\n").shows[0].cues[0]
            .commands[0]
            .clone()
    }

    /// A sequence reference, as a file writes one.
    fn a_reference() -> SequenceRef {
        read("sequence \"Hit\" {\n    @0.0\n    all: static color: \"red\", duration: 1s\n}\nshow \"S\" {\n    @00:00.000\n    sequence \"Hit\", loop: 2\n}\n")
            .shows[0]
            .cues[0]
            .sequences[0]
            .clone()
    }

    #[test]
    fn a_command_or_a_reference_taken_out_comes_back_between_its_lines() {
        let doc = read(SHOW);
        let mut edited = doc.clone();
        let applied = apply(
            &mut edited,
            &LightShowOp::RemoveCommand {
                on: Timeline::Show(0),
                cue: 0,
                command: 0,
            },
        )
        .unwrap();
        assert!(!writer::write(&edited).contains("clear("));
        assert_eq!(
            applied.moved,
            Moved::CommandRemoved {
                on: Timeline::Show(0),
                cue: 0,
                at: 0
            }
        );
        apply(&mut edited, &applied.inverse).unwrap();
        // Between the two effects, as written, with its comment.
        let now = writer::write(&edited);
        assert!(now.find(r#""blue""#) < now.find("clear("), "{now}");
        assert!(now.find("clear(") < now.find(r#""red""#), "{now}");
        assert!(now.contains("// clear it"), "{now}");
        assert_eq!(now, writer::write(&doc));

        // A reference put in a cue that has none: after its other lines'
        // timestamp, and it plays.
        let mut started = read(&format!(
            "sequence \"Hit\" {{\n    @0.0\n    all: static color: \"red\", duration: 1s\n}}\n{SHOW}"
        ));
        let applied = apply(
            &mut started,
            &LightShowOp::InsertSequence {
                on: Timeline::Show(0),
                cue: 1,
                at: 0,
                sequence: a_reference(),
                line: None,
            },
        )
        .unwrap();
        assert_eq!(
            applied.moved,
            Moved::SequenceInserted {
                on: Timeline::Show(0),
                cue: 1,
                at: 0
            }
        );
        let text = checked("", &started, LayerSet::standard(), None, None).unwrap();
        assert!(
            text.contains("@00:05.000\n    sequence \"Hit\", loop: 2"),
            "{text}"
        );
    }

    const SHOW: &str = r#"show "Test" {
    # the intro
    @00:00.000
    front_wash: static color: "blue", duration: 5s
    clear(layer: background) // clear it
    back_wash: static color: "red", duration: 5s

    @00:05.000
    front_wash: static color: "green", duration: 5s
}
"#;

    #[test]
    fn an_edit_changes_only_its_own_line_and_comments_stay() {
        let doc = read(SHOW);
        let mut edited = doc.clone();
        apply(
            &mut edited,
            &LightShowOp::SetCueTime {
                on: Timeline::Show(0),
                cue: 1,
                timestamp: at_ms(7500.0),
            },
        )
        .unwrap();
        let (was, now) = (writer::write(&doc), writer::write(&edited));
        let changed: Vec<(&str, &str)> = was
            .lines()
            .zip(now.lines())
            .filter(|(a, b)| a != b)
            .collect();
        assert_eq!(changed.len(), 1, "{was}\n---\n{now}");
        assert!(changed[0].1.contains("07.500"), "{now}");
        assert!(
            now.contains("# the intro") && now.contains("// clear it"),
            "{now}"
        );
    }

    #[test]
    fn an_effect_taken_out_comes_back_between_the_lines_it_was_between() {
        let doc = read(SHOW);
        let mut edited = doc.clone();
        let applied = apply(
            &mut edited,
            &LightShowOp::RemoveEffect {
                on: Timeline::Show(0),
                cue: 0,
                effect: 0,
            },
        )
        .unwrap();
        assert!(!writer::write(&edited).contains(r#""blue""#));
        assert_eq!(
            applied.moved,
            Moved::EffectRemoved {
                on: Timeline::Show(0),
                cue: 0,
                at: 0
            }
        );
        apply(&mut edited, &applied.inverse).unwrap();
        // Above the layer command, as written, not after it.
        let now = writer::write(&edited);
        assert!(now.find(r#""blue""#) < now.find("clear("), "{now}");
        assert_eq!(now, writer::write(&doc));
    }

    #[test]
    fn a_new_effect_goes_after_the_effect_before_it() {
        let mut doc = read(SHOW);
        apply(
            &mut doc,
            &LightShowOp::InsertEffect {
                on: Timeline::Show(0),
                cue: 0,
                at: 1,
                effect: new_effect(None, false),
                line: None,
            },
        )
        .unwrap();
        let now = writer::write(&doc);
        let (blue, new, clear) = (
            now.find(r#""blue""#).unwrap(),
            now.find("all: static").unwrap(),
            now.find("clear(").unwrap(),
        );
        assert!(blue < new && new < clear, "{now}");
    }

    /// A palette after a sequence, not where a new block goes; comments on
    /// it; `accent` used by an effect, a sequence's default and an inline
    /// loop; `spare` used nowhere.
    const PALETTE: &str = r##"sequence "Hit"(color: palette.accent) {
    @0.0
    all: static color: $color, duration: 1s
}

# the colours
palette {
    accent: "#C01020" // red
    # nobody's
    spare: "orange"
}

show "S" {
    @00:00.000
    front_wash: static color: palette.accent, duration: 5s
    loop {
        @0.0
        back_wash: static color: palette.accent, duration: 1s
    } repeats: 2
}
"##;

    #[test]
    fn a_palette_edit_is_taken_back_text_for_text() {
        let doc = read(PALETTE);
        let text = writer::write(&doc);
        assert!(
            crate::lighting::parser::parse_light_shows(&text).is_ok(),
            "{text}"
        );
        for edit in [
            PaletteEdit::Add {
                name: "third".into(),
                value: "rgb(1, 2, 3)".into(),
            },
            PaletteEdit::Set {
                name: "accent".into(),
                value: "#00ff00".into(),
            },
            PaletteEdit::Rename {
                from: "accent".into(),
                to: "lead".into(),
            },
            PaletteEdit::Remove {
                name: "spare".into(),
            },
        ] {
            comes_back(
                &doc,
                LightShowOp::EditPalette { edit },
                Path::new("PALETTE"),
            );
        }
        // A rename follows every reference, and its undo every one back.
        let mut renamed = doc.clone();
        apply(
            &mut renamed,
            &LightShowOp::EditPalette {
                edit: PaletteEdit::Rename {
                    from: "accent".into(),
                    to: "lead".into(),
                },
            },
        )
        .unwrap();
        let now = writer::write(&renamed);
        assert_eq!(now.matches("palette.lead").count(), 3, "{now}");
        assert!(!now.contains("palette.accent"), "{now}");
        // The last slot out takes the block, and back puts it where it was.
        let mut bare = read(&PALETTE.replace("palette.accent", "\"red\""));
        let original = writer::write(&bare);
        let mut undo = Vec::new();
        for name in ["accent", "spare"] {
            let applied = apply(
                &mut bare,
                &LightShowOp::EditPalette {
                    edit: PaletteEdit::Remove { name: name.into() },
                },
            )
            .unwrap();
            undo.push(applied.inverse);
        }
        assert!(!writer::write(&bare).contains("palette {"));
        for inverse in undo.iter().rev() {
            apply(&mut bare, inverse).unwrap();
        }
        assert_eq!(writer::write(&bare), original);
    }

    #[test]
    fn a_slot_still_used_stays_and_says_where() {
        let doc = read(PALETTE);
        let mut edited = doc.clone();
        let refused = apply(
            &mut edited,
            &LightShowOp::EditPalette {
                edit: PaletteEdit::Remove {
                    name: "accent".into(),
                },
            },
        );
        let Err(OpError::Palette(why)) = refused else {
            panic!("{refused:?}");
        };
        assert!(why.starts_with("accent is still used: "), "{why}");
        assert!(why.contains(r#"sequence "Hit" (color)"#), "{why}");
        assert!(why.contains(r#"show "S" at @00:00.000 (color)"#), "{why}");
        assert_eq!(edited, doc);
        for (edit, said) in [
            (
                PaletteEdit::Add {
                    name: "spare".into(),
                    value: "red".into(),
                },
                "the palette has a slot spare already",
            ),
            (
                PaletteEdit::Set {
                    name: "accent".into(),
                    value: "not a colour".into(),
                },
                "that is not a colour mtrack reads, for accent",
            ),
            (
                PaletteEdit::Rename {
                    from: "nope".into(),
                    to: "x".into(),
                },
                "the palette has no slot nope",
            ),
        ] {
            assert_eq!(
                apply(&mut edited, &LightShowOp::EditPalette { edit }),
                Err(OpError::Palette(said.into()))
            );
        }
        assert_eq!(edited, doc);
    }

    #[test]
    fn what_is_not_there_is_refused_and_the_document_kept() {
        let doc = read(SHOW);
        let mut edited = doc.clone();
        for (op, why) in [
            (
                LightShowOp::RemoveCue {
                    on: Timeline::Show(3),
                    cue: 0,
                },
                OpError::NoShow(3),
            ),
            (
                LightShowOp::RemoveCue {
                    on: Timeline::Show(0),
                    cue: 9,
                },
                OpError::NoCue(9),
            ),
            (
                LightShowOp::RemoveEffect {
                    on: Timeline::Show(0),
                    cue: 1,
                    effect: 4,
                },
                OpError::NoEffect(4),
            ),
            (
                LightShowOp::InsertCue {
                    on: Timeline::Show(0),
                    at: 3,
                    cue: new_cue(at_ms(0.0)),
                },
                OpError::CueOutOfRange(3),
            ),
            (
                LightShowOp::RemoveCommand {
                    on: Timeline::Show(0),
                    cue: 1,
                    command: 0,
                },
                OpError::NoCommand(0),
            ),
            (
                LightShowOp::InsertCommand {
                    on: Timeline::Show(0),
                    cue: 0,
                    at: 2,
                    command: a_command(),
                    line: None,
                },
                OpError::CommandOutOfRange(2),
            ),
            (
                LightShowOp::ReplaceSequence {
                    on: Timeline::Show(0),
                    cue: 0,
                    sequence: 0,
                    with: a_reference(),
                },
                OpError::NoSequence(0),
            ),
            (
                LightShowOp::InsertSequence {
                    on: Timeline::Show(0),
                    cue: 0,
                    at: 1,
                    sequence: a_reference(),
                    line: None,
                },
                OpError::SequenceOutOfRange(1),
            ),
            (
                LightShowOp::InsertShow {
                    at: 2,
                    show: new_show("B"),
                    item: None,
                },
                OpError::ShowOutOfRange(2),
            ),
            (LightShowOp::RemoveShow { show: 1 }, OpError::NoShow(1)),
        ] {
            assert_eq!(apply(&mut edited, &op), Err(why));
        }
        assert_eq!(edited, doc);
    }

    #[test]
    fn a_show_taken_out_comes_back_between_the_items_it_was_between() {
        let text = "show \"A\" {\n    @00:00.000\n    all: static color: \"red\", duration: 1s\n}\n\nsequence \"X\" {\n    @00:00.000\n    all: static color: \"blue\", duration: 1s\n}\n\n# the second\nshow \"B\" {\n    @00:01.000\n    all: static color: \"green\", duration: 1s\n}\n";
        let doc = read(text);
        let mut edited = doc.clone();
        let applied = apply(&mut edited, &LightShowOp::RemoveShow { show: 0 }).unwrap();
        assert_eq!(applied.moved, Moved::ShowRemoved { at: 0 });
        assert!(!writer::write(&edited).contains("show \"A\""));
        apply(&mut edited, &applied.inverse).unwrap();
        assert_eq!(writer::write(&edited), writer::write(&doc));
        assert_eq!(edited, doc);

        // A new show goes after the show before it, its comments its own.
        let applied = apply(
            &mut edited,
            &LightShowOp::InsertShow {
                at: 1,
                show: new_show("Encore"),
                item: None,
            },
        )
        .unwrap();
        assert_eq!(applied.moved, Moved::ShowInserted { at: 1 });
        let written = writer::write(&edited);
        let (a, x, encore, b) = (
            written.find("show \"A\"").unwrap(),
            written.find("sequence \"X\"").unwrap(),
            written.find("show \"Encore\"").unwrap(),
            written.find("show \"B\"").unwrap(),
        );
        assert!(a < encore && encore < x && x < b, "{written}");
        assert_eq!(read(&written).shows[1].name, "Encore");
        let c = checked("", &edited, LayerSet::standard(), None, None);
        assert!(c.is_ok(), "{c:?}");
    }

    #[test]
    fn a_files_first_show_goes_last() {
        let doc = read("palette {\n    accent: \"#c01020\"\n}\n");
        let mut edited = doc.clone();
        apply(
            &mut edited,
            &LightShowOp::InsertShow {
                at: 0,
                show: new_show("First"),
                item: None,
            },
        )
        .unwrap();
        let written = writer::write(&edited);
        assert!(
            written.find("palette").unwrap() < written.find("show \"First\"").unwrap(),
            "{written}"
        );
    }

    #[test]
    fn a_file_put_whole_is_taken_back_whole_and_says_everything_moved() {
        let doc = read(SHOW);
        let mut edited = doc.clone();
        let text = "# all new\nshow \"Other\" {\n    @00:02.000\n    all: static color: \"white\", duration: 1s\n}\n";
        let applied = apply(
            &mut edited,
            &LightShowOp::SetDocument {
                document: Box::new(read(text)),
            },
        )
        .unwrap();
        assert_eq!(applied.moved, Moved::Everything);
        assert_eq!(writer::write(&edited), text);
        apply(&mut edited, &applied.inverse).unwrap();
        assert_eq!(edited, doc);
        assert_eq!(writer::write(&edited), SHOW);
    }

    #[test]
    fn checked_says_what_the_player_would_say() {
        let layers = LayerSet::standard();
        let doc = read(SHOW);
        assert!(checked("", &doc, layers, None, None).is_ok());
        let mut bad = doc.clone();
        apply(
            &mut bad,
            &LightShowOp::EditEffect {
                on: Timeline::Show(0),
                cue: 0,
                effect: 0,
                edit: EffectEdit::Set {
                    name: "layer".into(),
                    value: Some("no_such_layer".into()),
                },
            },
        )
        .unwrap();
        assert!(checked("", &bad, layers, None, None).is_err());
    }

    #[test]
    fn every_operation_is_listed_by_the_name_it_has() {
        let named: Vec<&str> = OPERATIONS.iter().map(|o| o.name).collect();
        let ts = at_ms(0.0);
        let effect = new_effect(None, false);
        for op in [
            LightShowOp::InsertCue {
                on: Timeline::Show(0),
                at: 0,
                cue: new_cue(ts.clone()),
            },
            LightShowOp::RemoveCue {
                on: Timeline::Show(0),
                cue: 0,
            },
            LightShowOp::SetCueTime {
                on: Timeline::Show(0),
                cue: 0,
                timestamp: ts,
            },
            LightShowOp::InsertEffect {
                on: Timeline::Show(0),
                cue: 0,
                at: 0,
                effect: effect.clone(),
                line: None,
            },
            LightShowOp::RemoveEffect {
                on: Timeline::Show(0),
                cue: 0,
                effect: 0,
            },
            LightShowOp::ReplaceEffect {
                on: Timeline::Show(0),
                cue: 0,
                effect: 0,
                with: effect,
            },
            LightShowOp::EditEffect {
                on: Timeline::Show(0),
                cue: 0,
                effect: 0,
                edit: EffectEdit::Remove { names: vec![] },
            },
            LightShowOp::InsertCommand {
                on: Timeline::Show(0),
                cue: 0,
                at: 0,
                command: a_command(),
                line: None,
            },
            LightShowOp::RemoveCommand {
                on: Timeline::Show(0),
                cue: 0,
                command: 0,
            },
            LightShowOp::ReplaceCommand {
                on: Timeline::Show(0),
                cue: 0,
                command: 0,
                with: a_command(),
            },
            LightShowOp::InsertSequence {
                on: Timeline::Show(0),
                cue: 0,
                at: 0,
                sequence: a_reference(),
                line: None,
            },
            LightShowOp::RemoveSequence {
                on: Timeline::Show(0),
                cue: 0,
                sequence: 0,
            },
            LightShowOp::ReplaceSequence {
                on: Timeline::Show(0),
                cue: 0,
                sequence: 0,
                with: a_reference(),
            },
            LightShowOp::EditPalette {
                edit: PaletteEdit::Remove { name: "x".into() },
            },
            LightShowOp::SetPalette {
                palette: None,
                at: None,
            },
            LightShowOp::SetTempo {
                tempo: None,
                at: None,
            },
            LightShowOp::InsertShow {
                at: 0,
                show: new_show("S"),
                item: None,
            },
            LightShowOp::RemoveShow { show: 0 },
            LightShowOp::SetDocument {
                document: Box::default(),
            },
            LightShowOp::DefineSequence {
                at: 0,
                sequence: new_sequence("Q"),
                item: None,
            },
            LightShowOp::UndefineSequence { sequence: 0 },
            LightShowOp::RenameSequence {
                sequence: 0,
                to: "R".into(),
            },
            LightShowOp::SetSequenceHead {
                sequence: 0,
                params: None,
                length: Some("1measure".into()),
            },
            LightShowOp::SetCueMeasures {
                on: Timeline::Show(0),
                cue: 0,
                offset: Some(4),
                reset: true,
                lines: None,
            },
        ] {
            assert!(named.contains(&op.name()), "{}", op.name());
            // And it says so as data, as it is asked for.
            let json = serde_json::to_value(&op).unwrap();
            assert_eq!(serde_json::from_value::<LightShowOp>(json).unwrap(), op);
        }
        assert_eq!(named.len(), 24);
        assert!(
            super::super::OPERATIONS
                .iter()
                .all(|o| o.name.starts_with(o.area))
        );
    }

    /// Two sequences, one played by the other, and a show that plays both.
    const SEQUENCES: &str = r#"sequence "Hit"(color: "red") {
    @00:00.000
    all: static color: $color, duration: 1s
}

sequence "Twice" {
    @00:00.000
    sequence "Hit", loop: 2
}

show "S" {
    @00:00.000
    sequence "Hit"(color: "blue")

    @00:02.000
    sequence "Twice"
}
"#;

    #[test]
    fn a_sequence_renamed_takes_what_refers_to_it_with_it_and_back() {
        let doc = read(SEQUENCES);
        let layers = LayerSet::standard();
        assert!(checked("", &doc, layers, None, None).is_ok());
        let mut edited = doc.clone();
        let applied = apply(
            &mut edited,
            &LightShowOp::RenameSequence {
                sequence: 0,
                to: "Stab".into(),
            },
        )
        .unwrap();
        let written = checked("", &edited, layers, None, None).unwrap();
        assert!(!written.contains("\"Hit\""), "{written}");
        // Its definition, the show's reference and the other sequence's.
        assert_eq!(written.matches("\"Stab\"").count(), 3, "{written}");
        apply(&mut edited, &applied.inverse).unwrap();
        assert_eq!(writer::write(&edited), SEQUENCES);
    }

    #[test]
    fn a_rename_that_would_mix_two_sequences_up_is_refused() {
        let doc = read(SEQUENCES);
        let refused = |to: &str, doc: &Document| {
            apply(
                &mut doc.clone(),
                &LightShowOp::RenameSequence {
                    sequence: 0,
                    to: to.into(),
                },
            )
            .unwrap_err()
        };
        assert_eq!(refused("Twice", &doc), OpError::NameTaken("Twice".into()));
        assert_eq!(refused("", &doc), OpError::BadName("".into()));
        assert_eq!(refused("a\"b", &doc), OpError::BadName("a\"b".into()));
        // A name something already refers to, defined or not.
        let mut dangling = doc.clone();
        dangling.shows[0].cues[1].sequences[0].name = "Gone".into();
        assert_eq!(
            refused("Gone", &dangling),
            OpError::NameReferenced("Gone".into())
        );
        // Two sequences by one name: which the references meant is not
        // the operation's to say.
        let mut twice = doc.clone();
        twice.sequences[1].name = "Hit".into();
        assert_eq!(refused("Other", &twice), OpError::NameTwice("Hit".into()));
        // Its own name is no change.
        let mut same = doc.clone();
        apply(
            &mut same,
            &LightShowOp::RenameSequence {
                sequence: 0,
                to: "Hit".into(),
            },
        )
        .unwrap();
        assert_eq!(same, doc);
    }

    #[test]
    fn a_sequences_cues_are_edited_as_a_shows_are() {
        let mut doc = read(SEQUENCES);
        let on = Timeline::Sequence { sequence: 0 };
        let applied = apply(
            &mut doc,
            &LightShowOp::InsertCue {
                on,
                at: 1,
                cue: new_cue(at_ms(500.0)),
            },
        )
        .unwrap();
        assert_eq!(applied.moved, Moved::CueInserted { on, at: 1 });
        assert_eq!(doc.sequences[0].cues.len(), 2);
        assert_eq!(doc.shows[0].cues.len(), 2);
        apply(
            &mut doc,
            &LightShowOp::InsertEffect {
                on,
                cue: 1,
                at: 0,
                effect: new_effect(None, false),
                line: None,
            },
        )
        .unwrap();
        let written = checked("", &doc, LayerSet::standard(), None, None).unwrap();
        let hit = &written[..written.find("sequence \"Twice\"").unwrap()];
        assert!(hit.contains("@00:00.500"), "{written}");
        // One the file does not define is refused.
        assert_eq!(
            apply(
                &mut doc,
                &LightShowOp::RemoveCue {
                    on: Timeline::Sequence { sequence: 2 },
                    cue: 0,
                },
            )
            .unwrap_err(),
            OpError::NoDefinition(2)
        );
    }

    #[test]
    fn a_files_first_sequence_goes_before_its_first_show() {
        let text = "palette {\n    accent: \"#c01020\"\n}\n\nshow \"S\" {\n    @00:00.000\n    all: static color: \"red\", duration: 1s\n}\n";
        let mut doc = read(text);
        let applied = apply(
            &mut doc,
            &LightShowOp::DefineSequence {
                at: 0,
                sequence: new_sequence("Hit"),
                item: None,
            },
        )
        .unwrap();
        assert_eq!(applied.moved, Moved::SequenceDefined { at: 0 });
        let written = writer::write(&doc);
        let (palette, hit, show) = (
            written.find("palette").unwrap(),
            written.find("sequence \"Hit\"").unwrap(),
            written.find("show \"S\"").unwrap(),
        );
        assert!(palette < hit && hit < show, "{written}");
        assert_eq!(read(&written).sequences[0].name, "Hit");
        apply(&mut doc, &applied.inverse).unwrap();
        assert_eq!(writer::write(&doc), text);
    }

    #[test]
    fn a_sequence_taken_out_while_played_leaves_a_file_the_check_refuses() {
        let mut doc = read(SEQUENCES);
        let applied = apply(&mut doc, &LightShowOp::UndefineSequence { sequence: 1 }).unwrap();
        assert_eq!(applied.moved, Moved::SequenceUndefined { at: 1 });
        let why = checked("", &doc, LayerSet::standard(), None, None).unwrap_err();
        assert!(why.contains("Twice"), "{why}");
        apply(&mut doc, &applied.inverse).unwrap();
        assert_eq!(writer::write(&doc), SEQUENCES);
    }

    #[test]
    fn a_cue_operation_reads_a_show_as_it_was_written_before_sequences() {
        // Written with `show` alone, as a client that knows no sequences
        // writes it.
        let old: LightShowOp =
            serde_json::from_str(r#"{"op": "remove_cue", "show": 1, "cue": 2}"#).unwrap();
        assert_eq!(
            old,
            LightShowOp::RemoveCue {
                on: Timeline::Show(1),
                cue: 2
            }
        );
        let op = LightShowOp::RemoveCue {
            on: Timeline::Sequence { sequence: 3 },
            cue: 0,
        };
        assert_eq!(
            serde_json::to_value(&op).unwrap(),
            serde_json::json!({"op": "remove_cue", "on": {"sequence": 3}, "cue": 0})
        );
    }
    const MEASURES: &str = "tempo {\n    start: 0.0s\n    bpm: 120\n    time_signature: 4/4\n}\n\nsequence \"Hit\" {\n    @1/1\n    all: static, color: \"red\", duration: 1beat\n}\n\nshow \"S\" {\n    @3/1\n    all: static, color: \"red\", duration: 1beat\n    # two, then two more\n    offset 2 measures # first\n    offset 2 measures # second\n\n    @6/1\n    # back to the score's numbers\n    reset_measures # here\n\n    @10/1\n    all: static, color: \"red\", duration: 1beat\n}\n";

    #[test]
    fn a_cues_offset_and_reset_are_set_and_taken_back_with_their_comments() {
        let mut doc = read(MEASURES);
        assert_eq!(writer::write(&doc), MEASURES);
        let show = Timeline::Show(0);
        // A new sum is one line, the comments of the two kept on it.
        let applied = apply(
            &mut doc,
            &LightShowOp::SetCueMeasures {
                on: show,
                cue: 0,
                offset: Some(5),
                reset: false,
                lines: None,
            },
        )
        .unwrap();
        assert_eq!(applied.moved, Moved::Nothing);
        let written = checked("", &doc, LayerSet::standard(), None, None).unwrap();
        assert!(written.contains("offset 5 measures # second"), "{written}");
        assert!(written.contains("# first"), "{written}");
        assert_eq!(written.matches("offset").count(), 1, "{written}");
        apply(&mut doc, &applied.inverse).unwrap();
        assert_eq!(writer::write(&doc), MEASURES);
        // The reset taken out leaves its comments; put on a cue that had none.
        let off = apply(
            &mut doc,
            &LightShowOp::SetCueMeasures {
                on: show,
                cue: 1,
                offset: None,
                reset: false,
                lines: None,
            },
        )
        .unwrap();
        let on = apply(
            &mut doc,
            &LightShowOp::SetCueMeasures {
                on: show,
                cue: 2,
                offset: Some(1),
                reset: true,
                lines: None,
            },
        )
        .unwrap();
        let written = checked("", &doc, LayerSet::standard(), None, None).unwrap();
        let at10 = &written[written.find("@10/1").unwrap()..];
        assert!(
            at10.contains("offset 1 measures") && at10.contains("reset_measures"),
            "{written}"
        );
        assert!(!written[..written.find("@10/1").unwrap()].contains("reset_measures"));
        assert!(
            written.contains("# back to the score's numbers"),
            "{written}"
        );
        let read_again = read(&written);
        assert_eq!(read_again.shows[0].cues[2].offset_measures, Some(1));
        assert_eq!(read_again.shows[0].cues[2].reset_measures, Some(true));
        apply(&mut doc, &on.inverse).unwrap();
        apply(&mut doc, &off.inverse).unwrap();
        assert_eq!(writer::write(&doc), MEASURES);
        // A sequence's cue takes them too; one not there is refused.
        let hit = Timeline::Sequence { sequence: 0 };
        let applied = apply(
            &mut doc,
            &LightShowOp::SetCueMeasures {
                on: hit,
                cue: 0,
                offset: None,
                reset: true,
                lines: None,
            },
        )
        .unwrap();
        assert!(checked("", &doc, LayerSet::standard(), None, None).is_ok());
        assert_eq!(doc.sequences[0].cues[0].reset_measures, Some(true));
        apply(&mut doc, &applied.inverse).unwrap();
        assert_eq!(writer::write(&doc), MEASURES);
        assert_eq!(
            apply(
                &mut doc,
                &LightShowOp::SetCueMeasures {
                    on: show,
                    cue: 3,
                    offset: Some(1),
                    reset: false,
                    lines: None,
                },
            )
            .unwrap_err(),
            OpError::NoCue(3)
        );
    }
    #[test]
    fn a_cues_lines_keep_their_order_through_the_text_and_back() {
        // An editor that keeps the file as text reads it again between an
        // edit and its inverse.
        let text = "show \"S\" {\n    @1/1\n    offset 1 measures\n    clear()\n    all: static, color: \"red\", duration: 1s\n\n    @2/1\n    all: static, color: \"red\", duration: 1s\n}\n";
        let show = Timeline::Show(0);
        for (offset, reset) in [
            (Some(2), true),
            (None, true),
            (None, false),
            (Some(1), true),
        ] {
            let mut doc = read(text);
            let applied = apply(
                &mut doc,
                &LightShowOp::SetCueMeasures {
                    on: show,
                    cue: 0,
                    offset,
                    reset,
                    lines: None,
                },
            )
            .unwrap();
            let written = writer::write(&doc);
            let first = &written[..written.find("@2/1").unwrap()];
            let clear = first.find("clear()").unwrap();
            let all = first.find("all:").unwrap();
            assert!(clear < all, "{written}");
            if let Some(o) = first.find("offset") {
                assert!(o < clear, "{written}");
            }
            if reset {
                assert!(first.find("reset_measures").unwrap() > all, "{written}");
            }
            let mut again = read(&written);
            apply(&mut again, &applied.inverse).unwrap();
            assert_eq!(writer::write(&again), text, "{offset:?} {reset}");
        }
    }
}
