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

use std::collections::HashSet;
use std::error::Error;
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;

use tracing::info;

use crate::audio::format::SampleFormat;
use crate::calibrate;
use crate::config;
use crate::lighting::effects::LayerSet;
use crate::lighting::parser::parse_light_file;
use crate::lighting::validation::validate_groups;
use crate::playlist::Playlist;
use crate::songs;
use crate::verify;

/// Default thread priority on the [0; 100) scale when MTRACK_THREAD_PRIORITY is unset.
/// On Linux (normal scheduling) this is roughly in the nice -8 to -10 range—higher than default 0 but below max.
const DEFAULT_THREAD_PRIORITY: u8 = 70;

/// Resolves the thread priority from an optional environment variable value.
/// Returns a value in [0, 100) or the default (70) if the input is None, unparseable, or out of range.
fn resolve_thread_priority(env_value: Option<&str>) -> u8 {
    env_value
        .and_then(|v| {
            let n = v.parse::<u8>().ok()?;
            (n < 100).then_some(n)
        })
        .unwrap_or(DEFAULT_THREAD_PRIORITY)
}

/// Sets the current thread's priority for better audio scheduling (cross-platform).
/// Uses the [0; 100) scale: higher value = higher priority.
/// Default is 70 when MTRACK_THREAD_PRIORITY is unset; set to 0-99 to override.
/// Fails silently if lacking permission. Use high values with care; they can starve other threads.
fn apply_thread_priority() {
    use thread_priority::{ThreadPriority, ThreadPriorityValue, set_current_thread_priority};

    let value = resolve_thread_priority(std::env::var("MTRACK_THREAD_PRIORITY").ok().as_deref());
    let priority = ThreadPriorityValue::try_from(value).unwrap();

    match set_current_thread_priority(ThreadPriority::Crossplatform(priority)) {
        Ok(()) => info!("Set thread priority for audio"),
        Err(e) => tracing::warn!(
            error = %e,
            "Could not set thread priority (e.g. run as root or with CAP_SYS_NICE on Linux)"
        ),
    }
}

/// The lighting layers the project at `config` (a directory or its
/// mtrack.yaml) gives this host, else the defaults when none is named. A
/// config named and unreadable is an error: reading on with the defaults
/// would refuse a show for naming a layer the player has.
fn cli_layers(config: Option<&str>) -> Result<LayerSet, Box<dyn Error>> {
    let Some(config) = config else {
        return Ok(LayerSet::default());
    };
    let config_path = super::migrate::resolve_config_path(config);
    let player_config = config::Player::deserialize(&config_path)
        .map_err(|e| format!("cannot read {}: {e}", config_path.display()))?;
    Ok(player_config.layer_set())
}

/// `result`, an error that names an unknown layer saying the layers read
/// were the defaults when no config was given: the project's may have it.
fn with_layers_hint<T>(
    result: Result<T, Box<dyn Error>>,
    config: Option<&str>,
) -> Result<T, Box<dyn Error>> {
    result.map_err(|e| {
        if config.is_none() && e.to_string().contains("unknown layer") {
            format!(
                "{e}\n(read against the default layers: pass --config with the project \
                 directory to use the layers its profile configures)"
            )
            .into()
        } else {
            e
        }
    })
}

pub fn songs(path: &str, init: bool, config: Option<&str>) -> Result<(), Box<dyn Error>> {
    let layers = cli_layers(config)?;
    if init {
        info!("Initializing songs");
        with_layers_hint(songs::initialize_songs(Path::new(path), &layers), config)?;
    } else {
        info!("Not initializing songs");
    }

    let songs = songs::get_all_songs_with_defaults(Path::new(path), false, &layers)?;

    if songs.is_empty() {
        println!("No songs found in {}.", path);
        return Ok(());
    }

    let mut all_tracks: HashSet<String> = HashSet::new();
    println!("Songs (count: {}):", songs.len());
    for song in songs.sorted_list() {
        for track in song.tracks().iter() {
            all_tracks.insert(track.name().to_string());
        }

        println!("- {}", song);
    }

    // Sort the tracks so that the output is consistent.
    let mut tracks: Vec<String> = all_tracks.into_iter().collect();
    tracks.sort();

    println!("\nTracks (count: {}):", tracks.len());
    for track in tracks.iter() {
        println!("- {}", track)
    }

    Ok(())
}

/// Prints where the one-brightness-model lighting fix changes a project's
/// shows (`crate::lighting::brightness_changes`), by song. Exits 0 with or
/// without findings; fails only when the project cannot be read.
pub fn brightness_changes(project: &str, hostname: Option<String>) -> Result<(), Box<dyn Error>> {
    let (report, _) = brightness_changes_report(project, hostname)?;
    print!("{report}");
    Ok(())
}

/// Renders the light show of the project's song named `song` on this host's
/// venue to the file `out` (`crate::lighting::render`), and says what it
/// wrote.
pub fn render_light_show(
    project: &str,
    hostname: Option<String>,
    song: &str,
    out: &str,
    frames_per_second: u32,
) -> Result<(), Box<dyn Error>> {
    use crate::lighting::system::LightingSystem;

    let config_path = super::migrate::resolve_config_path(project);
    let player_config = config::Player::deserialize(&config_path)
        .map_err(|e| format!("cannot read {}: {e}", config_path.display()))?;
    let host = hostname.unwrap_or_else(config::resolve_hostname);
    let lighting = player_config
        .profiles(&host)
        .first()
        .and_then(|profile| profile.dmx())
        .and_then(|dmx| dmx.lighting())
        .ok_or_else(|| format!("no lighting configuration for host \"{host}\""))?;
    let mut system = LightingSystem::new();
    system
        .load(lighting, &crate::util::project_dir_of(&config_path))
        .map_err(|e| format!("cannot load the lighting configuration: {e}"))?;

    let layers = crate::config::lighting::layer_set(Some(lighting));
    let songs =
        songs::get_all_songs_with_defaults(&player_config.songs(&config_path), false, &layers)?;
    let song = songs.get(song).map_err(|e| e.to_string())?;

    let workers = std::thread::available_parallelism().map_or(1, |n| n.get());
    let started = std::time::Instant::now();
    // Written beside `out` and moved onto it once whole, so a show that is
    // not rendered leaves whatever was at `out` as it was.
    let partial = format!("{out}.partial");
    let written = (|| -> Result<crate::lighting::render::Header, Box<dyn Error>> {
        let mut file = std::io::BufWriter::new(
            std::fs::File::create(&partial).map_err(|e| format!("cannot write {partial}: {e}"))?,
        );
        let header = crate::lighting::render::render_song(
            &mut system,
            &song,
            frames_per_second,
            workers,
            &mut file,
        )
        .map_err(|e| format!("{}: {e}", song.name()))?;
        std::io::Write::flush(&mut file).map_err(|e| format!("cannot write {partial}: {e}"))?;
        std::fs::rename(&partial, out).map_err(|e| format!("cannot write {out}: {e}"))?;
        Ok(header)
    })();
    let header = match written {
        Ok(header) => header,
        Err(e) => {
            let _ = std::fs::remove_file(&partial);
            return Err(e);
        }
    };
    println!(
        "{}: {} frames of {} universe{} at {} a second, in {:.1} s, to {out}",
        song.name(),
        header.frames,
        header.universes.len(),
        if header.universes.len() == 1 { "" } else { "s" },
        header.frames_per_second,
        started.elapsed().as_secs_f64(),
    );
    Ok(())
}

/// [`brightness_changes`]' output and the number of findings in it.
fn brightness_changes_report(
    project: &str,
    hostname: Option<String>,
) -> Result<(String, usize), Box<dyn Error>> {
    use crate::lighting::system::LightingSystem;
    use std::fmt::Write;

    let config_path = super::migrate::resolve_config_path(project);
    let player_config = config::Player::deserialize(&config_path)
        .map_err(|e| format!("cannot read {}: {e}", config_path.display()))?;
    let host = hostname.unwrap_or_else(config::resolve_hostname);

    let mut out = String::new();
    let mut system = LightingSystem::new();
    let lighting = player_config
        .profiles(&host)
        .first()
        .and_then(|profile| profile.dmx())
        .and_then(|dmx| dmx.lighting());
    match lighting {
        Some(lighting) => system
            .load(lighting, &crate::util::project_dir_of(&config_path))
            .map_err(|e| format!("cannot load the lighting configuration: {e}"))?,
        None => writeln!(
            out,
            "No lighting configuration for host \"{host}\": fixtures are unknown, so nothing \
             can be checked."
        )?,
    }

    let layers = crate::config::lighting::layer_set(lighting);
    let songs =
        songs::get_all_songs_with_defaults(&player_config.songs(&config_path), false, &layers)?;
    let findings =
        crate::lighting::brightness_changes::project_findings(&mut system, &songs, &layers);
    let total: usize = findings.iter().map(|(_, f)| f.len()).sum();
    for (song, warnings) in &findings {
        writeln!(out, "{song}:")?;
        for warning in warnings {
            writeln!(out, "  [{}] {}", warning.kind, warning.message)?;
        }
    }
    if total == 0 {
        writeln!(out, "No brightness changes found.")?;
    } else {
        writeln!(
            out,
            "\n{total} brightness change{} in {} song{}.",
            if total == 1 { "" } else { "s" },
            findings.len(),
            if findings.len() == 1 { "" } else { "s" },
        )?;
    }
    Ok((out, total))
}

pub fn playlist(
    repository_path: &str,
    playlist_path: &str,
    config: Option<&str>,
) -> Result<(), Box<dyn Error>> {
    let layers = cli_layers(config)?;
    let songs = songs::get_all_songs_with_defaults(Path::new(repository_path), false, &layers)?;
    let playlist = Playlist::new(
        "playlist",
        &config::Playlist::deserialize(Path::new(playlist_path))?,
        songs,
    )?;

    println!("{}", playlist);
    Ok(())
}

/// Turns a failed startup write into an error that names its likely cause.
///
/// This is the first write a fresh install makes, so it is where a service that
/// cannot reach its own library gives up — and on its own it reports only
/// `Read-only file system (os error 30)` for a directory the operator owns.
fn annotate_write(target: crate::util::WriteTarget<'_>, error: std::io::Error) -> Box<dyn Error> {
    // The path goes in whether or not there is a hint to add: the bare
    // `io::Error` would reach the operator as `Error: Read-only file system
    // (os error 30)` in a restart loop, naming no file at all.
    crate::util::write_failure_message(target, &error).into()
}

pub async fn start(
    path: &str,
    playlist_path: Option<String>,
    web_config: crate::webui::server::WebConfig,
    tui_mode: bool,
) -> Result<(), Box<dyn Error>> {
    apply_thread_priority();

    // Resolve path: if it's a file or has a YAML extension, use it directly (legacy).
    // Otherwise treat it as a project directory and look for mtrack.yaml inside.
    let player_path = &super::migrate::resolve_config_path(path);

    // A take that was cut short left the project part-way between two
    // versions: it is finished before the project is read.
    // One that cannot be finished does not stop the player: it starts on the
    // files that are there, and says so, rather than not at all.
    match crate::deliver::ready(player_path) {
        Ok(true) => info!("Finished a take that was cut short"),
        Ok(false) => {}
        Err(e) => tracing::error!(
            "{e}. Starting on the project as it is, which may be part of two versions"
        ),
    }
    // Held for as long as the player runs, so the delivery commands ask it
    // rather than move files under it.
    let _player_mark = match crate::deliver::state::StateDir::of_config(player_path).mark_player() {
        Ok(Some(mark)) => Some(mark),
        Ok(None) => {
            tracing::warn!("Another player is running on this project");
            None
        }
        Err(e) => {
            tracing::warn!("This player could not mark the project as having a player: {e}");
            None
        }
    };

    let player_config = match config::Player::deserialize(player_path) {
        Ok(cfg) => cfg,
        Err(e) => {
            if player_path.exists() {
                return Err(e.into());
            }
            info!(
                "Config file not found at {:?}, creating with defaults",
                player_path
            );
            let mut default_config = config::Player::default();
            // For zero-config startup, default to "." (project root) so songs
            // anywhere in the directory tree are discoverable — including via
            // bulk import after startup.
            default_config.set_songs(".");
            // `project_dir_of` rather than `parent()`: the latter answers
            // `Some("")` for a bare filename, harmless here only because std
            // short-circuits an empty path.
            let config_dir = crate::util::project_dir_of(player_path);
            if !config_dir.exists() {
                crate::util::create_dir_all(&config_dir).map_err(|e| {
                    annotate_write(crate::util::WriteTarget::Directory(&config_dir), e)
                })?;
            }
            let yaml = mtrack_core::edit::config::new_file(&default_config)?;
            crate::util::write_file(player_path, yaml.as_bytes())
                .map_err(|e| annotate_write(crate::util::WriteTarget::File(player_path), e))?;
            default_config
        }
    };

    let config_store = Arc::new(config::ConfigStore::new(
        player_config.clone(),
        player_path.to_path_buf(),
    ));

    // Ensure songs directory exists, if it is ours to create. A `songs:` that
    // points outside the project is the operator's to set up: creating it here
    // turns a typo into an empty directory and a puzzling "no songs found", and
    // asks the service to write outside the paths the generated systemd unit
    // fences it into.
    let configured_songs = player_config.songs(player_path);
    let project_dir = crate::util::project_dir_of(player_path);
    let creating = !configured_songs.is_dir();
    // The resolved directory, not the spelling it was configured as. Creation
    // follows the resolved path, and `songs/../real` is not equivalent to it:
    // POSIX cannot resolve that spelling unless `songs` exists, so reading the
    // configured path back would fail with a bare "No such file or directory".
    let songs_path =
        crate::util::create_dir_within(&configured_songs, &project_dir).map_err(|e| match e {
            // The resolved path, which is what create_dir_all ran on. Naming
            // the configured spelling would advise adding a path to
            // ReadWritePaths= that was never touched.
            crate::util::CreateWithinError::Io { path, source } => {
                annotate_write(crate::util::WriteTarget::Directory(&path), source)
            }
            refused => Box::<dyn Error>::from(refused.to_string()),
        })?;
    // Logged after the fact: announcing the creation first would put a
    // refusal immediately behind "Creating songs directory at ...".
    if creating {
        info!("Created songs directory at {}", songs_path.display());
    }

    let default_metronome = player_config.metronome().is_some_and(|m| m.enabled);
    let layers = player_config.layer_set();
    let songs = songs::get_all_songs_with_defaults(&songs_path, default_metronome, &layers)?;

    // Where songs and playlists are read from, by the one resolver the
    // player uses again as the config changes: the playlists directory from
    // the config, defaulting to {config_dir}/playlists/, and the legacy
    // playlist the command line names over the config's.
    let cli_playlist = playlist_path.as_ref().map(std::path::PathBuf::from);
    let song_sources =
        crate::player::SongSources::resolve(&player_config, player_path, cli_playlist.as_deref());

    let playlists = crate::player::load_playlists(
        song_sources.playlists_dir.as_deref(),
        song_sources.legacy_playlist.as_deref(),
        songs.clone(),
    )?;

    let active_playlist = player_config.active_playlist().to_string();

    // `.parent()` answers `Some("")` for a bare config filename, which is
    // harmless for plain joins but fails the first consumer that
    // canonicalizes it (GDTF-referential fixture expansion). Normalize to a
    // real directory the same way the bootstrap path above does.
    let project_dir = crate::util::project_dir_of(player_path);
    let player = crate::player::Player::new(
        playlists,
        active_playlist,
        &player_config,
        Some(project_dir.as_path()),
    )?;
    player.set_cli_playlist(cli_playlist);
    player.set_config_store(config_store);
    player.set_default_metronome(default_metronome);

    // Create the state watch channel upfront. The sampler will be started
    // by init_hardware_async when the DMX engine becomes available.
    let (state_tx, state_rx) =
        tokio::sync::watch::channel(std::sync::Arc::new(crate::state::StateSnapshot::default()));
    player.set_state_tx(state_tx);

    // The player's own watch hub feeds the gRPC `Watch` stream (native
    // and gRPC-Web) and the DMX file watcher. Its
    // pollers run for as long as the player does, whether or not the web
    // server starts or a gRPC controller is configured.
    let _hub_tasks = player.watch_hub().start(player.clone());

    // A project paired with the mtrack hub follows it: what the hub sends
    // arrives, and the version the rig is to be on is taken once nothing
    // plays.
    #[cfg(feature = "hub")]
    let _following = crate::hub::follow::start(player.clone(), player_path.to_path_buf());

    // Told to the gRPC controller's mDNS advert before the web server starts
    // (controllers may start any time now), and taken back if it does not.
    // Not for a web UI on loopback, which nothing else could reach.
    let web_on_network = web_config
        .address
        .parse::<std::net::IpAddr>()
        .map_or(true, |ip| !ip.is_loopback());
    if web_on_network {
        player.set_web_port(Some(web_config.port));
    }

    // Start the unified web server (dashboard + gRPC-Web + file routes)
    let _webui_handle = {
        let webui_state =
            crate::webui::server::WebUiState::new(crate::webui::server::WebUiStateParams {
                player: player.clone(),
                config_path: player_path.to_path_buf(),
            });

        crate::webui::server::start_or_unlock(webui_state, &web_config).await
    };

    if _webui_handle.is_none() {
        player.set_web_port(None);
    }

    if tui_mode {
        crate::tui::run(player.clone(), state_rx).await?;
    } else {
        // Keep the process alive for the web UI and controllers.
        // Controllers run as background tasks; Ctrl+C terminates the process.
        info!("mtrack is running. Press Ctrl+C to stop.");
        std::future::pending::<()>().await;
    }

    player.shutdown_controllers();

    Ok(())
}

pub fn calibrate_triggers(
    device: &str,
    sample_rate: Option<u32>,
    duration: f32,
    sample_format: Option<String>,
    bits_per_sample: Option<u16>,
) -> Result<(), Box<dyn Error>> {
    if duration <= 0.0 || !duration.is_finite() {
        return Err("--duration must be a positive finite number".into());
    }

    let fmt = sample_format
        .as_deref()
        .map(SampleFormat::from_str)
        .transpose()?;

    calibrate::run(calibrate::CalibrationConfig {
        device_name: device.to_string(),
        sample_rate,
        noise_floor_duration_secs: duration,
        sample_format: fmt,
        bits_per_sample,
    })
}

pub fn verify_light_show(show_path: &str, config_path: Option<&str>) -> Result<(), Box<dyn Error>> {
    let path = Path::new(show_path);

    if !path.exists() {
        return Err(format!("Light show file not found: {}", show_path).into());
    }

    let content = crate::util::read_to_string(path)?;
    // The layers this host's profile configures, when a config is given
    // (the shows are checked against them), else the defaults.
    let layers = config_path
        .map(Path::new)
        .filter(|p| p.exists())
        .and_then(|p| config::Player::deserialize(p).ok())
        .map(|c| c.layer_set())
        .unwrap_or_default();
    // A show its song plays is read as the player reads it, with the song's
    // tempo (its `tempo:`, else its click's beats), which a show timed in
    // bars with no tempo of its own counts by. A show no song beside it
    // names has only its own.
    let tempo = match crate::songs::song_of_show(path, &layers) {
        None => None,
        Some((name, Ok(song))) => {
            println!("   Read as the song \"{name}\" plays it");
            song.lighting_tempo_map()
        }
        Some((name, Err(e))) => {
            eprintln!("❌ The song \"{name}\", which plays this show, does not load:");
            eprintln!("{e}");
            return Err(format!("the song \"{name}\" does not load").into());
        }
    };
    let shows = match parse_light_file(&layers, &content, Some(path), tempo.as_ref()) {
        Ok(shows) => shows,
        Err(e) => {
            eprintln!("❌ Syntax error in light show:");
            eprintln!("{}", e);
            return Err(e);
        }
    };

    if shows.is_empty() {
        eprintln!("⚠️  Warning: No shows found in file");
        return Ok(());
    }

    println!("✅ Light show syntax is valid");
    println!("   Found {} show(s):", shows.len());
    for (name, show) in &shows {
        println!("   - \"{}\" ({} cues)", name, show.cues.len());
    }

    let (lighting_config, valid_groups_count) = if let Some(config_path) = config_path {
        let config_file = Path::new(config_path);
        if !config_file.exists() {
            eprintln!("⚠️  Warning: Config file not found: {}", config_path);
            (None, 0)
        } else {
            match config::Player::deserialize(config_file) {
                Ok(player_config) => {
                    // This host's profile, as the player reads it.
                    if let Some(lighting) = player_config.host_lighting() {
                        let groups_count = lighting.groups().len();
                        (Some(lighting.clone()), groups_count)
                    } else {
                        eprintln!(
                            "⚠️  Warning: No lighting configuration found in this host's profile"
                        );
                        (None, 0)
                    }
                }
                Err(e) => {
                    eprintln!("⚠️  Warning: Failed to parse config file: {}", e);
                    (None, 0)
                }
            }
        }
    } else {
        (None, 0)
    };

    let validation_result = validate_groups(&shows, lighting_config.as_ref());

    if validation_result.groups.is_empty() {
        println!("⚠️  Warning: No fixture groups found in show");
    } else {
        println!("\n   Groups used in show:");
        let mut sorted_groups: Vec<String> = validation_result.groups.iter().cloned().collect();
        sorted_groups.sort();
        for group in &sorted_groups {
            println!("   - {}", group);
        }
    }

    if lighting_config.is_some() {
        if !validation_result.is_valid() {
            eprintln!("\n❌ Invalid groups/fixtures referenced in show:");
            for group in &validation_result.invalid_groups {
                eprintln!("   - {} (not found in config)", group);
            }
            return Err(format!(
                "Show references {} invalid group(s)",
                validation_result.invalid_groups.len()
            )
            .into());
        } else {
            println!("\n✅ All groups are valid in config");
            println!(
                "   Validated against {} group(s) in config",
                valid_groups_count
            );
        }
    }

    Ok(())
}

/// Opens the configured audio device, confirms its callback runs, and closes it.
///
/// The pre-show check. `mtrack devices` says a device exists and
/// `can_open_device` says its name resolves; neither says the format will be
/// accepted or that the callback will ever fire. This opens the device the
/// active profile actually names, the way playback would, and reports what
/// happened.
///
/// Silent by construction: no sources are added, so the device is handed zeroes.
/// Safe to run with the PA hot.
pub fn test_audio(config: &str, hostname: Option<String>) -> Result<(), Box<dyn Error>> {
    let config_path = Path::new(config);
    let player_config = config::Player::deserialize(config_path)?;

    let host = hostname.unwrap_or_else(config::resolve_hostname);
    let profile = player_config
        .profiles(&host)
        .first()
        .copied()
        .cloned()
        .ok_or_else(|| format!("no hardware profile matches hostname '{host}'"))?;

    let audio = profile
        .audio_config()
        .map(|ac| ac.audio().clone())
        .ok_or_else(|| format!("profile for '{host}' configures no audio device"))?;

    println!("Testing audio device \"{}\"...", audio.device());
    let outcome = crate::audio::probe_device(audio);

    match &outcome {
        crate::audio::ProbeOutcome::Streaming { callbacks } => {
            println!("✅ Audio device is streaming ({callbacks} callbacks served).");
            println!("   The device accepted the format and the output callback is running.");
            println!("   Note this cannot prove sound reached the room — a device can accept");
            println!("   every buffer and produce nothing. It rules mtrack out, not the rig.");
            Ok(())
        }
        crate::audio::ProbeOutcome::OpenedCannotReport => {
            println!("✅ Audio device opened.");
            println!("   This device cannot report callback liveness, so streaming was not");
            println!("   confirmed.");
            Ok(())
        }
        crate::audio::ProbeOutcome::OpenedButSilent => {
            eprintln!("❌ Audio device opened, but the output callback never ran.");
            eprintln!("   The device accepted the configuration and then produced nothing.");
            eprintln!("   This is the failure that looks healthy from every other angle.");
            Err("audio device opened but did not stream".into())
        }
        crate::audio::ProbeOutcome::CouldNotOpen(why) => {
            eprintln!("❌ Audio device could not be opened.");
            eprintln!("   {why}");
            Err("audio device could not be opened".into())
        }
    }
}

pub fn verify(
    config: &str,
    check: Option<Vec<verify::Check>>,
    hostname: Option<String>,
) -> Result<(), Box<dyn Error>> {
    let config_path = Path::new(config);
    let player_config = config::Player::deserialize(config_path)?;
    let songs_path = crate::util::resolved_dir(&player_config.songs(config_path));
    let songs = songs::get_all_songs_with_defaults(&songs_path, false, &player_config.layer_set())?;

    if songs.is_empty() && songs.failures().is_empty() {
        // Not the end: an ambient-only rig has no songs, and its ambient
        // light is still checked.
        println!("No songs found in {}.", songs_path.display());
    }

    let run_all = check.is_none();
    let checks: Vec<verify::Check> = check.unwrap_or_default();

    let mut report = verify::VerificationReport::default();

    if run_all || checks.contains(&verify::Check::Loads) {
        report.merge(verify::check_loads(&songs));
    }

    // Track mapping checks.
    if run_all || checks.contains(&verify::Check::TrackMappings) {
        let all_profiles = player_config.all_profiles();

        if all_profiles.len() > 1 {
            // Profile mode: verify each profile's track mappings.
            let profiles_to_check: Vec<&config::Profile> = match &hostname {
                Some(h) => {
                    let filtered = player_config.profiles(h);
                    if filtered.is_empty() {
                        eprintln!("Warning: no profiles match hostname '{}'", h);
                    }
                    filtered
                }
                None => all_profiles.iter().collect(),
            };

            for (i, profile) in profiles_to_check.iter().enumerate() {
                let audio_config = match profile.audio_config() {
                    Some(ac) => ac,
                    None => {
                        println!("Skipping profile {} (no audio configured)", i);
                        continue;
                    }
                };
                let label = match profile.hostname() {
                    Some(h) => format!(
                        "profile {} (hostname: {}, device: {})",
                        i,
                        h,
                        audio_config.audio().device()
                    ),
                    None => format!(
                        "profile {} (any host, device: {})",
                        i,
                        audio_config.audio().device()
                    ),
                };
                println!("Checking track mappings for {}...", label);
                let track_report =
                    verify::check_all_track_mappings(&songs, &audio_config.track_mappings_hash());
                report.merge(track_report);
            }
        } else {
            // Single profile (legacy or single profile).
            let track_report =
                verify::check_all_track_mappings(&songs, &player_config.track_mappings());
            report.merge(track_report);
        }
    }

    if run_all || checks.contains(&verify::Check::Ambient) {
        report.merge(verify_ambient(
            config_path,
            &player_config,
            hostname.as_deref(),
        ));
    }

    verify::print_report(&report, &songs);

    if report.has_errors() {
        std::process::exit(1);
    }

    Ok(())
}

/// The ambient light every profile (those of `hostname`, when given) could
/// play, checked against its own lighting config, with every playlist the
/// player reads.
fn verify_ambient(
    config_path: &Path,
    player_config: &config::Player,
    hostname: Option<&str>,
) -> verify::VerificationReport {
    let sources = crate::player::SongSources::resolve(player_config, config_path, None);
    let playlists = ambient_playlists(&sources);
    let base = crate::util::project_dir_of(config_path);
    let all_profiles = player_config.all_profiles();
    let profiles: Vec<&config::Profile> = match hostname {
        Some(h) => player_config.profiles(h),
        None => all_profiles.iter().collect(),
    };
    let mut report = verify::VerificationReport::default();
    for (i, profile) in profiles.iter().enumerate() {
        let label = match (profile.hostname(), all_profiles.len()) {
            (_, 0 | 1) => "the profile".to_string(),
            (Some(h), _) => format!("profile {i} (hostname: {h})"),
            (None, _) => format!("profile {i} (any host)"),
        };
        let lighting = profile.dmx().and_then(|dmx| dmx.lighting());
        report.merge(verify::check_ambient(&base, lighting, &label, &playlists));
    }
    report
}

/// What the playlist files the player reads say of ambient light. A file
/// that does not read is left out: the player skips it as well.
fn ambient_playlists(sources: &crate::player::SongSources) -> Vec<verify::AmbientPlaylist> {
    let files = crate::playlist::files_of(
        sources.playlists_dir.as_deref(),
        sources.legacy_playlist.as_deref(),
    )
    .unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    files
        .into_iter()
        .filter_map(|file| {
            let legacy = sources.legacy_playlist.as_deref() == Some(file.path.as_path());
            if legacy && !crate::playlist::legacy_wanted(seen.contains(&file.name)) {
                return None;
            }
            let playlist = config::Playlist::deserialize(&file.path).ok()?;
            seen.insert(file.name.clone());
            Some(verify::AmbientPlaylist {
                name: file.name,
                ambient: playlist.ambient().cloned(),
                entries: playlist
                    .songs()
                    .into_iter()
                    .zip(playlist.entry_ambient())
                    .collect(),
            })
        })
        .collect()
}

/// Parses an "x,y,z" origin in millimeters.
pub(crate) fn parse_origin_mm(text: &str) -> Result<[f64; 3], Box<dyn Error>> {
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    if parts.len() != 3 {
        return Err(format!("origin \"{text}\" must be three comma-separated numbers (mm)").into());
    }
    let mut origin = [0.0; 3];
    for (slot, part) in origin.iter_mut().zip(parts) {
        *slot = part
            .parse::<f64>()
            .map_err(|e| format!("origin component \"{part}\": {e}"))?;
        if !slot.is_finite() {
            return Err(format!("origin component \"{part}\" is not finite").into());
        }
    }
    Ok(origin)
}

/// The project a lighting command works in, `project` naming its directory
/// or its config file ([`super::migrate::resolve_config_path`]), and its
/// lighting directories relative to it: those given, else the ones its
/// config gives this host's profile (`Player::lighting_dirs`, as the engine,
/// the web UI and MCP read them), else the defaults when it has no config.
/// The library is the project's `lighting/library`.
pub(super) fn project_lighting(
    project: &str,
    fixture_types_dir: Option<String>,
    venues_dir: Option<String>,
) -> Result<(std::path::PathBuf, crate::config::lighting::ProjectDirs), Box<dyn Error>> {
    let config_path = super::migrate::resolve_config_path(project);
    let dirs = config::Player::lighting_dirs_at(&config_path)
        .map_err(|e| format!("cannot read {}: {e}", config_path.display()))?;
    let dirs = crate::config::lighting::ProjectDirs {
        fixture_types: fixture_types_dir.unwrap_or(dirs.fixture_types),
        venues: venues_dir.unwrap_or(dirs.venues),
    };
    Ok((crate::util::project_dir_of(&config_path), dirs))
}

pub fn import_mvr(
    mvr_path: &str,
    write: bool,
    name: Option<String>,
    origin: Option<&str>,
    project: &str,
    fixture_types_dir: Option<String>,
    venues_dir: Option<String>,
) -> Result<(), Box<dyn Error>> {
    use crate::lighting::import::{MvrImportOptions, MvrPlan, inspect_mvr};

    let (project, dirs) = project_lighting(project, fixture_types_dir, venues_dir)?;
    let options = MvrImportOptions {
        name,
        origin_mm: origin.map(parse_origin_mm).transpose()?,
        fixture_types_dir: dirs.fixture_types,
        venues_dir: dirs.venues,
        keep: Default::default(),
    };

    fn print_plan(plan: &MvrPlan) {
        println!(
            "Venue \"{}\" → {}{}",
            plan.venue_name,
            plan.venue_file,
            if plan.merge {
                " (merging into the existing venue)"
            } else {
                ""
            }
        );
        println!("  archive: {}", plan.archive);
        println!(
            "  origin: {} (MVR space, meters)",
            crate::lighting::types::fmt_vec3(&plan.origin)
        );
        println!("  fixture types:");
        for ft in &plan.fixture_types {
            let modes: Vec<String> = ft.modes.iter().map(|m| format!("\"{m}\"")).collect();
            println!(
                "    {:40} {} in {}{}",
                format!("\"{}\"", ft.name),
                ft.archive,
                modes.join(", "),
                if ft.existing {
                    " (already in the library)"
                } else {
                    ""
                }
            );
        }
        println!("  fixtures:");
        for fixture in &plan.fixtures {
            let patch = fixture
                .patch
                .map(|(u, a)| format!("{u}:{a}"))
                .unwrap_or_else(|| "unpatched".to_string());
            let position = fixture
                .position
                .map(|p| crate::lighting::types::fmt_vec3(&p))
                .unwrap_or_else(|| "no position".to_string());
            match &fixture.todo {
                Some(reason) => println!(
                    "    TODO {:24} @ {patch:8} {position}: {reason}",
                    format!("\"{}\"", fixture.name)
                ),
                None => println!(
                    "    {:29} @ {patch:8} {position} {}{}{}",
                    format!("\"{}\"", fixture.name),
                    fixture.fixture_type.as_deref().unwrap_or_default(),
                    fixture
                        .mode
                        .as_deref()
                        .map(|m| format!(" mode \"{m}\""))
                        .unwrap_or_default(),
                    fixture
                        .change
                        .as_deref()
                        .map(|c| format!("  [{c}]"))
                        .unwrap_or_default()
                ),
            }
            for edit in &fixture.overwrites {
                println!(
                    "        OVERWRITES your {}: {} → {} (hand-edited; the MVR's value wins)",
                    edit.field, edit.mine, edit.mvr
                );
            }
        }
        for removed in &plan.removed_fixtures {
            println!(
                "    REMOVED \"{}\" (the venue removed it; tags were {:?})",
                removed.name, removed.tags
            );
        }
        for kept in &plan.kept_fixtures {
            println!("    KEPT \"{kept}\" (not in the MVR; yours)");
        }
        if plan.scenery_objects > 0 {
            println!(
                "  scenery: {} object(s){}",
                plan.scenery_objects,
                if plan.scenery_meshes_undrawn > 0 {
                    format!(
                        ", {} mesh(es) in formats the 3D view does not draw",
                        plan.scenery_meshes_undrawn
                    )
                } else {
                    String::new()
                }
            );
        }
        if !plan.focus_points.is_empty()
            || !plan.kept_focus_points.is_empty()
            || !plan.removed_focus_points.is_empty()
        {
            println!("  focus points:");
            for focus in &plan.focus_points {
                println!(
                    "    {:29} {}{}",
                    format!("\"{}\"", focus.name),
                    crate::lighting::types::fmt_vec3(&focus.point),
                    focus
                        .change
                        .as_deref()
                        .map(|c| format!("  [{c}]"))
                        .unwrap_or_default()
                );
                for edit in &focus.overwrites {
                    println!(
                        "        OVERWRITES your {}: {} → {} (hand-edited; the MVR's value wins)",
                        edit.field, edit.mine, edit.mvr
                    );
                }
            }
            for kept in &plan.kept_focus_points {
                println!("    KEPT \"{kept}\"");
            }
            for removed in &plan.removed_focus_points {
                println!("    REMOVED \"{removed}\"");
            }
        }
        if plan.warnings.is_empty() {
            println!("  no warnings");
        } else {
            println!("  {} warning(s):", plan.warnings.len());
            for warning in &plan.warnings {
                println!("    {warning}");
            }
        }
    }

    if !write {
        let plan = inspect_mvr(Path::new(mvr_path), &options, &project)?;
        print_plan(&plan);
        println!("\nNothing written. Re-run with --write to import.");
        return Ok(());
    }

    let report =
        mtrack_core::edit::exchange::import_mvr_file(&project, Path::new(mvr_path), &options)?
            .report;
    print_plan(&report.plan);
    println!("  written:");
    for file in &report.written {
        println!("    {file}");
    }
    for (type_name, warnings) in &report.distillation_warnings {
        if !warnings.is_empty() {
            println!("  \"{type_name}\" distillation warning(s):");
            for warning in warnings {
                println!("    {warning}");
            }
        }
    }
    Ok(())
}

pub fn export_mvr(
    venue: &str,
    output: Option<String>,
    layers_from_tags: bool,
    project: &str,
    fixture_types_dir: Option<String>,
    venues_dir: Option<String>,
) -> Result<(), Box<dyn Error>> {
    use crate::lighting::export::MvrExportOptions;

    let (project, dirs) = project_lighting(project, fixture_types_dir, venues_dir)?;
    let options = MvrExportOptions {
        venue: venue.to_string(),
        output,
        fixture_types_dir: dirs.fixture_types,
        venues_dir: dirs.venues,
        layers_from_tags,
    };
    let report = mtrack_core::edit::exchange::export_mvr(&project, &options, true)?.report;
    println!(
        "Venue \"{}\" → {} ({} fixtures, {} focus points)",
        report.venue, report.output, report.fixtures, report.focus_points
    );
    if !report.embedded_gdtfs.is_empty() {
        println!("  embedded GDTFs:");
        for entry in &report.embedded_gdtfs {
            println!("    {entry}");
        }
    }
    if !report.generated_gdtfs.is_empty() {
        println!("  generated GDTFs (native fixture types, channels only):");
        for (entry, type_name) in &report.generated_gdtfs {
            println!("    {entry}  ← \"{type_name}\"");
        }
    }
    for warning in &report.warnings {
        println!("  warning: {warning}");
    }
    Ok(())
}

/// Imports a GDTF archive: with `list_modes`, lists the archive's modes;
/// otherwise delegates to the shared importer (also behind the MCP tool),
/// which copies the archive into the project library, writes a
/// GDTF-referential `.fixture` definition, and warms the expansion cache
/// through the same code path the player's loader takes.
pub fn import_gdtf(
    gdtf_path: &str,
    name: Option<&str>,
    list_modes: bool,
    project: &str,
    fixture_types_dir: Option<String>,
) -> Result<(), Box<dyn Error>> {
    use crate::lighting::gdtf;

    if list_modes {
        let bytes = std::fs::read(gdtf_path)
            .map_err(|e| format!("cannot read GDTF archive {gdtf_path}: {e}"))?;
        let description = gdtf::parse_archive(&bytes)?;
        println!(
            "\"{}\" by {} — {} modes:",
            description.name,
            description.manufacturer,
            description.modes.len()
        );
        for summary in gdtf::mode_summaries(&description) {
            println!(
                "  {:40} {:>3} channels, footprint {}",
                format!("\"{}\"", summary.name),
                summary.channel_count,
                summary.footprint
            );
        }
        return Ok(());
    }

    let (project, dirs) = project_lighting(project, fixture_types_dir, None)?;
    let report = mtrack_core::edit::exchange::import_gdtf_file(
        &project,
        Path::new(gdtf_path),
        name,
        &dirs.fixture_types,
    )?
    .report;

    if report.already_imported {
        println!(
            "\"{}\" ({}) is already imported as \"{}\"; nothing changed.",
            report.fixture, report.manufacturer, report.type_name
        );
        return Ok(());
    }
    println!(
        "Imported \"{}\" ({}) as \"{}\" — {} modes.",
        report.fixture, report.manufacturer, report.type_name, report.modes
    );
    if let Some(from) = &report.renamed_from {
        println!(
            "  another fixture is already called \"{from}\", so this one is \"{}\"",
            report.type_name
        );
    }
    println!("  archive: {}", report.archive);
    println!(
        "  patch it in a venue in any of its modes, e.g.\n    \
         fixture \"Spot 1\" \"{}\" mode \"<mode>\" @ 1:1",
        report.type_name
    );
    for refused in &report.refused_modes {
        println!("  cannot drive \"{}\": {}", refused.mode, refused.reason);
    }
    Ok(())
}

#[cfg(test)]
mod import_gdtf_tests {
    use super::*;

    use crate::testutil::lighting::write_synthetic_gdtf;

    #[test]
    fn listing_modes_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let gdtf = write_synthetic_gdtf(dir.path());
        let project = dir.path().join("project");
        std::fs::create_dir_all(&project).unwrap();

        import_gdtf(
            gdtf.to_str().unwrap(),
            None,
            true,
            project.to_str().unwrap(),
            None,
        )
        .unwrap();
        assert!(!project.join("lighting").exists(), "listing must not write");
    }

    #[test]
    fn importing_copies_the_archive_and_writes_no_record() {
        let dir = tempfile::tempdir().unwrap();
        let gdtf = write_synthetic_gdtf(dir.path());
        let project = dir.path().join("project");
        std::fs::create_dir_all(&project).unwrap();

        import_gdtf(
            gdtf.to_str().unwrap(),
            None,
            false,
            project.to_str().unwrap(),
            None,
        )
        .unwrap();
        assert!(project.join("lighting/library/synth.gdtf").is_file());
        assert!(!project.join("lighting/fixture_types").exists());
    }

    #[test]
    fn a_name_writes_a_record() {
        let dir = tempfile::tempdir().unwrap();
        let gdtf = write_synthetic_gdtf(dir.path());
        let project = dir.path().join("project");
        std::fs::create_dir_all(&project).unwrap();

        import_gdtf(
            gdtf.to_str().unwrap(),
            Some("Brick"),
            false,
            project.to_str().unwrap(),
            None,
        )
        .unwrap();
        let record =
            std::fs::read_to_string(project.join("lighting/fixture_types/brick.fixture")).unwrap();
        assert!(
            record.contains("fixture_type \"Brick\"\n  from gdtf(\"lighting/library/synth.gdtf\")"),
            "{record}"
        );
    }

    /// A config naming its lighting directories in the profile this host
    /// runs (a profile for another host comes first, as the engine skips
    /// it).
    fn project_with_dirs(root: &Path) {
        std::fs::create_dir_all(root).unwrap();
        std::fs::write(
            root.join("mtrack.yaml"),
            r#"songs: songs
profiles:
  - hostname: not-this-host-x9
    dmx:
      universes: []
      lighting:
        directories:
          fixture_types: other/types
          venues: other/venues
  - dmx:
      universes: []
      lighting:
        directories:
          fixture_types: rig/types
          venues: rig/venues
"#,
        )
        .unwrap();
    }

    #[test]
    fn the_lighting_dirs_come_from_the_hosts_profile() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        project_with_dirs(&project);
        for given in [
            project.to_str().unwrap().to_string(),
            project.join("mtrack.yaml").to_str().unwrap().to_string(),
        ] {
            let (root, dirs) = project_lighting(&given, None, None).unwrap();
            assert_eq!(root, project);
            assert_eq!(dirs.fixture_types, "rig/types");
            assert_eq!(dirs.venues, "rig/venues");
        }
        // Given ones win; without a config, the defaults.
        let (_, dirs) =
            project_lighting(project.to_str().unwrap(), Some("t".into()), None).unwrap();
        assert_eq!(
            (dirs.fixture_types.as_str(), dirs.venues.as_str()),
            ("t", "rig/venues")
        );
        let bare = dir.path().join("bare");
        let (_, dirs) = project_lighting(bare.to_str().unwrap(), None, None).unwrap();
        assert_eq!(dirs, crate::config::lighting::ProjectDirs::of(None));
    }

    #[test]
    fn a_named_import_writes_its_record_in_the_configured_dir() {
        let dir = tempfile::tempdir().unwrap();
        let gdtf = write_synthetic_gdtf(dir.path());
        let project = dir.path().join("project");
        project_with_dirs(&project);

        import_gdtf(
            gdtf.to_str().unwrap(),
            Some("Brick"),
            false,
            project.to_str().unwrap(),
            None,
        )
        .unwrap();
        assert!(project.join("rig/types/brick.fixture").is_file());
        assert!(project.join("lighting/library/synth.gdtf").is_file());
        assert!(!project.join("lighting/fixture_types").exists());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod resolve_thread_priority_tests {
        use super::*;

        #[test]
        fn none_returns_default() {
            assert_eq!(resolve_thread_priority(None), DEFAULT_THREAD_PRIORITY);
        }

        #[test]
        fn valid_value() {
            assert_eq!(resolve_thread_priority(Some("50")), 50);
        }

        #[test]
        fn zero_is_valid() {
            assert_eq!(resolve_thread_priority(Some("0")), 0);
        }

        #[test]
        fn ninety_nine_is_valid() {
            assert_eq!(resolve_thread_priority(Some("99")), 99);
        }

        #[test]
        fn one_hundred_is_out_of_range() {
            assert_eq!(
                resolve_thread_priority(Some("100")),
                DEFAULT_THREAD_PRIORITY
            );
        }

        #[test]
        fn large_value_out_of_range() {
            assert_eq!(
                resolve_thread_priority(Some("255")),
                DEFAULT_THREAD_PRIORITY
            );
        }

        #[test]
        fn negative_value_unparseable() {
            assert_eq!(resolve_thread_priority(Some("-1")), DEFAULT_THREAD_PRIORITY);
        }

        #[test]
        fn non_numeric_returns_default() {
            assert_eq!(
                resolve_thread_priority(Some("high")),
                DEFAULT_THREAD_PRIORITY
            );
        }

        #[test]
        fn empty_string_returns_default() {
            assert_eq!(resolve_thread_priority(Some("")), DEFAULT_THREAD_PRIORITY);
        }

        #[test]
        fn boundary_value_one() {
            assert_eq!(resolve_thread_priority(Some("1")), 1);
        }
    }

    mod render_light_show_tests {
        use super::*;
        use crate::lighting::render::{FORMAT, Header, UNIVERSE_BYTES};

        const BLUE: &str = "show \"s\" {\n  @00:00.000\n  washes: static color: \"blue\", \
                            dimmer: 100%, duration: 2s\n}\n";

        /// A song is rendered for as long as it plays: its audio, here three
        /// seconds of it under a two-second show.
        #[test]
        fn a_songs_show_is_written_as_frames_of_the_venues_universe() {
            let tmp = super::brightness_changes_tests::project(BLUE);
            crate::testutil::write_wav(
                tmp.path().join("songs/Song/track.wav"),
                vec![vec![1_i32; 3 * 44100]],
                44100,
            )
            .unwrap();
            let out = tmp.path().join("song.frames");
            render_light_show(
                tmp.path().to_str().unwrap(),
                Some("host".into()),
                "Song",
                out.to_str().unwrap(),
                10,
            )
            .unwrap();

            let file = std::fs::read(&out).unwrap();
            let text_end = file
                .iter()
                .enumerate()
                .filter(|(_, b)| **b == b'\n')
                .nth(1)
                .unwrap()
                .0
                + 1;
            let mut lines = std::str::from_utf8(&file[..text_end]).unwrap().lines();
            assert_eq!(lines.next(), Some(FORMAT));
            let header: Header = serde_json::from_str(lines.next().unwrap()).unwrap();
            assert_eq!(header.universes, [1]);
            assert_eq!(header.frames_per_second, 10);
            let frames = &file[text_end..];
            assert_eq!(frames.len() as u64, header.frames * UNIVERSE_BYTES as u64);
            // 0 s to 3 s at ten a second, both ends in.
            assert_eq!(header.frames, 31);
            // The par at 1:1 is dimmer, red, green, blue: a second in, the
            // group resolved to it and it is blue at full.
            let frame = &frames[10 * UNIVERSE_BYTES..11 * UNIVERSE_BYTES];
            assert_eq!(frame[..4], [255, 0, 0, 255]);
            // Past the show's end the level and the colour are sent 0.
            let after = &frames[25 * UNIVERSE_BYTES..26 * UNIVERSE_BYTES];
            assert_eq!(after[..4], [0, 0, 0, 0]);
        }

        /// A song with no show is not rendered, and a file already at the
        /// path is left as it was.
        #[test]
        fn a_song_with_no_show_leaves_the_file_that_was_there() {
            let tmp = super::brightness_changes_tests::project(BLUE);
            std::fs::write(
                tmp.path().join("songs/Song/song.yaml"),
                "kind: song\nname: Song\ntracks:\n  - name: track\n    file: track.wav\n",
            )
            .unwrap();
            let out = tmp.path().join("song.frames");
            std::fs::write(&out, "kept").unwrap();
            let refused = render_light_show(
                tmp.path().to_str().unwrap(),
                Some("host".into()),
                "Song",
                out.to_str().unwrap(),
                10,
            );
            assert!(refused.unwrap_err().to_string().contains("no light show"));
            assert_eq!(std::fs::read_to_string(&out).unwrap(), "kept");
            assert!(!tmp.path().join("song.frames.partial").exists());
        }

        #[test]
        fn a_song_the_project_does_not_have_is_refused() {
            let tmp = super::brightness_changes_tests::project(BLUE);
            let out = tmp.path().join("song.frames");
            let refused = render_light_show(
                tmp.path().to_str().unwrap(),
                Some("host".into()),
                "Another",
                out.to_str().unwrap(),
                10,
            );
            assert!(refused.is_err());
            assert!(
                !out.exists(),
                "nothing is written for a song that is not there"
            );
        }
    }

    mod brightness_changes_tests {
        use super::*;

        /// A project with one song whose show dims on the background layer and
        /// puts colour on the foreground, over a dimmer-channel par.
        pub(super) fn project(light: &str) -> tempfile::TempDir {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            std::fs::create_dir_all(root.join("lighting/fixture_types")).unwrap();
            std::fs::create_dir_all(root.join("lighting/venues")).unwrap();
            std::fs::write(
                root.join("lighting/fixture_types/par.light"),
                "fixture_type \"Par\" {\n  channels: 4\n  channel_map: { \"dimmer\": 1, \"red\": 2, \
                 \"green\": 3, \"blue\": 4 }\n}\n",
            )
            .unwrap();
            std::fs::write(
                root.join("lighting/venues/v.light"),
                "venue \"v\" {\n  fixture \"A\" Par @ 1:1 tags [\"wash\"]\n}\n",
            )
            .unwrap();
            std::fs::write(
                root.join("mtrack.yaml"),
                "songs: songs\nprofiles:\n  - dmx:\n      universes:\n        - universe: 1\n          \
                 name: u\n      lighting:\n        current_venue: v\n        groups:\n          \
                 washes:\n            name: washes\n            constraints:\n              - \
                 AllOf: [\"wash\"]\n        directories:\n          fixture_types: \
                 lighting/fixture_types\n          venues: lighting/venues\n",
            )
            .unwrap();
            let song = root.join("songs/Song");
            std::fs::create_dir_all(song.join("lighting")).unwrap();
            crate::testutil::write_wav(song.join("track.wav"), vec![vec![1_i32; 100]], 44100)
                .unwrap();
            std::fs::write(
                song.join("song.yaml"),
                "kind: song\nname: Song\nlighting:\n  - file: lighting/show.light\ntracks:\n  - \
                 name: track\n    file: track.wav\n",
            )
            .unwrap();
            std::fs::write(song.join("lighting/show.light"), light).unwrap();
            tmp
        }

        #[test]
        fn reports_findings_by_song_with_a_summary() {
            let tmp = project(
                "show \"s\" {\n  @00:00.000\n  washes: dimmer start_level: 1.0, end_level: 0.5, \
                 duration: 4s\n  @00:01.000\n  washes: static color: \"blue\", duration: 2s, \
                 layer: foreground\n}\n",
            );
            let (report, total) =
                brightness_changes_report(tmp.path().to_str().unwrap(), Some("host".into()))
                    .unwrap();
            assert!(total >= 1, "{report}");
            assert!(report.starts_with("Song:\n"), "{report}");
            assert!(
                report.contains("[brightness_change_upper_colour] show \"s\" at 1.000s"),
                "{report}"
            );
            assert!(report.contains(" in 1 song."), "{report}");
        }

        #[test]
        fn a_project_with_nothing_to_report_says_so() {
            let tmp = project(
                "show \"s\" {\n  @00:00.000\n  washes: static color: \"blue\", dimmer: 50%, \
                 duration: 2s\n}\n",
            );
            let (report, total) =
                brightness_changes_report(tmp.path().to_str().unwrap(), Some("host".into()))
                    .unwrap();
            assert_eq!(total, 0, "{report}");
            assert_eq!(report, "No brightness changes found.\n");
        }

        #[test]
        fn an_unreadable_project_is_an_error() {
            let tmp = tempfile::tempdir().unwrap();
            std::fs::write(tmp.path().join("mtrack.yaml"), "songs: [").unwrap();
            assert!(brightness_changes_report(tmp.path().to_str().unwrap(), None).is_err());
        }
    }

    mod songs_tests {
        use super::*;

        /// A project whose profile adds a fourth layer, `sparkle`, and in its
        /// songs folder a song whose show draws on it: its folder holds a
        /// track and the show, and no config.
        pub(super) fn project_with_a_fourth_layer() -> tempfile::TempDir {
            let tmp = tempfile::tempdir().unwrap();
            std::fs::write(
                tmp.path().join("mtrack.yaml"),
                "songs: songs\n\
                 dmx:\n  \
                   universes:\n    - universe: 1\n      name: main\n  \
                   lighting:\n    \
                     layers: [background, midground, foreground, sparkle]\n",
            )
            .unwrap();
            let song_dir = tmp.path().join("songs/Spark");
            std::fs::create_dir_all(&song_dir).unwrap();
            crate::testutil::write_wav(
                song_dir.join("track.wav"),
                vec![vec![1_i32, 2, 3, 4, 5]],
                44100,
            )
            .unwrap();
            std::fs::write(
                song_dir.join("show.light"),
                "show \"Spark\" {\n    @00:00.000\n    \
                 front_wash: static color: \"red\", duration: 1s, layer: sparkle\n}\n",
            )
            .unwrap();
            tmp
        }

        #[test]
        fn init_reads_shows_against_the_configured_layers() {
            let tmp = project_with_a_fourth_layer();
            let songs_dir = tmp.path().join("songs");
            songs(
                songs_dir.to_str().unwrap(),
                true,
                Some(tmp.path().to_str().unwrap()),
            )
            .unwrap();
            assert!(songs_dir.join("Spark/song.yaml").exists());
        }

        /// The control: without the config the show's layer is unknown, so
        /// the same folder is refused, which is what `--config` is for.
        #[test]
        fn init_without_the_config_refuses_a_configured_layer() {
            let tmp = project_with_a_fourth_layer();
            let songs_dir = tmp.path().join("songs");
            let err = songs(songs_dir.to_str().unwrap(), true, None).unwrap_err();
            assert!(err.to_string().contains("unknown layer 'sparkle'"), "{err}");
            assert!(err.to_string().contains("pass --config"), "{err}");
            assert!(!songs_dir.join("Spark/song.yaml").exists());
        }

        /// A config named and unreadable stops the command, rather than
        /// reading on with the default layers.
        #[test]
        fn an_unreadable_config_is_an_error() {
            let tmp = tempfile::tempdir().unwrap();
            let err = songs(
                tmp.path().to_str().unwrap(),
                false,
                Some("/nonexistent/project"),
            )
            .unwrap_err();
            assert!(err.to_string().contains("cannot read"), "{err}");
        }

        #[test]
        fn empty_directory_reports_no_songs() {
            let tmp = tempfile::tempdir().unwrap();
            assert!(songs(tmp.path().to_str().unwrap(), false, None).is_ok());
        }

        #[test]
        fn lists_songs_with_tracks() {
            let tmp = tempfile::tempdir().unwrap();
            let song_dir = tmp.path().join("My Song");
            std::fs::create_dir(&song_dir).unwrap();
            crate::testutil::write_wav(
                song_dir.join("guitar.wav"),
                vec![vec![1_i32, 2, 3, 4, 5]],
                44100,
            )
            .unwrap();
            crate::testutil::write_wav(
                song_dir.join("bass.wav"),
                vec![vec![1_i32, 2, 3, 4, 5]],
                44100,
            )
            .unwrap();
            assert!(songs(tmp.path().to_str().unwrap(), false, None).is_ok());
        }

        #[test]
        fn with_init_creates_yaml() {
            let tmp = tempfile::tempdir().unwrap();
            let song_dir = tmp.path().join("Init Song");
            std::fs::create_dir(&song_dir).unwrap();
            crate::testutil::write_wav(
                song_dir.join("track.wav"),
                vec![vec![1_i32, 2, 3, 4, 5]],
                44100,
            )
            .unwrap();
            assert!(songs(tmp.path().to_str().unwrap(), true, None).is_ok());
            // init should have created a song.yaml
            assert!(song_dir.join("song.yaml").exists());
        }

        #[test]
        fn nonexistent_path_returns_error() {
            assert!(songs("/nonexistent/path/to/songs", false, None).is_err());
        }

        #[test]
        fn multiple_songs_with_overlapping_tracks() {
            let tmp = tempfile::tempdir().unwrap();
            // Create two songs that share track names
            let song1_dir = tmp.path().join("Song One");
            std::fs::create_dir(&song1_dir).unwrap();
            crate::testutil::write_wav(
                song1_dir.join("guitar.wav"),
                vec![vec![1_i32, 2, 3, 4, 5]],
                44100,
            )
            .unwrap();
            crate::testutil::write_wav(
                song1_dir.join("bass.wav"),
                vec![vec![1_i32, 2, 3, 4, 5]],
                44100,
            )
            .unwrap();

            let song2_dir = tmp.path().join("Song Two");
            std::fs::create_dir(&song2_dir).unwrap();
            crate::testutil::write_wav(
                song2_dir.join("guitar.wav"),
                vec![vec![1_i32, 2, 3, 4, 5]],
                44100,
            )
            .unwrap();
            crate::testutil::write_wav(
                song2_dir.join("drums.wav"),
                vec![vec![1_i32, 2, 3, 4, 5]],
                44100,
            )
            .unwrap();

            // This exercises the track dedup via HashSet and sorting
            assert!(songs(tmp.path().to_str().unwrap(), false, None).is_ok());
        }

        #[test]
        fn init_with_multiple_songs() {
            let tmp = tempfile::tempdir().unwrap();
            let song1_dir = tmp.path().join("Song A");
            std::fs::create_dir(&song1_dir).unwrap();
            crate::testutil::write_wav(
                song1_dir.join("track1.wav"),
                vec![vec![1_i32, 2, 3, 4, 5]],
                44100,
            )
            .unwrap();

            let song2_dir = tmp.path().join("Song B");
            std::fs::create_dir(&song2_dir).unwrap();
            crate::testutil::write_wav(
                song2_dir.join("track2.wav"),
                vec![vec![1_i32, 2, 3, 4, 5]],
                44100,
            )
            .unwrap();

            assert!(songs(tmp.path().to_str().unwrap(), true, None).is_ok());
            assert!(song1_dir.join("song.yaml").exists());
            assert!(song2_dir.join("song.yaml").exists());
        }
    }

    mod playlist_tests {
        use super::*;

        #[test]
        fn valid_playlist() {
            let tmp = tempfile::tempdir().unwrap();
            let song_dir = tmp.path().join("Cool Song");
            std::fs::create_dir(&song_dir).unwrap();
            crate::testutil::write_wav(
                song_dir.join("track.wav"),
                vec![vec![1_i32, 2, 3, 4, 5]],
                44100,
            )
            .unwrap();
            crate::songs::initialize_songs(tmp.path(), &LayerSet::default()).unwrap();

            let playlist_path = tmp.path().join("playlist.yaml");
            std::fs::write(&playlist_path, "songs:\n- Cool Song\n").unwrap();

            assert!(
                playlist(
                    tmp.path().to_str().unwrap(),
                    playlist_path.to_str().unwrap(),
                    None
                )
                .is_ok()
            );
        }

        /// A playlist naming a song whose show draws on a configured layer
        /// is checked against the project's layers when given its config.
        #[test]
        fn reads_shows_against_the_configured_layers() {
            let tmp = super::songs_tests::project_with_a_fourth_layer();
            let songs_dir = tmp.path().join("songs");
            std::fs::write(
                songs_dir.join("Spark/song.yaml"),
                "kind: song\nname: Spark\nlighting:\n  - file: show.light\n\
                 tracks:\n  - name: track\n    file: track.wav\n",
            )
            .unwrap();
            let playlist_path = tmp.path().join("playlist.yaml");
            std::fs::write(&playlist_path, "songs:\n- Spark\n").unwrap();
            let (songs_dir, playlist_path) =
                (songs_dir.to_str().unwrap(), playlist_path.to_str().unwrap());

            playlist(songs_dir, playlist_path, Some(tmp.path().to_str().unwrap())).unwrap();
            // The control: read with the defaults the song does not load, so
            // the playlist names a song that is not there.
            assert!(playlist(songs_dir, playlist_path, None).is_err());
        }

        #[test]
        fn invalid_playlist_path() {
            let tmp = tempfile::tempdir().unwrap();
            assert!(
                playlist(
                    tmp.path().to_str().unwrap(),
                    "/nonexistent/playlist.yaml",
                    None
                )
                .is_err()
            );
        }
    }

    mod calibrate_triggers_tests {
        use super::*;

        #[test]
        fn negative_duration_returns_error() {
            let result = calibrate_triggers("device", None, -1.0, None, None);
            assert!(result.is_err());
            assert!(result.unwrap_err().to_string().contains("positive finite"));
        }

        #[test]
        fn zero_duration_returns_error() {
            let result = calibrate_triggers("device", None, 0.0, None, None);
            assert!(result.is_err());
        }

        #[test]
        fn infinite_duration_returns_error() {
            let result = calibrate_triggers("device", None, f32::INFINITY, None, None);
            assert!(result.is_err());
        }

        #[test]
        fn nan_duration_returns_error() {
            let result = calibrate_triggers("device", None, f32::NAN, None, None);
            assert!(result.is_err());
        }

        #[test]
        fn invalid_sample_format_returns_error() {
            let result = calibrate_triggers("device", None, 3.0, Some("invalid".to_string()), None);
            assert!(result.is_err());
        }

        #[test]
        fn valid_int_sample_format_passes_validation() {
            // The sample format "int" is valid, but will fail at calibrate::run
            // because the device doesn't exist. This exercises the fmt parsing path.
            let result = calibrate_triggers(
                "nonexistent-device",
                None,
                3.0,
                Some("int".to_string()),
                None,
            );
            assert!(result.is_err());
            // The error should NOT be about sample format parsing
            let err_msg = result.unwrap_err().to_string();
            assert!(!err_msg.contains("Unsupported sample format"));
        }

        #[test]
        fn valid_float_sample_format_passes_validation() {
            let result = calibrate_triggers(
                "nonexistent-device",
                None,
                3.0,
                Some("float".to_string()),
                None,
            );
            assert!(result.is_err());
            let err_msg = result.unwrap_err().to_string();
            assert!(!err_msg.contains("Unsupported sample format"));
        }

        #[test]
        fn neg_infinity_duration_returns_error() {
            let result = calibrate_triggers("device", None, f32::NEG_INFINITY, None, None);
            assert!(result.is_err());
            assert!(result.unwrap_err().to_string().contains("positive finite"));
        }

        #[test]
        fn with_sample_rate_and_bits_per_sample() {
            // Valid parameters but nonexistent device
            let result = calibrate_triggers(
                "nonexistent-device",
                Some(48000),
                3.0,
                Some("int".to_string()),
                Some(16),
            );
            assert!(result.is_err());
        }
    }

    mod verify_light_show_tests {
        use super::*;

        /// A show timed in bars, with no tempo of its own.
        const BARS: &str = "show \"S\" {\n    @1/1\n    \
                            front_wash: static color: \"blue\", dimmer: 100%, duration: 4measures\n}\n";

        /// A song in `dir`, with a track of a second's silence (no click to
        /// read beats from) and `tempo` (a `tempo:` block, or none), whose
        /// lighting is `show.light`, timed in bars.
        fn song_with_show(dir: &Path, tempo: &str) -> std::path::PathBuf {
            crate::testutil::write_wav(dir.join("track.wav"), vec![vec![0_i32; 48000]], 48000)
                .unwrap();
            std::fs::write(
                dir.join("song.yaml"),
                format!(
                    "kind: song\nname: Song\nlighting:\n  - file: show.light\ntracks:\n  - \
                     name: track\n    file: track.wav\n{tempo}"
                ),
            )
            .unwrap();
            let show = dir.join("show.light");
            std::fs::write(&show, BARS).unwrap();
            show
        }

        #[test]
        fn a_show_in_bars_counts_them_by_its_songs_tempo() {
            let tmp = tempfile::tempdir().unwrap();
            let show = song_with_show(tmp.path(), "tempo:\n  bpm: 120\n  time_signature: 4/4\n");
            assert!(verify_light_show(show.to_str().unwrap(), None).is_ok());
        }

        #[test]
        fn a_show_in_bars_fails_with_its_song_when_the_song_has_no_tempo() {
            let tmp = tempfile::tempdir().unwrap();
            let show = song_with_show(tmp.path(), "");
            let error = verify_light_show(show.to_str().unwrap(), None).unwrap_err();
            assert_eq!(error.to_string(), "the song \"Song\" does not load");
        }

        #[test]
        fn a_show_in_bars_no_song_plays_has_only_its_own_tempo() {
            let tmp = tempfile::tempdir().unwrap();
            let show = tmp.path().join("show.light");
            std::fs::write(&show, BARS).unwrap();
            assert!(verify_light_show(show.to_str().unwrap(), None).is_err());
            let timed = format!(
                "tempo {{\n    start: 0.0s\n    bpm: 90\n    time_signature: 4/4\n}}\n{BARS}"
            );
            std::fs::write(&show, timed).unwrap();
            assert!(verify_light_show(show.to_str().unwrap(), None).is_ok());
        }

        #[test]
        fn nonexistent_file_returns_error() {
            let result = verify_light_show("/nonexistent/show.light", None);
            assert!(result.is_err());
            assert!(result.unwrap_err().to_string().contains("not found"));
        }

        #[test]
        fn valid_show_file() {
            let tmp = tempfile::tempdir().unwrap();
            let show_path = tmp.path().join("show.light");
            std::fs::write(
                &show_path,
                r#"show "test" {
    @00:00.000
    front_wash: static color: "blue", duration: 5s, dimmer: 100%
}"#,
            )
            .unwrap();
            assert!(verify_light_show(show_path.to_str().unwrap(), None).is_ok());
        }

        #[test]
        fn invalid_syntax_returns_error() {
            let tmp = tempfile::tempdir().unwrap();
            let show_path = tmp.path().join("bad.light");
            std::fs::write(&show_path, "this is not valid light show syntax {{{").unwrap();
            assert!(verify_light_show(show_path.to_str().unwrap(), None).is_err());
        }

        #[test]
        fn empty_show_file() {
            let tmp = tempfile::tempdir().unwrap();
            let show_path = tmp.path().join("empty.light");
            std::fs::write(&show_path, "").unwrap();
            // Empty file should parse but produce a warning about no shows
            assert!(verify_light_show(show_path.to_str().unwrap(), None).is_ok());
        }

        #[test]
        fn with_valid_config() {
            let show_dir = tempfile::tempdir().unwrap();
            let show_path = show_dir.path().join("show.light");
            std::fs::write(
                &show_path,
                r#"show "test" {
    @00:00.000
    front_wash: static color: "blue", duration: 5s, dimmer: 100%
}"#,
            )
            .unwrap();

            // Use the example config which has DMX/lighting setup
            let config_path = PathBuf::from("examples/mtrack.yaml");
            if config_path.exists() {
                let result = verify_light_show(
                    show_path.to_str().unwrap(),
                    Some(config_path.to_str().unwrap()),
                );
                // Result depends on whether the groups match the config; either way it shouldn't panic
                let _ = result;
            }
        }

        #[test]
        fn with_nonexistent_config() {
            let show_dir = tempfile::tempdir().unwrap();
            let show_path = show_dir.path().join("show.light");
            std::fs::write(
                &show_path,
                r#"show "test" {
    @00:00.000
    front_wash: static color: "blue", duration: 5s, dimmer: 100%
}"#,
            )
            .unwrap();

            // Non-existent config should produce a warning but not fail
            assert!(
                verify_light_show(
                    show_path.to_str().unwrap(),
                    Some("/nonexistent/mtrack.yaml")
                )
                .is_ok()
            );
        }

        #[test]
        fn with_config_missing_dmx() {
            let tmp = tempfile::tempdir().unwrap();
            let show_path = tmp.path().join("show.light");
            std::fs::write(
                &show_path,
                r#"show "test" {
    @00:00.000
    front_wash: static color: "blue", duration: 5s, dimmer: 100%
}"#,
            )
            .unwrap();

            // Config with no DMX section
            let config_path = tmp.path().join("mtrack.yaml");
            std::fs::write(&config_path, "songs: songs\naudio:\n  device: mock\n").unwrap();

            assert!(
                verify_light_show(
                    show_path.to_str().unwrap(),
                    Some(config_path.to_str().unwrap())
                )
                .is_ok()
            );
        }

        #[test]
        fn multiple_shows_in_file() {
            let tmp = tempfile::tempdir().unwrap();
            let show_path = tmp.path().join("multi.light");
            std::fs::write(
                &show_path,
                r#"show "show1" {
    @00:00.000
    front_wash: static color: "blue", duration: 5s, dimmer: 100%
}

show "show2" {
    @00:00.000
    rear_wash: static color: "red", duration: 5s, dimmer: 50%
}"#,
            )
            .unwrap();
            assert!(verify_light_show(show_path.to_str().unwrap(), None).is_ok());
        }

        #[test]
        fn with_config_dmx_but_no_lighting_section() {
            let tmp = tempfile::tempdir().unwrap();
            let show_path = tmp.path().join("show.light");
            std::fs::write(
                &show_path,
                r#"show "test" {
    @00:00.000
    front_wash: static color: "blue", duration: 5s, dimmer: 100%
}"#,
            )
            .unwrap();

            // Config with DMX but no lighting section
            let config_path = tmp.path().join("mtrack.yaml");
            std::fs::write(
                &config_path,
                "songs: songs\naudio:\n  device: mock\ndmx:\n  universes:\n  - universe: 1\n    name: light-show\n",
            )
            .unwrap();

            assert!(
                verify_light_show(
                    show_path.to_str().unwrap(),
                    Some(config_path.to_str().unwrap())
                )
                .is_ok()
            );
        }

        #[test]
        fn with_config_having_lighting_and_valid_groups() {
            let tmp = tempfile::tempdir().unwrap();
            let show_path = tmp.path().join("show.light");
            // Use a group name that matches the config
            std::fs::write(
                &show_path,
                r#"show "test" {
    @00:00.000
    front_wash: static color: "blue", duration: 5s, dimmer: 100%
}"#,
            )
            .unwrap();

            let config_path = tmp.path().join("mtrack.yaml");
            std::fs::write(
                &config_path,
                r#"songs: songs
audio:
  device: mock
dmx:
  universes:
    - universe: 1
      name: light-show
  lighting:
    fixtures:
      front_wash: "Front Wash @ 1:1"
    groups:
      front_wash:
        name: front_wash
        constraints:
          - AllOf: ["wash"]
          - AllowEmpty: true
"#,
            )
            .unwrap();

            let result = verify_light_show(
                show_path.to_str().unwrap(),
                Some(config_path.to_str().unwrap()),
            );
            // Result depends on validation details, but should not panic
            let _ = result;
        }

        #[test]
        fn with_invalid_config_file_syntax() {
            let tmp = tempfile::tempdir().unwrap();
            let show_path = tmp.path().join("show.light");
            std::fs::write(
                &show_path,
                r#"show "test" {
    @00:00.000
    front_wash: static color: "blue", duration: 5s, dimmer: 100%
}"#,
            )
            .unwrap();

            // Write a config file with invalid YAML
            let config_path = tmp.path().join("mtrack.yaml");
            std::fs::write(&config_path, "{{invalid yaml!!").unwrap();

            // Should produce a warning about parsing, but not crash
            assert!(
                verify_light_show(
                    show_path.to_str().unwrap(),
                    Some(config_path.to_str().unwrap()),
                )
                .is_ok()
            );
        }

        #[test]
        fn show_with_no_groups() {
            let tmp = tempfile::tempdir().unwrap();
            let show_path = tmp.path().join("show.light");
            // A show with a cue but no fixture group references
            std::fs::write(
                &show_path,
                r#"show "empty_show" {
    @00:00.000
}"#,
            )
            .unwrap();
            assert!(verify_light_show(show_path.to_str().unwrap(), None).is_ok());
        }
    }

    mod verify_tests {
        use super::*;

        #[test]
        fn empty_songs_dir() {
            let tmp = tempfile::tempdir().unwrap();
            let songs_dir = tmp.path().join("songs");
            std::fs::create_dir(&songs_dir).unwrap();
            let config_path = tmp.path().join("mtrack.yaml");
            std::fs::write(&config_path, format!("songs: {}\n", songs_dir.display())).unwrap();
            assert!(verify(config_path.to_str().unwrap(), None, None).is_ok());
        }

        #[test]
        fn invalid_config_path() {
            assert!(verify("/nonexistent/mtrack.yaml", None, None).is_err());
        }

        /// A songs dir with one song having a given set of track names.
        fn create_songs_dir(base: &Path, song_name: &str, track_names: &[&str]) -> PathBuf {
            let songs_dir = base.join("songs");
            std::fs::create_dir_all(&songs_dir).unwrap();
            let song_dir = songs_dir.join(song_name);
            std::fs::create_dir_all(&song_dir).unwrap();
            for track in track_names {
                crate::testutil::write_wav(
                    song_dir.join(format!("{}.wav", track)),
                    vec![vec![1_i32, 2, 3, 4, 5]],
                    44100,
                )
                .unwrap();
            }
            crate::songs::initialize_songs(&songs_dir, &LayerSet::default()).unwrap();
            songs_dir
        }

        #[test]
        fn verify_single_profile_with_track_mappings() {
            let tmp = tempfile::tempdir().unwrap();
            let songs_dir = create_songs_dir(tmp.path(), "Test Song", &["click", "cue"]);
            let config_path = tmp.path().join("mtrack.yaml");
            std::fs::write(
                &config_path,
                format!(
                    "songs: {}\naudio:\n  device: mock\ntrack_mappings:\n  click:\n  - 1\n  cue:\n  - 2\n",
                    songs_dir.display()
                ),
            )
            .unwrap();
            // run_all = true (check is None), single profile
            assert!(verify(config_path.to_str().unwrap(), None, None).is_ok());
        }

        #[test]
        fn verify_with_specific_check_track_mappings() {
            let tmp = tempfile::tempdir().unwrap();
            let songs_dir = create_songs_dir(tmp.path(), "Test Song", &["click"]);
            let config_path = tmp.path().join("mtrack.yaml");
            std::fs::write(
                &config_path,
                format!(
                    "songs: {}\naudio:\n  device: mock\ntrack_mappings:\n  click:\n  - 1\n",
                    songs_dir.display()
                ),
            )
            .unwrap();
            // Provide a specific check
            assert!(
                verify(
                    config_path.to_str().unwrap(),
                    Some(vec![verify::Check::TrackMappings]),
                    None
                )
                .is_ok()
            );
        }

        const WASH: &str =
            "show \"Glow\" {\n    @00:00.000\n    wash: static color: \"blue\", duration: 5s\n}\n";

        /// A project with no songs: a profile whose ambient light is `show`,
        /// a `wash` group, and one playlist file `set.yaml` with `playlist`.
        fn ambient_project(show: &str, playlist: &str) -> (tempfile::TempDir, PathBuf) {
            let tmp = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(tmp.path().join("songs")).unwrap();
            std::fs::create_dir_all(tmp.path().join("playlists")).unwrap();
            std::fs::create_dir_all(tmp.path().join("lighting")).unwrap();
            std::fs::write(tmp.path().join("lighting/good.light"), WASH).unwrap();
            std::fs::write(tmp.path().join("playlists/set.yaml"), playlist).unwrap();
            let config_path = tmp.path().join("mtrack.yaml");
            std::fs::write(
                &config_path,
                format!(
                    "songs: songs\ndmx:\n  universes:\n  - universe: 1\n    name: main\n  lighting:\n    groups:\n      wash:\n        name: wash\n        constraints:\n        - AllOf: [wash]\n    ambient:\n      show: {show}\n"
                ),
            )
            .unwrap();
            (tmp, config_path)
        }

        fn ambient_messages(config_path: &Path) -> Vec<String> {
            let player_config = config::Player::deserialize(config_path).unwrap();
            verify_ambient(config_path, &player_config, None)
                .issues
                .into_iter()
                .map(|issue| {
                    assert_eq!(issue.category, verify::Check::Ambient);
                    issue.message
                })
                .collect()
        }

        #[test]
        fn a_profiles_ambient_show_that_loads_passes() {
            let (_tmp, config_path) = ambient_project("lighting/good.light", "songs: []\n");
            assert_eq!(ambient_messages(&config_path), Vec::<String>::new());
        }

        #[test]
        fn a_profiles_ambient_show_that_is_missing_is_an_error_naming_it() {
            let (tmp, config_path) = ambient_project("lighting/ambient.light", "songs: []\n");
            let messages = ambient_messages(&config_path);
            assert_eq!(messages.len(), 1, "{messages:?}");
            let path = tmp.path().join("lighting/ambient.light");
            assert!(
                messages[0].contains(&path.display().to_string()),
                "{messages:?}"
            );
            assert!(
                messages[0].contains("the profile's lighting settings"),
                "{messages:?}"
            );
            assert!(messages[0].contains("No such file"), "{messages:?}");
        }

        #[test]
        fn a_playlist_and_an_entry_with_a_broken_show_are_named() {
            let playlist = "songs:\n- song: One\n  ambient:\n    show: lighting/entry.light\n- Two\nambient:\n  show: lighting/list.light\n";
            let (_tmp, config_path) = ambient_project("lighting/good.light", playlist);
            let messages = ambient_messages(&config_path);
            assert_eq!(messages.len(), 2, "{messages:?}");
            assert!(
                messages[0].contains("playlist set:") && messages[0].contains("list.light"),
                "{messages:?}"
            );
            assert!(
                messages[1].contains("playlist set entry \"One\"")
                    && messages[1].contains("entry.light"),
                "{messages:?}"
            );
        }

        #[test]
        fn verify_checks_ambient_with_no_songs_and_passes_a_good_one() {
            let (_tmp, config_path) = ambient_project("lighting/good.light", "songs: []\n");
            assert!(verify(config_path.to_str().unwrap(), None, None).is_ok());
            assert!(
                verify(
                    config_path.to_str().unwrap(),
                    Some(vec![verify::Check::Ambient]),
                    None
                )
                .is_ok()
            );
        }

        #[test]
        fn verify_with_unrelated_check_skips_track_mappings() {
            let tmp = tempfile::tempdir().unwrap();
            let songs_dir = create_songs_dir(tmp.path(), "Test Song", &["click"]);
            let config_path = tmp.path().join("mtrack.yaml");
            std::fs::write(
                &config_path,
                format!(
                    "songs: {}\naudio:\n  device: mock\ntrack_mappings:\n  click:\n  - 1\n",
                    songs_dir.display()
                ),
            )
            .unwrap();
            // Select no checks, so the track-mappings branch is skipped
            assert!(verify(config_path.to_str().unwrap(), Some(vec![]), None).is_ok());
        }

        #[test]
        fn verify_multi_profile_with_hostname_filter() {
            let tmp = tempfile::tempdir().unwrap();
            let songs_dir = create_songs_dir(tmp.path(), "Test Song", &["click", "cue"]);
            let config_path = tmp.path().join("mtrack.yaml");
            std::fs::write(
                &config_path,
                format!(
                    r#"songs: {}
profiles:
  - hostname: pi-a
    audio:
      device: mock-a
      track_mappings:
        click:
          - 1
        cue:
          - 2
  - hostname: pi-b
    audio:
      device: mock-b
      track_mappings:
        click:
          - 3
        cue:
          - 4
"#,
                    songs_dir.display()
                ),
            )
            .unwrap();
            // Verify with hostname filter matching one profile
            assert!(
                verify(
                    config_path.to_str().unwrap(),
                    None,
                    Some("pi-a".to_string())
                )
                .is_ok()
            );
        }

        #[test]
        fn verify_multi_profile_without_hostname() {
            let tmp = tempfile::tempdir().unwrap();
            let songs_dir = create_songs_dir(tmp.path(), "Test Song", &["click", "cue"]);
            let config_path = tmp.path().join("mtrack.yaml");
            std::fs::write(
                &config_path,
                format!(
                    r#"songs: {}
profiles:
  - hostname: pi-a
    audio:
      device: mock-a
      track_mappings:
        click:
          - 1
        cue:
          - 2
  - hostname: pi-b
    audio:
      device: mock-b
      track_mappings:
        click:
          - 3
        cue:
          - 4
"#,
                    songs_dir.display()
                ),
            )
            .unwrap();
            // Verify without hostname filter - checks all profiles
            assert!(verify(config_path.to_str().unwrap(), None, None).is_ok());
        }

        #[test]
        fn verify_multi_profile_with_nonmatching_hostname() {
            let tmp = tempfile::tempdir().unwrap();
            let songs_dir = create_songs_dir(tmp.path(), "Test Song", &["click"]);
            let config_path = tmp.path().join("mtrack.yaml");
            std::fs::write(
                &config_path,
                format!(
                    r#"songs: {}
profiles:
  - hostname: pi-a
    audio:
      device: mock-a
      track_mappings:
        click:
          - 1
  - hostname: pi-b
    audio:
      device: mock-b
      track_mappings:
        click:
          - 3
"#,
                    songs_dir.display()
                ),
            )
            .unwrap();
            // Hostname that doesn't match any profile
            assert!(
                verify(
                    config_path.to_str().unwrap(),
                    None,
                    Some("nonexistent-host".to_string())
                )
                .is_ok()
            );
        }

        #[test]
        fn verify_profile_without_audio_skips() {
            let tmp = tempfile::tempdir().unwrap();
            let songs_dir = create_songs_dir(tmp.path(), "Test Song", &["click"]);
            let config_path = tmp.path().join("mtrack.yaml");
            std::fs::write(
                &config_path,
                format!(
                    r#"songs: {}
profiles:
  - hostname: lighting-node
    dmx:
      universes:
        - universe: 1
          name: light-show
  - hostname: audio-node
    audio:
      device: mock
      track_mappings:
        click:
          - 1
"#,
                    songs_dir.display()
                ),
            )
            .unwrap();
            // The first profile has no audio, so it should be skipped
            assert!(verify(config_path.to_str().unwrap(), None, None).is_ok());
        }

        #[test]
        fn verify_profile_without_hostname_shows_any_host_label() {
            let tmp = tempfile::tempdir().unwrap();
            let songs_dir = create_songs_dir(tmp.path(), "Test Song", &["click"]);
            let config_path = tmp.path().join("mtrack.yaml");
            std::fs::write(
                &config_path,
                format!(
                    r#"songs: {}
profiles:
  - hostname: pi-a
    audio:
      device: mock-a
      track_mappings:
        click:
          - 1
  - audio:
      device: fallback
      track_mappings:
        click:
          - 1
"#,
                    songs_dir.display()
                ),
            )
            .unwrap();
            // Second profile has no hostname - exercises the "any host" label path
            assert!(verify(config_path.to_str().unwrap(), None, None).is_ok());
        }
    }
}
