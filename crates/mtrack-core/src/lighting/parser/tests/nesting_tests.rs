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

//! A file nested past what a thread's stack can parse is refused, not
//! parsed: the grammar recurses through a step's parameters, and with pest
//! 2.8 a few thousand levels overflowed a player thread's stack, which
//! aborts the whole process (#839). pest 2.9 measures the stack left and
//! stops with "stack limit reached" before it runs out (its `std` feature,
//! on by default); these hold the player to that.

use super::super::*;
use crate::lighting::effects::LayerSet;

/// A show whose first cue's steps nest `depth` levels deep.
fn nested_show(depth: usize) -> String {
    let mut steps = String::from("1");
    for _ in 0..depth {
        steps = format!("[{{a: {steps}}}]");
    }
    format!("show \"s\" {{\n    @0.000\n    front: chase, steps: {steps}\n}}\n")
}

/// Runs `f` on a thread with a player thread's 2 MB stack.
fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn a_show_nested_thousands_deep_is_refused() {
    let refused = on_small_stack(|| {
        parse_light_file(&LayerSet::default(), &nested_show(3_000), None, None)
            .err()
            .map(|e| e.to_string())
    });
    let message = refused.expect("refused");
    assert!(message.contains("stack limit reached"), "{message}");
}

#[test]
fn fixture_types_and_venues_nested_thousands_deep_are_refused() {
    let deep = format!(
        "fixture_type \"F\" {{\n  channels: 1\n  x: {}\n}}\n",
        "[".repeat(3_000)
    );
    let (types, venues) = on_small_stack(move || {
        (
            parse_fixture_types(&deep).is_err(),
            parse_venues(&deep).is_err(),
        )
    });
    assert!(types && venues);
}

/// Nesting the grammar does accept goes on to be read as any show is: a
/// step's parameters are walked level by level, and do not overflow where
/// the parse did not.
#[test]
fn nesting_the_parse_accepts_is_read_whole() {
    let read = on_small_stack(|| {
        parse_light_file(&LayerSet::default(), &nested_show(200), None, None)
            .err()
            .map(|e| e.to_string())
    });
    // Refused for what the show lacks, after it was read: not for its depth.
    let message = read.expect("a chase with no duration is refused");
    assert!(message.contains("duration"), "{message}");
}
