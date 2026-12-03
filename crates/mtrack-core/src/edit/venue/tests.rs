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

const FILE: &str = r##"# House rig. Bricks hang on the front truss.
venue "house" {
  imported from mvr("lighting/library/house.mvr") origin (0, -3.5, 0)
  fixture "A" brick @ 1:1 tags ["wash"] position (1, 2, 3)  # layer "Front"
  fixture "B" brick @ 1:5
      position (2, 2, 3) rotation (0, 0, 90)
      tags ["x"]  # layer "Back"
  # TODO fixture "Lost" @ 2:1 position (0, 0, 0): no GDTF mode  # layer "Back"

  focus "mid" (0, 1, 0)
}
"##;

fn venue(text: &str) -> Venue {
    parse_venues(text).unwrap().remove("house").unwrap()
}

fn with_fixture(v: &Venue, f: Fixture) -> Venue {
    let mut fixtures = v.fixtures().clone();
    fixtures.insert(f.name().to_string(), f);
    with_parts(v, fixtures, v.focus_points().clone())
}

fn with_fixture_tags(v: &Venue, name: &str, tags: &[&str]) -> Venue {
    let f = v.fixtures()[name].clone();
    let f = Fixture::new(
        f.name().to_string(),
        f.fixture_type().to_string(),
        f.universe(),
        f.start_channel(),
        tags.iter().map(|t| t.to_string()).collect(),
    )
    .with_mode(f.mode().map(str::to_string))
    .with_position(f.position())
    .with_rotation(f.rotation())
    .with_beam_angle(f.beam_angle());
    with_fixture(v, f)
}

/// `op` applied to `text`, then its inverse to the result: the text it
/// was applied to, byte for byte. The result.
fn taken_back(text: &str, op: &VenueOp) -> String {
    let mut edited = text.to_string();
    let applied = apply(&mut edited, op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
    let mut back = edited.clone();
    apply(&mut back, &applied.inverse).unwrap_or_else(|e| panic!("{:?}: {e}", applied.inverse));
    assert_eq!(
        back, text,
        "{op:?} was not taken back by {:?}",
        applied.inverse
    );
    // An inverse travels as JSON, as a hub would hold it.
    let json = serde_json::to_string(&applied.inverse).unwrap();
    assert_eq!(
        serde_json::from_str::<VenueOp>(&json).unwrap(),
        applied.inverse
    );
    edited
}

#[test]
fn every_operation_is_listed_by_its_name() {
    let ops = [
        VenueOp::SetFixture {
            venue: "v".into(),
            fixture: "f".into(),
            value: None,
            text: None,
            line: None,
        },
        VenueOp::SetFocusPoint {
            venue: "v".into(),
            point: "p".into(),
            value: None,
            text: None,
            line: None,
        },
        VenueOp::SetSource {
            venue: "v".into(),
            value: None,
            text: None,
            line: None,
        },
        VenueOp::Rename {
            from: "a".into(),
            to: "b".into(),
        },
        VenueOp::Retype {
            venue: "v".into(),
            from: "a".into(),
            to: "b".into(),
            fixtures: None,
        },
        VenueOp::SetFile {
            text: String::new(),
        },
    ];
    let mut names: Vec<&str> = ops.iter().map(VenueOp::name).collect();
    // The rename across a project is a function of its own ([`rename`]),
    // not an operation on one file.
    names.push("venue.rename_in_project");
    let listed: Vec<&str> = OPERATIONS.iter().map(|o| o.name).collect();
    assert_eq!(names, listed);
}

#[test]
fn a_tag_change_keeps_todo_header_and_trailing_comments() {
    let v = with_fixture_tags(&venue(FILE), "A", &["wash", "front"]);
    let out = bring(FILE, "house", &v).unwrap();
    assert!(out.starts_with("# House rig. Bricks hang on the front truss.\n"));
    assert!(out.contains("# TODO fixture \"Lost\" @ 2:1"), "{out}");
    assert!(out.contains("tags [\"wash\", \"front\"]"), "{out}");
    assert!(out.contains("  # layer \"Front\"\n"), "{out}");
    assert!(
        out.contains("imported from mvr(\"lighting/library/house.mvr\") origin (0, -3.5, 0)\n")
    );
    // Untouched entries keep their bytes, wrapped one included.
    assert!(
        out.contains("  fixture \"B\" brick @ 1:5\n      position (2, 2, 3)"),
        "{out}"
    );
    assert!(out.contains("\n\n  focus \"mid\""), "{out}");
}

#[test]
fn a_wrapped_entry_is_replaced_whole_and_keeps_its_comment() {
    let v = with_fixture_tags(&venue(FILE), "B", &["y"]);
    let out = bring(FILE, "house", &v).unwrap();
    assert!(!out.contains("      position (2, 2, 3)"), "{out}");
    assert!(
        out.contains("tags [\"y\"] position (2, 2, 3) rotation (0, 0, 90)  # layer \"Back\"\n"),
        "{out}"
    );
    assert!(out.contains("# TODO fixture \"Lost\""));
}

#[test]
fn slash_comments_survive_an_edit() {
    let file = r##"// header
venue "house" {
  // leading note
  fixture "A" brick @ 1:1 tags ["wash"]  // keep me
  // spare
  fixture "B" brick @ 1:5
}
"##;
    let v = with_fixture_tags(&venue(file), "A", &["front"]);
    let out = bring(file, "house", &v).unwrap();
    assert!(out.starts_with("// header\nvenue"), "{out}");
    assert!(out.contains("  // leading note\n"), "{out}");
    assert!(out.contains("tags [\"front\"]  // keep me\n"), "{out}");
    assert!(out.contains("\n  // spare\n  fixture \"B\""), "{out}");
}

#[test]
fn a_wrapped_entry_keeps_every_trailing_comment() {
    let file =
        "venue \"house\" {\n  fixture \"A\" brick @ 1:1  # one\n      tags [\"a\"]  // two\n}\n";
    let v = with_fixture_tags(&venue(file), "A", &["b"]);
    let out = bring(file, "house", &v).unwrap();
    assert!(out.contains("# one"), "{out}");
    assert!(out.contains("// two"), "{out}");
}

#[test]
fn a_removed_fixture_goes_and_nothing_else_moves() {
    let v = venue(FILE);
    let mut fixtures = v.fixtures().clone();
    fixtures.remove("A");
    let v = with_parts(&v, fixtures, v.focus_points().clone());
    let out = bring(FILE, "house", &v).unwrap();
    let expected = FILE.replace(
        "  fixture \"A\" brick @ 1:1 tags [\"wash\"] position (1, 2, 3)  # layer \"Front\"\n",
        "",
    );
    assert_eq!(out, expected);
}

#[test]
fn a_new_focus_point_and_fixture_are_added_before_the_brace() {
    let v = venue(FILE);
    let mut focus = v.focus_points().clone();
    focus.insert("drums".into(), [0.0, 4.0, 1.0]);
    let mut fixtures = v.fixtures().clone();
    fixtures.insert(
        "C".into(),
        Fixture::new("C".into(), "brick".into(), 1, 9, vec![]),
    );
    let v = with_parts(&v, fixtures, focus);
    let out = bring(FILE, "house", &v).unwrap();
    assert!(
        out.contains("  fixture \"C\" brick @ 1:9\n  focus \"drums\" (0, 4, 1)\n}\n"),
        "{out}"
    );
    assert!(out.starts_with("# House rig"));
}

#[test]
fn notes_are_written_beside_what_is_added() {
    let v = with_fixture(
        &venue(FILE),
        Fixture::new("C".into(), "brick".into(), 1, 9, vec![]),
    );
    let notes = Notes {
        fixture_comments: HashMap::from([("C".to_string(), "# layer \"Side\"".to_string())]),
        trailing_lines: vec!["  # TODO fixture \"Gone\": no GDTF".to_string()],
    };
    let out = bring_with(FILE, "house", &v, &notes).unwrap();
    assert!(
        out.contains(
            "  fixture \"C\" brick @ 1:9  # layer \"Side\"\n  # TODO fixture \"Gone\": no GDTF\n}\n"
        ),
        "{out}"
    );
    // A note that is not a comment would be read as an entry.
    let notes = Notes {
        trailing_lines: vec!["  fixture \"D\" brick @ 1:20".to_string()],
        ..Notes::default()
    };
    assert!(bring_with(FILE, "house", &v, &notes).is_err());
}

#[test]
fn an_unrelated_edit_keeps_a_line_s_mode() {
    let file = "venue \"house\" {\n  fixture \"A\" brick mode \"9: RGBWS\" @ 1:1  # wide\n  \
                fixture \"B\" brick mode \"Mover 16bit\" @ 1:20\n      tags [\"x\"]\n}\n";
    let v = with_fixture_tags(&venue(file), "A", &["front"]);
    let out = bring(file, "house", &v).unwrap();
    assert!(
        out.contains("  fixture \"A\" brick mode \"9: RGBWS\" @ 1:1 tags [\"front\"]  # wide\n"),
        "{out}"
    );
    assert!(
        out.contains("  fixture \"B\" brick mode \"Mover 16bit\" @ 1:20\n      tags [\"x\"]\n"),
        "{out}"
    );
    let back = venue(&out);
    assert_eq!(back.fixtures()["A"].mode(), Some("9: RGBWS"));
    assert_eq!(back.fixtures()["B"].mode(), Some("Mover 16bit"));
}

#[test]
fn a_beam_angle_round_trips_and_a_change_rewrites_its_line() {
    let file = "venue \"house\" {\n  # note\n  fixture \"A\" brick @ 1:1 beam_angle 60 \
                position (1, 2, 3)  # wide\n  fixture \"B\" brick @ 1:5  # plain\n}\n";
    let v = venue(file);
    assert_eq!(v.fixtures()["A"].beam_angle(), Some(60.0));
    // Unchanged, whatever the attribute order: the bytes stay.
    assert_eq!(bring(file, "house", &v).unwrap(), file);

    let change = |name: &str, angle: Option<f64>| {
        let f = v.fixtures()[name].clone().with_beam_angle(angle);
        with_fixture(&v, f)
    };
    let out = bring(file, "house", &change("A", Some(22.5))).unwrap();
    assert_eq!(
        out,
        file.replace(
            "  fixture \"A\" brick @ 1:1 beam_angle 60 position (1, 2, 3)  # wide",
            "  fixture \"A\" brick @ 1:1 position (1, 2, 3) beam_angle 22.5  # wide"
        )
    );
    let out = bring(file, "house", &change("B", Some(90.0))).unwrap();
    assert!(
        out.contains("  fixture \"B\" brick @ 1:5 beam_angle 90  # plain\n"),
        "{out}"
    );
    assert!(out.contains("  # note\n"), "{out}");
    let out = bring(file, "house", &change("A", None)).unwrap();
    assert!(
        out.contains("  fixture \"A\" brick @ 1:1 position (1, 2, 3)  # wide\n"),
        "{out}"
    );
}

#[test]
fn a_mode_change_rewrites_only_its_line() {
    let v = venue(FILE);
    let a = v.fixtures()["A"]
        .clone()
        .with_mode(Some("Mover 16bit".to_string()));
    let out = bring(FILE, "house", &with_fixture(&v, a)).unwrap();
    assert_eq!(
        out,
        FILE.replace(
            "fixture \"A\" brick @ 1:1",
            "fixture \"A\" brick mode \"Mover 16bit\" @ 1:1"
        )
    );
    let restored = bring(&out, "house", &v).unwrap();
    assert_eq!(restored, FILE);
}

#[test]
fn an_edit_that_cannot_be_placed_is_refused() {
    let bad = FILE.replace("  focus \"mid\"", "  garbage here\n  focus \"mid\"");
    let v = venue(FILE);
    assert!(matches!(
        bring(&bad, "house", &v),
        Err(OpError::Unreadable(_) | OpError::Unplaceable(..))
    ));
    assert!(matches!(
        bring(FILE, "other", &v),
        Err(OpError::Mismatched(_))
    ));
    let one_line = "venue \"house\" { fixture \"A\" brick @ 1:1 }\n";
    let mut text = one_line.to_string();
    let op = VenueOp::SetFixture {
        venue: "house".into(),
        fixture: "A".into(),
        value: None,
        text: None,
        line: None,
    };
    assert!(matches!(
        apply(&mut text, &op),
        Err(OpError::Unplaceable(..))
    ));
    assert_eq!(text, one_line, "a refused edit leaves the text as it was");
}

#[test]
fn a_fixture_value_must_be_the_fixture_it_names() {
    let mut text = FILE.to_string();
    let op = VenueOp::SetFixture {
        venue: "house".into(),
        fixture: "A".into(),
        value: Some(Fixture::new("Z".into(), "brick".into(), 1, 1, vec![])),
        text: None,
        line: None,
    };
    assert!(matches!(apply(&mut text, &op), Err(OpError::Mismatched(_))));
    assert_eq!(text, FILE);
}

#[test]
fn a_value_that_would_not_read_back_is_refused() {
    let mut text = FILE.to_string();
    // A quote in a tag ends the string early: the line reads as something
    // else, and the edit is refused rather than written.
    let op = VenueOp::SetFixture {
        venue: "house".into(),
        fixture: "A".into(),
        value: Some(Fixture::new(
            "A".into(),
            "brick".into(),
            1,
            1,
            vec!["a\" b".into()],
        )),
        text: None,
        line: None,
    };
    assert!(apply(&mut text, &op).is_err());
    assert_eq!(text, FILE);
}

#[test]
fn rename_changes_only_the_opening_line() {
    let renamed = taken_back(
        FILE,
        &VenueOp::Rename {
            from: "house".into(),
            to: "Club (Main)".into(),
        },
    );
    assert_eq!(
        renamed,
        FILE.replacen("venue \"house\" {", "venue \"Club (Main)\" {", 1)
    );
    let mut text = FILE.to_string();
    assert!(matches!(
        apply(
            &mut text,
            &VenueOp::Rename {
                from: "nowhere".into(),
                to: "x".into()
            }
        ),
        Err(OpError::NoVenue(_))
    ));
    let two = format!("{FILE}venue \"club\" {{\n}}\n");
    let mut text = two.clone();
    assert!(matches!(
        apply(
            &mut text,
            &VenueOp::Rename {
                from: "house".into(),
                to: "club".into()
            }
        ),
        Err(OpError::Taken(_))
    ));
    assert_eq!(text, two);
}

#[test]
fn every_operation_on_a_commented_venue_is_taken_back_text_for_text() {
    let a = venue(FILE).fixtures()["A"].clone();
    let b = venue(FILE).fixtures()["B"].clone();
    let ops = [
        // Changed in place, a one-line and a wrapped entry.
        VenueOp::SetFixture {
            venue: "house".into(),
            fixture: "A".into(),
            value: Some(a.clone().with_beam_angle(Some(30.0))),
            text: None,
            line: None,
        },
        VenueOp::SetFixture {
            venue: "house".into(),
            fixture: "B".into(),
            value: Some(b.clone().with_mode(Some("8: RGBS".into()))),
            text: None,
            line: None,
        },
        // Taken out: put back on its line, as it was written.
        VenueOp::SetFixture {
            venue: "house".into(),
            fixture: "B".into(),
            value: None,
            text: None,
            line: None,
        },
        VenueOp::SetFixture {
            venue: "house".into(),
            fixture: "A".into(),
            value: None,
            text: None,
            line: None,
        },
        // Added.
        VenueOp::SetFixture {
            venue: "house".into(),
            fixture: "C".into(),
            value: Some(Fixture::new("C".into(), "Moving Head".into(), 2, 1, vec![])),
            text: None,
            line: None,
        },
        // Unchanged: the bytes stay, and so does the inverse's.
        VenueOp::SetFixture {
            venue: "house".into(),
            fixture: "A".into(),
            value: Some(a.clone()),
            text: None,
            line: None,
        },
        VenueOp::SetFocusPoint {
            venue: "house".into(),
            point: "mid".into(),
            value: Some([1.0, 1.0, 0.0]),
            text: None,
            line: None,
        },
        VenueOp::SetFocusPoint {
            venue: "house".into(),
            point: "mid".into(),
            value: None,
            text: None,
            line: None,
        },
        VenueOp::SetFocusPoint {
            venue: "house".into(),
            point: "drums".into(),
            value: Some([0.0, 4.0, 1.0]),
            text: None,
            line: None,
        },
        VenueOp::SetSource {
            venue: "house".into(),
            value: None,
            text: None,
            line: None,
        },
        VenueOp::SetSource {
            venue: "house".into(),
            value: Some(VenueSource {
                mvr: "lighting/library/club.mvr".into(),
                origin: [1.0, 0.0, 0.0],
            }),
            text: None,
            line: None,
        },
        VenueOp::Retype {
            venue: "house".into(),
            from: "brick".into(),
            to: "Astera PixelBrick".into(),
            fixtures: None,
        },
        VenueOp::SetFile {
            text: "venue \"house\" {\n}\n".into(),
        },
    ];
    for op in &ops {
        let edited = taken_back(FILE, op);
        // What it edits differs; the header and the TODO line stay.
        assert!(edited.starts_with("# House rig.") || matches!(op, VenueOp::SetFile { .. }));
    }
}

#[test]
fn a_source_is_set_in_place_and_added_after_the_opening_line() {
    let source = VenueSource {
        mvr: "lighting/library/club.mvr".into(),
        origin: [1.0, 0.0, 0.0],
    };
    let mut text = FILE.to_string();
    apply(
        &mut text,
        &VenueOp::SetSource {
            venue: "house".into(),
            value: Some(source.clone()),
            text: None,
            line: None,
        },
    )
    .unwrap();
    assert!(text.contains(
        "venue \"house\" {\n  imported from mvr(\"lighting/library/club.mvr\") origin (1, 0, 0)\n  fixture \"A\""
    ), "{text}");
    let bare = "venue \"house\" {\n  fixture \"A\" brick @ 1:1\n}\n";
    let added = taken_back(
        bare,
        &VenueOp::SetSource {
            venue: "house".into(),
            value: Some(source),
            text: None,
            line: None,
        },
    );
    assert_eq!(
        added,
        "venue \"house\" {\n  imported from mvr(\"lighting/library/club.mvr\") origin (1, 0, 0)\n  \
         fixture \"A\" brick @ 1:1\n}\n"
    );
}

#[test]
fn a_retype_changes_only_the_type_and_keeps_the_wrapped_rest() {
    let edited = taken_back(
        FILE,
        &VenueOp::Retype {
            venue: "house".into(),
            from: "brick".into(),
            to: "Astera PixelBrick".into(),
            fixtures: None,
        },
    );
    assert_eq!(
        edited,
        FILE.replace(
            "fixture \"A\" brick @",
            "fixture \"A\" \"Astera PixelBrick\" @"
        )
        .replace(
            "fixture \"B\" brick @",
            "fixture \"B\" \"Astera PixelBrick\" @"
        )
    );
    // Only the fixtures it retyped are taken back: one already of the new
    // type stays it.
    let mixed = "venue \"house\" {\n  fixture \"A\" brick @ 1:1\n  fixture \"B\" spot @ 1:9\n}\n";
    let mut text = mixed.to_string();
    let applied = apply(
        &mut text,
        &VenueOp::Retype {
            venue: "house".into(),
            from: "brick".into(),
            to: "spot".into(),
            fixtures: None,
        },
    )
    .unwrap();
    assert_eq!(
        applied.inverse,
        VenueOp::Retype {
            venue: "house".into(),
            from: "spot".into(),
            to: "brick".into(),
            fixtures: Some(vec!["A".into()]),
        }
    );
    apply(&mut text, &applied.inverse).unwrap();
    assert_eq!(text, mixed);
}

#[test]
fn an_edit_leaves_the_file_s_other_venues_as_written() {
    let file = format!(
        "{FILE}\n# The club.\nvenue \"club\" {{\n  fixture \"A\" brick @ 1:1  # same name\n}}\n"
    );
    let edited = taken_back(
        &file,
        &VenueOp::SetFixture {
            venue: "house".into(),
            fixture: "A".into(),
            value: None,
            text: None,
            line: None,
        },
    );
    assert!(
        edited.ends_with(
            "# The club.\nvenue \"club\" {\n  fixture \"A\" brick @ 1:1  # same name\n}\n"
        )
    );
    assert!(
        parse_venues(&edited).unwrap()["club"]
            .fixtures()
            .contains_key("A")
    );
}

#[test]
fn a_new_file_reads_back_and_put_holds_a_file_to_its_one_venue() {
    let v = venue(FILE);
    let text = new_file(&v).unwrap();
    assert_eq!(read(&text).unwrap()["house"], v);
    assert_eq!(put(&text, "house").unwrap(), text);
    let two = format!("{text}venue \"club\" {{\n}}\n");
    let refused = put(&two, "house").unwrap_err();
    assert!(
        refused[0].contains("also declares venue \"club\""),
        "{refused:?}"
    );
    let refused = put(&text, "club").unwrap_err();
    assert!(
        refused[0].contains("declares no venue named \"club\""),
        "{refused:?}"
    );
    assert!(put("venue {", "house").is_err());
}

#[test]
fn checked_refuses_an_address_that_does_not_exist() {
    let refused = checked("venue \"v\" {\n  fixture \"A\" brick @ 0:1\n}\n").unwrap_err();
    assert!(
        refused[0].contains("universe must be 1 or more"),
        "{refused:?}"
    );
    assert!(checked(FILE).is_ok());
}

#[test]
fn what_needs_a_venue_file() {
    assert!(needs_venue_file(&venue(FILE)));
    let plain = "venue \"house\" {\n  fixture \"A\" brick @ 1:1 tags [\"x\"]\n}\n";
    assert!(!text_needs_venue_file(plain).unwrap());
}

#[test]
fn inline_fixtures_become_a_venue_and_one_that_does_not_read_is_refused() {
    let fixtures = std::collections::BTreeMap::from([
        ("wash1".to_string(), "GenericWash @ 1:20".to_string()),
        ("spot 1".to_string(), "\"Moving Head\" @ 2:1".to_string()),
    ]);
    let text = from_inline_fixtures("inline_migrated", &fixtures).unwrap();
    let venue = &read(&text).unwrap()["inline_migrated"];
    assert_eq!(venue.fixtures()["wash1"].start_channel(), 20);
    assert_eq!(venue.fixtures()["spot 1"].fixture_type(), "Moving Head");
    let bad = std::collections::BTreeMap::from([("w".to_string(), "Wash at 1".to_string())]);
    let refused = from_inline_fixtures("v", &bad).unwrap_err().to_string();
    assert!(
        refused.contains("\"w\" is patched as \"Wash at 1\""),
        "{refused}"
    );
}

#[test]
fn fixtures_are_tagged_line_by_line_and_taken_back_as_one() {
    let names = vec!["A".to_string(), "B".to_string()];
    let tags = vec!["front".to_string(), "wash".to_string()];
    let tagged = tag_fixtures(FILE, "house", &names, &tags).unwrap();
    let venue = venue(&tagged.text);
    // A had wash: front is appended after it, wash not repeated.
    assert_eq!(venue.fixtures()["A"].tags(), ["wash", "front"]);
    assert_eq!(venue.fixtures()["B"].tags(), ["x", "front", "wash"]);
    assert!(tagged.text.contains("# TODO fixture \"Lost\""));
    assert!(
        tagged.text.contains("  # layer \"Front\"\n"),
        "{}",
        tagged.text
    );
    let mut back = tagged.text.clone();
    for op in &tagged.inverse {
        apply(&mut back, op).unwrap();
    }
    assert_eq!(back, FILE);
    // A fixture that already has them all is left as written.
    let again = tag_fixtures(&tagged.text, "house", &names, &tags).unwrap();
    assert_eq!(again.text, tagged.text);
    assert!(again.inverse.is_empty());
    assert!(matches!(
        tag_fixtures(FILE, "house", &["Nobody".to_string()], &tags),
        Err(OpError::Mismatched(_))
    ));
}
