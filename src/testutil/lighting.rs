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

//! Light shows, fixtures and effect engines for tests.

pub use mtrack_core::testutil::lighting::{
    create_test_fixture, engine_with, generic, made_up_show, mover, on_channel, rgb, shows,
    sorted_shows, synthetic_gdtf, synthetic_gdtf_of, write_synthetic_gdtf,
};
