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
//! A song's changes: added, taken out, renamed or moved; its length, tempo
//! map and count-in; its tracks and their audio; its sections in bars; its
//! colours and other settings; and its light shows' ([`super::lighting`]).
//!
//! A song is the same song by its `song.yaml`'s path, else, for one whose
//! file moved, by its name.

use std::collections::BTreeMap;

use super::snapshot::{Snapshot, SongState, TrackState, colour, section_ref};
use super::{At, Change, Span, TempoPoint, What, differing_parts};
use crate::config::{Section, Song, TempoConfig};
use crate::edit::song::SongPart;

/// A song as one state has it: loaded, or not and why.
#[derive(Clone, Copy)]
enum Side<'a> {
    Loaded(&'a SongState),
    Failed {
        file: &'a str,
        name: &'a str,
        why: &'a str,
    },
}

impl<'a> Side<'a> {
    fn file(&self) -> &'a str {
        match self {
            Side::Loaded(song) => &song.file,
            Side::Failed { file, .. } => file,
        }
    }

    fn name(&self) -> &'a str {
        match self {
            Side::Loaded(song) => &song.name,
            Side::Failed { name, .. } => name,
        }
    }
}

fn sides(of: &Snapshot) -> Vec<Side<'_>> {
    of.songs
        .iter()
        .map(Side::Loaded)
        .chain(
            of.failed
                .iter()
                .map(|(file, name, why)| Side::Failed { file, name, why }),
        )
        .collect()
}

/// The songs of `old` and `new` paired: by file, then by name, then each
/// left alone. In the order of their names.
fn paired<'a>(old: &'a Snapshot, new: &'a Snapshot) -> Vec<(Option<Side<'a>>, Option<Side<'a>>)> {
    let mut was: Vec<Option<Side>> = sides(old).into_iter().map(Some).collect();
    let mut now: Vec<Option<Side>> = sides(new).into_iter().map(Some).collect();
    let mut pairs = Vec::new();
    for same in [
        (|a: &Side, b: &Side| a.file() == b.file()) as fn(&Side, &Side) -> bool,
        |a, b| a.name() == b.name(),
    ] {
        for slot in was.iter_mut() {
            let Some(a) = *slot else { continue };
            if let Some(b) = now
                .iter_mut()
                .find(|b| b.as_ref().is_some_and(|b| same(&a, b)))
            {
                pairs.push((slot.take(), b.take()));
            }
        }
    }
    pairs.extend(was.into_iter().flatten().map(|a| (Some(a), None)));
    pairs.extend(now.into_iter().flatten().map(|b| (None, Some(b))));
    pairs.sort_by(|x, y| {
        let name = |p: &(Option<Side>, Option<Side>)| p.1.or(p.0).map(|s| s.name().to_string());
        name(x).cmp(&name(y))
    });
    pairs
}

pub(super) fn describe(old: &Snapshot, new: &Snapshot, changes: &mut Vec<Change>) {
    for (was, now) in paired(old, new) {
        let Some(here) = now.or(was) else { continue };
        let at = At::Song {
            song: here.name().to_string(),
            file: here.file().to_string(),
        };
        let mut push = |what| {
            changes.push(Change {
                at: at.clone(),
                what,
            })
        };
        if let (Some(was), Some(now)) = (was, now) {
            if was.name() != now.name() {
                push(What::SongRenamed {
                    from: was.name().to_string(),
                    to: now.name().to_string(),
                });
            }
            if was.file() != now.file() {
                push(What::SongMoved {
                    from: was.file().to_string(),
                    to: now.file().to_string(),
                });
            }
        }
        match (was, now) {
            (None, Some(Side::Loaded(song))) => {
                push(What::SongAdded {
                    tracks: song.tracks.iter().map(|t| t.name.clone()).collect(),
                    length_ms: Some(song.length_ms),
                    bpm: song.config.tempo().map(|t| t.bpm),
                });
                // What a new song comes with, beyond its tracks, is as new as
                // it is: someone who did not have the song gets its sections
                // and its lights too.
                added_sections(song.config.sections(), &mut push);
                for show in &song.shows {
                    push(What::LightShowAdded {
                        file: show.file.clone(),
                        cues: show
                            .read
                            .as_ref()
                            .map(|read| read.shows.values().map(Vec::len).sum())
                            .unwrap_or_default(),
                    });
                }
            }
            (None, Some(Side::Failed { why, .. })) => push(What::SongUnreadable {
                old: None,
                new: Some(why.to_string()),
            }),
            (Some(_), None) => push(What::SongRemoved),
            (Some(Side::Loaded(was)), Some(Side::Loaded(now))) => song(was, now, &mut push),
            (Some(was), Some(now)) => {
                let why = |side: Side| match side {
                    Side::Failed { why, .. } => Some(why.to_string()),
                    Side::Loaded(_) => None,
                };
                let unchanged =
                    old.sha256(was.file()) == new.sha256(now.file()) && why(was) == why(now);
                if !unchanged {
                    push(What::SongUnreadable {
                        old: why(was),
                        new: why(now),
                    });
                }
            }
            (None, None) => {}
        }
    }
}

fn song(was: &SongState, now: &SongState, push: &mut impl FnMut(What)) {
    // Lengths are read off the audio's frames: a millisecond is no change.
    if (was.length_ms - now.length_ms).abs() >= 1.0 {
        push(What::Length {
            from_ms: was.length_ms,
            to_ms: now.length_ms,
        });
    }
    settings(&was.config, &now.config, push);
    tracks(&was.tracks, &now.tracks, push);
    for (file, sha) in &now.midi {
        if let Some((_, was_sha)) = was.midi.iter().find(|(f, _)| f == file)
            && was_sha != sha
        {
            push(What::MidiReplaced { file: file.clone() });
        }
    }
    super::lighting::describe(was, now, push);
}

/// What a song's `song.yaml` says of it but its name, tracks and light
/// shows: its tempo map, sections, colours and other settings.
pub(super) fn settings(was: &Song, now: &Song, push: &mut impl FnMut(What)) {
    tempo(was.tempo(), now.tempo(), push);
    sections(was.sections(), now.sections(), push);
    colours(was, now, push);
    let keys: Vec<&'static str> = SongPart::ALL
        .iter()
        .map(|part| part.key())
        // Said by the changes above, the tracks' and the light shows'.
        .filter(|key| !matches!(*key, "name" | "lighting"))
        .collect();
    let parts = differing_parts(was, now, &keys);
    if !parts.is_empty() {
        push(What::SongSettings { parts });
    }
}

fn tempo(was: Option<&TempoConfig>, now: Option<&TempoConfig>, push: &mut impl FnMut(What)) {
    let bpm = |t: Option<&TempoConfig>| t.map(|t| t.bpm);
    if bpm(was) != bpm(now) {
        push(What::Tempo {
            from: bpm(was),
            to: bpm(now),
        });
    }
    let (Some(was), Some(now)) = (was, now) else {
        return;
    };
    if was.time_signature != now.time_signature {
        push(What::TimeSignature {
            from: was.time_signature.clone(),
            to: now.time_signature.clone(),
        });
    }
    let (from_s, to_s) = (was.start.unwrap_or(0.0), now.start.unwrap_or(0.0));
    if from_s != to_s {
        push(What::CountIn {
            from_s,
            to_s,
            from_beats: from_s * was.bpm / 60.0,
            to_beats: to_s * now.bpm / 60.0,
        });
    }
    let points = |t: &TempoConfig| -> BTreeMap<(u32, u64), (f64, TempoPoint)> {
        t.changes
            .iter()
            .map(|c| {
                let beat = c.beat.unwrap_or(1.0);
                (
                    (c.measure, beat.to_bits()),
                    (
                        beat,
                        TempoPoint {
                            bpm: c.bpm,
                            time_signature: c.time_signature.clone(),
                            transition: c.transition,
                        },
                    ),
                )
            })
            .collect()
    };
    let (mut was, mut now) = (points(was), points(now));
    let mut keys: Vec<(u32, u64)> = was.keys().chain(now.keys()).copied().collect();
    keys.sort_by(|a, b| {
        (a.0, f64::from_bits(a.1))
            .partial_cmp(&(b.0, f64::from_bits(b.1)))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    keys.dedup();
    for key in keys {
        let (from, to) = (was.remove(&key), now.remove(&key));
        let beat = f64::from_bits(key.1);
        let (from, to) = (from.map(|p| p.1), to.map(|p| p.1));
        if from != to {
            push(What::TempoChange {
                bar: key.0,
                beat,
                from,
                to,
            });
        }
    }
}

pub(super) fn tracks(was: &[TrackState], now: &[TrackState], push: &mut impl FnMut(What)) {
    // The audio a track plays: its file's contents where the manifest
    // knows them, wherever the file is now, else the file.
    let sound = |t: &TrackState| (t.sha256.clone().or_else(|| t.file.clone()), t.channel);
    let mut removed: Vec<_> = was
        .iter()
        .filter(|t| !now.iter().any(|n| n.name == t.name))
        .collect();
    let mut added: Vec<_> = now
        .iter()
        .filter(|t| !was.iter().any(|o| o.name == t.name))
        .collect();
    // A track taken out and one added that play the same audio: renamed.
    removed.retain(|gone| {
        let Some(i) = added.iter().position(|new| sound(new) == sound(gone)) else {
            return true;
        };
        push(What::TrackRenamed {
            from: gone.name.clone(),
            to: added.remove(i).name.clone(),
        });
        false
    });
    for track in removed {
        push(What::TrackRemoved {
            track: track.name.clone(),
        });
    }
    for track in added {
        push(What::TrackAdded {
            track: track.name.clone(),
        });
    }
    for track in now {
        if let Some(before) = was.iter().find(|t| t.name == track.name)
            && sound(before) != sound(track)
        {
            push(What::AudioReplaced {
                track: track.name.clone(),
                from_ms: before.duration_ms,
                to_ms: track.duration_ms,
            });
        }
    }
}

fn span(section: &Section) -> Span {
    Span {
        start_bar: section.start_measure,
        end_bar: section.end_measure,
        bars: section.end_measure.saturating_sub(section.start_measure),
        start_beat: section.start_beat,
        end_beat: section.end_beat,
    }
}

/// Each section as its name and which of that name's sections it is.
fn tagged(sections: &[Section]) -> Vec<(&str, usize)> {
    let mut tags: Vec<(&str, usize)> = Vec::with_capacity(sections.len());
    for section in sections {
        let n = tags.iter().filter(|(s, _)| *s == section.name).count();
        tags.push((&section.name, n));
    }
    tags
}

fn sections(was: &[Section], now: &[Section], push: &mut impl FnMut(What)) {
    let (old, new) = (tagged(was), tagged(now));
    let mut removed: Vec<usize> = (0..was.len()).filter(|&i| !new.contains(&old[i])).collect();
    let mut added: Vec<usize> = (0..now.len()).filter(|&j| !old.contains(&new[j])).collect();
    // A section taken out and one added over the same bars: renamed.
    removed.retain(|&i| {
        let Some(k) = added.iter().position(|&j| span(&now[j]) == span(&was[i])) else {
            return true;
        };
        let j = added.remove(k);
        push(What::SectionRenamed {
            from: section_ref(was, i),
            to: section_ref(now, j),
            span: span(&now[j]),
        });
        false
    });
    for &i in &removed {
        push(What::SectionRemoved {
            section: section_ref(was, i),
            span: span(&was[i]),
        });
    }
    for &j in &added {
        push(What::SectionAdded {
            section: section_ref(now, j),
            span: span(&now[j]),
        });
    }
    // Those in both, by start in the newer state.
    let mut kept: Vec<(usize, usize)> = (0..now.len())
        .filter_map(|j| Some((old.iter().position(|t| *t == new[j])?, j)))
        .collect();
    kept.sort_by_key(|&(_, j)| (now[j].start_measure, j));
    let mut order_old: Vec<(usize, usize)> = kept.clone();
    order_old.sort_by_key(|&(i, _)| (was[i].start_measure, i));
    let in_order = super::setlist::longest_common(&order_old, &kept);
    for (k, &(i, j)) in kept.iter().enumerate() {
        let (from, to) = (span(&was[i]), span(&now[j]));
        if from.bars != to.bars {
            push(What::SectionResized {
                section: section_ref(now, j),
                from,
                to,
            });
            continue;
        }
        if from.start_bar == to.start_bar && from.start_beat == to.start_beat {
            continue;
        }
        // Its gap from the section before it among those kept, but for the
        // bars of sections added or taken out between them: a section that
        // only moved along with those before it has the same gap.
        let previous = k.checked_sub(1).map(|k| kept[k]);
        let between = |sections: &[Section], picks: &[usize], from: usize, to: usize| -> isize {
            picks
                .iter()
                .filter(|&&p| sections[p].start_measure >= from && sections[p].end_measure <= to)
                .map(|&p| span(&sections[p]).bars as isize)
                .sum()
        };
        let gap = |sections: &[Section], picks: &[usize], previous: Option<usize>, at: usize| {
            let from = previous.map_or(1, |p| sections[p].end_measure);
            let to = sections[at].start_measure;
            to as isize - from as isize - between(sections, picks, from, to)
        };
        let moved = !in_order.contains(&(i, j))
            || gap(was, &removed, previous.map(|p| p.0), i)
                != gap(now, &added, previous.map(|p| p.1), j);
        if moved {
            push(What::SectionMoved {
                section: section_ref(now, j),
                from,
                to,
            });
        }
    }
}

fn colours(was: &Song, now: &Song, push: &mut impl FnMut(What)) {
    let none = BTreeMap::new();
    let mut slots: Vec<&String> = was.palette().keys().chain(now.palette().keys()).collect();
    slots.sort();
    slots.dedup();
    for slot in slots {
        let (from, to) = (was.palette().get(slot), now.palette().get(slot));
        if from != to {
            push(What::SongColour {
                slot: slot.clone(),
                from: from.map(|c| colour(c, &none)),
                to: to.map(|c| colour(c, &none)),
            });
        }
    }
}

/// Every section of a song that is new, as added.
pub(super) fn added_sections(sections: &[Section], push: &mut impl FnMut(What)) {
    for i in 0..sections.len() {
        push(What::SectionAdded {
            section: section_ref(sections, i),
            span: span(&sections[i]),
        });
    }
}
