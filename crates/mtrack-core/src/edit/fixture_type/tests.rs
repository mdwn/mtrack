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

use super::*;

const FILE: &str = "# Imported from pb15.gdtf (\"PB15\" by Astera).\n\
                    # Channels come from the GDTF; this file carries only overrides.\n\
                    fixture_type \"Astera-PixelBrick\"\n  \
                    from gdtf(\"lighting/library/pb15.gdtf\"  )\n{\n  \
                    # measured on the rig\n  \
                    special_cases: [\"Wash\"]\n}\n";

fn limits(name: &str, pan: Option<f64>, tilt: Option<f64>) -> FixtureSettings {
    FixtureSettings {
        name: name.to_string(),
        movement: MovementLimits {
            max_pan_speed: pan,
            max_tilt_speed: tilt,
        },
        strobe_curve: None,
    }
}

fn curve(curve: Option<StrobeCurve>) -> FixtureSettings {
    FixtureSettings {
        strobe_curve: curve,
        ..limits("Astera-PixelBrick", None, None)
    }
}

/// `op` applied to `text`, then its inverse to the result: the text it was
/// applied to, byte for byte. The result.
fn taken_back(text: &str, op: &FixtureTypeOp) -> String {
    let mut edited = text.to_string();
    let applied = apply(&mut edited, op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
    let mut back = edited.clone();
    apply(&mut back, &applied.inverse).unwrap_or_else(|e| panic!("{:?}: {e}", applied.inverse));
    assert_eq!(
        back, text,
        "{op:?} was not taken back by {:?}",
        applied.inverse
    );
    let json = serde_json::to_string(&applied.inverse).unwrap();
    assert_eq!(
        serde_json::from_str::<FixtureTypeOp>(&json).unwrap(),
        applied.inverse
    );
    edited
}

#[test]
fn every_operation_is_listed_by_its_name() {
    let ops = [
        FixtureTypeOp::Rename {
            from: "a".into(),
            to: "b".into(),
        },
        FixtureTypeOp::SetMovement {
            fixture_type: "t".into(),
            value: None,
            text: None,
            at: None,
        },
        FixtureTypeOp::SetStrobeCurve {
            fixture_type: "t".into(),
            value: None,
            text: None,
            at: None,
        },
        FixtureTypeOp::SetFile {
            text: String::new(),
        },
    ];
    let names: Vec<&str> = ops.iter().map(FixtureTypeOp::name).collect();
    let listed: Vec<&str> = OPERATIONS.iter().map(|o| o.name).collect();
    assert_eq!(names, listed);
}

#[test]
fn the_strobe_curve_is_added_changed_and_removed_keeping_comments() {
    let added = settings(FILE, "Astera-PixelBrick", &curve(Some(StrobeCurve::Linear))).unwrap();
    assert!(
        added.ends_with(
            "  # measured on the rig\n  special_cases: [\"Wash\"]\n  strobe_curve: linear\n}\n"
        ),
        "{added}"
    );
    assert_eq!(
        current_settings(&added, "Astera-PixelBrick")
            .unwrap()
            .strobe_curve,
        Some(StrobeCurve::Linear)
    );
    let both = settings(
        &added,
        "Astera-PixelBrick",
        &FixtureSettings {
            strobe_curve: Some(StrobeCurve::Linear),
            ..limits("Astera-PixelBrick", Some(240.0), None)
        },
    )
    .unwrap();
    assert!(both.contains("  strobe_curve: linear\n"), "{both}");
    assert!(
        both.contains("  movement { max_pan_speed: 240deg/s }\n"),
        "{both}"
    );
    // A comment on the statement's line stays, and so does the line.
    let commented = both.replace(
        "strobe_curve: linear",
        "strobe_curve: linear # measured 2026-10",
    );
    let removed = settings(
        &commented,
        "Astera-PixelBrick",
        &limits("Astera-PixelBrick", Some(240.0), None),
    )
    .unwrap();
    assert!(!removed.contains("strobe_curve"), "{removed}");
    assert!(removed.contains("  # measured 2026-10\n"), "{removed}");
    let changed = settings(
        &added,
        "Astera-PixelBrick",
        &curve(Some(StrobeCurve::Declared)),
    )
    .unwrap();
    assert_eq!(changed, added.replace("linear", "declared"));
    let back = settings(&added, "Astera-PixelBrick", &curve(None)).unwrap();
    assert_eq!(back, FILE);
}

#[test]
fn the_current_settings_change_nothing() {
    let current = current_settings(FILE, "Astera-PixelBrick").unwrap();
    assert_eq!(current.name, "Astera-PixelBrick");
    assert_eq!(settings(FILE, "Astera-PixelBrick", &current).unwrap(), FILE);
}

#[test]
fn a_rename_keeps_comments_path_and_body() {
    let out = settings(FILE, "Astera-PixelBrick", &limits("Brick", None, None)).unwrap();
    assert_eq!(
        out,
        FILE.replace(
            "fixture_type \"Astera-PixelBrick\"",
            "fixture_type \"Brick\""
        )
    );
}

#[test]
fn movement_limits_are_added_replaced_and_removed_on_their_own_line() {
    let added = settings(
        FILE,
        "Astera-PixelBrick",
        &limits("Astera-PixelBrick", Some(240.0), None),
    )
    .unwrap();
    assert!(
        added.ends_with("  special_cases: [\"Wash\"]\n  movement { max_pan_speed: 240deg/s }\n}\n"),
        "{added}"
    );
    let replaced = settings(
        &added,
        "Astera-PixelBrick",
        &limits("Astera-PixelBrick", Some(240.0), Some(180.5)),
    )
    .unwrap();
    assert!(
        replaced.contains("  movement { max_pan_speed: 240deg/s max_tilt_speed: 180.5deg/s }\n"),
        "{replaced}"
    );
    let removed = settings(
        &replaced,
        "Astera-PixelBrick",
        &limits("Astera-PixelBrick", None, None),
    )
    .unwrap();
    assert_eq!(removed, FILE);
}

#[test]
fn an_empty_body_gains_its_block_inside_the_braces() {
    let file = "fixture_type \"B\" from gdtf(\"a.gdtf\") {\n}\n";
    let out = settings(file, "B", &limits("B", None, Some(90.0))).unwrap();
    assert_eq!(
        out,
        "fixture_type \"B\" from gdtf(\"a.gdtf\") {\n  movement { max_tilt_speed: 90deg/s }\n}\n"
    );
    let one_line = "fixture_type \"B\" from gdtf(\"a.gdtf\") {}\n";
    let out = settings(one_line, "B", &limits("B", Some(1.0), None)).unwrap();
    assert_eq!(
        current_settings(&out, "B").unwrap().movement.max_pan_speed,
        Some(1.0),
        "{out}"
    );
}

#[test]
fn another_type_in_the_file_is_left_alone() {
    let file = format!("{FILE}\nfixture_type \"Other\" from gdtf(\"b.gdtf\") {{\n}}\n");
    let out = settings(&file, "Other", &limits("Renamed", None, None)).unwrap();
    assert!(out.starts_with(FILE), "{out}");
    assert!(
        out.ends_with("fixture_type \"Renamed\" from gdtf(\"b.gdtf\") {\n}\n"),
        "{out}"
    );
}

#[test]
fn refusals_say_why() {
    let bad = |s: FixtureSettings| {
        settings(FILE, "Astera-PixelBrick", &s)
            .unwrap_err()
            .to_string()
    };
    assert!(bad(limits("a\"b", None, None)).contains("name"));
    assert!(bad(limits("B", Some(-1.0), None)).contains("pan"));
    assert!(
        settings(FILE, "Nope", &limits("B", None, None))
            .unwrap_err()
            .to_string()
            .contains("Nope")
    );
    let native = "fixture_type \"Par\" {\n  channels: 1\n  channel_map: { \"dimmer\": 1 }\n}\n";
    assert!(
        settings(native, "Par", &limits("Par", None, None))
            .unwrap_err()
            .to_string()
            .contains("not GDTF-sourced")
    );
    let two = format!("{FILE}fixture_type \"B\" from gdtf(\"b.gdtf\") {{\n}}\n");
    let mut text = two.clone();
    assert!(matches!(
        apply(
            &mut text,
            &FixtureTypeOp::Rename {
                from: "Astera-PixelBrick".into(),
                to: "B".into()
            }
        ),
        Err(OpError::Taken(_))
    ));
    assert_eq!(text, two, "a refused edit leaves the text as it was");
}

#[test]
fn every_operation_on_a_commented_type_is_taken_back_text_for_text() {
    let with_both = settings(
        FILE,
        "Astera-PixelBrick",
        &FixtureSettings {
            strobe_curve: Some(StrobeCurve::Linear),
            ..limits("Astera-PixelBrick", Some(240.0), None)
        },
    )
    .unwrap();
    // A statement written as a person writes it, between the others, with
    // a comment on its line.
    let by_hand = FILE.replace(
        "  special_cases: [\"Wash\"]\n",
        "  strobe_curve:   period  # by eye\n  special_cases: [\"Wash\"]\n",
    );
    let one_line = "fixture_type \"B\" from gdtf(\"a.gdtf\") {}\n";
    let named = |name: &str| name.to_string();
    let ops: Vec<(&str, FixtureTypeOp)> = vec![
        (
            FILE,
            FixtureTypeOp::Rename {
                from: named("Astera-PixelBrick"),
                to: named("Brick (wide)"),
            },
        ),
        (
            FILE,
            FixtureTypeOp::SetMovement {
                fixture_type: named("Astera-PixelBrick"),
                value: Some(MovementLimits {
                    max_pan_speed: Some(90.0),
                    max_tilt_speed: None,
                }),
                text: None,
                at: None,
            },
        ),
        (
            &with_both,
            FixtureTypeOp::SetMovement {
                fixture_type: named("Astera-PixelBrick"),
                value: None,
                text: None,
                at: None,
            },
        ),
        (
            &with_both,
            FixtureTypeOp::SetMovement {
                fixture_type: named("Astera-PixelBrick"),
                value: Some(MovementLimits {
                    max_pan_speed: Some(1.5),
                    max_tilt_speed: Some(2.0),
                }),
                text: None,
                at: None,
            },
        ),
        (
            &by_hand,
            FixtureTypeOp::SetStrobeCurve {
                fixture_type: named("Astera-PixelBrick"),
                value: None,
                text: None,
                at: None,
            },
        ),
        (
            &by_hand,
            FixtureTypeOp::SetStrobeCurve {
                fixture_type: named("Astera-PixelBrick"),
                value: Some(StrobeCurve::Declared),
                text: None,
                at: None,
            },
        ),
        (
            one_line,
            FixtureTypeOp::SetStrobeCurve {
                fixture_type: named("B"),
                value: Some(StrobeCurve::Linear),
                text: None,
                at: None,
            },
        ),
        (
            FILE,
            FixtureTypeOp::SetStrobeCurve {
                fixture_type: named("Astera-PixelBrick"),
                value: None,
                text: None,
                at: None,
            },
        ),
        (
            FILE,
            FixtureTypeOp::SetFile {
                text: "fixture_type \"Par\" {\n  channel_map: { \"dimmer\": 1 }\n}\n".into(),
            },
        ),
    ];
    for (text, op) in &ops {
        let edited = taken_back(text, op);
        // The leading comments are never touched by a statement's edit.
        if !matches!(op, FixtureTypeOp::SetFile { .. }) && text.starts_with('#') {
            assert!(edited.starts_with("# Imported from pb15.gdtf"), "{edited}");
            assert!(edited.contains("  # measured on the rig\n"), "{edited}");
        }
    }
}

#[test]
fn a_whole_file_put_is_checked() {
    let mut text = FILE.to_string();
    let refused = apply(
        &mut text,
        &FixtureTypeOp::SetFile {
            text: "fixture_type {".into(),
        },
    )
    .unwrap_err();
    assert!(matches!(refused, OpError::Unchecked(_)));
    assert_eq!(text, FILE);
    assert_eq!(put(FILE, "Astera-PixelBrick").unwrap(), FILE);
    let two = format!("{FILE}fixture_type \"B\" from gdtf(\"b.gdtf\") {{\n}}\n");
    let refused = put(&two, "B").unwrap_err();
    assert!(
        refused[0].contains("also declares fixture type"),
        "{refused:?}"
    );
}

#[test]
fn a_channel_map_is_written_as_mtrack_writes_it_and_reads_back() {
    let form = ChannelMap {
        channels: [("red", 1), ("green", 2), ("blue", 3)]
            .into_iter()
            .map(|(n, o)| (n.to_string(), o))
            .collect(),
        ..Default::default()
    };
    let text = channel_map_file("TestFixture", &form).unwrap();
    assert!(text.contains("fixture_type \"TestFixture\""));
    assert!(text.contains("channels: 3"));
    assert!(text.contains("\"red\": 1"));
    assert!(form_expresses(&text, "TestFixture"));
    assert!(read(&text).unwrap().contains_key("TestFixture"));

    let form = ChannelMap {
        channels: [("dimmer", 1), ("strobe", 2)]
            .into_iter()
            .map(|(n, o)| (n.to_string(), o))
            .collect(),
        max_strobe_frequency: Some(25.0),
        min_strobe_frequency: Some(0.5),
        strobe_dmx_offset: Some(10),
    };
    let text = channel_map_file("StrobeLight", &form).unwrap();
    assert!(text.contains("max_strobe_frequency: 25"));
    assert!(text.contains("min_strobe_frequency: 0.5"));
    assert!(text.contains("strobe_dmx_offset: 10"));
    assert_eq!(
        read(&text).unwrap()["StrobeLight"].max_strobe_frequency(),
        Some(25.0)
    );
}

#[test]
fn a_channel_map_the_editor_would_mark_is_refused_with_its_reason() {
    let map = |channels: &[(&str, u32)]| ChannelMap {
        channels: channels.iter().map(|(n, o)| (n.to_string(), *o)).collect(),
        ..Default::default()
    };
    let refused = |form: ChannelMap| channel_map_file("T", &form).unwrap_err().to_string();
    assert_eq!(refused(map(&[("", 1)])), "A channel has no name");
    assert_eq!(
        refused(map(&[("red", 70000)])),
        "Channel 'red' offset must be from 1 to 65535"
    );
    // A quote would end the channel's string early: it reads as something
    // else, so it is not written.
    assert!(channel_map_file("T", &map(&[("a\"b", 1)])).is_err());
    assert!(channel_map_file("T\"", &map(&[("red", 1)])).is_err());
}

#[test]
fn a_record_reads_back_as_its_archive_and_takes_settings() {
    let text = record(
        "PB15",
        "lighting/library/pb15.gdtf",
        "pb15.gdtf",
        "PixelBrick\nnew line",
        "Astera",
    )
    .unwrap();
    assert!(text.starts_with("# Imported from pb15.gdtf (\"PixelBrick new line\" by Astera).\n"));
    let types = read(&text).unwrap();
    assert_eq!(
        types["PB15"].source().unwrap().path,
        "lighting/library/pb15.gdtf"
    );
    let set = settings(&text, "PB15", &limits("PB15", Some(100.0), None)).unwrap();
    assert!(
        set.contains("  movement { max_pan_speed: 100deg/s }\n}\n"),
        "{set}"
    );
    assert!(record("a\"b", "x.gdtf", "x.gdtf", "", "").is_err());
}

#[test]
fn what_needs_a_fixture_file() {
    assert!(needs_fixture_file(
        &read(FILE).unwrap()["Astera-PixelBrick"]
    ));
    let native = "fixture_type \"Par\" {\n  channels: 1\n  channel_map: { \"dimmer\": 1 }\n}\n";
    assert!(!needs_fixture_file(&read(native).unwrap()["Par"]));
}

#[test]
fn the_form_expresses_no_repeat_and_only_the_maps_own_count() {
    let typed = |body: &str| format!("fixture_type \"Par\" {{\n{body}}}\n");
    let map = "  channel_map: { \"red\": 1, \"green\": 2 }\n";
    assert!(form_expresses(&typed(map), "Par"));
    assert!(form_expresses(
        &typed(&format!("  channels: 2\n{map}")),
        "Par"
    ));
    for (what, body) in [
        (
            "a count that is not the map's",
            format!("  channels: 3\n{map}"),
        ),
        (
            "a second map",
            format!("{map}  channel_map: {{ \"blue\": 3 }}\n"),
        ),
        (
            "a repeated key",
            "  channel_map: { \"red\": 1, \"red\": 2 }\n".to_string(),
        ),
        (
            "a repeated strobe field",
            format!("{map}  max_strobe_frequency: 20.0\n  max_strobe_frequency: 25.0\n"),
        ),
        (
            "a repeated count",
            format!("  channels: 2\n  channels: 2\n{map}"),
        ),
    ] {
        let text = typed(&body);
        assert!(!form_expresses(&text, "Par"), "{what}: {text}");
    }
}

#[test]
fn the_form_expresses_only_a_plain_type_alone_in_its_file() {
    let plain = "fixture_type \"Par\" {\n  channels: 2\n  channel_map: { \"dimmer\": 1, \"strobe\": 2 }\n  max_strobe_frequency: 20.0\n  min_strobe_frequency: 0.5\n  strobe_dmx_offset: 7\n}\n";
    assert!(form_expresses(plain, "Par"));
    let with = |line: &str| {
        plain.replace(
            "  strobe_dmx_offset: 7\n",
            &format!("  strobe_dmx_offset: 7\n  {line}\n"),
        )
    };
    for (what, text) in [
        ("a comment line", format!("# mine\n{plain}")),
        (
            "a trailing comment",
            plain.replace("channels: 2", "channels: 2 // two"),
        ),
        ("a strobe curve", with("strobe_curve: linear")),
        ("special cases", with("special_cases: [\"Wash\"]")),
        (
            "movement limits",
            with("movement { max_pan_speed: 90deg/s }"),
        ),
        (
            "a rich channel",
            "fixture_type \"Par\" {\n  channel \"pan\" @ 1 fine 2\n}\n".to_string(),
        ),
        (
            "another type",
            format!("{plain}{}", plain.replace("\"Par\"", "\"Wash\"")),
        ),
        (
            "a GDTF source",
            "fixture_type \"Par\" from gdtf(\"lighting/library/x.gdtf\") {\n}\n".to_string(),
        ),
    ] {
        assert!(!form_expresses(&text, "Par"), "{what}: {text}");
    }
    // A `#` inside a name is not a comment.
    let hash = plain.replace("\"Par\"", "\"Par #3\"");
    assert!(form_expresses(&hash, "Par #3"));
    // A string over two lines does not hide a comment after it: the
    // grammar's comment rule finds it, not a line scan.
    let spanning =
        "fixture_type \"Par\" {\n  channels: 1\n  channel_map: { \"dim\nmer\": 1 } # mine\n}\n";
    assert!(parse_fixture_types(spanning).is_ok());
    assert!(!form_expresses(spanning, "Par"), "{spanning}");
    assert!(form_expresses(&spanning.replace(" # mine", ""), "Par"));
    let spanning_name =
        "fixture_type \"Par\n#1\" {\n  channels: 1\n  channel_map: { \"dimmer\": 1 }\n}\n";
    assert!(parse_fixture_types(spanning_name).is_ok());
    assert!(form_expresses(spanning_name, "Par\n#1"));
    let commented = spanning_name.replace("channels: 1", "channels: 1 # mine");
    assert!(!form_expresses(&commented, "Par\n#1"));
    assert!(!form_expresses(plain, "Other"));
}
