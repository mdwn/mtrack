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
//! What a picture of the rig shows of a fixture, and of each of its cells:
//! the colour to draw it in, how bright, and whether it is lit, at a moment
//! of a strobe's cycle. The one reading every stage view draws by (the web
//! UI's plot, timeline preview and 3D scene, through the rules WebAssembly
//! module, and the Nonchord hub's 3D view), so none decides a colour of its
//! own. The colour and whether it is lit are the engine's own rules
//! ([`super::channels::shown_color`], [`super::channels::is_lit`]): each
//! part that lights the fixture in its emitters' colours (red, amber, UV,
//! white, ...) times its dimmer; a dimmer alone a warm white, so a fixture
//! with a colour wheel and a dimmer shows that white, as the wheel's colour
//! is not known from its byte.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::channels::{is_lit, shown_color};

/// What to draw a fixture, or a cell, as.
#[cfg_attr(feature = "tsify", derive(tsify::Tsify))]
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// The colour at its level, red, green and blue each 0 to 1.
    pub rgb: [f64; 3],
    /// How bright: the colour's mean.
    pub intensity: f64,
    /// False in the dark half of a strobe's cycle.
    pub strobe_on: bool,
    /// Whether it is lit: the engine's test ([`is_lit`]), outside a
    /// strobe's dark half.
    pub lit: bool,
}

/// Whether a fixture strobing at `strobe_hz` (none: not strobing) is in the
/// light half of its cycle `seconds` into a clock the view keeps: the first
/// half of each cycle is light. The engine says the rate (a snapshot's
/// `strobe_hz`); the phase is the view's.
pub fn strobe_on(strobe_hz: Option<f64>, seconds: f64) -> bool {
    match strobe_hz {
        Some(hz) if hz > 0.0 => (seconds * hz * std::f64::consts::TAU).sin() > 0.0,
        _ => true,
    }
}

/// What a fixture whose channels hold `channels` (DMX values, 0 to 255; a
/// channel with no value is left out) shows, strobing at `strobe_hz`,
/// `seconds` into the view's clock. No channels at all (nothing reported
/// for the fixture) is dark, not full.
pub fn look(channels: &HashMap<String, f64>, strobe_hz: Option<f64>, seconds: f64) -> Look {
    let values = || channels.iter().map(|(name, v)| (name.as_str(), *v));
    let rgb = shown_color(values());
    let strobe_on = strobe_on(strobe_hz, seconds);
    Look {
        rgb,
        intensity: (rgb[0] + rgb[1] + rgb[2]) / 3.0,
        strobe_on,
        lit: strobe_on && is_lit(values()),
    }
}

/// A cell's channels as it is drawn: its own, and its fixture's dimmer
/// when it has none of its own. A cell flashes with its fixture, so it is
/// looked at with the fixture's strobe rate.
pub fn cell_channels(
    fixture: &HashMap<String, f64>,
    cell: &HashMap<String, f64>,
) -> HashMap<String, f64> {
    let mut channels = cell.clone();
    if let Some(dimmer) = fixture.get("dimmer")
        && !channels.contains_key("dimmer")
    {
        channels.insert("dimmer".to_string(), *dimmer);
    }
    channels
}

/// [`look`] of a cell of a fixture whose channels hold `fixture`:
/// [`cell_channels`], at the fixture's strobe.
pub fn cell_look(
    fixture: &HashMap<String, f64>,
    cell: &HashMap<String, f64>,
    strobe_hz: Option<f64>,
    seconds: f64,
) -> Look {
    look(&cell_channels(fixture, cell), strobe_hz, seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channels(values: &[(&str, f64)]) -> HashMap<String, f64> {
        values.iter().map(|(n, v)| (n.to_string(), *v)).collect()
    }

    #[test]
    fn a_red_fixture_at_full_is_red_and_lit() {
        let look = look(&channels(&[("dimmer", 255.0), ("red", 255.0)]), None, 0.0);
        assert_eq!(look.rgb, [1.0, 0.0, 0.0]);
        assert!((look.intensity - 1.0 / 3.0).abs() < 1e-12);
        assert!(look.strobe_on && look.lit);
    }

    #[test]
    fn nothing_reported_and_a_closed_dimmer_are_dark() {
        let dark = look(&HashMap::new(), None, 0.0);
        assert_eq!(dark.rgb, [0.0, 0.0, 0.0]);
        assert!(!dark.lit);
        let closed = look(&channels(&[("dimmer", 0.0), ("red", 255.0)]), None, 0.0);
        assert_eq!(closed.rgb, [0.0, 0.0, 0.0]);
        assert!(!closed.lit);
    }

    #[test]
    fn a_colour_wheel_draws_the_dimmer_s_white_and_alone_is_dark() {
        let wheel = look(
            &channels(&[("dimmer", 255.0), ("color_wheel", 40.0)]),
            None,
            0.0,
        );
        let white = look(&channels(&[("dimmer", 255.0)]), None, 0.0);
        assert_eq!(wheel, white);
        assert!(wheel.lit && wheel.rgb.iter().all(|c| *c > 0.0));
        assert!(!look(&channels(&[("color_wheel", 40.0)]), None, 0.0).lit);
    }

    #[test]
    fn a_strobe_is_dark_for_the_second_half_of_each_cycle() {
        let full = channels(&[("dimmer", 255.0), ("white", 255.0)]);
        // 10 Hz: a cycle every 0.1 s.
        assert!(look(&full, Some(10.0), 0.025).lit);
        let dark = look(&full, Some(10.0), 0.075);
        assert!(!dark.strobe_on && !dark.lit);
        // Its colour is still there to draw when the half turns.
        assert!(dark.intensity > 0.0);
        assert!(strobe_on(None, 0.075));
        assert!(strobe_on(Some(0.0), 0.075));
    }

    #[test]
    fn a_cell_without_a_dimmer_takes_its_fixture_s() {
        let fixture = channels(&[("dimmer", 128.0)]);
        let cell = channels(&[("red", 255.0)]);
        assert_eq!(
            cell_channels(&fixture, &cell),
            channels(&[("dimmer", 128.0), ("red", 255.0)])
        );
        let own = channels(&[("dimmer", 255.0), ("red", 255.0)]);
        assert_eq!(cell_channels(&fixture, &own), own);
        assert_eq!(
            cell_look(&fixture, &cell, None, 0.0),
            look(&channels(&[("dimmer", 128.0), ("red", 255.0)]), None, 0.0)
        );
    }
}
