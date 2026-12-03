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
//! A song's light shows' changes: shows added and taken out, their palette
//! and tempo, and their cues by show.
//!
//! A cue is the same cue in two states when it is written at the same place
//! (the same bar and beat, or the same time), or, written at a bar, at the
//! same place in the same section after the section moved; one taken out
//! and one added that do the same thing moved. What a cue does is compared as written: a
//! colour that plays differently because a palette changed is the
//! palette's change, said once, not each cue's.
//! A cue that is the same in both but falls elsewhere in the music (one
//! written in seconds at another bar, or any at another section) has
//! shifted under it.

use super::snapshot::{CueState, ShowRead, SongState};
use super::{CueSummary, Effect, EffectChange, Place, What};
use crate::lighting::parser::document::TempoSection;

pub(super) fn describe(was: &SongState, now: &SongState, push: &mut impl FnMut(What)) {
    for show in &was.shows {
        if !now.shows.iter().any(|s| s.named == show.named) {
            push(What::LightShowRemoved {
                file: show.file.clone(),
            });
        }
    }
    for show in &now.shows {
        let Some(before) = was.shows.iter().find(|s| s.named == show.named) else {
            push(What::LightShowAdded {
                file: show.file.clone(),
                cues: show
                    .read
                    .as_ref()
                    .map(|read| read.shows.values().map(Vec::len).sum())
                    .unwrap_or_default(),
            });
            continue;
        };
        match (&before.read, &show.read) {
            (Ok(was), Ok(now)) => file(&show.file, was, now, push),
            (Err(why), _) | (_, Err(why)) => {
                if before.sha256 != show.sha256 {
                    push(What::LightShowChanged {
                        file: show.file.clone(),
                        why: why.clone(),
                    });
                }
            }
        }
    }
}

pub(super) fn file(file: &str, was: &ShowRead, now: &ShowRead, push: &mut impl FnMut(What)) {
    if timing(was.tempo.as_ref()) != timing(now.tempo.as_ref()) {
        push(What::LightShowTempo {
            file: file.to_string(),
        });
    }
    let mut slots: Vec<&String> = was.palette.keys().chain(now.palette.keys()).collect();
    slots.sort();
    slots.dedup();
    for slot in slots {
        let (from, to) = (was.palette.get(slot), now.palette.get(slot));
        if from != to {
            push(What::PaletteColour {
                file: file.to_string(),
                slot: slot.clone(),
                from: from.cloned(),
                to: to.cloned(),
            });
        }
    }
    let mut names: Vec<&String> = was.shows.keys().chain(now.shows.keys()).collect();
    names.sort();
    names.dedup();
    for name in names {
        let none = Vec::new();
        cues(
            file,
            name,
            was.shows.get(name).unwrap_or(&none),
            now.shows.get(name).unwrap_or(&none),
            push,
        );
    }
}

/// A tempo block's timing, without its comments or how it was written.
fn timing(tempo: Option<&TempoSection>) -> Option<serde_json::Value> {
    let tempo = tempo?;
    let changes: Vec<_> = tempo
        .changes
        .iter()
        .map(|c| {
            (
                c.timestamp.ms,
                c.timestamp.measure,
                c.timestamp.beat,
                c.bpm,
                c.time_signature,
                c.transition.clone(),
            )
        })
        .collect();
    serde_json::to_value((
        tempo.start.value,
        tempo.start.unit,
        tempo.bpm,
        tempo.time_signature,
        changes,
    ))
    .ok()
}

fn cues(file: &str, show: &str, was: &[CueState], now: &[CueState], push: &mut impl FnMut(What)) {
    let (file, show) = (file.to_string(), show.to_string());
    let mut old: Vec<Option<&CueState>> = was.iter().map(Some).collect();
    let mut new: Vec<Option<&CueState>> = now.iter().map(Some).collect();
    // The same cue: written at the same place; else at the same place in
    // the same section, which moved; else doing the same thing, moved.
    let tiers: [fn(&CueState, &CueState) -> bool; 3] = [
        |a, b| a.key == b.key,
        |a, b| a.within.is_some() && a.within == b.within,
        |a, b| written(&a.summary) == written(&b.summary),
    ];
    for (tier, same) in tiers.iter().enumerate() {
        for slot in old.iter_mut() {
            let Some(before) = *slot else { continue };
            let Some(other) = new.iter_mut().find(|b| b.is_some_and(|b| same(before, b))) else {
                continue;
            };
            let after = other.take().expect("found");
            *slot = None;
            if written(&before.summary) != written(&after.summary) {
                push(What::CueChanged {
                    file: file.clone(),
                    show: show.clone(),
                    at: after.place.clone(),
                    effects: effects(&before.summary, &after.summary),
                    from: before.summary.clone(),
                    to: after.summary.clone(),
                });
            } else if tier == 2 {
                push(What::CueMoved {
                    file: file.clone(),
                    show: show.clone(),
                    from: before.place.clone(),
                    to: after.place.clone(),
                });
            } else if tier == 0 && shifted(&before.place, &after.place) {
                push(What::CueShifted {
                    file: file.clone(),
                    show: show.clone(),
                    from: before.place.clone(),
                    to: after.place.clone(),
                });
            }
        }
    }
    for before in old.into_iter().flatten() {
        push(What::CueRemoved {
            file: file.clone(),
            show: show.clone(),
            at: before.place.clone(),
            cue: before.summary.clone(),
        });
    }
    for after in new.into_iter().flatten() {
        push(What::CueAdded {
            file: file.clone(),
            show: show.clone(),
            at: after.place.clone(),
            cue: after.summary.clone(),
        });
    }
}

/// Whether a cue written at the same place falls elsewhere in the music:
/// at another bar, beat (by a hundredth or more) or section. One written
/// at a bar stays at its bar, so only its section can move from under it.
fn shifted(was: &Place, now: &Place) -> bool {
    let beat = match (was.beat, now.beat) {
        (Some(a), Some(b)) => (a - b).abs() >= 0.01,
        (a, b) => a.is_some() != b.is_some(),
    };
    was.bar != now.bar || beat || was.section != now.section
}

/// The effects that differ between two cues, told apart by the groups they
/// light (and, for several on the same groups, their order).
fn effects(was: &CueSummary, now: &CueSummary) -> Vec<EffectChange> {
    let tags = |effects: &[Effect]| -> Vec<(Vec<String>, usize)> {
        let mut tags: Vec<(Vec<String>, usize)> = Vec::with_capacity(effects.len());
        for effect in effects {
            let n = tags.iter().filter(|(g, _)| *g == effect.groups).count();
            tags.push((effect.groups.clone(), n));
        }
        tags
    };
    let (old, new) = (tags(&was.effects), tags(&now.effects));
    let mut changes = Vec::new();
    for (i, tag) in old.iter().enumerate() {
        match new.iter().position(|t| t == tag) {
            Some(j) if unplayed(&was.effects[i]) == unplayed(&now.effects[j]) => {}
            Some(j) => changes.push(EffectChange {
                groups: tag.0.clone(),
                from: Some(was.effects[i].clone()),
                to: Some(now.effects[j].clone()),
            }),
            None => changes.push(EffectChange {
                groups: tag.0.clone(),
                from: Some(was.effects[i].clone()),
                to: None,
            }),
        }
    }
    for (j, tag) in new.iter().enumerate() {
        if !old.contains(tag) {
            changes.push(EffectChange {
                groups: tag.0.clone(),
                from: None,
                to: Some(now.effects[j].clone()),
            });
        }
    }
    changes
}

/// A cue as written: its colours without what they play as.
fn written(cue: &CueSummary) -> CueSummary {
    CueSummary {
        effects: cue.effects.iter().map(unplayed).collect(),
        ..cue.clone()
    }
}

fn unplayed(effect: &Effect) -> Effect {
    let mut effect = effect.clone();
    for colour in &mut effect.colours {
        colour.hex = None;
    }
    effect
}
