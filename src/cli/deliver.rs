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
//! The delivery's commands ([`crate::deliver`]): `status`, `take`, `undo`,
//! `arrivals`, `use-set-aside` and `use-rigs`. Each works on a project:
//! the one given, else the packaged player's (`MTRACK_PATH`, from the
//! environment or `/etc/default/mtrack`), else the current directory.
//! With a player running on the project, a command asks it over gRPC, so
//! the player makes the take and reloads; with none, the command works on
//! the files itself.
//!
//! Each prints prose, or with `--json` one JSON object, and exits with the
//! delivery's code for what happened ([`DeliverError::exit_code`]): 0 done,
//! 3 nothing to do, 4 refused, 75 try again (another command held the
//! project for 30 seconds), 1 anything else. Usage errors are clap's 2.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use serde_json::json;
use tonic::Request;
use tonic::transport::Channel;

use crate::controller::grpc::delivery::{CLIENT_NAME_KEY, DELIVERY_KEY, WHERE_KEY, from_proto};
use crate::deliver::arrival;
use crate::deliver::hashes::manifest_of;
use crate::deliver::record::By;
use crate::deliver::state::StateDir;
use crate::deliver::take::{self, Copy, DeliverError, Status};
use crate::deliver::words::{self, ActionKind};
use crate::proto::player::v1::player_service_client::PlayerServiceClient;
use crate::proto::player::v1::{
    CancelTakeRequest, GetDeliveryRequest, TakeRequest, UndoRequest, UseSetAsideRequest,
};

/// Where a packaged player's settings name its project.
const DEFAULTS: &str = "/etc/default/mtrack";

/// The player config of the project a command works on: `given`, else
/// `MTRACK_PATH` from the environment, else from [`DEFAULTS`], else the
/// current directory.
pub fn config_of(given: Option<&str>) -> PathBuf {
    let path = given
        .map(str::to_string)
        .or_else(|| std::env::var("MTRACK_PATH").ok().filter(|p| !p.is_empty()))
        .or_else(|| {
            std::fs::read_to_string(DEFAULTS).ok().and_then(|text| {
                text.lines().find_map(|line| {
                    line.trim()
                        .strip_prefix("MTRACK_PATH=")
                        .map(|path| path.trim_matches('"').to_string())
                })
            })
        })
        .unwrap_or_else(|| ".".to_string());
    super::migrate::resolve_config_path(&path)
}

/// What a command did, as prose and as JSON.
struct Done {
    prose: Vec<String>,
    json: serde_json::Value,
}

/// Prints what a command did, or why it did nothing, and exits with its
/// code.
fn finish(json: bool, result: Result<Done, DeliverError>) -> ! {
    match result {
        Ok(done) => {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&done.json).unwrap_or_default()
                );
            } else {
                for line in done.prose {
                    println!("{line}");
                }
            }
            std::process::exit(0)
        }
        Err(e) => {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "error": { "kind": e.kind(), "message": e.to_string() }
                    }))
                    .unwrap_or_default()
                );
            } else {
                eprintln!("{e}");
            }
            std::process::exit(e.exit_code())
        }
    }
}

/// The command for a button, for prose to say beside it.
fn command_for(kind: ActionKind, unit: Option<&str>) -> Option<String> {
    let unit = || format!("'{}'", unit.unwrap_or_default().replace('\'', r"'\''"));
    match kind {
        ActionKind::Take => Some("mtrack take".to_string()),
        ActionKind::Cancel => Some("mtrack take --cancel".to_string()),
        ActionKind::Undo => Some("mtrack undo".to_string()),
        ActionKind::UseSetAside => Some(format!("mtrack use-set-aside {}", unit())),
        ActionKind::UseRigs => Some(format!("mtrack use-rigs {}", unit())),
        ActionKind::NotNow => None,
    }
}

/// What the rig's surfaces say of `status`, each button as the command
/// that does what it does.
fn prose(status: &Status) -> Vec<String> {
    let mut out = Vec::new();
    for line in words::lines(status) {
        out.push(line.text);
        for action in line.actions {
            if let Some(command) = command_for(action.kind, action.unit.as_deref()) {
                out.push(format!("  {}: {command}", action.label));
            }
        }
    }
    if out.is_empty() {
        out.push("This rig has taken no version, and nothing has arrived.".to_string());
    }
    out
}

/// The JSON of a command's outcome: what it did, beside the status after.
fn outcome(fields: serde_json::Value, status: &Status) -> serde_json::Value {
    let mut value = fields;
    value["status"] = serde_json::to_value(status).unwrap_or_default();
    value
}

fn to_json<T: Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).unwrap_or_default()
}

/// The running player on a project, as the command line reaches it.
struct Running {
    client: PlayerServiceClient<Channel>,
}

/// The port the player of `config_path` listens for gRPC on: its hardware
/// profile's gRPC controller's, as the player picks the profile, or the
/// default.
fn grpc_port(config_path: &Path) -> u16 {
    let Ok(player) = crate::config::Player::deserialize(config_path) else {
        return crate::config::DEFAULT_GRPC_PORT;
    };
    let hostname = crate::config::resolve_hostname();
    player
        .profiles(&hostname)
        .first()
        .and_then(|profile| {
            profile
                .controllers()
                .iter()
                .find_map(|controller| match controller {
                    mtrack_core::config::Controller::Grpc(grpc) => Some(grpc.port()),
                    _ => None,
                })
        })
        .unwrap_or(crate::config::DEFAULT_GRPC_PORT)
}

/// The player running on the project of `config_path`, reached, when one
/// runs; None when none does.
async fn running(config_path: &Path) -> Result<Option<Running>, DeliverError> {
    if !StateDir::of_config(config_path).player_running() {
        return Ok(None);
    }
    let address = format!("http://127.0.0.1:{}", grpc_port(config_path));
    match PlayerServiceClient::connect(address.clone()).await {
        Ok(client) => Ok(Some(Running { client })),
        Err(e) => Err(DeliverError::Io(std::io::Error::other(format!(
            "The player is running on this project, and was not reached at {address} ({e}). \
             It is reached over its gRPC controller: turn that on in its hardware profile, \
             or use its web page."
        )))),
    }
}

/// A request as this command line makes it: from a terminal, as its user.
fn request<T>(message: T) -> Request<T> {
    let mut request = Request::new(message);
    request.metadata_mut().insert(
        WHERE_KEY,
        tonic::metadata::MetadataValue::from_static("terminal"),
    );
    if let Some(user) = By::terminal().device
        && let Ok(value) = user.parse()
    {
        request.metadata_mut().insert(CLIENT_NAME_KEY, value);
    }
    request
}

/// A player's refusal, as the delivery's error it was.
fn refused(status: tonic::Status) -> DeliverError {
    let message = status.message().to_string();
    let kind = status
        .metadata()
        .get(DELIVERY_KEY)
        .and_then(|kind| kind.to_str().ok());
    match kind {
        Some("nothing") => DeliverError::Nothing(message),
        Some("refused") => DeliverError::Refused(message),
        Some("again") => DeliverError::Again(message),
        _ => DeliverError::Io(std::io::Error::other(message)),
    }
}

impl Running {
    async fn status(&mut self) -> Result<Status, DeliverError> {
        let delivery = self
            .client
            .get_delivery(request(GetDeliveryRequest {}))
            .await
            .map_err(refused)?
            .into_inner();
        Ok(from_proto(delivery))
    }
}

/// Where the rig stands, read from the player or from the files.
async fn status_of(config_path: &Path) -> Result<Status, DeliverError> {
    match running(config_path).await? {
        Some(mut player) => player.status().await,
        None => {
            let state = StateDir::of_config(config_path);
            let _lock = take::lock(&state)?;
            take::status(&state)
        }
    }
}

/// `mtrack status` for a project: where it stands with its deliveries.
pub async fn status(project: Option<&str>, json: bool) -> ! {
    let config = config_of(project);
    let result = status_of(&config).await.map(|status| Done {
        prose: prose(&status),
        json: to_json(&status),
    });
    finish(json, result)
}

/// `mtrack status -H`: the delivery of the player at `host_port`, after
/// its playback status unless `json`.
pub async fn status_at(host_port: String, json: bool) -> ! {
    let result = async {
        let mut client = PlayerServiceClient::connect(format!("http://{host_port}"))
            .await
            .map_err(|e| DeliverError::Io(std::io::Error::other(e.to_string())))?;
        let delivery = client
            .get_delivery(request(GetDeliveryRequest {}))
            .await
            .map_err(refused)?
            .into_inner();
        let status = from_proto(delivery);
        Ok(Done {
            prose: prose(&status),
            json: to_json(&status),
        })
    }
    .await;
    finish(json, result)
}

/// `mtrack take`: takes what has arrived, or with `cancel` calls off a take
/// that waits; with `wait`, blocks until a waiting take is made or called
/// off.
pub async fn take_command(project: Option<&str>, json: bool, cancel: bool, wait: bool) -> ! {
    let config = config_of(project);
    let result = async {
        let Some(mut player) = running(&config).await? else {
            if cancel {
                return Err(DeliverError::Nothing(
                    "No take is waiting, so there is nothing to cancel.".to_string(),
                ));
            }
            let state = StateDir::of_config(&config);
            let taken = {
                let _lock = take::lock(&state)?;
                take::take_locked(&state, &config, &By::terminal())?
            };
            let status = {
                let _lock = take::lock(&state)?;
                take::status(&state)?
            };
            let mut prose = vec![
                words::lines(&status)
                    .first()
                    .map(|line| line.text.clone())
                    .unwrap_or_default(),
            ];
            for (file, problem) in &taken.problems {
                prose.push(format!("  {} does not load: {problem}", file.display()));
            }
            return Ok(Done {
                prose,
                json: outcome(
                    json!({ "result": "taken", "version": taken.version, "kept": taken.kept }),
                    &status,
                ),
            });
        };
        if cancel {
            let reply = player
                .client
                .cancel_take(request(CancelTakeRequest {}))
                .await
                .map_err(refused)?
                .into_inner();
            let status = player.status().await?;
            return Ok(Done {
                prose: vec![reply.message],
                json: outcome(json!({ "result": "cancelled" }), &status),
            });
        }
        let reply = player
            .client
            .take(request(TakeRequest {}))
            .await
            .map_err(refused)?
            .into_inner();
        if !reply.waits_for_song || !wait {
            let status = player.status().await?;
            return Ok(Done {
                prose: vec![reply.message],
                json: outcome(
                    json!({
                        "result": if reply.waits_for_song { "waits" } else { "taken" },
                        "version": reply.version,
                    }),
                    &status,
                ),
            });
        }
        if !json {
            println!("{}", reply.message);
        }
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let status = player.status().await?;
            if status.waits_for_song {
                continue;
            }
            if status.plays == Some(reply.version) {
                return Ok(Done {
                    prose: vec![
                        words::lines(&status)
                            .first()
                            .map(|line| line.text.clone())
                            .unwrap_or_default(),
                    ],
                    json: outcome(
                        json!({ "result": "taken", "version": reply.version }),
                        &status,
                    ),
                });
            }
            return Err(match status.refused {
                Some(why) => DeliverError::Refused(why),
                None => DeliverError::Nothing(words::cancelled(status.plays)),
            });
        }
    }
    .await;
    finish(json, result)
}

/// `mtrack undo`: puts back what the last take replaced.
pub async fn undo(project: Option<&str>, json: bool) -> ! {
    let config = config_of(project);
    let result = async {
        let (back_to, status) = match running(&config).await? {
            Some(mut player) => {
                let reply = player
                    .client
                    .undo(request(UndoRequest {}))
                    .await
                    .map_err(refused)?
                    .into_inner();
                (reply.back_to, player.status().await?)
            }
            None => {
                let state = StateDir::of_config(&config);
                let back_to = take::undo(&state)?;
                let _lock = take::lock(&state)?;
                (back_to, take::status(&state)?)
            }
        };
        Ok(Done {
            prose: vec![words::plays(&status).unwrap_or_else(|| {
                "This rig is back on the files it had before its first take.".to_string()
            })],
            json: outcome(json!({ "result": "undone", "back_to": back_to }), &status),
        })
    }
    .await;
    finish(json, result)
}

/// `mtrack use-set-aside` and `mtrack use-rigs`: swaps `unit` with its
/// set-aside copy, to have `to`'s copy in place.
pub async fn use_copy(project: Option<&str>, unit: &str, to: Copy, json: bool) -> ! {
    let config = config_of(project);
    let result = async {
        let status = match running(&config).await? {
            Some(mut player) => {
                player
                    .client
                    .use_set_aside(request(UseSetAsideRequest {
                        unit: unit.to_string(),
                        rigs: to == Copy::Rig,
                    }))
                    .await
                    .map_err(refused)?;
                player.status().await?
            }
            None => {
                let state = StateDir::of_config(&config);
                take::swap(&state, &config, unit, to)?;
                let _lock = take::lock(&state)?;
                take::status(&state)?
            }
        };
        Ok(Done {
            prose: prose(&status),
            json: outcome(json!({ "result": "swapped", "unit": unit }), &status),
        })
    }
    .await;
    finish(json, result)
}

/// `mtrack arrivals`: what has arrived; with `open`, readies the arrivals
/// folder to be filled.
pub async fn arrivals(args: &[String], json: bool) -> ! {
    let (open, project) = match args {
        [] => (false, None),
        [one] if one == "open" => (true, None),
        [one] => (false, Some(one.as_str())),
        [first, project] if first == "open" => (true, Some(project.as_str())),
        _ => {
            eprintln!("Usage: mtrack arrivals [--json] [open] [<project>]");
            std::process::exit(2)
        }
    };
    let config = config_of(project);
    let result = async {
        if open {
            let state = StateDir::of_config(&config);
            let _lock = take::lock(&state)?;
            let project = manifest_of(&state, state.project())?;
            let opened = arrival::open(&state, &project)?;
            let folder = state.next();
            let mut prose = Vec::new();
            if let Some(version) = opened.reopened {
                prose.push(format!(
                    "v{version} had arrived, and is no longer whole: it waits for its {} again.",
                    arrival::MARKER
                ));
            }
            prose.push(if opened.copied {
                format!(
                    "{} is open. Links can't be made there, so the project's {} files were \
                     copied into it, which took {:.0} MB.",
                    folder.display(),
                    opened.files,
                    opened.bytes as f64 / 1_000_000.0
                )
            } else {
                format!(
                    "{} is open, with {} of the project's files linked into it.",
                    folder.display(),
                    opened.files
                )
            });
            prose.push(format!(
                "Copy the new version into it without --inplace, then write {} in it last.",
                arrival::MARKER
            ));
            return Ok(Done {
                prose,
                json: json!({
                    "result": "opened",
                    "path": folder.display().to_string(),
                    "files": opened.files,
                    "copied": opened.copied,
                    "copied_bytes": opened.bytes,
                    "reopened": opened.reopened,
                }),
            });
        }
        let status = status_of(&config).await?;
        let lines = words::lines(&status);
        // What has arrived, and what a take of it would do: the lines from
        // the arrival's on.
        let mut prose: Vec<String> = Vec::new();
        if status.arrived.is_some() || status.refused.is_some() {
            let first = words::plays(&status).map_or(0, |_| 1) + status.set_aside.len();
            for line in lines.into_iter().skip(first) {
                prose.push(line.text);
                for action in line.actions {
                    if let Some(command) = command_for(action.kind, action.unit.as_deref()) {
                        prose.push(format!("  {}: {command}", action.label));
                    }
                }
            }
        } else {
            prose.push(take::NOTHING_ARRIVED.to_string());
        }
        Ok(Done {
            prose,
            json: json!({
                "arrived": status.arrived,
                "would_set_aside": status.would_set_aside,
                "refused": status.refused,
                "waits_for_song": status.waits_for_song,
            }),
        })
    }
    .await;
    finish(json, result)
}
