# MCP Control

mtrack can expose its running player and project files to [Model Context
Protocol](https://modelcontextprotocol.io) (MCP) clients — such as Claude Desktop or Claude
Code — letting an AI assistant inspect playback, drive the player, and author configuration and
lighting shows on your behalf.

The MCP server is enabled by adding an `mcp` controller to the
[player configuration](../configuration/player-config.md). It runs over a Streamable HTTP
transport mounted at `/mcp` on its own listener, kept separate from the web UI so the two can be
enabled, disabled, and bound independently.

## Configuration

```yaml
controllers:
  - kind: mcp
    # Port to listen on. Defaults to 43237.
    port: 43237

    # Bind address. Defaults to 127.0.0.1 (localhost-only).
    # Set to 0.0.0.0 to expose the server on the network.
    bind_address: 127.0.0.1

    # Optional bearer token. When set, every request must carry an
    # `Authorization: Bearer <token>` header or it is rejected with HTTP 401.
    # Strongly recommended whenever bind_address is not localhost.
    # bearer_token: "your-secret-token"

    # Idle session timeout in seconds. A session whose inbound and outbound
    # traffic is quiet for this long is closed and its resources released.
    # Defaults to 14400 (4 hours). Set to null to disable eviction.
    # idle_session_timeout_secs: 14400

    # `Host` header values the server answers to, as DNS-rebinding
    # protection; each is a host or host:port. Unset, a localhost bind
    # accepts only localhost, 127.0.0.1 and ::1, and any other bind_address
    # accepts every Host (bearer_token is the access control there). An
    # empty list accepts every Host.
    # allowed_hosts: ["mtrack.local", "192.168.1.20:43237"]
```

The endpoint is then reachable at `http://<bind_address>:<port>/mcp`.

## Connecting a client

For a local client such as Claude Code, point it at the HTTP endpoint:

```
claude mcp add --transport http mtrack http://127.0.0.1:43237/mcp
```

If a `bearer_token` is configured, supply it as an `Authorization: Bearer <token>` header in your
client's MCP server settings.

The token is not served back: wherever the config is read (gRPC `GetConfig`, the web UI, the MCP
`get_config` tool), `bearer_token` reads `(hidden)`. Saving a config or profile with `(hidden)`
there keeps the token; to change it, write the new token, and to remove it, take the key out.

## What it exposes

### Tools

About 65 tools are available. They fall into a few groups:

- **Status & discovery** — current playback status, host/runtime info, and listings of songs,
  playlists, groups, venues, and fixture types. `status` also reports the
  [ambient light](../lighting/configuration.md#ambient-light) (`ambient: {mode, show, source, state}`,
  where `mode` is `auto`, `on` or `off`, `source` is whose settings the show plays (`profile`,
  `playlist` or `entry`; `null` with no show), and `state` is `pending` while its delay runs,
  `playing`, `off`, or `unavailable` when `on` has no show to play; `{available: false,
  reason}` when its state could not be read; `null` without a DMX engine) and a song about to [auto play](../getting-started/playlists.md#auto-play)
  (`auto_play: {song, starts_in_seconds}`, `null` when there is none). It says whether the
  player is locked (`locked`; see [Lock mode](#lock-mode)) and the section loop
  (`section_loop: {name, start_ms, end_ms}`, `null` when none is looping, and
  `loop_state: {state, section_name}`, where `state` is `idle`, `section_offered`, `loop_armed`,
  `looping` or `break_requested`).
- **Playback control** — play, stop, next/previous, play-from-a-time, play-a-named-song-from-a-time,
  seek within the current song (to a time or a named section), switch playlist, stop triggered
  samples, and section-loop control (loop a section, stop the loop, acknowledge the current
  section in reactive looping). `set_ambient_mode` sets the
  [ambient mode](../lighting/configuration.md#ambient-mode) (`{"mode": "on"}`), and
  `cancel_auto_play` calls off a song waiting to auto play, answering `cancelled: false` when
  none was.
- **Configuration editing** — read the full config and update the `audio`, `midi`, `dmx`, and
  `controllers` subsections, plus add / update / remove hardware profiles.
- **Song & playlist authoring** — read, write, and patch `song.yaml` and playlist files, plus
  detailed song metadata and beat-grid queries. A playlist write is checked as the player would
  load it: each entry's `fade_out`, `fade_in` and `auto_play`, and the playlist's `ambient`.
- **Lighting authoring** — read, write, validate, patch, and delete `.light` DSL files for songs,
  and venues and fixture types by name, by the web UI's rules: a new one is written to its own
  `<stem>.venue` or `<stem>.fixture`, an existing one only where its file is its alone (a shared,
  broken or doubly declared one is read-only, refused with the file and why), and `from` renames
  (a venue's rename also changes each profile whose `current_venue` names it).
  The listings give every file in the host's profile's directories, at any depth, with each
  name's owner, and `read_venue` / `read_fixture_type` read any of those files by path. List
  the lighting cues and active effects, and fetch a DSL reference primer. Manufacturer and
  venue files import through `list_gdtf_modes` / `import_gdtf` and `inspect_mvr` / `import_mvr`
  (and go back out through `export_mvr`),
  so an agent can fetch a GDTF or a venue's MVR, read its modes or pick the origin, and wire it in.
  `import_gdtf` takes the archive's path and an optional `name`, and nothing about modes: a GDTF
  in the library is a fixture type with all of its modes, and every venue fixture line of it
  names one (`mode "…"`), which `list_gdtf_modes` lists with footprints. `list_fixture_types`
  lists hand-written types with their channels and GDTF fixtures with their archive and modes,
  each with its `strobe_curve` (null when automatic) and the `strobe_curve_in_use`. A GDTF
  fixture's own settings (its record) are written with the fixture-type tools, in its `.fixture`
  file. Deleting a song's lighting file also removes its `lighting:` entry, so the song is never
  left with a dangling reference.
  `validate_lighting` returns each show's resolved cue timeline alongside the parse result, so
  "the cues land where I meant" can be checked without loading the show into the player, plus
  lint-level `warnings` for mistakes that are legal DSL but silently do nothing — an empty group,
  an effect past the end of the song, two `replace` effects stomping each other, a `tempo` block
  that drifts from the click track, a `strobe` on a group none of whose fixtures can strobe
  (`capability-gap`), and fixtures patched on a universe the active profile has no output for
  (`unconfigured-universe`). `list_venues` reports each venue's placed-fixture count, focus
  points and MVR provenance.
  `suggest_group_tags` takes a group name some song's show targets and, when the group finds
  no fixtures in the current venue, suggests which fixtures should carry which tags: the
  fixtures able to do what the shows ask of the group (move, colour, strobe, cells), the
  largest cluster by type and by where they hang (deck, low rig, truss; downstage to upstage,
  when the venue places them) as the `suggestion` with a structured `reason`, the rest as
  `others`, and, when nothing fits, the wants nothing in the venue meets. It is the same
  suggestion the web UI's Fit shows page offers, and it changes nothing.
- **Show comparison** — `diff_shows` reports what changed between two versions of a show: added,
  removed and changed effects by resolved time, plus the dark windows the revision opened and
  closed. It compares resolved effects rather than text, since identical cue text can land in
  different places when the tempo block changes.
- **Show analysis** — `analyze_show` reports where the rig goes dark, how long each group and
  layer is actually doing something, and which targeted groups resolve to no fixtures. Durations
  resolve through the tempo map and layer commands are honoured, so a `clear` that truncates a
  long effect shows up as the gap it creates rather than the duration the source claims.
- **Lighting state** — `evaluate_show` reports what the fixtures *would* be doing at any set of
  times, and `get_fixture_state` reports what they *are* doing right now. Both return per-fixture
  DMX values (0–255, including virtual-dimmer RGB scaling) alongside the effects running at each
  instant and the fixtures each one resolved to, in the same shape, so predicted and actual state
  can be compared directly. Movers report `pan`, `tilt` and their `_fine` bytes, aimed through
  the current venue's focus points; pixel fixtures report each cell's own channels under
  `cells`; a ganged channel's repeats on the wire (a bar's sections ganged to one colour) appear
  as `<channel>#2`, `<channel>#3`, .... `dark` ignores pan and tilt — where a head points is
  not light. `evaluate_show`
  needs no audio, no DMX output, and no real-time waiting, so a show can be verified without
  playing the song through the PA and the rig — and without perturbing playback if a song *is*
  running. A setting still moving when its effect ends or a cue cuts it (a zoom
  fading down, a head mid-move) evaluates where it got to at that instant; the live rig can hold
  it one output frame short of that (about 23 ms on a Pi, longer under load).

Every write and patch tool validates its input (YAML schema or `.light` DSL parse) **before** it
writes to disk, so a malformed edit is rejected rather than corrupting a project file.

### Lock mode

While the player is [locked](web-ui.md#lock-mode), every tool that writes config or project
files is refused before it runs: the `update_*` config tools, the profile tools, every `write_*`,
`patch_*` and `delete_*` tool, `import_gdtf`, `import_mvr` and `export_mvr`. The refusal is a
tool error (`isError: true`) whose text says the player is locked. Reads, validation,
`evaluate_show`, `analyze_show`, `diff_shows`, `inspect_mvr` and the playback controls work while
locked. Track gains set from the web UI's faders, gRPC or OSC still save to the active
profile while locked. mtrack starts locked, so unlock it from the web UI before an agent edits
the show. When the web UI cannot start, the player runs unlocked, since nothing else could
release the lock.

### A project paired with a hub

When the project is paired with the Nonchord hub (`mtrack hub`, built with the `hub` feature),
the same tools are refused whether the player is locked or not. A paired project is changed at
the hub, where each change waits to be reviewed and sent to the rig; one written here would stop
the rig's next pull. The tool error names the hub's project and says to change it through the
Nonchord MCP. Reads, validation, `evaluate_show`, `analyze_show`, `diff_shows` and the playback
controls stay open. A pairing file (`.mtrack-hub/rig.json`) that cannot be read refuses them too.

### Resources

Three resources can be subscribed to (via `resources/subscribe`) for live push updates:

- `mtrack://status` — a snapshot of player state, the same as the `status` tool's (active
  playlist, current song, playback position, whether the player is locked, the section loop).
- `mtrack://config` — the current configuration as YAML, plus a checksum.
- `mtrack://lighting/state` — live per-fixture DMX values, the effects running, and which effects
  drive each fixture. Notifications carry the payload, are coalesced to at most 10/second, and are
  only sent when the state actually changes, so an idle rig stays quiet.

## Security

There is no authentication unless you configure a `bearer_token`. The server binds to localhost by
default; if you change `bind_address` to expose it on a network, set a `bearer_token` so the surface
is not reachable unauthenticated. As with the other control interfaces, running mtrack on a wide-open
network is not advised — see [Service Hardening](../deployment/security.md).
