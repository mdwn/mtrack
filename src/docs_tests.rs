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
//! The docs' tables and lists that restate the code, held to it: each test
//! reads a table out of `docs/src` and compares it with the constants and
//! defaults it restates, so a change to either side alone fails.

mod config;
mod effects;
mod positions;

/// A value as a table states it, for comparing with the code's: a number
/// (with its unit, `%` or `s`), or a word.
#[derive(Debug, PartialEq)]
enum Stated {
    Number(f64, &'static str),
    Word(String),
}

/// `text` (backticks, emphasis and trailing punctuation dropped) read as a
/// [`Stated`].
fn stated(text: &str) -> Stated {
    let text = text
        .replace(['`', '*', '"'], "")
        .trim()
        .trim_end_matches(['.', ',', ';', ')'])
        .to_string();
    for unit in ["%", "ms", "s", ""] {
        if let Some(n) = text.strip_suffix(unit)
            && let Ok(n) = n.trim().parse::<f64>()
        {
            return Stated::Number(n, unit);
        }
    }
    Stated::Word(text)
}

#[test]
fn stated_values_compare_as_numbers() {
    assert_eq!(stated("`1.0`"), stated("1"));
    assert_eq!(stated("50%"), Stated::Number(50.0, "%"));
    assert_eq!(stated("**1s**"), Stated::Number(1.0, "s"));
    assert_eq!(stated("`linear`"), Stated::Word("linear".into()));
}

/// The environment variables the docs tell an operator to set are the ones
/// the player reads, and the default priority they state is its own.
#[test]
fn the_docs_name_the_environment_variables_the_player_reads() {
    use crate::thread_priority::{
        DEFAULT_THREAD_PRIORITY, DISABLE_RT_AUDIO_VAR, THREAD_PRIORITY_VAR,
    };
    let limitations = include_str!("../docs/src/reference/known-limitations.md");
    let player_config = include_str!("../docs/src/configuration/player-config.md");
    let profiles = include_str!("../docs/src/configuration/hardware-profiles.md");
    for doc in [limitations, player_config] {
        assert!(doc.contains(THREAD_PRIORITY_VAR));
        assert!(doc.contains(&format!("{DISABLE_RT_AUDIO_VAR}=1")));
        assert!(doc.contains(&format!("default {DEFAULT_THREAD_PRIORITY})")));
    }
    assert!(profiles.contains(crate::config::hostname::HOSTNAME_VAR));
}

/// The publishing page's table of `project.json`'s keys is every key the
/// layout's type has, and the page names the variable a pull reads its
/// headers from.
#[test]
fn the_publishing_page_states_the_layouts_keys() {
    use mtrack_core::project::layout::{FORMAT, Published};
    let page = include_str!("../docs/src/deployment/publishing.md");
    let full = Published {
        format: FORMAT,
        name: Some(String::new()),
        version: 1,
        manifest: String::new(),
        published: Some(String::new()),
        by: Some(String::new()),
    };
    let keys = serde_json::to_value(&full).unwrap();
    let table = page
        .split("### `project.json`")
        .nth(1)
        .and_then(|section| section.split("###").next())
        .unwrap();
    let rows: Vec<&str> = table
        .lines()
        .filter_map(|line| line.strip_prefix("| `"))
        .filter_map(|line| line.split('`').next())
        .collect();
    let mut stated = rows;
    stated.sort_unstable();
    let mut actual: Vec<&str> = keys
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    actual.sort_unstable();
    assert_eq!(stated, actual);
    assert!(page.contains(crate::deliver::pull::HEADERS_VAR));
    assert!(page.contains(&format!("| `format` | Required. {FORMAT}.")));
}
