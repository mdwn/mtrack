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

use std::{
    error::Error,
    net::{AddrParseError, Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::Arc,
    time::Duration,
};

use rosc::{
    OscMessage, OscPacket, OscType,
    address::{Matcher, OscAddress},
};
use tokio::{
    net::UdpSocket,
    select,
    sync::{
        Mutex,
        mpsc::{self, Receiver, Sender},
    },
    task::JoinHandle,
};
use tracing::{Instrument, Level, error, info, span};

use super::{AbortOnDrop, TransportAction, TransportBindings};
use crate::{config, player::Player, util};

/// How often the status is broadcast to the OSC clients.
const BROADCAST_SLEEP_DURATION: Duration = Duration::from_millis(500);

/// Player status strings.
const STATUS_STOPPED: &str = "Stopped";
const STATUS_PLAYING: &str = "Playing";

/// Recognized OSC command actions: the transport actions every controller
/// has, and those with an argument or a meaning OSC alone carries.
#[derive(Debug, PartialEq)]
enum OscAction {
    Transport(TransportAction),
    Pause,
    StopSamples,
    LoopSection,
    Seek,
    SeekToSection,
    SetTrackGain,
    Unrecognized,
}

/// A controller that controls a player using OSC.
pub struct Driver {
    /// The player.
    player: Arc<Player>,
    /// The socket address to host the OSC server on.
    addr: SocketAddr,
    /// The addresses to broadcast OSC status to.
    broadcast_addresses: Vec<SocketAddr>,
    /// OSC events.
    osc_events: Arc<OscEvents>,
    /// Where its socket is bound, once it is.
    bound: super::BoundAddr,
}

pub(super) struct OscEvents {
    /// The OSC address for each transport action.
    transport: TransportBindings<Matcher>,
    /// The OSC address to pause playback while preserving position.
    pause: Matcher,
    /// The OSC address to look for to stop all triggered samples.
    stop_samples: Matcher,
    /// The OSC address to loop a specific section by name.
    loop_section: Matcher,
    /// The OSC address to seek to a position (numeric seconds argument).
    seek: Matcher,
    /// The OSC address to seek to the start of a named section.
    seek_section: Matcher,
    /// The OSC address pattern to set an output track's gain in dB.
    track_gain: Matcher,
    /// The raw track gain pattern; the `*` segment carries the track name and
    /// is substituted for gain feedback broadcasts.
    track_gain_pattern: String,
    /// The OSC address to use to broadcast the player status.
    status: String,
    /// The OSC address to use to broadcast the audio output's health verdict.
    audio_health: String,
    /// The OSC address to use to broadcast the current playlist.
    playlist_current: String,
    /// The OSC address to use to broadcast the currently playing song.
    playlist_current_song: String,
    /// The OSC address to use to broadcast the currently playing song elapsed time.
    playlist_current_song_elapsed: String,
    /// The OSC address to broadcast numeric progress and section boundaries.
    timeline: String,
}

impl OscEvents {
    /// The addresses `config` sets.
    pub(super) fn new(config: &config::OscController) -> Result<OscEvents, Box<dyn Error>> {
        Ok(OscEvents {
            transport: TransportBindings::new(|action| {
                Ok(Some(Matcher::new(osc_address_for(config, action))?))
            })?,
            pause: Matcher::new(config.pause())?,
            stop_samples: Matcher::new(config.stop_samples())?,
            loop_section: Matcher::new(config.loop_section())?,
            seek: Matcher::new(config.seek())?,
            seek_section: Matcher::new(config.seek_section())?,
            track_gain: Matcher::new(config.track_gain())?,
            track_gain_pattern: config.track_gain().to_string(),
            status: config.status().to_string(),
            audio_health: config.audio_health().to_string(),
            playlist_current: config.playlist_current().to_string(),
            playlist_current_song: config.playlist_current_song().to_string(),
            playlist_current_song_elapsed: config.playlist_current_song_elapsed().to_string(),
            timeline: config.timeline().to_string(),
        })
    }
}

/// The OSC address `config` binds to `action`.
fn osc_address_for(config: &config::OscController, action: TransportAction) -> &str {
    use crate::dmx::engine::AmbientMode;
    match action {
        TransportAction::Play => config.play(),
        TransportAction::Prev => config.prev(),
        TransportAction::Next => config.next(),
        TransportAction::Stop => config.stop(),
        TransportAction::AllSongs => config.all_songs(),
        TransportAction::Playlist => config.playlist(),
        TransportAction::SectionAck => config.section_ack(),
        TransportAction::StopSectionLoop => config.stop_section_loop(),
        TransportAction::AmbientMode(AmbientMode::On) => config.ambient_on(),
        TransportAction::AmbientMode(AmbientMode::Off) => config.ambient_off(),
        TransportAction::AmbientMode(AmbientMode::Auto) => config.ambient_auto(),
        TransportAction::CancelAutoPlay => config.cancel_auto_play(),
    }
}

impl Driver {
    pub fn new(
        config: Box<config::OscController>,
        player: Arc<Player>,
    ) -> Result<Arc<Self>, Box<dyn Error>> {
        let addr: SocketAddr =
            SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, config.port()));
        let broadcast_addresses: Vec<SocketAddr> = config
            .broadcast_addresses()
            .iter()
            .map(|addr| addr.parse())
            .collect::<Result<Vec<SocketAddr>, AddrParseError>>()?;

        Ok(Arc::new(Driver {
            player,
            addr,
            broadcast_addresses,
            osc_events: Arc::new(OscEvents::new(&config)?),
            bound: super::BoundAddr::new(),
        }))
    }
}

impl super::Driver for Driver {
    fn bound_addr(&self) -> Option<super::BoundAddr> {
        Some(self.bound.clone())
    }

    fn monitor_events(&self) -> JoinHandle<Result<(), std::io::Error>> {
        let addr = self.addr;
        let broadcast_addresses = self.broadcast_addresses.clone();
        let player = self.player.clone();
        let osc_events = self.osc_events.clone();
        let bound = self.bound.clone();

        // The span is attached to the task, not entered: an entered guard
        // held across an await stays on the worker thread while the task is
        // parked, labelling whatever else runs there (MCP and web UI
        // actions) "OSC Driver".
        let span = span!(Level::INFO, "OSC Driver");
        tokio::spawn(
            async move {
                info!("OSC driver started.");
                let socket = UdpSocket::bind(addr).await?;

                // We're allowed to send broadcast messages.
                socket.set_broadcast(true)?;
                for broadcast_addr in broadcast_addresses.iter() {
                    let ip = broadcast_addr.ip();
                    if ip.is_multicast() {
                        match ip {
                            std::net::IpAddr::V4(ipv4_addr) => {
                                socket.join_multicast_v4(ipv4_addr, Ipv4Addr::UNSPECIFIED)?
                            }
                            std::net::IpAddr::V6(ipv6_addr) => {
                                socket.join_multicast_v6(&ipv6_addr, 0)?
                            }
                        }
                    }
                }
                // Datagrams queue on the socket from here on.
                bound.set(socket.local_addr()?);
                let (rx_sender, mut rx_receiver) = mpsc::channel::<(SocketAddr, OscPacket)>(10);
                let (tx_sender, tx_receiver) = mpsc::channel::<OscPacket>(10);
                let connected_clients: Arc<Mutex<Clients>> =
                    Arc::new(Mutex::new(Clients::default()));

                let _udp_task = AbortOnDrop(tokio::spawn(
                    Self::handle_udp_comms(
                        socket,
                        broadcast_addresses,
                        connected_clients.clone(),
                        rx_sender,
                        tx_receiver,
                    )
                    .in_current_span(),
                ));

                // Start the broadcast async task.
                let _broadcast_task = {
                    let player = player.clone();
                    let tx_sender = tx_sender.clone();
                    let osc_events = osc_events.clone();

                    info!("Starting broadcast loop");
                    AbortOnDrop(tokio::spawn(
                        async move {
                            loop {
                                if let Err(e) =
                                    Self::broadcast(&player, &osc_events, &tx_sender).await
                                {
                                    error!(err = e, "Error broadcasting player status");
                                }
                                tokio::time::sleep(BROADCAST_SLEEP_DURATION).await;
                            }
                        }
                        .in_current_span(),
                    ))
                };

                loop {
                    let packet = rx_receiver.recv().await;
                    let tx_sender = tx_sender.clone();

                    if let Some((sender, packet)) = packet {
                        // A bad packet (a malformed address, say) is one client's
                        // mistake, so log it and carry on. Ending here would take
                        // OSC control away from everyone until a restart.
                        let recognized =
                            match Self::handle_packet(&player, &osc_events, &packet).await {
                                Ok(recognized) => recognized,
                                Err(e) => {
                                    error!(err = e, "Error handling OSC packet");
                                    false
                                }
                            };
                        // A sender is answered once it has sent a message
                        // the player acts on: a datagram that is not OSC,
                        // or OSC to an address it does not know, earns it
                        // nothing (nor a place among the clients answered).
                        if recognized {
                            connected_clients
                                .lock()
                                .await
                                .heard(sender, std::time::Instant::now());
                        }
                        if recognized
                            && let Err(e) = Self::broadcast(&player, &osc_events, &tx_sender).await
                        {
                            error!(err = e, "Error broadcasting player status");
                        };
                    }
                }
            }
            .instrument(span),
        )
    }
}

/// How many senders the player answers at once: a show's control surfaces,
/// with room to spare. Past it, the one heard from longest ago is dropped.
const MAX_CLIENTS: usize = 16;

/// The senders the player answers: each one that sent it an OSC message it
/// could read, and when it last did. Bounded, so a stream of datagrams from
/// changing addresses on a shared stage network cannot grow it, or the
/// status traffic sent to it, without end.
#[derive(Default)]
pub(super) struct Clients {
    heard: std::collections::HashMap<SocketAddr, std::time::Instant>,
}

impl Clients {
    /// Notes `addr` as heard from now, dropping the one heard from longest
    /// ago if the set is full.
    fn heard(&mut self, addr: SocketAddr, now: std::time::Instant) {
        if !self.heard.contains_key(&addr)
            && self.heard.len() >= MAX_CLIENTS
            && let Some(oldest) = self
                .heard
                .iter()
                .min_by_key(|(_, at)| **at)
                .map(|(addr, _)| *addr)
        {
            self.heard.remove(&oldest);
        }
        self.heard.insert(addr, now);
    }

    fn iter(&self) -> impl Iterator<Item = &SocketAddr> {
        self.heard.keys()
    }

    #[cfg(test)]
    pub(super) fn contains(&self, addr: &SocketAddr) -> bool {
        self.heard.contains_key(addr)
    }
}

impl Driver {
    /// Handles UDP sending/receiving.
    pub(super) async fn handle_udp_comms(
        socket: UdpSocket,
        broadcast_addresses: Vec<SocketAddr>,
        connected_clients: Arc<Mutex<Clients>>,
        rx_sender: Sender<(SocketAddr, OscPacket)>,
        mut tx_receiver: Receiver<OscPacket>,
    ) {
        let mut buf = [0u8; rosc::decoder::MTU];

        // Handle all UDP communication in this loop. We want to be pretty resilient here,
        // as we don't want the program to fail if we run into spurious errors.
        loop {
            select! {
                result = socket.recv_from(&mut buf) => {
                    match result {
                        Ok((size, sender_addr)) => {
                            match rosc::decoder::decode_udp(&buf[..size]) {
                                Ok((_, packet)) => {
                                    // Keep sending while waiting for room in the
                                    // receive queue. The main loop drains that
                                    // queue, but it can itself be waiting for room
                                    // in the send queue to broadcast status, which
                                    // only this task drains: waiting here alone
                                    // would deadlock the driver during a burst.
                                    let forward = rx_sender.send((sender_addr, packet));
                                    tokio::pin!(forward);
                                    loop {
                                        select! {
                                            result = &mut forward => {
                                                if let Err(e) = result {
                                                    error!(err = e.to_string(), "Error sending packet on channel.");
                                                }
                                                break;
                                            }
                                            Some(packet) = tx_receiver.recv() => {
                                                Self::send_packet(&socket, &broadcast_addresses, &connected_clients, &packet).await;
                                            }
                                        }
                                    }
                                }
                                Err(e) => error!(err = e.to_string(), "Error decoding OSC message"),
                            }
                        },
                        Err(e) => error!(err = e.to_string(), "Error receiving UDP."),
                    }
                }
                packet = tx_receiver.recv() => {
                    if let Some(packet) = packet {
                        Self::send_packet(&socket, &broadcast_addresses, &connected_clients, &packet).await;
                    }
                }
            };
        }
    }

    /// Sends one packet to the broadcast addresses and every connected client.
    async fn send_packet(
        socket: &UdpSocket,
        broadcast_addresses: &[SocketAddr],
        connected_clients: &Mutex<Clients>,
        packet: &OscPacket,
    ) {
        match rosc::encoder::encode(packet) {
            Ok(buf) => {
                // Send to configured broadcast addresses
                for addr in broadcast_addresses.iter() {
                    if let Err(e) = socket.send_to(&buf, addr).await {
                        error!(err = e.to_string(), "Error sending UDP data.");
                    }
                }
                // Send to all connected clients
                let clients = connected_clients.lock().await;
                for addr in clients.iter() {
                    if let Err(e) = socket.send_to(&buf, addr).await {
                        error!(err = e.to_string(), "Error sending UDP data to client.");
                    }
                }
            }
            Err(e) => error!(err = e.to_string(), "Error encoding OSC message"),
        };
    }

    /// Broadcasts various information to OSC clients.
    pub(super) async fn broadcast(
        player: &Arc<Player>,
        osc_events: &Arc<OscEvents>,
        tx_sender: &Sender<OscPacket>,
    ) -> Result<(), Box<dyn Error>> {
        // The player's one status, as every surface reads it.
        let status = player.playback_status().await;
        let Some(song) = status.current_song else {
            return Ok(());
        };
        let summary = song.summary();
        let elapsed_duration = status.elapsed?.unwrap_or_default();
        let status_string = if status.playing {
            STATUS_PLAYING
        } else {
            STATUS_STOPPED
        };
        let duration_string = format!(
            "{}/{}",
            util::duration_minutes_seconds(elapsed_duration),
            util::duration_minutes_seconds(summary.duration)
        );
        let playlist_songs: Vec<String> = status.playlist.songs().to_vec();
        let audio_health = status.audio_health.as_ref().map(|h| h.status.as_str());

        let mut packets = build_broadcast_packets(
            osc_events,
            &summary.name,
            status_string,
            &duration_string,
            &playlist_songs,
            audio_health,
        );

        let section_timings = song
            .sections()
            .iter()
            .filter_map(|section| {
                song.resolve_section(&section.name)
                    .map(|(start, end)| SectionTiming {
                        name: section.name.clone(),
                        start_seconds: start.as_secs_f64(),
                        end_seconds: end.as_secs_f64(),
                    })
            })
            .collect::<Vec<_>>();
        packets.push(build_timeline_packet(
            &osc_events.timeline,
            elapsed_duration.as_secs_f64(),
            summary.duration.as_secs_f64(),
            &section_timings,
        ));

        // Per-track gain feedback (motorized faders / TouchOSC). Tracks whose
        // names can't form a valid OSC address segment are skipped.
        if let Some(gains) = player.get_track_gains() {
            for (name, gain_db) in gains {
                if !osc_addressable(&name) {
                    continue;
                }
                packets.push(OscPacket::Message(OscMessage {
                    addr: osc_events.track_gain_pattern.replacen('*', &name, 1),
                    args: vec![OscType::Float(gain_db)],
                }));
            }
        }

        // The UDP task keeps draining the send queue even while it waits to
        // hand the main loop an incoming packet, so waiting for room here
        // cannot deadlock, and every packet of the broadcast goes out.
        for packet in packets {
            tx_sender.send(packet).await?;
        }

        Ok(())
    }

    /// Handles incoming OSC packets. Meant for responding to things like player
    /// commands (play, previous, next, stop).
    pub(super) async fn handle_packet(
        player: &Arc<Player>,
        osc_events: &Arc<OscEvents>,
        packet: &OscPacket,
    ) -> Result<bool, Box<dyn Error>> {
        match packet {
            OscPacket::Message(osc_message) => {
                Box::pin(Self::handle_message(player, osc_events, osc_message)).await
            }
            OscPacket::Bundle(osc_bundle) => {
                let mut recognized_event = false;
                for packet in &osc_bundle.content {
                    recognized_event = recognized_event
                        || Box::pin(Self::handle_packet(player, osc_events, packet)).await?;
                }

                Ok(recognized_event)
            }
        }
    }

    /// Handles individual OSC messages.
    pub(super) async fn handle_message(
        player: &Arc<Player>,
        osc_events: &Arc<OscEvents>,
        msg: &OscMessage,
    ) -> Result<bool, Box<dyn Error>> {
        let action = classify_message(osc_events, &msg.addr)?;
        match action {
            OscAction::Transport(action) => action.run(player).await,
            OscAction::Pause => {
                if let Err(e) = player.pause().await {
                    error!(err = e.as_ref(), "Failed to pause song: {}", e);
                }
            }
            OscAction::StopSamples => player.stop_samples(),
            OscAction::LoopSection => {
                // Extract section name from OSC message string argument.
                let section_name = msg
                    .args
                    .first()
                    .and_then(|arg| match arg {
                        OscType::String(s) => Some(s.as_str()),
                        _ => None,
                    })
                    .unwrap_or("");
                if section_name.is_empty() {
                    error!("loop_section OSC message missing section name argument");
                } else {
                    if let Err(e) = player.loop_section(section_name).await {
                        error!("Failed to loop section '{}': {}", section_name, e);
                    }
                }
            }
            OscAction::Seek => {
                // Accept any numeric OSC type as seconds.
                let seconds = msg.args.first().and_then(|arg| match arg {
                    OscType::Float(f) => Some(*f as f64),
                    OscType::Double(d) => Some(*d),
                    OscType::Int(i) => Some(*i as f64),
                    _ => None,
                });
                // A number too large for a duration is turned down with the
                // rest: converting it panicked, and took the receive loop
                // with it.
                match seconds.and_then(|s| crate::util::duration_from_secs(s).map(|d| (s, d))) {
                    Some((seconds, position)) => {
                        if let Err(e) = player.seek_to(position).await {
                            error!("Failed to seek to {}s: {}", seconds, e);
                        }
                    }
                    _ => error!("seek OSC message missing valid numeric seconds argument"),
                }
            }
            OscAction::SeekToSection => {
                let section_name = msg
                    .args
                    .first()
                    .and_then(|arg| match arg {
                        OscType::String(s) => Some(s.as_str()),
                        _ => None,
                    })
                    .unwrap_or("");
                if section_name.is_empty() {
                    error!("seek_section OSC message missing section name argument");
                } else {
                    if let Err(e) = player.seek_to_section(section_name).await {
                        error!("Failed to seek to section '{}': {}", section_name, e);
                    }
                }
            }
            OscAction::SetTrackGain => {
                let track = extract_track_name(&osc_events.track_gain_pattern, &msg.addr);
                // Accept any numeric OSC type as dB for controller compatibility.
                let gain_db = msg.args.first().and_then(|arg| match arg {
                    OscType::Float(f) => Some(*f),
                    OscType::Double(d) => Some(*d as f32),
                    OscType::Int(i) => Some(*i as f32),
                    _ => None,
                });
                match (track, gain_db) {
                    (Some(track), Some(gain_db)) => {
                        if let Err(e) = player.set_track_gain(&track, gain_db) {
                            error!("Failed to set gain for track '{}': {}", track, e);
                        }
                    }
                    (None, _) => error!(
                        addr = msg.addr,
                        "track_gain OSC message: could not extract track name"
                    ),
                    (_, None) => {
                        error!("track_gain OSC message missing numeric gain argument")
                    }
                }
            }
            OscAction::Unrecognized => return Ok(false),
        }
        Ok(true)
    }
}

/// Classifies an OSC address against the configured event matchers.
fn classify_message(osc_events: &OscEvents, addr: &str) -> Result<OscAction, Box<dyn Error>> {
    let address = OscAddress::new(addr.to_string())?;
    if let Some(action) = osc_events
        .transport
        .classify(|matcher| matcher.match_address(&address))
    {
        Ok(OscAction::Transport(action))
    } else if osc_events.pause.match_address(&address) {
        Ok(OscAction::Pause)
    } else if osc_events.stop_samples.match_address(&address) {
        Ok(OscAction::StopSamples)
    } else if osc_events.loop_section.match_address(&address) {
        Ok(OscAction::LoopSection)
    } else if osc_events.seek.match_address(&address) {
        Ok(OscAction::Seek)
    } else if osc_events.seek_section.match_address(&address) {
        Ok(OscAction::SeekToSection)
    } else if osc_events.track_gain.match_address(&address) {
        Ok(OscAction::SetTrackGain)
    } else {
        Ok(OscAction::Unrecognized)
    }
}

/// Extracts the track name from an OSC address by structurally diffing it
/// against the configured pattern: the single wildcard segment in the
/// pattern carries the track name. Returns None if the shapes don't line up
/// or the pattern has no (or more than one) wildcard segment.
///
/// Note: track names containing `/`, spaces, or OSC pattern metacharacters
/// cannot be addressed this way.
fn extract_track_name(pattern: &str, addr: &str) -> Option<String> {
    let pattern_segments: Vec<&str> = pattern.split('/').collect();
    let addr_segments: Vec<&str> = addr.split('/').collect();
    if pattern_segments.len() != addr_segments.len() {
        return None;
    }

    let mut name = None;
    for (pattern_segment, addr_segment) in pattern_segments.iter().zip(addr_segments.iter()) {
        if pattern_segment.contains(['*', '?', '[', '{']) {
            if name.is_some() {
                return None;
            }
            name = Some(addr_segment.to_string());
        } else if pattern_segment != addr_segment {
            return None;
        }
    }
    name
}

/// Whether a track name can appear as a single OSC address segment.
fn osc_addressable(name: &str) -> bool {
    !name.is_empty()
        && !name.chars().any(|c| {
            c.is_whitespace() || matches!(c, '/' | '#' | '*' | ',' | '?' | '[' | ']' | '{' | '}')
        })
}

/// Formats a playlist's song list with 1-based numbering.
fn format_playlist_content(songs: &[String]) -> String {
    songs
        .iter()
        .enumerate()
        .map(|(i, song)| format!("{}. {}", i + 1, song))
        .collect::<Vec<String>>()
        .join("\n")
}

#[derive(Debug, PartialEq)]
struct SectionTiming {
    name: String,
    start_seconds: f64,
    end_seconds: f64,
}

/// Builds one compact, self-describing timeline packet for remote surfaces.
///
/// Arguments are elapsed seconds, total duration seconds, followed by repeating
/// `(section name, start seconds, end seconds)` triples. Keeping this numeric
/// avoids forcing controllers to parse the legacy `m:ss/m:ss` display string.
fn build_timeline_packet(
    address: &str,
    elapsed_seconds: f64,
    duration_seconds: f64,
    sections: &[SectionTiming],
) -> OscPacket {
    let mut args = vec![
        OscType::Double(elapsed_seconds),
        OscType::Double(duration_seconds),
    ];
    for section in sections {
        args.push(OscType::String(section.name.clone()));
        args.push(OscType::Double(section.start_seconds));
        args.push(OscType::Double(section.end_seconds));
    }
    OscPacket::Message(OscMessage {
        addr: address.to_string(),
        args,
    })
}

/// Builds the set of broadcast OSC packets from player state data.
fn build_broadcast_packets(
    osc_events: &OscEvents,
    song_name: &str,
    status: &str,
    duration_string: &str,
    playlist_songs: &[String],
    audio_health: Option<&str>,
) -> Vec<OscPacket> {
    let mut packets = vec![
        OscPacket::Message(OscMessage {
            addr: osc_events.playlist_current_song.clone(),
            args: vec![OscType::String(song_name.to_string())],
        }),
        OscPacket::Message(OscMessage {
            addr: osc_events.status.clone(),
            args: vec![OscType::String(status.to_string())],
        }),
        OscPacket::Message(OscMessage {
            addr: osc_events.playlist_current_song_elapsed.clone(),
            args: vec![OscType::String(duration_string.to_string())],
        }),
        OscPacket::Message(OscMessage {
            addr: osc_events.playlist_current.clone(),
            args: vec![OscType::String(format_playlist_content(playlist_songs))],
        }),
    ];

    // Only when a device can report. A surface that shows nothing is clearer
    // than one showing a health verdict invented for a rig with no audio.
    if let Some(health) = audio_health {
        packets.push(OscPacket::Message(OscMessage {
            addr: osc_events.audio_health.clone(),
            args: vec![OscType::String(health.to_string())],
        }));
    }

    packets
}

#[cfg(test)]
mod docs_test {
    use super::{MAX_CLIENTS, STATUS_PLAYING, STATUS_STOPPED};

    /// The docs state how many senders the player answers as the code has it.
    #[test]
    fn the_docs_state_how_many_senders_are_answered() {
        let osc = include_str!("../../docs/src/interfaces/osc.md");
        let stated = format!("up to {MAX_CLIENTS} of them");
        assert!(
            osc.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains(&stated),
            "osc.md does not say \"{stated}\""
        );
    }

    /// The docs name the two status strings the player sends, and nothing
    /// else as the status message's argument.
    #[test]
    fn the_docs_state_the_status_strings() {
        let osc = include_str!("../../docs/src/interfaces/osc.md");
        let row = osc
            .lines()
            .find(|l| l.starts_with("| `status` |"))
            .expect("osc.md documents status");
        assert!(
            row.ends_with(&format!(
                "| `{STATUS_PLAYING}` or `{STATUS_STOPPED}` (`string`). |"
            )),
            "{row}"
        );
        let config = include_str!("../../docs/src/configuration/player-config.md");
        let comment = config
            .split("\n\n")
            .find(|block| block.contains("status: /mtrack/status"))
            .expect("player-config.md shows status");
        assert!(
            comment.contains(&format!(
                "\"{STATUS_PLAYING}\" or\n  # \"{STATUS_STOPPED}\""
            )),
            "{comment}"
        );
    }
}

#[cfg(test)]
mod test {
    use std::{collections::HashMap, error::Error, net::SocketAddr, sync::Arc, time::Duration};

    use rosc::{OscMessage, OscPacket, OscType};
    use tokio::{net::UdpSocket, sync::mpsc, time::timeout};

    use crate::{
        config,
        controller::TransportAction,
        controller::osc::{Clients, Driver, MAX_CLIENTS, STATUS_PLAYING, STATUS_STOPPED},
        testutil::{eventually, eventually_async},
    };

    use super::Player;

    #[test]
    fn the_clients_answered_are_bounded_and_the_oldest_goes() {
        let mut clients = Clients::default();
        let start = std::time::Instant::now();
        let addr = |port: u16| SocketAddr::from(([10, 0, 0, 1], port));
        for port in 0..(MAX_CLIENTS as u16 + 10) {
            clients.heard(addr(port), start + Duration::from_millis(u64::from(port)));
        }
        assert_eq!(clients.iter().count(), MAX_CLIENTS);
        assert!(!clients.contains(&addr(0)), "the oldest went");
        assert!(clients.contains(&addr(MAX_CLIENTS as u16 + 9)));
        // One heard again stays, however early it first came.
        clients.heard(addr(10), start + Duration::from_secs(60));
        clients.heard(addr(1000), start + Duration::from_secs(61));
        assert!(clients.contains(&addr(10)));
    }

    #[tokio::test]
    async fn a_datagram_that_is_not_osc_earns_no_answer() -> Result<(), Box<dyn Error>> {
        let server = UdpSocket::bind("127.0.0.1:0").await?;
        let server_addr = server.local_addr()?;
        let stranger = UdpSocket::bind("127.0.0.1:0").await?;
        let stranger_addr = stranger.local_addr()?;
        let (rx_sender, _rx_receiver) = mpsc::channel::<(SocketAddr, OscPacket)>(10);
        let (_tx_sender, tx_receiver) = mpsc::channel::<OscPacket>(10);
        let clients: Arc<tokio::sync::Mutex<Clients>> = Arc::default();
        let task = tokio::spawn(Driver::handle_udp_comms(
            server,
            vec![],
            clients.clone(),
            rx_sender,
            tx_receiver,
        ));
        stranger.send_to(b"not osc at all", server_addr).await?;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!clients.lock().await.contains(&stranger_addr));
        task.abort();
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_osc() -> Result<(), Box<dyn Error>> {
        let player = crate::testutil::player::assets_player()
            .midi("mock-midi-device")
            .build()?;
        player.await_hardware_ready().await;
        let binding = player
            .audio_device()
            .expect("audio device should be present");
        let device = binding.to_mock()?;

        let driver = Driver::new(Box::new(config::OscController::new()), player.clone())?;
        let next = driver
            .osc_events
            .transport
            .event(TransportAction::Next)
            .expect("bound")
            .pattern
            .clone();
        let prev = driver
            .osc_events
            .transport
            .event(TransportAction::Prev)
            .expect("bound")
            .pattern
            .clone();
        let play = driver
            .osc_events
            .transport
            .event(TransportAction::Play)
            .expect("bound")
            .pattern
            .clone();
        let stop = driver
            .osc_events
            .transport
            .event(TransportAction::Stop)
            .expect("bound")
            .pattern
            .clone();
        let all_songs = driver
            .osc_events
            .transport
            .event(TransportAction::AllSongs)
            .expect("bound")
            .pattern
            .clone();
        let playlist = driver
            .osc_events
            .transport
            .event(TransportAction::Playlist)
            .expect("bound")
            .pattern
            .clone();

        let osc_packet = |address| async {
            let packet = osc_event(address);
            Driver::handle_packet(&player, &driver.osc_events, &packet).await
        };

        // Direct the player.
        println!("Playlist -> Song 1");
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 1");

        osc_packet(next.clone()).await?;
        println!("Playlist -> Song 3");
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 3");

        osc_packet(prev.clone()).await?;
        println!("Playlist -> Song 1");
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 1");

        println!("Switch to AllSongs");
        osc_packet(all_songs.clone()).await?;
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 1");

        osc_packet(next.clone()).await?;
        println!("AllSongs -> Song 10");
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 10");

        osc_packet(next.clone()).await?;
        println!("AllSongs -> Song 2");
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 2");

        osc_packet(next.clone()).await?;
        println!("AllSongs -> Song 3");
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 3");

        osc_packet(playlist.clone()).await?;
        println!("Switch to Playlist");
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 1");

        osc_packet(next.clone()).await?;
        println!("Playlist -> Song 3");
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 3");

        osc_packet(play.clone()).await?;

        // Playlist should have moved to next song.
        eventually(
            || player.get_playlist().current().unwrap().name() == "Song 5",
            format!(
                "Song never moved to next, on song {}",
                player.get_playlist().current().unwrap().name()
            )
            .as_str(),
        );

        // Play a song and cancel it.
        osc_packet(play.clone()).await?;
        println!("Play Song 5.");
        eventually(|| device.is_playing(), "Song never started playing");

        let (tx_sender, mut tx_receiver) = mpsc::channel::<OscPacket>(10);
        Driver::broadcast(&player, &driver.osc_events, &tx_sender).await?;

        let mut buf: Vec<OscPacket> = Vec::new();
        tx_receiver.recv_many(&mut buf, 10).await;

        assert_eq!(
            buf[1],
            OscPacket::Message(OscMessage {
                addr: driver.osc_events.status.clone(),
                args: vec![OscType::String(STATUS_PLAYING.to_string())],
            })
        );

        osc_packet(stop.clone()).await?;
        eventually(|| !device.is_playing(), "Song never stopped playing");

        // Wait for player's internal state to update as well
        eventually_async(
            || async { !player.is_playing().await },
            "Player state never updated to stopped",
        )
        .await;

        // Player should not have moved to the next song.
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 5");

        Driver::broadcast(&player, &driver.osc_events, &tx_sender).await?;

        let mut buf: Vec<OscPacket> = Vec::new();
        tx_receiver.recv_many(&mut buf, 10).await;

        assert_eq!(buf.len(), 5);
        assert_eq!(
            buf[0],
            OscPacket::Message(OscMessage {
                addr: driver.osc_events.playlist_current_song.clone(),
                args: vec![OscType::String("Song 5".to_string())],
            })
        );
        assert_eq!(
            buf[1],
            OscPacket::Message(OscMessage {
                addr: driver.osc_events.status.clone(),
                args: vec![OscType::String(STATUS_STOPPED.to_string())],
            })
        );
        assert_eq!(
            buf[2],
            OscPacket::Message(OscMessage {
                addr: driver.osc_events.playlist_current_song_elapsed.clone(),
                args: vec![OscType::String("0:00/0:20".to_string())],
            })
        );
        assert_eq!(
            buf[3],
            OscPacket::Message(OscMessage {
                addr: driver.osc_events.playlist_current.clone(),
                args: vec![OscType::String(
                    "1. Song 1\n2. Song 3\n3. Song 5\n4. Song 7\n5. Song 9".to_string()
                )],
            })
        );
        assert_eq!(
            buf[4],
            OscPacket::Message(OscMessage {
                addr: driver.osc_events.timeline.clone(),
                args: vec![OscType::Double(0.0), OscType::Double(20.0)],
            })
        );

        Ok(())
    }

    fn osc_event(addr: String) -> OscPacket {
        OscPacket::Message(OscMessage { addr, args: vec![] })
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_osc_client_tracking() -> Result<(), Box<dyn Error>> {
        // Set up a player (not used directly, but needed for Driver initialization)
        let player = crate::testutil::player::assets_player()
            .midi("mock-midi-device")
            .build()?;
        player.await_hardware_ready().await;
        let _player = player;

        // Test the client tracking by directly testing the handle_udp_comms logic
        // with a controlled setup

        // Create test UDP sockets
        let server_socket = UdpSocket::bind("127.0.0.1:0").await?;
        let server_addr = server_socket.local_addr()?;

        let client_socket = UdpSocket::bind("127.0.0.1:0").await?;
        let client_addr = client_socket.local_addr()?;

        // Set up channels
        let (rx_sender, mut rx_receiver) = mpsc::channel::<(SocketAddr, OscPacket)>(10);
        let (tx_sender, tx_receiver) = mpsc::channel::<OscPacket>(10);

        // Create connected clients tracker
        let connected_clients: Arc<tokio::sync::Mutex<Clients>> =
            Arc::new(tokio::sync::Mutex::new(Clients::default()));

        // Spawn the UDP handler
        let handler_clients = connected_clients.clone();
        let handler_socket = server_socket;
        let handler_task = tokio::spawn(async move {
            Driver::handle_udp_comms(
                handler_socket,
                vec![], // No broadcast addresses for this test
                handler_clients,
                rx_sender,
                tx_receiver,
            )
            .await;
        });

        // Send a message from the client to the server
        let test_message = OscPacket::Message(OscMessage {
            addr: "/test".to_string(),
            args: vec![],
        });
        let encoded = rosc::encoder::encode(&test_message)?;
        client_socket.send_to(&encoded, server_addr).await?;

        // Wait a bit for the message to be processed
        tokio::time::sleep(Duration::from_millis(100)).await;

        // The UDP task hands the packet on with its sender; the driver
        // notes the sender as a client once it has handled the message
        // (a_client_is_answered_once_it_sends_a_message_the_player_knows).
        let (sender, _) = rx_receiver.recv().await.expect("the packet handed on");
        assert_eq!(sender, client_addr);
        connected_clients
            .lock()
            .await
            .heard(client_addr, std::time::Instant::now());

        // Send a broadcast packet
        let broadcast_packet = OscPacket::Message(OscMessage {
            addr: "/status".to_string(),
            args: vec![OscType::String("test".to_string())],
        });
        tx_sender.send(broadcast_packet).await?;

        // Wait a bit for the broadcast to be sent
        tokio::time::sleep(Duration::from_millis(100)).await;

        // Try to receive the broadcast on the client socket
        let mut recv_buf = [0u8; 1024];
        match timeout(
            Duration::from_secs(1),
            client_socket.recv_from(&mut recv_buf),
        )
        .await
        {
            Ok(Ok((size, _))) => {
                // Decode the received packet
                match rosc::decoder::decode_udp(&recv_buf[..size]) {
                    Ok((_, packet)) => {
                        // Verify it's the status message we sent
                        if let OscPacket::Message(msg) = packet {
                            assert_eq!(msg.addr, "/status");
                            assert_eq!(msg.args.len(), 1);
                            if let OscType::String(s) = &msg.args[0] {
                                assert_eq!(s, "test");
                            } else {
                                panic!("Expected string argument");
                            }
                        } else {
                            panic!("Expected OSC message");
                        }
                    }
                    Err(e) => panic!("Failed to decode received packet: {}", e),
                }
            }
            Ok(Err(e)) => panic!("Failed to receive broadcast: {}", e),
            Err(_) => panic!("Timeout waiting for broadcast message"),
        }

        // Clean up
        handler_task.abort();

        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_osc_multiple_clients() -> Result<(), Box<dyn Error>> {
        // Test that multiple clients can connect and all receive broadcasts
        let player = crate::testutil::player::assets_player()
            .midi("mock-midi-device")
            .build()?;
        player.await_hardware_ready().await;
        let _player = player;

        // Create test UDP sockets
        let server_socket = UdpSocket::bind("127.0.0.1:0").await?;
        let server_addr = server_socket.local_addr()?;

        let client1_socket = UdpSocket::bind("127.0.0.1:0").await?;
        let client1_addr = client1_socket.local_addr()?;

        let client2_socket = UdpSocket::bind("127.0.0.1:0").await?;
        let client2_addr = client2_socket.local_addr()?;

        // Set up channels
        let (rx_sender, mut rx_receiver) = mpsc::channel::<(SocketAddr, OscPacket)>(10);
        let (tx_sender, tx_receiver) = mpsc::channel::<OscPacket>(10);

        // Create connected clients tracker
        let connected_clients: Arc<tokio::sync::Mutex<Clients>> =
            Arc::new(tokio::sync::Mutex::new(Clients::default()));

        // Spawn the UDP handler
        let handler_clients = connected_clients.clone();
        let handler_socket = server_socket;
        let handler_task = tokio::spawn(async move {
            Driver::handle_udp_comms(
                handler_socket,
                vec![],
                handler_clients,
                rx_sender,
                tx_receiver,
            )
            .await;
        });

        // Send messages from both clients
        let test_message = OscPacket::Message(OscMessage {
            addr: "/test".to_string(),
            args: vec![],
        });
        let encoded = rosc::encoder::encode(&test_message)?;
        client1_socket.send_to(&encoded, server_addr).await?;
        client2_socket.send_to(&encoded, server_addr).await?;

        // Wait for messages to be processed
        tokio::time::sleep(Duration::from_millis(100)).await;

        // Both handed on with their senders; the driver would note them.
        let mut senders = vec![
            rx_receiver.recv().await.expect("handed on").0,
            rx_receiver.recv().await.expect("handed on").0,
        ];
        senders.sort();
        let mut expected = vec![client1_addr, client2_addr];
        expected.sort();
        assert_eq!(senders, expected);
        for addr in expected {
            connected_clients
                .lock()
                .await
                .heard(addr, std::time::Instant::now());
        }
        let clients = connected_clients.lock().await;
        assert!(
            clients.contains(&client1_addr),
            "Client 1 should be in connected clients list"
        );
        assert!(
            clients.contains(&client2_addr),
            "Client 2 should be in connected clients list"
        );
        assert_eq!(clients.iter().count(), 2, "Should have exactly 2 clients");
        drop(clients);

        // Send a broadcast packet
        let broadcast_packet = OscPacket::Message(OscMessage {
            addr: "/broadcast".to_string(),
            args: vec![OscType::String("test".to_string())],
        });
        tx_sender.send(broadcast_packet).await?;

        // Wait for broadcasts to be sent
        tokio::time::sleep(Duration::from_millis(100)).await;

        // Both clients should receive the broadcast
        let mut recv_buf1 = [0u8; 1024];
        let mut recv_buf2 = [0u8; 1024];

        // Client 1 should receive it
        match timeout(
            Duration::from_secs(1),
            client1_socket.recv_from(&mut recv_buf1),
        )
        .await
        {
            Ok(Ok((size, _))) => {
                let decoded = rosc::decoder::decode_udp(&recv_buf1[..size])?;
                if let OscPacket::Message(msg) = decoded.1 {
                    assert_eq!(msg.addr, "/broadcast");
                }
            }
            _ => panic!("Client 1 should receive broadcast"),
        }

        // Client 2 should also receive it
        match timeout(
            Duration::from_secs(1),
            client2_socket.recv_from(&mut recv_buf2),
        )
        .await
        {
            Ok(Ok((size, _))) => {
                let decoded = rosc::decoder::decode_udp(&recv_buf2[..size])?;
                if let OscPacket::Message(msg) = decoded.1 {
                    assert_eq!(msg.addr, "/broadcast");
                }
            }
            _ => panic!("Client 2 should receive broadcast"),
        }

        // Clean up
        handler_task.abort();

        Ok(())
    }

    use super::{
        OscAction, OscEvents, SectionTiming, build_broadcast_packets, build_timeline_packet,
        classify_message, format_playlist_content,
    };

    fn make_default_osc_events() -> OscEvents {
        OscEvents::new(&config::OscController::new()).unwrap()
    }

    mod classify_message_tests {
        use super::{OscAction, classify_message, make_default_osc_events};
        use crate::controller::TransportAction;

        #[test]
        fn recognizes_play() {
            let events = make_default_osc_events();
            assert_eq!(
                classify_message(&events, "/mtrack/play").unwrap(),
                OscAction::Transport(TransportAction::Play)
            );
        }

        #[test]
        fn recognizes_pause() {
            let events = make_default_osc_events();
            assert_eq!(
                classify_message(&events, "/mtrack/pause").unwrap(),
                OscAction::Pause
            );
        }

        #[test]
        fn recognizes_seek() {
            let events = make_default_osc_events();
            assert_eq!(
                classify_message(&events, "/mtrack/seek").unwrap(),
                OscAction::Seek
            );
        }

        #[test]
        fn recognizes_seek_section() {
            let events = make_default_osc_events();
            assert_eq!(
                classify_message(&events, "/mtrack/seek_section").unwrap(),
                OscAction::SeekToSection
            );
        }

        #[test]
        fn recognizes_prev() {
            let events = make_default_osc_events();
            assert_eq!(
                classify_message(&events, "/mtrack/prev").unwrap(),
                OscAction::Transport(TransportAction::Prev)
            );
        }

        #[test]
        fn recognizes_next() {
            let events = make_default_osc_events();
            assert_eq!(
                classify_message(&events, "/mtrack/next").unwrap(),
                OscAction::Transport(TransportAction::Next)
            );
        }

        #[test]
        fn recognizes_stop() {
            let events = make_default_osc_events();
            assert_eq!(
                classify_message(&events, "/mtrack/stop").unwrap(),
                OscAction::Transport(TransportAction::Stop)
            );
        }

        #[test]
        fn recognizes_all_songs() {
            let events = make_default_osc_events();
            assert_eq!(
                classify_message(&events, "/mtrack/all_songs").unwrap(),
                OscAction::Transport(TransportAction::AllSongs)
            );
        }

        #[test]
        fn recognizes_playlist() {
            let events = make_default_osc_events();
            assert_eq!(
                classify_message(&events, "/mtrack/playlist").unwrap(),
                OscAction::Transport(TransportAction::Playlist)
            );
        }

        #[test]
        fn recognizes_stop_samples() {
            let events = make_default_osc_events();
            assert_eq!(
                classify_message(&events, "/mtrack/samples/stop").unwrap(),
                OscAction::StopSamples
            );
        }

        #[test]
        fn recognizes_ambient_modes_and_cancel_auto_play() {
            use crate::dmx::engine::AmbientMode;
            let events = make_default_osc_events();
            for (addr, action) in [
                (
                    "/mtrack/ambient/on",
                    OscAction::Transport(TransportAction::AmbientMode(AmbientMode::On)),
                ),
                (
                    "/mtrack/ambient/off",
                    OscAction::Transport(TransportAction::AmbientMode(AmbientMode::Off)),
                ),
                (
                    "/mtrack/ambient/auto",
                    OscAction::Transport(TransportAction::AmbientMode(AmbientMode::Auto)),
                ),
                (
                    "/mtrack/auto_play/cancel",
                    OscAction::Transport(TransportAction::CancelAutoPlay),
                ),
            ] {
                assert_eq!(classify_message(&events, addr).unwrap(), action, "{addr}");
            }
        }

        #[test]
        fn unrecognized_address() {
            let events = make_default_osc_events();
            assert_eq!(
                classify_message(&events, "/unknown/address").unwrap(),
                OscAction::Unrecognized
            );
        }

        #[test]
        fn invalid_osc_address_is_error() {
            let events = make_default_osc_events();
            // OSC addresses must start with /
            assert!(classify_message(&events, "no_leading_slash").is_err());
        }

        #[test]
        fn recognizes_track_gain() {
            let events = make_default_osc_events();
            assert_eq!(
                classify_message(&events, "/mtrack/track/click/gain").unwrap(),
                OscAction::SetTrackGain
            );
            // Missing track segment doesn't match.
            assert_eq!(
                classify_message(&events, "/mtrack/track/gain").unwrap(),
                OscAction::Unrecognized
            );
        }
    }

    mod track_gain_tests {
        use super::*;

        use crate::controller::osc::{extract_track_name, osc_addressable};

        #[test]
        fn extract_track_name_basics() {
            let pattern = "/mtrack/track/*/gain";
            assert_eq!(
                extract_track_name(pattern, "/mtrack/track/click/gain").as_deref(),
                Some("click")
            );
            assert_eq!(extract_track_name(pattern, "/mtrack/track/gain"), None);
            assert_eq!(extract_track_name(pattern, "/other/track/click/gain"), None);
            // Custom pattern with the wildcard at the end.
            assert_eq!(
                extract_track_name("/gain/*", "/gain/keys").as_deref(),
                Some("keys")
            );
        }

        #[test]
        fn osc_addressable_names() {
            assert!(osc_addressable("click"));
            assert!(osc_addressable("backing-track-l"));
            assert!(!osc_addressable("lead vocal"));
            assert!(!osc_addressable("a/b"));
            assert!(!osc_addressable("what?"));
            assert!(!osc_addressable(""));
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn handle_message_sets_gain() -> Result<(), Box<dyn Error>> {
            let player = crate::testutil::player::assets_player()
                .track_mappings(HashMap::from([("click".to_string(), vec![1])]))
                .build()?;
            player.await_hardware_ready().await;

            let events = Arc::new(make_default_osc_events());
            let msg = OscMessage {
                addr: "/mtrack/track/click/gain".to_string(),
                args: vec![OscType::Float(-6.0)],
            };
            let recognized = Driver::handle_message(&player, &events, &msg).await?;
            assert!(recognized);

            let gains: HashMap<String, f32> =
                player.get_track_gains().unwrap().into_iter().collect();
            assert_eq!(gains["click"], -6.0);

            // Integer args are accepted too.
            let msg = OscMessage {
                addr: "/mtrack/track/click/gain".to_string(),
                args: vec![OscType::Int(3)],
            };
            Driver::handle_message(&player, &events, &msg).await?;
            let gains: HashMap<String, f32> =
                player.get_track_gains().unwrap().into_iter().collect();
            assert_eq!(gains["click"], 3.0);

            Ok(())
        }
    }

    mod format_playlist_content_tests {
        use super::format_playlist_content;

        #[test]
        fn empty_playlist() {
            assert_eq!(format_playlist_content(&[]), "");
        }

        #[test]
        fn single_song() {
            let songs = vec!["Song A".to_string()];
            assert_eq!(format_playlist_content(&songs), "1. Song A");
        }

        #[test]
        fn multiple_songs() {
            let songs = vec![
                "Song A".to_string(),
                "Song B".to_string(),
                "Song C".to_string(),
            ];
            assert_eq!(
                format_playlist_content(&songs),
                "1. Song A\n2. Song B\n3. Song C"
            );
        }

        #[test]
        fn preserves_song_names() {
            let songs = vec!["  Spaces  ".to_string(), "Special: Chars!".to_string()];
            assert_eq!(
                format_playlist_content(&songs),
                "1.   Spaces  \n2. Special: Chars!"
            );
        }
    }

    mod handle_packet_tests {
        use super::*;
        use std::sync::Arc;

        async fn make_player() -> Arc<Player> {
            let player = crate::testutil::player::assets_player()
                .midi("mock-midi-device")
                .build()
                .unwrap();
            player.await_hardware_ready().await;
            player
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn handle_packet_bundle() {
            let player = make_player().await;
            let events = Arc::new(make_default_osc_events());

            // A bundle containing a next message
            let bundle = OscPacket::Bundle(rosc::OscBundle {
                timetag: rosc::OscTime {
                    seconds: 0,
                    fractional: 0,
                },
                content: vec![OscPacket::Message(OscMessage {
                    addr: "/mtrack/next".to_string(),
                    args: vec![],
                })],
            });

            assert_eq!(player.get_playlist().current().unwrap().name(), "Song 1");
            let result = Driver::handle_packet(&player, &events, &bundle).await;
            assert!(
                result.unwrap(),
                "bundle with recognized messages should return true"
            );
            assert_eq!(player.get_playlist().current().unwrap().name(), "Song 3");
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn handle_packet_bundle_unrecognized() {
            let player = make_player().await;
            let events = Arc::new(make_default_osc_events());

            let bundle = OscPacket::Bundle(rosc::OscBundle {
                timetag: rosc::OscTime {
                    seconds: 0,
                    fractional: 0,
                },
                content: vec![OscPacket::Message(OscMessage {
                    addr: "/unknown".to_string(),
                    args: vec![],
                })],
            });

            let result = Driver::handle_packet(&player, &events, &bundle).await;
            assert!(
                !result.unwrap(),
                "bundle with only unrecognized messages should return false"
            );
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn handle_message_stop_samples() {
            let player = make_player().await;
            let events = Arc::new(make_default_osc_events());

            let packet = OscPacket::Message(OscMessage {
                addr: "/mtrack/samples/stop".to_string(),
                args: vec![],
            });

            let result = Driver::handle_packet(&player, &events, &packet).await;
            assert!(result.unwrap(), "stop_samples should return true");
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn handle_message_turns_down_a_seek_too_large_to_hold() {
            let player = make_player().await;
            let events = Arc::new(make_default_osc_events());
            // Finite, but more seconds than a duration holds: converting it
            // panicked, and the receive loop went with it.
            let packet = OscPacket::Message(OscMessage {
                addr: "/mtrack/seek".to_string(),
                args: vec![OscType::Double(1e30)],
            });
            let result = Driver::handle_packet(&player, &events, &packet).await;
            assert!(result.unwrap(), "seek is recognized");
            assert_eq!(player.pending_start(), None, "nothing cued");
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn handle_message_sets_the_ambient_mode() {
            use crate::dmx::engine::AmbientMode;
            let player = make_player().await;
            let events = Arc::new(make_default_osc_events());
            for (addr, mode) in [
                ("/mtrack/ambient/on", AmbientMode::On),
                ("/mtrack/ambient/off", AmbientMode::Off),
                ("/mtrack/ambient/auto", AmbientMode::Auto),
            ] {
                let packet = OscPacket::Message(OscMessage {
                    addr: addr.to_string(),
                    args: vec![],
                });
                let result = Driver::handle_packet(&player, &events, &packet).await;
                assert!(result.unwrap(), "{addr} is recognized");
                assert_eq!(player.ambient_mode(), mode, "{addr}");
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn handle_message_cancels_a_waiting_auto_play() {
            let player = crate::testutil::player::assets_player()
                .playlist_yaml("songs:\n- Song 1\n- song: Song 3\n  auto_play: 2s\n")
                .ready()
                .await
                .unwrap();
            let events = Arc::new(make_default_osc_events());

            player.next().await;
            assert!(player.auto_play_status().is_some(), "waiting");
            let packet = OscPacket::Message(OscMessage {
                addr: "/mtrack/auto_play/cancel".to_string(),
                args: vec![],
            });
            let result = Driver::handle_packet(&player, &events, &packet).await;
            assert!(result.unwrap(), "cancel_auto_play should return true");
            assert!(player.auto_play_status().is_none(), "called off");
            assert!(!player.is_playing().await);
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn handle_message_unrecognized_returns_false() {
            let player = make_player().await;
            let events = Arc::new(make_default_osc_events());

            let packet = OscPacket::Message(OscMessage {
                addr: "/something/unknown".to_string(),
                args: vec![],
            });

            let result = Driver::handle_packet(&player, &events, &packet).await;
            assert!(!result.unwrap(), "unrecognized address should return false");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_osc_monitor_events() -> Result<(), Box<dyn Error>> {
        let player = crate::testutil::player::assets_player()
            .midi("mock-midi-device")
            .build()?;
        player.await_hardware_ready().await;
        let binding = player
            .audio_device()
            .expect("audio device should be present");
        let device = binding.to_mock()?;

        let (handle, port) = start_driver(player.clone(), vec![]).await?;

        let send_osc = |addr: &str| {
            let addr = addr.to_string();
            async move {
                let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
                let packet = OscPacket::Message(OscMessage { addr, args: vec![] });
                let encoded = rosc::encoder::encode(&packet).unwrap();
                client
                    .send_to(&encoded, format!("127.0.0.1:{}", port))
                    .await
                    .unwrap();
            }
        };

        // Verify initial state.
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 1");

        // Send a "next" command through the real UDP path.
        send_osc("/mtrack/next").await;
        eventually(
            || player.get_playlist().current().unwrap().name() == "Song 3",
            "Player never advanced to Song 3 via monitor_events",
        );

        // Send play command.
        send_osc("/mtrack/play").await;
        eventually(
            || device.is_playing(),
            "Song never started playing via monitor_events",
        );

        // Send stop command.
        send_osc("/mtrack/stop").await;
        eventually(
            || !device.is_playing(),
            "Song never stopped via monitor_events",
        );

        handle.abort();
        let aborted = handle
            .await
            .expect_err("OSC monitor task should be cancelled");
        assert!(aborted.is_cancelled());

        let rebound = timeout(crate::testutil::PATIENCE, async {
            loop {
                match UdpSocket::bind(format!("127.0.0.1:{}", port)).await {
                    Ok(socket) => break socket,
                    Err(_) => tokio::task::yield_now().await,
                }
            }
        })
        .await;
        assert!(
            rebound.is_ok(),
            "OSC socket was leaked after aborting monitor_events"
        );
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_osc_monitor_events_with_multicast() -> Result<(), Box<dyn Error>> {
        let player = crate::testutil::player::assets_player()
            .midi("mock-midi-device")
            .build()?;
        player.await_hardware_ready().await;

        // A multicast address as a broadcast target covers the multicast
        // join path; nothing need listen there (9 is the discard port).
        let multicast_addr: SocketAddr = "224.0.0.1:9".parse()?;
        let (handle, port) = start_driver(player.clone(), vec![multicast_addr]).await?;

        // Send a command to verify the driver is functional.
        let client = UdpSocket::bind("127.0.0.1:0").await?;
        let packet = OscPacket::Message(OscMessage {
            addr: "/mtrack/next".to_string(),
            args: vec![],
        });
        let encoded = rosc::encoder::encode(&packet)?;
        client
            .send_to(&encoded, format!("127.0.0.1:{}", port))
            .await?;

        eventually(
            || player.get_playlist().current().unwrap().name() == "Song 3",
            "Player never advanced via monitor_events with multicast",
        );

        handle.abort();
        Ok(())
    }

    async fn make_monitor_player() -> Result<Arc<Player>, Box<dyn Error>> {
        let player = crate::testutil::player::assets_player()
            .midi("mock-midi-device")
            .build()?;
        player.await_hardware_ready().await;
        Ok(player)
    }

    /// Starts the OSC driver on a port the OS picks, broadcasting to
    /// `broadcast_addresses`, returning its task and the port to send to once
    /// its socket is bound.
    async fn start_driver(
        player: Arc<Player>,
        broadcast_addresses: Vec<SocketAddr>,
    ) -> Result<(tokio::task::JoinHandle<Result<(), std::io::Error>>, u16), Box<dyn Error>> {
        let driver = Arc::new(Driver {
            player,
            addr: SocketAddr::V4(std::net::SocketAddrV4::new(
                std::net::Ipv4Addr::UNSPECIFIED,
                0,
            )),
            broadcast_addresses,
            osc_events: Arc::new(make_default_osc_events()),
            bound: super::super::BoundAddr::new(),
        });
        let handle = super::super::Driver::monitor_events(&*driver);
        let port = driver.bound.port().await;
        Ok((handle, port))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_client_is_answered_once_it_sends_a_message_the_player_knows()
    -> Result<(), Box<dyn Error>> {
        let player = make_monitor_player().await?;
        let (handle, port) = start_driver(player.clone(), vec![]).await?;
        async fn send(socket: &UdpSocket, port: u16, addr: &str) -> Result<(), Box<dyn Error>> {
            let packet = OscPacket::Message(OscMessage {
                addr: addr.to_string(),
                args: vec![],
            });
            let encoded = rosc::encoder::encode(&packet)?;
            socket
                .send_to(&encoded, format!("127.0.0.1:{port}"))
                .await?;
            Ok(())
        }
        // OSC to an address the player does not know earns nothing: no
        // status, and no place among the clients answered.
        let stranger = UdpSocket::bind("127.0.0.1:0").await?;
        send(&stranger, port, "/somewhere/else").await?;
        let mut buf = [0u8; 2048];
        assert!(
            timeout(Duration::from_millis(1200), stranger.recv_from(&mut buf))
                .await
                .is_err(),
            "a stranger was sent status"
        );
        // A control surface that sends one it knows is answered.
        let surface = UdpSocket::bind("127.0.0.1:0").await?;
        send(&surface, port, "/mtrack/next").await?;
        assert!(
            timeout(Duration::from_millis(1200), surface.recv_from(&mut buf))
                .await
                .is_ok(),
            "the control surface was not answered"
        );
        handle.abort();
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_osc_monitor_events_survives_a_malformed_address() -> Result<(), Box<dyn Error>> {
        let player = make_monitor_player().await?;
        let (handle, port) = start_driver(player.clone(), vec![]).await?;

        // A trailing slash makes the address invalid. The packet still decodes,
        // so it reaches the handler, which can't classify it.
        let client = UdpSocket::bind("127.0.0.1:0").await?;
        for addr in ["/mtrack/ambient/", "/mtrack/next"] {
            let packet = OscPacket::Message(OscMessage {
                addr: addr.to_string(),
                args: vec![],
            });
            let encoded = rosc::encoder::encode(&packet)?;
            client
                .send_to(&encoded, format!("127.0.0.1:{}", port))
                .await?;
        }

        eventually(
            || player.get_playlist().current().unwrap().name() == "Song 3",
            "OSC driver stopped handling messages after a malformed address",
        );
        assert!(!handle.is_finished(), "OSC driver task ended");

        handle.abort();
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_broadcast_sends_every_track_gain_past_a_full_queue() -> Result<(), Box<dyn Error>>
    {
        // The driver's send queue holds 10. A rig with 8 tracks makes a
        // broadcast of 4 status + timeline + 8 gains = 13 packets. Dropping
        // what does not fit would lose the same tail on every broadcast, so a
        // broadcast waits for the UDP task, here a late reader, to drain.
        let mappings: HashMap<String, Vec<u16>> = (1..=8)
            .map(|i| (format!("trk{i}"), vec![i as u16]))
            .collect();
        let player = crate::testutil::player::assets_player()
            .track_mappings(mappings)
            .ready()
            .await?;
        let events = Arc::new(make_default_osc_events());
        let (tx_sender, mut tx_receiver) = mpsc::channel::<OscPacket>(10);
        for _ in 0..2 {
            let drain = async {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let mut buf = Vec::new();
                while let Ok(Some(p)) =
                    timeout(Duration::from_millis(200), tx_receiver.recv()).await
                {
                    buf.push(p);
                }
                buf
            };
            let (sent, buf) = tokio::join!(Driver::broadcast(&player, &events, &tx_sender), drain);
            sent?;
            let gains = buf
                .iter()
                .filter(|p| matches!(p, OscPacket::Message(m) if m.addr.contains("/track/")))
                .count();
            assert_eq!(
                gains,
                8,
                "only {gains} of 8 track gains sent ({} packets)",
                buf.len()
            );
        }
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_osc_monitor_events_survives_a_burst() -> Result<(), Box<dyn Error>> {
        let player = make_monitor_player().await?;
        let (handle, port) = start_driver(player.clone(), vec![]).await?;

        // Every recognized message queues a status broadcast back to the
        // sender, so a burst from one client fills the receive and send queues
        // together.
        let client = UdpSocket::bind("127.0.0.1:0").await?;
        let stop_samples = rosc::encoder::encode(&OscPacket::Message(OscMessage {
            addr: "/mtrack/samples/stop".to_string(),
            args: vec![],
        }))?;
        for _ in 0..50 {
            client
                .send_to(&stop_samples, format!("127.0.0.1:{}", port))
                .await?;
        }
        let next = rosc::encoder::encode(&OscPacket::Message(OscMessage {
            addr: "/mtrack/next".to_string(),
            args: vec![],
        }))?;
        client.send_to(&next, format!("127.0.0.1:{}", port)).await?;

        eventually(
            || player.get_playlist().current().unwrap().name() == "Song 3",
            "OSC driver stopped handling messages after a burst",
        );

        handle.abort();
        Ok(())
    }

    mod build_broadcast_packets_tests {
        use super::{
            SectionTiming, build_broadcast_packets, build_timeline_packet, make_default_osc_events,
        };
        use crate::controller::osc::{STATUS_PLAYING, STATUS_STOPPED};
        use rosc::{OscMessage, OscPacket, OscType};

        #[test]
        fn timeline_packet_carries_numeric_progress_and_all_song_sections() {
            let sections = vec![
                SectionTiming {
                    name: "Intro".to_string(),
                    start_seconds: 0.0,
                    end_seconds: 12.5,
                },
                SectionTiming {
                    name: "Odd chorus".to_string(),
                    start_seconds: 12.5,
                    end_seconds: 42.0,
                },
            ];

            assert_eq!(
                build_timeline_packet("/mtrack/timeline", 18.25, 240.0, &sections),
                OscPacket::Message(OscMessage {
                    addr: "/mtrack/timeline".to_string(),
                    args: vec![
                        OscType::Double(18.25),
                        OscType::Double(240.0),
                        OscType::String("Intro".to_string()),
                        OscType::Double(0.0),
                        OscType::Double(12.5),
                        OscType::String("Odd chorus".to_string()),
                        OscType::Double(12.5),
                        OscType::Double(42.0),
                    ],
                })
            );
        }

        #[test]
        fn returns_four_packets() {
            let events = make_default_osc_events();
            let songs = vec!["Song 1".to_string(), "Song 2".to_string()];
            let packets = build_broadcast_packets(
                &events,
                "Song 1",
                STATUS_STOPPED,
                "0:00/3:30",
                &songs,
                None,
            );
            assert_eq!(packets.len(), 4);
        }

        #[test]
        fn first_packet_is_current_song() {
            let events = make_default_osc_events();
            let packets =
                build_broadcast_packets(&events, "My Song", STATUS_PLAYING, "1:00/3:00", &[], None);
            assert_eq!(
                packets[0],
                OscPacket::Message(OscMessage {
                    addr: events.playlist_current_song.clone(),
                    args: vec![OscType::String("My Song".to_string())],
                })
            );
        }

        #[test]
        fn second_packet_is_status() {
            let events = make_default_osc_events();
            let packets =
                build_broadcast_packets(&events, "Song", STATUS_PLAYING, "0:00/0:00", &[], None);
            assert_eq!(
                packets[1],
                OscPacket::Message(OscMessage {
                    addr: events.status.clone(),
                    args: vec![OscType::String(STATUS_PLAYING.to_string())],
                })
            );
        }

        /// A control surface needs the audio verdict next to the transport
        /// state, because "playing" and "stalled" together is the combination
        /// worth a red light — and `/mtrack/status` alone will happily say
        /// "playing" while nothing is leaving the interface.
        #[test]
        fn audio_health_is_broadcast_when_the_device_can_report() {
            let events = make_default_osc_events();
            let packets = build_broadcast_packets(
                &events,
                "Song",
                STATUS_PLAYING,
                "0:10/3:00",
                &[],
                Some("stalled"),
            );
            assert!(
                packets.contains(&OscPacket::Message(OscMessage {
                    addr: events.audio_health.clone(),
                    args: vec![OscType::String("stalled".to_string())],
                })),
                "the health verdict should be broadcast, got {packets:?}"
            );
        }

        /// No device, no verdict. A surface showing nothing is clearer than one
        /// showing a health state invented for a rig with no audio configured.
        #[test]
        fn audio_health_is_omitted_when_there_is_no_device() {
            let events = make_default_osc_events();
            let packets =
                build_broadcast_packets(&events, "Song", STATUS_STOPPED, "0:00/1:00", &[], None);
            assert!(
                !packets
                    .iter()
                    .any(|p| matches!(p, OscPacket::Message(m) if m.addr == events.audio_health)),
                "no audio device means no health packet"
            );
        }

        #[test]
        fn third_packet_is_elapsed() {
            let events = make_default_osc_events();
            let packets =
                build_broadcast_packets(&events, "Song", STATUS_STOPPED, "1:23/4:56", &[], None);
            assert_eq!(
                packets[2],
                OscPacket::Message(OscMessage {
                    addr: events.playlist_current_song_elapsed.clone(),
                    args: vec![OscType::String("1:23/4:56".to_string())],
                })
            );
        }

        #[test]
        fn fourth_packet_is_playlist() {
            let events = make_default_osc_events();
            let songs = vec!["A".to_string(), "B".to_string()];
            let packets =
                build_broadcast_packets(&events, "A", STATUS_STOPPED, "0:00/1:00", &songs, None);
            assert_eq!(
                packets[3],
                OscPacket::Message(OscMessage {
                    addr: events.playlist_current.clone(),
                    args: vec![OscType::String("1. A\n2. B".to_string())],
                })
            );
        }

        #[test]
        fn stopped_status() {
            let events = make_default_osc_events();
            let packets =
                build_broadcast_packets(&events, "Song", STATUS_STOPPED, "0:00/0:00", &[], None);
            if let OscPacket::Message(msg) = &packets[1] {
                assert_eq!(msg.args[0], OscType::String(STATUS_STOPPED.to_string()));
            } else {
                panic!("expected message");
            }
        }
    }
}
