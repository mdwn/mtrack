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

//! Which lighting layers the loaded shows use, so a change to the layer
//! list that would orphan one is refused (design §3.5).

use std::collections::BTreeSet;
use std::sync::Arc;

use super::Player;
use crate::config;
use crate::lighting::effects::LayerSet;
use crate::songs::Songs;

/// A layer a profile change would remove, and the shows that name it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct LayerLoss {
    pub layer: String,
    /// Where it is used, each as `song (file, show "name")`.
    pub shows: Vec<String>,
}

/// The refusal for a profile change that removes or renames layers some
/// shows use: what every surface that saves a profile says.
pub fn layer_loss_message(losses: &[LayerLoss]) -> String {
    let parts: Vec<String> = losses
        .iter()
        .map(|loss| format!("'{}' (used by {})", loss.layer, loss.shows.join("; ")))
        .collect();
    format!(
        "the lighting layers cannot be saved: removing or renaming a layer a show uses would \
         leave that show unable to load; {}. Change those shows first.",
        parts.join(", ")
    )
}

/// The layers a change of the config from `before` to `after` removes or
/// renames from the set some host runs: this one, each host a profile of
/// either names, and any other (which runs the profiles that name none).
/// The songs are the same on every host, so a show that needs a layer on
/// one needs it on all: an edit, a removed profile and a profile put in
/// ahead of another are all held to it alike.
fn removed_layers(before: &config::Player, after: &config::Player) -> BTreeSet<String> {
    // A name no host has: what a host no profile names runs.
    const ANY_OTHER_HOST: &str = "\0";
    let named = |config: &config::Player| -> Vec<String> {
        config
            .profile_list()
            .unwrap_or_default()
            .iter()
            .filter_map(|p| p.hostname().map(String::from))
            .collect()
    };
    let mut hosts: BTreeSet<String> = named(before).into_iter().chain(named(after)).collect();
    hosts.insert(config::resolve_hostname());
    hosts.insert(ANY_OTHER_HOST.to_string());
    let layers = |config: &config::Player, host: &str| -> Vec<String> {
        config::lighting::layer_set(config.lighting_for_host(host))
            .names()
            .to_vec()
    };
    hosts
        .iter()
        .flat_map(|host| {
            let kept = layers(after, host);
            layers(before, host)
                .into_iter()
                .filter(move |name| !kept.contains(name))
        })
        .collect()
}

/// The one rule every save of the config is held to (design §3.5): the
/// layers the change from `before` to `after` removes or renames that the
/// loaded `songs`' shows name (by the names of `layers`, which they were
/// parsed against), each with the shows that use it. Empty to go ahead.
pub fn layer_losses(
    layers: &LayerSet,
    songs: &Songs,
    before: &config::Player,
    after: &config::Player,
) -> Vec<LayerLoss> {
    let removed = removed_layers(before, after);
    if removed.is_empty() {
        return Vec::new();
    }
    shows_using_layers(layers, songs, &removed)
}

/// The loaded shows that name any of `names` as a layer, an effect's
/// `layer:` or a layer command's, by the names of `layers`.
fn shows_using_layers(
    layers: &LayerSet,
    songs: &Songs,
    names: &BTreeSet<String>,
) -> Vec<LayerLoss> {
    let mut uses: std::collections::BTreeMap<String, BTreeSet<String>> = Default::default();
    for song in songs.sorted_list() {
        for dsl in song.dsl_lighting_shows() {
            let file = crate::util::filename_display(dsl.file_path()).to_string();
            for (show_name, show) in dsl.shows().iter() {
                let named = show.cues.iter().flat_map(|cue| {
                    cue.effects
                        .iter()
                        .filter_map(|e| e.layer)
                        .chain(cue.layer_commands.iter().filter_map(|c| c.layer))
                });
                for layer in named {
                    if let Some(name) = layers.name(layer).filter(|n| names.contains(*n)) {
                        uses.entry(name.to_string())
                            .or_default()
                            .insert(format!("{} ({file}, show \"{show_name}\")", song.name()));
                    }
                }
            }
        }
    }
    uses.into_iter()
        .map(|(layer, shows)| LayerLoss {
            layer,
            shows: shows.into_iter().collect(),
        })
        .collect()
}

impl Player {
    /// [`layer_losses`] against the player's songs and layers.
    pub fn layer_losses(&self, before: &config::Player, after: &config::Player) -> Vec<LayerLoss> {
        layer_losses(&self.layers(), &self.songs(), before, after)
    }

    /// The check the config store holds each save to ([`layer_losses`]):
    /// installed by [`Player::set_config_store`]. It holds the player's
    /// songs and layers, not the player, which holds the store.
    pub(super) fn layer_check(&self) -> config::store::ChangeCheck {
        let playlists = self.playlists.clone();
        let layers = self.layers.clone();
        Arc::new(move |before, after| {
            let songs = super::navigation::all_songs(&playlists.read());
            let losses = layer_losses(&layers.read(), &songs, before, after);
            if losses.is_empty() {
                Ok(())
            } else {
                Err(config::ConfigError::LayersInUse(layer_loss_message(
                    &losses,
                )))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::effects::LayerSet;
    use crate::player::SongSources;
    use crate::testutil::player::{assets_player_with_devices, no_devices};

    /// A songs directory with one song whose show uses `accents` and
    /// `blinders` (the effect and a `clear`).
    fn songs_dir() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let song = dir.path().join("songs/one");
        std::fs::create_dir_all(&song).unwrap();
        crate::testutil::write_wav(song.join("t.wav"), vec![vec![0_i32; 441]], 44100).unwrap();
        std::fs::write(
            song.join("song.yaml"),
            "name: One\ntracks:\n  - name: t\n    file: t.wav\nlighting:\n  - file: show.light\n",
        )
        .unwrap();
        std::fs::write(
            song.join("show.light"),
            "show \"main\" {\n    @00:00.000\n    all: static color: \"red\", duration: 1s, layer: accents\n    clear(layer: blinders)\n}\n",
        )
        .unwrap();
        dir
    }

    fn player_on(dir: &tempfile::TempDir, layers: &[&str]) -> Player {
        let player = assets_player_with_devices(no_devices()).unwrap();
        player.set_layers(LayerSet::new(layers.iter().map(|l| l.to_string()).collect()).unwrap());
        player
            .reload_songs_from(&SongSources {
                songs: dir.path().join("songs"),
                playlists_dir: None,
                legacy_playlist: None,
            })
            .unwrap();
        player
    }

    /// A config whose one profile, for any host, has `layers`.
    fn config_with(layers: &str) -> config::Player {
        config_of(&format!(
            "songs: s\nprofiles:\n  - dmx:\n      universes: []\n      lighting:\n        layers: {layers}\n"
        ))
    }

    fn config_of(yaml: &str) -> config::Player {
        config::Player::deserialize_from_str(yaml).unwrap()
    }

    #[test]
    fn songs_load_against_the_players_layers() {
        let dir = songs_dir();
        let player = player_on(&dir, &["background", "accents", "blinders"]);
        assert!(player.songs().get("One").is_ok());
        // The same files against the default three do not load.
        let plain = player_on(&dir, &["background", "midground", "foreground"]);
        assert!(plain.songs().get("One").is_err());
        let songs = plain.songs();
        let failure = &songs.failures()[0];
        assert!(
            failure.error().contains("unknown layer 'accents'"),
            "{}",
            failure.error()
        );
    }

    #[test]
    fn removing_or_renaming_a_layer_a_show_uses_is_a_loss_listing_the_shows() {
        let dir = songs_dir();
        let player = player_on(&dir, &["background", "accents", "blinders"]);
        let old = config_with("[background, accents, blinders]");

        // Removed.
        let losses = player.layer_losses(&old, &config_with("[background, blinders]"));
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].layer, "accents");
        assert_eq!(losses[0].shows, ["One (show.light, show \"main\")"]);
        let message = layer_loss_message(&losses);
        assert!(message.contains("'accents'"), "{message}");
        assert!(message.contains("show.light"), "{message}");

        // Renamed: the old name is lost, a layer command counts as a use.
        let losses = player.layer_losses(&old, &config_with("[background, accents, glare]"));
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].layer, "blinders");

        // Reordered, added to, or a layer nobody uses removed: nothing lost.
        for ok in [
            "[blinders, accents, background]",
            "[background, accents, blinders, extra]",
        ] {
            assert!(
                player.layer_losses(&old, &config_with(ok)).is_empty(),
                "{ok}"
            );
        }
        let with_spare = config_with("[background, spare, accents, blinders]");
        assert!(
            player
                .layer_losses(&with_spare, &config_with("[background, accents, blinders]"))
                .is_empty()
        );
    }

    /// Taking out a profile that gave this host its layers, so another one
    /// with fewer runs here, loses what the shows use: the remove_profile
    /// the per-surface checks skipped (#844).
    #[test]
    fn removing_the_profile_that_gave_this_host_its_layers_is_a_loss() {
        let dir = songs_dir();
        let player = player_on(&dir, &["background", "accents", "blinders"]);
        let host = crate::config::resolve_hostname();
        let both = config_of(&format!(
            "songs: s\nprofiles:\n  - hostname: {host}\n    dmx:\n      universes: []\n      \
             lighting:\n        layers: [background, accents, blinders]\n  - dmx:\n      \
             universes: []\n      lighting:\n        layers: [background]\n"
        ));
        let mut fallback = both.clone();
        fallback.profiles_mut().as_mut().unwrap().remove(0);
        let lost: Vec<String> = player
            .layer_losses(&both, &fallback)
            .into_iter()
            .map(|loss| loss.layer)
            .collect();
        assert_eq!(lost, ["accents", "blinders"]);
    }

    /// The store holds every mutation to the check the player installs: a
    /// DMX section update that drops a layer a show uses is refused, as a
    /// profile update is, and the config is left as it was.
    #[tokio::test]
    async fn a_dmx_update_that_drops_a_used_layer_is_refused_by_the_store() {
        let dir = songs_dir();
        let player = player_on(&dir, &["background", "accents", "blinders"]);
        let yaml = "songs: s\nprofiles:\n  - dmx:\n      universes: []\n      lighting:\n        \
                    layers: [background, accents, blinders]\n";
        let project = tempfile::tempdir().unwrap();
        let path = project.path().join("mtrack.yaml");
        std::fs::write(&path, yaml).unwrap();
        let store = std::sync::Arc::new(config::ConfigStore::new(config_of(yaml), path.clone()));
        player.set_config_store(store.clone());

        let checksum = store.read().await.unwrap().checksum;
        let dmx: config::Dmx = serde_json::from_value(serde_json::json!({
            "universes": [], "lighting": {"layers": ["background", "blinders"]}
        }))
        .unwrap();
        let refused = store.update_dmx(Some(dmx), &checksum).await.unwrap_err();
        assert!(
            matches!(refused, config::ConfigError::LayersInUse(ref m) if m.contains("'accents'")),
            "{refused}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), yaml);

        // Taking the profile out, which leaves this host the defaults, is
        // refused the same way.
        let refused = store.remove_profile(0, &checksum).await.unwrap_err();
        assert!(
            matches!(refused, config::ConfigError::LayersInUse(_)),
            "{refused}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), yaml);
    }
}
