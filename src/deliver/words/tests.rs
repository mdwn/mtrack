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
//! Each sentence and button of the rig's surfaces, from a status made by
//! hand.

use std::collections::BTreeMap;

use super::*;
use crate::deliver::take::{Arrived, ChangedHere, SetAside, UndoTo};

/// A time today, at `hh:mm` where the rig is, as a status gives it.
fn today_at(hh: i8, mm: i8) -> String {
    let tz = jiff::tz::TimeZone::system();
    jiff::Timestamp::now()
        .to_zoned_datetime(tz)
        .with()
        .hour(hh)
        .minute(mm)
        .second(0)
        .build()
        .unwrap()
        .timestamp()
        .to_string()
}

/// The status of a rig that plays v14 and has Hold On and Neon.
fn plays_v14() -> Status {
    Status {
        format: 1,
        project_dir: "/var/lib/mtrack".into(),
        plays: Some(14),
        plays_source: Some("the hub".into()),
        changed_here: Vec::new(),
        arrived: None,
        set_aside: Vec::new(),
        would_set_aside: Vec::new(),
        undo: None,
        waits_for_song: false,
        fetch_waits: None,
        playing: None,
        taken: None,
        refused: None,
        names: BTreeMap::from([
            ("songs/Hold On".to_string(), "Hold On".to_string()),
            ("songs/Neon".to_string(), "Neon".to_string()),
        ]),
    }
}

fn v15(whole: bool) -> Arrived {
    Arrived {
        version: 15,
        source: "the hub".into(),
        whole,
        have_bytes: if whole { 240_000_000 } else { 130_000_000 },
        total_bytes: 240_000_000,
        sent: None,
        by: Some("Alex".into()),
        changes: vec!["songs/Hold On".into(), "songs/Neon".into()],
        stopped: None,
    }
}

fn hold_on_changed_on_the_web_page() -> ChangedHere {
    ChangedHere {
        unit: "songs/Hold On".into(),
        place: Where::Web,
        device: None,
        at: Some(today_at(16, 40)),
    }
}

fn texts(lines: &[Line]) -> Vec<&str> {
    lines.iter().map(|line| line.text.as_str()).collect()
}

fn labels(line: &Line) -> Vec<&str> {
    line.actions.iter().map(|a| a.label.as_str()).collect()
}

#[test]
fn plays() {
    assert_eq!(texts(&lines(&plays_v14())), ["This rig plays v14."]);
    let mut status = plays_v14();
    status.plays = Some(15);
    status.changed_here = vec![hold_on_changed_on_the_web_page()];
    assert_eq!(
        texts(&lines(&status)),
        ["This rig plays v15, with Hold On as changed here on the web page at 16:40."]
    );
}

#[test]
fn a_fetch_that_waits_for_the_song() {
    let mut status = plays_v14();
    status.fetch_waits = Some(15);
    status.playing = Some("Hold On".into());
    assert_eq!(
        texts(&lines(&status)),
        [
            "This rig plays v14.",
            "v15 waits at the hub until Hold On ends: nothing is fetched while a song plays."
        ]
    );

    // Part of it here, and why an earlier fetch stopped no longer the point.
    status.arrived = Some(Arrived {
        stopped: Some(crate::deliver::arrival::Stopped {
            at: "2026-12-09T17:52:00Z".into(),
            cause: "the connection dropped at 17:52".into(),
        }),
        ..v15(false)
    });
    assert_eq!(
        one_line(&status).as_deref(),
        Some(
            "v15 waits at 130 of 240 MB until Hold On ends: nothing is fetched while a song \
             plays."
        )
    );

    // The song has just ended, and the fetch is about to begin.
    status.playing = None;
    assert!(
        one_line(&status)
            .unwrap()
            .starts_with("v15 waits at 130 of 240 MB until the song ends:")
    );

    // An earlier version, here whole, can be taken all the same.
    status.fetch_waits = Some(16);
    status.arrived = Some(v15(true));
    assert!(texts(&lines(&status))[1].starts_with("v15 has arrived."));
}

#[test]
fn stopped_arriving() {
    let mut status = plays_v14();
    status.arrived = Some(Arrived {
        source: "files.example.org".into(),
        stopped: Some(crate::deliver::arrival::Stopped {
            at: "2026-12-09T17:52:00Z".into(),
            cause: "the connection dropped at 17:52".into(),
        }),
        ..v15(false)
    });
    assert_eq!(
        texts(&lines(&status))[1],
        "v15 stopped arriving at 130 of 240 MB: the connection dropped at 17:52. Nothing that \
         plays was changed: this rig still plays v14. The 130 MB fetched are kept, to carry on. \
         Run the same pull to carry on."
    );
    assert_eq!(
        stopped(
            15,
            0,
            400_000,
            "files.example.org can't be reached",
            None,
            None,
            "files.example.org"
        ),
        "v15 stopped arriving at 0.0 of 0.4 MB: files.example.org can't be reached. Nothing \
         that plays was changed. Run the same pull to carry on."
    );
    assert_eq!(
        stopped(
            15,
            130_000_000,
            240_000_000,
            "the connection dropped at 17:52",
            Some(14),
            Some(HUB),
            HUB
        ),
        "v15 stopped arriving at 130 of 240 MB: the connection dropped at 17:52. Nothing that \
         plays was changed: this rig still plays v14. The 130 MB fetched are kept, to carry on. \
         It carries on by itself when it can."
    );
}

#[test]
fn arriving() {
    let mut status = plays_v14();
    status.arrived = Some(Arrived {
        source: "files.example.org".into(),
        ..v15(false)
    });
    assert_eq!(
        texts(&lines(&status))[1],
        "v15 is arriving from files.example.org: 130 of 240 MB. Nothing on this rig changes \
         until someone takes it."
    );
}

#[test]
fn arrived() {
    let mut status = plays_v14();
    let mut arrived = v15(true);
    arrived.sent = Some("2026-12-08T17:20:00Z".into());
    status.arrived = Some(arrived);
    let shown = lines(&status);
    let sent = clock_of_day("2026-12-08T17:20:00Z");
    assert_eq!(
        texts(&shown)[1..],
        [
            format!(
                "v15 has arrived. From the hub · sent {sent} by Alex · changes Hold On and Neon."
            ),
            "Nothing on this rig changes until someone takes it.".to_string(),
        ]
    );
    assert_eq!(labels(&shown[1]), ["Take v15", "Not now"]);
    assert_eq!(shown[1].actions[0].kind, ActionKind::Take);
    assert_eq!(shown[1].actions[1].kind, ActionKind::NotNow);
}

/// "Tue 17:20", as the rig's clock says it.
fn clock_of_day(at: &str) -> String {
    at.parse::<jiff::Timestamp>()
        .unwrap()
        .to_zoned_datetime(jiff::tz::TimeZone::system())
        .strftime("%a %H:%M")
        .to_string()
}

#[test]
fn both_changed_and_playing() {
    let mut status = plays_v14();
    status.changed_here = vec![hold_on_changed_on_the_web_page()];
    status.arrived = Some(v15(true));
    status.would_set_aside = vec!["songs/Hold On".into()];
    status.playing = Some("Hold On".into());
    let shown = lines(&status);
    assert_eq!(
        texts(&shown)[2..],
        [
            "Hold On was changed here at 16:40, on the web page. v15 changes Hold On too. \
             Taking v15 keeps the rig's Hold On; v15's Hold On is set aside on the rig, and you \
             can switch to it later.",
            "Hold On is playing. A take waits until it ends.",
            "Nothing on this rig changes until someone takes it.",
        ]
    );
    assert_eq!(
        labels(&shown[3]),
        ["Take v15, keep the rig's Hold On", "Not now"]
    );
}

#[test]
fn waiting_and_cancelled() {
    let mut status = plays_v14();
    status.arrived = Some(v15(true));
    status.waits_for_song = true;
    status.playing = Some("Hold On".into());
    let shown = lines(&status);
    assert_eq!(
        texts(&shown)[1..],
        ["This rig takes v15 when Hold On ends. It keeps playing v14 until then."]
    );
    assert_eq!(labels(&shown[1]), ["Cancel"]);
    assert_eq!(cancelled(Some(14)), "Cancelled. This rig stays on v14.");
}

#[test]
fn taken_with_a_unit_kept_and_swapped() {
    let mut status = plays_v14();
    status.plays = Some(15);
    status.undo = Some(UndoTo {
        back_to: Some(14),
        source: Some("the hub".into()),
    });
    status.taken = Some(TakenAt {
        at: today_at(18, 5),
        place: Where::Phone,
        device: Some("Moose's iPhone".into()),
    });
    let shown = lines(&status);
    assert_eq!(
        texts(&shown),
        ["This rig plays v15. Taken at 18:05, from Moose's iPhone."]
    );
    assert_eq!(labels(&shown[0]), ["Undo the take (back to v14)"]);

    status.changed_here = vec![hold_on_changed_on_the_web_page()];
    status.set_aside = vec![SetAside {
        unit: "songs/Hold On".into(),
        from_version: 15,
        path: ".mtrack/arrivals/set-aside/v15/songs/Hold On".into(),
        copy: Copy::Arrival,
    }];
    let shown = lines(&status);
    assert_eq!(
        texts(&shown)[1],
        "Set aside: v15's Hold On, in `.mtrack/arrivals/set-aside/v15/songs/Hold On/`."
    );
    assert_eq!(labels(&shown[1]), ["Use v15's Hold On instead"]);
    assert_eq!(shown[1].actions[0].unit.as_deref(), Some("songs/Hold On"));

    status.changed_here.clear();
    status.set_aside[0].copy = Copy::Rig;
    let shown = lines(&status);
    assert_eq!(
        texts(&shown)[1],
        "Hold On is now v15's. The rig's Hold On is set aside."
    );
    assert_eq!(labels(&shown[1]), ["Use the rig's Hold On again"]);
}

#[test]
fn refused() {
    let mut status = plays_v14();
    status.refused = Some("v15 can't be taken: it does not load. This rig still plays v14.".into());
    assert_eq!(
        texts(&lines(&status))[1],
        "v15 can't be taken: it does not load. This rig still plays v14."
    );
}

#[test]
fn where_a_change_was_made_is_said() {
    assert_eq!(place(Where::Web, None), "on the web page");
    assert_eq!(
        place(Where::Phone, Some("Moose's iPhone")),
        "from Moose's iPhone"
    );
    assert_eq!(place(Where::Mcp, None), "through an assistant");
    assert_eq!(place(Where::Terminal, Some("pi")), "in a terminal (pi)");
    assert_eq!(place(Where::ByHand, None), "by hand");
}

/// A rig that plays a v4 copied in by rsync while the hub's v4 arrives.
fn two_v4s() -> Status {
    let mut status = plays_v14();
    status.plays = Some(4);
    status.plays_source = Some(".mtrack/arrivals/next".into());
    status.arrived = Some(Arrived {
        version: 4,
        ..v15(true)
    });
    status
}

#[test]
fn two_versions_of_one_number_are_named_by_their_sources() {
    let mut status = two_v4s();
    let shown = lines(&status);
    assert_eq!(
        texts(&shown)[..2],
        [
            "This rig plays v4 from .mtrack/arrivals/next.",
            "v4 from the hub has arrived · sent by Alex · changes Hold On and Neon."
        ]
    );
    assert_eq!(labels(&shown[1])[0], "Take v4 from the hub");

    status.playing = Some("Long Haul".into());
    status.waits_for_song = true;
    assert_eq!(
        texts(&lines(&status))[1],
        "This rig takes v4 from the hub when Long Haul ends. It keeps playing v4 from \
         .mtrack/arrivals/next until then."
    );

    let mut arriving = two_v4s();
    arriving.arrived = Some(Arrived {
        version: 4,
        ..v15(false)
    });
    assert_eq!(
        texts(&lines(&arriving))[1],
        "v4 from the hub is arriving: 130 of 240 MB. Nothing on this rig changes until someone \
         takes it."
    );
    assert_eq!(
        stopped(
            4,
            130_000_000,
            240_000_000,
            "the connection dropped at 17:35",
            Some(4),
            Some(".mtrack/arrivals/next"),
            HUB
        ),
        "v4 from the hub stopped arriving at 130 of 240 MB: the connection dropped at 17:35. \
         Nothing that plays was changed: this rig still plays v4 from .mtrack/arrivals/next. \
         The 130 MB fetched are kept, to carry on. It carries on by itself when it can."
    );
}

#[test]
fn an_undo_back_to_another_sources_version_of_the_same_number_names_both() {
    let mut status = plays_v14();
    status.plays = Some(4);
    status.undo = Some(UndoTo {
        back_to: Some(4),
        source: Some(".mtrack/arrivals/next".into()),
    });
    status.taken = Some(TakenAt {
        at: today_at(22, 48),
        place: Where::Phone,
        device: Some("Pixel 10 Pro Fold".into()),
    });
    let shown = lines(&status);
    assert_eq!(
        texts(&shown),
        ["This rig plays v4 from the hub. Taken at 22:48, from Pixel 10 Pro Fold."]
    );
    assert_eq!(
        labels(&shown[0]),
        ["Undo the take (back to v4 from .mtrack/arrivals/next)"]
    );
}

#[test]
fn versions_of_one_number_from_one_source_are_named_as_ever() {
    let mut status = two_v4s();
    status.plays_source = Some("the hub".into());
    status.arrived.as_mut().unwrap().whole = false;
    assert!(texts(&lines(&status))[1].starts_with("v4 is arriving from the hub:"));
}

#[test]
fn a_take_refused_by_the_lock_says_what_it_would_take() {
    let mut status = plays_v14();
    assert_eq!(
        locked_take(&status),
        "Player is locked. Unlock to make changes."
    );
    status.arrived = Some(v15(true));
    assert_eq!(
        locked_take(&status),
        "Player is locked. Unlock it to take v15."
    );
    assert_eq!(
        locked_take(&two_v4s()),
        "Player is locked. Unlock it to take v4 from the hub."
    );
}
