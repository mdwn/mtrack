// Copyright (C) 2027 Michael Wilson <mike@mdwn.dev>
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
//! The delivery RPCs ([`crate::deliver`]): where the rig stands, a take, its
//! cancel and undo, and a swap of a set-aside unit. Each answers with the
//! delivery as it stands after, and a refusal says why in the words the
//! rig's surfaces use, with its kind in [`DELIVERY_KEY`] metadata.

use tonic::Status;

use crate::deliver::record::{By, Where};
use crate::deliver::take::{self, Copy, DeliverError};
use crate::deliver::words::{self, ActionKind};
use crate::player::{Player, TakeReply};
use crate::proto::player::v1::{
    CancelTakeResponse, Delivery, DeliveryAction, DeliveryArrived, DeliveryChange, DeliveryLine,
    DeliverySetAside, DeliveryStopped, DeliveryTaken, DeliveryUndo, NotNowResponse, TakeResponse,
    UndoResponse, UseSetAsideResponse,
};

/// The metadata key a refusal names its kind by: "nothing", "refused",
/// "again" or "failed", as `--json` names them, so the command line can
/// exit with the code it would have.
pub(crate) const DELIVERY_KEY: &str = "mtrack-delivery";

/// The request header a client names where it is by: "terminal" for the
/// command line, "phone" for the phone app. The web page is told by its
/// gRPC-Web, and any other client is taken for a phone.
pub(crate) const WHERE_KEY: &str = "mtrack-where";

/// The request header a client names its device or user by. Its value is
/// read as UTF-8, which is how the phone app sends it: a phone's name is
/// often not ASCII ("Moose’s iPhone"), and HTTP/2 carries the bytes as
/// they are.
pub(crate) const CLIENT_NAME_KEY: &str = "mtrack-client-name";

/// Who a request comes from, by its headers.
pub(crate) fn who(headers: &http::HeaderMap) -> By {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|value| std::str::from_utf8(value.as_bytes()).ok())
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let web = header("content-type").is_some_and(|kind| kind.starts_with("application/grpc-web"));
    let place = match header(WHERE_KEY) {
        Some("terminal") => Where::Terminal,
        Some("phone") => Where::Phone,
        _ if web => Where::Web,
        _ => Where::Phone,
    };
    By {
        place,
        device: header(CLIENT_NAME_KEY)
            .map(|name| name.chars().filter(|c| !c.is_control()).take(64).collect()),
    }
}

/// A refusal as a gRPC status.
pub(crate) fn refusal(e: DeliverError) -> Status {
    let message = e.to_string();
    let mut status = match &e {
        DeliverError::Again(_) => Status::unavailable(message),
        DeliverError::Io(_) | DeliverError::Scan(_) => Status::internal(message),
        DeliverError::Nothing(_) | DeliverError::Refused(_) => Status::failed_precondition(message),
    };
    if let Ok(kind) = e.kind().parse() {
        status.metadata_mut().insert(DELIVERY_KEY, kind);
    }
    status
}

/// A status as the wire carries it, with the rig's words for it.
pub(crate) fn to_proto(status: &take::Status) -> Delivery {
    Delivery {
        format: status.format,
        project_dir: status.project_dir.clone(),
        plays: status.plays,
        plays_source: status.plays_source.clone(),
        changed_here: status
            .changed_here
            .iter()
            .map(|changed| DeliveryChange {
                unit: changed.unit.clone(),
                r#where: changed.place.as_str().to_string(),
                device: changed.device.clone(),
                at: changed.at.clone(),
            })
            .collect(),
        arrived: status.arrived.as_ref().map(|arrived| DeliveryArrived {
            version: arrived.version,
            source: arrived.source.clone(),
            whole: arrived.whole,
            have_bytes: arrived.have_bytes,
            total_bytes: arrived.total_bytes,
            sent: arrived.sent.clone(),
            by: arrived.by.clone(),
            changes: arrived.changes.clone(),
            stopped: arrived.stopped.as_ref().map(|stopped| DeliveryStopped {
                at: stopped.at.clone(),
                cause: stopped.cause.clone(),
            }),
        }),
        set_aside: status
            .set_aside
            .iter()
            .map(|aside| DeliverySetAside {
                unit: aside.unit.clone(),
                from_version: aside.from_version,
                path: aside.path.clone(),
                copy: match aside.copy {
                    Copy::Arrival => "arrival",
                    Copy::Rig => "rig",
                }
                .to_string(),
            })
            .collect(),
        would_set_aside: status.would_set_aside.clone(),
        undo: status.undo.as_ref().map(|undo| DeliveryUndo {
            back_to: undo.back_to,
            source: undo.source.clone(),
        }),
        waits_for_song: status.waits_for_song,
        fetch_waits: status.fetch_waits,
        playing: status.playing.clone(),
        taken: status.taken.as_ref().map(|taken| DeliveryTaken {
            at: taken.at.clone(),
            r#where: taken.place.as_str().to_string(),
            device: taken.device.clone(),
        }),
        refused: status.refused.clone(),
        names: status.names.clone().into_iter().collect(),
        lines: words::lines(status)
            .into_iter()
            .map(|line| DeliveryLine {
                part: name_of(line.part),
                text: line.text,
                actions: line
                    .actions
                    .into_iter()
                    .map(|action| DeliveryAction {
                        kind: name_of(action.kind),
                        label: action.label,
                        unit: action.unit,
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// A status as the wire carried it: what the command line says of a
/// running player's delivery, as it would of one it read itself.
pub(crate) fn from_proto(delivery: Delivery) -> take::Status {
    let place = |name: &str| name.parse().unwrap_or(Where::ByHand);
    take::Status {
        format: delivery.format,
        project_dir: delivery.project_dir,
        plays: delivery.plays,
        plays_source: delivery.plays_source,
        changed_here: delivery
            .changed_here
            .into_iter()
            .map(|changed| take::ChangedHere {
                unit: changed.unit,
                place: place(&changed.r#where),
                device: changed.device,
                at: changed.at,
            })
            .collect(),
        arrived: delivery.arrived.map(|arrived| take::Arrived {
            version: arrived.version,
            source: arrived.source,
            whole: arrived.whole,
            have_bytes: arrived.have_bytes,
            total_bytes: arrived.total_bytes,
            sent: arrived.sent,
            by: arrived.by,
            changes: arrived.changes,
            stopped: arrived
                .stopped
                .map(|stopped| crate::deliver::arrival::Stopped {
                    at: stopped.at,
                    cause: stopped.cause,
                }),
        }),
        set_aside: delivery
            .set_aside
            .into_iter()
            .map(|aside| take::SetAside {
                unit: aside.unit,
                from_version: aside.from_version,
                path: aside.path,
                copy: if aside.copy == "rig" {
                    Copy::Rig
                } else {
                    Copy::Arrival
                },
            })
            .collect(),
        would_set_aside: delivery.would_set_aside,
        undo: delivery.undo.map(|undo| take::UndoTo {
            back_to: undo.back_to,
            source: undo.source,
        }),
        waits_for_song: delivery.waits_for_song,
        fetch_waits: delivery.fetch_waits,
        playing: delivery.playing,
        taken: delivery.taken.map(|taken| take::TakenAt {
            at: taken.at,
            place: place(&taken.r#where),
            device: taken.device,
        }),
        refused: delivery.refused,
        names: delivery.names.into_iter().collect(),
    }
}

/// A value's name as JSON says it: an enum's snake_case.
fn name_of<T: serde::Serialize>(value: T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|name| name.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// The line of `status` that has a button of `kind` (for `unit`, if one
/// is named), as the reply to that button says it.
fn line_with(status: &take::Status, kind: ActionKind, unit: Option<&str>) -> Option<String> {
    words::lines(status)
        .into_iter()
        .find(|line| {
            line.actions
                .iter()
                .any(|a| a.kind == kind && (unit.is_none() || a.unit.as_deref() == unit))
        })
        .map(|line| line.text)
}

pub(crate) async fn get(player: &Player) -> Result<Delivery, Status> {
    let status = player.delivery_status().await.map_err(refusal)?;
    Ok(to_proto(&status))
}

pub(crate) async fn take(player: &std::sync::Arc<Player>, by: By) -> Result<TakeResponse, Status> {
    let reply = player.take(by).await.map_err(refusal)?;
    let status = player.delivery_status().await.map_err(refusal)?;
    let (waits_for_song, version, message) = match reply {
        TakeReply::Waits { version } => (
            true,
            version,
            line_with(&status, ActionKind::Cancel, None).unwrap_or_default(),
        ),
        TakeReply::Taken(taken) => (
            false,
            taken.version,
            words::lines(&status)
                .first()
                .map(|line| line.text.clone())
                .unwrap_or_default(),
        ),
    };
    Ok(TakeResponse {
        waits_for_song,
        version,
        message,
        delivery: Some(to_proto(&status)),
    })
}

pub(crate) async fn cancel(player: &Player, by: By) -> Result<CancelTakeResponse, Status> {
    let cancelled = player.cancel_take(by).await;
    let status = player.delivery_status().await.map_err(refusal)?;
    if cancelled.is_none() {
        return Err(refusal(DeliverError::Nothing(
            "No take is waiting, so there is nothing to cancel.".to_string(),
        )));
    }
    Ok(CancelTakeResponse {
        cancelled: true,
        message: words::cancelled(status.plays),
        delivery: Some(to_proto(&status)),
    })
}

pub(crate) async fn not_now(
    player: &Player,
    by: By,
    version: u64,
) -> Result<NotNowResponse, Status> {
    if !player.not_now(by, version).await.map_err(refusal)? {
        return Err(refusal(DeliverError::Nothing(format!(
            "v{version} is not what has arrived, so Not now changes nothing."
        ))));
    }
    let status = player.delivery_status().await.map_err(refusal)?;
    Ok(NotNowResponse {
        message: words::plays(&status).unwrap_or_default(),
        delivery: Some(to_proto(&status)),
    })
}

pub(crate) async fn undo(player: &std::sync::Arc<Player>) -> Result<UndoResponse, Status> {
    let back_to = player.undo_take().await.map_err(refusal)?;
    let status = player.delivery_status().await.map_err(refusal)?;
    Ok(UndoResponse {
        back_to,
        message: words::plays(&status).unwrap_or_default(),
        delivery: Some(to_proto(&status)),
    })
}

pub(crate) async fn use_set_aside(
    player: &std::sync::Arc<Player>,
    unit: String,
    rigs: bool,
) -> Result<UseSetAsideResponse, Status> {
    let to = if rigs { Copy::Rig } else { Copy::Arrival };
    let swapped = player.use_set_aside(unit, to).await.map_err(refusal)?;
    let status = player.delivery_status().await.map_err(refusal)?;
    // The line about the unit now says the swap's outcome, with the button
    // that takes it back.
    let back = if rigs {
        ActionKind::UseSetAside
    } else {
        ActionKind::UseRigs
    };
    Ok(UseSetAsideResponse {
        message: line_with(&status, back, Some(&swapped.unit)).unwrap_or_default(),
        delivery: Some(to_proto(&status)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &str)]) -> http::HeaderMap {
        let mut headers = http::HeaderMap::new();
        for (name, value) in pairs {
            headers.insert(*name, value.parse().unwrap());
        }
        headers
    }

    #[test]
    fn a_request_says_where_it_comes_from() {
        let web = who(&headers(&[("content-type", "application/grpc-web+proto")]));
        assert_eq!(web, By::new(Where::Web));
        let phone = who(&headers(&[
            ("content-type", "application/grpc"),
            (CLIENT_NAME_KEY, "Moose's iPhone"),
        ]));
        assert_eq!(phone.place, Where::Phone);
        assert_eq!(phone.device.as_deref(), Some("Moose's iPhone"));
        let terminal = who(&headers(&[
            ("content-type", "application/grpc"),
            (WHERE_KEY, "terminal"),
            (CLIENT_NAME_KEY, "pi"),
        ]));
        assert_eq!(terminal.place, Where::Terminal);
        // A name is cut to a length a sentence can carry.
        let long = "x".repeat(200);
        let named = who(&headers(&[(CLIENT_NAME_KEY, long.as_str())]));
        assert_eq!(named.device.map(|name| name.len()), Some(64));
    }

    #[test]
    fn a_name_that_is_not_ascii_is_kept() {
        // As the phone app sends it: the name's UTF-8 bytes, as they are.
        let mut map = http::HeaderMap::new();
        let name = "Zoë’s Pixel";
        map.insert(
            CLIENT_NAME_KEY,
            http::HeaderValue::from_bytes(name.as_bytes()).unwrap(),
        );
        assert_eq!(who(&map).device.as_deref(), Some(name));
        // Bytes that are not UTF-8 name nobody.
        map.insert(
            CLIENT_NAME_KEY,
            http::HeaderValue::from_bytes(&[b'M', 0xff, b'M']).unwrap(),
        );
        assert_eq!(who(&map).device, None);
    }

    #[test]
    fn a_refusal_carries_its_kind() {
        let status = refusal(DeliverError::Nothing("Nothing.".into()));
        assert_eq!(status.code(), tonic::Code::FailedPrecondition);
        assert_eq!(status.metadata().get(DELIVERY_KEY).unwrap(), "nothing");
        let status = refusal(DeliverError::Again("Again.".into()));
        assert_eq!(status.code(), tonic::Code::Unavailable);
    }
}
