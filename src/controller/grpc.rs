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
mod advert;
mod asset;
mod config_service;
mod config_songs;
mod config_uploads;
pub(crate) mod delivery;
mod lighting_convert;
mod lighting_service;
mod playlist_settings;
mod playlists;
mod remote;
mod songs;
mod stage;
mod watch;

use crate::config::store::ConfigSection;
use std::{error::Error, io, net::SocketAddr, sync::Arc};

use tokio::task::JoinHandle;
use tonic::{Request, Response, Status, transport::Server};
use tonic_health::pb::health_server::{Health, HealthServer};
use tracing::{Level, info, span};

use crate::songs::SongProto;
use crate::util::FaultKind;

use crate::{
    config,
    player::{PLAY_DECLINED_KEY, Player},
    proto::player::v1::{
        AddProfileRequest, AmbientStatus, AudioHealth, AutoPlayStatus, CancelAutoPlayRequest,
        CancelAutoPlayResponse, Cue, DeletePlaylistRequest, DeletePlaylistResponse,
        FILE_DESCRIPTOR_SET, GetActiveEffectsRequest, GetActiveEffectsResponse, GetConfigRequest,
        GetConfigResponse, GetCuesRequest, GetCuesResponse, GetLightingAssetRequest,
        GetNetworkInfoRequest, GetNetworkInfoResponse, GetPlaylistRequest, GetPlaylistResponse,
        GetSongRequest, GetSongResponse, GetTrackGainsRequest, GetTrackGainsResponse,
        ListLightShowsRequest, ListLightShowsResponse, ListPlaylistsRequest, ListPlaylistsResponse,
        ListSongsRequest, ListSongsResponse, LoopSectionRequest, LoopSectionResponse,
        NavigateToSongRequest, NavigateToSongResponse, NextRequest, NextResponse, PauseRequest,
        PauseResponse, PlayFromRequest, PlayRequest, PlayResponse, PlaySongFromRequest,
        PlaylistEntry, PlaylistSummary, PreviousRequest, PreviousResponse, RemoveProfileRequest,
        SavePlaylistRequest, SectionAckRequest, SectionAckResponse, SeekRequest, SeekResponse,
        SeekToSectionRequest, SetAmbientModeRequest, SetAmbientModeResponse, SetLockRequest,
        SetLockResponse, SetTrackGainRequest, SetTrackGainResponse, SetTrackMuteRequest,
        SetTrackMuteResponse, Song, StageFrame, StageLayout, StageUpdate, StatusRequest,
        StatusResponse, StopRequest, StopResponse, StopSamplesRequest, StopSamplesResponse,
        StopSectionLoopRequest, StopSectionLoopResponse, SwitchToPlaylistRequest,
        SwitchToPlaylistResponse, TrackGain, TrackNames, UpdateAudioRequest, UpdateConfigResponse,
        UpdateControllersRequest, UpdateDmxRequest, UpdateMidiRequest, UpdateProfileRequest,
        UpdateSongSettingsRequest, WatchRequest, WatchStageRequest, WatchStatusRequest,
        config_service_server::ConfigServiceServer,
        lighting_service_server::LightingServiceServer,
        player_service_server::{PlayerService, PlayerServiceServer},
    },
};

/// A controller that controls a player using gRPC.
pub struct Driver {
    player: Arc<Player>,
    /// The socket address to host the gRPC server on.
    addr: SocketAddr,
    /// Where the server is listening, once it is.
    bound: super::BoundAddr,
    /// Whether to advertise the server by mDNS once it is.
    advertise: bool,
}

impl Driver {
    pub fn new(
        config: config::GrpcController,
        player: Arc<Player>,
    ) -> Result<Arc<Self>, Box<dyn Error>> {
        // Parsed as an `IpAddr`, so an IPv6 literal needs no brackets.
        let ip: std::net::IpAddr = config
            .bind_address()
            .parse()
            .map_err(|e| format!("invalid bind_address `{}`: {e}", config.bind_address()))?;
        let addr = SocketAddr::new(ip, config.port());

        Ok(Arc::new(Driver {
            player,
            addr,
            bound: super::BoundAddr::new(),
            advertise: config.advertise(),
        }))
    }
}

impl super::Driver for Driver {
    fn bound_addr(&self) -> Option<super::BoundAddr> {
        Some(self.bound.clone())
    }

    fn monitor_events(&self) -> JoinHandle<Result<(), io::Error>> {
        let addr = self.addr;
        let player = self.player.clone();
        let bound = self.bound.clone();
        let advertise = self.advertise;

        tokio::spawn(async move {
            let reflection_service = tonic_reflection::server::Builder::configure()
                .register_encoded_file_descriptor_set(FILE_DESCRIPTOR_SET)
                // The health service too, so `grpcurl` can call it with no
                // proto file to hand.
                .register_encoded_file_descriptor_set(tonic_health::pb::FILE_DESCRIPTOR_SET)
                .build_v1()
                .map_err(io::Error::other)?;

            // Bound here rather than by `serve`, to know the address: the
            // port the OS picked, for a port of 0. TCP_NODELAY as `serve` sets.
            let listener = tokio::net::TcpListener::bind(addr).await?;
            let addr = listener.local_addr()?;
            {
                let _enter = span!(Level::INFO, "gRPC Server").entered();
                info!("Starting gRPC server on {addr}");
            }
            // The port first: whoever waits on `bound` may ask the player for
            // it at once. Not a loopback listener's: `GetNetworkInfo` gives
            // the port to a phone to reach over Wi-Fi, and it could not.
            if !addr.ip().is_loopback() {
                player.set_grpc_port(Some(addr.port()));
            }
            bound.set(addr);
            // Cleared when this task ends or is aborted, but only if the
            // port is still this one's: a restart binds after this is gone.
            let _listening = ListeningPort {
                player: player.clone(),
                port: addr.port(),
            };
            // After the bind, so the port is the real one; ended with this
            // task, whether it finishes or is aborted by a restart. Trouble
            // starting it is logged there and never reaches the server.
            let _advert = advert::start(
                advertise,
                addr,
                &crate::config::resolve_hostname(),
                player.web_port(),
            );

            Server::builder()
                .add_service(reflection_service)
                .add_service(health_service().await)
                .add_service(player_service(player.clone()))
                .add_service(config_service(player.clone()))
                .add_service(lighting_service(player))
                .serve_with_incoming(
                    tonic::transport::server::TcpIncoming::from(listener).with_nodelay(Some(true)),
                )
                .await
                .map_err(io::Error::other)
        })
    }
}

/// Tells the player its gRPC controller stopped listening, when dropped.
struct ListeningPort {
    player: Arc<Player>,
    port: u16,
}

impl Drop for ListeningPort {
    fn drop(&mut self) {
        if self.player.grpc_port() == Some(self.port) {
            self.player.set_grpc_port(None);
        }
    }
}

/// The position in the song a status reports, as the wire carries it: the
/// player's one reading, shared by every surface that serves a status.
#[allow(clippy::result_large_err)]
pub(crate) fn elapsed_to_proto(
    elapsed: Result<Option<std::time::Duration>, String>,
) -> Result<Option<prost_types::Duration>, Status> {
    match elapsed {
        Ok(Some(elapsed)) => Ok(Some(
            prost_types::Duration::try_from(elapsed)
                .map_err(|e| Status::from_error(Box::new(e)))?,
        )),
        Ok(None) => Ok(None),
        Err(e) => Err(Status::internal(e)),
    }
}

/// The song waiting to start by itself and how long until it does, as the
/// wire carries it.
#[allow(clippy::result_large_err)]
pub(crate) fn auto_play_to_proto(
    auto_play: Option<(String, std::time::Duration)>,
) -> Result<Option<AutoPlayStatus>, Status> {
    auto_play
        .map(|(song, starts_in)| {
            Ok(AutoPlayStatus {
                song,
                starts_in: Some(
                    prost_types::Duration::try_from(starts_in)
                        .map_err(|e| Status::internal(e.to_string()))?,
                ),
            })
        })
        .transpose()
}

/// The player's gRPC service, behind the lock: what both the gRPC
/// controller and the web UI's gRPC-Web route serve.
pub(crate) fn player_service(player: Arc<Player>) -> LockGuard<PlayerServiceServer<PlayerServer>> {
    let server = match player.config_store() {
        Some(store) => PlayerServer::with_config_store(player.clone(), store),
        None => PlayerServer::new(player.clone()),
    };
    LockGuard {
        inner: PlayerServiceServer::new(server),
        player,
    }
}

/// The editor service, behind the lock: what the gRPC controller and the
/// web UI's gRPC-Web route serve beside [`player_service`]. Bluetooth does
/// not carry it.
pub(crate) fn config_service(
    player: Arc<Player>,
) -> LockGuard<ConfigServiceServer<config_service::ConfigServer>> {
    LockGuard {
        inner: ConfigServiceServer::new(config_service::ConfigServer::new(player.clone())),
        player,
    }
}

/// The lighting pages' service, behind the lock: what the gRPC controller
/// and the web UI's gRPC-Web route serve beside [`player_service`].
/// Bluetooth does not carry it.
pub(crate) fn lighting_service(
    player: Arc<Player>,
) -> LockGuard<LightingServiceServer<lighting_service::LightingServer>> {
    LockGuard {
        inner: LightingServiceServer::new(lighting_service::LightingServer::new(player.clone())),
        player,
    }
}

/// The standard `grpc.health.v1.Health` service, reporting the server as a
/// whole and the player, editor and lighting services as serving. It is not
/// behind the lock: a health check must answer on a locked player. The gRPC
/// controller and the web UI's gRPC-Web route both serve it.
pub(crate) async fn health_service() -> HealthServer<impl Health> {
    let (reporter, service) = tonic_health::server::health_reporter();
    reporter
        .set_serving::<PlayerServiceServer<PlayerServer>>()
        .await;
    reporter
        .set_serving::<ConfigServiceServer<config_service::ConfigServer>>()
        .await;
    reporter
        .set_serving::<LightingServiceServer<lighting_service::LightingServer>>()
        .await;
    service
}

/// Refuses every RPC the lock policy does not leave open while the player
/// is locked, before it reaches its handler, as MCP's `call_tool` gate does.
/// It is the web UI's gate too, whose every call is gRPC-Web: the web server
/// has no lock layer of its own, so a plain HTTP route added to it is not
/// lock-checked ([`crate::player::lock_policy`]). A new RPC is refused while
/// locked until [`crate::player::lock_policy::OPEN_WHILE_LOCKED`] lists it.
#[derive(Clone)]
pub(crate) struct LockGuard<S> {
    inner: S,
    player: Arc<Player>,
}

impl<S> tonic::server::NamedService for LockGuard<S>
where
    S: tonic::server::NamedService,
{
    const NAME: &'static str = S::NAME;
}

impl<S, B> tower::Service<http::Request<B>> for LockGuard<S>
where
    S: tower::Service<http::Request<B>, Response = http::Response<tonic::body::Body>>
        + tonic::server::NamedService,
    S::Future: Send + 'static,
    S::Error: Send + 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = futures_util::future::BoxFuture<'static, Result<S::Response, S::Error>>;

    fn poll_ready(
        &mut self,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut request: http::Request<B>) -> Self::Future {
        use crate::player::lock_policy::{Surface, open_while_locked};
        use futures_util::FutureExt;
        // `/<service name>/<RPC>`: the RPC is what the lock policy names.
        let path = request.uri().path();
        let rpc = path
            .strip_prefix('/')
            .and_then(|path| path.strip_prefix(S::NAME))
            .and_then(|path| path.strip_prefix('/'))
            .unwrap_or(path)
            .to_string();
        if let Err(e) = self.player.check_lock(Surface::Grpc, &rpc) {
            if rpc == "Take" {
                // Said with what it would take.
                let player = self.player.clone();
                return async move {
                    let said = match player.delivery_status().await {
                        Ok(status) => crate::deliver::words::locked_take(&status),
                        Err(_) => e.to_string(),
                    };
                    Ok(Status::failed_precondition(said).into_http())
                }
                .boxed();
            }
            let refused = Status::failed_precondition(e.to_string()).into_http();
            return futures_util::future::ready(Ok(refused)).boxed();
        }
        // Who the request comes from, for the handler (a take is said to be
        // theirs) and for what it writes.
        let by = delivery::who(request.headers());
        request.extensions_mut().insert(by.clone());
        // An RPC the lock keeps out writes the project's files: what it
        // changes is recorded as changed where the request came from. A
        // delivery's own moves are not a change made on the rig.
        let project = (!open_while_locked(Surface::Grpc, &rpc)
            && !DELIVERY_MOVES.contains(&rpc.as_str()))
        .then(|| self.player.config_store())
        .flatten()
        .map(|store| crate::util::project_dir_of(store.path()));
        let call = self.inner.call(request);
        async move {
            let recorder = match project {
                Some(project) => tokio::task::spawn_blocking(move || {
                    crate::deliver::changes::Recorder::start(&project)
                })
                .await
                .ok(),
                None => None,
            };
            let response = crate::deliver::changes::ACTING
                .scope(by.clone(), call)
                .await;
            if let Some(recorder) = recorder {
                let _ = tokio::task::spawn_blocking(move || recorder.finish(&by)).await;
            }
            response
        }
        .boxed()
    }
}

/// Who a request comes from, as the lock guard named them on it; a phone
/// when nothing did.
fn sender<T>(request: &Request<T>) -> crate::deliver::record::By {
    request
        .extensions()
        .get::<crate::deliver::record::By>()
        .cloned()
        .unwrap_or_else(|| crate::deliver::record::By::new(crate::deliver::record::Where::Phone))
}

/// The RPCs that move a project's files as a delivery, or say Not now to
/// one: not edits made on the rig.
const DELIVERY_MOVES: &[&str] = &["Take", "CancelTake", "NotNow", "Undo", "UseSetAside"];

pub(crate) struct PlayerServer {
    player: Arc<Player>,
    /// Mutable configuration store for runtime config changes.
    config_store: Option<Arc<crate::config::ConfigStore>>,
}

impl PlayerServer {
    /// Creates a new PlayerServer wrapping the given player.
    pub(crate) fn new(player: Arc<Player>) -> Self {
        Self {
            player,
            config_store: None,
        }
    }

    /// Creates a new PlayerServer with a config store.
    pub(crate) fn with_config_store(
        player: Arc<Player>,
        config_store: Arc<crate::config::ConfigStore>,
    ) -> Self {
        Self {
            player,
            config_store: Some(config_store),
        }
    }

    /// Converts a play/play_from result into a gRPC response.
    ///
    /// `Ok(None)` means the player declined to start, and it declines for more
    /// than one reason: a song already playing, an empty playlist, or breaking
    /// out of a looping song to advance. "Song already playing" for all three
    /// would hide that a song that failed to load leaves an empty playlist.
    /// The state is cheap to read, so read it.
    #[allow(clippy::result_large_err)]
    async fn play_response(
        &self,
        // Takes the error already flattened: `Box<dyn Error>` is not `Send`,
        // and as a parameter it is captured by this future whatever the body
        // does with it.
        result: Result<Option<Arc<crate::songs::Song>>, String>,
    ) -> Result<Response<PlayResponse>, Status> {
        let song = match result {
            Ok(Some(song)) => song,
            Ok(None) => {
                let declined = self.player.play_declined().await;
                let mut status = Status::failed_precondition(declined.to_string());
                // The reason by key too, so a client tells a song in the
                // way from the other refusals without matching words.
                if let Ok(key) = declined.key().parse() {
                    status.metadata_mut().insert(PLAY_DECLINED_KEY, key);
                }
                return Err(status);
            }
            Err(e) => return Err(Status::failed_precondition(e)),
        };
        Ok(Response::new(PlayResponse {
            song: Some(song.to_proto()?),
        }))
    }

    /// Saves `section` from its JSON (empty for `null`), as MCP's tools
    /// and the store parse it, then applies it.
    async fn update_section(
        &self,
        section: ConfigSection,
        json: &str,
        checksum: &str,
    ) -> Result<Response<UpdateConfigResponse>, Status> {
        let store = self.require_config_store()?;
        let body = if json.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_str(json).map_err(|e| {
                Status::invalid_argument(format!("invalid {} JSON: {e}", section.name()))
            })?
        };
        let snapshot = store
            .update_section(section, body, checksum)
            .await
            .map_err(config_error_to_status)?;
        self.reload_and_respond(snapshot).await
    }

    /// Applies a saved config change to the running hardware, then builds
    /// the response: the new checksum, and whether the change is applied.
    ///
    /// Without it a client could change the audio device, receive a fresh
    /// checksum, and find the running hardware unchanged until the process
    /// restarted. The reply says whether it was applied, deferred until the player is idle,
    /// or not applied because the reload failed, as every surface's does (see
    /// [`crate::player::ConfigApply`]).
    ///
    /// Safe to do from inside a gRPC call because the reload leaves each
    /// controller running whose config has not changed -- otherwise this
    /// would tear down the very transport carrying the response.
    #[allow(clippy::result_large_err)]
    async fn reload_and_respond(
        &self,
        snapshot: config::store::ConfigSnapshot,
    ) -> Result<Response<UpdateConfigResponse>, Status> {
        let outcome = self.player.apply_config_change().await;
        snapshot_to_update_response(snapshot, outcome)
    }

    /// The config store, or UNIMPLEMENTED when the player runs without one.
    #[allow(clippy::result_large_err)]
    fn require_config_store(&self) -> Result<&crate::config::ConfigStore, Status> {
        self.config_store
            .as_deref()
            .ok_or_else(|| Status::unimplemented("config store not available"))
    }
}

/// One open stage stream: what it last sent, and what it waits on. It is
/// the stream's whole state, so dropping the stream (the client went away)
/// ends everything at once.
struct StageWatch {
    player: Arc<Player>,
    /// The sampler's snapshots; `None` until the player has a state sender.
    states: Option<tokio::sync::watch::Receiver<Arc<crate::state::StateSnapshot>>>,
    /// The player's layout revision, and the one the layout was built at.
    revisions: tokio::sync::watch::Receiver<u64>,
    revision: u64,
    /// The least time between two sends; zero for the sampler's own rate.
    interval: std::time::Duration,
    /// The layout the client holds; `None` before the first. Its id is how
    /// many this stream has sent, so a frame can say which it is read
    /// against.
    layout: Option<StageLayout>,
    /// The last frame sent, so one that says the same is not sent again.
    frame: Option<StageFrame>,
    /// The frame that follows a layout just sent.
    queued: Option<StageFrame>,
    sent_at: Option<tokio::time::Instant>,
    done: bool,
}

impl StageWatch {
    fn new(player: Arc<Player>, max_rate: u32) -> Self {
        Self {
            states: player.state_rx(),
            revisions: player.stage_layout_rx(),
            revision: 0,
            interval: match max_rate {
                0 => std::time::Duration::ZERO,
                rate => std::time::Duration::from_secs(1) / rate,
            },
            layout: None,
            frame: None,
            queued: None,
            sent_at: None,
            done: false,
            player,
        }
    }

    /// The stream itself.
    fn into_stream(self) -> futures_util::stream::BoxStream<'static, Result<StageUpdate, Status>> {
        use futures_util::StreamExt;
        futures_util::stream::unfold(self, |mut watch| async move {
            watch.next().await.map(|update| (update, watch))
        })
        .boxed()
    }

    /// The next message: the layout and a frame at once on open, then a
    /// frame for each snapshot that says something new, with a layout before
    /// it when the venue changed or the snapshot no longer fits the one sent.
    async fn next(&mut self) -> Option<Result<StageUpdate, Status>> {
        use crate::proto::player::v1::stage_update::Update;
        if self.done {
            return None;
        }
        if let Some(frame) = self.queued.take() {
            return Some(Ok(StageUpdate {
                update: Some(Update::Frame(frame)),
            }));
        }
        loop {
            // The first pass sends what there is now; the rest wait for a
            // change, and then for the caller's interval to pass, so the
            // snapshot read below is the newest of however many arrived.
            if self.layout.is_some() {
                if !self.changed().await {
                    return None;
                }
                if let Some(sent_at) = self.sent_at {
                    tokio::time::sleep_until(sent_at + self.interval).await;
                }
            }

            // The revision is read before the layout is built, so a venue
            // change during the build is seen as one after it.
            let revision = *self.revisions.borrow_and_update();
            let snapshot = self.snapshot();
            let current = self
                .layout
                .as_ref()
                .filter(|layout| revision == self.revision && stage::fits(&snapshot, layout));
            if let Some(layout) = current {
                let frame = stage::stage_frame(&snapshot, layout);
                if self.frame.as_ref() == Some(&frame) {
                    continue;
                }
                self.frame = Some(frame.clone());
                self.sent_at = Some(tokio::time::Instant::now());
                return Some(Ok(StageUpdate {
                    update: Some(Update::Frame(frame)),
                }));
            }

            let mut layout = match self.build_layout(snapshot.clone()).await {
                Ok(layout) => layout,
                Err(status) => {
                    self.done = true;
                    return Some(Err(status));
                }
            };
            // Never 0, which a client reads as no id at all.
            let sent = self.layout.as_ref().map_or(0, |layout| layout.id);
            layout.id = sent.wrapping_add(1).max(1);
            // A frame always follows a layout, whatever the last one said:
            // it is read against this layout, not that one.
            let frame = stage::stage_frame(&snapshot, &layout);
            self.revision = revision;
            self.frame = Some(frame.clone());
            self.queued = Some(frame);
            self.layout = Some(layout.clone());
            self.sent_at = Some(tokio::time::Instant::now());
            return Some(Ok(StageUpdate {
                update: Some(Update::Layout(layout)),
            }));
        }
    }

    /// Waits for a new snapshot or a new layout revision. False when the
    /// player is gone and neither will come.
    async fn changed(&mut self) -> bool {
        let states = &mut self.states;
        let snapshot = async {
            match states {
                Some(states) => states.changed().await.is_ok(),
                None => std::future::pending().await,
            }
        };
        let (state_closed, alive) = tokio::select! {
            ok = snapshot => (!ok, true),
            revision = self.revisions.changed() => (false, revision.is_ok()),
        };
        if state_closed {
            // The player was given another state sender: follow that one.
            self.states = self.player.state_rx();
        }
        alive
    }

    /// The newest snapshot, marked seen. A player with no state sender (no
    /// sampler was ever wired) has an empty stage; one given a sender later
    /// is picked up at the next layout revision.
    fn snapshot(&mut self) -> Arc<crate::state::StateSnapshot> {
        if self.states.is_none() {
            self.states = self.player.state_rx();
        }
        match self.states.as_mut() {
            Some(states) => states.borrow_and_update().clone(),
            None => Arc::default(),
        }
    }

    /// The layout for `snapshot`, from the lighting system the player has
    /// now: read again each time, since a hardware reload replaces the
    /// engine. On the blocking pool, because the lighting system's lock is
    /// held across disk reads while a venue reloads.
    async fn build_layout(
        &self,
        snapshot: Arc<crate::state::StateSnapshot>,
    ) -> Result<StageLayout, Status> {
        let player = self.player.clone();
        tokio::task::spawn_blocking(move || {
            let handles = player.broadcast_handles();
            let metadata = crate::webui::state::stage_metadata(
                handles
                    .as_ref()
                    .and_then(|handles| handles.lighting_system.as_ref()),
            );
            stage::stage_layout(&metadata, &snapshot, player.layers().names())
        })
        .await
        .map_err(|e| Status::internal(format!("the stage layout could not be read: {e}")))
    }
}

/// The song a navigation landed on, as the player answers it: the one it
/// moved to, or the one it stays on (playing, or at the list's end), as
/// MCP answers too. Only an empty playlist is a failure.
#[allow(clippy::result_large_err)]
fn navigated(song: Option<Arc<crate::songs::Song>>) -> Result<Song, Status> {
    song.ok_or_else(|| Status::failed_precondition("playlist is empty"))?
        .to_proto()
        .map_err(Status::from)
}

/// A playback position a request sent, the start of the song when it sent
/// none. A negative one is turned down, as every surface turns it down.
#[allow(clippy::result_large_err)]
fn position_arg(position: Option<prost_types::Duration>) -> Result<std::time::Duration, Status> {
    position
        .map(std::time::Duration::try_from)
        .transpose()
        .map_err(|e| Status::invalid_argument(format!("Invalid duration: {}", e)))
        .map(Option::unwrap_or_default)
}

/// Ambient light's mode and state, as the player's status read it: absent
/// without a DMX engine; `available: false` with a read that did not answer.
fn ambient_to_proto(
    ambient: Option<crate::player::DmxRead<crate::player::AmbientStatus>>,
) -> Option<AmbientStatus> {
    Some(ambient_state_to_proto(&ambient?.view()))
}

/// Ambient light as the status reports it on every surface, as the wire
/// carries it: the read's answer, or `available: false` and why.
fn ambient_state_to_proto(ambient: &crate::webui::wire::messages::AmbientState) -> AmbientStatus {
    use crate::webui::wire::messages::AmbientState;
    match ambient {
        AmbientState::Read(ambient) => AmbientStatus {
            mode: ambient.mode.as_str().to_string(),
            state: ambient.state.clone(),
            show: ambient.show.clone(),
            source: ambient.source.map(|source| source.as_str().to_string()),
            available: None,
            reason: None,
        },
        AmbientState::Unread(unread) => AmbientStatus {
            mode: String::new(),
            state: String::new(),
            show: None,
            source: None,
            available: Some(unread.available),
            reason: Some(unread.reason.clone()),
        },
    }
}

/// A fault as a gRPC status: the one table from [`FaultKind`] to a code.
fn fault_status(kind: FaultKind, message: String) -> Status {
    match kind {
        FaultKind::NotFound => Status::not_found(message),
        FaultKind::Precondition => Status::failed_precondition(message),
        FaultKind::Invalid => Status::invalid_argument(message),
        FaultKind::Internal => Status::internal(message),
    }
}

/// Converts a ConfigError to a gRPC Status.
fn config_error_to_status(e: config::ConfigError) -> Status {
    fault_status(e.kind(), e.to_string())
}

/// Converts a ConfigSnapshot to an UpdateConfigResponse (its YAML as served,
/// secrets hidden), saying what became of the change on the running hardware.
#[allow(clippy::result_large_err)]
fn snapshot_to_update_response(
    snapshot: config::store::ConfigSnapshot,
    outcome: crate::player::ConfigChange,
) -> Result<Response<UpdateConfigResponse>, Status> {
    let migrated = snapshot.migration_note();
    Ok(Response::new(UpdateConfigResponse {
        yaml: snapshot.yaml,
        checksum: snapshot.checksum,
        applied: outcome.applied(),
        message: outcome.message().unwrap_or_default(),
        reload: outcome.kind().to_string(),
        songs_error: outcome.songs_error.clone(),
        awaits_reload: outcome.awaits,
        awaits_process: outcome
            .awaits
            .map(|_| crate::player::process_id().to_string()),
        migrated,
    }))
}

#[tonic::async_trait]
impl PlayerService for PlayerServer {
    async fn play(&self, _: Request<PlayRequest>) -> Result<Response<PlayResponse>, Status> {
        self.play_response(self.player.play().await.map_err(|e| e.to_string()))
            .await
    }

    async fn play_from(
        &self,
        request: Request<PlayFromRequest>,
    ) -> Result<Response<PlayResponse>, Status> {
        let start_time = position_arg(request.into_inner().start_time)?;

        self.play_response(
            self.player
                .play_from(start_time)
                .await
                .map_err(|e| e.to_string()),
        )
        .await
    }

    async fn play_song_from(
        &self,
        request: Request<PlaySongFromRequest>,
    ) -> Result<Response<PlayResponse>, Status> {
        let req = request.into_inner();
        let start_time = position_arg(req.start_time)?;

        self.play_response(
            self.player
                .play_song_from(&req.song_name, start_time)
                .await
                .map_err(|e| e.to_string()),
        )
        .await
    }

    async fn seek(&self, request: Request<SeekRequest>) -> Result<Response<SeekResponse>, Status> {
        let position = position_arg(request.into_inner().position)?;

        self.player
            .seek_to(position)
            .await
            .map_err(|e| Status::failed_precondition(e.to_string()))?;
        Ok(Response::new(SeekResponse {}))
    }

    async fn seek_to_section(
        &self,
        request: Request<SeekToSectionRequest>,
    ) -> Result<Response<SeekResponse>, Status> {
        let req = request.into_inner();
        self.player
            .seek_to_section(&req.section_name)
            .await
            .map_err(|e| Status::failed_precondition(e.to_string()))?;
        Ok(Response::new(SeekResponse {}))
    }

    async fn previous(
        &self,
        _: Request<PreviousRequest>,
    ) -> Result<Response<PreviousResponse>, Status> {
        Ok(Response::new(PreviousResponse {
            song: Some(navigated(self.player.prev().await)?),
        }))
    }

    async fn next(&self, _: Request<NextRequest>) -> Result<Response<NextResponse>, Status> {
        Ok(Response::new(NextResponse {
            song: Some(navigated(self.player.next().await)?),
        }))
    }

    async fn navigate_to_song(
        &self,
        request: Request<NavigateToSongRequest>,
    ) -> Result<Response<NavigateToSongResponse>, Status> {
        use crate::playlist::EntryError;

        let req = request.into_inner();
        let expected = Some(req.song_name.as_str()).filter(|name| !name.is_empty());
        let song = self
            .player
            .navigate_to_song(req.position as usize, expected)
            .await
            .map_err(|e| match e {
                EntryError::OutOfRange { .. } => Status::out_of_range(e.to_string()),
                EntryError::Changed { .. } | EntryError::Unloadable(_) => {
                    Status::failed_precondition(e.to_string())
                }
            })?;
        Ok(Response::new(NavigateToSongResponse {
            song: Some(song.to_proto()?),
        }))
    }

    async fn pause(&self, _: Request<PauseRequest>) -> Result<Response<PauseResponse>, Status> {
        self.player
            .pause()
            .await
            .map_err(|e| Status::failed_precondition(e.to_string()))?;
        Ok(Response::new(PauseResponse {}))
    }

    async fn stop(&self, _: Request<StopRequest>) -> Result<Response<StopResponse>, Status> {
        match self.player.stop().await {
            Some(song) => Ok(Response::new(StopResponse {
                song: Some(song.to_proto()?),
            })),
            None => Err(Status::failed_precondition("song not playing")),
        }
    }

    async fn switch_to_playlist(
        &self,
        request: Request<SwitchToPlaylistRequest>,
    ) -> Result<Response<SwitchToPlaylistResponse>, Status> {
        let playlist_name = request.into_inner().playlist_name;
        self.player
            .switch_to_playlist(&playlist_name)
            .await
            .map_err(|e| fault_status(e.kind(), e.to_string()))?;
        Ok(Response::new(SwitchToPlaylistResponse {}))
    }

    async fn status(&self, _: Request<StatusRequest>) -> Result<Response<StatusResponse>, Status> {
        // The player's one status, its DMX reads bounded: a wedged effects
        // loop leaves the ambient light out rather than hanging the call.
        let status = self.player.playback_status().await;

        let elapsed = elapsed_to_proto(status.elapsed)?;

        let current_song = match &status.current_song {
            Some(song) => Some(song.to_proto()?),
            None => None,
        };

        // Hardware health travels with playback state so a remote monitor can
        // tell "silent because nothing is playing" from "silent and it should
        // not be" without a second call.
        let audio_health = status.audio_health.map(|h| AudioHealth {
            status: h.status.as_str().to_string(),
            callback_alive: h.callback_alive,
            writing_signal: h.writing_signal,
            recoveries: h.recoveries,
            underruns: h.underruns,
            last_error: h.last_error,
        });

        let auto_play = auto_play_to_proto(status.auto_play)?;

        let ambient = ambient_to_proto(status.ambient);

        Ok(Response::new(StatusResponse {
            playlist_name: status.playlist.name().to_string(),
            current_song,
            playing: status.playing,
            elapsed,
            audio_health,
            ambient,
            auto_play,
        }))
    }

    async fn get_cues(
        &self,
        _: Request<GetCuesRequest>,
    ) -> Result<Response<GetCuesResponse>, Status> {
        let cues = self.player.get_cues();
        let proto_cues: Result<Vec<Cue>, Box<Status>> = cues
            .into_iter()
            .map(|(time, index)| {
                Ok(Cue {
                    time: Some(prost_types::Duration::try_from(time).map_err(|e| {
                        Box::new(Status::internal(format!(
                            "Failed to convert duration: {}",
                            e
                        )))
                    })?),
                    index: index as u32,
                })
            })
            .collect();

        Ok(Response::new(GetCuesResponse {
            cues: proto_cues.map_err(|e| *e)?,
        }))
    }

    async fn get_active_effects(
        &self,
        _: Request<GetActiveEffectsRequest>,
    ) -> Result<Response<GetActiveEffectsResponse>, Status> {
        let active_effects = self.player.active_effects_summary();

        Ok(Response::new(GetActiveEffectsResponse { active_effects }))
    }

    async fn stop_samples(
        &self,
        _: Request<StopSamplesRequest>,
    ) -> Result<Response<StopSamplesResponse>, Status> {
        self.player.stop_samples();
        Ok(Response::new(StopSamplesResponse {}))
    }

    async fn get_config(
        &self,
        _: Request<GetConfigRequest>,
    ) -> Result<Response<GetConfigResponse>, Status> {
        let store = self.require_config_store()?;
        let (yaml, checksum) = store.read_yaml().await.map_err(config_error_to_status)?;
        Ok(Response::new(GetConfigResponse { yaml, checksum }))
    }

    async fn update_audio(
        &self,
        request: Request<UpdateAudioRequest>,
    ) -> Result<Response<UpdateConfigResponse>, Status> {
        let req = request.into_inner();
        self.update_section(
            ConfigSection::Audio,
            &req.audio_json,
            &req.expected_checksum,
        )
        .await
    }

    async fn update_midi(
        &self,
        request: Request<UpdateMidiRequest>,
    ) -> Result<Response<UpdateConfigResponse>, Status> {
        let req = request.into_inner();
        self.update_section(ConfigSection::Midi, &req.midi_json, &req.expected_checksum)
            .await
    }

    async fn update_dmx(
        &self,
        request: Request<UpdateDmxRequest>,
    ) -> Result<Response<UpdateConfigResponse>, Status> {
        let req = request.into_inner();
        self.update_section(ConfigSection::Dmx, &req.dmx_json, &req.expected_checksum)
            .await
    }

    async fn update_controllers(
        &self,
        request: Request<UpdateControllersRequest>,
    ) -> Result<Response<UpdateConfigResponse>, Status> {
        let req = request.into_inner();
        self.update_section(
            ConfigSection::Controllers,
            &req.controllers_json,
            &req.expected_checksum,
        )
        .await
    }

    async fn add_profile(
        &self,
        request: Request<AddProfileRequest>,
    ) -> Result<Response<UpdateConfigResponse>, Status> {
        let store = self.require_config_store()?;
        let req = request.into_inner();
        let profile: config::Profile = serde_json::from_str(&req.profile_json)
            .map_err(|e| Status::invalid_argument(format!("invalid profile JSON: {}", e)))?;
        let snapshot = store
            .add_profile(profile, &req.expected_checksum)
            .await
            .map_err(config_error_to_status)?;
        self.reload_and_respond(snapshot).await
    }

    async fn update_profile(
        &self,
        request: Request<UpdateProfileRequest>,
    ) -> Result<Response<UpdateConfigResponse>, Status> {
        let store = self.require_config_store()?;
        let req = request.into_inner();
        let body: serde_json::Value = serde_json::from_str(&req.profile_json)
            .map_err(|e| Status::invalid_argument(format!("invalid profile JSON: {}", e)))?;
        // Sections the request leaves out keep their current values.
        let profile = store
            .profile_from_update(req.index as usize, body)
            .await
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        let snapshot = store
            .update_profile(req.index as usize, profile, &req.expected_checksum)
            .await
            .map_err(config_error_to_status)?;
        self.reload_and_respond(snapshot).await
    }

    async fn remove_profile(
        &self,
        request: Request<RemoveProfileRequest>,
    ) -> Result<Response<UpdateConfigResponse>, Status> {
        let store = self.require_config_store()?;
        let req = request.into_inner();
        let snapshot = store
            .remove_profile(req.index as usize, &req.expected_checksum)
            .await
            .map_err(config_error_to_status)?;
        self.reload_and_respond(snapshot).await
    }

    async fn loop_section(
        &self,
        request: Request<LoopSectionRequest>,
    ) -> Result<Response<LoopSectionResponse>, Status> {
        let section_name = request.into_inner().section_name;
        self.player
            .loop_section(&section_name)
            .await
            .map_err(|e| Status::failed_precondition(e.to_string()))?;
        Ok(Response::new(LoopSectionResponse {}))
    }

    async fn stop_section_loop(
        &self,
        _request: Request<StopSectionLoopRequest>,
    ) -> Result<Response<StopSectionLoopResponse>, Status> {
        self.player.stop_section_loop();
        Ok(Response::new(StopSectionLoopResponse {}))
    }

    async fn section_ack(
        &self,
        _request: Request<SectionAckRequest>,
    ) -> Result<Response<SectionAckResponse>, Status> {
        self.player
            .section_ack()
            .await
            .map_err(|e| Status::failed_precondition(e.to_string()))?;
        Ok(Response::new(SectionAckResponse {}))
    }

    async fn set_track_gain(
        &self,
        request: Request<SetTrackGainRequest>,
    ) -> Result<Response<SetTrackGainResponse>, Status> {
        let req = request.into_inner();
        let applied = self
            .player
            .set_track_gain(&req.track, req.gain_db as f32)
            .map_err(|e| fault_status(e.kind(), e.to_string()))?;
        Ok(Response::new(SetTrackGainResponse {
            applied_gain_db: applied as f64,
        }))
    }

    async fn set_track_mute(
        &self,
        request: Request<SetTrackMuteRequest>,
    ) -> Result<Response<SetTrackMuteResponse>, Status> {
        let req = request.into_inner();
        let muted = self
            .player
            .set_track_mute(&req.track, req.muted)
            .map_err(|e| fault_status(e.kind(), e.to_string()))?;
        Ok(Response::new(SetTrackMuteResponse { muted }))
    }

    async fn set_ambient_mode(
        &self,
        request: Request<SetAmbientModeRequest>,
    ) -> Result<Response<SetAmbientModeResponse>, Status> {
        let name = request.into_inner().mode;
        let mode = crate::dmx::engine::AmbientMode::parse_or_error(&name)
            .map_err(Status::invalid_argument)?;
        let player = self.player.clone();
        tokio::task::spawn_blocking(move || player.set_ambient_mode(mode))
            .await
            .map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(SetAmbientModeResponse {
            ambient: ambient_to_proto(self.player.ambient_status().await),
        }))
    }

    async fn cancel_auto_play(
        &self,
        _: Request<CancelAutoPlayRequest>,
    ) -> Result<Response<CancelAutoPlayResponse>, Status> {
        Ok(Response::new(CancelAutoPlayResponse {
            cancelled: self.player.cancel_waiting_auto_play(),
        }))
    }

    async fn get_track_gains(
        &self,
        _: Request<GetTrackGainsRequest>,
    ) -> Result<Response<GetTrackGainsResponse>, Status> {
        let mutes: std::collections::HashMap<String, bool> = self
            .player
            .get_track_mutes()
            .unwrap_or_default()
            .into_iter()
            .collect();
        let gains = self
            .player
            .get_track_gains()
            .unwrap_or_default()
            .into_iter()
            .map(|(track, gain_db)| TrackGain {
                muted: mutes.get(&track).copied().unwrap_or(false),
                track,
                gain_db: gain_db as f64,
            })
            .collect();
        Ok(Response::new(GetTrackGainsResponse { gains }))
    }

    async fn list_playlists(
        &self,
        request: Request<ListPlaylistsRequest>,
    ) -> Result<Response<ListPlaylistsResponse>, Status> {
        let names = self.player.list_playlists();
        let playlists = if request.into_inner().detailed {
            let loaded = self.player.playlists_snapshot();
            names
                .iter()
                .map(|name| PlaylistSummary {
                    name: name.clone(),
                    song_count: loaded.get(name).map(|p| p.songs().len()).unwrap_or(0) as u32,
                    reserved: crate::playlist::is_reserved_name(name),
                })
                .collect()
        } else {
            Vec::new()
        };
        Ok(Response::new(ListPlaylistsResponse {
            names,
            active: self.player.get_playlist().name().to_string(),
            playlists,
        }))
    }

    async fn get_playlist(
        &self,
        request: Request<GetPlaylistRequest>,
    ) -> Result<Response<GetPlaylistResponse>, Status> {
        let request = request.into_inner();
        let name = request.name;
        let playlist = if name.is_empty() {
            self.player.get_playlist()
        } else {
            self.player
                .playlists_snapshot()
                .get(&name)
                .cloned()
                .ok_or_else(|| Status::not_found(format!("Playlist '{name}' not found")))?
        };
        let mut response = playlist_response(&playlist)?;
        if request.with_library {
            // The songs a playlist could have, and each one's tracks, as the
            // web UI's editor offers them.
            let library = self.player.songs();
            for song in library.sorted_list() {
                response.available_songs.push(song.name().to_string());
                if let Some(palette) = songs::song_palette(&song) {
                    response
                        .song_palettes
                        .insert(song.name().to_string(), palette);
                }
                response.song_tracks.insert(
                    song.name().to_string(),
                    TrackNames {
                        names: song.output_track_names(),
                    },
                );
            }
        }
        if request.with_palettes {
            // Only this playlist's songs, and nothing of the library.
            for song_name in playlist.songs() {
                if let Some(palette) = playlist
                    .get_song(song_name)
                    .and_then(|song| songs::song_palette(&song))
                {
                    response.song_palettes.insert(song_name.clone(), palette);
                }
            }
        }
        Ok(Response::new(response))
    }

    async fn save_playlist(
        &self,
        request: Request<SavePlaylistRequest>,
    ) -> Result<Response<GetPlaylistResponse>, Status> {
        let req = request.into_inner();
        let name = req.name.clone();
        let store = self.require_config_store()?;
        playlists::save(&self.player, store, req).await?;
        // As GetPlaylist reports it now, after the reload.
        let playlist = self
            .player
            .playlists_snapshot()
            .get(&name)
            .cloned()
            .ok_or_else(|| Status::not_found(format!("Playlist '{name}' not found")))?;
        Ok(Response::new(playlist_response(&playlist)?))
    }

    async fn list_light_shows(
        &self,
        _: Request<ListLightShowsRequest>,
    ) -> Result<Response<ListLightShowsResponse>, Status> {
        let paths = match &self.config_store {
            Some(store) => playlists::light_shows(&self.player, store).await?,
            None => Vec::new(),
        };
        Ok(Response::new(ListLightShowsResponse { paths }))
    }

    async fn list_songs(
        &self,
        request: Request<ListSongsRequest>,
    ) -> Result<Response<ListSongsResponse>, Status> {
        let root = songs::listing_root(&self.player, self.config_store.as_deref()).await;
        let request = request.into_inner();
        // A detailed list is the web UI's: every song at once, not a page
        // that fits a Bluetooth message.
        let (budget, detail) = if request.detailed {
            (usize::MAX, songs::Detail::Full)
        } else {
            (songs::PAGE_BUDGET, songs::Detail::Brief)
        };
        Ok(Response::new(songs::list(
            &self.player,
            root.as_deref(),
            request.start,
            budget,
            detail,
        )))
    }

    async fn get_song(
        &self,
        request: Request<GetSongRequest>,
    ) -> Result<Response<GetSongResponse>, Status> {
        let name = request.into_inner().name;
        let song = songs::get(&self.player, self.config_store.as_deref(), &name).await?;
        Ok(Response::new(song))
    }

    async fn update_song_settings(
        &self,
        request: Request<UpdateSongSettingsRequest>,
    ) -> Result<Response<GetSongResponse>, Status> {
        let song = songs::update(
            &self.player,
            self.config_store.as_deref(),
            request.into_inner(),
        )
        .await?;
        Ok(Response::new(song))
    }

    async fn delete_playlist(
        &self,
        request: Request<DeletePlaylistRequest>,
    ) -> Result<Response<DeletePlaylistResponse>, Status> {
        let store = self.require_config_store()?;
        playlists::delete(&self.player, store, &request.into_inner().name).await?;
        Ok(Response::new(DeletePlaylistResponse {}))
    }

    async fn set_lock(
        &self,
        request: Request<SetLockRequest>,
    ) -> Result<Response<SetLockResponse>, Status> {
        // What the web UI's lock toggle does, and all it does.
        self.player.set_locked(request.into_inner().locked);
        Ok(Response::new(SetLockResponse {
            locked: self.player.is_locked(),
        }))
    }

    type WatchStageStream = futures_util::stream::BoxStream<'static, Result<StageUpdate, Status>>;

    /// A player with no lighting (no DMX engine, or no sampler wired) is not
    /// an error, as it is not for `GetActiveEffects`: the stream opens with
    /// an empty layout and an empty frame, and says more if lighting comes
    /// up under it.
    async fn watch_stage(
        &self,
        request: Request<WatchStageRequest>,
    ) -> Result<Response<Self::WatchStageStream>, Status> {
        let watch = StageWatch::new(self.player.clone(), request.into_inner().max_rate);
        Ok(Response::new(watch.into_stream()))
    }

    type WatchStream = watch::WatchStream;

    /// What the web UI watches (playback, logs, waveform, hardware, reloads),
    /// as one stream: see [`watch::watch`]. A read, so open while locked.
    async fn watch(
        &self,
        request: Request<WatchRequest>,
    ) -> Result<Response<Self::WatchStream>, Status> {
        Ok(Response::new(watch::watch(
            self.player.clone(),
            request.into_inner(),
        )))
    }

    type WatchStatusStream = remote::StatusStream;

    /// The compact status Bluetooth pushes, as a stream: see
    /// [`remote::watch`]. A read, so open while locked.
    async fn watch_status(
        &self,
        _request: Request<WatchStatusRequest>,
    ) -> Result<Response<Self::WatchStatusStream>, Status> {
        Ok(Response::new(remote::watch(self.player.clone())))
    }

    async fn get_network_info(
        &self,
        _request: Request<GetNetworkInfoRequest>,
    ) -> Result<Response<GetNetworkInfoResponse>, Status> {
        Ok(Response::new(remote::network_info(&self.player)))
    }

    async fn get_delivery(
        &self,
        _request: Request<crate::proto::player::v1::GetDeliveryRequest>,
    ) -> Result<Response<crate::proto::player::v1::Delivery>, Status> {
        Ok(Response::new(delivery::get(&self.player).await?))
    }

    /// Takes what has arrived, as whoever sent it: the lock guard named
    /// them on the request.
    async fn take(
        &self,
        request: Request<crate::proto::player::v1::TakeRequest>,
    ) -> Result<Response<crate::proto::player::v1::TakeResponse>, Status> {
        let by = sender(&request);
        Ok(Response::new(delivery::take(&self.player, by).await?))
    }

    async fn cancel_take(
        &self,
        request: Request<crate::proto::player::v1::CancelTakeRequest>,
    ) -> Result<Response<crate::proto::player::v1::CancelTakeResponse>, Status> {
        let by = sender(&request);
        Ok(Response::new(delivery::cancel(&self.player, by).await?))
    }

    async fn not_now(
        &self,
        request: Request<crate::proto::player::v1::NotNowRequest>,
    ) -> Result<Response<crate::proto::player::v1::NotNowResponse>, Status> {
        let by = sender(&request);
        let version = request.into_inner().version;
        Ok(Response::new(
            delivery::not_now(&self.player, by, version).await?,
        ))
    }

    async fn undo(
        &self,
        _request: Request<crate::proto::player::v1::UndoRequest>,
    ) -> Result<Response<crate::proto::player::v1::UndoResponse>, Status> {
        Ok(Response::new(delivery::undo(&self.player).await?))
    }

    async fn use_set_aside(
        &self,
        request: Request<crate::proto::player::v1::UseSetAsideRequest>,
    ) -> Result<Response<crate::proto::player::v1::UseSetAsideResponse>, Status> {
        let request = request.into_inner();
        Ok(Response::new(
            delivery::use_set_aside(&self.player, request.unit, request.rigs).await?,
        ))
    }

    type GetLightingAssetStream = asset::AssetStream;

    /// The web UI's `/lighting-assets/`, read the same way, in chunks.
    async fn get_lighting_asset(
        &self,
        request: Request<GetLightingAssetRequest>,
    ) -> Result<Response<Self::GetLightingAssetStream>, Status> {
        let request = request.into_inner();
        let project = self
            .config_store
            .as_ref()
            .map(|store| crate::util::project_dir_of(store.path()));
        let stream = asset::open(project, request.path, request.gzip).await?;
        Ok(Response::new(stream))
    }
}

/// A playlist as `GetPlaylist` reports it.
#[allow(clippy::result_large_err)]
fn playlist_response(playlist: &crate::playlist::Playlist) -> Result<GetPlaylistResponse, Status> {
    let settings = playlist_settings::Reported::of_loaded(playlist);
    let entries = playlist
        .songs()
        .iter()
        .zip(settings.entries)
        .map(|(song_name, settings)| {
            let duration = playlist
                .get_song(song_name)
                .map(|song| prost_types::Duration::try_from(song.length()))
                .transpose()
                .map_err(|e| Status::internal(e.to_string()))?;
            Ok(PlaylistEntry {
                song_name: song_name.clone(),
                duration,
                settings: Some(settings),
            })
        })
        .collect::<Result<Vec<_>, Status>>()?;
    Ok(GetPlaylistResponse {
        name: playlist.name().to_string(),
        entries,
        position: playlist.entry().map(|index| index as u32),
        ambient: settings.ambient,
        revision: settings.revision,
        available_songs: Vec::new(),
        song_tracks: std::collections::HashMap::new(),
        song_palettes: std::collections::HashMap::new(),
    })
}

#[cfg(test)]
mod test {
    use std::{collections::HashMap, error::Error, sync::Arc, time::Duration};

    use tonic::transport::Channel;

    use crate::{
        config,
        controller::{Driver as _, grpc::Driver},
        playlist,
        proto::player::v1::{
            GetPlaylistRequest, ListPlaylistsRequest, LoopSectionRequest, NextRequest, PlayRequest,
            PreviousRequest, StatusRequest, StopRequest, StopSectionLoopRequest,
            SwitchToPlaylistRequest, player_service_client::PlayerServiceClient,
        },
        songs,
        testutil::eventually,
    };

    use super::Player;

    /// An empty playlist is not "a song is already playing".
    ///
    /// `Player::play` answers `Ok(None)` for three different situations and
    /// says which for none of them; the reply reads the state, so a song that
    /// failed to load, leaving the playlist empty, is not reported as one
    /// already playing.
    #[tokio::test(flavor = "multi_thread")]
    async fn play_on_an_empty_playlist_says_so() -> Result<(), Box<dyn Error>> {
        let empty = tempfile::tempdir()?;
        let songs = songs::get_all_songs(empty.path())?;
        let mut playlists = HashMap::new();
        playlists.insert("all_songs".to_string(), playlist::from_songs(songs)?);
        let player = Player::new(
            playlists,
            "all_songs".to_string(),
            &config::Player::new(
                vec![],
                Some(config::Audio::new("mock-device")),
                Some(config::Midi::new("mock-midi-device", None)),
                None,
                HashMap::new(),
                empty.path().to_str().expect("path"),
            ),
            None,
        )?;
        player.await_hardware_ready().await;

        let server = super::PlayerServer::new(player);
        let status = crate::proto::player::v1::player_service_server::PlayerService::play(
            &server,
            tonic::Request::new(PlayRequest {}),
        )
        .await
        .expect_err("an empty playlist cannot play");

        assert!(
            status.message().contains("playlist is empty"),
            "expected the empty playlist to be named, got: {}",
            status.message()
        );
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc() -> Result<(), Box<dyn Error>> {
        let player = crate::testutil::player::assets_player()
            .midi("mock-midi-device")
            .build()?;
        player.await_hardware_ready().await;
        let binding = player
            .audio_device()
            .expect("audio device should be present");
        let device = binding.to_mock()?;

        let mut client = serve_grpc(player.clone()).await?;

        // Verify initial playlist name in status
        let resp = client.status(StatusRequest {}).await?;
        let status = resp.into_inner();
        assert_eq!(
            status.playlist_name, "playlist",
            "Initial playlist name should be 'playlist'"
        );

        println!("Playlist -> Song 1");
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 1");

        let resp = client.next(NextRequest {}).await?;
        println!("Playlist -> Song 3");
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 3");
        assert_eq!(resp.into_inner().song.unwrap().name, "Song 3");

        let resp = client.previous(PreviousRequest {}).await?;
        println!("Playlist -> Song 1");
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 1");
        assert_eq!(resp.into_inner().song.unwrap().name, "Song 1");

        println!("Switch to AllSongs");
        let _ = client
            .switch_to_playlist(SwitchToPlaylistRequest {
                playlist_name: "all_songs".to_string(),
            })
            .await?;
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 1");

        // Verify playlist name changed to "all_songs" in status
        let resp = client.status(StatusRequest {}).await?;
        let status = resp.into_inner();
        assert_eq!(
            status.playlist_name, "all_songs",
            "Playlist name should be 'all_songs' after switching"
        );

        let resp = client.next(NextRequest {}).await?;
        println!("AllSongs -> Song 10");
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 10");
        assert_eq!(resp.into_inner().song.unwrap().name, "Song 10");

        let resp = client.next(NextRequest {}).await?;
        println!("AllSongs -> Song 2");
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 2");
        assert_eq!(resp.into_inner().song.unwrap().name, "Song 2");

        let resp = client.next(NextRequest {}).await?;
        println!("AllSongs -> Song 3");
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 3");
        assert_eq!(resp.into_inner().song.unwrap().name, "Song 3");

        let _ = client
            .switch_to_playlist(SwitchToPlaylistRequest {
                playlist_name: "playlist".to_string(),
            })
            .await?;
        println!("Switch to Playlist");
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 1");

        // Verify playlist name changed back to "playlist" in status
        let resp = client.status(StatusRequest {}).await?;
        let status = resp.into_inner();
        assert_eq!(
            status.playlist_name, "playlist",
            "Playlist name should be 'playlist' after switching back"
        );

        let resp = client.next(NextRequest {}).await?;
        println!("Playlist -> Song 3");
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 3");
        assert_eq!(resp.into_inner().song.unwrap().name, "Song 3");

        let resp = client.play(PlayRequest {}).await?;
        assert_eq!(resp.into_inner().song.unwrap().name, "Song 3");

        // Playlist should have moved to next song.
        eventually(
            || player.get_playlist().current().unwrap().name() == "Song 5",
            format!(
                "Song never moved to next, on song {}",
                player.get_playlist().current().unwrap().name()
            )
            .as_str(),
        );
        let resp = client.status(StatusRequest {}).await?;
        let status = resp.into_inner();
        assert_eq!(
            status.playlist_name, "playlist",
            "Playlist name should still be 'playlist' after playback"
        );
        assert_eq!(status.current_song.unwrap().name, "Song 5");

        // Play a song and cancel it.
        let resp = client.play(PlayRequest {}).await?;
        println!("Play Song 5.");
        eventually(|| device.is_playing(), "Song never started playing");
        assert_eq!(resp.into_inner().song.unwrap().name, "Song 5");

        let resp = client.stop(StopRequest {}).await?;
        eventually(|| !device.is_playing(), "Song never stopped playing");
        assert_eq!(resp.into_inner().song.unwrap().name, "Song 5");

        // Player should not have moved to the next song.
        assert_eq!(player.get_playlist().current().unwrap().name(), "Song 5");

        Ok(())
    }

    /// A player + gRPC client pair on an ephemeral port.
    async fn setup_grpc() -> Result<
        (
            Arc<Player>,
            PlayerServiceClient<Channel>,
            Arc<crate::audio::mock::Device>,
        ),
        Box<dyn Error>,
    > {
        setup_grpc_with_mappings(HashMap::new()).await
    }

    async fn setup_grpc_with_mappings(
        track_mappings: HashMap<String, Vec<u16>>,
    ) -> Result<
        (
            Arc<Player>,
            PlayerServiceClient<Channel>,
            Arc<crate::audio::mock::Device>,
        ),
        Box<dyn Error>,
    > {
        let player = crate::testutil::player::assets_player()
            .midi("mock-midi-device")
            .track_mappings(track_mappings)
            .build()?;
        player.await_hardware_ready().await;
        // Players start locked; these tests exercise the handlers, not the lock.
        player.set_locked(false);
        let device = player.audio_device().expect("audio device").to_mock()?;
        let client = serve_grpc(player.clone()).await?;
        Ok((player, client, device))
    }

    /// Plays a song long enough to act on while it plays
    /// ([`to_a_long_song`](crate::testutil::player::to_a_long_song)).
    async fn play_a_long_song(
        player: &Player,
        client: &mut PlayerServiceClient<Channel>,
        device: &crate::audio::mock::Device,
    ) -> Result<(), Box<dyn Error>> {
        crate::testutil::player::to_a_long_song(player).await?;
        let played = client.play(PlayRequest {}).await?.into_inner().song;
        assert_eq!(played.map(|song| song.name), Some("Song 5".to_string()));
        eventually(|| device.is_playing(), "Song never started playing");
        Ok(())
    }

    /// Serves `player` over gRPC on a port the OS picks; a client for it.
    async fn serve_grpc(
        player: Arc<Player>,
    ) -> Result<PlayerServiceClient<Channel>, Box<dyn Error>> {
        // Port 0: the server binds one the OS picks, and says which.
        let driver = Driver::new(config::GrpcController::new(0), player.clone())?;
        drop(driver.monitor_events());
        let port = driver.bound.port().await;
        Ok(PlayerServiceClient::connect(format!("http://127.0.0.1:{port}")).await?)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_track_gains() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::{GetTrackGainsRequest, SetTrackGainRequest};

        let mappings = HashMap::from([
            ("click".to_string(), vec![1]),
            ("keys".to_string(), vec![2]),
        ]);
        let (_player, mut client, _device) = setup_grpc_with_mappings(mappings).await?;

        // All tracks start at unity.
        let gains = client
            .get_track_gains(GetTrackGainsRequest {})
            .await?
            .into_inner()
            .gains;
        assert_eq!(gains.len(), 2);
        assert!(gains.iter().all(|g| g.gain_db == 0.0));

        // Set returns the applied value.
        let resp = client
            .set_track_gain(SetTrackGainRequest {
                track: "click".to_string(),
                gain_db: -6.0,
            })
            .await?
            .into_inner();
        assert_eq!(resp.applied_gain_db, -6.0);

        // Out-of-range values are clamped.
        let resp = client
            .set_track_gain(SetTrackGainRequest {
                track: "keys".to_string(),
                gain_db: 20.0,
            })
            .await?
            .into_inner();
        assert_eq!(resp.applied_gain_db, 12.0);

        // Get reflects the changes.
        let gains = client
            .get_track_gains(GetTrackGainsRequest {})
            .await?
            .into_inner()
            .gains;
        let by_name: HashMap<String, f64> =
            gains.into_iter().map(|g| (g.track, g.gain_db)).collect();
        assert_eq!(by_name["click"], -6.0);
        assert_eq!(by_name["keys"], 12.0);

        // Unknown track is an invalid argument.
        let status = client
            .set_track_gain(SetTrackGainRequest {
                track: "nope".to_string(),
                gain_db: 0.0,
            })
            .await
            .unwrap_err();
        assert_eq!(status.code(), tonic::Code::InvalidArgument);

        // Non-finite gain is an invalid argument.
        let status = client
            .set_track_gain(SetTrackGainRequest {
                track: "click".to_string(),
                gain_db: f64::NAN,
            })
            .await
            .unwrap_err();
        assert_eq!(status.code(), tonic::Code::InvalidArgument);

        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_stop_when_not_playing() -> Result<(), Box<dyn Error>> {
        let (_player, mut client, _device) = setup_grpc().await?;

        let result = client.stop(StopRequest {}).await;
        assert!(result.is_err(), "stop() when idle should fail");
        let status = result.unwrap_err();
        assert_eq!(status.code(), tonic::Code::FailedPrecondition);
        assert!(status.message().contains("not playing"));

        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_list_playlists() -> Result<(), Box<dyn Error>> {
        let (player, mut client, _device) = setup_grpc().await?;

        let listed = client
            .list_playlists(ListPlaylistsRequest::default())
            .await?;
        let listed = listed.into_inner();
        assert_eq!(listed.names, player.list_playlists());
        assert_eq!(listed.names, ["all_songs", "playlist"]);
        assert_eq!(listed.active, "playlist");

        client
            .switch_to_playlist(SwitchToPlaylistRequest {
                playlist_name: "all_songs".to_string(),
            })
            .await?;
        let listed = client
            .list_playlists(ListPlaylistsRequest::default())
            .await?;
        assert_eq!(listed.into_inner().active, "all_songs");
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_get_playlist() -> Result<(), Box<dyn Error>> {
        let (player, mut client, _device) = setup_grpc().await?;

        // An empty name is the active playlist.
        let active = client
            .get_playlist(GetPlaylistRequest {
                name: String::new(),
                ..Default::default()
            })
            .await?
            .into_inner();
        assert_eq!(active.name, "playlist");
        let songs: Vec<&str> = active
            .entries
            .iter()
            .map(|e| e.song_name.as_str())
            .collect();
        assert_eq!(songs, *player.get_playlist().songs());
        assert!(active.entries.iter().all(|e| e.duration.is_some()));
        assert_eq!(active.position, Some(0));

        // Moving the playlist moves the position.
        client.next(NextRequest {}).await?;
        let moved = client
            .get_playlist(GetPlaylistRequest {
                name: "playlist".to_string(),
                ..Default::default()
            })
            .await?
            .into_inner();
        assert_eq!(moved.position, Some(1));

        // A playlist by name, whether or not it is active.
        let all = client
            .get_playlist(GetPlaylistRequest {
                name: "all_songs".to_string(),
                ..Default::default()
            })
            .await?
            .into_inner();
        assert_eq!(all.name, "all_songs");
        assert_eq!(all.entries.len(), 10);
        assert_eq!(all.position, Some(0));

        let status = client
            .get_playlist(GetPlaylistRequest {
                name: "nonexistent".to_string(),
                ..Default::default()
            })
            .await
            .expect_err("an unknown playlist is not found");
        assert_eq!(status.code(), tonic::Code::NotFound);
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_play_already_playing() -> Result<(), Box<dyn Error>> {
        let (player, mut client, device) = setup_grpc().await?;

        // First play should succeed.
        play_a_long_song(&player, &mut client, &device).await?;

        // Second play while already playing should fail, naming why by key.
        let status = client.play(PlayRequest {}).await.unwrap_err();
        assert_eq!(status.code(), tonic::Code::FailedPrecondition);
        assert_eq!(
            status
                .metadata()
                .get(crate::player::PLAY_DECLINED_KEY)
                .map(|v| v.to_str().unwrap()),
            Some("already_playing")
        );

        client.stop(StopRequest {}).await?;
        eventually(|| !device.is_playing(), "Song never stopped");
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_switch_to_invalid_playlist() -> Result<(), Box<dyn Error>> {
        let (_player, mut client, _device) = setup_grpc().await?;

        let result = client
            .switch_to_playlist(SwitchToPlaylistRequest {
                playlist_name: "nonexistent".to_string(),
            })
            .await;
        assert!(result.is_err());
        let status = result.unwrap_err();
        assert_eq!(status.code(), tonic::Code::NotFound);

        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_status_shows_current_song() -> Result<(), Box<dyn Error>> {
        let (_player, mut client, _device) = setup_grpc().await?;

        let resp = client.status(StatusRequest {}).await?;
        let status = resp.into_inner();
        assert!(!status.playing);
        assert!(status.elapsed.is_none());
        assert!(status.current_song.is_some());
        assert_eq!(status.current_song.unwrap().name, "Song 1");

        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_stop_samples() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::StopSamplesRequest;

        let (_player, mut client, _device) = setup_grpc().await?;

        // stop_samples should always succeed, even with no active samples.
        client.stop_samples(StopSamplesRequest {}).await?;

        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_play_from() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::PlayFromRequest;

        let (_player, mut client, _device) = setup_grpc().await?;

        // play_from with a start time should succeed and return the song.
        let start = prost_types::Duration {
            seconds: 0,
            nanos: 250_000_000,
        };
        let resp = client
            .play_from(PlayFromRequest {
                start_time: Some(start),
            })
            .await?;
        let song = resp.into_inner().song;
        assert!(song.is_some());
        assert_eq!(song.unwrap().name, "Song 1");

        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_pause_resume_and_stop() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::{PauseRequest, PlayFromRequest};

        // The assets' songs are half a second long: a slow runner could finish
        // one before the pause reached it. Twenty seconds leaves no race.
        let dir = tempfile::tempdir()?;
        let song_dir = dir.path().join("songs").join("long");
        std::fs::create_dir_all(&song_dir)?;
        std::fs::copy("assets/20-sec-long.wav", song_dir.join("track.wav"))?;
        std::fs::write(
            song_dir.join("song.yaml"),
            "name: Long\ntracks:\n- name: track\n  file: track.wav\n  file_channel: 1\n",
        )?;
        let songs = songs::get_all_songs(&dir.path().join("songs"))?;
        let playlists = HashMap::from([("all_songs".to_string(), playlist::from_songs(songs)?)]);
        let player = Player::new(
            playlists,
            "all_songs".to_string(),
            &config::Player::new(
                vec![],
                Some(config::Audio::new("mock-device")),
                None,
                None,
                HashMap::new(),
                "songs",
            ),
            None,
        )?;
        player.await_hardware_ready().await;
        let device = player.audio_device().expect("audio device").to_mock()?;
        let mut client = serve_grpc(player.clone()).await?;
        player.set_locked(true);
        let start = Duration::from_millis(250);
        client
            .play_from(PlayFromRequest {
                start_time: Some(start.try_into()?),
            })
            .await?;
        client.pause(PauseRequest {}).await?;
        let held = player.pending_start().expect("pause keeps a resume point");
        assert!(player.is_paused());
        assert!(held >= start);
        client.play(PlayRequest {}).await?;
        assert!(player.elapsed().await?.expect("song resumed") >= held);
        eventually(|| device.is_playing(), "the song never resumed");
        client.pause(PauseRequest {}).await?;
        client.stop(StopRequest {}).await?;
        assert!(!player.is_paused());
        assert_eq!(player.pending_start(), None);
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_play_from_no_time() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::PlayFromRequest;

        let (_player, mut client, device) = setup_grpc().await?;

        // play_from with no start_time should default to beginning.
        let resp = client
            .play_from(PlayFromRequest { start_time: None })
            .await?;
        assert!(resp.into_inner().song.is_some());
        eventually(|| device.is_playing(), "Song never started playing");

        client.stop(StopRequest {}).await?;
        eventually(|| !device.is_playing(), "Song never stopped");
        Ok(())
    }

    /// While a song plays the player stays on it, and the reply says so:
    /// the song answered is the one the player is on, as MCP answers.
    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_next_while_playing() -> Result<(), Box<dyn Error>> {
        let (player, mut client, device) = setup_grpc().await?;

        client.play(PlayRequest {}).await?;
        eventually(|| device.is_playing(), "Song never started playing");

        let current = player.get_playlist().current().unwrap().name().to_string();
        let result = client.next(NextRequest {}).await?.into_inner();
        assert_eq!(result.song.unwrap().name, current);
        assert_eq!(player.get_playlist().current().unwrap().name(), current);

        client.stop(StopRequest {}).await?;
        eventually(|| !device.is_playing(), "Song never stopped");
        Ok(())
    }

    fn navigate_request(
        position: u32,
        name: &str,
    ) -> crate::proto::player::v1::NavigateToSongRequest {
        crate::proto::player::v1::NavigateToSongRequest {
            position,
            song_name: name.to_string(),
        }
    }

    /// Navigating to an entry makes it current and does not play it.
    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_navigate_to_song_stopped() -> Result<(), Box<dyn Error>> {
        let (player, mut client, device) = setup_grpc().await?;

        let names: Vec<String> = player.get_playlist().songs().clone();
        let last = names.len() - 1;
        assert_ne!(player.get_playlist().entry(), Some(last));

        let result = client
            .navigate_to_song(navigate_request(last as u32, &names[last]))
            .await?
            .into_inner();
        assert_eq!(result.song.unwrap().name, names[last]);
        assert_eq!(player.get_playlist().entry(), Some(last));
        assert!(!device.is_playing());
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_navigate_to_song_refusals() -> Result<(), Box<dyn Error>> {
        let (player, mut client, _device) = setup_grpc().await?;
        let before = player.get_playlist().entry();
        let first = player.get_playlist().songs()[0].clone();

        // Past the end: OUT_OF_RANGE, as nothing else in the service has a
        // position to be out of.
        let status = client
            .navigate_to_song(navigate_request(999, ""))
            .await
            .unwrap_err();
        assert_eq!(status.code(), tonic::Code::OutOfRange);

        // A name that is not the entry's: the playlist changed.
        let status = client
            .navigate_to_song(navigate_request(1, "no such song"))
            .await
            .unwrap_err();
        assert_eq!(status.code(), tonic::Code::FailedPrecondition);
        assert!(status.message().contains("playlist has changed"));
        assert_ne!(player.get_playlist().songs()[1], first);
        assert_eq!(player.get_playlist().entry(), before);
        Ok(())
    }

    /// While a song plays the player stays on it, as for Next.
    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_navigate_to_song_while_playing() -> Result<(), Box<dyn Error>> {
        let (player, mut client, device) = setup_grpc().await?;

        play_a_long_song(&player, &mut client, &device).await?;

        let current = player.get_playlist().current().unwrap().name().to_string();
        let other = player.get_playlist().songs()[1].clone();
        let result = client
            .navigate_to_song(navigate_request(1, &other))
            .await?
            .into_inner();
        assert_eq!(result.song.unwrap().name, current);
        assert_eq!(player.get_playlist().current().unwrap().name(), current);

        client.stop(StopRequest {}).await?;
        eventually(|| !device.is_playing(), "Song never stopped");
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_previous_while_playing() -> Result<(), Box<dyn Error>> {
        let (player, mut client, device) = setup_grpc().await?;

        // Song 5 is the third: previous has somewhere to go.
        play_a_long_song(&player, &mut client, &device).await?;

        let current = player.get_playlist().current().unwrap().name().to_string();
        let result = client.previous(PreviousRequest {}).await?.into_inner();
        assert_eq!(result.song.unwrap().name, current);
        assert_eq!(player.get_playlist().current().unwrap().name(), current);

        client.stop(StopRequest {}).await?;
        eventually(|| !device.is_playing(), "Song never stopped");
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_get_active_effects() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::GetActiveEffectsRequest;

        let (_player, mut client, _device) = setup_grpc().await?;

        // With no DMX engine, should return a "no engine" message.
        let resp = client
            .get_active_effects(GetActiveEffectsRequest {})
            .await?;
        let effects = resp.into_inner().active_effects;
        assert!(!effects.is_empty());

        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_get_cues() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::GetCuesRequest;

        let (_player, mut client, _device) = setup_grpc().await?;

        // Without a lighting timeline, should return an empty cues list.
        let resp = client.get_cues(GetCuesRequest {}).await?;
        let cues = resp.into_inner().cues;
        assert!(cues.is_empty());

        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_status_while_playing() -> Result<(), Box<dyn Error>> {
        let (player, mut client, device) = setup_grpc().await?;

        play_a_long_song(&player, &mut client, &device).await?;

        // play_start_time is set asynchronously after clock.start(), so
        // elapsed may briefly be None even though playing is true. Poll.
        let deadline = std::time::Instant::now() + crate::testutil::PATIENCE;
        loop {
            let resp = client.status(StatusRequest {}).await?;
            let status = resp.into_inner();
            assert!(status.playing);
            if status.elapsed.is_some() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "elapsed should have a value while playing"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        client.stop(StopRequest {}).await?;
        eventually(|| !device.is_playing(), "Song never stopped");
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_switch_to_playlist() -> Result<(), Box<dyn Error>> {
        let (player, mut client, _device) = setup_grpc().await?;

        // Start on "playlist", switch to "all_songs" successfully.
        assert_eq!(player.get_playlist().name(), "playlist");
        let resp = client
            .switch_to_playlist(SwitchToPlaylistRequest {
                playlist_name: "all_songs".to_string(),
            })
            .await;
        assert!(
            resp.is_ok(),
            "switch_to_playlist with valid name should succeed"
        );
        assert_eq!(player.get_playlist().name(), "all_songs");

        // Switch back to "playlist".
        client
            .switch_to_playlist(SwitchToPlaylistRequest {
                playlist_name: "playlist".to_string(),
            })
            .await?;
        assert_eq!(player.get_playlist().name(), "playlist");

        Ok(())
    }

    /// An unknown playlist is not found, a song playing refuses the switch
    /// (told apart from not found by its code), and the lock does not stand
    /// in its way.
    #[tokio::test(flavor = "multi_thread")]
    async fn switching_playlists_answers_as_the_web_ui_did() -> Result<(), Box<dyn Error>> {
        let (player, mut client, device) = setup_grpc().await?;
        let err = client
            .switch_to_playlist(SwitchToPlaylistRequest {
                playlist_name: "nonexistent".to_string(),
            })
            .await
            .expect_err("an unknown playlist is not found");
        assert_eq!(err.code(), tonic::Code::NotFound);

        // A playback control: open while locked.
        player.set_locked(true);
        client
            .switch_to_playlist(SwitchToPlaylistRequest {
                playlist_name: "all_songs".to_string(),
            })
            .await?;
        assert_eq!(player.get_playlist().name(), "all_songs");
        player.set_locked(false);

        play_a_long_song(&player, &mut client, &device).await?;
        let err = client
            .switch_to_playlist(SwitchToPlaylistRequest {
                playlist_name: "playlist".to_string(),
            })
            .await
            .expect_err("a song is playing");
        assert_eq!(err.code(), tonic::Code::FailedPrecondition);
        assert_eq!(player.get_playlist().name(), "all_songs");
        client.stop(StopRequest {}).await?;
        eventually(|| !device.is_playing(), "Song never stopped");
        Ok(())
    }

    /// The lock toggle, which the web UI uses: it answers
    /// the lock as it now stands, and it is open while locked (the way to
    /// unlock), as the lock policy lists it.
    #[tokio::test(flavor = "multi_thread")]
    async fn set_lock_answers_the_lock_and_is_open_while_locked() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::SetLockRequest;
        let (player, mut client, _device) = setup_grpc().await?;
        let locked = client
            .set_lock(SetLockRequest { locked: true })
            .await?
            .into_inner();
        assert!(locked.locked);
        assert!(player.is_locked());
        // Locking again, and unlocking, while locked.
        assert!(
            client
                .set_lock(SetLockRequest { locked: true })
                .await?
                .into_inner()
                .locked
        );
        let unlocked = client
            .set_lock(SetLockRequest { locked: false })
            .await?
            .into_inner();
        assert!(!unlocked.locked);
        assert!(!player.is_locked());
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_get_config_no_store() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::GetConfigRequest;

        let (_player, mut client, _device) = setup_grpc().await?;

        // The test setup creates a PlayerServer without a config store,
        // so get_config should return UNIMPLEMENTED.
        let result = client.get_config(GetConfigRequest {}).await;
        assert!(
            result.is_err(),
            "get_config without config store should fail"
        );
        let status = result.unwrap_err();
        assert_eq!(
            status.code(),
            tonic::Code::Unimplemented,
            "Expected UNIMPLEMENTED when no config store is available"
        );
        assert!(status.message().contains("config store not available"));

        Ok(())
    }

    /// A server over a config store made from `songs: assets/songs`, and
    /// the store.
    async fn served_config_store() -> Result<
        (
            super::PlayerServer,
            Arc<config::ConfigStore>,
            tempfile::TempDir,
        ),
        Box<dyn Error>,
    > {
        let (player, _client, _device) = setup_grpc().await?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, "songs: assets/songs\n")?;
        let store = Arc::new(config::ConfigStore::new(
            config::Player::deserialize(&path)?,
            path,
        ));
        player.set_config_store(store.clone());
        let server = super::PlayerServer::with_config_store(player, store.clone());
        Ok((server, store, dir))
    }

    /// The config as written and its checksum: the checksum a save presents.
    #[tokio::test(flavor = "multi_thread")]
    async fn get_config_answers_the_yaml_and_its_checksum() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::{GetConfigRequest, player_service_server::PlayerService};

        let (server, store, _dir) = served_config_store().await?;
        let reply = server
            .get_config(tonic::Request::new(GetConfigRequest {}))
            .await?
            .into_inner();
        assert!(reply.yaml.contains("songs"), "{}", reply.yaml);
        assert!(!reply.checksum.is_empty());
        assert_eq!((reply.yaml, reply.checksum), store.read_yaml().await?);
        Ok(())
    }

    /// A profile is added, updated and removed by index, each against the
    /// checksum the last answer gave, and each answer is the config after it
    /// with what became of the hardware reload.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_profile_is_added_updated_and_removed_by_index() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::{
            AddProfileRequest, RemoveProfileRequest, UpdateProfileRequest,
            player_service_server::PlayerService,
        };

        let (server, store, _dir) = served_config_store().await?;
        let (_, checksum) = store.read_yaml().await?;

        let added = server
            .add_profile(tonic::Request::new(AddProfileRequest {
                profile_json: r#"{"hostname": "original"}"#.to_string(),
                expected_checksum: checksum.clone(),
            }))
            .await?
            .into_inner();
        assert!(added.yaml.contains("original"), "{}", added.yaml);
        assert_ne!(added.checksum, checksum);
        assert_eq!(
            (added.yaml.clone(), added.checksum.clone()),
            store.read_yaml().await?
        );
        assert!(added.applied);
        assert_eq!(added.reload, "applied");
        assert_eq!(added.awaits_reload, None);
        assert_eq!(added.songs_error, None);

        let updated = server
            .update_profile(tonic::Request::new(UpdateProfileRequest {
                index: 0,
                profile_json: r#"{"hostname": "updated"}"#.to_string(),
                expected_checksum: added.checksum.clone(),
            }))
            .await?
            .into_inner();
        assert!(updated.yaml.contains("updated"), "{}", updated.yaml);
        assert!(!updated.yaml.contains("original"), "{}", updated.yaml);
        assert_eq!(updated.yaml, store.read_yaml().await?.0);

        let removed = server
            .remove_profile(tonic::Request::new(RemoveProfileRequest {
                index: 0,
                expected_checksum: updated.checksum.clone(),
            }))
            .await?
            .into_inner();
        assert!(!removed.yaml.contains("updated"), "{}", removed.yaml);
        assert!(!removed.checksum.is_empty());
        assert_eq!(removed.checksum, store.read_yaml().await?.1);
        Ok(())
    }

    /// A profile write against a checksum that is not the config's is
    /// refused, and the config is left as it was: someone else changed it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_profile_write_against_a_stale_checksum_is_refused() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::{
            AddProfileRequest, RemoveProfileRequest, UpdateProfileRequest,
            player_service_server::PlayerService,
        };

        let (server, store, _dir) = served_config_store().await?;
        let (_, checksum) = store.read_yaml().await?;
        server
            .add_profile(tonic::Request::new(AddProfileRequest {
                profile_json: r#"{"hostname": "kept"}"#.to_string(),
                expected_checksum: checksum.clone(),
            }))
            .await?;
        let before = store.read_yaml().await?;

        let stale = |status: tonic::Status, rpc: &str| {
            assert_eq!(status.code(), tonic::Code::FailedPrecondition, "{rpc}");
        };
        stale(
            server
                .add_profile(tonic::Request::new(AddProfileRequest {
                    profile_json: r#"{"hostname": "other"}"#.to_string(),
                    expected_checksum: "wrong-checksum".to_string(),
                }))
                .await
                .expect_err("AddProfile"),
            "AddProfile",
        );
        stale(
            server
                .update_profile(tonic::Request::new(UpdateProfileRequest {
                    index: 0,
                    profile_json: r#"{"hostname": "other"}"#.to_string(),
                    expected_checksum: "wrong-checksum".to_string(),
                }))
                .await
                .expect_err("UpdateProfile"),
            "UpdateProfile",
        );
        stale(
            server
                .remove_profile(tonic::Request::new(RemoveProfileRequest {
                    index: 0,
                    expected_checksum: "wrong-checksum".to_string(),
                }))
                .await
                .expect_err("RemoveProfile"),
            "RemoveProfile",
        );
        // An empty checksum, as a caller that sent none, is as stale.
        stale(
            server
                .remove_profile(tonic::Request::new(RemoveProfileRequest {
                    index: 0,
                    expected_checksum: String::new(),
                }))
                .await
                .expect_err("RemoveProfile without a checksum"),
            "RemoveProfile without a checksum",
        );
        assert_eq!(store.read_yaml().await?, before);
        Ok(())
    }

    /// A profile that is not valid, or an index that is not there, is the
    /// caller's to fix, and nothing is saved.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_profile_write_that_is_not_valid_is_an_invalid_argument() -> Result<(), Box<dyn Error>>
    {
        use crate::proto::player::v1::{
            AddProfileRequest, RemoveProfileRequest, UpdateProfileRequest,
            player_service_server::PlayerService,
        };

        let (server, store, _dir) = served_config_store().await?;
        let before = store.read_yaml().await?;

        let missing = server
            .update_profile(tonic::Request::new(UpdateProfileRequest {
                index: 999,
                profile_json: r#"{"hostname": "test"}"#.to_string(),
                expected_checksum: before.1.clone(),
            }))
            .await
            .expect_err("a profile that is not there");
        assert_eq!(missing.code(), tonic::Code::InvalidArgument);
        assert!(missing.message().contains("index"), "{missing}");

        let missing = server
            .remove_profile(tonic::Request::new(RemoveProfileRequest {
                index: 999,
                expected_checksum: before.1.clone(),
            }))
            .await
            .expect_err("a profile that is not there");
        assert_eq!(missing.code(), tonic::Code::InvalidArgument);

        let not_json = server
            .add_profile(tonic::Request::new(AddProfileRequest {
                profile_json: "not json".to_string(),
                expected_checksum: before.1.clone(),
            }))
            .await
            .expect_err("a profile that is not JSON");
        assert_eq!(not_json.code(), tonic::Code::InvalidArgument);

        // A mapping to channel 0 (channels count from 1) fails the
        // profile's own validation.
        let invalid = server
            .add_profile(tonic::Request::new(AddProfileRequest {
                profile_json: r#"{"audio": {"device": "d", "track_mappings": {"kick": [0]}}}"#
                    .to_string(),
                expected_checksum: before.1.clone(),
            }))
            .await
            .expect_err("a profile that does not validate");
        assert_eq!(invalid.code(), tonic::Code::InvalidArgument);

        assert_eq!(store.read_yaml().await?, before);
        Ok(())
    }

    /// A reply says which reload it was, the generation a deferred one waits
    /// for and the process that counts it, and a song reload that failed
    /// beside it: what the web UI's notice is made of.
    #[test]
    fn a_config_update_reply_says_which_reload_it_was() {
        use crate::player::{ConfigApply, ConfigChange};
        let snapshot = || config::store::ConfigSnapshot {
            config: config::Player::default(),
            yaml: "songs: songs\n".to_string(),
            checksum: "abc".to_string(),
            migrated: None,
        };
        let reply = |change: ConfigChange| {
            super::snapshot_to_update_response(snapshot(), change)
                .unwrap()
                .into_inner()
        };

        let applied = reply(ConfigApply::Applied.into());
        assert_eq!(applied.reload, "applied");
        assert_eq!(applied.songs_error, None);
        assert_eq!(applied.awaits_reload, None);
        assert_eq!(applied.awaits_process, None);

        let mut deferred = ConfigChange::from(ConfigApply::Deferred);
        deferred.awaits = Some(3);
        deferred.songs_error = Some("no songs".to_string());
        let deferred = reply(deferred);
        assert_eq!(deferred.reload, "deferred");
        assert!(!deferred.applied);
        assert_eq!(deferred.awaits_reload, Some(3));
        assert_eq!(
            deferred.awaits_process,
            Some(crate::player::process_id().to_string())
        );
        assert_eq!(deferred.songs_error.as_deref(), Some("no songs"));

        assert_eq!(
            reply(ConfigApply::Failed("x".into()).into()).reload,
            "failed"
        );
    }

    /// A save that moved a legacy config into the profile layout says so in
    /// a field of its own: `message` stays why a change was not applied.
    #[test]
    fn a_config_update_that_folded_a_legacy_config_says_so_apart() {
        let snapshot = config::store::ConfigSnapshot {
            config: config::Player::default(),
            yaml: "songs: songs\n".to_string(),
            checksum: "abc".to_string(),
            migrated: Some("mtrack.yaml.bak".into()),
        };
        let reply = super::snapshot_to_update_response(
            snapshot,
            crate::player::ConfigApply::Applied.into(),
        )
        .unwrap()
        .into_inner();
        assert!(reply.applied);
        assert_eq!(reply.message, "");
        let migrated = reply.migrated.expect("it says it folded");
        assert!(migrated.contains("mtrack.yaml.bak"), "{migrated}");
    }

    /// A config change deferred under a song does not answer as one applied:
    /// the reply says whether the hardware reload ran, and why not when not.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_config_update_says_whether_it_was_applied() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::{UpdateAudioRequest, player_service_server::PlayerService};

        let (player, _client, device) = setup_grpc().await?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, "songs: assets/songs\n")?;
        let store = Arc::new(config::ConfigStore::new(
            config::Player::deserialize(&path)?,
            path,
        ));
        player.set_config_store(store.clone());
        let server = super::PlayerServer::with_config_store(player.clone(), store.clone());
        let update = |checksum: String| UpdateAudioRequest {
            audio_json: String::new(),
            expected_checksum: checksum,
        };

        // Held paused, which counts as playing: the test song is half a
        // second long, and a slow runner can reach the update after it has
        // ended. A pause landing after the end finds nothing; start again.
        loop {
            player.play().await?;
            eventually(|| device.is_playing(), "Song never started playing");
            if player.pause().await?.is_some() {
                break;
            }
        }
        let (_, checksum) = store.read_yaml().await?;
        let deferred = server
            .update_audio(tonic::Request::new(update(checksum)))
            .await?
            .into_inner();
        assert!(
            !deferred.applied,
            "a change under a song said it was applied"
        );
        assert!(deferred.message.contains("idle"), "{}", deferred.message);
        assert_eq!(deferred.reload, "deferred");
        // The generation the save waits for, for a client to clear its
        // notice by, and the process that counts it.
        assert_eq!(deferred.awaits_reload, Some(1), "{deferred:?}");
        assert_eq!(
            deferred.awaits_process,
            Some(crate::player::process_id().to_string())
        );

        player.stop().await;
        eventually(|| !device.is_playing(), "Song never stopped playing");
        player.await_hardware_ready().await;
        let (_, checksum) = store.read_yaml().await?;
        let applied = server
            .update_audio(tonic::Request::new(update(checksum)))
            .await?
            .into_inner();
        assert!(applied.applied);
        assert_eq!(applied.reload, "applied");
        assert!(applied.message.is_empty(), "{}", applied.message);
        Ok(())
    }

    /// A reload that fails after a save answers with the save, its new
    /// checksum included, and says it was not applied and why, as the web
    /// UI's and MCP's replies do, so the client is not left with the old
    /// checksum of a config already saved.
    #[test]
    fn a_config_update_whose_reload_fails_says_so_with_the_save() {
        let snapshot = config::store::ConfigSnapshot {
            config: config::Player::default(),
            yaml: "songs: songs\n".to_string(),
            checksum: "abc".to_string(),
            migrated: None,
        };
        let reply = super::snapshot_to_update_response(
            snapshot,
            crate::player::ConfigApply::Failed("no store".into()).into(),
        )
        .unwrap()
        .into_inner();
        assert_eq!(reply.checksum, "abc");
        assert!(!reply.applied);
        assert!(reply.message.contains("no store"), "{}", reply.message);
    }

    /// A config change the next start would refuse, a second MIDI
    /// controller, is refused as an invalid argument, and the file is left as
    /// it was.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_config_update_that_would_not_load_is_an_invalid_argument()
    -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::{
            AddProfileRequest, UpdateControllersRequest, player_service_server::PlayerService,
        };

        let (player, _client, _device) = setup_grpc().await?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, "songs: assets/songs\n")?;
        let store = Arc::new(config::ConfigStore::new(
            config::Player::deserialize(&path)?,
            path.clone(),
        ));
        player.set_config_store(store.clone());
        let server = super::PlayerServer::with_config_store(player.clone(), store.clone());
        let midi = config::Controller::Midi(config::MidiController::new(
            config::midi::note_on(16, 0, 127),
            config::midi::note_on(16, 1, 127),
            config::midi::note_on(16, 2, 127),
            config::midi::note_on(16, 3, 127),
            config::midi::note_on(16, 4, 127),
            config::midi::note_on(16, 5, 127),
        ));
        let controllers = serde_json::to_string(&[&midi, &midi])?;
        let before = std::fs::read_to_string(&path)?;
        let (_, checksum) = store.read_yaml().await?;

        let refused = server
            .update_controllers(tonic::Request::new(UpdateControllersRequest {
                controllers_json: controllers.clone(),
                expected_checksum: checksum.clone(),
            }))
            .await
            .expect_err("two MIDI controllers were accepted");
        assert_eq!(refused.code(), tonic::Code::InvalidArgument);
        assert!(
            refused.message().contains("only one can watch"),
            "{refused}"
        );

        let profile = format!(r#"{{"hostname": "two-midi", "controllers": {controllers}}}"#);
        let refused = server
            .add_profile(tonic::Request::new(AddProfileRequest {
                profile_json: profile,
                expected_checksum: checksum.clone(),
            }))
            .await
            .expect_err("a profile with two MIDI controllers was accepted");
        assert_eq!(refused.code(), tonic::Code::InvalidArgument);

        assert_eq!(std::fs::read_to_string(&path)?, before);
        assert_eq!(store.read_yaml().await?.1, checksum);
        config::Player::deserialize(&path)?;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_update_audio_no_store() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::UpdateAudioRequest;

        let (_player, mut client, _device) = setup_grpc().await?;

        // Without a config store, update_audio should return UNIMPLEMENTED.
        let result = client
            .update_audio(UpdateAudioRequest {
                audio_json: String::new(),
                expected_checksum: String::new(),
            })
            .await;
        assert!(
            result.is_err(),
            "update_audio without config store should fail"
        );
        let status = result.unwrap_err();
        assert_eq!(
            status.code(),
            tonic::Code::Unimplemented,
            "Expected UNIMPLEMENTED when no config store is available"
        );
        assert!(status.message().contains("config store not available"));

        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_loop_section_not_playing() -> Result<(), Box<dyn Error>> {
        let (_player, mut client, _device) = setup_grpc().await?;

        let result = client
            .loop_section(LoopSectionRequest {
                section_name: "verse".to_string(),
            })
            .await;
        assert!(result.is_err());
        let status = result.unwrap_err();
        assert_eq!(status.code(), tonic::Code::FailedPrecondition);
        assert!(status.message().contains("no song is playing"));

        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_loop_section_not_found() -> Result<(), Box<dyn Error>> {
        let (player, mut client, device) = setup_grpc().await?;

        // Start playing first.
        play_a_long_song(&player, &mut client, &device).await?;

        // Test songs have no sections, so any name should fail.
        let result = client
            .loop_section(LoopSectionRequest {
                section_name: "nonexistent".to_string(),
            })
            .await;
        assert!(result.is_err());
        let status = result.unwrap_err();
        assert_eq!(status.code(), tonic::Code::FailedPrecondition);
        assert!(status.message().contains("not found"));

        client.stop(StopRequest {}).await?;
        eventually(|| !device.is_playing(), "Song never stopped");
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_stop_section_loop_succeeds() -> Result<(), Box<dyn Error>> {
        let (player, mut client, _device) = setup_grpc().await?;

        // stop_section_loop should always succeed (even with no active loop).
        client.stop_section_loop(StopSectionLoopRequest {}).await?;

        assert!(player.active_section().is_none());

        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_ambient_mode() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::SetAmbientModeRequest;

        // A DMX engine with no ambient show: on says it has none to play.
        let player = crate::testutil::player::assets_player()
            .dmx(Some(config::Dmx::new(
                None,
                None,
                Some(9090),
                vec![config::Universe::new(1, "test".to_string())],
                None,
            )))
            .ready()
            .await?;
        let mut client = serve_grpc(player.clone()).await?;

        let ambient = client.status(StatusRequest {}).await?.into_inner().ambient;
        let ambient = ambient.expect("ambient with a DMX engine");
        assert_eq!(
            (ambient.mode.as_str(), ambient.state.as_str()),
            ("auto", "off")
        );

        let resp = client
            .set_ambient_mode(SetAmbientModeRequest {
                mode: "on".to_string(),
            })
            .await?
            .into_inner();
        let ambient = resp.ambient.expect("ambient");
        assert_eq!(
            (ambient.mode.as_str(), ambient.state.as_str()),
            ("on", "unavailable")
        );
        assert_eq!(player.ambient_mode(), crate::dmx::engine::AmbientMode::On);

        let status = client
            .set_ambient_mode(SetAmbientModeRequest {
                mode: "dim".to_string(),
            })
            .await
            .expect_err("an unknown mode");
        assert_eq!(status.code(), tonic::Code::InvalidArgument);
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_grpc_auto_play_status_and_cancel() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::CancelAutoPlayRequest;

        let player = crate::testutil::player::assets_player()
            .playlist_yaml("songs:\n- Song 1\n- song: Song 3\n  auto_play: 2s\n")
            .ready()
            .await?;
        let mut client = serve_grpc(player.clone()).await?;

        let status = client.status(StatusRequest {}).await?.into_inner();
        assert!(status.auto_play.is_none(), "nothing waiting");
        assert!(status.ambient.is_none(), "no DMX engine");

        client.next(NextRequest {}).await?;
        let auto_play = client
            .status(StatusRequest {})
            .await?
            .into_inner()
            .auto_play
            .expect("waiting");
        assert_eq!(auto_play.song, "Song 3");
        let starts_in = auto_play.starts_in.expect("starts_in");
        assert!(starts_in.seconds <= 2, "{starts_in:?}");

        let resp = client.cancel_auto_play(CancelAutoPlayRequest {}).await?;
        assert!(resp.into_inner().cancelled);
        let status = client.status(StatusRequest {}).await?.into_inner();
        assert!(status.auto_play.is_none(), "called off");
        assert!(!status.playing);
        assert_eq!(status.current_song.expect("song").name, "Song 3");

        let resp = client.cancel_auto_play(CancelAutoPlayRequest {}).await?;
        assert!(!resp.into_inner().cancelled, "nothing left to call off");
        Ok(())
    }

    /// The RPCs in the proto, each with the service it is in.
    fn proto_service_rpcs() -> Vec<(&'static str, &'static str)> {
        let mut service = "";
        let mut rpcs = Vec::new();
        for line in include_str!("../proto/player/v1/player.proto")
            .lines()
            .map(str::trim)
        {
            if let Some(name) = line.strip_prefix("service ") {
                service = name.trim_end_matches('{').trim();
            } else if let Some(rpc) = line.strip_prefix("rpc ") {
                rpcs.push((service, rpc.split('(').next().unwrap().trim()));
            }
        }
        rpcs
    }

    /// The RPCs in the proto.
    fn proto_rpcs() -> Vec<&'static str> {
        proto_service_rpcs()
            .into_iter()
            .map(|(_, rpc)| rpc)
            .collect()
    }

    /// The lock policy names an RPC by its name alone, so no two services
    /// may share one: a `ConfigService` RPC named as an open `PlayerService`
    /// one would be open while locked too.
    #[test]
    fn no_two_services_share_an_rpc_name() {
        let rpcs = proto_rpcs();
        let unique: std::collections::HashSet<&&str> = rpcs.iter().collect();
        assert_eq!(unique.len(), rpcs.len(), "an RPC name is in two services");
        let services: std::collections::HashSet<&str> = proto_service_rpcs()
            .into_iter()
            .map(|(service, _)| service)
            .collect();
        assert!(
            services.contains("PlayerService")
                && services.contains("ConfigService")
                && services.contains("LightingService")
        );
    }

    /// Every RPC the lock policy leaves open is in the proto.
    #[test]
    fn every_open_rpc_is_in_the_proto() {
        let rpcs = proto_rpcs();
        assert!(!rpcs.is_empty());
        for rpc in crate::player::lock_policy::open_on(crate::player::lock_policy::Surface::Grpc) {
            assert!(rpcs.contains(&rpc), "{rpc} is not in the proto");
        }
    }

    /// Every RPC in the proto, of either service, the lock policy does not
    /// leave open is refused by the service's lock guard while the player is
    /// locked, before its handler runs, so a new RPC is locked out until
    /// listed.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_lock_guard_refuses_every_rpc_not_left_open() -> Result<(), Box<dyn Error>> {
        use tonic::server::NamedService;
        use tower::ServiceExt;
        let (player, _client, _device) = setup_grpc().await?;
        player.set_locked(true);
        let open: Vec<&str> =
            crate::player::lock_policy::open_on(crate::player::lock_policy::Surface::Grpc)
                .collect();
        let locked: Vec<(&str, &str)> = proto_service_rpcs()
            .into_iter()
            .filter(|(_, rpc)| !open.contains(rpc))
            .collect();
        assert!(locked.contains(&("PlayerService", "UpdateAudio")));
        for rpc in ["UpdateSamples", "UpdateMetronome"] {
            assert!(locked.contains(&("ConfigService", rpc)), "{rpc}");
        }
        for rpc in ["SaveProfileFile", "DeleteProfileFile"] {
            assert!(locked.contains(&("ConfigService", rpc)), "{rpc}");
        }
        // The audio probe opens a device, and the calibration calls record
        // from one.
        for rpc in [
            "ProbeAudioDevice",
            "StartCalibration",
            "CaptureCalibration",
            "StopCalibration",
            "CancelCalibration",
        ] {
            assert!(locked.contains(&("ConfigService", rpc)), "{rpc}");
        }
        // The song writes are locked out; the song reads are open.
        for rpc in [
            "CreateSong",
            "SaveSongConfig",
            "DeleteSong",
            "ImportSongFile",
            "CreateSongInDirectory",
            "BulkImportSongs",
        ] {
            assert!(locked.contains(&("ConfigService", rpc)), "{rpc}");
        }
        // Writing a light show and starting a fixture test are locked out.
        for rpc in ["SaveLightShow", "DeleteLightShow", "StartFixtureTest"] {
            assert!(locked.contains(&("LightingService", rpc)), "{rpc}");
        }
        // The reads are open, and so is the controller restart, the
        // lighting validation and evaluation, and the release of a test.
        for rpc in [
            "GetLightShow",
            "ValidateLightShow",
            "GetLightingReadiness",
            "GetLightingFit",
            "EvaluateSongLighting",
            "ListLightingGroups",
            "StopFixtureTest",
            "GetFixtureTestOptions",
        ] {
            assert!(open.contains(&rpc), "{rpc}");
        }
        for rpc in [
            "GetSongConfig",
            "GetSongWaveform",
            "GuessSongTempo",
            "ListSongFiles",
            "BrowseDirectory",
            "ListProfileFiles",
            "GetProfileFile",
            "ListAudioDevices",
            "ListMidiDevices",
            "RestartControllers",
        ] {
            assert!(open.contains(&rpc), "{rpc}");
        }
        for (service, rpc) in locked {
            let path = |name: &str| format!("/{name}/{rpc}");
            let request = |name: &str| {
                http::Request::post(path(name))
                    .header("content-type", "application/grpc")
                    .body(tonic::body::Body::empty())
            };
            let response = match service {
                "PlayerService" => {
                    let name =
                        <super::PlayerServiceServer<super::PlayerServer> as NamedService>::NAME;
                    super::player_service(player.clone())
                        .oneshot(request(name)?)
                        .await?
                }
                "ConfigService" => {
                    let name = <super::ConfigServiceServer<super::config_service::ConfigServer> as NamedService>::NAME;
                    super::config_service(player.clone())
                        .oneshot(request(name)?)
                        .await?
                }
                "LightingService" => {
                    let name = <super::LightingServiceServer<
                        super::lighting_service::LightingServer,
                    > as NamedService>::NAME;
                    super::lighting_service(player.clone())
                        .oneshot(request(name)?)
                        .await?
                }
                other => panic!("{other} is served by no lock guard in this test"),
            };
            let status = tonic::Status::from_header_map(response.headers()).expect(rpc);
            assert_eq!(status.code(), tonic::Code::FailedPrecondition, "{rpc}");
            assert_eq!(
                status.message(),
                crate::player::LockedError.to_string(),
                "{rpc}"
            );
        }
        Ok(())
    }

    /// Reflection lists the health service beside the player's, which is
    /// what lets `grpcurl` call it with no proto file.
    #[tokio::test(flavor = "multi_thread")]
    async fn reflection_lists_the_health_service() -> Result<(), Box<dyn Error>> {
        use tonic_reflection::pb::v1::{
            ServerReflectionRequest, server_reflection_client::ServerReflectionClient,
            server_reflection_request::MessageRequest, server_reflection_response::MessageResponse,
        };
        let (player, _client, _device) = setup_grpc().await?;
        let driver = Driver::new(config::GrpcController::new(0), player.clone())?;
        drop(driver.monitor_events());
        let port = driver.bound.port().await;
        let channel = Channel::from_shared(format!("http://127.0.0.1:{port}"))?
            .connect()
            .await?;
        let mut reflection = ServerReflectionClient::new(channel);

        let request = ServerReflectionRequest {
            host: String::new(),
            message_request: Some(MessageRequest::ListServices(String::new())),
        };
        let mut answers = reflection
            .server_reflection_info(futures_util::stream::iter([request]))
            .await?
            .into_inner();
        let Some(MessageResponse::ListServicesResponse(list)) = answers
            .message()
            .await?
            .and_then(|answer| answer.message_response)
        else {
            panic!("a list of services");
        };
        let names: Vec<&str> = list.service.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"grpc.health.v1.Health"), "{names:?}");
        assert!(names.contains(&"player.v1.PlayerService"), "{names:?}");
        assert!(names.contains(&"player.v1.ConfigService"), "{names:?}");
        assert!(names.contains(&"player.v1.LightingService"), "{names:?}");
        Ok(())
    }

    /// The standard health service answers on the gRPC port while the
    /// player is locked, for the server and for the player service.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_health_service_is_serving_while_locked() -> Result<(), Box<dyn Error>> {
        use tonic_health::pb::{
            HealthCheckRequest, health_check_response::ServingStatus, health_client::HealthClient,
        };
        let (player, _client, _device) = setup_grpc().await?;
        player.set_locked(true);
        let driver = Driver::new(config::GrpcController::new(0), player.clone())?;
        drop(driver.monitor_events());
        let port = driver.bound.port().await;
        let channel = Channel::from_shared(format!("http://127.0.0.1:{port}"))?
            .connect()
            .await?;
        let mut health = HealthClient::new(channel);

        for service in [
            "",
            "player.v1.PlayerService",
            "player.v1.ConfigService",
            "player.v1.LightingService",
        ] {
            let status = health
                .check(HealthCheckRequest {
                    service: service.to_string(),
                })
                .await?
                .into_inner()
                .status;
            assert_eq!(status, ServingStatus::Serving as i32, "{service:?}");
        }
        let unknown = health
            .check(HealthCheckRequest {
                service: "no.such.Service".to_string(),
            })
            .await
            .unwrap_err();
        assert_eq!(unknown.code(), tonic::Code::NotFound);
        Ok(())
    }

    /// A locked player, served over gRPC, refuses every config write as
    /// FAILED_PRECONDITION and leaves the file alone, while reads and
    /// playback controls still work.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_locked_player_refuses_config_writes() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::{
            AddProfileRequest, GetConfigRequest, RemoveProfileRequest, StopSamplesRequest,
            UpdateAudioRequest, UpdateControllersRequest, UpdateDmxRequest, UpdateMidiRequest,
            UpdateProfileRequest,
        };
        use tonic::Status;

        let (player, _client, device) = setup_grpc().await?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, "songs: assets/songs\n")?;
        let store = Arc::new(config::ConfigStore::new(
            config::Player::deserialize(&path)?,
            path.clone(),
        ));
        player.set_config_store(store.clone());
        // Served after the store is set, so the service has it.
        let mut client = serve_grpc(player.clone()).await?;
        let before = std::fs::read_to_string(&path)?;
        let (_, checksum) = store.read_yaml().await?;
        player.set_locked(true);

        let r = |c: &str| c.to_string();
        let results: Vec<(&str, Result<(), Status>)> = vec![
            (
                "UpdateAudio",
                client
                    .update_audio(UpdateAudioRequest {
                        audio_json: String::new(),
                        expected_checksum: r(&checksum),
                    })
                    .await
                    .map(|_| ()),
            ),
            (
                "UpdateMidi",
                client
                    .update_midi(UpdateMidiRequest {
                        midi_json: String::new(),
                        expected_checksum: r(&checksum),
                    })
                    .await
                    .map(|_| ()),
            ),
            (
                "UpdateDmx",
                client
                    .update_dmx(UpdateDmxRequest {
                        dmx_json: String::new(),
                        expected_checksum: r(&checksum),
                    })
                    .await
                    .map(|_| ()),
            ),
            (
                "UpdateControllers",
                client
                    .update_controllers(UpdateControllersRequest {
                        controllers_json: "[]".to_string(),
                        expected_checksum: r(&checksum),
                    })
                    .await
                    .map(|_| ()),
            ),
            (
                "AddProfile",
                client
                    .add_profile(AddProfileRequest {
                        profile_json: r#"{"hostname": "x"}"#.to_string(),
                        expected_checksum: r(&checksum),
                    })
                    .await
                    .map(|_| ()),
            ),
            (
                "UpdateProfile",
                client
                    .update_profile(UpdateProfileRequest {
                        index: 0,
                        profile_json: "{}".to_string(),
                        expected_checksum: r(&checksum),
                    })
                    .await
                    .map(|_| ()),
            ),
            (
                "RemoveProfile",
                client
                    .remove_profile(RemoveProfileRequest {
                        index: 0,
                        expected_checksum: r(&checksum),
                    })
                    .await
                    .map(|_| ()),
            ),
        ];
        for (rpc, result) in results {
            let status = result.expect_err(rpc);
            assert_eq!(status.code(), tonic::Code::FailedPrecondition, "{rpc}");
            assert!(status.message().contains("locked"), "{rpc}: {status}");
        }
        assert_eq!(std::fs::read_to_string(&path)?, before);

        // Reads and playback controls stay open.
        client.get_config(GetConfigRequest {}).await?;
        client.status(StatusRequest {}).await?;
        play_a_long_song(&player, &mut client, &device).await?;
        client.stop(StopRequest {}).await?;
        eventually(|| !device.is_playing(), "Song never stopped playing");
        client.next(NextRequest {}).await?;
        client.stop_samples(StopSamplesRequest {}).await?;
        client.stop_section_loop(StopSectionLoopRequest {}).await?;
        assert!(player.is_locked());
        Ok(())
    }

    type StageStream = <super::PlayerServer as super::PlayerService>::WatchStageStream;
    type StateTx = Arc<tokio::sync::watch::Sender<Arc<crate::state::StateSnapshot>>>;

    /// A snapshot of fixtures, each with channels and their values.
    fn stage_of(fixtures: &[(&str, &[(&str, u8)])]) -> Arc<crate::state::StateSnapshot> {
        Arc::new(crate::state::StateSnapshot {
            fixtures: fixtures
                .iter()
                .map(|(name, channels)| crate::state::FixtureSnapshot {
                    name: name.to_string().into(),
                    channels: channels.iter().map(|(c, v)| (c.to_string(), *v)).collect(),
                    cells: Default::default(),
                    strobe_hz: None,
                })
                .collect(),
            ..Default::default()
        })
    }

    /// A player whose stage is `first`, its stage stream at `max_rate`, and
    /// the sender the sampler would push snapshots through.
    async fn watch_stage(
        first: Arc<crate::state::StateSnapshot>,
        max_rate: u32,
    ) -> (Arc<Player>, StateTx, StageStream) {
        let player = crate::testutil::player::memory_player(&["Song A"]).build();
        let (state_tx, _state_rx) = tokio::sync::watch::channel(first);
        player.set_state_tx(state_tx);
        let state_tx = player.state_tx().expect("the sender just set");
        let stream = open_stage(&player, max_rate).await;
        (player, state_tx, stream)
    }

    async fn open_stage(player: &Arc<Player>, max_rate: u32) -> StageStream {
        use crate::proto::player::v1::WatchStageRequest;
        let server = super::PlayerServer::new(player.clone());
        super::PlayerService::watch_stage(
            &server,
            tonic::Request::new(WatchStageRequest { max_rate }),
        )
        .await
        .expect("the stream opens")
        .into_inner()
    }

    async fn next_update(
        stream: &mut StageStream,
    ) -> crate::proto::player::v1::stage_update::Update {
        use futures_util::StreamExt;
        tokio::time::timeout(crate::testutil::PATIENCE, stream.next())
            .await
            .expect("the stream said nothing")
            .expect("the stream ended")
            .expect("the stream failed")
            .update
            .expect("an update")
    }

    async fn next_layout(stream: &mut StageStream) -> crate::proto::player::v1::StageLayout {
        match next_update(stream).await {
            crate::proto::player::v1::stage_update::Update::Layout(layout) => layout,
            other => panic!("expected a layout, got {other:?}"),
        }
    }

    async fn next_frame(stream: &mut StageStream) -> crate::proto::player::v1::StageFrame {
        match next_update(stream).await {
            crate::proto::player::v1::stage_update::Update::Frame(frame) => frame,
            other => panic!("expected a frame, got {other:?}"),
        }
    }

    /// A client joining an idle rig sees it at once: nothing has to change
    /// first.
    #[tokio::test]
    async fn the_stage_stream_opens_with_the_layout_and_then_a_frame() {
        let first = stage_of(&[
            ("par", &[("red", 9), ("dimmer", 200)]),
            ("bar", &[("dimmer", 7)]),
        ]);
        let (_player, _state_tx, mut stream) = watch_stage(first, 0).await;

        let layout = next_layout(&mut stream).await;
        let names: Vec<&str> = layout.fixtures.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["bar", "par"]);
        assert_eq!(layout.fixtures[1].channels, ["dimmer", "red"]);
        assert_eq!(layout.venue, None, "no lighting system, no venue");
        assert_eq!(layout.id, 1, "the stream's first layout");
        let frame = next_frame(&mut stream).await;
        assert_eq!(frame.channels, [7, 200, 9]);
        assert_eq!(frame.layout, 1);
    }

    /// A snapshot that changes something is a frame; one that says what the
    /// last frame said is nothing, though the sampler published it.
    #[tokio::test]
    async fn the_stage_stream_sends_a_frame_for_a_change_and_nothing_for_none() {
        let (_player, state_tx, mut stream) =
            watch_stage(stage_of(&[("par", &[("red", 1)])]), 0).await;
        next_layout(&mut stream).await;
        assert_eq!(next_frame(&mut stream).await.channels, [1]);

        state_tx.send(stage_of(&[("par", &[("red", 2)])])).unwrap();
        let frame = next_frame(&mut stream).await;
        assert_eq!(
            (frame.channels.as_slice(), frame.layout),
            ([2].as_slice(), 1)
        );

        // The same again, then a change: the next message is the change, so
        // the repeat was never sent.
        state_tx.send(stage_of(&[("par", &[("red", 2)])])).unwrap();
        let waited = tokio::time::timeout(Duration::from_millis(50), next_update(&mut stream));
        assert!(waited.await.is_err(), "a repeat is not a frame");
        state_tx.send(stage_of(&[("par", &[("red", 3)])])).unwrap();
        assert_eq!(next_frame(&mut stream).await.channels, [3]);
    }

    /// A frame is bytes in the layout's order, so a fixture or a channel the
    /// layout does not name is a new layout first.
    #[tokio::test]
    async fn the_stage_stream_sends_a_layout_before_a_frame_that_no_longer_fits() {
        let (_player, state_tx, mut stream) =
            watch_stage(stage_of(&[("par", &[("red", 1)])]), 0).await;
        next_layout(&mut stream).await;
        next_frame(&mut stream).await;

        // A new fixture.
        state_tx
            .send(stage_of(&[
                ("par", &[("red", 1)]),
                ("bar", &[("dimmer", 5)]),
            ]))
            .unwrap();
        let layout = next_layout(&mut stream).await;
        let names: Vec<&str> = layout.fixtures.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["bar", "par"]);
        assert_eq!(next_frame(&mut stream).await.channels, [5, 1]);

        // A new channel.
        state_tx
            .send(stage_of(&[
                ("par", &[("red", 1), ("green", 2)]),
                ("bar", &[("dimmer", 5)]),
            ]))
            .unwrap();
        let layout = next_layout(&mut stream).await;
        assert_eq!(layout.fixtures[1].channels, ["green", "red"]);
        assert_eq!(next_frame(&mut stream).await.channels, [5, 2, 1]);

        // A fixture gone.
        state_tx
            .send(stage_of(&[("bar", &[("dimmer", 6)])]))
            .unwrap();
        assert_eq!(next_layout(&mut stream).await.fixtures.len(), 1);
        assert_eq!(next_frame(&mut stream).await.channels, [6]);
    }

    /// The venue changing under the player (a venue or fixture type reload,
    /// a hardware reload) is a layout, and the frame that is read against
    /// it, though no value moved.
    #[tokio::test]
    async fn the_stage_stream_sends_the_layout_again_when_its_revision_moves() {
        let (player, state_tx, mut stream) =
            watch_stage(stage_of(&[("par", &[("red", 1)])]), 0).await;
        let first = next_layout(&mut stream).await;
        next_frame(&mut stream).await;

        player.bump_stage_layout();
        let second = next_layout(&mut stream).await;
        assert_eq!((first.id, second.id), (1, 2));
        assert_eq!(second.fixtures, first.fixtures);
        // The frame after it is read against the new layout, and says so,
        // as every frame does until the next layout.
        let frame = next_frame(&mut stream).await;
        assert_eq!(
            (frame.channels.as_slice(), frame.layout),
            ([1].as_slice(), 2)
        );
        state_tx.send(stage_of(&[("par", &[("red", 9)])])).unwrap();
        let frame = next_frame(&mut stream).await;
        assert_eq!(
            (frame.channels.as_slice(), frame.layout),
            ([9].as_slice(), 2)
        );

        // A layout the snapshot forces is numbered the same way.
        state_tx
            .send(stage_of(&[("bar", &[("dimmer", 3)])]))
            .unwrap();
        assert_eq!(next_layout(&mut stream).await.id, 3);
        assert_eq!(next_frame(&mut stream).await.layout, 3);
    }

    /// Frames come no closer together than the caller asked, and the one
    /// sent after the wait is the newest: the ones between are dropped.
    #[tokio::test]
    async fn the_stage_stream_keeps_to_the_callers_rate_and_sends_the_newest() {
        let interval = Duration::from_millis(250);
        let opened = tokio::time::Instant::now();
        let (_player, state_tx, mut stream) =
            watch_stage(stage_of(&[("par", &[("red", 0)])]), 4).await;
        next_layout(&mut stream).await;
        next_frame(&mut stream).await;

        for value in 1..=3 {
            state_tx
                .send(stage_of(&[("par", &[("red", value)])]))
                .unwrap();
        }
        assert_eq!(next_frame(&mut stream).await.channels, [3]);
        assert!(
            opened.elapsed() >= interval,
            "sent before the interval was over"
        );

        // And again: the stream is not left a frame behind.
        let sent = tokio::time::Instant::now();
        for value in 4..=6 {
            state_tx
                .send(stage_of(&[("par", &[("red", value)])]))
                .unwrap();
        }
        assert_eq!(next_frame(&mut stream).await.channels, [6]);
        assert!(sent.elapsed() >= interval - Duration::from_millis(5));
    }

    /// No sampler wired is not an error, as no DMX engine is not for
    /// GetActiveEffects: an empty stage, which fills in if lighting comes up.
    #[tokio::test]
    async fn the_stage_stream_of_a_player_with_no_lighting_is_an_empty_stage() {
        let player = crate::testutil::player::memory_player(&["Song A"]).build();
        let mut stream = open_stage(&player, 0).await;
        let layout = next_layout(&mut stream).await;
        assert_eq!(
            (layout.id, layout.fixtures.len(), layout.venue),
            (1, 0, None)
        );
        let frame = next_frame(&mut stream).await;
        assert_eq!(
            frame,
            crate::proto::player::v1::StageFrame {
                layout: 1,
                ..Default::default()
            }
        );

        // Lighting comes up: a state sender, and the engine's install bumps
        // the layout.
        let (state_tx, _state_rx) =
            tokio::sync::watch::channel(stage_of(&[("par", &[("red", 4)])]));
        player.set_state_tx(state_tx);
        player.bump_stage_layout();
        assert_eq!(next_layout(&mut stream).await.fixtures[0].name, "par");
        assert_eq!(next_frame(&mut stream).await.channels, [4]);
    }

    /// Over the wire: the stream is a read, open while the player is locked,
    /// and a client that goes away takes its watch with it.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_stage_stream_is_open_while_locked_and_ends_with_its_client()
    -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::{WatchStageRequest, stage_update::Update};
        let (player, mut client, _device) = setup_grpc().await?;
        let (state_tx, state_rx) = tokio::sync::watch::channel(stage_of(&[("par", &[("red", 1)])]));
        player.set_state_tx(state_tx);
        drop(state_rx);
        let state_tx = player.state_tx().expect("the sender just set");
        player.set_locked(true);

        let mut stream = client
            .watch_stage(WatchStageRequest { max_rate: 0 })
            .await?
            .into_inner();
        let Some(Update::Layout(layout)) = stream.message().await?.and_then(|u| u.update) else {
            panic!("expected a layout first");
        };
        assert_eq!(layout.fixtures[0].name, "par");
        let Some(Update::Frame(frame)) = stream.message().await?.and_then(|u| u.update) else {
            panic!("expected a frame second");
        };
        assert_eq!(frame.channels, [1]);
        assert_eq!(state_tx.receiver_count(), 1, "the stream's own");

        drop(stream);
        eventually(
            || state_tx.receiver_count() == 0,
            "the stream outlived its client",
        );
        Ok(())
    }

    /// Over the wire, native: `Watch` is a read, open while the player is
    /// locked (the lock layer lets it through), sends the hardware status at
    /// once and the hub's news after it, and a client that goes away takes
    /// its watch with it.
    #[tokio::test(flavor = "multi_thread")]
    async fn watch_is_open_while_locked_and_ends_with_its_client() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::{WatchRequest, WatchTopic, watch_event::Event};
        use crate::webui::wire::messages::{ShowReload, SocketMessage};
        let (player, mut client, _device) = setup_grpc().await?;
        player.set_locked(true);
        let sender = player.watch_hub().sender();

        let mut stream = client
            .watch(WatchRequest {
                topics: vec![WatchTopic::Hardware as i32, WatchTopic::Reload as i32],
            })
            .await?
            .into_inner();
        let Some(Event::Hardware(hardware)) = stream.message().await?.and_then(|e| e.event) else {
            panic!("the hardware status comes first");
        };
        assert!(hardware.locked);
        assert_eq!(sender.receiver_count(), 1, "the stream's own");

        sender.send(SocketMessage::Reload(ShowReload::Ok))?;
        let Some(Event::Reload(reload)) = stream.message().await?.and_then(|e| e.event) else {
            panic!("a reload");
        };
        assert_eq!(reload.error, None);

        drop(stream);
        eventually(
            || sender.receiver_count() == 0,
            "the stream outlived its client",
        );
        Ok(())
    }

    /// A project with an asset store holding `files` (path under the store,
    /// bytes), and a service over its config.
    async fn asset_project(
        files: &[(&str, Vec<u8>)],
    ) -> (
        crate::testutil::player::PlaylistProject,
        super::PlayerServer,
    ) {
        let project = crate::testutil::player::playlist_project()
            .await
            .expect("a project");
        let store = project.dir.path().join("lighting/.cache/assets");
        for (path, bytes) in files {
            let file = store.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, bytes).unwrap();
        }
        let server =
            super::PlayerServer::with_config_store(project.player.clone(), project.store.clone());
        (project, server)
    }

    /// Asks for an asset and reads the stream to its end.
    async fn asset_chunks(
        server: &super::PlayerServer,
        path: &str,
        gzip: bool,
    ) -> Result<Vec<crate::proto::player::v1::AssetChunk>, tonic::Status> {
        use futures_util::StreamExt;
        let request = crate::proto::player::v1::GetLightingAssetRequest {
            path: path.to_string(),
            gzip,
        };
        let stream = super::PlayerService::get_lighting_asset(server, tonic::Request::new(request))
            .await?
            .into_inner();
        stream.collect::<Vec<_>>().await.into_iter().collect()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_asset_streams_in_chunks_that_rejoin_to_the_file() {
        let file: Vec<u8> = (0..20_000u32).map(|n| (n % 251) as u8).collect();
        let (_project, server) = asset_project(&[("abc/models/yoke.glb", file.clone())]).await;

        let chunks = asset_chunks(&server, "abc/models/yoke.glb", false)
            .await
            .expect("the asset");
        assert_eq!(chunks.len(), 3, "20,000 bytes in 8 KiB chunks");
        assert!(
            chunks
                .iter()
                .all(|c| c.data.len() <= super::asset::CHUNK_SIZE)
        );
        assert_eq!(chunks[0].total_size, 20_000);
        assert!(chunks[1..].iter().all(|c| c.total_size == 0));
        let joined: Vec<u8> = chunks.into_iter().flat_map(|c| c.data).collect();
        assert_eq!(joined, file);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_gzipped_asset_joins_into_a_gzip_stream_of_the_file() {
        use std::io::Read;
        let file = "{\"rig\":\"par\"}".repeat(5_000).into_bytes();
        let (_project, server) = asset_project(&[("abc/rig.json", file.clone())]).await;

        let chunks = asset_chunks(&server, "abc/rig.json", true)
            .await
            .expect("the asset");
        let joined: Vec<u8> = chunks.iter().flat_map(|c| c.data.clone()).collect();
        // total_size is what is sent: the compressed size.
        assert_eq!(chunks[0].total_size, joined.len() as u64);
        assert!(joined.len() < file.len() / 10);
        let mut unzipped = Vec::new();
        flate2::read::GzDecoder::new(joined.as_slice())
            .read_to_end(&mut unzipped)
            .expect("gzip");
        assert_eq!(unzipped, file);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_empty_asset_is_one_empty_chunk() {
        let (_project, server) = asset_project(&[("abc/empty.json", Vec::new())]).await;
        let chunks = asset_chunks(&server, "abc/empty.json", false)
            .await
            .expect("the asset");
        assert_eq!(chunks.len(), 1);
        assert!(chunks[0].data.is_empty());
        assert_eq!(chunks[0].total_size, 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_asset_the_store_does_not_serve_is_refused() {
        use tonic::Code;
        let (project, server) = asset_project(&[
            ("abc/rig.json", b"{}".to_vec()),
            ("abc/notes.txt", b"no".to_vec()),
        ])
        .await;
        std::fs::write(project.dir.path().join("lighting/secret.json"), "{}").unwrap();
        let big = project
            .dir
            .path()
            .join("lighting/.cache/assets/abc/big.glb");
        std::fs::File::create(big)
            .unwrap()
            .set_len(crate::lighting::asset_store::MAX_ASSET_BYTES + 1)
            .unwrap();

        for (path, why, code) in [
            ("abc/missing.json", "missing", Code::NotFound),
            ("abc/notes.txt", "not an asset type", Code::NotFound),
            ("abc", "a directory, and no type", Code::NotFound),
            ("abc/big.glb", "over the size cap", Code::NotFound),
            ("../secret.json", "traversal", Code::InvalidArgument),
            ("abc/../../secret.json", "traversal", Code::InvalidArgument),
        ] {
            let status = asset_chunks(&server, path, false)
                .await
                .err()
                .unwrap_or_else(|| panic!("{path} ({why}) was served"));
            assert_eq!(status.code(), code, "{path} ({why}): {status}");
        }

        // No store at all, and no config to find one by.
        let empty = tempfile::tempdir().unwrap();
        let config_path = empty.path().join("mtrack.yaml");
        std::fs::write(&config_path, "songs: songs\n").unwrap();
        let config = crate::config::Player::deserialize(&config_path).unwrap();
        let store = Arc::new(crate::config::ConfigStore::new(config, config_path));
        let server = super::PlayerServer::with_config_store(project.player.clone(), store);
        let status = asset_chunks(&server, "abc/rig.json", false).await.err();
        assert_eq!(status.map(|s| s.code()), Some(Code::NotFound));
        let server = super::PlayerServer::new(project.player.clone());
        let status = asset_chunks(&server, "abc/rig.json", false).await.err();
        assert_eq!(status.map(|s| s.code()), Some(Code::NotFound));
    }

    /// Over the wire: assets are reads, open while the player is locked.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_asset_is_open_while_locked() -> Result<(), Box<dyn Error>> {
        use crate::proto::player::v1::GetLightingAssetRequest;
        let (project, _server) = asset_project(&[("abc/rig.json", b"{\"v\":1}".to_vec())]).await;
        project.player.set_locked(true);
        let mut client = serve_grpc(project.player.clone()).await?;

        let mut stream = client
            .get_lighting_asset(GetLightingAssetRequest {
                path: "abc/rig.json".to_string(),
                gzip: false,
            })
            .await?
            .into_inner();
        let chunk = stream.message().await?.expect("a chunk");
        assert_eq!(chunk.data, b"{\"v\":1}");
        assert_eq!(chunk.total_size, 7);
        assert!(stream.message().await?.is_none());
        Ok(())
    }

    /// Over the wire: a phone's name, often not ASCII, is what its change
    /// is recorded under, as the phone app sends it (UTF-8).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_phones_name_reaches_its_change_as_sent() -> Result<(), Box<dyn Error>> {
        use crate::deliver::record::Where;
        use crate::proto::player::v1::SavePlaylistRequest;

        let project = crate::testutil::player::playlist_project()
            .await
            .expect("a project");
        let mut client = serve_grpc(project.player.clone()).await?;
        let name = "Zoë’s Pixel";
        let mut request = tonic::Request::new(SavePlaylistRequest {
            name: "set".to_string(),
            songs: vec!["Song 1".to_string()],
            create: true,
            ..Default::default()
        });
        request.metadata_mut().insert(
            super::delivery::CLIENT_NAME_KEY,
            tonic::metadata::MetadataValue::try_from(name.as_bytes())?,
        );
        client.save_playlist(request).await?;
        let changes = crate::deliver::state::StateDir::of(project.dir.path()).changes_recorded()?;
        let recorded: Vec<_> = changes
            .iter()
            .map(|change| {
                (
                    change.unit.as_str(),
                    change.by.place,
                    change.by.device.as_deref(),
                )
            })
            .collect();
        assert_eq!(recorded, [("playlists/set.yaml", Where::Phone, Some(name))]);
        Ok(())
    }
}
