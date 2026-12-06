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
//! MCP server handler. Tool methods are thin adapters over [`Player`] and
//! [`ConfigStore`]; they translate inputs/outputs to JSON and propagate
//! domain errors as [`McpError`] values.
//!
//! **Error response shape convention.** Tool methods surface failures by
//! returning `Err(McpError)`, which the rmcp layer encodes as a top-level
//! JSON-RPC `error` object on the response:
//!
//!   * `McpError::invalid_params(...)` — bad caller input (missing arg,
//!     unknown song, non-unique patch, malformed JSON, unsupported resource
//!     URI, path-traversal attempt, invalid YAML/DSL).
//!   * `McpError::internal_error(...)` — backend failures the caller can't
//!     control (filesystem I/O errors, [`ConfigStore`] errors, player errors
//!     from `play` / `loop_section` / etc., absent [`ConfigStore`]).
//!
//! The one deliberate exception is `validate_lighting`. It always returns
//! a successful tool result; the verdict is encoded as
//! `{"ok": bool, "error"?: string, "shows"?: [...]}` so callers chained on it
//! (typically just before `write_*_lighting`) can branch on the result
//! without exception-handling. The `write_*_lighting` and `patch_*_lighting`
//! tools, by contrast, *do* return `McpError::invalid_params` on invalid
//! input because for them validation failure is a hard failure.
//!
//! **Lock mode.** While the player is locked, every tool not listed in
//! [`crate::player::lock_policy::OPEN_WHILE_LOCKED`] is refused before it
//! runs, with a tool error (`isError: true`) whose text says the player is
//! locked. The gate sits in
//! `call_tool`, so a new tool is refused while locked until it is listed.
//!
//! **Paired with a hub.** With the `hub` feature, a project paired with the
//! Nonchord hub (its `.mtrack-hub/rig.json`, as `hub::state` keeps it) has the
//! same tools refused, locked or not, with a tool error naming the hub's
//! project: its changes are made at the hub.

use crate::lighting::effects::LayerSet;
use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use rmcp::{
    ErrorData as McpError, Peer, RoleServer, ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{
        CallToolResult, ContentBlock, GetMeta, Implementation, ListResourcesResult,
        PaginatedRequestParams, ProtocolVersion, ReadResourceRequestParams, ReadResourceResponse,
        ReadResourceResult, Resource, ResourceContents, ResourceUpdatedNotification,
        ResourceUpdatedNotificationParam, ServerCapabilities, ServerConfig, ServerNotification,
        SubscribeRequestParams, UnsubscribeRequestParams,
    },
    service::RequestContext,
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;

use crate::lighting::files::Kind;
use crate::webui::api::{lighting_api, lighting_writes, playlists, songs_api};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::task::AbortHandle;

use crate::config::store::ConfigSection;
use crate::lighting::readiness::group_names;
use crate::player::Player;
use crate::player::lock_policy::Surface;
use crate::util::FaultKind;

/// Resource URI exposing the live player status as JSON. Clients can read it
/// directly or subscribe for `notifications/resources/updated` pushes on each
/// state change.
const RESOURCE_STATUS_URI: &str = "mtrack://status";
/// Resource URI exposing the current configuration YAML plus checksum.
const RESOURCE_CONFIG_URI: &str = "mtrack://config";
/// Live lighting state: per-fixture DMX values and the effects driving them.
const RESOURCE_LIGHTING_URI: &str = "mtrack://lighting/state";

/// Fastest a lighting subscriber is woken. The sampler runs at 20Hz; sending
/// every tick is more than a monitoring client needs. Ticks between
/// notifications are coalesced — the next payload sent is the current state,
/// not a backlog.
const LIGHTING_NOTIFY_INTERVAL_MS: u64 = 100;

/// The coalescing window, in milliseconds.
///
/// Overridable only so a test can widen it. The case to test is a change
/// landing *inside* this window and then holding steady, which at 100ms
/// is a race no test can hit reliably; widening it makes the same code path
/// deterministic. Nothing in production changes it.
static LIGHTING_NOTIFY_INTERVAL_OVERRIDE_MS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(LIGHTING_NOTIFY_INTERVAL_MS);

fn lighting_notify_interval() -> std::time::Duration {
    std::time::Duration::from_millis(
        LIGHTING_NOTIFY_INTERVAL_OVERRIDE_MS.load(std::sync::atomic::Ordering::Relaxed),
    )
}

/// Widens the coalescing window for a test. Only the lighting subscription
/// reads this, and only one test drives that path, so the global is not
/// contended in practice.
#[cfg(test)]
pub(crate) fn set_lighting_notify_interval_ms(ms: u64) {
    LIGHTING_NOTIFY_INTERVAL_OVERRIDE_MS.store(ms, std::sync::atomic::Ordering::Relaxed);
}

/// MCP server handler holding shared state for tool calls.
///
/// The `tool_router` field is populated by the `#[tool_router]` macro and read
/// indirectly through the generated `ServerHandler` impl.
#[derive(Clone)]
pub struct McpServer {
    player: Arc<Player>,
    tool_router: ToolRouter<McpServer>,
    /// Background tasks pushing resource-updated notifications for this
    /// session, keyed by resource URI. The handles abort on `Drop` to clean
    /// up cleanly when the session ends.
    subscriptions: Arc<Mutex<HashMap<String, SubscriptionHandle>>>,
}

/// Wraps a tokio `AbortHandle` so we drop subscriptions deterministically when
/// the `McpServer` (and therefore the session) is dropped.
struct SubscriptionHandle(AbortHandle);

impl Drop for SubscriptionHandle {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlayFromArgs {
    /// Time to start playback from: `mm:ss.mmm`, `Ns`, or a bare number of seconds (e.g. `1:23.456`, `45.5s`, `90`).
    pub start_time: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaySongFromArgs {
    /// Name of the song in the active playlist (or all-songs registry).
    pub song_name: String,
    /// Optional time to start playback from: `mm:ss.mmm`, `Ns`, or a bare number of seconds (e.g. `1:23.456`, `45.5s`, `90`).
    /// Defaults to song start.
    #[serde(default)]
    pub start_time: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SwitchPlaylistArgs {
    /// Name of the playlist to switch to.
    pub name: String,
}

/// Ambient light's mode: one of [`AmbientMode::ALL`]'s names.
fn ambient_mode_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    use crate::dmx::engine::AmbientMode;
    let names: Vec<&str> = AmbientMode::ALL.iter().map(|m| m.as_str()).collect();
    schemars::json_schema!({
        "type": "string",
        "enum": names,
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetAmbientModeArgs {
    /// `auto` (between songs, after its delay: the usual), `on` (now, over
    /// any song, until `auto` again) or `off` (none: ambient playing fades
    /// out).
    #[schemars(schema_with = "ambient_mode_schema")]
    pub mode: crate::dmx::engine::AmbientMode,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoopSectionArgs {
    /// Name of the section to loop. Must match a section defined on the current song.
    pub section_name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SeekArgs {
    /// Position to seek to: `mm:ss.mmm`, `Ns`, or a bare number of seconds (e.g. `1:23.456`, `45.5s`, `90`).
    pub position: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SeekToSectionArgs {
    /// Name of the section to seek to. Must match a section defined on the current song.
    pub section_name: String,
}

/// Schema helper for `body: serde_json::Value` fields in update-tool args.
///
/// Without an explicit schema, schemars emits `true` (any value) for
/// `serde_json::Value`, which MCP clients (notably Claude Code) interpret as
/// "string" and JSON-stringify the user's input before sending. That causes
/// the server to receive `Value::String("{\"device\": ...}")` instead of
/// `Value::Object(...)` and reject the payload as the wrong type.
///
/// All current `body` fields take object (`audio`, `midi`, `dmx`, `profile`),
/// array (`controllers`), or null (clear an optional subsection) — declare
/// exactly those so the wire encoding is correct.
fn update_body_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "type": ["object", "array", "null"],
    })
}

/// Common shape for any subsection-update tool. The `body` is the JSON form of
/// the subsection (e.g. an `Audio` block, an array of controllers, a profile).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateConfigArgs {
    /// JSON payload for the subsection being updated. Use `null` to clear an
    /// optional subsection (e.g. `audio: null`).
    #[schemars(schema_with = "update_body_schema")]
    pub body: serde_json::Value,
    /// Checksum returned by the most recent `get_config` call. The update is
    /// rejected if the on-disk config has changed since.
    pub expected_checksum: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileIndexArgs {
    /// Index of the profile in the `profiles` list.
    pub index: u32,
    /// JSON payload for the profile.
    #[schemars(schema_with = "update_body_schema")]
    pub body: serde_json::Value,
    /// Expected checksum from the last `get_config` call.
    pub expected_checksum: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveProfileArgs {
    /// Index of the profile to remove.
    pub index: u32,
    /// Expected checksum from the last `get_config` call.
    pub expected_checksum: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SongNameArgs {
    /// Name of the song as listed by `list_songs`.
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteSongArgs {
    /// Name of the song. If the song doesn't yet exist, a new directory is
    /// created under the songs root with this name (after sanity-checking).
    pub name: String,
    /// Full YAML body to write to `song.yaml`. Must parse as a `config::Song`.
    pub yaml: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaylistNameArgs {
    /// Optional playlist name. If omitted, returns the top-level `playlist:`
    /// file referenced from the mtrack config.
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WritePlaylistArgs {
    /// Playlist name. Required when writing into the `playlists_dir`. If only
    /// the top-level `playlist:` file is configured and `name` is omitted, that
    /// file is replaced.
    #[serde(default)]
    pub name: Option<String>,
    /// Full YAML body to write. Must parse as a `config::Playlist`.
    pub yaml: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ValidateLightingArgs {
    /// `.light` DSL source to validate.
    pub source: String,
    /// Song whose tempo map should resolve musical timing when the source has
    /// no `tempo` block of its own. Without it, a show using `@bar/beat`,
    /// `Nbeats`, or `Nbeat` cannot be validated even though it would load fine
    /// against that song. The source's `include`s also resolve against the
    /// song's lighting file, so a source with an `include` needs it.
    pub song: Option<String>,
    /// The song's lighting file the source is a draft of, as
    /// `write_song_lighting` names it, so its `include`s resolve where
    /// writing it would. Defaults to the song's first lighting file.
    #[serde(default)]
    pub file: Option<String>,
    /// Include each show's resolved cue timeline. Defaults to true; set false
    /// for a parse-only check on a very large show.
    #[serde(default = "default_true")]
    pub include_timeline: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SuggestGroupTagsArgs {
    /// A group name some song's show targets (see `list_groups`).
    pub group: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvaluateShowArgs {
    /// Song name as listed by `list_songs`. Alone, evaluates the song's
    /// registered lighting shows. Passed with `source`, supplies that song's
    /// tempo map so a draft using `@bar`/`beat` timing can be evaluated.
    pub song: Option<String>,
    /// `.light` DSL source to evaluate directly, without registering it against
    /// a song. Pass `song` as well if the source uses measure-based timing.
    pub source: Option<String>,
    /// Times to evaluate, each `mm:ss.mmm`, `Ns`, or a bare number of seconds (e.g. `1:23.456`, `45.5s`, `90`).
    pub times: Vec<String>,
    /// Include per-fixture channel values. Set false for a cheaper reply when
    /// only the active-effect list is wanted. Defaults to true.
    #[serde(default = "default_true")]
    pub include_fixtures: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnalyzeShowArgs {
    /// Song name as listed by `list_songs`. Alone, analyses the song's
    /// registered lighting shows. Passed with `source`, supplies that song's
    /// tempo map so a draft using `@bar`/`beat` timing can be analysed.
    pub song: Option<String>,
    /// `.light` DSL source to analyse directly. Pass `song` as well if the
    /// source uses measure-based timing.
    pub source: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetCuesArgs {
    /// Song to read cues from. Omit for the song the player currently has
    /// loaded. Naming a song reads it without making it current — inspecting
    /// one song's cues should not change which song is queued.
    pub song: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiffShowsArgs {
    /// Baseline: a song name, whose registered shows are used. With
    /// `a_source`, supplies the tempo map that `a_source` is parsed against.
    pub a_song: Option<String>,
    /// Baseline: `.light` DSL source. Pass `a_song` too if it uses `@bar`/`beat`.
    pub a_source: Option<String>,
    /// Candidate: a song name. With `b_source`, supplies the tempo map that
    /// `b_source` is parsed against.
    pub b_song: Option<String>,
    /// Candidate: `.light` DSL source. Pass `b_song` too if it uses `@bar`/`beat`.
    pub b_source: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SongLightingArgs {
    /// Song name as listed by `list_songs`.
    pub song: String,
    /// Lighting file basename, e.g. `main.light`. Must end with `.light`.
    pub file: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListGdtfModesArgs {
    /// Path to a .gdtf archive, relative to the project directory.
    pub path: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportGdtfArgs {
    /// Path to a .gdtf archive, relative to the project directory.
    pub path: String,
    /// Name for the fixture type; defaults to the GDTF's fixture name (with
    /// the archive's file stem added when another fixture has that name).
    pub name: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportMvrArgs {
    /// Path to an .mvr archive, relative to the project directory.
    pub path: String,
    /// Name for the venue; defaults to the archive's file stem.
    pub name: Option<String>,
    /// The MVR-space point, in millimeters, that becomes the stage origin
    /// (downstage-center on the deck). Omitted, a re-import keeps the
    /// venue's recorded origin and a fresh seed uses the MVR's own.
    pub origin_mm: Option<[f64; 3]>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportMvrArgs {
    /// The venue to export, by name.
    pub venue: String,
    /// The `.mvr` file name; exports always land in the project's
    /// `lighting/export/` directory. Defaults to `<venue>.mvr`.
    pub output: Option<String>,
    /// Put each fixture on an MVR layer named after its first tag.
    pub layers_from_tags: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteSongLightingArgs {
    /// Song name as listed by `list_songs`.
    pub song: String,
    /// Lighting file basename to create or replace (e.g. `main.light`). Must
    /// end with `.light` and contain no path separators.
    pub file: String,
    /// Full `.light` DSL source. The server validates this with the lighting
    /// parser before writing.
    pub source: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LightingFileArgs {
    /// The file's path relative to the configured directory, as the
    /// listing gives it (`club.venue`, `tour/old.light`).
    pub file: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LightingNameArgs {
    /// The venue's or fixture type's name, as its file declares it.
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteVenueArgs {
    /// The venue's name: the one venue `source` declares.
    pub name: String,
    /// The venue's whole file: this one venue and nothing else.
    pub source: String,
    /// The venue's old name, to rename it.
    #[serde(default)]
    pub from: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteFixtureTypeArgs {
    /// The fixture type's name: the one type `source` declares.
    pub name: String,
    /// The type's whole file: this one fixture type and nothing else.
    pub source: String,
    /// The type's old name, to rename it; every venue line naming the old
    /// name is retyped.
    #[serde(default)]
    pub from: Option<String>,
    /// `fixture` moves a `.light` type to a `.fixture`; `light` keeps a
    /// `.light` (refused for a `.fixture`). New types are `.fixture`.
    #[serde(default)]
    pub ext: Option<String>,
}

/// String replacement parameters shared by every patch tool. Matches the
/// `Edit`-tool ergonomic familiar from Claude Code: by default the change
/// applies only when `old_string` occurs exactly once, forcing the caller to
/// expand context until the match is unambiguous; `replace_all` opts into
/// blanket replacement.
///
/// Each patch tool takes these three fields itself rather than through
/// `#[serde(flatten)]`, which unknown-field rejection does not work with.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct PatchFields {
    /// Exact text to replace. Must occur in the file.
    pub old_string: String,
    /// Replacement text.
    pub new_string: String,
    /// If true, replace every occurrence. If false (default), the tool errors
    /// when `old_string` occurs more than once.
    #[serde(default)]
    pub replace_all: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchSongArgs {
    /// Name of the song as listed by `list_songs`.
    pub name: String,
    /// Exact text to replace. Must occur in the file.
    pub old_string: String,
    /// Replacement text.
    pub new_string: String,
    /// If true, replace every occurrence. If false (default), the tool errors
    /// when `old_string` occurs more than once.
    #[serde(default)]
    pub replace_all: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchPlaylistArgs {
    /// Optional playlist name. With `null`/omitted, edits the top-level
    /// `playlist:` file.
    #[serde(default)]
    pub name: Option<String>,
    /// Exact text to replace. Must occur in the file.
    pub old_string: String,
    /// Replacement text.
    pub new_string: String,
    /// If true, replace every occurrence. If false (default), the tool errors
    /// when `old_string` occurs more than once.
    #[serde(default)]
    pub replace_all: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchSongLightingArgs {
    /// Name of the song as listed by `list_songs`.
    pub song: String,
    /// Lighting file basename, e.g. `main.light`.
    pub file: String,
    /// Exact text to replace. Must occur in the file.
    pub old_string: String,
    /// Replacement text.
    pub new_string: String,
    /// If true, replace every occurrence. If false (default), the tool errors
    /// when `old_string` occurs more than once.
    #[serde(default)]
    pub replace_all: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchLightingFileArgs {
    /// The venue's or fixture type's name, as its file declares it.
    pub name: String,
    /// Exact text to replace. Must occur in the file.
    pub old_string: String,
    /// Replacement text.
    pub new_string: String,
    /// If true, replace every occurrence. If false (default), the tool errors
    /// when `old_string` occurs more than once.
    #[serde(default)]
    pub replace_all: bool,
}

#[tool_router]
impl McpServer {
    pub fn new(player: Arc<Player>) -> Self {
        Self {
            player,
            tool_router: Self::router(),
            subscriptions: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    #[tool(description = "Return the current playback status: active playlist, \
        current song, whether a song is playing, elapsed time, and — when a \
        light show is loaded — whether its timeline is armed and where its cue \
        pointer sits. `lighting.armed` false, or `cues_remaining` 0 while the \
        song is still playing, means no cues will fire for the rest of this \
        playback. `transitions` says what breaking a looping song's loop would \
        do, by the playlist: the current entry's `fade_out`, and the song \
        `next` and `previous` would move to with its `fade_in` (each `null` \
        for none). `ambient` is the show the rig plays while no song is: its \
        `mode` (`auto`, `on` or `off`; see `set_ambient_mode`), `show` file \
        (`null` for none), `source` (whose settings the show plays: \
        `profile`, `playlist`, or `entry` for the playlist entry waited on; \
        `null` with no show) and `state` (`pending` while its delay runs, \
        `playing`, `off`, or `unavailable` when `on` has no show to play); \
        `null` without a DMX engine. `auto_play` is a song about to start \
        by itself (its playlist entry's `auto_play` gap running): its `song` \
        and `starts_in_seconds`, `null` when none is. `ending` is a looping \
        song fading out after a stop (or next or previous at the end of the \
        list) over its entry's `fade_out`, the player stopped under it: its \
        `song` and `remaining_seconds`, `null` when none is; a second `stop` \
        cuts it. `locked` is whether the player is locked, which refuses \
        every write tool until it is unlocked from the web UI. \
        `section_loop` is the section looping (`name`, `start_ms`, `end_ms`), \
        `null` when none is; `loop_state` is the reactive section loop's \
        `state` (`idle`, `section_offered`, `loop_armed`, `looping` or \
        `break_requested`) and, but when idle, its `section_name`.")]
    async fn status(&self) -> Result<CallToolResult, McpError> {
        Ok(ok_json(self.status_snapshot().await?))
    }

    #[tool(description = "Return runtime identity for the connected mtrack \
        instance: resolved hostname, active hardware profile name, and the \
        live state (`connected`/`not_connected`/...) and device name of each \
        subsystem (audio, MIDI, DMX, trigger). Use this to confirm which host \
        a configuration's `profiles` list selected and what hardware is \
        actually wired up. `audio_output` additionally reports whether the \
        output callback is still running and whether non-silent audio is being \
        written — check it when diagnosing 'no sound', since the audio \
        subsystem reads `connected` from the moment the device opens, \
        regardless of whether anything is flowing.")]
    async fn host_info(&self) -> Result<CallToolResult, McpError> {
        let snapshot = self.player.hardware_status();
        let json = serde_json::to_value(&snapshot).map_err(|e| {
            McpError::internal_error(format!("failed to serialize hardware status: {e}"), None)
        })?;
        Ok(ok_json(json))
    }

    #[tool(
        description = "List all songs loaded in the song repository. Returns name, \
        duration, and track count for each song."
    )]
    async fn list_songs(&self) -> Result<CallToolResult, McpError> {
        let songs = self.player.songs();
        let entries: Vec<Value> = songs
            .sorted_list()
            .iter()
            .map(|s| song_summary(s))
            .collect();
        Ok(ok_json(json!({
            "count": entries.len(),
            "songs": entries,
        })))
    }

    #[tool(description = "List the names of all configured playlists.")]
    async fn list_playlists(&self) -> Result<CallToolResult, McpError> {
        let names = self.player.list_playlists();
        Ok(ok_json(json!({ "playlists": names })))
    }

    #[tool(
        description = "Return the cue list for a song's lighting timeline. With \
        no `song`, reads the timeline the player currently has loaded (index + \
        time). With a `song`, reads that song's registered shows without making \
        it current, reporting each cue's resolved time, musical position, and \
        effect count."
    )]
    async fn get_cues(
        &self,
        Parameters(args): Parameters<GetCuesArgs>,
    ) -> Result<CallToolResult, McpError> {
        // A named song is read from its registered shows rather than by making
        // it current: inspecting cues is a read, and it should not have the
        // side effect of changing what is queued.
        if let Some(name) = args.song.as_deref() {
            let song = self.song(name)?;
            let shows = crate::lighting::evaluate::registered_shows(&song);

            // Merged and time-sorted by the player's own timeline, so the
            // same song answers as the loaded timeline does.
            let timeline = crate::lighting::timeline::LightingTimeline::new(shows);
            let tempo = timeline.tempo_map();
            let cues: Vec<Value> = timeline
                .cue_effect_counts()
                .into_iter()
                .enumerate()
                .map(|(index, (time, effects))| {
                    json!({
                        "index": index,
                        "time": format_duration(time),
                        "seconds": time.as_secs_f64(),
                        "position": tempo.map(|m| m.position_label(time)),
                        "effects": effects,
                    })
                })
                .collect();
            return Ok(ok_json(json!({ "song": name, "cues": cues })));
        }

        let cues: Vec<Value> = self
            .player
            .get_cues()
            .into_iter()
            .map(|(time, index)| {
                json!({
                    "index": index,
                    "time": format_duration(time),
                })
            })
            .collect();
        Ok(ok_json(json!({ "cues": cues })))
    }

    #[tool(
        description = "Return a human-readable summary of all lighting effects \
        currently active on the player. For a structured answer — and for what \
        each fixture is actually outputting — use `get_fixture_state`."
    )]
    async fn get_active_effects(&self) -> Result<CallToolResult, McpError> {
        let summary = self.player.active_effects_summary();
        Ok(CallToolResult::success(vec![ContentBlock::text(summary)]))
    }

    #[tool(
        description = "Return what the rig is doing right now: per-fixture DMX \
        channel values (0-255, including virtual-dimmer RGB scaling), which \
        effects are driving each fixture, and the active effects with the \
        fixtures each resolved to. This is the live twin of `evaluate_show` and \
        returns the same shape, so predicted and actual state can be compared \
        directly. Unlike `get_active_effects` it distinguishes fixtures rather \
        than only counting them."
    )]
    async fn get_fixture_state(&self) -> Result<CallToolResult, McpError> {
        Ok(ok_json(self.lighting_snapshot().await?))
    }

    // ---- Playback control ----

    #[tool(description = "Start playback of the current song in the active playlist.")]
    async fn play(&self) -> Result<CallToolResult, McpError> {
        let song = self.player.play().await.map_err(precondition_err)?;
        let Some(song) = song else {
            return Ok(ok_json(self.declined().await));
        };
        Ok(ok_json(json!({
            "started": true,
            "now_playing": song_summary(&song),
        })))
    }

    /// The reply for a play the player did not start: why, as the player
    /// reads it (one already playing, an empty playlist), and what to do.
    /// Echoing a requested time back here would read as success.
    async fn declined(&self) -> Value {
        json!({
            "started": false,
            "now_playing": Value::Null,
            "reason": self.player.play_declined().await.to_string(),
            "hint": "check `status`; call `stop` first, or use `seek` to \
                     move within the current song",
        })
    }

    #[tool(
        description = "Start playback of the current song from a specific time \
        (e.g. `1:23.456`, `45.5s` or `90`)."
    )]
    async fn play_from(
        &self,
        Parameters(args): Parameters<PlayFromArgs>,
    ) -> Result<CallToolResult, McpError> {
        let start = parse_duration(&args.start_time)?;
        let song = self
            .player
            .play_from(start)
            .await
            .map_err(precondition_err)?;
        let Some(song) = song else {
            return Ok(ok_json(self.declined().await));
        };
        Ok(ok_json(json!({
            "started": true,
            "now_playing": song_summary(&song),
            "start_time": format_duration(start),
        })))
    }

    #[tool(
        description = "Play a named song from a specific time. Switches the current \
        playlist position to that song."
    )]
    async fn play_song_from(
        &self,
        Parameters(args): Parameters<PlaySongFromArgs>,
    ) -> Result<CallToolResult, McpError> {
        let start = match args.start_time.as_deref() {
            Some(s) => parse_duration(s)?,
            None => std::time::Duration::ZERO,
        };
        let song = self
            .player
            .play_song_from(&args.song_name, start)
            .await
            .map_err(precondition_err)?;

        let Some(song) = song else {
            return Ok(ok_json(self.declined().await));
        };

        Ok(ok_json(json!({
            "started": true,
            "now_playing": song_summary(&song),
            "start_time": format_duration(start),
        })))
    }

    #[tool(description = "Seek within the current song. While playing, playback \
        restarts at the position with all subsystems re-synchronized; while \
        stopped, the position is used by the next play.")]
    async fn seek(
        &self,
        Parameters(args): Parameters<SeekArgs>,
    ) -> Result<CallToolResult, McpError> {
        let position = parse_duration(&args.position)?;
        self.player
            .seek_to(position)
            .await
            .map_err(precondition_err)?;
        Ok(ok_json(json!({
            "position": format_duration(position),
        })))
    }

    #[tool(description = "Seek to the start of a named section of the current song.")]
    async fn seek_to_section(
        &self,
        Parameters(args): Parameters<SeekToSectionArgs>,
    ) -> Result<CallToolResult, McpError> {
        self.player
            .seek_to_section(&args.section_name)
            .await
            .map_err(precondition_err)?;
        Ok(ok_json(json!({ "section": args.section_name })))
    }

    #[tool(description = "Stop playback of the currently playing song. A \
        looping song whose playlist entry has a `fade_out` fades out over it \
        first, the player stopped under it (see `ending` in `status`); a \
        second stop cuts it at once.")]
    async fn stop(&self) -> Result<CallToolResult, McpError> {
        let song = self.player.stop().await;
        Ok(ok_json(json!({
            "stopped": song.as_ref().map(|s| song_summary(s)),
        })))
    }

    #[tool(
        description = "Advance the active playlist to the next song. Returns the \
        new current song. On a looping song this breaks the loop and returns the \
        song playback moves on to, which starts a moment later; on the last \
        song it ends the loop as `stop` does instead."
    )]
    async fn next(&self) -> Result<CallToolResult, McpError> {
        let song = self.player.next().await;
        Ok(ok_json(json!({
            "current_song": song.as_ref().map(|s| song_summary(s)),
        })))
    }

    #[tool(
        description = "Move the active playlist to the previous song. Returns the \
        new current song. On a looping song this breaks the loop and returns the \
        song playback moves back to, which starts a moment later; on the \
        first song it ends the loop as `stop` does instead."
    )]
    async fn previous(&self) -> Result<CallToolResult, McpError> {
        let song = self.player.prev().await;
        Ok(ok_json(json!({
            "current_song": song.as_ref().map(|s| song_summary(s)),
        })))
    }

    #[tool(description = "Switch the player to a different playlist by name.")]
    async fn switch_playlist(
        &self,
        Parameters(args): Parameters<SwitchPlaylistArgs>,
    ) -> Result<CallToolResult, McpError> {
        self.player
            .switch_to_playlist(&args.name)
            .await
            .map_err(|e| fault_err(e.kind(), e.to_string()))?;
        Ok(ok_json(json!({ "active_playlist": args.name })))
    }

    #[tool(description = "Stop all currently playing triggered samples.")]
    async fn stop_samples(&self) -> Result<CallToolResult, McpError> {
        self.player.stop_samples();
        Ok(ok_json(json!({ "ok": true })))
    }

    #[tool(description = "Set ambient light's mode. `on` fades the ambient show \
        in now, over its `fade_in`, and holds it until the mode is `auto` \
        again -- over a song's own show too, which plays on underneath, so \
        going back to `auto` mid-song crosses back to the song where it is. \
        `off` fades ambient out, over its `fade_out`, and plays none: the \
        stage is dark between songs, and songs light as ever. `auto` (the \
        mode at startup; it is not saved) plays ambient between songs after \
        its delay. Returns `ambient` as `status` does; `state` \
        `unavailable` means `on` with no ambient show to play.")]
    async fn set_ambient_mode(
        &self,
        Parameters(args): Parameters<SetAmbientModeArgs>,
    ) -> Result<CallToolResult, McpError> {
        let mode = args.mode;
        let player = self.player.clone();
        tokio::task::spawn_blocking(move || player.set_ambient_mode(mode))
            .await
            .map_err(internal_err)?;
        Ok(ok_json(
            json!({ "ambient": ambient_json(self.player.ambient_status().await.as_ref()) }),
        ))
    }

    #[tool(
        description = "Call off an auto play waiting to start (`status.auto_play`), \
        and nothing else: the player stays stopped on that song, and ambient \
        light comes up as after a stop. `cancelled` is false when none was \
        waiting."
    )]
    async fn cancel_auto_play(&self) -> Result<CallToolResult, McpError> {
        Ok(ok_json(
            json!({ "cancelled": self.player.cancel_waiting_auto_play() }),
        ))
    }

    #[tool(description = "Activate section looping for a named section on the current song.")]
    async fn loop_section(
        &self,
        Parameters(args): Parameters<LoopSectionArgs>,
    ) -> Result<CallToolResult, McpError> {
        self.player
            .loop_section(&args.section_name)
            .await
            .map_err(precondition_err)?;
        Ok(ok_json(json!({ "looping": args.section_name })))
    }

    #[tool(
        description = "Deactivate section looping. The current iteration finishes \
        and playback continues past the section."
    )]
    async fn stop_section_loop(&self) -> Result<CallToolResult, McpError> {
        self.player.stop_section_loop();
        Ok(ok_json(json!({ "ok": true })))
    }

    #[tool(
        description = "Acknowledge the current section in reactive looping mode, \
        arming the loop so it engages at the section end."
    )]
    async fn section_ack(&self) -> Result<CallToolResult, McpError> {
        self.player.section_ack().await.map_err(precondition_err)?;
        Ok(ok_json(json!({ "ok": true })))
    }

    // ---- Configuration ----

    #[tool(description = "Return the full mtrack configuration as YAML, plus a \
        checksum to pass to subsequent update tools for optimistic concurrency. \
        An MCP bearer_token reads \"(hidden)\"; sending that back keeps it.")]
    async fn get_config(&self) -> Result<CallToolResult, McpError> {
        let store = self.config_store()?;
        let (yaml, checksum) = store.read_yaml().await.map_err(internal_err)?;
        Ok(ok_json(json!({
            "yaml": yaml,
            "checksum": checksum,
        })))
    }

    #[tool(
        description = "Update the `audio` subsection of the configuration. The \
        `body` field accepts the same JSON structure as the `audio:` YAML block, \
        or `null` to remove it."
    )]
    async fn update_audio(
        &self,
        Parameters(args): Parameters<UpdateConfigArgs>,
    ) -> Result<CallToolResult, McpError> {
        self.update_section(ConfigSection::Audio, args).await
    }

    #[tool(
        description = "Update the `midi` subsection of the configuration. Pass \
        `null` to remove it."
    )]
    async fn update_midi(
        &self,
        Parameters(args): Parameters<UpdateConfigArgs>,
    ) -> Result<CallToolResult, McpError> {
        self.update_section(ConfigSection::Midi, args).await
    }

    #[tool(
        description = "Update the `dmx` subsection of the configuration. Pass \
        `null` to remove it."
    )]
    async fn update_dmx(
        &self,
        Parameters(args): Parameters<UpdateConfigArgs>,
    ) -> Result<CallToolResult, McpError> {
        self.update_section(ConfigSection::Dmx, args).await
    }

    #[tool(
        description = "Replace the entire `controllers` list. Pass an array of \
        controller definitions, each tagged with a `kind` discriminator."
    )]
    async fn update_controllers(
        &self,
        Parameters(args): Parameters<UpdateConfigArgs>,
    ) -> Result<CallToolResult, McpError> {
        self.update_section(ConfigSection::Controllers, args).await
    }

    #[tool(description = "Append a new hardware profile to the `profiles` list.")]
    async fn add_profile(
        &self,
        Parameters(args): Parameters<UpdateConfigArgs>,
    ) -> Result<CallToolResult, McpError> {
        let store = self.config_store()?;
        let profile: crate::config::Profile = serde_json::from_value(args.body)
            .map_err(|e| McpError::invalid_params(format!("invalid profile: {e}"), None))?;
        let snapshot = store
            .add_profile(profile, &args.expected_checksum)
            .await
            .map_err(config_err)?;
        self.reload_and_respond(snapshot).await
    }

    #[tool(description = "Update the profile at a given index in the `profiles` \
        list. Top-level sections (`audio`, `midi`, `dmx`, `trigger`, \
        `controllers`, `notifications`, `status_events`, `hostname`) that the \
        body leaves out keep their current values; set a section to `null` to \
        remove it. A section that is present replaces the current one whole.")]
    async fn update_profile(
        &self,
        Parameters(args): Parameters<ProfileIndexArgs>,
    ) -> Result<CallToolResult, McpError> {
        let store = self.config_store()?;
        let profile = store
            .profile_from_update(args.index as usize, args.body)
            .await
            .map_err(|e| McpError::invalid_params(e.to_string(), None))?;
        let snapshot = store
            .update_profile(args.index as usize, profile, &args.expected_checksum)
            .await
            .map_err(config_err)?;
        self.reload_and_respond(snapshot).await
    }

    #[tool(description = "Remove the profile at a given index in the `profiles` list.")]
    async fn remove_profile(
        &self,
        Parameters(args): Parameters<RemoveProfileArgs>,
    ) -> Result<CallToolResult, McpError> {
        let store = self.config_store()?;
        let snapshot = store
            .remove_profile(args.index as usize, &args.expected_checksum)
            .await
            .map_err(config_err)?;
        self.reload_and_respond(snapshot).await
    }

    // ---- Song / playlist file editing ----

    #[tool(description = "Read the raw `song.yaml` for a song. Works for both \
        directory-layout songs (`<dir>/song.yaml`) and flat-layout songs \
        (`<dir>/<name>.yaml`) — the exact source file recorded at load time \
        is used.")]
    async fn read_song(
        &self,
        Parameters(args): Parameters<SongNameArgs>,
    ) -> Result<CallToolResult, McpError> {
        let song = self.song(&args.name)?;
        let path = song.config_path_or_default();
        let body = read_text(&path).await?;
        Ok(ok_json(json!({
            "name": song.name(),
            "path": path.display().to_string(),
            "yaml": body,
        })))
    }

    #[tool(description = "Return detailed metadata for a loaded song: track \
        names with source file + channel, sections, lighting show references, \
        MIDI playback presence, loop flag, and (when the song's click track \
        has been analyzed) the beat-grid summary (counts + measure starts), \
        dominant BPM, the detected `lead_in_seconds` (where bar 1 beat 1 \
        actually falls, which a `tempo` block written as `start: 0ms` gets \
        wrong by exactly that much), and a `tempo_segments` list that breaks \
        the song into \
        runs of roughly constant tempo (each with `start_seconds`, \
        `end_seconds`, `beat_count`, `bpm`). `bpm_unit` says what the BPMs \
        count: `quarter` when the song or one of its shows declares a meter \
        (each bar's clicks are read against that bar's length, so a 12/8 \
        dotted-quarter click reports the tempo block's quarter-note BPM), \
        `click` otherwise (one beat per detected click). `beat_count` always \
        counts clicks. The raw per-beat times are NOT included here — call \
        `song_beat_grid` for those.")]
    async fn song_details(
        &self,
        Parameters(args): Parameters<SongNameArgs>,
    ) -> Result<CallToolResult, McpError> {
        let song = self.song(&args.name)?;

        let tracks: Vec<Value> = song
            .tracks()
            .iter()
            .map(|t| {
                json!({
                    "name": t.name(),
                    "file": t.file().display().to_string(),
                    "file_channel": t.file_channel(),
                })
            })
            .collect();

        let summary = song.summary();

        // Summary-only beat grid: counts + measure starts (small, useful for
        // bar-boundary work) but without the per-beat times that dominate
        // response size for long songs. Call `song_beat_grid` for those.
        let beat_grid = song.beat_grid().map(|g| {
            json!({
                "beat_count": g.beats.len(),
                "measure_count": g.measure_starts.len(),
                "measure_starts": g.measure_starts,
                // Where bar 1 beat 1 actually falls. A show's `tempo` block
                // written as `start: 0ms` is wrong by exactly this much, and
                // nothing else says so.
                "lead_in_seconds": g.lead_in().as_secs_f64(),
            })
        });
        // With a declared meter the click intervals are read as quarter notes,
        // the unit a `tempo` block is written in; without one, a click is all
        // there is to count.
        let quarter_intervals = song.beat_grid().and_then(|g| {
            declared_meter(&song).and_then(|meter| quarter_note_intervals(g, &meter))
        });
        let (bpm, tempo_segments, bpm_unit) = match (song.beat_grid(), &quarter_intervals) {
            (Some(g), Some((intervals, weights))) => (
                compute_bpm_from_intervals(intervals),
                compute_tempo_segments_from(&g.beats, intervals, weights),
                Some("quarter"),
            ),
            (Some(g), None) => (
                compute_bpm_from_beats(&g.beats),
                compute_tempo_segments(&g.beats),
                Some("click"),
            ),
            (None, _) => (None, Vec::new(), None),
        };

        let light_shows: Vec<Value> = song
            .light_shows()
            .iter()
            .map(|ls| {
                json!({
                    "universe": ls.universe_name(),
                    "file": ls.dmx_file_path().display().to_string(),
                })
            })
            .collect();
        let dsl_lighting_shows: Vec<Value> = song
            .dsl_lighting_shows()
            .iter()
            .map(|s| {
                let shows = s.shows();
                let show_names: Vec<&String> = shows.keys().collect();
                json!({
                    "file": s.file_path().display().to_string(),
                    "shows": show_names,
                })
            })
            .collect();

        Ok(ok_json(json!({
            "name": summary.name,
            "base_path": song.base_path().display().to_string(),
            "config_path": song.config_path().map(|p| p.display().to_string()),
            "duration": format_duration(summary.duration),
            "duration_seconds": summary.duration.as_secs_f64(),
            "num_channels": song.num_channels(),
            "loop_playback": song.loop_playback(),
            "loop_crossfade_seconds": song.loop_crossfade().map(|d| d.as_secs_f64()),
            "loop_crossfade_cut": song.loop_crossfade_cut(),
            "has_midi_playback": song.midi_playback().is_some(),
            "tracks": tracks,
            "sections": summary.sections,
            "beat_grid": beat_grid,
            "bpm": bpm,
            "bpm_unit": bpm_unit,
            "tempo_segments": tempo_segments,
            "light_shows": light_shows,
            "dsl_lighting_shows": dsl_lighting_shows,
        })))
    }

    #[tool(description = "Return the raw beat-grid arrays for a song: every \
        detected beat time in seconds, plus the indices of measure starts. \
        Use this only when you need per-beat detail (custom beat-grid \
        analysis, building a bar ruler UI, debugging click detection); the \
        response can be tens of kilobytes for long songs. For dominant BPM \
        or tempo arrangement, prefer `song_details`. Returns `null` for \
        `beats`/`measure_starts` if the song has no cached beat grid.")]
    async fn song_beat_grid(
        &self,
        Parameters(args): Parameters<SongNameArgs>,
    ) -> Result<CallToolResult, McpError> {
        let song = self.song(&args.name)?;
        let grid = song.beat_grid();
        Ok(ok_json(json!({
            "name": song.name(),
            "beats": grid.map(|g| g.beats.clone()),
            "measure_starts": grid.map(|g| g.measure_starts.clone()),
        })))
    }

    #[tool(description = "Write a song's config, by the web UI's rules. A song \
        that exists (loaded, failed to load, or a folder of that name) is \
        saved as the song editor saves it: to the file it was loaded from, \
        never over another song's config, and not renamed onto a name \
        another song holds. Otherwise the song is created as the web UI \
        creates one: a new folder under the songs root with a `song.yaml`, \
        refused if the name the YAML declares is another song's. The YAML \
        is validated as a song config before anything is written.")]
    async fn write_song(
        &self,
        Parameters(args): Parameters<WriteSongArgs>,
    ) -> Result<CallToolResult, McpError> {
        // Taken turns with the song's other writers, here and in the web UI,
        // whose edits read the file first.
        let _writing = crate::webui::api::songs_api::SONG_WRITES.lock().await;
        let songs_root = self.songs_root_verified().await?;
        let root = songs_root.as_path();
        // The web UI's save of a song it finds (PUT), else its create
        // (POST): one rule each, whoever writes.
        let written = if songs_api::resolve_song_dir(&self.player, root, &args.name).is_ok() {
            songs_api::save_song(&self.player, root, &args.name, args.yaml.clone()).await
        } else {
            songs_api::create_song(&self.player, root, &args.name, args.yaml.clone()).await
        };
        let yaml_path = song_web(written)?;
        // Rescan the songs directory so list_songs / read_song see the new or
        // updated song without requiring an mtrack restart.
        self.reload_player_songs().await?;
        Ok(ok_json(json!({
            "path": yaml_path.display().to_string(),
            "bytes": args.yaml.len(),
        })))
    }

    #[tool(description = "Read a playlist YAML file. With no `name`, reads the \
        top-level `playlist:` file from the mtrack config. With a `name`, reads \
        `<playlists_dir>/<name>.yaml`, else `<name>.yml`.")]
    async fn read_playlist(
        &self,
        Parameters(args): Parameters<PlaylistNameArgs>,
    ) -> Result<CallToolResult, McpError> {
        let path = self
            .resolve_playlist_path(args.name.as_deref())
            .await?
            .path()
            .to_path_buf();
        let body = read_text(&path).await?;
        Ok(ok_json(json!({
            "path": path.display().to_string(),
            "yaml": body,
        })))
    }

    #[tool(
        description = "Write a playlist YAML file. Validates the YAML against \
        `config::Playlist`, and its transitions against the songs, before \
        writing. With no `name`, writes the top-level playlist file. With a \
        `name`, writes `<playlists_dir>/<name>.yaml` (or the `<name>.yml` \
        already there) and creates the file if missing; `all_songs` is the \
        player's own and has no file. Each `songs:` entry is a song name, or a map with `song:` and \
        its own transitions: `fade_out` (how a looping song fades out under the \
        next song when play/next/previous breaks its loop) and `fade_in` (how \
        the song fades in when it starts under such a fade-out). Each is a \
        length (`3s`, `500ms`, `6beats`, `1measure`; `0s` for none) or a map \
        with `length`, `curve` (`equal_power` or `linear`), `exclude` (track \
        names that do not fade) and, for `fade_out` only, `lights` (how long \
        the lights cross into the next song's show). An entry's `auto_play` \
        (`true`, `false`, or a gap such as `2s`) starts its song by itself when \
        the song before it ends or next/previous lands on it while stopped. \
        A top-level `ambient:` \
        sets the playlist's ambient light, played while no song is: `false` \
        for none, or a map of `show` (a `.light` file, relative to the \
        project), `delay`, `fade_in` and `fade_out`, each overriding the \
        profile's `dmx.lighting.ambient`. An entry's own `ambient:`, in the \
        same form, sets the ambient light in the gap before its song, while \
        the player waits on it, its settings overriding the playlist's one by \
        one; one naming a `show` plays even under a playlist's `false`."
    )]
    async fn write_playlist(
        &self,
        Parameters(args): Parameters<WritePlaylistArgs>,
    ) -> Result<CallToolResult, McpError> {
        // Taken turns with the web UI's playlist saves, which read the file
        // to keep what the editor does not send.
        let _writing = crate::webui::api::playlists::PLAYLIST_WRITES.lock().await;
        let file = self.playlist_file_to_write(args.name.as_deref()).await?;
        // Checked under the lock, against the songs and the file as they
        // are: a web song delete holds it while it takes the song off every
        // playlist, and a check before it would write the deleted song back.
        self.validate_playlist(&args.yaml).await?;
        let project = self.project_dir()?;
        let written =
            web(playlists::write_playlist_file(&file, args.yaml.clone(), &project).await).await?;
        // Rebuild the player's playlist set so `list_playlists` /
        // `switch_playlist` see the new file without requiring a restart.
        self.reload_player_songs().await?;
        Ok(ok_json(json!({
            "path": written.display().to_string(),
            "bytes": args.yaml.len(),
        })))
    }

    // ---- Lighting ----

    #[tool(
        description = "Return a concise reference for the mtrack lighting DSL. \
        ALWAYS read this before generating `.light` files."
    )]
    async fn lighting_dsl_reference(&self) -> Result<CallToolResult, McpError> {
        Ok(CallToolResult::success(vec![ContentBlock::text(
            super::dsl_reference::dsl_reference(&self.player.layers()),
        )]))
    }

    #[tool(description = "Parse a `.light` DSL source and report any syntax or \
        semantic errors. On success returns each show with its resolved cue \
        timeline: every cue's index, the absolute time it lands on, and — when \
        the show has a tempo map — the bar/beat that time corresponds to. \
        \"It parses\" and \"the cues are where I think they are\" are different \
        claims, especially with meter changes in play; the timeline answers the \
        second without touching the player or the song config. Returns an error \
        message otherwise.")]
    async fn validate_lighting(
        &self,
        Parameters(args): Parameters<ValidateLightingArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (tempo, draft_path, root) = match args.song.as_deref() {
            Some(name) => {
                let song = self.song(name)?;
                let path = match args.file.as_deref() {
                    Some(file) => {
                        validate_lighting_filename(file)?;
                        song_lighting_target(&song, file)
                    }
                    None => song.lighting_draft_path(),
                };
                (
                    song_lighting_tempo(&song),
                    Some(path),
                    Some(self.include_root(&song).await),
                )
            }
            None => (None, None, None),
        };
        let parsed_shows = crate::lighting::parser::parse_light_file_within(
            &self.player.layers(),
            &args.source,
            draft_path.as_deref(),
            root.as_deref(),
            tempo.as_ref(),
        )
        .map_err(|e| e.to_string());
        match parsed_shows {
            Ok(shows) => {
                let parsed: Vec<_> = shows.values().cloned().collect();
                let warnings = self.lint_warnings(&parsed, args.song.as_deref()).await?;
                let mut summary: Vec<Value> = shows
                    .iter()
                    .map(|(name, show)| {
                        let mut entry = json!({
                            "name": name,
                            "cues": show.cues.len(),
                        });
                        if args.include_timeline {
                            entry["timeline"] = json!(cue_timeline(show));
                        }
                        entry
                    })
                    .collect();
                // Shows come out of a HashMap; order them so two runs of the
                // same source can be diffed against each other.
                summary.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
                Ok(ok_json(json!({
                    "ok": true,
                    "shows": summary,
                    "warnings": warnings,
                })))
            }
            Err(e) => Ok(ok_json(json!({
                "ok": false,
                "error": e,
            }))),
        }
    }

    /// Runs the non-fatal checks over parsed shows, gathering whatever context
    /// is available: the venue's group resolution, and — when a song is named —
    /// its duration and click-derived beat grid.
    ///
    /// A check whose input is missing is skipped rather than guessed at, so
    /// validating a bare source with no song and no venue reports nothing
    /// rather than reporting everything as suspicious.
    async fn lint_warnings(
        &self,
        shows: &[crate::lighting::parser::LightShow],
        song: Option<&str>,
    ) -> Result<Vec<Value>, McpError> {
        // Resolved before the song is looked up: `LintContext` borrows the
        // song, and a borrow of it must not be held across an await. The
        // context itself is built by the same code the web UI's readiness hub
        // uses, so the two cannot disagree.
        let facts = crate::lighting::readiness::facts_from_engine(
            self.player.dmx_engine(),
            group_names(shows),
        )
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;

        let song = match song {
            Some(name) => Some(self.song(name)?),
            None => None,
        };

        Ok(facts
            .lint(shows, song.as_deref())
            .into_iter()
            .map(|w| json!({"kind": w.kind, "message": w.message}))
            .collect())
    }

    /// Builds the live lighting payload returned by `get_fixture_state` and by
    /// reading the `mtrack://lighting/state` resource, so the tool and the
    /// resource never drift. Thin wrapper around [`build_lighting_snapshot`].
    pub(crate) async fn lighting_snapshot(&self) -> Result<Value, McpError> {
        build_lighting_snapshot(&self.player).await
    }

    /// The folder a song's lighting `include`s must stay inside: the songs
    /// root, or the song's own folder when the root cannot be resolved.
    async fn include_root(&self, song: &crate::songs::Song) -> std::path::PathBuf {
        match self.songs_root_verified().await {
            Ok(root) => root.as_path().to_path_buf(),
            Err(_) => song.base_path().to_path_buf(),
        }
    }

    /// Resolves `evaluate_show`'s `song`/`source` choice into the shows to
    /// evaluate plus the song's tempo map, if any.
    async fn resolve_shows_to_evaluate(
        &self,
        args: &EvaluateShowArgs,
    ) -> Result<
        (
            Vec<crate::lighting::parser::LightShow>,
            Option<crate::lighting::tempo::TempoMap>,
        ),
        McpError,
    > {
        match (&args.song, &args.source) {
            (Some(name), Some(source)) => {
                // A draft evaluated against the song it belongs to. Without the
                // song's tempo the parser rejects every `@bar`/`beat` construct,
                // so this is the only way to evaluate an unsaved edit of a
                // measure-timed show.
                let song = self.song(name)?;
                let tempo = song_lighting_tempo(&song);
                let shows = crate::lighting::parser::parse_light_file_within(
                    &self.player.layers(),
                    source,
                    Some(&song.lighting_draft_path()),
                    Some(&self.include_root(&song).await),
                    tempo.as_ref(),
                )
                .map_err(|e| McpError::invalid_params(e.to_string(), None))?;
                let shows: Vec<_> = shows.into_values().collect();
                Ok((shows, tempo))
            }
            (None, None) => Err(McpError::invalid_params(
                "pass either `song` (a loaded song's registered shows) or \
                 `source` (raw `.light` DSL)",
                None,
            )),
            (Some(name), None) => {
                let song = self.song(name)?;
                let shows = crate::lighting::evaluate::registered_shows(&song);
                if shows.is_empty() {
                    return Err(McpError::invalid_params(
                        format!(
                            "song `{name}` has no DSL light shows loaded — check its \
                             `lighting:` block actually references a `.light` file"
                        ),
                        None,
                    ));
                }
                Ok((shows, song_lighting_tempo(&song)))
            }
            (None, Some(source)) => {
                let shows = crate::lighting::parser::parse_light_shows_in(
                    &self.player.layers(),
                    source,
                    None,
                )
                .map_err(|e| {
                    McpError::invalid_params(
                        format!(
                            "{e}\n\nIf this show uses `@bar`/`beat` timing, pass `song` \
                             alongside `source` so the song's tempo map can resolve them."
                        ),
                        None,
                    )
                })?;
                let shows: Vec<_> = shows.into_values().collect();
                Ok((shows, None))
            }
        }
    }

    #[tool(description = "Evaluate a light show offline and report what the \
        fixtures would be doing at each requested time. No audio, no DMX output, \
        and no real-time waiting — this is a pure function of the show, the \
        current venue, and the tempo map, so it neither needs nor disturbs \
        playback. Pass either `song` (evaluates that song's registered shows) or \
        `source` (evaluates DSL directly). Returns per-fixture DMX channel values \
        (0-255, including virtual-dimmer RGB scaling) plus the effects running at \
        each instant, with the fixtures each one resolved to.")]
    async fn evaluate_show(
        &self,
        Parameters(args): Parameters<EvaluateShowArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (shows, fallback_tempo) = self.resolve_shows_to_evaluate(&args).await?;

        let times = args
            .times
            .iter()
            .map(|t| parse_duration(t))
            .collect::<Result<Vec<_>, _>>()?;

        let lighting_system = self
            .player
            .dmx_engine()
            .and_then(|dmx| dmx.broadcast_handles().lighting_system);

        let include_fixtures = args.include_fixtures;
        // The lighting system and effect engine are `parking_lot` mutexes shared
        // with the effects loop thread, and evaluation is pure CPU besides — both
        // belong off the async worker.
        let evaluated = tokio::task::spawn_blocking(move || {
            crate::lighting::evaluate::evaluate_with_system(
                shows,
                fallback_tempo.as_ref(),
                &times,
                lighting_system.as_deref(),
                crate::lighting::evaluate::SoftwareStrobes::AsSent,
            )
        })
        .await
        .map_err(|e| McpError::internal_error(format!("evaluation failed: {e}"), None))?
        .map_err(|e| McpError::invalid_params(e.to_string(), None))?;

        let layers = self.player.layers();
        let results: Vec<Value> = evaluated
            .evaluations
            .iter()
            .map(|evaluation| evaluation_json(evaluation, include_fixtures, &layers))
            .collect();

        // A venue that does not register is said, not shown as an empty rig.
        let mut body = json!({ "evaluations": results });
        if let Some(error) = evaluated.venue_error {
            body["venue_error"] = json!(error);
        }
        Ok(ok_json(body))
    }

    #[tool(description = "Analyse a light show's coverage: where the rig goes \
        dark, how long each group and layer is actually doing something, and \
        which targeted groups resolve to no fixtures in the current venue. \
        Durations resolve through the tempo map, so `1measure` is correctly \
        1.5s inside a 2/4 bar, and layer commands are honoured, so a `clear` \
        that truncates a long effect shows up as the gap it creates. Darkness \
        means no effect is running rather than every channel at zero, so a \
        strobe's off-phase is not reported as a gap. Pass either `song` or \
        `source`.")]
    async fn analyze_show(
        &self,
        Parameters(args): Parameters<AnalyzeShowArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (shows, fallback_tempo) = self
            .resolve_shows_to_evaluate(&EvaluateShowArgs {
                song: args.song.clone(),
                source: args.source.clone(),
                times: Vec::new(),
                include_fixtures: false,
            })
            .await?;

        // Warnings come from the shared linter rather than a second
        // implementation here, so `analyze_show` and `validate_lighting` cannot
        // disagree about the same show.
        let warnings = self.lint_warnings(&shows, args.song.as_deref()).await?;

        let analysis = tokio::task::spawn_blocking(move || {
            crate::lighting::analyze::analyze_show(shows, fallback_tempo.as_ref())
        })
        .await
        .map_err(|e| McpError::internal_error(format!("analysis failed: {e}"), None))?;

        let layers = self.player.layers();
        let dark_windows: Vec<Value> = analysis
            .dark_windows
            .iter()
            .map(|w| {
                json!({
                    "from": w.from.as_secs_f64(),
                    "to": w.to.as_secs_f64(),
                    "seconds": w.seconds(),
                    "position": w.position,
                })
            })
            .collect();

        Ok(ok_json(json!({
            "cue_count": analysis.cue_count,
            "span_seconds": analysis.span.as_secs_f64(),
            "dark_seconds": analysis.dark_seconds(),
            "dark_windows": dark_windows,
            "per_group_seconds": analysis.per_group_seconds,
            "per_layer_seconds": analysis
                .per_layer_seconds
                .iter()
                .map(|(layer, secs)| (layers.display_name(*layer), *secs))
                .collect::<std::collections::BTreeMap<_, _>>(),
            "warnings": warnings,
        })))
    }

    #[tool(description = "Report what changed between two versions of a light \
        show. Compares resolved effects — real times and durations, after the \
        tempo map has been applied — rather than text, because two cues can be \
        character-for-character identical and land in different places if the \
        tempo block changed, and a one-line duration edit can move a section \
        boundary and open a blackout. Effects are matched on the groups they \
        target and their kind, so a cue nudged by a beat reads as a changed \
        time rather than as an unrelated removal and addition, and compares \
        their parameters and blend mode, so a colour or level edit is a \
        reported change rather than silence. Layer commands are diffed too. \
        Also reports \
        `dark_windows_added` and `dark_windows_removed`, since a revision is \
        usually about what the rig does. Each side takes either a song or DSL \
        source.")]
    async fn diff_shows(
        &self,
        Parameters(args): Parameters<DiffShowsArgs>,
    ) -> Result<CallToolResult, McpError> {
        let (before, before_tempo) = self
            .resolve_shows_to_evaluate(&EvaluateShowArgs {
                song: args.a_song.clone(),
                source: args.a_source.clone(),
                times: Vec::new(),
                include_fixtures: false,
            })
            .await?;
        let (after, after_tempo) = self
            .resolve_shows_to_evaluate(&EvaluateShowArgs {
                song: args.b_song.clone(),
                source: args.b_source.clone(),
                times: Vec::new(),
                include_fixtures: false,
            })
            .await?;

        let layers = self.player.layers();
        let diff_layers = layers.clone();
        let diff = tokio::task::spawn_blocking(move || {
            crate::lighting::diff::diff_shows(
                &diff_layers,
                before,
                after,
                before_tempo.as_ref(),
                after_tempo.as_ref(),
            )
        })
        .await
        .map_err(|e| McpError::internal_error(format!("diff failed: {e}"), None))?;

        let entry = |e: &crate::lighting::diff::DiffEntry| {
            json!({
                "time": e.time.as_secs_f64(),
                "position": e.position,
                "groups": e.groups,
                "type": e.effect_type,
                "layer": layers.display_name(e.layer),
                "duration": e.duration.as_secs_f64(),
                "blend_mode": e.blend_mode.keyword(),
                "parameters": e.parameters,
            })
        };
        let window = |w: &crate::lighting::analyze::DarkWindow| {
            json!({
                "from": w.from.as_secs_f64(),
                "to": w.to.as_secs_f64(),
                "seconds": w.seconds(),
                "position": w.position,
            })
        };

        let command = |c: &crate::lighting::diff::LayerCommandEntry| {
            json!({
                "time": c.time.as_secs_f64(),
                "position": c.position,
                "command": c.command,
                "layer": c.layer,
                "intensity": c.intensity,
                "speed": c.speed,
            })
        };

        Ok(ok_json(json!({
            "identical": diff.is_empty(),
            "added": diff.added.iter().map(entry).collect::<Vec<_>>(),
            "removed": diff.removed.iter().map(entry).collect::<Vec<_>>(),
            "changed": diff
                .changed
                .iter()
                .map(|c| json!({
                    "before": entry(&c.before),
                    "after": entry(&c.after),
                    "fields": c
                        .fields
                        .iter()
                        .map(|f| json!({"field": f.field, "from": f.from, "to": f.to}))
                        .collect::<Vec<_>>(),
                }))
                .collect::<Vec<_>>(),
            "layer_commands_added": diff
                .layer_commands_added
                .iter()
                .map(command)
                .collect::<Vec<_>>(),
            "layer_commands_removed": diff
                .layer_commands_removed
                .iter()
                .map(command)
                .collect::<Vec<_>>(),
            "dark_windows_added": diff.dark_windows_added.iter().map(window).collect::<Vec<_>>(),
            "dark_windows_removed": diff
                .dark_windows_removed
                .iter()
                .map(window)
                .collect::<Vec<_>>(),
        })))
    }

    #[tool(description = "List the venues known to the running DMX engine. Each \
        venue lists its fixture count, how many fixtures carry a stage \
        position, and its named focus points.")]
    async fn list_venues(&self) -> Result<CallToolResult, McpError> {
        let dmx = match self.player.dmx_engine() {
            Some(d) => d,
            None => return Ok(ok_json(json!({ "venues": [] }))),
        };
        let system = match dmx.broadcast_handles().lighting_system {
            Some(s) => s,
            None => return Ok(ok_json(json!({ "venues": [] }))),
        };
        let guard = system.lock();
        let venues: Vec<Value> = guard
            .venues_iter()
            .map(|(name, venue)| {
                json!({
                    "name": name,
                    "fixtures": venue.fixtures().len(),
                    "positioned": venue
                        .fixtures()
                        .values()
                        .filter(|f| f.position().is_some())
                        .count(),
                    "focus_points": venue.focus_points(),
                    "imported_from": venue.source().map(|s| s.mvr.clone()),
                })
            })
            .collect();
        Ok(ok_json(json!({
            "current_venue": guard.current_venue(),
            "venues": venues,
        })))
    }

    #[tool(description = "Suggest which venue fixtures should carry which tags \
        so a group the songs' shows use finds fixtures. Returns the group's \
        needs (`all_of`, `any_of`, `prefer` tags), what the shows ask of it \
        (`wants`: move, color, strobe, cells), and — when the group finds no \
        fixtures — a `suggestion` (the fixtures, the tags to add to them, and \
        a structured `reason`: count, fixture type, where they hang, what they \
        can do) plus `others`, the alternative clusters. With no fitting \
        fixtures the group reports `unmet`: the wants nothing in the venue \
        meets. Read-only: nothing is tagged until the venue is written. The \
        web UI's Fit shows page offers exactly this suggestion.")]
    async fn suggest_group_tags(
        &self,
        Parameters(args): Parameters<SuggestGroupTagsArgs>,
    ) -> Result<CallToolResult, McpError> {
        let player = self.player.clone();
        let report = tokio::task::spawn_blocking(move || crate::lighting::fit::of_player(&player))
            .await
            .map_err(|e| McpError::internal_error(format!("fit task failed: {e}"), None))?;
        if report.venue.is_none() {
            return Err(McpError::invalid_params(
                "no current venue is loaded, so there are no fixtures to tag",
                None,
            ));
        }
        let group = report
            .groups
            .iter()
            .find(|g| g.name == args.group)
            .map(|g| json!(g))
            .ok_or_else(|| {
                let known: Vec<&str> = report.groups.iter().map(|g| g.name.as_str()).collect();
                McpError::invalid_params(
                    format!(
                        "no song's show targets a group named '{}'; groups the shows use: {known:?}",
                        args.group
                    ),
                    None,
                )
            })?;
        Ok(ok_json(group))
    }

    #[tool(description = "List every group name valid as a cue target. Groups \
        are tag/constraint-based and declared under `dmx.lighting.groups` in the \
        player config; each is returned with its constraints and, when a venue \
        is loaded, the fixtures it currently resolves to.")]
    async fn list_groups(&self) -> Result<CallToolResult, McpError> {
        let dmx = match self.player.dmx_engine() {
            Some(d) => d,
            None => return Ok(ok_json(json!({ "groups": [] }))),
        };
        let system = match dmx.broadcast_handles().lighting_system {
            Some(s) => s,
            None => return Ok(ok_json(json!({ "groups": [] }))),
        };

        // First pass: snapshot the group definitions while holding the guard
        // immutably. `resolve_logical_group_graceful` takes `&mut self`, so we
        // drop and re-acquire for the resolution pass to avoid borrow-checker
        // contortions.
        let snapshot: GroupSnapshot = {
            let guard = system.lock();
            let venue = guard.current_venue().map(str::to_owned);
            let logical_defs = guard
                .logical_groups_iter()
                .map(|(name, group)| {
                    let constraints = group
                        .constraints()
                        .iter()
                        .map(|c| format!("{c:?}"))
                        .collect();
                    (name.clone(), constraints)
                })
                .collect();
            GroupSnapshot {
                venue,
                logical_defs,
            }
        };

        // Second pass: resolve each logical group against the current venue
        // so callers see what fixtures the group would actually target right
        // now. Resolution mutates the cache, hence the mutable lock.
        let mut groups = Vec::new();
        {
            let mut guard = system.lock();
            for (name, constraints) in snapshot.logical_defs {
                let fixtures = guard.resolve_logical_group_graceful(&name);
                groups.push(json!({
                    "name": name,
                    "constraints": constraints,
                    "fixtures": fixtures,
                }));
            }
        }

        Ok(ok_json(json!({
            "venue": snapshot.venue,
            "groups": groups,
        })))
    }

    #[tool(
        description = "List the fixture types known to the lighting engine. Each says \
        its strobe_curve (period, linear or declared; null when automatic) and the curve in \
        use: a GDTF fixture follows its file (declared) unless its record says otherwise, a \
        hand-written type uses period."
    )]
    async fn list_fixture_types(&self) -> Result<CallToolResult, McpError> {
        let dmx = match self.player.dmx_engine() {
            Some(d) => d,
            None => return Ok(ok_json(json!({ "fixture_types": [] }))),
        };
        let system = match dmx.broadcast_handles().lighting_system {
            Some(s) => s,
            None => return Ok(ok_json(json!({ "fixture_types": [] }))),
        };
        // A native type has its own channels. A GDTF type is the whole
        // archive: its channels are a mode's, and each venue fixture states
        // its mode — so it is listed with the archive and its modes.
        type GdtfEntry = (String, String, Option<crate::lighting::types::StrobeCurve>);
        let (natives, gdtf): (Vec<Value>, Vec<GdtfEntry>) = {
            let guard = system.lock();
            (
                guard
                    .fixture_types_iter()
                    .map(|(name, ft)| {
                        json!({
                            "name": name,
                            "channels": ft.channels(),
                            "gdtf": false,
                            "strobe_curve": ft.strobe_curve(),
                            "strobe_curve_in_use": ft.effective_strobe_curve(),
                        })
                    })
                    .collect(),
                guard
                    .gdtf_types_iter()
                    .filter_map(|(name, ft)| {
                        ft.source()
                            .map(|s| (name.clone(), s.path.clone(), ft.strobe_curve()))
                    })
                    .collect(),
            )
        };
        let project = self
            .config_store()
            .map(|store| crate::util::project_dir_of(store.path()))
            .ok();
        let gdtf = tokio::task::spawn_blocking(move || {
            gdtf.into_iter()
                .map(|(name, archive, curve)| {
                    let modes: Vec<String> = project
                        .as_ref()
                        .and_then(|project| crate::util::read_file(&project.join(&archive)).ok())
                        .and_then(|bytes| crate::lighting::gdtf::parse_archive(&bytes).ok())
                        .map(|d| d.modes.into_iter().map(|m| m.name).collect())
                        .unwrap_or_default();
                    json!({
                        "name": name,
                        "gdtf": true,
                        "archive": archive,
                        "modes": modes,
                        "strobe_curve": curve,
                        "strobe_curve_in_use": curve
                            .unwrap_or(crate::lighting::types::StrobeCurve::automatic(true)),
                    })
                })
                .collect::<Vec<Value>>()
        })
        .await
        .map_err(|e| McpError::internal_error(format!("listing task failed: {e}"), None))?;
        let mut types: Vec<Value> = natives.into_iter().chain(gdtf).collect();
        types.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        Ok(ok_json(json!({ "fixture_types": types })))
    }

    /// Resolves a caller-supplied project-relative path, refusing anything
    /// that escapes the project directory.
    fn resolve_in_project(&self, relative: &str) -> Result<std::path::PathBuf, McpError> {
        let project = self.project_dir()?;
        let candidate = project.join(relative);
        let canonical = candidate.canonicalize().map_err(|e| {
            McpError::invalid_params(format!("cannot resolve {relative}: {e}"), None)
        })?;
        let canonical_project = self.project_root()?;
        if !canonical.starts_with(&canonical_project) {
            return Err(McpError::invalid_params(
                format!("{relative} escapes the project directory"),
                None,
            ));
        }
        Ok(canonical)
    }

    #[tool(description = "List the DMX modes of a GDTF fixture archive, with \
        channel counts and DMX footprints. Each venue fixture of a GDTF type \
        states one of these on its line (`mode \"...\"`); pick against the \
        venue's patch sheet.")]
    async fn list_gdtf_modes(
        &self,
        Parameters(args): Parameters<ListGdtfModesArgs>,
    ) -> Result<CallToolResult, McpError> {
        let path = self.resolve_in_project(&args.path)?;
        let bytes = tokio::task::spawn_blocking(move || crate::util::read_file(&path))
            .await
            .map_err(|e| McpError::internal_error(format!("join error: {e}"), None))?
            .map_err(|e| {
                McpError::invalid_params(format!("cannot read {}: {e}", args.path), None)
            })?;
        let description = crate::lighting::gdtf::parse_archive(&bytes)
            .map_err(|e| McpError::invalid_params(format!("not a parseable GDTF: {e}"), None))?;
        let modes: Vec<Value> = crate::lighting::gdtf::mode_summaries(&description)
            .into_iter()
            .map(|summary| {
                json!({
                    "name": summary.name,
                    "channel_count": summary.channel_count,
                    "footprint": summary.footprint,
                })
            })
            .collect();
        Ok(ok_json(json!({
            "fixture": description.name,
            "manufacturer": description.manufacturer,
            "modes": modes,
        })))
    }

    #[tool(description = "Import a GDTF fixture archive: copies it into \
        lighting/library/, where it is a fixture type that a venue fixture can \
        use in any of its modes (`mode \"...\"` on every fixture line of it). \
        An archive already imported is reported (already_imported) and left \
        alone; a name another fixture has gets the archive's file stem added \
        (renamed_from). `name` writes a record giving the type that name. \
        Returns the type name, the mode count and the modes it cannot drive \
        and why. The archive must already be inside the project directory \
        (download it there first).")]
    async fn import_gdtf(
        &self,
        Parameters(args): Parameters<ImportGdtfArgs>,
    ) -> Result<CallToolResult, McpError> {
        let path = self.resolve_in_project(&args.path)?;
        let project = self.project_dir()?;
        let (types_dir, _) = self.project_lighting_dirs().await?;
        // A pinned name writes a fixture type record: taken in turn with the
        // web UI's fixture type and venue saves, as write_fixture_type is.
        let _writing = crate::webui::api::lighting_api::VENUE_WRITES.lock().await;
        let report = tokio::task::spawn_blocking(move || {
            mtrack_core::edit::exchange::import_gdtf_file(
                &project,
                &path,
                args.name.as_deref(),
                &types_dir,
            )
            .map(|done| done.report)
            .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| McpError::internal_error(format!("import task failed: {e}"), None))?
        .map_err(|e| McpError::invalid_params(e, None))?;
        Ok(ok_json(serde_json::to_value(&report).map_err(|e| {
            McpError::internal_error(format!("report serialization failed: {e}"), None)
        })?))
    }

    async fn mvr_options(
        &self,
        args: &ImportMvrArgs,
    ) -> Result<crate::lighting::import::MvrImportOptions, McpError> {
        let (fixture_types_dir, venues_dir) = self.project_lighting_dirs().await?;
        Ok(crate::lighting::import::MvrImportOptions {
            name: args.name.clone(),
            origin_mm: args.origin_mm,
            fixture_types_dir,
            venues_dir,
            ..crate::lighting::import::MvrImportOptions::default()
        })
    }

    /// The project's fixture types and venues directories, relative to the
    /// project, as the engine reads them: the host-matched profile's
    /// configured ones, else the defaults.
    async fn project_lighting_dirs(&self) -> Result<(String, String), McpError> {
        let config_path = self.config_store()?.path().to_path_buf();
        let dirs = tokio::task::spawn_blocking(move || {
            crate::config::Player::lighting_dirs_at(&config_path)
        })
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e}"), None))?
        .map_err(|e| McpError::internal_error(format!("the config does not load: {e}"), None))?;
        Ok((dirs.fixture_types, dirs.venues))
    }

    #[tool(description = "Resolve an MVR venue archive against the project and \
        report what importing it would do, writing nothing: the venue file it \
        would seed or merge into, every referenced fixture type (and whether \
        the library already has its archive), each patched fixture with its \
        mode and stage position, TODOs for fixtures whose GDTF or mode cannot be resolved, \
        and — on a re-import — what changed. Pick `origin_mm` from the report's \
        positions so downstage-center lands at (0, 0, 0), then call import_mvr.")]
    async fn inspect_mvr(
        &self,
        Parameters(args): Parameters<ImportMvrArgs>,
    ) -> Result<CallToolResult, McpError> {
        let path = self.resolve_in_project(&args.path)?;
        let project = self.project_dir()?;
        let options = self.mvr_options(&args).await?;
        let plan = tokio::task::spawn_blocking(move || {
            crate::lighting::import::inspect_mvr(&path, &options, &project)
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| McpError::internal_error(format!("inspect task failed: {e}"), None))?
        .map_err(|e| McpError::invalid_params(e, None))?;
        Ok(ok_json(serde_json::to_value(&plan).map_err(|e| {
            McpError::internal_error(format!("plan serialization failed: {e}"), None)
        })?))
    }

    #[tool(description = "Import an MVR venue archive: copies the MVR and its \
        embedded GDTFs into lighting/library/ (each GDTF is a fixture type; \
        an archive already there is reused), and seeds a .venue file whose \
        every fixture line states its mode, with positions, rotations and \
        focus points in stage coordinates. A venue \
        seeded earlier from the same MVR is merged instead — rig facts from \
        the new file, tags and focus names kept. Tags are empty on a fresh \
        seed: the venue file is the user's to tag afterwards. All validation \
        runs before any write. The archive must already be inside the project \
        directory.")]
    async fn import_mvr(
        &self,
        Parameters(args): Parameters<ImportMvrArgs>,
    ) -> Result<CallToolResult, McpError> {
        let path = self.resolve_in_project(&args.path)?;
        let project = self.project_dir()?;
        let options = self.mvr_options(&args).await?;
        // A re-import merges into the venue file it reads, so it holds the
        // lock from that read to its write, as patch_venue does.
        let _writing = crate::webui::api::lighting_api::VENUE_WRITES.lock().await;
        let report = tokio::task::spawn_blocking(move || {
            mtrack_core::edit::exchange::import_mvr_file(&project, &path, &options)
                .map(|done| done.report)
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| McpError::internal_error(format!("import task failed: {e}"), None))?
        .map_err(|e| McpError::invalid_params(e, None))?;
        Ok(ok_json(serde_json::to_value(&report).map_err(|e| {
            McpError::internal_error(format!("report serialization failed: {e}"), None)
        })?))
    }

    #[tool(description = "Export a venue as an .mvr archive inside the project: \
        the patch with positions, rotations and focus points in MVR \
        coordinates (the venue's recorded origin restored), every fixture \
        type's GDTF embedded from the library, and a generated GDTF (its \
        channels and cells, no physical model) for native fixture types. A venue seeded \
        from an MVR round-trips: re-importing the export merges with no \
        changes. Returns the output path and what was embedded or generated.")]
    async fn export_mvr(
        &self,
        Parameters(args): Parameters<ExportMvrArgs>,
    ) -> Result<CallToolResult, McpError> {
        let project = self.project_dir()?;
        let (fixture_types_dir, venues_dir) = self.project_lighting_dirs().await?;
        let options = crate::lighting::export::MvrExportOptions {
            output: args.output.clone(),
            layers_from_tags: args.layers_from_tags.unwrap_or(false),
            fixture_types_dir,
            venues_dir,
            ..crate::lighting::export::MvrExportOptions::for_venue(&args.venue)
        };
        let report = tokio::task::spawn_blocking(move || {
            mtrack_core::edit::exchange::export_mvr(&project, &options, true)
                .map(|done| done.report)
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| McpError::internal_error(format!("export task failed: {e}"), None))?
        .map_err(|e| McpError::invalid_params(e, None))?;
        Ok(ok_json(serde_json::to_value(&report).map_err(|e| {
            McpError::internal_error(format!("report serialization failed: {e}"), None)
        })?))
    }

    #[tool(description = "Read a lighting `.light` file referenced by a song. \
        The file lookup matches the basename against the song's loaded \
        lighting shows, so files at the song root or any subdirectory the \
        `lighting:` block points at are all resolvable.")]
    async fn read_song_lighting(
        &self,
        Parameters(args): Parameters<SongLightingArgs>,
    ) -> Result<CallToolResult, McpError> {
        let song = self.song(&args.song)?;
        validate_lighting_filename(&args.file)?;
        let path = existing_song_lighting_path(&song, &args.song, &args.file)?;
        let body = read_song_show(&path, &args.file).await?;
        Ok(ok_json(json!({
            "path": path.display().to_string(),
            "source": body,
        })))
    }

    #[tool(description = "List the venues in the configured venues directory \
        (the host's profile's), as the lighting system reads them: every \
        `.light` and `.venue` file at any depth (`files`, relative to `dir`), \
        and each venue with its file and whether it can be written by name \
        (`venues`: `{name, file, editable, reason}`; `name` is null for a \
        file that does not parse). A venue whose file is not its alone (it \
        shares the file, the file holds other items, or the name is declared \
        twice) is read-only: `reason` says why, and the file is edited by \
        hand.")]
    async fn list_venue_files(&self) -> Result<CallToolResult, McpError> {
        let dir = self.resolve_lighting_dir(Kind::Venue).await?;
        let listed = dir.clone();
        let (files, venues) = tokio::task::spawn_blocking(move || {
            let record = crate::lighting::project_files::venues(&listed).record;
            listing_of(Kind::Venue, &listed, &record)
        })
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e}"), None))?;
        Ok(ok_json(json!({
            "dir": dir.display().to_string(),
            "files": files,
            "venues": venues,
        })))
    }

    #[tool(description = "Read any file in the configured venues directory \
        by its path relative to it, as list_venue_files gives it.")]
    async fn read_venue(
        &self,
        Parameters(args): Parameters<LightingFileArgs>,
    ) -> Result<CallToolResult, McpError> {
        let path = self.resolve_lighting_file(Kind::Venue, &args.file).await?;
        let body = read_text(&path).await?;
        Ok(ok_json(json!({
            "path": path.display().to_string(),
            "source": body,
        })))
    }

    #[tool(
        description = "Write a venue by name, by the web UI's rules: `source` \
        is the venue's whole file and declares this one venue and nothing \
        else. A new venue is written to `<venues dir>/<stem>.venue` and is \
        refused when the name or that file is taken; an existing one is \
        rewritten where it lives, only when its file is its alone (otherwise \
        it is read-only, refused with the file and why). `from` renames: a \
        file at the old name's own place moves to the new name's, any other \
        keeps its file name. A `.light` venue whose text needs the newer \
        format (positions, rotations, a `beam_angle`, a mode, focus points or \
        MVR provenance) moves to `<its stem>.venue`."
    )]
    async fn write_venue(
        &self,
        Parameters(args): Parameters<WriteVenueArgs>,
    ) -> Result<CallToolResult, McpError> {
        let dir = self.resolve_lighting_dir(Kind::Venue).await?;
        let project = self.project_root()?;
        let config = self.config_store()?.path().to_path_buf();
        let saved = crate::webui::api::lighting_api::save_venue(
            &self.player,
            lighting_writes::VenueSave {
                project,
                dir,
                name: args.name,
                from: args.from,
                expected: None,
                needs_new_format: None,
                body: lighting_writes::Body::Text(args.source),
                config: Some(config),
            },
        )
        .await
        .map_err(answer_err)?;
        let (reloaded, venue_error) = self.reload_venue_if_current().await;
        let mut body = json!({
            "path": saved.file.display().to_string(),
            "bytes": saved.text.len(),
            "reloaded": reloaded,
        });
        if let Some(error) = venue_error {
            body["venue_error"] = error;
        }
        Ok(ok_json(body))
    }

    /// After a venue file changed: re-read the venues and re-register the
    /// current one with the running engine, pushing fresh stage metadata to
    /// web clients. Best effort — the file is the durable truth. The second
    /// value says when the current venue does not register after it, so the
    /// write can report that the rig is now dark, and why.
    async fn reload_venue_if_current(&self) -> (bool, Option<Value>) {
        let Some(dmx) = self.player.dmx_engine() else {
            return (false, None);
        };
        let player = self.player.clone();
        let reloaded = match tokio::task::spawn_blocking(move || player.reload_current_venue())
            .await
        {
            Ok(Ok(())) => true,
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "venue written, but the running engine could not reload it");
                false
            }
            Err(_) => false,
        };
        let venue_error = dmx
            .venue_registration()
            .filter(|r| !r.ok && r.venue.is_some())
            .map(|r| {
                json!({
                    "venue": r.venue,
                    "fixture": r.fixture,
                    "reason": r.error,
                })
            });
        (reloaded, venue_error)
    }

    #[tool(description = "Delete a venue by name, by the web UI's rules: its \
        file is removed only when it is the venue's alone; a read-only venue \
        is refused with the file and why.")]
    async fn delete_venue(
        &self,
        Parameters(args): Parameters<LightingNameArgs>,
    ) -> Result<CallToolResult, McpError> {
        let dir = self.resolve_lighting_dir(Kind::Venue).await?;
        let deleted = save_by_name(move || lighting_writes::delete_venue(&dir, &args.name)).await?;
        Ok(ok_json(json!({"deleted": deleted.display().to_string()})))
    }

    #[tool(description = "Delete a fixture type by name, by the web UI's \
        rules: its file is removed only when it is the type's alone (a \
        read-only type is refused with the file and why), with its GDTF \
        archive when no other type uses it; a GDTF in the library with no \
        record is its archive, deleted.")]
    async fn delete_fixture_type(
        &self,
        Parameters(args): Parameters<LightingNameArgs>,
    ) -> Result<CallToolResult, McpError> {
        let dir = self.resolve_lighting_dir(Kind::FixtureType).await?;
        let root = self.project_root()?;
        let deleted =
            save_by_name(move || lighting_writes::delete_fixture_type(&root, &dir, &args.name))
                .await?;
        Ok(ok_json(json!({
            "deleted": deleted.file.map(|f| f.display().to_string()),
            "archive_removed": deleted.archive_removed,
            "archive_kept": deleted.archive_kept,
        })))
    }

    #[tool(description = "Delete a lighting `.light` file belonging to a song, \
        and remove the `lighting:` entry that references it. Deleting the file \
        alone would leave a dangling reference that fails the song's next load, \
        so both go together — the inverse of what `write_song_lighting` does \
        when it registers a new show. The player's song registry is reloaded \
        afterwards.")]
    async fn delete_song_lighting(
        &self,
        Parameters(args): Parameters<SongLightingArgs>,
    ) -> Result<CallToolResult, McpError> {
        validate_lighting_filename(&args.file)?;
        // Held from looking the song up: a web song save or delete reloads
        // the songs under it, and the file and reference found before it
        // could be ones the song no longer has.
        let _writing = crate::webui::api::songs_api::SONG_WRITES.lock().await;
        let song = self.song(&args.song)?;
        let path = existing_song_lighting_path(&song, &args.song, &args.file)?;

        let config_path = song.config_path_or_default();
        let reference = shown_in(song.base_path(), &path);

        // The web UI's rule for deleting a light show, checked before the
        // song's config is touched.
        let store = self.config_store()?;
        let songs_root = self.songs_root_verified().await?;
        let shown = shown_in(songs_root.as_path(), &path);
        // The file to remove: a link itself, not what it leads to.
        let removed = answered(
            lighting_api::check_light_show_delete(store.path(), &songs_root, &path, &shown).await,
        )?;

        let original = read_text(&config_path).await?;
        let referenced = references_lighting_file(&original, &reference);
        let unregistered = match unregister_lighting_file(&original, &reference) {
            Some(updated) => {
                // Saved as the song editor saves it: never a song.yaml that
                // would not load back.
                song_web(
                    songs_api::save_song(&self.player, songs_root.as_path(), &args.song, updated)
                        .await,
                )?;
                true
            }
            None if referenced => {
                // The song points at this file but the entry could not be
                // edited — an unusual YAML shape such as a flow sequence.
                // Deleting anyway would leave exactly the dangling reference
                // this tool exists to prevent, and the song would stop loading.
                return Err(McpError::invalid_params(
                    format!(
                        "song `{}` references `{reference}` but its `lighting:` block \
                         could not be edited automatically. Remove the entry from {} \
                         by hand, then delete the file.",
                        args.song,
                        config_path.display()
                    ),
                    None,
                ));
            }
            None => false,
        };

        // The file goes last. If removal fails, the only thing that happened is
        // the config edit, and the song still loads.
        answered(lighting_api::remove_light_show(songs_root.as_path(), &removed).await)?;
        self.reload_player_songs().await?;

        Ok(ok_json(json!({
            "deleted": removed.display().to_string(),
            "unregistered": unregistered,
            "reference": reference,
        })))
    }

    #[tool(description = "List the fixture types in the configured fixture \
        types directory (the host's profile's), as the lighting system reads \
        them: every `.light` and `.fixture` file at any depth (`files`, \
        relative to `dir`), each type with its file and whether it can be \
        written by name (`fixture_types`: `{name, file, editable, reason}`; \
        `name` is null for a file that does not parse), and the library's \
        GDTF types with no record (`library`: `{name, archive}`).")]
    async fn list_fixture_type_files(&self) -> Result<CallToolResult, McpError> {
        let dir = self.resolve_lighting_dir(Kind::FixtureType).await?;
        let root = self.project_root()?;
        let listed = dir.clone();
        let (files, types, library) = tokio::task::spawn_blocking(move || {
            let project = crate::lighting::project_files::fixture_types(&root, Some(&listed));
            let (files, types) = listing_of(Kind::FixtureType, &listed, &project.files.record);
            let library: Vec<Value> = project
                .library
                .types
                .iter()
                .map(|t| json!({"name": t.name, "archive": t.archive}))
                .collect();
            (files, types, library)
        })
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e}"), None))?;
        Ok(ok_json(json!({
            "dir": dir.display().to_string(),
            "files": files,
            "fixture_types": types,
            "library": library,
        })))
    }

    #[tool(description = "Read any file in the configured fixture types \
        directory by its path relative to it, as list_fixture_type_files \
        gives it.")]
    async fn read_fixture_type(
        &self,
        Parameters(args): Parameters<LightingFileArgs>,
    ) -> Result<CallToolResult, McpError> {
        let path = self
            .resolve_lighting_file(Kind::FixtureType, &args.file)
            .await?;
        let body = read_text(&path).await?;
        Ok(ok_json(json!({
            "path": path.display().to_string(),
            "source": body,
        })))
    }

    #[tool(description = "Write a fixture type by name, by the web UI's \
        rules: `source` is the type's whole file and declares this one type \
        and nothing else. A new type is written to `<fixture types \
        dir>/<stem>.fixture` and is refused when the name, that file or an \
        unrecorded library GDTF's name is taken; an existing one is \
        rewritten where it lives, only when its file is its alone (otherwise \
        it is read-only, refused with the file and why). `from` renames, \
        retyping every venue line naming the old name (refused, nothing \
        written, when a venue file cannot be). A `.light` type whose text \
        needs a `.fixture` (rich channels, a GDTF reference, or `ext: \
        fixture`) moves to `<its stem>.fixture`.")]
    async fn write_fixture_type(
        &self,
        Parameters(args): Parameters<WriteFixtureTypeArgs>,
    ) -> Result<CallToolResult, McpError> {
        let ext = crate::webui::api::lighting_api::fixture_type_extension(args.ext.as_deref())
            .map_err(answer_err)?;
        let renaming = args.from.is_some();
        let type_name = args.name.clone();
        let save = self
            .type_save(
                args.name,
                args.from,
                ext,
                lighting_writes::Body::Text(args.source),
            )
            .await?;
        let saved = save_by_name(move || lighting_writes::save_fixture_type(save)).await?;
        let mut body = json!({
            "path": saved.file.display().to_string(),
            "bytes": saved.text.len(),
            "rename": saved.rename,
        });
        if renaming {
            let venues_dir = self.resolve_lighting_dir(Kind::Venue).await?;
            let config_path = self.config_store()?.path().to_path_buf();
            let error = crate::webui::api::fixture_settings::reload_types_and_venues(
                &self.player,
                &config_path,
                &type_name,
                &venues_dir,
            )
            .await;
            if let Some(error) = error {
                body["venue_error"] = json!(error);
            }
        }
        Ok(ok_json(body))
    }

    /// A fixture type save in the host's directories.
    async fn type_save(
        &self,
        name: String,
        from: Option<String>,
        ext: Option<&'static str>,
        body: lighting_writes::Body,
    ) -> Result<lighting_writes::TypeSave, McpError> {
        Ok(lighting_writes::TypeSave {
            root: self.project_root()?,
            dir: self.resolve_lighting_dir(Kind::FixtureType).await?,
            venues_dir: self.resolve_lighting_dir(Kind::Venue).await?,
            name,
            from,
            ext,
            from_form: false,
            body,
        })
    }

    #[tool(description = "Validate and write a lighting `.light` file for a \
        song. If the song's `lighting:` block already references this \
        basename, the existing path is reused (so root-level layouts and \
        non-standard subdirectories are preserved). Otherwise the file is \
        created under `<song>/lighting/`. The DSL is parsed first, against the \
        song's own tempo, so a `@bar/beat` show is accepted; on failure the \
        file is not written. \
        \
        The song's `lighting:` block is updated to reference the file if it \
        does not already — without that the show is written to disk and never \
        loads. The response reports `registered` and the `reference` as \
        spelled in `song.yaml`. The player's song registry is reloaded \
        afterwards so the show takes effect immediately.")]
    async fn write_song_lighting(
        &self,
        Parameters(args): Parameters<WriteSongLightingArgs>,
    ) -> Result<CallToolResult, McpError> {
        validate_lighting_filename(&args.file)?;
        // As patch_song: the registration below edits song.yaml. Held from
        // looking the song up, so the tempo the show is checked against and
        // the place it is written are the song's as a web save left them.
        let _writing = crate::webui::api::songs_api::SONG_WRITES.lock().await;
        let song = self.song(&args.song)?;

        let path = match find_song_lighting_write_path(&song, &args.file) {
            Some(existing) => existing,
            None => {
                crate::webui::safe_path::SafePath::validate_new_name(&args.file)
                    .map_err(safepath_err)?;
                // First time we're writing this basename for this song: drop
                // it into the conventional `lighting/` subdirectory and
                // create that directory if it doesn't exist yet.
                //
                // For flat-layout songs (`<root>/<name>.yaml`) the song's
                // `base_path` is the shared songs root — joining `lighting/`
                // there would silently put every flat-layout song's lighting
                // into the same directory, colliding on basename. Reject
                // with a clear error and ask the user to migrate to
                // directory layout (or pre-create the lighting file at the
                // location they want, which `find_song_lighting_path` will
                // then pick up).
                if !is_directory_layout(&song) {
                    return Err(McpError::invalid_params(
                        format!(
                            "song `{}` is in flat layout (`{}`); creating a new \
                             lighting file would land in a directory shared with \
                             other songs. Move the song to its own subdirectory \
                             (`<dir>/song.yaml`), or create `{}` at a location \
                             of your choosing first so the write tool can pick \
                             it up.",
                            song.name(),
                            song.config_path()
                                .map(|p| p.display().to_string())
                                .unwrap_or_else(|| "<unknown path>".to_string()),
                            args.file,
                        ),
                        None,
                    ));
                }
                // Made by the write, once the show is checked.
                song.base_path().join("lighting").join(&args.file)
            }
        };
        // Saved as the web UI saves a light show: checked against the tempo
        // this song loads it with (otherwise a bar/beat show is rejected
        // here and then loads fine), and where it is written, which its
        // `include`s resolve against.
        self.save_light_show(&song, &path, args.source.clone())
            .await?;

        // Writing the file is not enough: without a `lighting:` entry pointing
        // at it the show never loads, and the caller gets a success response,
        // a real path, and a rig that does nothing.
        let registration = self.register_song_lighting(&song, &path).await?;

        self.reload_player_songs().await?;
        Ok(ok_json(json!({
            "path": path.display().to_string(),
            "bytes": args.source.len(),
            "registered": registration.registered,
            "already_registered": registration.already_registered,
            "reference": registration.reference,
        })))
    }

    /// Ensures the song's `lighting:` block points at a newly written file.
    async fn register_song_lighting(
        &self,
        song: &crate::songs::Song,
        path: &std::path::Path,
    ) -> Result<Registration, McpError> {
        let config_path = song.config_path_or_default();

        // The reference is stored relative to the song directory, matching how
        // a hand-written block spells it.
        let reference = shown_in(song.base_path(), path);

        let original = read_text(&config_path).await?;
        let registered = register_lighting_file(&original, &reference).map_err(|why| {
            McpError::invalid_params(
                format!("the light show could not be added to the song's config: {why}"),
                None,
            )
        })?;
        let Some(updated) = registered else {
            return Ok(Registration {
                registered: false,
                already_registered: true,
                reference,
            });
        };

        // Saved as the song editor saves it: never a song.yaml that would
        // not load back.
        let songs_root = self.songs_root_verified().await?;
        song_web(
            songs_api::save_song(&self.player, songs_root.as_path(), song.name(), updated).await,
        )?;

        Ok(Registration {
            registered: true,
            already_registered: false,
            reference,
        })
    }

    // ---- Patch (string-replace) tools ----

    #[tool(description = "Patch a song's `song.yaml` with a string replacement. \
        `old_string` must occur in the file (and must be unique unless \
        `replace_all` is true). The result is parse-validated as `config::Song` \
        before being written.")]
    async fn patch_song(
        &self,
        Parameters(args): Parameters<PatchSongArgs>,
    ) -> Result<CallToolResult, McpError> {
        // Held from the lookup and the read, so a save between them and the
        // write, such as the web UI's song editor, is not lost.
        let _writing = crate::webui::api::songs_api::SONG_WRITES.lock().await;
        let song = self.song(&args.name)?;
        let path = song.config_path_or_default();
        let original = read_text(&path).await?;
        let updated = apply_patch(
            &original,
            &PatchFields::of(&args.old_string, &args.new_string, args.replace_all),
        )?;
        // Saved as the song editor saves it.
        let songs_root = self.songs_root_verified().await?;
        let path = song_web(
            songs_api::save_song(
                &self.player,
                songs_root.as_path(),
                &args.name,
                updated.clone(),
            )
            .await,
        )?;
        self.reload_player_songs().await?;
        Ok(patch_response(&path, &original, &updated))
    }

    #[tool(description = "Patch a playlist YAML file with a string replacement. \
        The result is validated as `config::Playlist`, its transitions against \
        the songs, before being written. With no `name`, edits the top-level \
        playlist file. See `write_playlist` for the entry format, including \
        `fade_out` and `fade_in`.")]
    async fn patch_playlist(
        &self,
        Parameters(args): Parameters<PatchPlaylistArgs>,
    ) -> Result<CallToolResult, McpError> {
        // As write_playlist, with the web UI's saves; held from the read, so
        // a save between it and the write is not lost.
        let _writing = crate::webui::api::playlists::PLAYLIST_WRITES.lock().await;
        let file = self.playlist_file_to_write(args.name.as_deref()).await?;
        let path = file.path().to_path_buf();
        let original = read_text(&path).await?;
        let updated = apply_patch(
            &original,
            &PatchFields::of(&args.old_string, &args.new_string, args.replace_all),
        )?;
        self.validate_playlist(&updated).await?;
        let project = self.project_dir()?;
        web(playlists::write_playlist_file(&file, updated.clone(), &project).await).await?;
        self.reload_player_songs().await?;
        Ok(patch_response(&path, &original, &updated))
    }

    #[tool(description = "Patch a `.light` file referenced by a song with a \
        string replacement. The file lookup matches basename against the \
        song's loaded lighting shows, so files at the song root or any \
        configured subdirectory are resolvable. The result is parsed with \
        the lighting parser before being written; the player reloads its \
        song registry after a successful patch.")]
    async fn patch_song_lighting(
        &self,
        Parameters(args): Parameters<PatchSongLightingArgs>,
    ) -> Result<CallToolResult, McpError> {
        validate_lighting_filename(&args.file)?;
        // Held from looking the song up, so the tempo the patch is checked
        // against is the song's as a web save left it.
        let _writing = crate::webui::api::songs_api::SONG_WRITES.lock().await;
        let song = self.song(&args.song)?;
        let path = existing_song_lighting_path(&song, &args.song, &args.file)?;
        let original = read_song_show(&path, &args.file).await?;
        let updated = apply_patch(
            &original,
            &PatchFields::of(&args.old_string, &args.new_string, args.replace_all),
        )?;
        // Saved as `write_song_lighting` saves, by the web UI's rule.
        self.save_light_show(&song, &path, updated.clone()).await?;
        self.reload_player_songs().await?;
        Ok(patch_response(&path, &original, &updated))
    }

    #[tool(description = "Patch a venue by name with a string replacement, by \
        the web UI's rules: only a venue whose file is its alone (a \
        read-only one is refused with the file and why), and the result must \
        still declare this one venue and nothing else. A `.light` venue whose \
        patched text needs the newer format moves to `<its stem>.venue`.")]
    async fn patch_venue(
        &self,
        Parameters(args): Parameters<PatchLightingFileArgs>,
    ) -> Result<CallToolResult, McpError> {
        let dir = self.resolve_lighting_dir(Kind::Venue).await?;
        let project = self.project_root()?;
        let patch = patch_of(&args);
        let saved = save_by_name(move || {
            lighting_writes::save_venue(lighting_writes::VenueSave {
                project,
                dir,
                name: args.name,
                from: None,
                expected: None,
                needs_new_format: None,
                body: lighting_writes::Body::Patch(patch),
                config: None,
            })
        })
        .await?;
        let before = saved.before.as_deref().unwrap_or_default();
        let (_, venue_error) = self.reload_venue_if_current().await;
        let Some(error) = venue_error else {
            return Ok(patch_response(&saved.file, before, &saved.text));
        };
        // The patch landed; the current venue no longer registers.
        Ok(ok_json(json!({
            "path": saved.file.display().to_string(),
            "bytes_before": before.len(),
            "bytes_after": saved.text.len(),
            "contents": saved.text,
            "venue_error": error,
        })))
    }

    #[tool(description = "Patch a fixture type by name with a string \
        replacement, by the web UI's rules: only a type whose file is its \
        alone (a read-only one is refused with the file and why), and the \
        result must still declare this one type and nothing else. A `.light` \
        type whose patched text needs a `.fixture` moves to `<its \
        stem>.fixture`.")]
    async fn patch_fixture_type(
        &self,
        Parameters(args): Parameters<PatchLightingFileArgs>,
    ) -> Result<CallToolResult, McpError> {
        let patch = patch_of(&args);
        let save = self
            .type_save(args.name, None, None, lighting_writes::Body::Patch(patch))
            .await?;
        let saved = save_by_name(move || lighting_writes::save_fixture_type(save)).await?;
        let before = saved.before.as_deref().unwrap_or_default();
        Ok(patch_response(&saved.file, before, &saved.text))
    }
}

impl McpServer {
    /// The tool error a locked player answers a write with, or `None` when
    /// the call may proceed.
    fn refused_while_locked(&self, tool: &str) -> Option<CallToolResult> {
        if !self.tool_router.has_route(tool) {
            return None;
        }
        let e = self.player.check_lock(Surface::Mcp, tool).err()?;
        Some(CallToolResult::error(vec![ContentBlock::text(
            e.to_string(),
        )]))
    }

    /// The tool error a write is answered with while the project is paired
    /// with a hub, or `None` when the call may proceed. A paired project is
    /// changed at the hub, where a change waits to be reviewed and sent: one
    /// made here would stop the rig's next pull, and reach the hub only as
    /// an upload nobody reviewed. The writes refused are the ones a locked
    /// player refuses. A pairing that cannot be read refuses them too, since
    /// it may be one.
    #[cfg(feature = "hub")]
    async fn refused_while_paired(&self, tool: &str) -> Option<CallToolResult> {
        if !self.tool_router.has_route(tool)
            || crate::player::lock_policy::open_while_locked(Surface::Mcp, tool)
        {
            return None;
        }
        let project = crate::util::project_dir_of(self.player.config_store()?.path());
        let state = crate::hub::state::StateDir::of(&project);
        let text = match tokio::task::spawn_blocking(move || state.credentials()).await {
            Ok(Ok(None)) => return None,
            Ok(Ok(Some(paired))) => format!(
                "this project is paired with the hub's project \"{}\" ({}), so it is \
                 changed there and not here: change it through the Nonchord MCP",
                paired.project.name, paired.hub
            ),
            Ok(Err(e)) => {
                // A parse error quotes what it found, which may be the token
                // in the wrong field: only the file's own I/O error is told.
                let why = match e.kind() {
                    std::io::ErrorKind::InvalidData => {
                        "it is not a pairing mtrack reads".to_string()
                    }
                    _ => e.to_string(),
                };
                format!(
                    "this project's hub pairing ({}) cannot be read ({why}), so it may be \
                     paired and is not changed here: change it through the Nonchord MCP",
                    std::path::Path::new(crate::hub::state::DIR)
                        .join("rig.json")
                        .display()
                )
            }
            Err(e) => format!(
                "this project's hub pairing cannot be read ({e}), so it may be paired and \
                 is not changed here: change it through the Nonchord MCP"
            ),
        };
        Some(CallToolResult::error(vec![ContentBlock::text(text)]))
    }
}

#[tool_handler]
impl ServerHandler for McpServer {
    async fn call_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, McpError> {
        if let Some(refused) = self.refused_while_locked(&request.name) {
            return Ok(refused.into());
        }
        #[cfg(feature = "hub")]
        if let Some(refused) = self.refused_while_paired(&request.name).await {
            return Ok(refused.into());
        }
        let tcc = rmcp::handler::server::tool::ToolCallContext::new(self, request, context);
        self.tool_router.call(tcc).await
    }

    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .enable_resources_subscribe()
                .build(),
        )
        .with_server_info(Implementation::from_build_env())
        .with_protocol_version(ProtocolVersion::V_2024_11_05)
        .with_instructions(
            "mtrack MCP server. Inspect and control the running multitrack player: \
             query playback status, list songs, edit playlists, and create lighting shows. \
             Use the `lighting_dsl_reference` tool before generating .light files. \
             Subscribe to `mtrack://status`, `mtrack://lighting/state`, or \
             `mtrack://config` for resource-updated \
             notifications when playback state or configuration changes."
                .to_string(),
        )
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _ctx: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        Ok(ListResourcesResult::with_all_items(vec![
            Resource::new(RESOURCE_STATUS_URI, "Player Status")
                .with_description(
                    "Live JSON snapshot of the player: active playlist, \
                     current song, playing flag, elapsed time.",
                )
                .with_mime_type("application/json"),
            Resource::new(RESOURCE_LIGHTING_URI, "Lighting State")
                .with_description(
                    "Live per-fixture DMX values (0-255, including \
                     virtual-dimmer RGB scaling), the effects running, \
                     and which effects drive each fixture. Subscribe for \
                     pushes instead of polling; notifications are \
                     coalesced to at most 10 per second and are only sent \
                     when the state actually changes.",
                )
                .with_mime_type("application/json"),
            Resource::new(RESOURCE_CONFIG_URI, "Mtrack Configuration")
                .with_description(
                    "Full mtrack configuration as YAML, with the current \
                     checksum for optimistic-concurrency edits.",
                )
                .with_mime_type("application/x-yaml"),
        ]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _ctx: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        let result = match request.uri.as_str() {
            RESOURCE_STATUS_URI => {
                let json = self.status_snapshot().await?;
                Ok(ReadResourceResult::new(vec![ResourceContents::text(
                    serde_json::to_string_pretty(&json).unwrap_or_else(|_| json.to_string()),
                    request.uri,
                )]))
            }
            RESOURCE_LIGHTING_URI => {
                let json = self.lighting_snapshot().await?;
                Ok(ReadResourceResult::new(vec![ResourceContents::text(
                    serde_json::to_string_pretty(&json).unwrap_or_else(|_| json.to_string()),
                    request.uri,
                )]))
            }
            RESOURCE_CONFIG_URI => {
                let store = self.config_store()?;
                let (yaml, checksum) = store.read_yaml().await.map_err(internal_err)?;
                let envelope = json!({"yaml": yaml, "checksum": checksum});
                Ok(ReadResourceResult::new(vec![ResourceContents::text(
                    serde_json::to_string_pretty(&envelope)
                        .unwrap_or_else(|_| envelope.to_string()),
                    request.uri,
                )]))
            }
            other => Err(McpError::resource_not_found(
                "unknown resource",
                Some(json!({"uri": other})),
            )),
        };
        result.map(Into::into)
    }

    async fn subscribe(
        &self,
        request: SubscribeRequestParams,
        ctx: RequestContext<RoleServer>,
    ) -> Result<(), McpError> {
        let uri = request.uri.clone();
        // Idempotent — re-subscribing replaces any existing watcher.
        if self.subscriptions.lock().contains_key(&uri) {
            return Ok(());
        }
        let handle = match uri.as_str() {
            RESOURCE_STATUS_URI => self.spawn_status_subscription(ctx.peer.clone())?,
            RESOURCE_LIGHTING_URI => self.spawn_lighting_subscription(ctx.peer.clone())?,
            RESOURCE_CONFIG_URI => self.spawn_config_subscription(ctx.peer.clone())?,
            other => {
                return Err(McpError::invalid_params(
                    format!("unknown resource: {other}"),
                    None,
                ));
            }
        };
        self.subscriptions
            .lock()
            .insert(uri, SubscriptionHandle(handle));
        Ok(())
    }

    async fn unsubscribe(
        &self,
        request: UnsubscribeRequestParams,
        _ctx: RequestContext<RoleServer>,
    ) -> Result<(), McpError> {
        self.subscriptions.lock().remove(&request.uri);
        Ok(())
    }
}

/// Renders one evaluation — predicted or live — as JSON.
///
/// `evaluate_show` and `get_fixture_state` share this so the two surfaces
/// cannot drift into different shapes for the same data.
fn evaluation_json(
    evaluation: &crate::lighting::evaluate::Evaluation,
    include_fixtures: bool,
    layers: &LayerSet,
) -> Value {
    let effects: Vec<Value> = evaluation
        .active_effects
        .iter()
        .map(|effect| {
            json!({
                "id": effect.id,
                "type": effect.effect_type,
                "layer": layers.display_name(effect.layer),
                "elapsed": effect.elapsed.as_secs_f64(),
                "duration": effect.duration.as_secs_f64(),
                "fixtures": effect.fixtures,
            })
        })
        .collect();

    let mut entry = json!({
        "time": evaluation.time.as_secs_f64(),
        "position": format_duration(evaluation.time),
        // Null, not false, when no venue is loaded: there were no fixtures to
        // judge, and "I cannot tell" must not read as "the rig is lit".
        "dark": evaluation.is_dark(),
        "active_effects": effects,
    });

    if include_fixtures {
        let fixtures: Vec<Value> = evaluation
            .fixtures
            .iter()
            .map(|fixture| {
                // Which effects are driving this fixture. Inverting the per-effect
                // lists here is what makes "4 fixture(s)" answerable as "these
                // four, driven by that effect".
                let driven_by: Vec<&str> = evaluation
                    .active_effects
                    .iter()
                    .filter(|effect| effect.fixtures.iter().any(|f| f == &fixture.name))
                    .map(|effect| effect.id.as_str())
                    .collect();
                json!({
                    "name": fixture.name,
                    "channels": fixture.channels,
                    // Per-cell values while a per-cell effect drives the
                    // fixture (design §17.4); absent otherwise.
                    "cells": if fixture.cells.is_empty() { serde_json::Value::Null } else { json!(fixture.cells) },
                    "driven_by": driven_by,
                })
            })
            .collect();
        entry["fixtures"] = json!(fixtures);
    }

    entry
}

/// The tempo map a song's `.light` files are parsed with.
fn song_lighting_tempo(song: &crate::songs::Song) -> Option<crate::tempo::TempoMap> {
    song.lighting_tempo_map()
}

/// Where `write_song_lighting` puts lighting file `file` of `song`: the
/// existing file of that name, else `<song>/lighting/<file>`.
fn song_lighting_target(song: &crate::songs::Song, file: &str) -> std::path::PathBuf {
    find_song_lighting_write_path(song, file)
        .unwrap_or_else(|| song.base_path().join("lighting").join(file))
}

/// What `write_song_lighting` did about the song's `lighting:` block.
struct Registration {
    /// An entry was added.
    registered: bool,
    /// The file was already referenced, so nothing changed.
    already_registered: bool,
    /// How the file is spelled in `song.yaml`, relative to the song directory.
    reference: String,
}

/// Removes the `lighting:` entry referencing `relative_path`, and the whole
/// part if that was its last entry, by mtrack-core's song operations, so the
/// rest of the hand-written file stays as written.
///
/// Returns `None` when nothing referenced it.
pub(crate) fn unregister_lighting_file(yaml: &str, relative_path: &str) -> Option<String> {
    let mut shows = lighting_entries(yaml)?;
    let before = shows.len();
    shows.retain(|show| show.get("file").and_then(|f| f.as_str()) != Some(relative_path));
    if shows.len() == before {
        return None;
    }
    let value = (!shows.is_empty()).then_some(serde_json::Value::Array(shows));
    mtrack_core::edit::song::set(yaml, "lighting", value, None).ok()
}

/// A song's `lighting:` entries, as JSON; none when it has none. `None` when
/// the text does not read as a song.
fn lighting_entries(yaml: &str) -> Option<Vec<serde_json::Value>> {
    let song = mtrack_core::edit::song::read(yaml).ok()?;
    let value = serde_json::to_value(&song).ok()?;
    Some(
        value
            .get("lighting")
            .and_then(|l| l.as_array())
            .cloned()
            .unwrap_or_default(),
    )
}

/// Adds a `lighting:` entry for `relative_path` to a song's YAML, by
/// mtrack-core's song operations: a song.yaml is a file someone wrote by
/// hand, and only the entry is added.
///
/// Answers `None` when the file is already referenced, so a rewrite of an
/// existing show does not accumulate duplicate entries; and why not, when
/// the song's file does not read as a song or would not with the entry.
pub(crate) fn register_lighting_file(
    yaml: &str,
    relative_path: &str,
) -> Result<Option<String>, String> {
    let mut shows = lighting_entries(yaml)
        .ok_or_else(|| "the song's file does not read as a song".to_string())?;
    if shows
        .iter()
        .any(|show| show.get("file").and_then(|f| f.as_str()) == Some(relative_path))
    {
        return Ok(None);
    }
    shows.push(serde_json::json!({ "file": relative_path }));
    mtrack_core::edit::song::set(
        yaml,
        "lighting",
        Some(serde_json::Value::Array(shows)),
        None,
    )
    .map(Some)
    .map_err(|e| e.to_string())
}

/// Whether a song's YAML already points at this lighting file.
fn references_lighting_file(yaml: &str, relative_path: &str) -> bool {
    lighting_entries(yaml).is_some_and(|shows| {
        shows
            .iter()
            .any(|show| show.get("file").and_then(|f| f.as_str()) == Some(relative_path))
    })
}

/// A show's cues as resolved times, in cue order.
///
/// `position` is derived from the show's tempo map rather than read back from
/// the source text, which the parser does not retain. That is what makes it
/// useful for the job this exists for: a tempo block that disagrees with what
/// the author intended shows up as a position that is not where they put the
/// cue.
fn cue_timeline(show: &crate::lighting::parser::LightShow) -> Vec<Value> {
    show.cues
        .iter()
        .enumerate()
        .map(|(index, cue)| {
            let position = show
                .tempo_map
                .as_ref()
                .map(|map| map.position_label(cue.time));
            json!({
                "index": index,
                "time": cue.time.as_secs_f64(),
                "position": position,
                "effects": cue.effects.len(),
            })
        })
        .collect()
}

/// Returns a successful tool result wrapping a JSON value as pretty-printed text.
pub(crate) fn ok_json(value: Value) -> CallToolResult {
    let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string());
    CallToolResult::success(vec![ContentBlock::text(text)])
}

/// Derives BPM from a click-track beat grid using the median inter-beat
/// interval. Median is robust to tempo changes and bad first/last beats;
/// when a song has a single uniform tempo it matches the mean.
pub(crate) fn compute_bpm_from_beats(beats: &[f64]) -> Option<f64> {
    let intervals: Vec<f64> = beats.windows(2).map(|w| w[1] - w[0]).collect();
    compute_bpm_from_intervals(&intervals)
}

/// [`compute_bpm_from_beats`] over intervals already measured, so a caller
/// can hand it intervals normalized to quarter notes.
fn compute_bpm_from_intervals(intervals: &[f64]) -> Option<f64> {
    let mut intervals: Vec<f64> = intervals.iter().copied().filter(|d| *d > 0.0).collect();
    if intervals.is_empty() {
        return None;
    }
    intervals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = intervals[intervals.len() / 2];
    if median > 0.0 {
        Some(60.0 / median)
    } else {
        None
    }
}

/// Each click interval of `grid` scaled to the length of one quarter note,
/// with the number of quarters each click is worth,
/// using the meter `meter` declares for the bar the interval falls in.
///
/// A click is not always a quarter note: in 12/8 it is usually the dotted
/// quarter, and a click track may switch to eighths for a bar or two. Read
/// raw, those report the click rate (112 for a 12/8 song at 169) rather than
/// the tempo a `tempo` block is written in. Bars come from the accented
/// clicks, so each bar's length is known whatever its clicks subdivide into;
/// a click in a bar of `n` clicks is worth `beats_per_measure / n` quarters.
/// Clicks before the first downbeat or after the last take the nearest bar's
/// value.
fn quarter_note_intervals(
    grid: &crate::audio::click_analysis::BeatGrid,
    meter: &crate::tempo::TempoMap,
) -> Option<(Vec<f64>, Vec<f64>)> {
    let starts = &grid.measure_starts;
    if starts.len() < 2 || grid.beats.len() < 2 {
        return None;
    }
    // Quarters per click, one value per complete bar.
    let per_bar: Vec<(usize, f64)> = starts
        .windows(2)
        .filter_map(|w| {
            let clicks = w[1].checked_sub(w[0]).filter(|n| *n > 0)?;
            let at = std::time::Duration::from_secs_f64(grid.beats.get(w[0])?.max(0.0));
            let quarters = meter.time_signature_at_time(at, 0.0).beats_per_measure();
            Some((w[0], quarters / clicks as f64))
        })
        .collect();
    if per_bar.is_empty() {
        return None;
    }
    let quarters_per_click = |beat: usize| {
        let bar = per_bar.partition_point(|(start, _)| *start <= beat);
        per_bar[bar.saturating_sub(1)].1
    };
    Some(
        grid.beats
            .windows(2)
            .enumerate()
            .map(|(i, w)| {
                let quarters = quarters_per_click(i);
                ((w[1] - w[0]) / quarters, quarters)
            })
            .unzip(),
    )
}

/// The meter a song declares, for reading its click grid in quarter notes:
/// its own `tempo:` block, else the first of its shows with a `tempo` block.
///
/// Not [`Song::lighting_tempo_map`], deliberately: that falls back to the
/// grid itself, and the grid read against a meter derived from the grid
/// would answer nothing. This is a question about the declared meter only.
///
/// [`Song::lighting_tempo_map`]: crate::songs::Song::lighting_tempo_map
fn declared_meter(song: &crate::songs::Song) -> Option<crate::tempo::TempoMap> {
    song.tempo_map().cloned().or_else(|| {
        song.dsl_lighting_shows()
            .iter()
            .find_map(|s| s.shows().values().find_map(|show| show.tempo_map.clone()))
    })
}

/// Width (in intervals) of the median window used to smooth out individual
/// jittery beats when detecting tempo changes. 5 = consider 2 before / 2
/// after the focal interval.
const TEMPO_SMOOTHING_WINDOW: usize = 5;
/// Minimum length, in intervals, for a tempo segment to survive the noise
/// filter. 8 intervals ≈ 2 measures of 4/4 — short enough to catch real
/// musical sections, long enough to drop click-track flickers.
const TEMPO_MIN_SEGMENT_INTERVALS: usize = 8;

/// Splits a beat grid into contiguous tempo segments. Within each segment
/// the BPM is roughly constant (rounded to integer); between segments the
/// BPM changes by at least 1. Short noise segments are folded into their
/// larger neighbours and equal-BPM adjacents are re-merged afterwards so
/// the output is a stable, low-cardinality summary of the song's
/// arrangement (e.g. an 8-minute song with a half-time bridge yields
/// three segments rather than a sea of single-beat fluctuations).
pub(crate) fn compute_tempo_segments(beats: &[f64]) -> Vec<Value> {
    let intervals: Vec<f64> = beats.windows(2).map(|w| w[1] - w[0]).collect();
    let weights = vec![1.0; intervals.len()];
    compute_tempo_segments_from(beats, &intervals, &weights)
}

/// [`compute_tempo_segments`] over intervals already measured: `intervals[i]`
/// is the length of one beat between `beats[i]` and `beats[i + 1]`, and
/// `weights[i]` how many beats that span is worth — 1 for a raw click, the
/// quarters per click once normalized (see [`quarter_note_intervals`]). The
/// noise filter measures a segment in those beats, so a bar of eighth clicks
/// is as short as the bar it is.
fn compute_tempo_segments_from(beats: &[f64], intervals: &[f64], weights: &[f64]) -> Vec<Value> {
    if beats.len() < TEMPO_SMOOTHING_WINDOW + 2
        || intervals.len() + 1 != beats.len()
        || weights.len() != intervals.len()
    {
        return Vec::new();
    }

    let half = TEMPO_SMOOTHING_WINDOW / 2;
    let smoothed: Vec<f64> = (0..intervals.len())
        .map(|i| {
            let start = i.saturating_sub(half);
            let end = (i + half + 1).min(intervals.len());
            let mut window: Vec<f64> = intervals[start..end]
                .iter()
                .copied()
                .filter(|d| *d > 0.0)
                .collect();
            if window.is_empty() {
                return f64::NAN;
            }
            window.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let median = window[window.len() / 2];
            (60.0 / median).round()
        })
        .collect();

    // Forward-fill NaN smoothing windows (caused by pathological beat input
    // — e.g. duplicate or out-of-order timestamps that leave no positive
    // intervals in a window). Without this, NaN survives the RLE pass and
    // serializes as `"bpm": null` since `serde_json::Number::from_f64(NaN)`
    // returns `None`. If the trace is entirely NaN, bail out with an empty
    // result.
    let Some(seed) = smoothed.iter().copied().find(|v| v.is_finite()) else {
        return Vec::new();
    };
    let mut prev = seed;
    let smoothed: Vec<f64> = smoothed
        .into_iter()
        .map(|v| {
            if v.is_finite() {
                prev = v;
                v
            } else {
                prev
            }
        })
        .collect();

    // Run-length encode the smoothed BPM trace.
    let mut segs: Vec<(usize, usize, f64)> = Vec::new(); // (start_interval, end_interval_inclusive, bpm)
    let mut run_start = 0usize;
    let mut current = smoothed[0];
    for (i, &bpm) in smoothed.iter().enumerate().skip(1) {
        if (bpm - current).abs() >= 0.5 {
            segs.push((run_start, i - 1, current));
            run_start = i;
            current = bpm;
        }
    }
    segs.push((run_start, smoothed.len() - 1, current));

    // Noise filter: repeatedly fold the shortest sub-threshold segment into
    // its nearer-tempo neighbour, then re-merge any adjacent equal-BPM runs that
    // result. Terminates when no sub-threshold segment remains (or there's
    // only one segment left).
    let len = |s: usize, e: usize| weights[s..=e].iter().sum::<f64>();
    loop {
        let short = segs
            .iter()
            .enumerate()
            .filter(|(_, (s, e, _))| len(*s, *e) < TEMPO_MIN_SEGMENT_INTERVALS as f64)
            .min_by(|(_, (sa, ea, _)), (_, (sb, eb, _))| len(*sa, *ea).total_cmp(&len(*sb, *eb)))
            .map(|(idx, _)| idx);
        let Some(idx) = short else { break };
        if segs.len() == 1 {
            break;
        }
        let left_len = if idx > 0 {
            len(segs[idx - 1].0, segs[idx - 1].1)
        } else {
            0.0
        };
        let right_len = if idx + 1 < segs.len() {
            len(segs[idx + 1].0, segs[idx + 1].1)
        } else {
            0.0
        };
        // Into the neighbour whose tempo it is nearer — a jittery fragment of
        // the next section belongs to the next section, however short that
        // section is — and the longer one only on a tie.
        let gap = |other: usize| (segs[other].2 - segs[idx].2).abs();
        let merge_left = idx > 0
            && (idx + 1 >= segs.len()
                || gap(idx - 1) < gap(idx + 1)
                || (gap(idx - 1) == gap(idx + 1) && left_len >= right_len));
        if merge_left {
            segs[idx - 1].1 = segs[idx].1;
            segs.remove(idx);
        } else {
            segs[idx + 1].0 = segs[idx].0;
            segs.remove(idx);
        }
        // Re-merge any newly-adjacent equal-BPM runs.
        let mut i = 0;
        while i + 1 < segs.len() {
            if (segs[i].2 - segs[i + 1].2).abs() < 0.5 {
                segs[i].1 = segs[i + 1].1;
                segs.remove(i + 1);
            } else {
                i += 1;
            }
        }
    }

    segs.into_iter()
        .map(|(s, e, bpm)| {
            // Interval s lies between beats s and s+1; interval e lies
            // between beats e and e+1. So the segment spans beats s..=e+1.
            let start_beat = s;
            let end_beat = e + 1;
            json!({
                "start_seconds": beats[start_beat],
                "end_seconds": beats[end_beat],
                "beat_count": end_beat - start_beat + 1,
                "bpm": bpm,
            })
        })
        .collect()
}

/// Formats a [`std::time::Duration`] as `M:SS.mmm`: the `M:SS` every
/// surface shows ([`crate::util::duration_minutes_seconds`]) with the
/// milliseconds a tool wants, whole ones.
pub(crate) fn format_duration(d: std::time::Duration) -> String {
    format!(
        "{}.{:03}",
        crate::util::duration_minutes_seconds(d),
        d.subsec_millis()
    )
}

/// Builds a compact summary value for a song.
pub(crate) fn song_summary(song: &crate::songs::Song) -> Value {
    let tracks: Vec<&str> = song.tracks().iter().map(|t| t.name()).collect();
    let summary = song.summary();
    json!({
        "name": summary.name,
        "duration": format_duration(summary.duration),
        "tracks": tracks,
        "sections": summary.sections,
    })
}

/// Parses a playback position (`1:23.456`, `45.5s`, `90`) into a
/// [`std::time::Duration`], as every surface parses one (see
/// [`crate::util::parse_position`]).
pub(crate) fn parse_duration(value: &str) -> Result<std::time::Duration, McpError> {
    crate::util::parse_position(value).map_err(|e| McpError::invalid_params(e, None))
}

/// Wraps a domain error into [`McpError::internal_error`].
pub(crate) fn internal_err<E: std::fmt::Display>(e: E) -> McpError {
    McpError::internal_error(e.to_string(), None)
}

/// A fault as an MCP error: the one table from [`FaultKind`] to a code.
/// MCP has one code for what the caller got wrong, so every fault short of
/// mtrack's own is `invalid_params`, never `internal_error`.
fn fault_err(kind: FaultKind, message: String) -> McpError {
    match kind {
        FaultKind::Internal => McpError::internal_error(message, None),
        FaultKind::NotFound | FaultKind::Precondition | FaultKind::Invalid => {
            McpError::invalid_params(message, None)
        }
    }
}

/// A player refusal (not playing, no such section, already playing) as an
/// MCP error: a precondition the caller can see to, not a fault of the
/// server.
fn precondition_err<E: std::fmt::Display>(e: E) -> McpError {
    fault_err(FaultKind::Precondition, e.to_string())
}

/// A config store error as an MCP error: a change the config would not load
/// with is the caller's to fix, not a fault of the server.
fn config_err(e: crate::config::ConfigError) -> McpError {
    fault_err(e.kind(), e.to_string())
}

/// Sends a `notifications/resources/updated` to a peer with a JSON payload
/// attached under `_meta[meta_key]`.
///
/// rmcp's convenience helper `peer.notify_resource_updated` ships the
/// notification with an empty `extensions` map, dropping our payload. Going
/// through `send_notification` with a hand-built `ResourceUpdatedNotification`
/// lets us insert a `Meta` into the extensions, which the `Notification`
/// `Serialize` impl emits as `_meta` alongside `params`.
async fn send_resource_updated(
    peer: &Peer<RoleServer>,
    uri: &str,
    meta_key: &str,
    payload: Value,
) -> Result<(), rmcp::ServiceError> {
    let params = ResourceUpdatedNotificationParam::new(uri);
    let mut notif =
        ServerNotification::ResourceUpdatedNotification(ResourceUpdatedNotification::new(params));
    notif.get_meta_mut().0.insert(meta_key.to_string(), payload);
    peer.send_notification(notif).await
}

/// Builds the live lighting payload. Free function so the subscription task can
/// call it while capturing only `Arc<Player>`, for the same reason
/// [`build_status_snapshot`] is one.
async fn build_lighting_snapshot(player: &Player) -> Result<Value, McpError> {
    let Some(engine) = player.effect_engine() else {
        return Ok(json!({
            "available": false,
            "reason": crate::player::NO_EFFECT_ENGINE,
        }));
    };

    let elapsed = player
        .elapsed()
        .await
        .map_err(internal_err)?
        .unwrap_or_default();

    // The effect engine's mutex is shared with the effects loop thread, so
    // never block a tokio worker on it.
    let snapshot = tokio::task::spawn_blocking(move || {
        let guard = engine.lock();
        crate::lighting::evaluate::snapshot(&guard, elapsed)
    })
    .await
    .map_err(|e| McpError::internal_error(format!("snapshot failed: {e}"), None))?;

    let mut value = evaluation_json(&snapshot, true, &player.layers());
    value["available"] = json!(true);
    Ok(value)
}

/// Builds the player-status JSON snapshot used by both `tools/call status`
/// and the `mtrack://status` resource. Free function so background tasks
/// can compute it without capturing an `McpServer` (which would form a
/// reference cycle through `subscriptions` → `SubscriptionHandle` →
/// `AbortHandle` and silently defeat abort-on-Drop).
async fn build_status_snapshot(player: &Player) -> Result<Value, McpError> {
    // The player's one status, its DMX reads bounded: `status` is the
    // diagnostic of last resort, and must answer if the effects loop wedges
    // holding the timeline lock.
    let status = player.status_snapshot().await;
    let elapsed = status
        .elapsed
        .clone()
        .map_err(internal_err)?
        .unwrap_or_default();
    // Whether the lighting will actually fire, answerable here rather than by
    // polling for effects and inferring from their absence. A timeout
    // or a panicked read is reported as such, not silently flattened into
    // "no show loaded" -- that is the one field meant to tell those apart.
    let lighting = match &status.lighting {
        Some(crate::player::DmxRead::Read(Some(lighting))) => Some(json!({
            "armed": lighting.armed,
            "cues_total": lighting.cues_total,
            "cues_remaining": lighting.cues_remaining,
            "next_cue_seconds": lighting.next_cue.map(|t| t.as_secs_f64()),
        })),
        Some(crate::player::DmxRead::Read(None)) | None => None,
        Some(crate::player::DmxRead::Failed(e)) => Some(json!({
            "available": false,
            "reason": format!("lighting state read failed: {e}"),
        })),
        Some(crate::player::DmxRead::TimedOut) => Some(json!({
            "available": false,
            "reason": "timed out reading lighting state — the effects \
                       loop may be stalled holding the timeline lock",
        })),
    };
    let playlist = &status.playlist;

    Ok(json!({
        "playlist_name": playlist.name(),
        "current_song": status.current_song.as_ref().map(|s| song_summary(s)),
        "playing": status.playing,
        "elapsed": format_duration(elapsed),
        "lighting": lighting,
        "ambient": ambient_json(status.ambient.as_ref()),
        "auto_play": status.auto_play.as_ref().map(|(song, starts_in)| json!({
            "song": song,
            "starts_in_seconds": starts_in.as_secs_f64(),
        })),
        "ending": status.ending.as_ref().map(|(song, remaining)| json!({
            "song": song,
            "remaining_seconds": remaining.as_secs_f64(),
        })),
        "transitions": transitions_json(playlist),
        // What the subscription also wakes on (`TransportSnapshot`): the
        // lock, which refuses every write tool while it is on, and the
        // section loop, as the web UI's playback message says them.
        "locked": status.locked,
        "section_loop": status
            .active_section
            .as_ref()
            .map(crate::webui::state::active_section),
        "loop_state": crate::webui::state::loop_state(&status.reactive_loop_state),
    }))
}

/// Ambient light's mode and state for `status`, `null` without a DMX
/// engine, as the player's status read it (bounded on the blocking pool:
/// the effects loop holds the ambient lock while it starts the show).
fn ambient_json(ambient: Option<&crate::player::DmxRead<crate::player::AmbientStatus>>) -> Value {
    json!(ambient.map(crate::player::DmxRead::view))
}

/// What breaking the current song's loop would do, by the playlist's
/// transitions: how the current entry fades out, and the song next and
/// previous would move to with how it fades in.
fn transitions_json(playlist: &crate::playlist::Playlist) -> Value {
    let on = playlist.loop_break(false);
    let back = playlist.loop_break(true);
    let target = |handover: &crate::playlist::LoopBreak| {
        json!({
            "song": handover.target.as_ref().map(|s| s.name().to_string()),
            "fade_in": fade_json(handover.fade_in.as_ref()),
        })
    };
    json!({
        "fade_out": fade_json(on.fade_out.as_ref()),
        "next": target(&on),
        "previous": target(&back),
    })
}

/// A transition's fade as configured, `null` for none. A `null` `exclude`
/// is the default (a fade-out's `loop_crossfade_cut`, a fade-in's none),
/// as is a `null` `lights` (the length).
fn fade_json(fade: Option<&crate::config::Fade>) -> Value {
    fade.map_or(Value::Null, |fade| json!(fade.status()))
}

impl McpServer {
    /// Builds the JSON snapshot returned by `tools/call status` and by
    /// reading the `mtrack://status` resource. Thin wrapper around
    /// [`build_status_snapshot`] so the two surfaces never drift.
    pub(crate) async fn status_snapshot(&self) -> Result<Value, McpError> {
        build_status_snapshot(&self.player).await
    }

    /// Watches the player's transport-snapshot channel and pushes a
    /// `notifications/resources/updated` to the subscribed peer on each
    /// real transport transition. The channel uses `send_if_modified` to
    /// suppress no-op refreshes, so passive subscribers only wake when
    /// user-visible state (playlist, current song, playing, loop state,
    /// locked) actually changes — never on per-tick effect samples.
    ///
    /// Each notification carries the full status snapshot under
    /// `_meta["mtrack.status"]`, letting passive listeners skip the
    /// follow-up `resources/read` round trip.
    ///
    /// The spawned task only captures `Arc<Player>` (not the whole
    /// `McpServer`) so the `subscriptions` map can drop cleanly and
    /// abort the task on session teardown — see [`build_status_snapshot`]
    /// for the cycle this avoids.
    fn spawn_status_subscription(&self, peer: Peer<RoleServer>) -> Result<AbortHandle, McpError> {
        let mut rx = self.player.transport_rx();
        let player = self.player.clone();
        let handle = tokio::spawn(async move {
            // Mark the initial value as seen so we only emit on actual changes
            // after subscribe returns.
            rx.mark_unchanged();
            while rx.changed().await.is_ok() {
                let payload = build_status_snapshot(&player).await.unwrap_or(Value::Null);
                if send_resource_updated(&peer, RESOURCE_STATUS_URI, "mtrack.status", payload)
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        Ok(handle.abort_handle())
    }

    /// Watches the 20Hz state sampler and pushes lighting updates to the
    /// subscribed peer.
    ///
    /// Two behaviours matter more than the plumbing. Notifications are
    /// coalesced to [`lighting_notify_interval`], because a monitoring client
    /// does not need every sampler tick and the request load is the thing this
    /// resource exists to remove. And a tick that produced the same state sends
    /// nothing at all, so a subscriber attached to an idle rig stays quiet
    /// rather than being woken ten times a second forever.
    ///
    /// The payload rides along under `_meta["mtrack.lighting"]`, so a listener
    /// never needs the follow-up `resources/read` round trip.
    fn spawn_lighting_subscription(&self, peer: Peer<RoleServer>) -> Result<AbortHandle, McpError> {
        let mut rx = self.player.state_rx().ok_or_else(|| {
            McpError::internal_error(
                "lighting state is not available (no state sampler is running)",
                None,
            )
        })?;
        // Captures only `Arc<Player>`, never the whole `McpServer` — the
        // subscriptions map holds this task's abort handle, so capturing the
        // server would keep it alive and defeat abort-on-drop at session end.
        let player = self.player.clone();

        let handle = tokio::spawn(async move {
            // Whatever is on the channel now is what a fresh `resources/read`
            // would return, so only emit on change from here.
            rx.mark_unchanged();
            let mut last = rx.borrow().clone();

            loop {
                // Wait for a change only when the state is what was last
                // sent. A transition that landed during the coalescing
                // sleep and then held is already sitting on the channel;
                // the sampler sends only on change, so nothing would
                // announce it again.
                if *rx.borrow() == last && rx.changed().await.is_err() {
                    break;
                }
                let current = rx.borrow_and_update().clone();
                if current == last {
                    continue;
                }

                let payload = build_lighting_snapshot(&player)
                    .await
                    .unwrap_or(Value::Null);
                if send_resource_updated(&peer, RESOURCE_LIGHTING_URI, "mtrack.lighting", payload)
                    .await
                    .is_err()
                {
                    break;
                }

                // Coalesce the ticks that arrive while we were sending. The
                // next payload is the state then, not a replay of this backlog.
                tokio::time::sleep(lighting_notify_interval()).await;
                // The state we *sent*: the loop's next comparison is against
                // it, so whatever changed during the sleep goes out next.
                last = current;
            }
        });
        Ok(handle.abort_handle())
    }

    /// Watches the `ConfigStore` broadcast and pushes updates for the config
    /// resource. The receiver lags rather than blocks the producer; we treat
    /// lag the same as a fresh change since the next `read_resource` call
    /// will get the current state regardless.
    ///
    /// Each notification carries the current config checksum under
    /// `_meta["mtrack.config"]` so subscribers can deduplicate against a
    /// value they have already fetched. The full YAML is intentionally
    /// *not* embedded — config payloads are larger and the spec-clean
    /// path is for the client to re-read on demand.
    fn spawn_config_subscription(&self, peer: Peer<RoleServer>) -> Result<AbortHandle, McpError> {
        let store = self.config_store()?;
        let mut rx = store.subscribe();
        let handle = tokio::spawn(async move {
            // Treat `Lagged` the same as a fresh change: the client will fetch
            // the current state on the next `resources/read`, so a missed
            // intermediate broadcast doesn't matter. `Closed` ends the loop.
            #[allow(clippy::while_let_loop)]
            loop {
                match rx.recv().await {
                    Ok(()) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let checksum = store
                            .read_yaml()
                            .await
                            .ok()
                            .map(|(_, checksum)| checksum)
                            .unwrap_or_default();
                        let payload = json!({ "checksum": checksum });
                        if send_resource_updated(
                            &peer,
                            RESOURCE_CONFIG_URI,
                            "mtrack.config",
                            payload,
                        )
                        .await
                        .is_err()
                        {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        Ok(handle.abort_handle())
    }

    /// The loaded song by `name`. One that failed to load says why, as
    /// [`crate::songs::Songs::get`] answers.
    pub(crate) fn song(&self, name: &str) -> Result<Arc<crate::songs::Song>, McpError> {
        self.player
            .songs()
            .get(name)
            .map_err(|e| McpError::invalid_params(e.to_string(), None))
    }

    /// Returns the player's [`ConfigStore`] or an MCP error when none is wired.
    pub(crate) fn config_store(&self) -> Result<Arc<crate::config::store::ConfigStore>, McpError> {
        self.player.config_store().ok_or_else(|| {
            McpError::internal_error(
                "config store is not enabled (mtrack was not started with a mutable config)",
                None,
            )
        })
    }

    /// The project directory: the one holding the config file
    /// ([`crate::util::project_dir_of`]).
    fn project_dir(&self) -> Result<std::path::PathBuf, McpError> {
        Ok(crate::util::project_dir_of(self.config_store()?.path()))
    }

    /// Resolves the songs root path from the live config and returns it as a
    /// `VerifiedRoot` (canonicalized, used for traversal-safe path joins).
    pub(crate) async fn songs_root_verified(
        &self,
    ) -> Result<crate::webui::safe_path::VerifiedRoot, McpError> {
        let store = self.config_store()?;
        let path = store.path().to_path_buf();
        // The songs directory the player's songs were loaded from, so a
        // song written here is one its reload picks up.
        let songs = match self.player.song_sources() {
            Some(sources) => sources.songs,
            None => store.read_config().await.songs(&path),
        };
        // Created only when it is inside the project. A `songs:` pointing
        // elsewhere is the operator's to set up -- see `create_dir_within`.
        let project = crate::util::project_dir_of(&path);
        let created = crate::util::create_dir_within_async(songs.clone(), project)
            .await
            .map_err(create_within_err)?;
        // The created path, not the configured spelling: VerifiedRoot
        // canonicalizes, and a `..` spelling through an intermediate that is
        // not made does not resolve.
        crate::webui::safe_path::VerifiedRoot::new(created.as_path()).map_err(safepath_err)
    }

    /// Resolves the project's lighting subdirectory (venues or fixture types:
    /// the host-matched profile's configured one, else the default the
    /// engine reads) to an absolute path inside the project, as the web UI
    /// resolves it, without creating it: a save makes it once its text has
    /// passed its checks ([`lighting_writes`]), so a refused one makes
    /// nothing.
    pub(crate) async fn resolve_lighting_dir(
        &self,
        kind: Kind,
    ) -> Result<std::path::PathBuf, McpError> {
        use crate::webui::safe_path::{SafePath, VerifiedRoot};
        let (fixture_types, venues) = self.project_lighting_dirs().await?;
        let rel = match kind {
            Kind::Venue => venues,
            Kind::FixtureType => fixture_types,
        };
        let project = self.project_dir()?;
        let root = VerifiedRoot::new(&project).map_err(safepath_err)?;
        SafePath::validate_relative(&rel, &root).map_err(safepath_err)
    }

    /// The project root, canonical, as the web UI's lighting writes take it.
    fn project_root(&self) -> Result<std::path::PathBuf, McpError> {
        let project = self.project_dir()?;
        crate::util::project_root(self.config_store()?.path()).map_err(|e| {
            McpError::internal_error(
                format!("cannot resolve the project {}: {e}", project.display()),
                None,
            )
        })
    }

    /// Resolves a file in a lighting subdirectory by its path relative to
    /// it, at any depth: kept inside the directory however it is spelled
    /// (`..`, a symlink out).
    pub(crate) async fn resolve_lighting_file(
        &self,
        kind: Kind,
        file: &str,
    ) -> Result<std::path::PathBuf, McpError> {
        use crate::webui::safe_path::{SafePath, VerifiedRoot};
        let dir = self.resolve_lighting_dir(kind).await?;
        let root = VerifiedRoot::new(&dir).map_err(safepath_err)?;
        let path = SafePath::resolve(&dir.join(file), &root).map_err(safepath_err)?;
        Ok(path.as_path().to_path_buf())
    }

    /// Rescans songs from disk and rebuilds the player's playlists. Used after
    /// any tool that creates, edits, or removes a song file so subsequent
    /// `list_songs` / `read_song` / `write_song_lighting` calls see the new
    /// state without requiring an mtrack restart. Reads the player's song
    /// sources, as every surface's reload does, and reports a reload that
    /// failed: every write tool reported success while the player kept
    /// stale songs.
    pub(crate) async fn reload_player_songs(&self) -> Result<(), McpError> {
        self.player.reload_songs().await.map_err(|e| {
            McpError::internal_error(
                format!("the change was written, but the player could not reload its songs: {e}"),
                None,
            )
        })
    }

    /// Checks a playlist about to be written: that it parses, and that its
    /// transitions do and name tracks their songs have, as the player will
    /// when it loads it, that no fade outlasts the song it plays under, that
    /// every song it names exists (the player drops a playlist naming one
    /// that does not), and that its ambient show is inside the project.
    async fn validate_playlist(&self, yaml: &str) -> Result<(), McpError> {
        // The text as mtrack-core's playlist operation puts a whole file: as
        // the player reads and checks one; then against this player's songs.
        let config = mtrack_core::edit::playlist::checked(yaml)
            .map_err(|why| McpError::invalid_params(why.join("; "), None))?;
        web(playlists::check_playlist(&config, &self.player)).await
    }

    /// The file a playlist save writes. With a `name`, the web UI's rule
    /// ([`playlists::playlist_file_to_write`]) in the playlists directory
    /// the loader reads; with none, the top-level `playlist:` file. Nothing
    /// is made: [`playlists::write_playlist_file`] makes the directory,
    /// inside the project, once the save is checked.
    async fn playlist_file_to_write(
        &self,
        name: Option<&str>,
    ) -> Result<crate::util::NamedFile, McpError> {
        let sources = self.playlist_sources().await?;
        match name {
            Some(name) => {
                let dir = sources.playlists_dir.ok_or_else(|| {
                    McpError::invalid_params("no playlists directory configured", None)
                })?;
                web(playlists::playlist_file_to_write(&dir, name).await).await
            }
            None => {
                let path = sources.legacy_playlist.ok_or_else(|| {
                    McpError::invalid_params("no top-level playlist file configured", None)
                })?;
                // Written whether or not it is there yet, as the config
                // names it; its directory made by `write_playlist_file`.
                Ok(crate::util::NamedFile::Found(path))
            }
        }
    }

    /// Writes a song's light show `source` to `path` by the web UI's rule
    /// ([`lighting_api::save_light_show`]): inside the songs root, against
    /// the tempo `song` loads it with, its `include`s kept inside the songs
    /// root.
    async fn save_light_show(
        &self,
        song: &crate::songs::Song,
        path: &std::path::Path,
        source: String,
    ) -> Result<(), McpError> {
        let store = self.config_store()?;
        let root = self.songs_root_verified().await?;
        let shown = shown_in(root.as_path(), path);
        answered(
            lighting_api::save_light_show(
                &self.player.layers(),
                store.path(),
                &root,
                path,
                &shown,
                source,
                song_lighting_tempo(song).as_ref(),
            )
            .await,
        )
    }

    /// Resolves a playlist file path. With `None`, returns the top-level
    /// `playlist:` file referenced from the config. With `Some(name)`, returns
    /// the file in the playlists directory that holds it
    /// (`playlist::playlist_file`: its `.yaml`, else its `.yml`, else a new
    /// `.yaml`), after validating `name`; the player's own `all_songs` has
    /// none, and a new file named as one there but for case is refused.
    /// Whether it exists is the directory listing's answer.
    pub(crate) async fn resolve_playlist_path(
        &self,
        name: Option<&str>,
    ) -> Result<PlaylistTarget, McpError> {
        let sources = self.playlist_sources().await?;
        match name {
            Some(n) => {
                crate::webui::safe_path::SafePath::validate_name(n).map_err(safepath_err)?;
                // The directory the loader reads: `SongSources` already
                // defaults it to `playlists/` beside the config.
                let dir = sources.playlists_dir.ok_or_else(|| {
                    McpError::invalid_params("no playlists directory configured", None)
                })?;
                crate::playlist::playlist_file(&dir, n)
                    .map(PlaylistTarget::Named)
                    .map_err(|e| McpError::invalid_params(e.to_string(), None))
            }
            None => sources
                .legacy_playlist
                .map(PlaylistTarget::Legacy)
                .ok_or_else(|| {
                    McpError::invalid_params("no top-level playlist file configured", None)
                }),
        }
    }
}

impl McpServer {
    /// The playlists the player reloads from, so a playlist written here
    /// is one it picks up: the command line's legacy playlist included.
    async fn playlist_sources(&self) -> Result<crate::player::SongSources, McpError> {
        let store = self.config_store()?;
        Ok(match self.player.song_sources() {
            Some(sources) => sources,
            None => {
                crate::player::SongSources::resolve(&store.read_config().await, store.path(), None)
            }
        })
    }
}

/// The file a playlist tool acts on: the top-level `playlist:` file the
/// config names, or a named playlist's file as the playlists directory's
/// listing has it.
pub(crate) enum PlaylistTarget {
    Legacy(std::path::PathBuf),
    Named(crate::util::NamedFile),
}

impl PlaylistTarget {
    fn path(&self) -> &std::path::Path {
        match self {
            PlaylistTarget::Legacy(path) => path,
            PlaylistTarget::Named(file) => file.path(),
        }
    }
}

impl McpServer {
    /// Saves `section` from the tool's body, then applies it.
    async fn update_section(
        &self,
        section: ConfigSection,
        args: UpdateConfigArgs,
    ) -> Result<CallToolResult, McpError> {
        let snapshot = self
            .config_store()?
            .update_section(section, args.body, &args.expected_checksum)
            .await
            .map_err(config_err)?;
        self.reload_and_respond(snapshot).await
    }

    /// Applies a saved config change to the running hardware and answers with
    /// the new snapshot, as every surface's config change does. While a song
    /// plays or is paused the reload waits for the player to be idle, and a
    /// reload that fails leaves the change for the next one; the reply says
    /// either with `applied: false` and a `message`. Controllers are restarted
    /// only by a change to them.
    async fn reload_and_respond(
        &self,
        snapshot: crate::config::store::ConfigSnapshot,
    ) -> Result<CallToolResult, McpError> {
        let outcome = self.player.apply_config_change().await;
        Ok(snapshot_response(&snapshot, &outcome))
    }
}

/// Returns a tool response containing the updated config YAML and new
/// checksum, and whether the change has been applied to the hardware.
pub(crate) fn snapshot_response(
    snapshot: &crate::config::store::ConfigSnapshot,
    outcome: &crate::player::ConfigChange,
) -> CallToolResult {
    let mut response = json!({
        "yaml": snapshot.yaml,
        "checksum": snapshot.checksum,
        "applied": outcome.applied(),
    });
    if let Some(message) = outcome.message() {
        response["message"] = json!(message);
    }
    if let Some(migrated) = snapshot.migration_note() {
        response["migrated"] = json!(migrated);
    }
    if let Some(songs_error) = &outcome.songs_error {
        response["songs_error"] = json!(songs_error);
    }
    ok_json(response)
}

/// Wraps a [`crate::util::CreateWithinError`] as an MCP error.
///
/// `invalid_params` rather than `internal_error` for the two the operator can
/// act on — a path outside the project, or one occupied by something that is
/// not a directory — so a client presents them as a configuration problem
/// rather than a server fault. A genuine I/O failure stays internal.
pub(crate) fn create_within_err(err: crate::util::CreateWithinError) -> McpError {
    match err {
        crate::util::CreateWithinError::Io { .. } => {
            McpError::internal_error(err.to_string(), None)
        }
        _ => McpError::invalid_params(err.to_string(), None),
    }
}

/// Wraps a [`SafePathError`] as an `invalid_params` MCP error.
pub(crate) fn safepath_err(err: crate::webui::safe_path::SafePathError) -> McpError {
    McpError::invalid_params(err.to_string(), None)
}

/// [`find_song_lighting_path`], or the one error every lighting-file tool
/// gives for a file the song does not have.
fn existing_song_lighting_path(
    song: &crate::songs::Song,
    song_name: &str,
    file: &str,
) -> Result<std::path::PathBuf, McpError> {
    find_song_lighting_path(song, file).ok_or_else(|| {
        McpError::invalid_params(
            format!(
                "song `{song_name}` has no lighting file named `{file}` — check the song's \
                 `lighting:` block for the exact filename it references"
            ),
            None,
        )
    })
}

/// Resolves a lighting filename to its on-disk path, searching three
/// locations in priority order:
///
/// 1. Files already loaded by mtrack via the song's `lighting:` block —
///    matched on basename so root-level and subdirectory layouts both work.
/// 2. The conventional `<song>/lighting/<file>` subdirectory location.
/// 3. The song's root directory `<song>/<file>`.
///
/// Returns the first location that exists (a link counts, even one leading
/// nowhere), or `None` if the file lives
/// nowhere. Used by read/patch (which expect an existing file) and by
/// write (to preserve an existing layout instead of overwriting it with a
/// new file in a different place).
pub(crate) fn find_song_lighting_path(
    song: &crate::songs::Song,
    file: &str,
) -> Option<std::path::PathBuf> {
    // (1) Files mtrack already loaded — these are guaranteed to exist and
    // are the right place to write back to.
    if let Some(loaded) = song
        .dsl_lighting_shows()
        .iter()
        .find(|s| s.file_path().file_name().and_then(|n| n.to_str()) == Some(file))
        .map(|s| s.file_path().to_path_buf())
    {
        return Some(loaded);
    }
    // (2) The conventional `lighting/` subdirectory (existing draft files
    // an author has written but not yet referenced from song.yaml).
    // A link there counts, even one leading nowhere, as the web UI's
    // delete finds it: it can be deleted, and is refused for writing.
    let there = |path: &std::path::Path| std::fs::symlink_metadata(path).is_ok();
    let lighting_dir = song.base_path().join("lighting").join(file);
    if there(&lighting_dir) {
        return Some(lighting_dir);
    }
    // (3) Root-level.
    let root_level = song.base_path().join(file);
    if there(&root_level) {
        return Some(root_level);
    }
    None
}

/// Where `write_song_lighting` writes an existing file: as
/// [`find_song_lighting_path`], except that an unreferenced file at the root
/// of a directory-layout song is not reused. That is a stray (an old draft
/// beside `song.yaml`), not a location anyone chose for this show — reusing it
/// would put one song's show at the root while every other new show goes
/// under `lighting/`. A referenced root-level file is still reused: it was
/// loaded. In flat layout the root-level file is the documented way to pick
/// a location, so it is kept.
fn find_song_lighting_write_path(
    song: &crate::songs::Song,
    file: &str,
) -> Option<std::path::PathBuf> {
    let path = find_song_lighting_path(song, file)?;
    let unreferenced_root = path == song.base_path().join(file)
        && !song
            .dsl_lighting_shows()
            .iter()
            .any(|s| s.file_path() == path);
    if unreferenced_root && is_directory_layout(song) {
        return None;
    }
    Some(path)
}

/// Returns true if the song was loaded from `<dir>/song.yaml` or
/// `<dir>/song.yml` (the directory-layout convention,
/// [`crate::songs::is_song_config_name`]) rather than `<dir>/<name>.yaml`
/// (flat layout). Used by the lighting writer to decide whether
/// `song.base_path()` names a per-song directory it can safely create
/// children under.
fn is_directory_layout(song: &crate::songs::Song) -> bool {
    song.config_path()
        .is_some_and(crate::songs::is_song_config_name)
}

/// Validates that `name` is a single path segment ending in `.light`.
pub(crate) fn validate_lighting_filename(name: &str) -> Result<(), McpError> {
    crate::webui::safe_path::SafePath::validate_name(name).map_err(safepath_err)?;
    if !crate::songs::FileKind::is_lighting(std::path::Path::new(name)) {
        return Err(McpError::invalid_params(
            "lighting filename must end with .light",
            None,
        ));
    }
    Ok(())
}

/// Snapshot taken under an immutable lock of the lighting system so the
/// `list_groups` tool can release the lock before re-acquiring it mutably
/// for logical-group resolution.
struct GroupSnapshot {
    venue: Option<String>,
    logical_defs: Vec<(String, Vec<String>)>,
}

/// Applies a string-replacement patch with the same semantics as Claude Code's
/// `Edit` tool: `old_string` must be present; if it occurs more than once and
/// `replace_all` is false, the patch is rejected so the caller can disambiguate
/// by adding context. Returns the new file contents.
impl PatchFields {
    fn of(old_string: &str, new_string: &str, replace_all: bool) -> Self {
        PatchFields {
            old_string: old_string.to_string(),
            new_string: new_string.to_string(),
            replace_all,
        }
    }
}

pub(crate) fn apply_patch(content: &str, patch: &PatchFields) -> Result<String, McpError> {
    if patch.old_string.is_empty() {
        return Err(McpError::invalid_params(
            "old_string must not be empty",
            None,
        ));
    }
    if patch.old_string == patch.new_string {
        return Err(McpError::invalid_params(
            "old_string and new_string are identical",
            None,
        ));
    }
    let count = content.matches(patch.old_string.as_str()).count();
    if count == 0 {
        return Err(McpError::invalid_params(
            "old_string was not found in the file",
            None,
        ));
    }
    if count > 1 && !patch.replace_all {
        return Err(McpError::invalid_params(
            format!(
                "old_string occurs {count} times; expand the surrounding \
                 context until it is unique, or pass replace_all: true"
            ),
            None,
        ));
    }
    Ok(if patch.replace_all {
        content.replace(&patch.old_string, &patch.new_string)
    } else {
        content.replacen(&patch.old_string, &patch.new_string, 1)
    })
}

/// Standard response shape for a successful patch tool call. Echoes path,
/// before/after byte counts, and the new contents so callers can verify the
/// edit without an extra round-trip.
pub(crate) fn patch_response(path: &std::path::Path, before: &str, after: &str) -> CallToolResult {
    ok_json(json!({
        "path": path.display().to_string(),
        "bytes_before": before.len(),
        "bytes_after": after.len(),
        "contents": after,
    }))
}

/// Reads a song's light show `path` (named `file`), as `read_song_lighting`
/// and `patch_song_lighting` both do: a link that leads nowhere, which
/// the lookup finds so that it can be deleted, is refused as one, not
/// failed as an unreadable file.
async fn read_song_show(path: &std::path::Path, file: &str) -> Result<String, McpError> {
    let owned = path.to_path_buf();
    let dangling = tokio::task::spawn_blocking(move || {
        std::fs::symlink_metadata(&owned).is_ok_and(|m| m.file_type().is_symlink())
            && std::fs::metadata(&owned).is_err()
    })
    .await
    .map_err(|e| McpError::internal_error(format!("join error: {e}"), None))?;
    if dangling {
        return Err(McpError::invalid_params(
            format!("{file} is a link that leads nowhere; delete it or point it at a show"),
            None,
        ));
    }
    read_text(path).await
}

/// Reads a file as UTF-8, returning an MCP-friendly error on I/O failure.
///
/// Read as [`crate::util::read_to_string`] reads, in turn with the writers:
/// a save rewrites a file in place, and a plain read midway through it finds
/// the file empty or short.
pub(crate) async fn read_text(path: &std::path::Path) -> Result<String, McpError> {
    let owned = path.to_path_buf();
    tokio::task::spawn_blocking(move || crate::util::read_to_string(&owned))
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e}"), None))?
        .map_err(|e| {
            McpError::internal_error(format!("failed to read {}: {e}", path.display()), None)
        })
}

/// A listing of one kind's directory as the loader reads it: every file
/// (relative to `dir`, at any depth) and each name with its owner
/// ([`lighting_writes::owners_listing`]).
fn listing_of(
    kind: Kind,
    dir: &std::path::Path,
    record: &crate::lighting::files::Record,
) -> (Vec<String>, Value) {
    let files = record
        .files()
        .iter()
        .map(|read| crate::lighting::project_files::display_in(dir, &read.file))
        .collect();
    (files, lighting_writes::owners_listing(kind, dir, record))
}

/// An answer of the web UI's venue and fixture type writers as a tool
/// error: the same message and body, `invalid_params` for a refusal and
/// `internal_error` for a server-side failure, by the answer's status.
fn answer_err(answer: lighting_writes::Answer) -> McpError {
    let message = answer.message();
    if answer.status.is_server_error() {
        McpError::internal_error(message, Some(answer.body))
    } else {
        McpError::invalid_params(message, Some(answer.body))
    }
}

/// A refusal of one of the web UI's song, playlist or light show writers,
/// answered as its response, as the tool's error ([`answer_err`]).
async fn response_err(response: axum::response::Response) -> McpError {
    answer_err(lighting_writes::Answer::of_response(response).await)
}

/// Runs one of the web UI's venue and fixture type writers, which hold the
/// venue write lock, off the async workers; a refusal as [`answer_err`].
async fn save_by_name<T: Send + 'static>(
    write: impl FnOnce() -> Result<T, lighting_writes::Answer> + Send + 'static,
) -> Result<T, McpError> {
    tokio::task::spawn_blocking(write)
        .await
        .map_err(|e| McpError::internal_error(format!("join error: {e}"), None))?
        .map_err(answer_err)
}

/// A patch tool's string replacement as the writers' change of a file.
fn patch_of(args: &PatchLightingFileArgs) -> lighting_writes::Patch {
    let fields = PatchFields::of(&args.old_string, &args.new_string, args.replace_all);
    Box::new(move |text| {
        apply_patch(text, &fields).map_err(|e| lighting_writes::Answer::bad(e.message))
    })
}

/// A web UI writer's answer as the tool's: its refusal ([`response_err`]).
async fn web<T>(result: Result<T, axum::response::Response>) -> Result<T, McpError> {
    match result {
        Ok(value) => Ok(value),
        Err(response) => Err(response_err(response).await),
    }
}

/// A light show writer's answer as the tool's: its refusal ([`answer_err`]).
fn answered<T>(result: Result<T, lighting_writes::Answer>) -> Result<T, McpError> {
    result.map_err(answer_err)
}

/// A song writer's refusal as the tool's ([`answer_err`]).
fn song_web<T>(result: Result<T, songs_api::SongError>) -> Result<T, McpError> {
    result.map_err(|e| answer_err(e.into()))
}

/// `path` as the web UI names it: relative to `root`, with `/`.
fn shown_in(root: &std::path::Path, path: &std::path::Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

impl McpServer {
    /// The tools, with the descriptions built from the player's own lists:
    /// `update_controllers` names the kinds [`crate::config::ControllerKind`]
    /// has.
    fn router() -> ToolRouter<Self> {
        let mut router = Self::tool_router();
        if let Some(route) = router.map.get_mut("update_controllers") {
            let description = format!(
                "{} Kinds: {}.",
                route.attr.description.as_deref().unwrap_or_default(),
                crate::config::ControllerKind::names()
            );
            route.attr.description = Some(description.into());
        }
        router
    }
}

#[cfg(test)]
mod update_controllers_description_tests {
    use crate::config::{Controller, ControllerKind};
    use strum::VariantArray;

    /// A controller of each kind. The match is exhaustive, so a new kind
    /// needs a sample here before this compiles.
    fn sample(kind: ControllerKind) -> Controller {
        match kind {
            ControllerKind::Ble => Controller::Ble(crate::config::BleController::default()),
            ControllerKind::Grpc => Controller::Grpc(crate::config::GrpcController::new(1)),
            ControllerKind::Mcp => Controller::Mcp(crate::config::McpController::new(1)),
            ControllerKind::Midi => {
                let event = || crate::config::midi::note_on(1, 0, 127);
                Controller::Midi(crate::config::MidiController::new(
                    event(),
                    event(),
                    event(),
                    event(),
                    event(),
                    event(),
                ))
            }
            ControllerKind::Multi => Controller::Multi(Default::default()),
            ControllerKind::Osc => Controller::Osc(Box::default()),
        }
    }

    #[test]
    fn the_description_names_every_controller_kind_by_its_tag() {
        let router = super::McpServer::router();
        let description = router
            .get("update_controllers")
            .and_then(|tool| tool.description.clone())
            .expect("update_controllers has a description");
        for &kind in ControllerKind::VARIANTS {
            let controller = sample(kind);
            assert_eq!(controller.kind(), kind);
            // The name is the tag serde writes.
            let tagged = serde_json::to_value(&controller).unwrap();
            assert_eq!(tagged["kind"], kind.name());
            assert!(
                description.contains(&format!("`{}`", kind.name())),
                "{description}"
            );
        }
    }
}

#[cfg(test)]
mod snapshot_response_tests {
    use crate::player::ConfigApply;

    fn reply(outcome: ConfigApply) -> serde_json::Value {
        let snapshot = crate::config::store::ConfigSnapshot {
            config: crate::config::Player::default(),
            yaml: "songs: songs\n".to_string(),
            checksum: "abc".to_string(),
            migrated: None,
        };
        let result =
            serde_json::to_value(super::snapshot_response(&snapshot, &outcome.into())).unwrap();
        let text = result["content"][0]["text"].as_str().unwrap().to_string();
        serde_json::from_str(&text).unwrap()
    }

    /// A config change's reply says what became of it on the hardware, as
    /// the web UI's and gRPC's do: a reload that fails after the save is not
    /// an error, so the client has the new checksum of a change that was
    /// saved.
    #[test]
    fn a_config_changes_reply_says_what_became_of_it() {
        let applied = reply(ConfigApply::Applied);
        assert_eq!(applied["applied"], true);
        assert_eq!(applied["checksum"], "abc");
        assert!(applied.get("message").is_none());
        let deferred = reply(ConfigApply::Deferred);
        assert_eq!(deferred["applied"], false);
        assert!(deferred["message"].as_str().unwrap().contains("idle"));
        let failed = reply(ConfigApply::Failed("no store".into()));
        assert_eq!(failed["applied"], false);
        assert_eq!(failed["checksum"], "abc", "the save's checksum");
        assert!(failed["message"].as_str().unwrap().contains("no store"));
    }
}

#[cfg(test)]
mod parse_duration_tests {
    #[test]
    fn a_position_formats_as_minutes_seconds_and_whole_milliseconds() {
        let format = super::format_duration;
        assert_eq!(format(std::time::Duration::from_millis(83_456)), "1:23.456");
        assert_eq!(
            format(std::time::Duration::from_micros(119_999_900)),
            "1:59.999"
        );
        assert_eq!(format(std::time::Duration::ZERO), "0:00.000");
    }

    #[test]
    fn a_duration_too_large_to_hold_is_turned_down() {
        assert_eq!(
            super::parse_duration("90s").unwrap(),
            std::time::Duration::from_secs(90)
        );
        // Finite, but more seconds than a duration holds.
        assert!(super::parse_duration("1e30").is_err());
        assert!(super::parse_duration("999999999999999999:00").is_err());
    }
}

#[cfg(test)]
mod read_text_tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    #[tokio::test(flavor = "multi_thread")]
    async fn read_text_never_sees_a_file_midway_through_a_save() {
        // A plain read, between a save truncating the file and writing it
        // back, would find it empty or short.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.yaml");
        let body =
            "name: S\ntracks:\n".to_string() + &"  - name: t\n    file: t.wav\n".repeat(2000);
        crate::util::write_file(&path, body.as_bytes()).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let writer = {
            let (path, body, stop) = (path.clone(), body.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    crate::util::write_file(&path, body.as_bytes()).unwrap();
                }
            })
        };
        let mut torn = 0;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            if super::read_text(&path).await.unwrap() != body {
                torn += 1;
            }
        }
        stop.store(true, Ordering::Relaxed);
        writer.join().unwrap();
        assert_eq!(torn, 0, "read_text read a torn song.yaml {torn} times");
    }
}

#[cfg(test)]
mod validate_lighting_filename_tests {
    use super::validate_lighting_filename;

    /// A song's light show name is read by the one rule, in any case.
    #[test]
    fn a_light_show_is_one_in_any_case() {
        for name in ["show.light", "Show.LIGHT", "Show.Light"] {
            assert!(validate_lighting_filename(name).is_ok(), "{name}");
        }
        for name in ["show.lights", "show.txt", "show", "../show.light"] {
            assert!(validate_lighting_filename(name).is_err(), "{name}");
        }
    }
}

#[cfg(test)]
mod unregister_lighting_tests {
    use super::unregister_lighting_file;

    const BASE: &str = "name: Test Song\ntracks:\n  - name: click\n    file: click.wav\n";

    #[test]
    fn removes_one_entry_and_keeps_the_others() {
        let yaml =
            format!("{BASE}lighting:\n  - file: lighting/a.light\n  - file: lighting/b.light\n");
        let updated = unregister_lighting_file(&yaml, "lighting/a.light").expect("removes");
        assert!(!updated.contains("a.light"), "{updated}");
        assert!(updated.contains("b.light"), "{updated}");
        assert!(updated.contains("lighting:"), "block survives: {updated}");
    }

    #[test]
    fn removing_the_last_entry_takes_the_block_with_it() {
        // `lighting:` with no items is not a valid sequence, and the song would
        // stop loading.
        let yaml = format!("{BASE}lighting:\n  - file: lighting/only.light\n");
        let updated = unregister_lighting_file(&yaml, "lighting/only.light").expect("removes");
        assert!(!updated.contains("lighting:"), "{updated}");
        let song: crate::config::Song =
            mtrack_core::edit::song::read(&updated).expect("must remain valid");
        assert!(song.lighting().is_none());
    }

    #[test]
    fn keys_after_the_block_survive() {
        let yaml = format!("{BASE}lighting:\n  - file: lighting/only.light\nmidi_file: song.mid\n");
        let updated = unregister_lighting_file(&yaml, "lighting/only.light").expect("removes");
        assert!(updated.contains("midi_file: song.mid"), "{updated}");
        assert!(updated.contains("file: click.wav"), "{updated}");
    }

    #[test]
    fn handles_the_multi_line_quoted_form_hand_written_songs_use() {
        // Hand-written songs commonly write entries as `- name: "..."` with
        // `file:` on the next line, quoted and indented two spaces (`name` is
        // ignored by the loader). Matching only the `-` line misses the path.
        let block = [
            "lighting:",
            "  - name: \"Main Show\"",
            "    file: \"lighting/main_show.light\"",
            "  - name: \"Outro Show\"",
            "    file: \"lighting/outro.light\"",
            "",
        ]
        .join("\n");
        let yaml = format!("{BASE}{block}");

        let song: crate::config::Song =
            mtrack_core::edit::song::read(&yaml).expect("precondition: valid song");
        assert_eq!(song.lighting().map(|l| l.len()), Some(2));

        let updated =
            unregister_lighting_file(&yaml, "lighting/outro.light").expect("removes the entry");
        assert!(!updated.contains("outro.light"), "{updated}");
        assert!(
            !updated.contains("Outro Show"),
            "the whole entry goes: {updated}"
        );
        assert!(updated.contains("main_show.light"), "{updated}");
        assert!(updated.contains("Main Show"), "{updated}");
        let song: crate::config::Song =
            mtrack_core::edit::song::read(&updated).expect("must remain valid");
        assert_eq!(song.lighting().map(|l| l.len()), Some(1));
    }

    #[test]
    fn a_prefix_of_another_path_is_not_matched() {
        let yaml = format!(
            "{BASE}lighting:\n  - file: lighting/main.light\n  - file: lighting/main.light.bak\n"
        );
        let updated = unregister_lighting_file(&yaml, "lighting/main.light").expect("removes");
        assert!(updated.contains("main.light.bak"), "{updated}");
        // The exact path goes; the one it is a prefix of stays.
        assert_eq!(
            updated.matches("lighting/main.light").count(),
            1,
            "{updated}"
        );
        assert!(
            !updated.contains("- file: lighting/main.light\n"),
            "{updated}"
        );
    }

    #[test]
    fn handles_a_sequence_at_the_keys_own_indentation() {
        // Valid YAML and a common hand-written style. A scanner that stops at
        // the first line no deeper than the key finds no items at all, so
        // `delete_song_lighting` would orphan the reference.
        let yaml = format!("{BASE}lighting:\n- file: lighting/a.light\n- file: lighting/b.light\n");
        let cfg = mtrack_core::edit::song::read(&yaml);
        assert!(cfg.is_ok(), "precondition: this is valid YAML");

        let updated = unregister_lighting_file(&yaml, "lighting/a.light").expect("removes");
        assert!(!updated.contains("a.light"), "{updated}");
        assert!(updated.contains("b.light"), "{updated}");
    }

    #[test]
    fn a_zero_indent_block_loses_its_key_with_the_last_entry() {
        let yaml = format!("{BASE}lighting:\n- file: lighting/only.light\n");
        let updated = unregister_lighting_file(&yaml, "lighting/only.light").expect("removes");
        assert!(!updated.contains("lighting:"), "{updated}");
        let song: crate::config::Song =
            mtrack_core::edit::song::read(&updated).expect("must remain valid");
        assert!(song.lighting().is_none());
    }

    #[test]
    fn a_flow_sequence_has_its_entry_taken_out_too() {
        // mtrack-core writes a list written inline anew, so the entry goes,
        // the reference with it, and the song still reads.
        let yaml = format!("{BASE}lighting: [{{file: \"lighting/a.light\"}}]\n");
        let updated = unregister_lighting_file(&yaml, "lighting/a.light").expect("removes");
        assert!(!updated.contains("a.light"), "{updated}");
        assert!(mtrack_core::edit::song::read(&updated).is_ok(), "{updated}");
    }

    #[test]
    fn an_unreferenced_file_changes_nothing() {
        let yaml = format!("{BASE}lighting:\n  - file: lighting/a.light\n");
        assert!(unregister_lighting_file(&yaml, "lighting/other.light").is_none());
    }

    #[test]
    fn a_song_with_no_block_changes_nothing() {
        assert!(unregister_lighting_file(BASE, "lighting/a.light").is_none());
    }

    #[test]
    fn round_trips_with_register() {
        // Adding then removing returns a song that still loads and has no block.
        let added = super::register_lighting_file(BASE, "lighting/x.light")
            .unwrap()
            .expect("adds");
        let removed = unregister_lighting_file(&added, "lighting/x.light").expect("removes");
        let song: crate::config::Song =
            mtrack_core::edit::song::read(&removed).expect("must remain valid");
        assert!(song.lighting().is_none());
        assert!(removed.contains("file: click.wav"), "{removed}");
    }
}

#[cfg(test)]
mod register_lighting_tests {
    use super::register_lighting_file;

    const BASE: &str = "name: Test Song\ntracks:\n  - name: click\n    file: click.wav\n";

    #[test]
    fn adds_a_lighting_block_when_there_is_none() {
        let updated = register_lighting_file(BASE, "lighting/main.light")
            .unwrap()
            .expect("registers");
        assert!(updated.contains("lighting:"), "{updated}");
        assert!(updated.contains("- file: lighting/main.light"), "{updated}");
        // The rest of the file survives untouched.
        assert!(updated.contains("name: Test Song"));
        assert!(updated.contains("    file: click.wav"));
    }

    #[test]
    fn appends_to_an_existing_block_after_the_last_item() {
        let yaml = "name: Test Song\ntracks: []\nlighting:\n  - file: lighting/a.light\n  - file: lighting/b.light\n";
        let updated = register_lighting_file(yaml, "lighting/c.light")
            .unwrap()
            .expect("registers");
        let lines: Vec<&str> = updated.lines().collect();
        let positions: Vec<usize> = ["a.light", "b.light", "c.light"]
            .iter()
            .map(|f| lines.iter().position(|l| l.contains(f)).expect(f))
            .collect();
        assert!(
            positions[0] < positions[1] && positions[1] < positions[2],
            "new entry should come last: {updated}"
        );
        // Indentation matches the entries already there.
        assert!(lines[positions[2]].starts_with("  - file:"), "{updated}");
    }

    #[test]
    fn a_block_followed_by_other_keys_keeps_them_below() {
        let yaml = "name: Test Song\ntracks: []\nlighting:\n  - file: lighting/a.light\nmidi_file: song.mid\n";
        let updated = register_lighting_file(yaml, "lighting/b.light")
            .unwrap()
            .expect("registers");
        let lines: Vec<&str> = updated.lines().collect();
        let b = lines.iter().position(|l| l.contains("b.light")).expect("b");
        let midi = lines
            .iter()
            .position(|l| l.contains("midi_file"))
            .expect("midi");
        assert!(
            b < midi,
            "the entry belongs inside the block, not after the next key: {updated}"
        );
    }

    #[test]
    fn an_already_registered_file_is_left_alone() {
        // A complete song, since the check reads the parsed `lighting:` block
        // rather than matching text — the caller always has a loaded song.
        let yaml = format!("{BASE}lighting:\n  - file: lighting/main.light\n");
        let yaml = yaml.as_str();
        assert!(
            register_lighting_file(yaml, "lighting/main.light")
                .unwrap()
                .is_none(),
            "rewriting a registered show must not duplicate its entry"
        );
    }

    #[test]
    fn comments_and_formatting_survive() {
        let yaml = "# The song\nname: Test Song\ntracks: []\n\n# Lighting shows\nlighting:\n  - file: lighting/a.light\n";
        let updated = register_lighting_file(yaml, "lighting/b.light")
            .unwrap()
            .expect("registers");
        assert!(updated.contains("# The song"), "{updated}");
        assert!(updated.contains("# Lighting shows"), "{updated}");
    }

    #[test]
    fn a_trailing_comment_after_the_block_stays_below_the_entry() {
        let yaml = "name: Test Song\ntracks: []\nlighting:\n  - file: lighting/a.light\n\n# trailing note\n";
        let updated = register_lighting_file(yaml, "lighting/b.light")
            .unwrap()
            .expect("registers");
        let lines: Vec<&str> = updated.lines().collect();
        let b = lines.iter().position(|l| l.contains("b.light")).expect("b");
        let note = lines
            .iter()
            .position(|l| l.contains("# trailing note"))
            .expect("note");
        assert!(b < note, "{updated}");
    }

    #[test]
    fn the_result_still_parses_as_a_song() {
        let updated = register_lighting_file(BASE, "lighting/main.light")
            .unwrap()
            .expect("registers");
        let song: crate::config::Song =
            mtrack_core::edit::song::read(&updated).expect("must remain valid YAML");
        assert_eq!(
            song.lighting().map(|l| l.len()),
            Some(1),
            "the entry must actually register"
        );
    }

    #[test]
    fn the_files_ending_is_kept_as_written() {
        // mtrack-core keeps a file's last line as it was: with its line
        // break, or, as here, without one.
        let updated = register_lighting_file("name: Test Song\ntracks: []", "lighting/main.light")
            .unwrap()
            .expect("registers");
        assert!(
            updated.ends_with("- file: lighting/main.light"),
            "{updated:?}"
        );
        let ended = register_lighting_file(BASE, "lighting/main.light")
            .unwrap()
            .expect("registers");
        assert!(ended.ends_with('\n'), "{ended:?}");
    }

    #[test]
    fn a_file_that_is_not_a_song_is_refused_not_taken_for_registered() {
        assert!(register_lighting_file("name: Test Song", "lighting/main.light").is_err());
    }
}

#[cfg(test)]
mod bpm_tests {

    /// An argument a tool does not take is refused, naming the ones it does:
    /// `play_song_from` given `position` for `start_time` would otherwise
    /// play from the top without a word.
    #[test]
    fn an_unknown_argument_is_refused() {
        let refused = serde_json::from_value::<crate::controller::mcp::service::PlaySongFromArgs>(
            serde_json::json!({
                "song_name": "Song",
                "position": "0:52",
            }),
        )
        .expect_err("an unknown argument was accepted");
        let message = refused.to_string();
        assert!(message.contains("position"), "{message}");
        assert!(message.contains("start_time"), "{message}");

        // The patch tools too, which take the patch fields themselves.
        let refused = serde_json::from_value::<crate::controller::mcp::service::PatchSongArgs>(
            serde_json::json!({
                "name": "Song",
                "old_string": "a",
                "new_string": "b",
                "replace_al": true,
            }),
        )
        .expect_err("an unknown patch argument was accepted");
        assert!(refused.to_string().contains("replace_al"));
        let patch = serde_json::from_value::<crate::controller::mcp::service::PatchSongArgs>(
            serde_json::json!({
                "name": "Song",
                "old_string": "a",
                "new_string": "b",
            }),
        )
        .expect("the patch fields are taken");
        assert!(!patch.replace_all);
    }

    use super::{
        compute_bpm_from_beats, compute_bpm_from_intervals, compute_tempo_segments,
        compute_tempo_segments_from, quarter_note_intervals,
    };
    use crate::audio::click_analysis::BeatGrid;
    use crate::tempo::{TempoMap, TimeSignature};

    #[test]
    fn empty_or_singleton_yields_none() {
        assert!(compute_bpm_from_beats(&[]).is_none());
        assert!(compute_bpm_from_beats(&[1.0]).is_none());
    }

    #[test]
    fn uniform_120bpm() {
        // 120 BPM = 0.5s per beat
        let beats: Vec<f64> = (0..16).map(|i| i as f64 * 0.5).collect();
        let bpm = compute_bpm_from_beats(&beats).unwrap();
        assert!((bpm - 120.0).abs() < 1e-9, "expected 120, got {bpm}");
    }

    #[test]
    fn median_rejects_outliers() {
        // One badly mistimed beat shouldn't move BPM much.
        let mut beats: Vec<f64> = (0..20).map(|i| i as f64 * 0.5).collect();
        beats.push(beats.last().unwrap() + 5.0); // huge gap at the end
        let bpm = compute_bpm_from_beats(&beats).unwrap();
        assert!(
            (bpm - 120.0).abs() < 1.0,
            "median should resist outlier; got {bpm}"
        );
    }

    #[test]
    fn duplicate_beats_dropped() {
        // Two beats at identical time would produce a 0-interval; filter
        // those out rather than dividing by zero.
        let beats = vec![0.0, 0.0, 0.5, 1.0, 1.5];
        let bpm = compute_bpm_from_beats(&beats).unwrap();
        assert!(bpm.is_finite() && bpm > 0.0);
    }

    /// Append `count` beats at `bpm` starting at `start` to `beats`. Returns
    /// the time at which the last appended beat lands (so callers can chain).
    fn extend_at(beats: &mut Vec<f64>, start: f64, bpm: f64, count: usize) -> f64 {
        let interval = 60.0 / bpm;
        let mut t = start;
        for _ in 0..count {
            beats.push(t);
            t += interval;
        }
        // Return where the next beat would land; chains naturally feed this
        // as `start` to keep the tempo continuous up to the boundary.
        t
    }

    fn bpms(segments: &[serde_json::Value]) -> Vec<f64> {
        segments
            .iter()
            .map(|s| s["bpm"].as_f64().unwrap())
            .collect()
    }

    #[test]
    fn segments_uniform_song_yields_one_segment() {
        let mut beats = Vec::new();
        extend_at(&mut beats, 0.0, 120.0, 64);
        let segments = compute_tempo_segments(&beats);
        assert_eq!(bpms(&segments), vec![120.0]);
    }

    #[test]
    fn segments_detect_half_time_bridge() {
        // A song with: 100 beats at 120, then 100 at 60 (half-time), then 100 at 120.
        // A half-time bridge, surfaced rather than hidden behind a single
        // median BPM.
        let mut beats = Vec::new();
        let t1 = extend_at(&mut beats, 0.0, 120.0, 100);
        let t2 = extend_at(&mut beats, t1, 60.0, 100);
        let _ = extend_at(&mut beats, t2, 120.0, 100);

        let segments = compute_tempo_segments(&beats);
        let detected = bpms(&segments);
        assert_eq!(
            detected,
            vec![120.0, 60.0, 120.0],
            "expected three distinct segments, got {detected:?}",
        );
    }

    #[test]
    fn segments_smooth_over_isolated_outliers() {
        // 60 beats at 120 BPM with a single jittered beat in the middle
        // should still produce a single segment.
        let mut beats: Vec<f64> = (0..60).map(|i| i as f64 * 0.5).collect();
        beats[30] += 0.05; // a small smear, well within median tolerance
        beats[31] -= 0.05;
        let segments = compute_tempo_segments(&beats);
        assert_eq!(
            segments.len(),
            1,
            "single outlier should not split a segment; got {segments:?}",
        );
    }

    #[test]
    fn segments_drop_short_intermediate_runs() {
        // 40 beats at 120, 3 beats at random tempo, 40 beats at 120.
        // The short run is under TEMPO_MIN_SEGMENT_INTERVALS so it should
        // be folded back into the surrounding 120 BPM segment.
        let mut beats = Vec::new();
        let t1 = extend_at(&mut beats, 0.0, 120.0, 40);
        let t2 = extend_at(&mut beats, t1, 80.0, 3);
        let _ = extend_at(&mut beats, t2, 120.0, 40);
        let segments = compute_tempo_segments(&beats);
        assert_eq!(
            bpms(&segments),
            vec![120.0],
            "tiny intermediate run should have been merged; got {segments:?}",
        );
    }

    /// A grid of `bars` bars at `clicks` clicks each, `spacing` seconds apart,
    /// with bar `odd.0` (if any) clicked `odd.1` times across the same span.
    fn bar_grid(bars: usize, clicks: usize, spacing: f64, odd: Option<(usize, usize)>) -> BeatGrid {
        let bar_len = clicks as f64 * spacing;
        let mut beats = Vec::new();
        let mut measure_starts = Vec::new();
        for bar in 0..bars {
            measure_starts.push(beats.len());
            let n = match odd {
                Some((b, n)) if b == bar => n,
                _ => clicks,
            };
            for k in 0..n {
                beats.push(bar as f64 * bar_len + k as f64 * bar_len / n as f64);
            }
        }
        beats.push(bars as f64 * bar_len);
        measure_starts.push(beats.len() - 1);
        BeatGrid {
            beats,
            measure_starts,
        }
    }

    fn twelve_eight() -> TempoMap {
        TempoMap::new(
            std::time::Duration::ZERO,
            169.0,
            TimeSignature::new(12, 8),
            vec![],
        )
    }

    #[test]
    fn a_dotted_quarter_click_reports_the_quarter_note_tempo() {
        // 12/8 at 169: four dotted-quarter clicks a bar at 112.67.
        let grid = bar_grid(16, 4, 60.0 / (169.0 / 1.5), None);
        let (intervals, weights) = quarter_note_intervals(&grid, &twelve_eight()).unwrap();
        let bpm = compute_bpm_from_intervals(&intervals).unwrap();
        assert!((bpm - 169.0).abs() < 0.01, "{bpm}");
        let segments = compute_tempo_segments_from(&grid.beats, &intervals, &weights);
        assert_eq!(bpms(&segments), vec![169.0]);
        // Read raw, the same grid is the click rate.
        assert_eq!(
            compute_bpm_from_beats(&grid.beats).map(f64::round),
            Some(113.0)
        );
    }

    #[test]
    fn a_bar_of_eighth_clicks_is_still_the_same_tempo() {
        // One bar clicked on the eighth (12 clicks) in a dotted-quarter song:
        // the click rate triples, the tempo does not move.
        let grid = bar_grid(16, 4, 60.0 / (169.0 / 1.5), Some((8, 12)));
        let (intervals, weights) = quarter_note_intervals(&grid, &twelve_eight()).unwrap();
        let segments = compute_tempo_segments_from(&grid.beats, &intervals, &weights);
        assert_eq!(bpms(&segments), vec![169.0], "{segments:?}");
    }

    #[test]
    fn a_short_jittery_fragment_joins_the_tempo_it_belongs_to() {
        // A long 120 section, then a 160 section whose first few beats read a
        // little fast (eighth clicks quantized by the detector). The fragment
        // is shorter than the noise threshold and belongs to the 160, not to
        // the longer 120 beside it — the section change stays where it is.
        let mut beats = Vec::new();
        let t = extend_at(&mut beats, 0.0, 120.0, 40);
        let change = t;
        let t = extend_at(&mut beats, t, 166.0, 4);
        extend_at(&mut beats, t, 160.0, 12);
        let segments = compute_tempo_segments(&beats);
        assert_eq!(bpms(&segments), vec![120.0, 160.0], "{segments:?}");
        let start = segments[1]["start_seconds"].as_f64().unwrap();
        assert!(
            (start - change).abs() < 0.6,
            "the 160 section should start at the change ({change}), got {start}"
        );
    }

    #[test]
    fn segments_handle_too_few_beats() {
        // Anything below the smoothing window simply returns no segments
        // rather than panicking or emitting noise.
        assert!(compute_tempo_segments(&[]).is_empty());
        assert!(compute_tempo_segments(&[0.0, 0.5]).is_empty());
    }
}

#[cfg(test)]
mod directory_layout_tests {
    /// A song loaded from `<dir>/song.yml` is in the directory layout, as
    /// one from `<dir>/song.yaml` is; one from `<root>/<name>.yaml` is flat.
    #[test]
    fn song_yml_is_the_directory_layout() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        for (dir, file) in [("A", "song.yaml"), ("B", "song.yml")] {
            std::fs::create_dir(root.path().join(dir))?;
            std::fs::write(
                root.path().join(dir).join(file),
                format!("name: {dir}\ntracks: []\n"),
            )?;
        }
        std::fs::write(root.path().join("flat.yaml"), "name: Flat\ntracks: []\n")?;
        let songs = crate::songs::get_all_songs(root.path())?;
        assert!(super::is_directory_layout(&*songs.get("A")?));
        assert!(super::is_directory_layout(&*songs.get("B")?));
        assert!(!super::is_directory_layout(&*songs.get("Flat")?));
        Ok(())
    }
}

/// The venue and fixture type tools, by name, by the web UI's rules
/// ([`lighting_writes`]), in the host's profile's directories.
#[cfg(test)]
mod lighting_tool_tests {
    use super::*;
    use crate::controller::mcp::integration_test::{
        StandaloneFixture, build_standalone_player, setup_standalone_fixture,
    };
    use std::path::Path;

    /// A player whose config gives this host's profile `rig/venues` and
    /// `rig/types`, after a profile for another host naming others; `files`
    /// (path under the project, text) written first.
    async fn server(files: &[(&str, &str)]) -> (McpServer, StandaloneFixture) {
        let fixture = setup_standalone_fixture().expect("fixture");
        let yaml = format!(
            r#"songs: {songs}
playlist: {playlist}
profiles:
  - hostname: not-this-host-x9
    audio:
      device: "mock-device"
    dmx:
      universes:
        - universe: 1
          name: other
      lighting:
        directories:
          fixture_types: other/types
          venues: other/venues
  - audio:
      device: "mock-device"
    dmx:
      universes:
        - universe: 1
          name: rig
      lighting:
        directories:
          fixture_types: rig/types
          venues: rig/venues
"#,
            songs = fixture.root.join("songs").display(),
            playlist = fixture.root.join("playlist.yaml").display(),
        );
        std::fs::write(&fixture.config_path, yaml).unwrap();
        for (path, text) in files {
            let path = fixture.root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let player = build_standalone_player(&fixture).await.expect("player");
        (McpServer::new(player), fixture)
    }

    /// A tool's JSON answer.
    fn answer(result: Result<CallToolResult, McpError>) -> Value {
        let result = result.unwrap_or_else(|e| panic!("tool failed: {e:?}"));
        let value = serde_json::to_value(&result).unwrap();
        serde_json::from_str(value["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    /// A tool's refusal message.
    fn refusal(result: Result<CallToolResult, McpError>) -> String {
        match result {
            Ok(ok) => panic!("expected a refusal, got {ok:?}"),
            Err(e) => e.message.to_string(),
        }
    }

    fn venue(name: &str, extra: &str) -> String {
        format!("venue \"{name}\" {{\n  fixture \"A\" Par{extra} @ 1:1\n}}\n")
    }

    fn par(name: &str, channels: u8) -> String {
        format!(
            "fixture_type \"{name}\" {{\n  channels: {channels}\n  channel_map: {{ \"dimmer\": 1 }}\n}}\n"
        )
    }

    fn rich(name: &str) -> String {
        format!(
            "fixture_type \"{name}\" {{\n  channel \"pan\" @ 1 fine 2 range -270deg..270deg\n}}\n"
        )
    }

    fn write_venue_args(name: &str, source: String, from: Option<&str>) -> WriteVenueArgs {
        WriteVenueArgs {
            name: name.to_string(),
            source,
            from: from.map(str::to_string),
        }
    }

    fn write_type_args(name: &str, source: String, from: Option<&str>) -> WriteFixtureTypeArgs {
        WriteFixtureTypeArgs {
            name: name.to_string(),
            source,
            from: from.map(str::to_string),
            ext: None,
        }
    }

    fn patch_args(name: &str, old: &str, new: &str) -> PatchLightingFileArgs {
        PatchLightingFileArgs {
            name: name.to_string(),
            old_string: old.to_string(),
            new_string: new.to_string(),
            replace_all: false,
        }
    }

    fn name_args(name: &str) -> LightingNameArgs {
        LightingNameArgs {
            name: name.to_string(),
        }
    }

    fn read(root: &Path, path: &str) -> Option<String> {
        std::fs::read_to_string(root.join(path)).ok()
    }

    const SHARED: &str = "venue \"A\" {\n}\nvenue \"B\" {\n}\n";
    const SHARED_REASON: &str =
        "Defined in tour/shared.light alongside venue \"B\"; edit that file by hand.";

    #[tokio::test(flavor = "multi_thread")]
    async fn the_venue_listing_is_the_loaders_in_the_hosts_dir() {
        let (server, fixture) = server(&[
            ("rig/venues/tour/shared.light", SHARED),
            ("rig/venues/old.light", &venue("Old", "")),
            ("rig/venues/broken.venue", "venue \"Broken\" {"),
            ("other/venues/ghost.venue", &venue("Ghost", "")),
        ])
        .await;
        let listed = answer(server.list_venue_files().await);
        assert!(
            listed["dir"].as_str().unwrap().ends_with("rig/venues"),
            "{listed}"
        );
        assert_eq!(
            listed["files"],
            json!(["broken.venue", "old.light", "tour/shared.light"]),
            "{listed}"
        );
        let venues = listed["venues"].as_array().unwrap();
        let of = |name: Option<&str>| {
            venues
                .iter()
                .find(|v| v["name"].as_str() == name)
                .unwrap_or_else(|| panic!("{name:?} in {listed}"))
                .clone()
        };
        assert_eq!(of(Some("Old"))["editable"], true);
        assert_eq!(of(Some("Old"))["file"], "old.light");
        assert_eq!(of(Some("A"))["editable"], false);
        assert_eq!(of(Some("A"))["reason"], SHARED_REASON);
        assert_eq!(of(None)["file"], "broken.venue");
        assert!(!listed.to_string().contains("Ghost"), "{listed}");

        // Any file there is read by its path, nested too; nothing outside.
        let nested = answer(
            server
                .read_venue(Parameters(LightingFileArgs {
                    file: "tour/shared.light".to_string(),
                }))
                .await,
        );
        assert_eq!(nested["source"], SHARED);
        let _ = refusal(
            server
                .read_venue(Parameters(LightingFileArgs {
                    file: "../../other/venues/ghost.venue".to_string(),
                }))
                .await,
        );
        drop(fixture);
    }

    /// `write_song` refuses a rename onto a name another song holds,
    /// by the web UI's rule, and leaves the file; a save that keeps the
    /// name, or renames onto a free one, is written.
    #[tokio::test(flavor = "multi_thread")]
    async fn write_song_refuses_a_rename_onto_another_songs_name() {
        let foo_yaml = "name: Foo\ntracks: []\n";
        let (server, fixture) = server(&[("songs/foo/song.yaml", foo_yaml)]).await;
        let foo = fixture.root.join("songs/foo/song.yaml");
        let write = |yaml: &str| {
            server.write_song(Parameters(WriteSongArgs {
                name: "Foo".to_string(),
                yaml: yaml.to_string(),
            }))
        };

        let refused = refusal(write("name: DSL Light Show Song\ntracks: []\n").await);
        assert!(refused.contains("already exists"), "{refused}");
        assert_eq!(std::fs::read_to_string(&foo).unwrap(), foo_yaml);

        let kept = "name: Foo\ntracks: []\nloop_playback: true\n";
        let _ = answer(write(kept).await);
        assert_eq!(std::fs::read_to_string(&foo).unwrap(), kept);
        let renamed = "name: Baz\ntracks: []\n";
        let _ = answer(write(renamed).await);
        assert_eq!(std::fs::read_to_string(&foo).unwrap(), renamed);
        drop(fixture);
    }

    const FOO: &str = "name: Foo\ntracks: []\n";
    const SHOW: &str = "show \"Written\" {\n    @00:00.000\n    all_lights: static color: \"blue\", duration: 4s\n}\n";
    const IN_VENUES: &str = "foo/lighting/show.light is in the venues directory (rig/venues): a venue is saved \
                             by name, on the Lighting page or with MCP's venue tools; this endpoint \
                             is for song light shows";

    /// `write_song` creates a new song as the web UI's create does:
    /// a name the YAML declares that another song holds, or a body that is
    /// not a song config, is refused before any folder is made.
    #[tokio::test(flavor = "multi_thread")]
    async fn write_song_creates_a_song_by_the_web_rules() {
        let (server, fixture) = server(&[("songs/foo/song.yaml", FOO)]).await;
        let write = |name: &str, yaml: &str| {
            server.write_song(Parameters(WriteSongArgs {
                name: name.to_string(),
                yaml: yaml.to_string(),
            }))
        };

        let taken = refusal(write("Fresh", FOO).await);
        assert_eq!(
            taken,
            "a song named \"Foo\" already exists; choose another name"
        );
        let invalid = refusal(write("Fresh", "tracks: []\n").await);
        assert!(!invalid.is_empty());
        assert!(!fixture.root.join("songs/Fresh").exists(), "no folder made");

        let _ = answer(write("Fresh", "name: Fresh\ntracks: []\n").await);
        assert_eq!(
            read(&fixture.root, "songs/Fresh/song.yaml").as_deref(),
            Some("name: Fresh\ntracks: []\n")
        );
    }

    /// A name that resolves to the songs root itself (`.`, ``, `Foo/..`)
    /// is neither saved nor created: nothing is written in the songs root.
    #[tokio::test(flavor = "multi_thread")]
    async fn write_song_refuses_a_name_resolving_to_the_songs_root() {
        let (server, fixture) = server(&[("songs/foo/song.yaml", FOO)]).await;
        for name in [".", "", "foo/.."] {
            let _ = refusal(
                server
                    .write_song(Parameters(WriteSongArgs {
                        name: name.to_string(),
                        yaml: "name: Root\ntracks: []\n".to_string(),
                    }))
                    .await,
            );
            assert!(
                !fixture.root.join("songs/song.yaml").exists(),
                "{name:?} wrote the songs root's song.yaml"
            );
        }
    }

    /// `patch_song` saves as the song editor does: a patch renaming
    /// the song onto another's name is refused and leaves the file.
    #[tokio::test(flavor = "multi_thread")]
    async fn patch_song_saves_by_the_web_rules() {
        let (server, fixture) = server(&[
            ("songs/foo/song.yaml", FOO),
            ("songs/bar/song.yaml", "name: Bar\ntracks: []\n"),
        ])
        .await;
        let patch = |old: &str, new: &str| {
            server.patch_song(Parameters(PatchSongArgs {
                name: "Foo".to_string(),
                old_string: old.to_string(),
                new_string: new.to_string(),
                replace_all: false,
            }))
        };

        let taken = refusal(patch("name: Foo", "name: Bar").await);
        assert_eq!(
            taken,
            "a song named \"Bar\" already exists; choose another name"
        );
        assert_eq!(
            read(&fixture.root, "songs/foo/song.yaml").as_deref(),
            Some(FOO)
        );

        let _ = answer(patch("tracks: []", "tracks: []\nloop_playback: true").await);
        assert_eq!(
            read(&fixture.root, "songs/foo/song.yaml").as_deref(),
            Some("name: Foo\ntracks: []\nloop_playback: true\n")
        );
    }

    const SET: &str = "kind: playlist\nsongs:\n- DSL Light Show Song\n";

    /// `write_playlist` names and finds its file as the web UI's
    /// playlist save does: the reserved name is refused with its message,
    /// and a playlist whose file is a `.yml` is written there.
    #[tokio::test(flavor = "multi_thread")]
    async fn write_playlist_saves_by_the_web_rules() {
        let (server, fixture) = server(&[("playlists/set.yml", SET)]).await;
        let write = |name: &str, yaml: &str| {
            server.write_playlist(Parameters(WritePlaylistArgs {
                name: Some(name.to_string()),
                yaml: yaml.to_string(),
            }))
        };

        assert_eq!(
            refusal(write("all_songs", SET).await),
            "'all_songs' is the player's own playlist and has no file"
        );
        let unknown = refusal(write("new", "kind: playlist\nsongs:\n- Nope\n").await);
        assert!(unknown.contains("Nope"), "{unknown}");
        assert_eq!(read(&fixture.root, "playlists/new.yaml"), None);

        let written = format!("{SET}- DSL Light Show Song\n");
        let _ = answer(write("set", &written).await);
        assert_eq!(read(&fixture.root, "playlists/set.yml"), Some(written));
        assert_eq!(read(&fixture.root, "playlists/set.yaml"), None);
    }

    /// A refused playlist save makes no playlists directory: the directory
    /// is made only once the save is checked, as a venue save's is.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_playlist_save_makes_no_directory() {
        let (server, fixture) = server(&[]).await;
        let dir = fixture.root.join("playlists");
        if dir.exists() {
            std::fs::remove_dir_all(&dir).unwrap();
        }
        let write = |name: &str, yaml: &str| {
            server.write_playlist(Parameters(WritePlaylistArgs {
                name: Some(name.to_string()),
                yaml: yaml.to_string(),
            }))
        };

        let _ = refusal(write("new", "kind: playlist\nsongs:\n- Nope\n").await);
        let _ = refusal(write("all_songs", SET).await);
        let _ = refusal(write(".hidden", SET).await);
        assert!(!dir.exists(), "a refused save made the playlists directory");

        let _ = answer(write("new", SET).await);
        assert_eq!(
            read(&fixture.root, "playlists/new.yaml").as_deref(),
            Some(SET)
        );
    }

    /// `patch_playlist` checks and writes as `write_playlist` does.
    #[tokio::test(flavor = "multi_thread")]
    async fn patch_playlist_saves_by_the_web_rules() {
        let (server, fixture) = server(&[("playlists/set.yml", SET)]).await;
        let patch = |old: &str, new: &str| {
            server.patch_playlist(Parameters(PatchPlaylistArgs {
                name: Some("set".to_string()),
                old_string: old.to_string(),
                new_string: new.to_string(),
                replace_all: false,
            }))
        };

        let unknown = refusal(patch("- DSL Light Show Song", "- Nope").await);
        assert!(unknown.contains("Nope"), "{unknown}");
        assert_eq!(
            read(&fixture.root, "playlists/set.yml").as_deref(),
            Some(SET)
        );

        let _ = answer(patch("songs:\n", "songs:\n- DSL Light Show Song\n").await);
        assert_eq!(
            read(&fixture.root, "playlists/set.yml"),
            Some(format!("{SET}- DSL Light Show Song\n"))
        );
    }

    /// A server whose song Foo's `lighting/` folder is the venues
    /// directory (a link to it), and whose song Bar has none yet.
    async fn light_show_server() -> (McpServer, StandaloneFixture) {
        let (server, fixture) = server(&[
            ("songs/foo/song.yaml", FOO),
            ("songs/bar/song.yaml", "name: Bar\ntracks: []\n"),
            ("rig/venues/show.light", SHOW),
        ])
        .await;
        std::os::unix::fs::symlink(
            fixture.root.join("rig/venues"),
            fixture.root.join("songs/foo/lighting"),
        )
        .unwrap();
        (server, fixture)
    }

    fn write_show_args(song: &str, source: &str) -> WriteSongLightingArgs {
        WriteSongLightingArgs {
            song: song.to_string(),
            file: "show.light".to_string(),
            source: source.to_string(),
        }
    }

    /// `write_song_lighting` saves as the web UI's light show save
    /// does: never into the venues directory, and checked first.
    #[tokio::test(flavor = "multi_thread")]
    async fn write_song_lighting_saves_by_the_web_rules() {
        let (server, fixture) = light_show_server().await;
        let root = fixture.root.clone();

        let refused = refusal(
            server
                .write_song_lighting(Parameters(write_show_args("Foo", SHOW)))
                .await,
        );
        assert_eq!(refused, IN_VENUES);
        assert_eq!(read(&root, "songs/foo/song.yaml").as_deref(), Some(FOO));

        let invalid = refusal(
            server
                .write_song_lighting(Parameters(write_show_args("Bar", "show {")))
                .await,
        );
        assert!(!invalid.is_empty());
        assert!(!root.join("songs/bar/lighting").exists(), "no folder made");

        let wrote = answer(
            server
                .write_song_lighting(Parameters(write_show_args("Bar", SHOW)))
                .await,
        );
        assert_eq!(wrote["registered"], true, "{wrote}");
        assert_eq!(
            read(&root, "songs/bar/lighting/show.light").as_deref(),
            Some(SHOW)
        );
        assert!(
            read(&root, "songs/bar/song.yaml")
                .unwrap()
                .contains("lighting/show.light")
        );
    }

    /// `patch_song_lighting` saves as `write_song_lighting` does.
    #[tokio::test(flavor = "multi_thread")]
    async fn patch_song_lighting_saves_by_the_web_rules() {
        let (server, fixture) = light_show_server().await;
        let root = fixture.root.clone();
        let patch = |song: &str, old: &str, new: &str| {
            server.patch_song_lighting(Parameters(PatchSongLightingArgs {
                song: song.to_string(),
                file: "show.light".to_string(),
                old_string: old.to_string(),
                new_string: new.to_string(),
                replace_all: false,
            }))
        };

        assert_eq!(refusal(patch("Foo", "blue", "red").await), IN_VENUES);
        assert_eq!(read(&root, "rig/venues/show.light").as_deref(), Some(SHOW));

        let _ = answer(
            server
                .write_song_lighting(Parameters(write_show_args("Bar", SHOW)))
                .await,
        );
        let invalid = refusal(patch("Bar", "duration: 4s", "duration: {{{").await);
        assert!(!invalid.is_empty());
        assert_eq!(
            read(&root, "songs/bar/lighting/show.light").as_deref(),
            Some(SHOW)
        );
        let _ = answer(patch("Bar", "blue", "red").await);
        assert_eq!(
            read(&root, "songs/bar/lighting/show.light"),
            Some(SHOW.replace("blue", "red"))
        );
    }

    /// `delete_song_lighting` deletes as the web UI's light show
    /// delete does: never a file in the venues directory, refused before
    /// the song's config is touched.
    #[tokio::test(flavor = "multi_thread")]
    async fn delete_song_lighting_deletes_by_the_web_rules() {
        let (server, fixture) = light_show_server().await;
        let root = fixture.root.clone();
        let delete = |song: &str| {
            server.delete_song_lighting(Parameters(SongLightingArgs {
                song: song.to_string(),
                file: "show.light".to_string(),
            }))
        };

        assert_eq!(refusal(delete("Foo").await), IN_VENUES);
        assert_eq!(read(&root, "rig/venues/show.light").as_deref(), Some(SHOW));
        assert_eq!(read(&root, "songs/foo/song.yaml").as_deref(), Some(FOO));

        let _ = answer(
            server
                .write_song_lighting(Parameters(write_show_args("Bar", SHOW)))
                .await,
        );
        let _ = answer(delete("Bar").await);
        assert!(!root.join("songs/bar/lighting/show.light").exists());
        assert!(
            !read(&root, "songs/bar/song.yaml")
                .unwrap()
                .contains("show.light")
        );
    }

    /// The light show tools hold a song's show to the songs root, as the
    /// web UI's lighting calls do: a song whose `lighting/` is a link
    /// out of the songs root is not written through it.
    #[tokio::test(flavor = "multi_thread")]
    async fn write_song_lighting_stays_inside_the_songs_root() {
        let baz = "name: Baz\ntracks: []\n";
        let (server, fixture) =
            server(&[("songs/baz/song.yaml", baz), ("elsewhere/keep", "")]).await;
        let root = fixture.root.clone();
        std::os::unix::fs::symlink(root.join("elsewhere"), root.join("songs/baz/lighting"))
            .unwrap();

        let refused = refusal(
            server
                .write_song_lighting(Parameters(write_show_args("Baz", SHOW)))
                .await,
        );
        assert_eq!(refused, "Path is outside the allowed directory");
        assert!(
            !root.join("elsewhere/show.light").exists(),
            "written outside"
        );
        assert_eq!(read(&root, "songs/baz/song.yaml").as_deref(), Some(baz));
    }

    /// A song whose `lighting:` names a show outside the songs root
    /// (`../../x/show.light`) loads it, but neither `patch_song_lighting`
    /// nor `delete_song_lighting` writes or deletes it, as the web UI's
    /// lighting calls would not.
    #[tokio::test(flavor = "multi_thread")]
    async fn song_lighting_outside_the_songs_root_is_not_patched_or_deleted() {
        let qux = "name: Qux\ntracks: []\nlighting:\n  - file: ../../x/show.light\n";
        let (server, fixture) =
            server(&[("songs/qux/song.yaml", qux), ("x/show.light", SHOW)]).await;
        let root = fixture.root.clone();

        let patched = refusal(
            server
                .patch_song_lighting(Parameters(PatchSongLightingArgs {
                    song: "Qux".to_string(),
                    file: "show.light".to_string(),
                    old_string: "blue".to_string(),
                    new_string: "red".to_string(),
                    replace_all: false,
                }))
                .await,
        );
        assert_eq!(patched, "Path is outside the allowed directory");
        let deleted = refusal(
            server
                .delete_song_lighting(Parameters(SongLightingArgs {
                    song: "Qux".to_string(),
                    file: "show.light".to_string(),
                }))
                .await,
        );
        assert_eq!(deleted, "Path is outside the allowed directory");
        assert_eq!(read(&root, "x/show.light").as_deref(), Some(SHOW));
        assert_eq!(read(&root, "songs/qux/song.yaml").as_deref(), Some(qux));
    }

    /// `delete_song_lighting` deletes a show that is a link as the link:
    /// one leading to the song's own config, or to another song's show,
    /// leaves what it leads to.
    #[tokio::test(flavor = "multi_thread")]
    async fn delete_song_lighting_removes_a_link_not_its_target() {
        let b = "name: B\ntracks: []\n";
        let (server, fixture) = server(&[
            ("songs/a/song.yaml", "name: A\ntracks: []\n"),
            ("songs/a/lighting/show.light", SHOW),
            ("songs/b/song.yaml", b),
        ])
        .await;
        let root = fixture.root.clone();
        let link = root.join("songs/b/lighting/show.light");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        for target in ["../song.yaml", "../../a/lighting/show.light"] {
            std::os::unix::fs::symlink(target, &link).unwrap();
            let _ = answer(
                server
                    .delete_song_lighting(Parameters(SongLightingArgs {
                        song: "B".to_string(),
                        file: "show.light".to_string(),
                    }))
                    .await,
            );
            assert!(
                std::fs::symlink_metadata(&link).is_err(),
                "{target}: link left"
            );
            assert_eq!(read(&root, "songs/b/song.yaml").as_deref(), Some(b));
            assert_eq!(
                read(&root, "songs/a/lighting/show.light").as_deref(),
                Some(SHOW)
            );
        }
    }

    /// `write_song_lighting` writes only `.light` files: not through a
    /// show that is a link to the song's own config.
    #[tokio::test(flavor = "multi_thread")]
    async fn write_song_lighting_refuses_a_link_to_a_config() {
        let b = "name: B\ntracks: []\n";
        let (server, fixture) = server(&[("songs/b/song.yaml", b)]).await;
        let root = fixture.root.clone();
        std::fs::create_dir_all(root.join("songs/b/lighting")).unwrap();
        std::os::unix::fs::symlink("../song.yaml", root.join("songs/b/lighting/show.light"))
            .unwrap();

        let refused = refusal(
            server
                .write_song_lighting(Parameters(write_show_args("B", SHOW)))
                .await,
        );
        assert_eq!(refused, "Can only write .light files");
        assert_eq!(read(&root, "songs/b/song.yaml").as_deref(), Some(b));
    }

    /// `delete_song_lighting` removes a link leading into the venues
    /// directory, or leading nowhere: only the link goes, so where it
    /// leads does not matter.
    #[tokio::test(flavor = "multi_thread")]
    async fn delete_song_lighting_removes_any_link_in_the_songs_root() {
        let (server, fixture) = light_show_server().await;
        let root = fixture.root.clone();
        let lighting = root.join("songs/bar/lighting");
        std::fs::create_dir_all(&lighting).unwrap();
        std::os::unix::fs::symlink(root.join("rig/venues/show.light"), lighting.join("v.light"))
            .unwrap();
        std::os::unix::fs::symlink("nowhere.light", lighting.join("gone.light")).unwrap();

        for file in ["v.light", "gone.light"] {
            let _ = answer(
                server
                    .delete_song_lighting(Parameters(SongLightingArgs {
                        song: "Bar".to_string(),
                        file: file.to_string(),
                    }))
                    .await,
            );
            assert!(
                std::fs::symlink_metadata(lighting.join(file)).is_err(),
                "{file}: link left"
            );
        }
        assert_eq!(read(&root, "rig/venues/show.light").as_deref(), Some(SHOW));
    }

    /// `write_song_lighting` does not write through a link leading
    /// nowhere: the write would make its target, outside the songs root.
    #[tokio::test(flavor = "multi_thread")]
    async fn write_song_lighting_refuses_a_link_leading_nowhere() {
        let (server, fixture) = server(&[("songs/baz/song.yaml", "name: Baz\ntracks: []\n")]).await;
        let root = fixture.root.clone();
        let target = root.join("elsewhere/x.light");
        std::fs::create_dir_all(root.join("songs/baz/lighting")).unwrap();
        std::os::unix::fs::symlink(&target, root.join("songs/baz/lighting/show.light")).unwrap();

        let refused = refusal(
            server
                .write_song_lighting(Parameters(write_show_args("Baz", SHOW)))
                .await,
        );
        assert_eq!(refused, "Path is outside the allowed directory");
        assert!(!target.exists(), "written outside");
    }

    /// `read_song_lighting` and `patch_song_lighting` refuse a show that
    /// is a link leading nowhere as one, saying what to do about it.
    #[tokio::test(flavor = "multi_thread")]
    async fn song_lighting_link_leading_nowhere_is_refused_clearly() {
        let (server, fixture) = server(&[("songs/baz/song.yaml", "name: Baz\ntracks: []\n")]).await;
        let root = fixture.root.clone();
        std::fs::create_dir_all(root.join("songs/baz/lighting")).unwrap();
        std::os::unix::fs::symlink("nowhere.light", root.join("songs/baz/lighting/show.light"))
            .unwrap();
        let expected = "show.light is a link that leads nowhere; delete it or point it at a show";

        let read = server
            .read_song_lighting(Parameters(SongLightingArgs {
                song: "Baz".to_string(),
                file: "show.light".to_string(),
            }))
            .await
            .expect_err("a dangling link is refused");
        assert_eq!(read.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(read.message, expected);

        let patched = server
            .patch_song_lighting(Parameters(PatchSongLightingArgs {
                song: "Baz".to_string(),
                file: "show.light".to_string(),
                old_string: "blue".to_string(),
                new_string: "red".to_string(),
                replace_all: false,
            }))
            .await
            .expect_err("a dangling link is refused");
        assert_eq!(patched.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(patched.message, expected);
        assert!(!root.join("songs/baz/lighting/nowhere.light").exists());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_save_makes_no_directory() {
        let (server, fixture) = server(&[]).await;
        let root = fixture.root.clone();
        let _ = answer(server.list_venue_files().await);
        let _ = refusal(
            server
                .write_venue(Parameters(write_venue_args("New", venue("Else", ""), None)))
                .await,
        );
        let _ = refusal(
            server
                .write_fixture_type(Parameters(write_type_args(
                    "P",
                    "fixture_type {".into(),
                    None,
                )))
                .await,
        );
        assert!(!root.join("rig").exists(), "nothing made");
        let _ = answer(
            server
                .write_fixture_type(Parameters(write_type_args("P", par("P", 1), None)))
                .await,
        );
        assert!(root.join("rig/types/p.fixture").is_file());
        assert!(
            !root.join("rig/venues").exists(),
            "a type save makes no venues dir"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_venue_renamed_by_write_venue_takes_its_profiles_along() {
        let (server, fixture) = server(&[("rig/venues/club.venue", &venue("Club", ""))]).await;
        let config = std::fs::read_to_string(&fixture.config_path).unwrap();
        let rig = "        directories:\n          fixture_types: rig/types";
        let naming = config.replacen(rig, &format!("        current_venue: Club\n{rig}"), 1);
        assert_ne!(naming, config);
        std::fs::write(&fixture.config_path, &naming).unwrap();

        let _ = answer(
            server
                .write_venue(Parameters(write_venue_args(
                    "Hall",
                    venue("Hall", ""),
                    Some("Club"),
                )))
                .await,
        );
        assert_eq!(
            read(&fixture.root, "rig/venues/hall.venue"),
            Some(venue("Hall", ""))
        );
        assert_eq!(
            std::fs::read_to_string(&fixture.config_path).unwrap(),
            naming.replace("current_venue: Club", "current_venue: Hall")
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn venue_tools_write_by_name_by_the_web_rules() {
        let (server, fixture) = server(&[
            ("rig/venues/tour/shared.light", SHARED),
            ("rig/venues/old.light", &venue("Old", "")),
            ("rig/venues/older.light", &venue("Older", "")),
        ])
        .await;
        let root = fixture.root.clone();

        // Create: at the canonical path.
        let wrote = answer(
            server
                .write_venue(Parameters(write_venue_args(
                    "Club (Main)",
                    venue("Club (Main)", ""),
                    None,
                )))
                .await,
        );
        assert!(
            wrote["path"]
                .as_str()
                .unwrap()
                .ends_with("rig/venues/club_main.venue")
        );
        assert_eq!(
            read(&root, "rig/venues/club_main.venue"),
            Some(venue("Club (Main)", ""))
        );
        // A taken name, or a body that is not this one venue, is refused.
        let taken = refusal(
            server
                .write_venue(Parameters(write_venue_args("OLD", venue("OLD", ""), None)))
                .await,
        );
        assert_eq!(taken, "old.light is taken by \"Old\"; choose another name");
        let other = refusal(
            server
                .write_venue(Parameters(write_venue_args("New", venue("Else", ""), None)))
                .await,
        );
        assert!(other.contains("declares no venue named \"New\""), "{other}");
        assert_eq!(read(&root, "rig/venues/new.venue"), None);

        // Edit: in place.
        let _ = answer(
            server
                .write_venue(Parameters(write_venue_args(
                    "Club (Main)",
                    venue("Club (Main)", "").replace("1:1", "1:1 tags [\"wash\"]"),
                    None,
                )))
                .await,
        );
        assert!(
            read(&root, "rig/venues/club_main.venue")
                .unwrap()
                .contains("wash")
        );

        // Patch: in place.
        let patched = answer(
            server
                .patch_venue(Parameters(patch_args(
                    "Club (Main)",
                    "\"wash\"",
                    "\"spot\"",
                )))
                .await,
        );
        assert!(patched["contents"].as_str().unwrap().contains("spot"));
        assert!(
            read(&root, "rig/venues/club_main.venue")
                .unwrap()
                .contains("spot")
        );

        // Rename: a canonical file moves to the new name's.
        let _ = answer(
            server
                .write_venue(Parameters(write_venue_args(
                    "Hall",
                    venue("Hall", ""),
                    Some("Club (Main)"),
                )))
                .await,
        );
        assert_eq!(read(&root, "rig/venues/club_main.venue"), None);
        assert_eq!(
            read(&root, "rig/venues/hall.venue"),
            Some(venue("Hall", ""))
        );

        // Read-only: refused with the web UI's message, and nothing changes.
        for result in [
            server
                .write_venue(Parameters(write_venue_args("A", venue("A", ""), None)))
                .await,
            server
                .patch_venue(Parameters(patch_args(
                    "A",
                    "{\n}",
                    "{\n  fixture \"X\" Par @ 1:1\n}",
                )))
                .await,
            server.delete_venue(Parameters(name_args("A"))).await,
        ] {
            assert_eq!(refusal(result), SHARED_REASON);
        }
        assert_eq!(
            read(&root, "rig/venues/tour/shared.light").as_deref(),
            Some(SHARED)
        );

        // A `.light` whose text needs the newer format moves to its stem's
        // `.venue`, written whole or patched.
        let _ = answer(
            server
                .write_venue(Parameters(write_venue_args(
                    "Old",
                    venue("Old", " mode \"8ch\""),
                    None,
                )))
                .await,
        );
        assert_eq!(read(&root, "rig/venues/old.light"), None);
        assert_eq!(
            read(&root, "rig/venues/old.venue"),
            Some(venue("Old", " mode \"8ch\""))
        );
        let _ = answer(
            server
                .patch_venue(Parameters(patch_args(
                    "Older",
                    " Par @",
                    " Par mode \"8ch\" @",
                )))
                .await,
        );
        assert_eq!(read(&root, "rig/venues/older.light"), None);
        assert!(
            read(&root, "rig/venues/older.venue")
                .unwrap()
                .contains("mode \"8ch\"")
        );

        // Delete: the venue's own file; a name no file declares is not found.
        let deleted = answer(server.delete_venue(Parameters(name_args("Hall"))).await);
        assert!(deleted["deleted"].as_str().unwrap().ends_with("hall.venue"));
        assert_eq!(read(&root, "rig/venues/hall.venue"), None);
        let missing = refusal(server.delete_venue(Parameters(name_args("Hall"))).await);
        assert_eq!(missing, "Venue not found: Hall");
        let missing = refusal(
            server
                .patch_venue(Parameters(patch_args("Nowhere", "a", "b")))
                .await,
        );
        assert_eq!(missing, "Venue not found: Nowhere");
        // The other host's directory was never touched.
        assert!(!root.join("other").exists());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn fixture_type_tools_write_by_name_by_the_web_rules() {
        let (server, fixture) = server(&[
            (
                "rig/types/pars.light",
                &format!("{}{}", par("P1", 1), par("P2", 1)),
            ),
            ("rig/types/old_par.light", &par("OldPar", 1)),
            ("rig/types/older_par.light", &par("OlderPar", 1)),
            (
                "rig/venues/club.venue",
                "venue \"club\" {\n  fixture \"A\" \"New Par\" @ 1:1\n}\n",
            ),
        ])
        .await;
        let root = fixture.root.clone();
        std::fs::create_dir_all(root.join("lighting/library")).unwrap();
        std::fs::write(
            root.join("lighting/library/synth.gdtf"),
            crate::testutil::lighting::synthetic_gdtf(),
        )
        .unwrap();

        let listed = answer(server.list_fixture_type_files().await);
        assert!(listed["dir"].as_str().unwrap().ends_with("rig/types"));
        assert_eq!(
            listed["files"],
            json!(["old_par.light", "older_par.light", "pars.light"]),
            "{listed}"
        );
        let p1 = listed["fixture_types"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "P1")
            .unwrap()
            .clone();
        assert_eq!(p1["editable"], false, "{listed}");
        let library = listed["library"][0]["name"].as_str().unwrap().to_string();
        assert_eq!(
            listed["library"][0]["archive"],
            "lighting/library/synth.gdtf"
        );

        // Create: at `<stem>.fixture`; a library GDTF's name is taken.
        let _ = answer(
            server
                .write_fixture_type(Parameters(write_type_args(
                    "New Par",
                    par("New Par", 1),
                    None,
                )))
                .await,
        );
        assert_eq!(
            read(&root, "rig/types/new_par.fixture"),
            Some(par("New Par", 1))
        );
        let taken = refusal(
            server
                .write_fixture_type(Parameters(write_type_args(
                    &library,
                    par(&library, 1),
                    None,
                )))
                .await,
        );
        assert!(taken.contains("GDTF library type"), "{taken}");

        // Edit and patch: in place.
        let _ = answer(
            server
                .write_fixture_type(Parameters(write_type_args(
                    "New Par",
                    par("New Par", 2),
                    None,
                )))
                .await,
        );
        let _ = answer(
            server
                .patch_fixture_type(Parameters(patch_args(
                    "New Par",
                    "channels: 2",
                    "channels: 3",
                )))
                .await,
        );
        assert_eq!(
            read(&root, "rig/types/new_par.fixture"),
            Some(par("New Par", 3))
        );

        // Rename: the file moves, and the venue using it is retyped.
        let renamed = answer(
            server
                .write_fixture_type(Parameters(write_type_args(
                    "Wash",
                    par("Wash", 3),
                    Some("New Par"),
                )))
                .await,
        );
        assert_eq!(renamed["rename"]["to"], "Wash", "{renamed}");
        assert_eq!(read(&root, "rig/types/new_par.fixture"), None);
        assert_eq!(read(&root, "rig/types/wash.fixture"), Some(par("Wash", 3)));
        let club = read(&root, "rig/venues/club.venue").unwrap();
        assert!(club.contains("Wash") && !club.contains("New Par"), "{club}");

        // Read-only: refused with the web UI's message.
        let reason = "Defined in pars.light alongside fixture type \"P2\"; edit that file by hand.";
        for result in [
            server
                .write_fixture_type(Parameters(write_type_args("P1", par("P1", 2), None)))
                .await,
            server
                .patch_fixture_type(Parameters(patch_args("P1", "channels: 1", "channels: 2")))
                .await,
            server
                .delete_fixture_type(Parameters(name_args("P1")))
                .await,
        ] {
            assert_eq!(refusal(result), reason);
        }

        // A `.light` whose text needs a `.fixture` moves to its stem's.
        let _ = answer(
            server
                .write_fixture_type(Parameters(write_type_args("OldPar", rich("OldPar"), None)))
                .await,
        );
        assert_eq!(read(&root, "rig/types/old_par.light"), None);
        assert_eq!(
            read(&root, "rig/types/old_par.fixture"),
            Some(rich("OldPar"))
        );
        let _ = answer(
            server
                .patch_fixture_type(Parameters(patch_args(
                    "OlderPar",
                    "  channels: 1\n  channel_map: { \"dimmer\": 1 }\n",
                    "  channel \"pan\" @ 1 fine 2 range -270deg..270deg\n",
                )))
                .await,
        );
        assert_eq!(read(&root, "rig/types/older_par.light"), None);
        assert_eq!(
            read(&root, "rig/types/older_par.fixture"),
            Some(rich("OlderPar"))
        );

        // Delete: the type's own file.
        let deleted = answer(
            server
                .delete_fixture_type(Parameters(name_args("Wash")))
                .await,
        );
        assert!(
            deleted["deleted"]
                .as_str()
                .unwrap()
                .ends_with("wash.fixture")
        );
        assert_eq!(read(&root, "rig/types/wash.fixture"), None);
        assert!(!root.join("other").exists());
    }
}

#[cfg(test)]
mod status_snapshot_tests {
    use crate::testutil::player::{assets_player_with_devices, no_devices};

    /// `status` says what its subscription wakes on: the lock, which every
    /// write tool is refused under, and the section loop, so a notification
    /// of either change does not read as the last one.
    #[tokio::test]
    async fn status_says_whether_the_player_is_locked_and_the_section_loop() {
        let player = assets_player_with_devices(no_devices()).unwrap();
        player.set_locked(true);
        let status = super::build_status_snapshot(&player).await.unwrap();
        assert_eq!(status["locked"], true, "{status}");
        assert!(status["section_loop"].is_null(), "{status}");
        assert_eq!(status["loop_state"]["state"], "idle", "{status}");

        player.set_locked(false);
        let status = super::build_status_snapshot(&player).await.unwrap();
        assert_eq!(status["locked"], false, "{status}");
    }
}
