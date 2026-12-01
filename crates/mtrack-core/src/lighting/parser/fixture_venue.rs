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

use crate::lighting::names::NameMap;
use std::collections::{BTreeMap, HashMap};
use std::error::Error;

use super::super::fixture_data::{MAX_BEAM_ANGLE, beam_angle_valid};
use super::super::types::{
    Cell, ChannelDef, ChannelFunction, Fixture, FixtureType, FixtureTypeV1, GdtfSource,
    MovementLimits, PhysicalRange, PhysicalUnit, StrobeCurve, Vec3, Venue, VenueSource,
    ganged_from_cells,
};
use super::error::describe_pest_error_in;
use super::grammar::{LightingParser, Rule};
use super::utils::{items, split_unit};
use pest::Parser;
use pest::iterators::Pair;

/// The kind of one top-level item of a lighting file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Include,
    FixtureType,
    Venue,
    Show,
    Sequence,
    Tempo,
}

impl ItemKind {
    /// The keyword the item starts with.
    pub fn keyword(self) -> &'static str {
        match self {
            ItemKind::Include => "include",
            ItemKind::FixtureType => "fixture_type",
            ItemKind::Venue => "venue",
            ItemKind::Show => "show",
            ItemKind::Sequence => "sequence",
            ItemKind::Tempo => "tempo",
        }
    }
}

/// One top-level item of a lighting file, in file order: its kind and its
/// name (an include's path; none for a tempo or an unnamed show).
#[derive(Clone, Debug, PartialEq)]
pub struct FileItem {
    pub kind: ItemKind,
    pub name: Option<String>,
}

impl std::fmt::Display for FileItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.name {
            Some(name) => write!(f, "{} \"{name}\"", self.kind.keyword()),
            None => f.write_str(self.kind.keyword()),
        }
    }
}

/// A file's blocks of one kind by name, and every top-level item it holds.
pub type Listed<T> = Result<(HashMap<String, T>, Vec<FileItem>), Box<dyn Error>>;

/// The top-level item `pair` is, if it is one.
fn file_item(pair: &Pair<Rule>) -> Option<FileItem> {
    let kind = match pair.as_rule() {
        Rule::include => ItemKind::Include,
        Rule::fixture_type => ItemKind::FixtureType,
        Rule::venue => ItemKind::Venue,
        Rule::light_show => ItemKind::Show,
        Rule::sequence => ItemKind::Sequence,
        Rule::tempo => ItemKind::Tempo,
        _ => return None,
    };
    let name = pair
        .clone()
        .into_inner()
        .next()
        .filter(|inner| {
            matches!(
                inner.as_rule(),
                Rule::string | Rule::fixture_type_name | Rule::show_name | Rule::sequence_name
            )
        })
        .map(extract_string);
    Some(FileItem { kind, name })
}

pub fn parse_fixture_types(content: &str) -> Result<HashMap<String, FixtureType>, Box<dyn Error>> {
    parse_fixture_types_listed(content).map(|(types, _)| types)
}

/// [`parse_fixture_types`], with every top-level item of the file in file
/// order — a repeated type twice, though only its last block is kept.
pub fn parse_fixture_types_listed(content: &str) -> Listed<FixtureType> {
    let mut fixture_types = HashMap::new();
    let mut listed = Vec::new();

    let pairs = LightingParser::parse(Rule::file, content)
        .map_err(|e| describe_pest_error_in("Fixture types DSL", &e, content))?;

    for pair in items(pairs) {
        listed.extend(file_item(&pair));
        if pair.as_rule() == Rule::fixture_type {
            let fixture_type = parse_fixture_type_definition(pair)
                .map_err(|e| format!("Failed to parse fixture type definition: {}", e))?;
            fixture_types.insert(fixture_type.name().to_string(), fixture_type);
        }
    }

    Ok((fixture_types, listed))
}

pub fn parse_venues(content: &str) -> Result<HashMap<String, Venue>, Box<dyn Error>> {
    parse_venues_listed(content).map(|(venues, _)| venues)
}

/// [`parse_venues`], with every top-level item of the file in file order —
/// a repeated venue twice, though only its last block is kept.
pub fn parse_venues_listed(content: &str) -> Listed<Venue> {
    let mut venues = HashMap::new();
    let mut listed = Vec::new();

    let pairs = LightingParser::parse(Rule::file, content)
        .map_err(|e| describe_pest_error_in("Venues DSL", &e, content))?;

    for pair in items(pairs) {
        listed.extend(file_item(&pair));
        if pair.as_rule() == Rule::venue {
            let venue = parse_venue_definition(pair)
                .map_err(|e| format!("Failed to parse venue definition: {}", e))?;
            venues.insert(venue.name().to_string(), venue);
        }
    }

    Ok((venues, listed))
}

fn parse_fixture_type_definition(pair: Pair<Rule>) -> Result<FixtureType, Box<dyn Error>> {
    let mut name = String::new();
    let mut channels = NameMap::new();
    let mut special_cases = Vec::new();
    let mut max_strobe_frequency = None;
    let mut min_strobe_frequency = None;
    let mut strobe_dmx_offset = None;
    let mut source = None;
    let mut movement = MovementLimits::default();
    let mut strobe_curve: Option<StrobeCurve> = None;
    let mut rich_defs: NameMap<ChannelDef> = NameMap::new();
    let mut cells: Vec<Cell> = Vec::new();

    for pair in pair.into_inner() {
        match pair.as_rule() {
            Rule::fixture_type_name => {
                name = extract_string(pair);
            }
            Rule::gdtf_source => {
                source = Some(parse_gdtf_source(pair)?);
            }
            Rule::fixture_type_content => {
                parse_fixture_content(
                    pair,
                    &mut channels,
                    &mut rich_defs,
                    &mut cells,
                    &mut movement,
                    &mut strobe_curve,
                    &mut special_cases,
                    &mut max_strobe_frequency,
                    &mut min_strobe_frequency,
                    &mut strobe_dmx_offset,
                )?;
            }
            _ => {}
        }
    }

    // The rich form (design §15.6): every channel is a `channel` line, and
    // the type is built from the definitions directly. It does not mix with
    // the v1 map or strobe fields — a strobe belongs on its channel as a
    // function — nor with a GDTF reference, which brings its own channels.
    // Cells bring their fixture-level channels with them (design §17.2):
    // the first cell's, mirroring the rest. Their offsets must not collide
    // with each other or with the fixture-level lines.
    if !cells.is_empty() {
        let ganged =
            ganged_from_cells(&cells).map_err(|e| format!("fixture type \"{name}\": {e}"))?;
        let mut taken: Vec<(u16, String)> = rich_defs
            .iter()
            .flat_map(|(n, d)| {
                std::iter::once(d.offset)
                    .chain(d.fine)
                    .map(move |o| (o, n.to_string()))
            })
            .collect();
        for cell in &cells {
            for (channel, def) in &cell.channels {
                for offset in std::iter::once(def.offset).chain(def.fine) {
                    if let Some((_, other)) = taken.iter().find(|(o, _)| *o == offset) {
                        return Err(format!(
                            "fixture type \"{name}\": cell \"{}\" channel \"{channel}\" offset \
                             {offset} is already used by \"{other}\"",
                            cell.name
                        )
                        .into());
                    }
                    taken.push((offset, format!("{}/{channel}", cell.name)));
                }
            }
        }
        for (channel, def) in ganged {
            if rich_defs.contains_key(channel) {
                return Err(format!(
                    "fixture type \"{name}\": channel \"{channel}\" is both a fixture-level line \
                     and a cell channel; a cell channel's fixture-level form is derived"
                )
                .into());
            }
            rich_defs.insert(channel, def);
        }
    }
    if !rich_defs.is_empty() {
        if !channels.is_empty() {
            return Err(format!(
                "fixture type \"{name}\" mixes `channel` lines with a channel_map; use one \
                 form for the whole type"
            )
            .into());
        }
        if max_strobe_frequency.is_some()
            || min_strobe_frequency.is_some()
            || strobe_dmx_offset.is_some()
        {
            return Err(format!(
                "fixture type \"{name}\" mixes `channel` lines with strobe fields; describe \
                 the strobe as a function on its channel instead: \
                 `channel \"strobe\" @ N {{ function \"strobe\" 16..255 0.5hz..20hz }}`"
            )
            .into());
        }
        if source.is_some() {
            return Err(format!(
                "fixture type \"{name}\" declares `from gdtf(...)` and `channel` lines; a \
                 referential fixture's channels come from the GDTF — remove the channel \
                 lines (or drop the gdtf reference to define it natively)"
            )
            .into());
        }
        // The engine's strobe path keys on a channel named "strobe" with a
        // function named "strobe": a hertz function anywhere else parses
        // and then silently does nothing, which is worse than a refusal.
        for (channel, def) in &rich_defs {
            for function in &def.functions {
                let hertz = function
                    .physical
                    .is_some_and(|p| p.unit == PhysicalUnit::Hertz);
                if hertz && (channel != "strobe" || function.name != "strobe") {
                    return Err(format!(
                        "fixture type \"{name}\": the hertz function \"{}\" on channel \
                         \"{channel}\" would never drive a strobe — the engine looks for \
                         `channel \"strobe\" ... {{ function \"strobe\" ... }}`; rename them",
                        function.name
                    )
                    .into());
                }
            }
        }
        let mut fixture_type = FixtureType::from_channel_defs(name, rich_defs);
        fixture_type.set_movement(movement);
        fixture_type.set_strobe_curve(strobe_curve);
        fixture_type.set_cells(cells);
        return Ok(fixture_type);
    }

    // A referential fixture type carries only human additions (movement);
    // its channels and strobe parameters come from the GDTF. Letting either
    // ride along would silently lose whichever side the loader didn't pick.
    if source.is_some() {
        if !channels.is_empty() {
            return Err(format!(
                "fixture type \"{name}\" declares `from gdtf(...)` and a channel map; \
                 a referential fixture's channels come from the GDTF — remove the \
                 channel_map (or drop the gdtf reference to define it natively)"
            )
            .into());
        }
        if max_strobe_frequency.is_some()
            || min_strobe_frequency.is_some()
            || strobe_dmx_offset.is_some()
        {
            return Err(format!(
                "fixture type \"{name}\" declares `from gdtf(...)` and strobe fields; \
                 a referential fixture's strobe parameters come from the GDTF's \
                 strobe function — remove the strobe fields (or drop the gdtf \
                 reference to define the fixture natively)"
            )
            .into());
        }
    }

    // The parser produces the v1 surface; From<FixtureTypeV1> is the single
    // normalization point into the internal model — no field pokes, no
    // manual step to forget.
    let mut fixture_type: FixtureType = FixtureTypeV1 {
        name,
        channels,
        max_strobe_frequency,
        min_strobe_frequency,
        strobe_dmx_offset,
    }
    .into();
    if let Some(source) = source {
        fixture_type.set_source(source);
    }
    fixture_type.set_movement(movement);
    fixture_type.set_strobe_curve(strobe_curve);
    Ok(fixture_type)
}

fn parse_gdtf_source(pair: Pair<Rule>) -> Result<GdtfSource, Box<dyn Error>> {
    let mut strings = pair
        .into_inner()
        .filter(|p| p.as_rule() == Rule::string)
        .map(|p| p.as_str().trim().trim_matches('"').to_string());
    let path = strings
        .next()
        .ok_or("gdtf reference requires an archive path")?;
    // A fixture type is the whole archive (design §22): the mode is each
    // venue fixture's to state, never the type's.
    if let Some(mode) = strings.next() {
        return Err(format!(
            "a fixture type no longer names a mode — remove `, mode \"{mode}\"` here and put \
             `mode \"{mode}\"` on each venue fixture that uses it"
        )
        .into());
    }
    Ok(GdtfSource { path })
}

/// A fixture line's `mode "..."`, exactly as written: a GDTF can name a
/// mode with a trailing space, and the name must pick that mode.
fn parse_fixture_mode(pair: Pair<Rule>) -> Result<String, Box<dyn Error>> {
    let mode = pair
        .into_inner()
        .find(|p| p.as_rule() == Rule::string)
        .map(|p| p.as_str().trim().trim_matches('"').to_string())
        .ok_or("`mode` needs a quoted mode name")?;
    if mode.trim().is_empty() {
        return Err("`mode` names an empty mode".into());
    }
    Ok(mode)
}

fn parse_movement_block(pair: Pair<Rule>) -> Result<MovementLimits, Box<dyn Error>> {
    let mut movement = MovementLimits::default();
    let mut seen: Vec<String> = Vec::new();
    for param in pair
        .into_inner()
        .filter(|p| p.as_rule() == Rule::movement_param)
    {
        let mut name = String::new();
        let mut value = None;
        for inner in param.into_inner() {
            match inner.as_rule() {
                Rule::movement_param_name => name = inner.as_str().to_string(),
                Rule::speed_value => {
                    let text = inner.as_str().trim();
                    let number = text
                        .strip_suffix("deg/s")
                        .ok_or_else(|| format!("speed \"{text}\" must end in deg/s"))?;
                    value = Some(
                        number
                            .parse::<f64>()
                            .map_err(|e| format!("Invalid speed \"{text}\": {e}"))?,
                    );
                }
                _ => {}
            }
        }
        if seen.contains(&name) {
            return Err(format!("movement declares \"{name}\" more than once").into());
        }
        seen.push(name.clone());
        match name.as_str() {
            "max_pan_speed" => movement.max_pan_speed = value,
            "max_tilt_speed" => movement.max_tilt_speed = value,
            _ => {}
        }
    }
    Ok(movement)
}

/// Parses a physical value with its unit: `270deg`, `-135.5deg`, `0.5hz`.
fn parse_phys_value(text: &str) -> Result<(f64, PhysicalUnit), Box<dyn Error>> {
    let text = text.trim();
    let (number, unit) = split_unit(text);
    let unit = match unit {
        "deg" => PhysicalUnit::Degrees,
        "hz" => PhysicalUnit::Hertz,
        _ => return Err(format!("physical value \"{text}\" needs a unit: deg or hz").into()),
    };
    let value = number
        .parse::<f64>()
        .map_err(|e| format!("invalid physical value \"{text}\": {e}"))?;
    Ok((value, unit))
}

fn parse_phys_range(pair: Pair<Rule>) -> Result<PhysicalRange, Box<dyn Error>> {
    let mut values = pair
        .into_inner()
        .filter(|p| p.as_rule() == Rule::phys_value)
        .map(|p| parse_phys_value(p.as_str()));
    let (from, unit_from) = values.next().ok_or("range needs two values")??;
    let (to, unit_to) = values.next().ok_or("range needs two values")??;
    if unit_from != unit_to {
        return Err("both ends of a range must use the same unit".into());
    }
    Ok(PhysicalRange {
        from,
        to,
        unit: unit_from,
    })
}

fn parse_number<T: std::str::FromStr>(pair: &Pair<Rule>, what: &str) -> Result<T, Box<dyn Error>>
where
    T::Err: std::fmt::Display,
{
    pair.as_str()
        .trim()
        .parse::<T>()
        .map_err(|e| format!("invalid {what} \"{}\": {e}", pair.as_str().trim()).into())
}

/// Parses one `channel "name" @ N fine M range a..b { function ... }` line.
fn parse_channel_def(pair: Pair<Rule>) -> Result<(String, ChannelDef), Box<dyn Error>> {
    let mut name = String::new();
    let mut def = ChannelDef::at(0);
    let mut seen_offset = false;
    for inner in pair.into_inner() {
        match inner.as_rule() {
            Rule::string => name = extract_string(inner),
            Rule::offset_value => {
                def.offset = parse_number::<u16>(&inner, "channel offset")?;
                seen_offset = true;
            }
            Rule::channel_fine => {
                let number = inner
                    .into_inner()
                    .find(|p| p.as_rule() == Rule::offset_value)
                    .ok_or("fine needs an offset")?;
                def.fine = Some(parse_number::<u16>(&number, "fine offset")?);
            }
            Rule::channel_range => {
                let range = inner
                    .into_inner()
                    .find(|p| p.as_rule() == Rule::phys_range)
                    .ok_or("range needs two values")?;
                def.range = Some(parse_phys_range(range)?);
            }
            Rule::channel_block => {
                for function in inner
                    .into_inner()
                    .filter(|p| p.as_rule() == Rule::function_def)
                {
                    def.functions.push(parse_function_def(function)?);
                }
            }
            _ => {}
        }
    }
    if name.is_empty() {
        return Err("channel needs a name".into());
    }
    if name.contains('#') {
        return Err(reserved_channel_name(&name).into());
    }
    if !seen_offset || def.offset == 0 {
        return Err(format!("channel \"{name}\" needs a 1-based offset").into());
    }
    if def.fine == Some(def.offset) {
        return Err(format!("channel \"{name}\": fine byte cannot share the coarse offset").into());
    }
    if def.fine == Some(0) {
        return Err(format!("channel \"{name}\": fine offset is 1-based").into());
    }
    let mut seen_names = std::collections::HashSet::new();
    for function in &def.functions {
        if !seen_names.insert(function.name.as_str()) {
            return Err(format!(
                "channel \"{name}\" declares function \"{}\" more than once",
                function.name
            )
            .into());
        }
        if function.dmx_from > function.dmx_to {
            return Err(format!(
                "channel \"{name}\" function \"{}\": DMX range {}..{} runs backwards",
                function.name, function.dmx_from, function.dmx_to
            )
            .into());
        }
    }
    for (i, a) in def.functions.iter().enumerate() {
        for b in &def.functions[i + 1..] {
            if a.dmx_from <= b.dmx_to && b.dmx_from <= a.dmx_to {
                return Err(format!(
                    "channel \"{name}\": functions \"{}\" ({}..{}) and \"{}\" ({}..{}) overlap; \
                     each DMX value belongs to one function",
                    a.name, a.dmx_from, a.dmx_to, b.name, b.dmx_from, b.dmx_to
                )
                .into());
            }
        }
    }
    Ok((name, def))
}

fn parse_function_def(pair: Pair<Rule>) -> Result<ChannelFunction, Box<dyn Error>> {
    let mut function = ChannelFunction {
        steps: Vec::new(),
        name: String::new(),
        dmx_from: 0,
        dmx_to: 0,
        physical: None,
    };
    for inner in pair.into_inner() {
        match inner.as_rule() {
            Rule::string => function.name = extract_string(inner),
            Rule::dmx_range => {
                let mut numbers = inner
                    .into_inner()
                    .filter(|p| p.as_rule() == Rule::offset_value);
                let from = numbers.next().ok_or("DMX range needs two values")?;
                let to = numbers.next().ok_or("DMX range needs two values")?;
                function.dmx_from = parse_number::<u8>(&from, "DMX value")?;
                function.dmx_to = parse_number::<u8>(&to, "DMX value")?;
            }
            Rule::phys_range => function.physical = Some(parse_phys_range(inner)?),
            _ => {}
        }
    }
    if function.name.is_empty() {
        return Err("function needs a name".into());
    }
    Ok(function)
}

/// A `cell "name" at (x, y, z) { channel ... }` block.
fn parse_cell_def(pair: Pair<Rule>) -> Result<Cell, Box<dyn Error>> {
    let mut cell = Cell {
        name: String::new().into(),
        channels: Default::default(),
        offset: [0.0; 3],
    };
    for inner in pair.into_inner() {
        match inner.as_rule() {
            Rule::string => cell.name = extract_string(inner).into(),
            Rule::cell_offset => {
                cell.offset = parse_vec3(single_vec3(inner)?)?;
            }
            Rule::channel_def => {
                let (name, def) = parse_channel_def(inner)?;
                if cell.channels.contains_key(&name) {
                    return Err(format!(
                        "cell \"{}\": channel \"{name}\" is declared more than once",
                        cell.name
                    )
                    .into());
                }
                cell.channels.insert(name, def);
            }
            _ => {}
        }
    }
    if cell.name.is_empty() {
        return Err("a cell needs a name".into());
    }
    if cell.channels.is_empty() {
        return Err(format!("cell \"{}\" declares no channels", cell.name).into());
    }
    Ok(cell)
}

#[allow(clippy::too_many_arguments)]
fn parse_fixture_content(
    pair: Pair<Rule>,
    channels: &mut NameMap<u16>,
    rich_defs: &mut NameMap<ChannelDef>,
    cells: &mut Vec<Cell>,
    movement: &mut MovementLimits,
    strobe_curve: &mut Option<StrobeCurve>,
    special_cases: &mut Vec<String>,
    max_strobe_frequency: &mut Option<f64>,
    min_strobe_frequency: &mut Option<f64>,
    strobe_dmx_offset: &mut Option<u8>,
) -> Result<(), Box<dyn Error>> {
    for content_pair in pair.into_inner() {
        match content_pair.as_rule() {
            Rule::channel_map => {
                *channels = parse_channel_mappings(content_pair);
                if let Some(name) = channels.keys().find(|k| k.contains('#')) {
                    return Err(reserved_channel_name(&name).into());
                }
            }
            Rule::channel_def => {
                let (name, def) = parse_channel_def(content_pair)?;
                if rich_defs.contains_key(&name) {
                    return Err(format!("channel \"{name}\" is declared more than once").into());
                }
                let taken = rich_defs
                    .values()
                    .flat_map(|d| std::iter::once(d.offset).chain(d.fine));
                for offset in std::iter::once(def.offset).chain(def.fine) {
                    if taken.clone().any(|t| t == offset) {
                        return Err(format!(
                            "channel \"{name}\": offset {offset} is already used by another channel"
                        )
                        .into());
                    }
                }
                rich_defs.insert(name, def);
            }
            Rule::cell_def => {
                let cell = parse_cell_def(content_pair)?;
                if cells.iter().any(|c| c.name == cell.name) {
                    return Err(format!("cell \"{}\" is declared more than once", cell.name).into());
                }
                cells.push(cell);
            }
            Rule::movement_block => {
                *movement = parse_movement_block(content_pair)?;
            }
            Rule::strobe_curve => {
                if strobe_curve.is_some() {
                    return Err("strobe_curve is declared more than once".into());
                }
                let value = content_pair
                    .into_inner()
                    .find(|p| p.as_rule() == Rule::strobe_curve_value)
                    .map(|p| p.as_str().trim().to_string())
                    .unwrap_or_default();
                // The grammar admits each curve's keyword alone.
                *strobe_curve = Some(
                    <StrobeCurve as strum::VariantArray>::VARIANTS
                        .iter()
                        .copied()
                        .find(|curve| curve.keyword() == value)
                        .unwrap_or_default(),
                );
            }
            Rule::max_strobe_frequency => {
                for inner in content_pair.into_inner() {
                    if inner.as_rule() == Rule::number_value {
                        let freq: f64 =
                            inner.as_str().trim().parse().map_err(|e| {
                                format!("Invalid max_strobe_frequency value: {}", e)
                            })?;
                        *max_strobe_frequency = Some(freq);
                    }
                }
            }
            Rule::min_strobe_frequency => {
                for inner in content_pair.into_inner() {
                    if inner.as_rule() == Rule::number_value {
                        let freq: f64 =
                            inner.as_str().trim().parse().map_err(|e| {
                                format!("Invalid min_strobe_frequency value: {}", e)
                            })?;
                        *min_strobe_frequency = Some(freq);
                    }
                }
            }
            Rule::strobe_dmx_offset => {
                for inner in content_pair.into_inner() {
                    if inner.as_rule() == Rule::number_value {
                        let offset: u8 = inner
                            .as_str()
                            .trim()
                            .parse()
                            .map_err(|e| format!("Invalid strobe_dmx_offset value: {}", e))?;
                        *strobe_dmx_offset = Some(offset);
                    }
                }
            }
            Rule::special_cases => {
                *special_cases = parse_special_case_list(content_pair);
            }
            _ => {}
        }
    }
    Ok(())
}

fn parse_channel_mappings(pair: Pair<Rule>) -> NameMap<u16> {
    pair.into_inner()
        .filter(|p| p.as_rule() == Rule::channel_mapping_list)
        .flat_map(|list| list.into_inner())
        .filter(|p| p.as_rule() == Rule::channel_mapping)
        .filter_map(|mapping| {
            let mut key = String::new();
            let mut value = 0u16;

            for inner in mapping.into_inner() {
                match inner.as_rule() {
                    Rule::channel_name => key = extract_string(inner),
                    Rule::channel_number => value = inner.as_str().trim().parse().unwrap_or(0),
                    _ => {}
                }
            }
            if !key.is_empty() && value > 0 {
                Some((key, value))
            } else {
                None
            }
        })
        .collect()
}

fn parse_special_case_list(pair: Pair<Rule>) -> Vec<String> {
    pair.into_inner()
        .filter(|p| p.as_rule() == Rule::special_case_list)
        .flat_map(|list| list.into_inner())
        .filter(|p| p.as_rule() == Rule::special_case)
        .map(|case| extract_string(case))
        .collect()
}

/// `#` is what a state snapshot uses to name a ganged channel's repeats
/// (`red#2`), so a channel of the fixture's own cannot carry it.
fn reserved_channel_name(name: &str) -> String {
    format!(
        "channel \"{name}\": `#` is reserved in channel names (it marks a ganged repeat in state)"
    )
}

fn extract_string(pair: Pair<Rule>) -> String {
    pair.as_str().trim_matches('"').trim().to_string()
}

fn parse_venue_definition(pair: Pair<Rule>) -> Result<Venue, Box<dyn Error>> {
    let mut name = String::new();
    let mut body = VenueBody::default();

    for pair in pair.into_inner() {
        match pair.as_rule() {
            Rule::string => {
                name = extract_string(pair);
            }
            Rule::venue_content => {
                parse_venue_content(pair, &mut body)?;
            }
            _ => {}
        }
    }

    if name.is_empty() {
        return Err("Venue name is required".into());
    }

    Ok(Venue::new(name, body.fixtures)
        .with_focus_points(body.focus_points)
        .with_source(body.source))
}

/// What a venue body accumulates while parsing.
#[derive(Default)]
struct VenueBody {
    fixtures: HashMap<String, Fixture>,
    focus_points: BTreeMap<String, Vec3>,
    source: Option<VenueSource>,
}

/// Parses a `(x, y, z)` triple.
fn parse_vec3(pair: Pair<Rule>) -> Result<Vec3, Box<dyn Error>> {
    let mut values = [0.0; 3];
    let mut count = 0;
    for inner in pair
        .into_inner()
        .filter(|p| p.as_rule() == Rule::signed_number)
    {
        if count == 3 {
            break;
        }
        values[count] = inner
            .as_str()
            .trim()
            .parse::<f64>()
            .map_err(|e| format!("Invalid coordinate \"{}\": {e}", inner.as_str()))?;
        count += 1;
    }
    if count != 3 {
        return Err("a coordinate triple needs exactly three numbers".into());
    }
    Ok(values)
}

fn parse_venue_source(pair: Pair<Rule>) -> Result<VenueSource, Box<dyn Error>> {
    let mut mvr = None;
    let mut origin = [0.0; 3];
    for inner in pair.into_inner() {
        match inner.as_rule() {
            Rule::string => mvr = Some(extract_string(inner)),
            Rule::venue_origin => {
                let vec = inner
                    .into_inner()
                    .find(|p| p.as_rule() == Rule::vec3)
                    .ok_or("origin requires a coordinate triple")?;
                origin = parse_vec3(vec)?;
            }
            _ => {}
        }
    }
    Ok(VenueSource {
        mvr: mvr.ok_or("mvr import requires an archive path")?,
        origin,
    })
}

fn parse_venue_content(pair: Pair<Rule>, body: &mut VenueBody) -> Result<(), Box<dyn Error>> {
    for content_pair in pair.into_inner() {
        match content_pair.as_rule() {
            Rule::fixture => {
                let fixture = parse_fixture_definition(content_pair)?;
                if body.fixtures.contains_key(fixture.name()) {
                    return Err(format!(
                        "venue declares fixture \"{}\" more than once",
                        fixture.name()
                    )
                    .into());
                }
                body.fixtures.insert(fixture.name().to_string(), fixture);
            }
            Rule::focus_point => {
                let mut name = String::new();
                let mut point = None;
                for inner in content_pair.into_inner() {
                    match inner.as_rule() {
                        Rule::string => name = extract_string(inner),
                        Rule::vec3 => point = Some(parse_vec3(inner)?),
                        _ => {}
                    }
                }
                if name.is_empty() {
                    return Err("focus point name is required".into());
                }
                if body.focus_points.contains_key(&name) {
                    return Err(
                        format!("venue declares focus point \"{name}\" more than once").into(),
                    );
                }
                body.focus_points.insert(
                    name,
                    point.ok_or("focus point requires a coordinate triple")?,
                );
            }
            Rule::venue_source => {
                if body.source.is_some() {
                    return Err("venue declares `imported from mvr(...)` more than once".into());
                }
                body.source = Some(parse_venue_source(content_pair)?);
            }
            // `group` still parses so this can say what to do about it. Venue
            // groups were superseded by fixture tags one release after they
            // landed; a bare pest failure here would only say "expected
            // fixture", which is no help to someone holding a rig file.
            Rule::group => {
                let name = content_pair
                    .into_inner()
                    .find(|p| p.as_rule() == Rule::string)
                    .map(extract_string)
                    .unwrap_or_default();
                return Err(format!(
                    "venue group `{name}` is no longer supported. Tag the fixtures \
                     instead — add a tag to each member, e.g. `tags [\"{name}\"]`, \
                     then declare a logical group under `dmx.lighting.groups` in \
                     the player config:\n\n{}\n\
                     Tags survive a venue change; venue groups did not.",
                    migration_yaml(&name)
                )
                .into());
            }
            _ => {}
        }
    }
    Ok(())
}

/// The config the venue-group migration message tells the reader to write.
///
/// Extracted so a test can feed the *actual* advice to the loader rather than a
/// copy of it. `groups` is a map keyed by name, and an earlier version of this
/// message printed a sequence — following it produced a config that would not
/// load, which is worse than the error it replaced. A test that parses its own
/// hand-written string cannot catch that.
pub(crate) fn migration_yaml(name: &str) -> String {
    format!(
        "    groups:\n      {name}:\n        name: {name}\n        \
         constraints:\n          - AllOf: [\"{name}\"]\n"
    )
}

pub(crate) fn parse_fixture_definition(pair: Pair<Rule>) -> Result<Fixture, Box<dyn Error>> {
    let mut name: Option<String> = None;
    let mut fixture_type = String::new();
    let mut universe = 0u16;
    let mut start_channel = 0u16;
    let mut tags: Option<Vec<String>> = None;
    let mut position = None;
    let mut rotation = None;
    let mut mode = None;
    let mut beam_angle: Option<f64> = None;

    for pair in pair.into_inner() {
        match pair.as_rule() {
            // Positional: the first quoted value is the fixture's name, a
            // second is its type. Only the type may be given either way.
            Rule::string => match name {
                None => name = Some(extract_string(pair)),
                Some(_) => fixture_type = extract_string(pair),
            },
            Rule::identifier => {
                fixture_type = pair.as_str().to_string();
            }
            Rule::fixture_mode => {
                mode = Some(parse_fixture_mode(pair).map_err(|e| {
                    format!("fixture \"{}\": {e}", name.as_deref().unwrap_or_default())
                })?);
            }
            Rule::universe_num => {
                universe = pair.as_str().trim().parse()?;
            }
            Rule::address_num => {
                start_channel = pair.as_str().trim().parse()?;
            }
            Rule::tags => {
                if tags.is_some() {
                    return Err(duplicate_attribute(name.as_deref(), "tags"));
                }
                tags = Some(parse_tags(pair));
            }
            Rule::position => {
                if position.is_some() {
                    return Err(duplicate_attribute(name.as_deref(), "position"));
                }
                position = Some(parse_vec3(single_vec3(pair)?)?);
            }
            Rule::rotation => {
                if rotation.is_some() {
                    return Err(duplicate_attribute(name.as_deref(), "rotation"));
                }
                rotation = Some(parse_vec3(single_vec3(pair)?)?);
            }
            Rule::beam_angle => {
                if beam_angle.is_some() {
                    return Err(duplicate_attribute(name.as_deref(), "beam_angle"));
                }
                let text = pair
                    .into_inner()
                    .next()
                    .map(|p| p.as_str().trim().to_string())
                    .unwrap_or_default();
                let degrees: f64 = text.parse()?;
                if !beam_angle_valid(degrees) {
                    return Err(format!(
                        "fixture \"{}\": beam_angle {text} is not allowed; it is degrees, \
                         greater than 0 and at most {MAX_BEAM_ANGLE}",
                        name.as_deref().unwrap_or_default()
                    )
                    .into());
                }
                beam_angle = Some(degrees);
            }
            _ => {}
        }
    }

    Ok(Fixture::new(
        name.unwrap_or_default(),
        fixture_type,
        universe,
        start_channel,
        tags.unwrap_or_default(),
    )
    .with_mode(mode)
    .with_position(position)
    .with_rotation(rotation)
    .with_beam_angle(beam_angle))
}

fn duplicate_attribute(fixture: Option<&str>, attribute: &str) -> Box<dyn Error> {
    format!(
        "fixture \"{}\" declares `{attribute}` more than once",
        fixture.unwrap_or_default()
    )
    .into()
}

/// The `vec3` inside a `position`/`rotation` attribute.
fn single_vec3(pair: Pair<Rule>) -> Result<Pair<Rule>, Box<dyn Error>> {
    pair.into_inner()
        .find(|p| p.as_rule() == Rule::vec3)
        .ok_or_else(|| "coordinate triple required".into())
}

fn parse_tags(pair: Pair<Rule>) -> Vec<String> {
    pair.into_inner()
        .filter(|p| p.as_rule() == Rule::tag_list)
        .flat_map(|tag_list| {
            tag_list
                .into_inner()
                .filter(|p| p.as_rule() == Rule::string)
                .map(|tag| extract_string(tag))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::types::Dsl;

    // ── parse_fixture_types ──────────────────────────────────────

    #[test]
    fn fixture_type_basic_channels() {
        let content = r#"fixture_type "LED_Par" {
    channels: 4
    channel_map: {
        "red": 1,
        "green": 2,
        "blue": 3,
        "dimmer": 4
    }
}"#;
        let result = parse_fixture_types(content).unwrap();
        assert_eq!(result.len(), 1);
        let ft = result.get("LED_Par").unwrap();
        assert_eq!(ft.name(), "LED_Par");
        assert_eq!(ft.channels().len(), 4);
        assert_eq!(ft.channels().get("red"), Some(&1));
        assert_eq!(ft.channels().get("dimmer"), Some(&4));
    }

    #[test]
    fn fixture_type_strobe_properties() {
        let content = r#"fixture_type "Strobe_Fix" {
    channels: 2
    channel_map: {
        "dimmer": 1,
        "strobe": 2
    }
    max_strobe_frequency: 25.0
    min_strobe_frequency: 0.5
    strobe_dmx_offset: 10
}"#;
        let result = parse_fixture_types(content).unwrap();
        let ft = result.get("Strobe_Fix").unwrap();
        assert_eq!(ft.max_strobe_frequency(), Some(25.0));
        assert_eq!(ft.min_strobe_frequency(), Some(0.5));
        assert_eq!(ft.strobe_dmx_offset(), Some(10));
    }

    #[test]
    fn fixture_type_no_strobe() {
        let content = r#"fixture_type "Simple" {
    channels: 1
    channel_map: {
        "dimmer": 1
    }
}"#;
        let result = parse_fixture_types(content).unwrap();
        let ft = result.get("Simple").unwrap();
        assert_eq!(ft.max_strobe_frequency(), None);
        assert_eq!(ft.min_strobe_frequency(), None);
        assert_eq!(ft.strobe_dmx_offset(), None);
    }

    #[test]
    fn fixture_type_multiple() {
        let content = r#"fixture_type "TypeA" {
    channels: 1
    channel_map: { "dimmer": 1 }
}

fixture_type "TypeB" {
    channels: 3
    channel_map: {
        "red": 1,
        "green": 2,
        "blue": 3
    }
}"#;
        let result = parse_fixture_types(content).unwrap();
        assert_eq!(result.len(), 2);
        assert!(result.contains_key("TypeA"));
        assert!(result.contains_key("TypeB"));
    }

    #[test]
    fn fixture_type_with_special_cases() {
        let content = r#"fixture_type "RGBW" {
    channels: 5
    channel_map: {
        "dimmer": 1,
        "red": 2,
        "green": 3,
        "blue": 4,
        "white": 5
    }
    special_cases: ["RGB", "Dimmer"]
}"#;
        let result = parse_fixture_types(content).unwrap();
        assert_eq!(result.len(), 1);
        assert!(result.contains_key("RGBW"));
    }

    #[test]
    fn fixture_type_strobe_fields_without_strobe_channel() {
        // Fields with no "strobe" channel to attach to stay plain fields —
        // through the real grammar, not just the Rust constructors.
        let content = r#"fixture_type "Blinder" {
    channels: 1
    channel_map: {
        "dimmer": 1
    }
    max_strobe_frequency: 25.0
    min_strobe_frequency: 0.5
    strobe_dmx_offset: 10
}"#;
        let result = parse_fixture_types(content).unwrap();
        let ft = result.get("Blinder").unwrap();
        assert_eq!(ft.max_strobe_frequency(), Some(25.0));
        assert_eq!(ft.min_strobe_frequency(), Some(0.5));
        assert_eq!(ft.strobe_dmx_offset(), Some(10));
        assert!(ft.channel_defs().get("strobe").is_none());
    }

    #[test]
    fn fixture_type_without_channel_map() {
        // The grammar allows a fixture type with no channel_map at all.
        let content = r#"fixture_type "Fieldsy" {
    channels: 2
    max_strobe_frequency: 20.0
}"#;
        let result = parse_fixture_types(content).unwrap();
        let ft = result.get("Fieldsy").unwrap();
        assert!(ft.channels().is_empty());
        assert_eq!(ft.max_strobe_frequency(), Some(20.0));
    }

    #[test]
    fn fixture_type_empty_input() {
        let result = parse_fixture_types("").unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn fixture_type_comments_only() {
        let content = "# This is a comment\n# Another comment\n";
        let result = parse_fixture_types(content).unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn fixture_type_invalid_syntax() {
        let content = "fixture_type {";
        assert!(parse_fixture_types(content).is_err());
    }

    // ── referential fixture types ────────────────────────────────

    #[test]
    fn referential_fixture_type_parses_with_movement() {
        let content = r#"fixture_type "Brick"
  from gdtf("lighting/library/pb15.gdtf")
{
  movement { max_pan_speed: 240.0deg/s max_tilt_speed: 200deg/s }
}"#;
        let result = parse_fixture_types(content).unwrap();
        let ft = result.get("Brick").unwrap();
        let source = ft.source().unwrap();
        assert_eq!(source.path, "lighting/library/pb15.gdtf");
        assert_eq!(ft.movement().max_pan_speed, Some(240.0));
        assert_eq!(ft.movement().max_tilt_speed, Some(200.0));
        assert!(ft.channels().is_empty());
    }

    #[test]
    fn referential_with_channel_map_is_rejected() {
        let content = r#"fixture_type "Brick"
  from gdtf("x.gdtf")
{
  channel_map: { "red": 1 }
}"#;
        let err = parse_fixture_types(content).unwrap_err().to_string();
        assert!(err.contains("channels come from the GDTF"), "{err}");
    }

    #[test]
    fn referential_with_strobe_fields_is_rejected() {
        // Silently dropping these was worse than refusing: the file looked
        // configured while the override never applied.
        let content = r#"fixture_type "Brick"
  from gdtf("x.gdtf")
{
  max_strobe_frequency: 999.0
}"#;
        let err = parse_fixture_types(content).unwrap_err().to_string();
        assert!(
            err.contains("strobe parameters come from the GDTF"),
            "{err}"
        );
    }

    #[test]
    fn duplicate_movement_params_are_rejected() {
        let content = r#"fixture_type "M" {
  movement { max_pan_speed: 100deg/s max_pan_speed: 200deg/s }
}"#;
        let err = parse_fixture_types(content).unwrap_err().to_string();
        assert!(err.contains("more than once"), "{err}");
    }

    #[test]
    fn empty_movement_block_is_fine() {
        let content = r#"fixture_type "M" {
  movement { }
}"#;
        let ft = parse_fixture_types(content).unwrap();
        assert!(ft.get("M").unwrap().movement().is_empty());
    }

    #[test]
    fn speed_without_unit_is_a_parse_error() {
        let content = r#"fixture_type "M" {
  movement { max_pan_speed: 240 }
}"#;
        assert!(parse_fixture_types(content).is_err());
    }

    // ── parse_venues ─────────────────────────────────────────────

    #[test]
    fn venue_empty() {
        let content = r#"venue "Empty Hall" { }"#;
        let result = parse_venues(content).unwrap();
        assert_eq!(result.len(), 1);
        let v = result.get("Empty Hall").unwrap();
        assert_eq!(v.name(), "Empty Hall");
        assert!(v.fixtures().is_empty());
    }

    #[test]
    fn venue_with_fixtures() {
        let content = r#"venue "Club" {
    fixture "Spot1" GenericPar @ 1:1
    fixture "Spot2" GenericPar @ 1:5
    fixture "Spot3" GenericPar @ 2:1
}"#;
        let result = parse_venues(content).unwrap();
        let v = result.get("Club").unwrap();
        assert_eq!(v.fixtures().len(), 3);

        let s1 = v.fixtures().get("Spot1").unwrap();
        assert_eq!(s1.fixture_type(), "GenericPar");
        assert_eq!(s1.universe(), 1);
        assert_eq!(s1.start_channel(), 1);

        let s3 = v.fixtures().get("Spot3").unwrap();
        assert_eq!(s3.universe(), 2);
        assert_eq!(s3.start_channel(), 1);
    }

    #[test]
    fn venue_with_tags() {
        let content = r#"venue "Tagged" {
    fixture "Wash1" Par @ 1:1 tags ["front", "wash"]
    fixture "Wash2" Par @ 1:5 tags ["back"]
}"#;
        let result = parse_venues(content).unwrap();
        let v = result.get("Tagged").unwrap();
        assert_eq!(v.fixtures().len(), 2);

        let w1 = v.fixtures().get("Wash1").unwrap();
        assert_eq!(w1.tags(), &["front", "wash"]);

        let w2 = v.fixtures().get("Wash2").unwrap();
        assert_eq!(w2.tags(), &["back"]);
    }

    #[test]
    fn venue_group_is_rejected_with_migration_advice() {
        // Venue groups are refused in favour of fixture tags. The error has
        // to be actionable: this is a rig file someone may be reading at
        // soundcheck.
        let content = r#"venue "Stage" {
    fixture "L1" Par @ 1:1
    fixture "L2" Par @ 1:5
    group "front" = L1, L2
}"#;
        let msg = match parse_venues(content) {
            Ok(_) => panic!("venue groups should be rejected"),
            Err(e) => e.to_string(),
        };
        assert!(msg.contains("front"), "should name the group: {msg}");
        assert!(msg.contains("tags"), "should point at tags: {msg}");
        assert!(
            msg.contains("dmx.lighting.groups"),
            "should point at logical groups: {msg}"
        );
    }

    #[test]
    fn venue_multiple() {
        let content = r#"venue "A" {
    fixture "F1" Par @ 1:1
}

venue "B" {
    fixture "F2" Par @ 2:1
}"#;
        let result = parse_venues(content).unwrap();
        assert_eq!(result.len(), 2);
        assert!(result.contains_key("A"));
        assert!(result.contains_key("B"));
    }

    #[test]
    fn venue_with_comments() {
        let content = r#"# Main venue
venue "Main" {
    fixture "F1" Par @ 1:1
}"#;
        let result = parse_venues(content).unwrap();
        assert_eq!(result.len(), 1);
        assert!(result.contains_key("Main"));
    }

    #[test]
    fn venue_empty_input() {
        let result = parse_venues("").unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn venue_invalid_syntax() {
        let content = "venue {";
        assert!(parse_venues(content).is_err());
    }

    // ── parse_fixture_definition (standalone) ────────────────────

    #[test]
    fn fixture_definition_basic() {
        let content = r#"fixture "MyLight" SomePar @ 3:17"#;
        let mut pairs = LightingParser::parse(Rule::fixture, content).unwrap();
        let pair = pairs.next().unwrap();
        let f = parse_fixture_definition(pair).unwrap();
        assert_eq!(f.name(), "MyLight");
        assert_eq!(f.fixture_type(), "SomePar");
        assert_eq!(f.universe(), 3);
        assert_eq!(f.start_channel(), 17);
    }

    #[test]
    fn fixture_definition_with_tags() {
        let content = r#"fixture "Spot" GenericSpot @ 1:100 tags ["front", "spot"]"#;
        let mut pairs = LightingParser::parse(Rule::fixture, content).unwrap();
        let pair = pairs.next().unwrap();
        let f = parse_fixture_definition(pair).unwrap();
        assert_eq!(f.name(), "Spot");
        assert_eq!(f.tags(), &["front", "spot"]);
    }

    // ── per-fixture modes (design §21) ───────────────────────────

    fn one_fixture(line: &str) -> Fixture {
        let venues = parse_venues(&format!("venue \"V\" {{\n  {line}\n}}\n"))
            .unwrap_or_else(|e| panic!("{line}: {e}"));
        venues["V"].fixtures().values().next().unwrap().clone()
    }

    #[test]
    fn a_fixture_may_name_its_mode_after_its_type() {
        let f = one_fixture(
            "fixture \"Brick8\" Astera-PixelBrick mode \"9: RGBWS\" @ 1:29 tags [\"wash\"] position (1, 2, 3)",
        );
        assert_eq!(f.fixture_type(), "Astera-PixelBrick");
        assert_eq!(f.mode(), Some("9: RGBWS"));
        assert_eq!(f.start_channel(), 29);
        assert_eq!(f.tags(), ["wash"]);
        // Without one, the parser takes the line as written; the loader is
        // where a GDTF fixture with no mode is refused.
        let f = one_fixture("fixture \"Brick1\" Astera-PixelBrick @ 1:1");
        assert_eq!(f.mode(), None);
    }

    #[test]
    fn a_mode_is_kept_exactly_as_written() {
        let f = one_fixture("fixture \"A\" T mode \"Mode 8 - Pixel RGBW \" @ 1:1");
        assert_eq!(f.mode(), Some("Mode 8 - Pixel RGBW "));
    }

    #[test]
    fn mode_does_not_steal_a_type_or_tag_named_like_it() {
        // `identifier` is atomic and greedy, so a type named `mode` is a type.
        let f = one_fixture("fixture \"A\" mode @ 1:1");
        assert_eq!((f.fixture_type(), f.mode()), ("mode", None));
        let f = one_fixture("fixture \"A\" mode-x @ 1:1");
        assert_eq!((f.fixture_type(), f.mode()), ("mode-x", None));
        let f = one_fixture("fixture \"A\" modes mode \"M\" @ 1:1");
        assert_eq!((f.fixture_type(), f.mode()), ("modes", Some("M")));
        let f = one_fixture("fixture \"A\" mode mode \"M\" @ 1:1 tags [\"mode\"]");
        assert_eq!((f.fixture_type(), f.mode()), ("mode", Some("M")));
        assert_eq!(f.tags(), ["mode"]);
        // A quoted type, then a mode.
        let f = one_fixture("fixture \"A\" \"Moving Head\" mode \"16 bit\" @ 2:5");
        assert_eq!(
            (f.fixture_type(), f.mode()),
            ("Moving Head", Some("16 bit"))
        );
        let f = one_fixture("fixture \"A\" \"mode\" mode \"mode\" @ 2:5");
        assert_eq!((f.fixture_type(), f.mode()), ("mode", Some("mode")));
    }

    #[test]
    fn a_mode_anywhere_but_after_the_type_is_refused() {
        for line in [
            "fixture \"A\" T @ 1:1 mode \"M\"",
            "fixture \"A\" mode \"M\" T @ 1:1",
            "fixture \"A\" T mode \"M\" mode \"N\" @ 1:1",
            "fixture \"A\" T mode M @ 1:1",
        ] {
            let content = format!("venue \"V\" {{\n  {line}\n}}\n");
            assert!(parse_venues(&content).is_err(), "{line}");
        }
        let err = parse_venues("venue \"V\" {\n  fixture \"A\" T mode \" \" @ 1:1\n}\n")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("fixture \"A\": `mode` names an empty mode"),
            "{err}"
        );
    }

    #[test]
    fn a_fixture_line_round_trips_its_mode() {
        for line in [
            "fixture \"A\" Brick mode \"9: RGBWS\" @ 1:29 tags [\"x\"] position (1, 2, 3) rotation (0, 0, 90)",
            "fixture \"A\" \"Moving Head\" mode \"8: RGBS \" @ 1:1",
            "fixture \"A\" mode mode \"mode\" @ 1:1",
            "fixture \"A\" Brick @ 1:1",
        ] {
            let f = one_fixture(line);
            assert_eq!(Dsl(&f).to_string(), line);
            let again = one_fixture(&Dsl(&f).to_string());
            assert_eq!(again.mode(), f.mode());
            assert_eq!(again.fixture_type(), f.fixture_type());
        }
    }

    #[test]
    fn a_fixture_type_names_no_mode_and_the_old_form_says_what_to_do() {
        let types = parse_fixture_types(
            "fixture_type \"Brick\"\n  from gdtf(\"lighting/library/pb15.gdtf\")\n{\n}\n",
        )
        .unwrap();
        assert_eq!(
            types["Brick"].source().unwrap().path,
            "lighting/library/pb15.gdtf"
        );
        let err = parse_fixture_types(
            "fixture_type \"Brick\"\n  from gdtf(\"x.gdtf\", mode \"8: RGBS\")\n{\n}\n",
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("a fixture type no longer names a mode"),
            "{err}"
        );
        assert!(err.contains("remove `, mode \"8: RGBS\"`"), "{err}");
        assert!(
            err.contains("put `mode \"8: RGBS\"` on each venue fixture"),
            "{err}"
        );
    }

    #[test]
    fn a_one_digit_address_survives_a_trailing_comment() {
        // A seeded venue writes `# layer "..."` after every fixture; an
        // unplaced one ends at its address, and a one-digit address used
        // to swallow the comment (pest's implicit whitespace in a
        // non-atomic digit run).
        let venues = parse_venues(
            "venue \"V\" {\n  fixture \"A\" Par @ 1:9  # layer \"Club\"\n  fixture \"B\" Par @ 2:100  # layer \"Back Wall\"\n}\n",
        )
        .unwrap();
        let v = &venues["V"];
        assert_eq!(v.fixtures()["A"].start_channel(), 9);
        assert_eq!(v.fixtures()["B"].start_channel(), 100);
    }
}

#[cfg(test)]
mod migration_advice_tests {
    /// Parses a `Lighting` block the way the loader does, via the `config`
    /// crate rather than a serde_yaml dependency this crate does not carry.
    fn parse(yaml: &str) -> Result<crate::config::Lighting, config::ConfigError> {
        config::Config::builder()
            .add_source(config::File::from_str(yaml, config::FileFormat::Yaml))
            .build()?
            .try_deserialize()
    }

    /// The shape the venue-group migration message tells people to write must
    /// actually load.
    ///
    /// `groups` is a map keyed by name, and the advice printed a sequence — so
    /// following it produced a config that fails to deserialize, which is worse
    /// than the error it was replacing.
    #[test]
    fn the_migration_advice_shape_deserializes() {
        // The advice itself, not a copy of it. Parsing a hand-written string
        // here left the real message free to say anything: reverting it to a
        // sequence kept this test green, which is the failure it exists to
        // prevent.
        let advice = super::migration_yaml("wash");
        let dedented: String = advice
            .lines()
            .map(|line| line.strip_prefix("    ").unwrap_or(line))
            .collect::<Vec<_>>()
            .join("\n");
        let lighting: crate::config::Lighting =
            parse(&dedented).expect("the shape the migration message prints must load");
        assert!(lighting.groups().contains_key("wash"));
        assert_eq!(lighting.groups()["wash"].name(), "wash");
    }

    #[test]
    fn a_sequence_of_groups_does_not_load() {
        // Guards the advice against drifting back to a list.
        let yaml = "groups:\n  - name: wash\n    constraints:\n      - AllOf: [\"wash\"]\n";
        assert!(
            parse(yaml).is_err(),
            "a sequence must not silently load, or the advice cannot be checked"
        );
    }
}
