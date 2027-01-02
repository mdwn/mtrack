// Copyright (C) 2027 Michael Wilson <mike@mdwn.dev>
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
//! What a rig's own surfaces (its web page, its TUI and the command line's
//! prose) say of a delivery, from its [`Status`]: each sentence once, here,
//! so every surface says the same. The phone app is told these lines with
//! the status, and says them as they are, but that it leaves out the
//! set-aside copy's path: the one part of a line in backquotes.
//!
//! On the rig's own surfaces the rig is "this rig", and a change made on it
//! is "changed here".

use serde::Serialize;

use super::record::Where;
use super::take::{ChangedHere, Copy, Status, TakenAt};
use super::units::listed;

/// What a button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    Take,
    NotNow,
    Cancel,
    Undo,
    /// Puts the arrival's set-aside copy of a unit in place.
    UseSetAside,
    /// Puts the rig's set-aside copy of a unit back.
    UseRigs,
}

/// A button: what it does, what it says, and the unit it is for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Action {
    pub kind: ActionKind,
    pub label: String,
    pub unit: Option<String>,
}

/// What a line is about, so a surface can put away the arrival's lines on
/// Not now and keep the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    /// What the rig plays, and its take's undo.
    Plays,
    /// A set-aside copy.
    SetAside,
    /// What has arrived, is arriving, waits, or can't be taken.
    Arrival,
}

/// A sentence, with the buttons that go under it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Line {
    pub part: Part,
    pub text: String,
    pub actions: Vec<Action>,
}

fn line(part: Part, text: String) -> Line {
    Line {
        part,
        text,
        actions: Vec::new(),
    }
}

fn action(kind: ActionKind, label: String, unit: Option<&str>) -> Action {
    Action {
        kind,
        label,
        unit: unit.map(str::to_string),
    }
}

/// When something was done, as a clock says it: "16:40" today, "Tue 17:20"
/// another day.
pub fn clock(at: &str) -> String {
    let Ok(time) = at.parse::<jiff::Timestamp>() else {
        return at.to_string();
    };
    let tz = jiff::tz::TimeZone::system();
    let zoned = time.to_zoned_datetime(tz.clone());
    let today = jiff::Timestamp::now().to_zoned_datetime(tz).date();
    if zoned.date() == today {
        zoned.strftime("%H:%M").to_string()
    } else {
        zoned.strftime("%a %H:%M").to_string()
    }
}

/// When something was sent, which says its day: "Tue 17:20".
fn day_clock(at: &str) -> String {
    match at.parse::<jiff::Timestamp>() {
        Ok(time) => time
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .strftime("%a %H:%M")
            .to_string(),
        Err(_) => at.to_string(),
    }
}

/// Where something was done, as it is said: "on the web page", "from
/// Moose's iPhone", "in a terminal (pi)".
pub fn place(place: Where, device: Option<&str>) -> String {
    match (place, device) {
        (Where::Web, _) => "on the web page".to_string(),
        (Where::Phone, Some(device)) => format!("from {device}"),
        (Where::Phone, None) => "from a phone".to_string(),
        (Where::Mcp, _) => "through an assistant".to_string(),
        (Where::Terminal, Some(user)) => format!("in a terminal ({user})"),
        (Where::Terminal, None) => "in a terminal".to_string(),
        (Where::ByHand, _) => "by hand".to_string(),
        (Where::Hub, _) => "because it was taken in the hub".to_string(),
    }
}

/// A size as the arriving line says it, to the precision `total` is said
/// to: "130", or "0.4" under 10 MB.
fn mb(bytes: u64, total: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    if total < 10_000_000 {
        format!("{mb:.1}")
    } else {
        format!("{mb:.0}")
    }
}

/// Sizes as the arriving line says them: "130 of 240 MB".
pub fn megabytes(have: u64, total: u64) -> String {
    format!("{} of {} MB", mb(have, total), mb(total, total))
}

/// How a version is named: "v15", or "v15 from the hub" when `clashes`,
/// another version the same lines name having its number and another
/// source (a rig that plays a v4 copied in by rsync while the hub's v4
/// arrives). Each source numbers its own versions, so only the source
/// tells two such apart.
fn said(version: u64, source: Option<&str>, clashes: bool) -> String {
    match source {
        Some(source) if clashes => format!("v{version} from {source}"),
        _ => format!("v{version}"),
    }
}

/// Whether `version` from `source` and the version the rig plays,
/// `plays` from `plays_source`, share a number and not a source.
fn clash(
    version: Option<u64>,
    source: Option<&str>,
    plays: Option<u64>,
    plays_source: Option<&str>,
) -> bool {
    version.is_some() && version == plays && source != plays_source
}

/// "v15 stopped arriving at 130 of 240 MB: the connection dropped at 17:52.
/// Nothing that plays was changed: this rig still plays v14. The 130 MB
/// fetched are kept, to carry on. Run the same pull to carry on."
pub fn stopped(
    version: u64,
    have: u64,
    total: u64,
    cause: &str,
    plays: Option<u64>,
    plays_source: Option<&str>,
    source: &str,
) -> String {
    let clashes = clash(Some(version), Some(source), plays, plays_source);
    let mut text = format!(
        "{} stopped arriving at {}: {cause}. Nothing that plays was changed",
        said(version, Some(source), clashes),
        megabytes(have, total)
    );
    match plays {
        Some(plays) => text.push_str(&format!(
            ": this rig still plays {}.",
            said(plays, plays_source, clashes)
        )),
        None => text.push('.'),
    }
    if have > 0 {
        text.push_str(&format!(
            " The {} MB fetched are kept, to carry on.",
            mb(have, total)
        ));
    }
    text.push_str(if source == HUB {
        " It carries on by itself when it can."
    } else {
        " Run the same pull to carry on."
    });
    text
}

/// How the hub is named as a source. A paired rig fetches from it by
/// itself, so what stops carries on without anyone running anything.
pub const HUB: &str = "the hub";

/// Whether the version the rig plays shares its number, and not its
/// source, with what has arrived or with what an undo goes back to: the
/// lines then name each by its source too.
fn plays_clashes(status: &Status) -> (bool, bool) {
    let plays_source = status.plays_source.as_deref();
    let arrival = status.arrived.as_ref().is_some_and(|arrived| {
        clash(
            Some(arrived.version),
            Some(&arrived.source),
            status.plays,
            plays_source,
        )
    });
    let undo = status.undo.as_ref().is_some_and(|undo| {
        clash(
            undo.back_to,
            undo.source.as_deref(),
            status.plays,
            plays_source,
        )
    });
    (arrival, undo)
}

/// "This rig plays v14." / "…plays v15, with Hold On as changed here on the
/// web page at 16:40." / "This rig plays v4 from .mtrack/arrivals/next."
/// when the hub's v4 has arrived.
pub fn plays(status: &Status) -> Option<String> {
    let (arrival, undo) = plays_clashes(status);
    let version = said(
        status.plays?,
        status.plays_source.as_deref(),
        arrival || undo,
    );
    if status.changed_here.is_empty() {
        return Some(format!("This rig plays {version}."));
    }
    let clauses: Vec<String> = status
        .changed_here
        .iter()
        .map(|changed| {
            let name = name(status, &changed.unit);
            let at = changed
                .at
                .as_deref()
                .map(|at| format!(" at {}", clock(at)))
                .unwrap_or_default();
            format!(
                "{name} as changed here {}{at}",
                place(changed.place, changed.device.as_deref())
            )
        })
        .collect();
    Some(format!(
        "This rig plays {version}, with {}.",
        listed(&clauses)
    ))
}

fn name<'a>(status: &'a Status, unit: &'a str) -> &'a str {
    status.names.get(unit).map_or(unit, String::as_str)
}

/// "Taken at 18:05, from Moose's iPhone."
fn taken(taken: &TakenAt) -> String {
    format!(
        "Taken at {}, {}.",
        clock(&taken.at),
        place(taken.place, taken.device.as_deref())
    )
}

/// The rig's own copy of what changed here, by unit.
fn change<'a>(status: &'a Status, unit: &str) -> Option<&'a ChangedHere> {
    status.changed_here.iter().find(|c| c.unit == unit)
}

/// What a rig's surfaces say of `status`, line by line, with their buttons.
pub fn lines(status: &Status) -> Vec<Line> {
    let mut lines = Vec::new();
    let (arrival_clashes, undo_clashes) = plays_clashes(status);
    let plays_source = status.plays_source.as_deref();
    let stays = status.plays.map_or("what it has".to_string(), |v| {
        said(v, plays_source, arrival_clashes)
    });

    if let Some(plays_line) = plays(status) {
        let mut first = line(Part::Plays, plays_line);
        if let (Some(undo), Some(taken_at)) = (&status.undo, &status.taken) {
            first.text = format!("{} {}", first.text, taken(taken_at));
            first.actions.push(action(
                ActionKind::Undo,
                match undo.back_to {
                    Some(back) => format!(
                        "Undo the take (back to {})",
                        said(back, undo.source.as_deref(), undo_clashes)
                    ),
                    None => "Undo the take".to_string(),
                },
                None,
            ));
        }
        lines.push(first);
    }

    if let Some(version) = status.plays {
        for aside in &status.set_aside {
            let name = name(status, &aside.unit);
            lines.push(match aside.copy {
                Copy::Arrival => Line {
                    part: Part::SetAside,
                    text: format!("Set aside: v{version}'s {name}, in `{}/`.", aside.path),
                    actions: vec![action(
                        ActionKind::UseSetAside,
                        format!("Use v{version}'s {name} instead"),
                        Some(&aside.unit),
                    )],
                },
                Copy::Rig => Line {
                    part: Part::SetAside,
                    text: format!("{name} is now v{version}'s. The rig's {name} is set aside."),
                    actions: vec![action(
                        ActionKind::UseRigs,
                        format!("Use the rig's {name} again"),
                        Some(&aside.unit),
                    )],
                },
            });
        }
    }

    if let Some(refused) = &status.refused {
        lines.push(line(Part::Arrival, refused.clone()));
    }

    if let Some(version) = status.fetch_waits
        && status.arrived.as_ref().is_none_or(|arrived| !arrived.whole)
    {
        let clashes = clash(Some(version), Some(HUB), status.plays, plays_source);
        let at = match &status.arrived {
            Some(arrived) if arrived.version == version && arrived.have_bytes > 0 => {
                format!("at {}", megabytes(arrived.have_bytes, arrived.total_bytes))
            }
            _ => "at the hub".to_string(),
        };
        lines.push(line(
            Part::Arrival,
            format!(
                "{} waits {at} until {} ends: nothing is fetched while a song plays.",
                said(version, Some(HUB), clashes),
                status.playing.as_deref().unwrap_or("the song")
            ),
        ));
        return lines;
    }

    let Some(arrived) = &status.arrived else {
        return lines;
    };
    let version = arrived.version;
    let arriving = said(version, Some(&arrived.source), arrival_clashes);
    if status.waits_for_song {
        let ends = status.playing.as_deref().unwrap_or("the song");
        lines.push(Line {
            part: Part::Arrival,
            text: format!(
                "This rig takes {arriving} when {ends} ends. It keeps playing {stays} until \
                 then."
            ),
            actions: vec![action(ActionKind::Cancel, "Cancel".to_string(), None)],
        });
        return lines;
    }
    if !arrived.whole {
        if status.refused.is_none() {
            lines.push(line(
                Part::Arrival,
                match &arrived.stopped {
                    Some(why) => stopped(
                        version,
                        arrived.have_bytes,
                        arrived.total_bytes,
                        &why.cause,
                        status.plays,
                        plays_source,
                        &arrived.source,
                    ),
                    None => format!(
                        "{arriving} is arriving{}: {}. Nothing on this rig changes until \
                         someone takes it.",
                        // Said already when it clashes.
                        if arrival_clashes {
                            String::new()
                        } else {
                            format!(" from {}", arrived.source)
                        },
                        megabytes(arrived.have_bytes, arrived.total_bytes)
                    ),
                },
            ));
        }
        return lines;
    }

    let mut text = if arrival_clashes {
        format!("{arriving} has arrived")
    } else {
        format!("v{version} has arrived. From {}", arrived.source)
    };
    match (&arrived.sent, &arrived.by) {
        (Some(sent), Some(by)) => text.push_str(&format!(" · sent {} by {by}", day_clock(sent))),
        (Some(sent), None) => text.push_str(&format!(" · sent {}", day_clock(sent))),
        (None, Some(by)) => text.push_str(&format!(" · sent by {by}")),
        (None, None) => {}
    }
    if !arrived.changes.is_empty() {
        let names: Vec<String> = arrived
            .changes
            .iter()
            .map(|unit| name(status, unit).to_string())
            .collect();
        text.push_str(&format!(" · changes {}", listed(&names)));
    }
    text.push('.');
    lines.push(line(Part::Arrival, text));

    for unit in &status.would_set_aside {
        let name = name(status, unit);
        let (at, by) = match change(status, unit) {
            Some(changed) => (
                changed
                    .at
                    .as_deref()
                    .map(|at| format!(" at {}", clock(at)))
                    .unwrap_or_default(),
                place(changed.place, changed.device.as_deref()),
            ),
            None => (String::new(), place(Where::ByHand, None)),
        };
        lines.push(line(
            Part::Arrival,
            format!(
                "{name} was changed here{at}, {by}. {arriving} changes {name} too. Taking \
             {arriving} keeps the rig's {name}; v{version}'s {name} is set aside on the rig, \
             and you can switch to it later."
            ),
        ));
    }
    if let Some(song) = &status.playing {
        lines.push(line(
            Part::Arrival,
            format!("{song} is playing. A take waits until it ends."),
        ));
    }
    let kept: Vec<String> = status
        .would_set_aside
        .iter()
        .map(|unit| name(status, unit).to_string())
        .collect();
    let take = if kept.is_empty() {
        format!("Take {arriving}")
    } else {
        format!("Take {arriving}, keep the rig's {}", listed(&kept))
    };
    // The buttons go under the last sentence that says what a take does,
    // and the rule under them.
    if let Some(last) = lines.last_mut() {
        last.actions = vec![
            action(ActionKind::Take, take, None),
            action(ActionKind::NotNow, "Not now".to_string(), None),
        ];
    }
    lines.push(line(
        Part::Arrival,
        "Nothing on this rig changes until someone takes it.".to_string(),
    ));
    lines
}

/// The one line a surface with room for one says: what has arrived (or is
/// arriving, waits, or can't be taken), else what the rig plays.
pub fn one_line(status: &Status) -> Option<String> {
    let lines = lines(status);
    lines
        .iter()
        .find(|line| line.part == Part::Arrival)
        .or_else(|| lines.first())
        .map(|line| line.text.clone())
}

/// What a take asked for on a locked player is told: the lock's own words,
/// and what it would take ("Player is locked. Unlock it to take v15.").
/// A take the hub decides is not refused: the lock keeps out what is done
/// at the rig, and the hub's target is the band's decision.
pub fn locked_take(status: &Status) -> String {
    let locked = crate::player::LockedError.to_string();
    match &status.arrived {
        Some(arrived) if arrived.whole => {
            let (clashes, _) = plays_clashes(status);
            format!(
                "Player is locked. Unlock it to take {}.",
                said(arrived.version, Some(&arrived.source), clashes)
            )
        }
        _ => locked,
    }
}

/// What a Cancel says.
pub fn cancelled(plays: Option<u64>) -> String {
    match plays {
        Some(version) => format!("Cancelled. This rig stays on v{version}."),
        None => "Cancelled. This rig stays as it is.".to_string(),
    }
}

#[cfg(test)]
mod tests;
