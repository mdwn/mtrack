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

//! Loading the ambient light's show. The player's engine, `mtrack verify` and
//! the Lighting overview all load it here, so what one accepts the others do.

use std::path::{Path, PathBuf};

use crate::config::Lighting;
use crate::config::ambient::{PlaylistAmbient, ResolvedAmbient, resolve, show_named};
use crate::lighting::effects::LayerSet;
use crate::lighting::parser::{LightShow, parse_light_file};
use crate::lighting::validation::validate_light_shows;

/// Ambient light ready to play: its settings and its parsed shows.
#[derive(Clone, Debug)]
pub struct AmbientShow {
    pub settings: ResolvedAmbient,
    pub path: PathBuf,
    /// The file as read, to tell an edited show from the same one.
    pub content: String,
    /// In the file's order, as a song's shows are.
    pub shows: Vec<LightShow>,
}

impl AmbientShow {
    /// The same settings and the same shows: nothing to cross into.
    pub fn same_as(&self, other: &AmbientShow) -> bool {
        self.settings == other.settings && self.path == other.path && self.content == other.content
    }
}

/// Why ambient light cannot play.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{reason}")]
pub struct AmbientError {
    /// The show, as written; empty when a timing is not a duration and the
    /// show is not named.
    pub show: String,
    /// Where the show was looked for: `None` when its timings do not read,
    /// before any file is.
    pub path: Option<PathBuf>,
    pub reason: String,
}

/// A show path as written, relative to the project unless absolute.
pub fn show_path(base: Option<&Path>, show: &str) -> PathBuf {
    let path = Path::new(show);
    match base {
        Some(base) if path.is_relative() => base.join(path),
        _ => path.to_path_buf(),
    }
}

/// The ambient light `lighting`'s settings and `playlist`'s give, read from
/// the project at `base`: `None` when there is none. The show has no song, so
/// no tempo map: its times are in seconds. It is checked against the groups
/// `lighting` defines, when given.
pub fn load(
    base: Option<&Path>,
    layers: &LayerSet,
    lighting: Option<&Lighting>,
    playlist: Option<&PlaylistAmbient>,
) -> Result<Option<AmbientShow>, AmbientError> {
    let player = lighting.and_then(Lighting::ambient);
    let named = show_named(player, playlist).unwrap_or_default();
    let settings = match resolve(player, playlist) {
        Ok(Some(settings)) => settings,
        Ok(None) => return Ok(None),
        Err(reason) => {
            return Err(AmbientError {
                show: named.to_string(),
                path: None,
                reason,
            });
        }
    };
    let path = show_path(base, &settings.show);
    let load_error = |reason: String| AmbientError {
        show: settings.show.clone(),
        path: Some(path.clone()),
        reason,
    };
    let content = crate::util::read_to_string(&path).map_err(|e| load_error(e.to_string()))?;
    let shows = parse_light_file(layers, &content, Some(&path), None)
        .map_err(|e| load_error(e.to_string()))?;
    if shows.is_empty() {
        return Err(load_error("the file has no show".to_string()));
    }
    validate_light_shows(&shows, lighting).map_err(|e| load_error(e.to_string()))?;
    Ok(Some(AmbientShow {
        settings,
        path,
        content,
        shows: shows.into_values().collect(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, content: &str) {
        std::fs::write(dir.join(name), content).unwrap();
    }

    fn lighting(yaml: &str) -> Lighting {
        read(yaml)
    }

    fn read<T: serde::de::DeserializeOwned>(yaml: &str) -> T {
        ::config::Config::builder()
            .add_source(::config::File::from_str(yaml, ::config::FileFormat::Yaml))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap()
    }

    const GOOD: &str =
        "show \"Glow\" {\n    @00:00.000\n    wash: static color: \"blue\", duration: 5s\n}\n";

    const WASH: &str =
        "groups:\n  wash:\n    name: wash\n    constraints:\n      - AllOf: [wash]\n";

    fn load_in(dir: &Path, lighting: &Lighting) -> Result<Option<AmbientShow>, AmbientError> {
        load(Some(dir), &LayerSet::default(), Some(lighting), None)
    }

    fn reason(result: Result<Option<AmbientShow>, AmbientError>) -> String {
        result.unwrap_err().to_string()
    }

    #[test]
    fn a_good_show_loads_with_its_path() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.light", GOOD);
        let config = lighting(&format!("ambient:\n  show: a.light\n{WASH}"));
        let loaded = load_in(dir.path(), &config).unwrap().unwrap();
        assert_eq!(loaded.path, dir.path().join("a.light"));
        assert_eq!(loaded.shows.len(), 1);
        assert_eq!(loaded.content, GOOD);
    }

    #[test]
    fn no_ambient_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load_in(dir.path(), &lighting("{}")).unwrap().is_none());
    }

    #[test]
    fn a_missing_file_is_refused_naming_it() {
        let dir = tempfile::tempdir().unwrap();
        let config = lighting("ambient:\n  show: nope.light\n");
        let error = load_in(dir.path(), &config).unwrap_err();
        assert_eq!(error.show, "nope.light");
        assert_eq!(error.path, Some(dir.path().join("nope.light")));
        assert!(error.reason.contains("No such file"), "{error}");
    }

    #[test]
    fn a_show_that_does_not_parse_is_refused_with_why() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "a.light",
            "show \"Glow\" {\n    @00:00.000\n    wash: static color: \"blue\"\n}\n",
        );
        let config = lighting("ambient:\n  show: a.light\n");
        assert!(
            reason(load_in(dir.path(), &config)).contains("duration"),
            "an effect with no duration says so"
        );
    }

    #[test]
    fn an_empty_file_has_no_show() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.light", "// nothing here\n");
        let config = lighting("ambient:\n  show: a.light\n");
        assert_eq!(reason(load_in(dir.path(), &config)), "the file has no show");
    }

    #[test]
    fn a_group_the_config_lacks_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.light", GOOD);
        let config = lighting("ambient:\n  show: a.light\n");
        let reason = reason(load_in(dir.path(), &config));
        assert!(reason.contains("wash (not found in config)"), "{reason}");

        let config = lighting(&format!("ambient:\n  show: a.light\n{WASH}"));
        assert!(load_in(dir.path(), &config).unwrap().is_some());
    }

    #[test]
    fn a_timing_that_is_not_a_duration_is_misconfigured() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.light", GOOD);
        let config = lighting("ambient:\n  show: a.light\n  fade_in: soon\n");
        let error = load_in(dir.path(), &config).unwrap_err();
        assert_eq!(error.show, "a.light");
        assert_eq!(error.path, None);
        assert!(error.reason.contains("fade_in"), "{error}");
    }

    #[test]
    fn a_playlist_names_its_own_show() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "b.light", GOOD);
        let config = lighting(WASH);
        let playlist: PlaylistAmbient = read("show: b.light");
        let loaded = load(
            Some(dir.path()),
            &LayerSet::default(),
            Some(&config),
            Some(&playlist),
        )
        .unwrap()
        .unwrap();
        assert_eq!(loaded.path, dir.path().join("b.light"));
    }
}
