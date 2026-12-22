# Command-Line Reference

`mtrack <command> --help` prints every option of a command. This page lists the commands and
where each is described in full.

## Running the player

| Command | What it does |
|---|---|
| `mtrack start [path]` | Starts the player on a project directory (or an `mtrack.yaml`), with the web UI on port 8080 (`--web-port`, `--web-address`, `--web-allowed-host` for a name it is reached by besides its addresses and hostname) and `--tui` for the terminal UI. See [Quick Start](../getting-started/quick-start.md). |
| `mtrack systemd [paths…]` | Prints a systemd unit for running on startup. See [Running on Startup](../deployment/systemd.md). |

## Controlling a running player

These talk to the player's gRPC server (`-H host:port`); see [gRPC Control](../interfaces/grpc.md).

| Command | What it does |
|---|---|
| `mtrack play [--from <time>]` | Plays the current song, optionally from a time. |
| `mtrack seek <time or section>` | Seeks within the current song. |
| `mtrack previous`, `mtrack next`, `mtrack stop` | Moves through the playlist, or stops. |
| `mtrack switch-to-playlist <name>` | Switches playlist. |
| `mtrack status [--json] [project]` | Prints the player's status, then where the rig stands with its deliveries (below). |
| `mtrack active-effects`, `mtrack cues` | Prints the running lighting effects, or the current song's cues. |

## Delivering a show

These work on a project (its directory or `mtrack.yaml`; the packaged player's `MTRACK_PATH`, else
the current directory, when left out), and ask the player running on it, if one is. Each takes
`--json`, and exits 0 done, 3 nothing to do, 4 refused, 75 try again. See
[Delivering a Show to a Rig](../deployment/delivering.md).

| Command | What it does |
|---|---|
| `mtrack arrivals [open]` | Says what has arrived in the arrivals folder; `open` links the project's files into it, ready to be copied over. |
| `mtrack take [--cancel] [--wait]` | Takes what has arrived, now or when the song playing ends; `--cancel` calls off a take that waits, `--wait` waits for it. |
| `mtrack undo` | Puts back what the last take replaced, with no network. |
| `mtrack use-set-aside <song>`, `mtrack use-rigs <song>` | Puts the arrival's set-aside copy of a song in place, or the rig's own back. |
| `mtrack pull --from <https-url\|dir> [--allow-older]` | Pulls a published show into the arrivals folder; run it again to carry on after it stops part-way. See [Publishing a Show for Rigs to Pull](../deployment/publishing.md). |
| `mtrack publish <project> <dir> [--version <n>] [--prune-keep <n>]` | Publishes a project into a folder, for rigs to pull. It takes its project as its first argument, and asks no player. See [Publishing a Show for Rigs to Pull](../deployment/publishing.md). |

## Checking a project and its hardware

| Command | What it does |
|---|---|
| `mtrack songs <path> [--init] [--config <project>]` | Lists and checks the songs under a directory. With `--config` (a project directory or its `mtrack.yaml`), light shows are read against the lighting layers that host's profile configures, else the defaults. See [Song Configuration](../configuration/song-config.md). |
| `mtrack playlist <songs> <playlist> [--config <project>]` | Checks a playlist against the songs, its shows read against the project's layers as for `songs`. |
| `mtrack verify <mtrack.yaml>` | Checks the songs against the player config (`--check`, `--hostname`): that each loads as the player loads it, light shows and all (`loads`; one that does not is an error, since the player skips it), that each track is mapped to an output (`track-mappings`), and that every ambient light show the profiles, playlists and playlist entries name loads (`ambient`; one that does not is an error, since nothing plays). |
| `mtrack devices`, `mtrack midi-devices` | Lists audio or MIDI devices. See [Discovering Devices](../getting-started/devices.md). |
| `mtrack test-audio <mtrack.yaml>` | Opens the configured audio device silently and confirms it streams. |
| `mtrack brightness-changes [project] [--hostname <name>]` | Lists the cues in a project's lighting shows whose brightness changes in the release that gave every fixture one brightness model (layered dimming, dimmer `replace`, colour with no dimmer, level with no colour). Run it before upgrading; it exits 0 either way. |
| `mtrack calibrate-triggers <device>` | Measures an audio input for trigger settings. See [Trigger Configuration](../configuration/triggers.md). |
| `mtrack verify-light-show <file> [--config <mtrack.yaml>]` | Checks a `.light` show, as its song plays it when a song beside it names it. See [Light Show Verification](../lighting/verification.md). |

## Lighting files

`import-gdtf`, `import-mvr` and `export-mvr` work on a project (`--project`: its directory or its
config file, default the current directory) and the lighting directories its config gives this
host's profile, as the player reads them, or the defaults when it names none; `--fixture-types-dir`
(and, for the MVR commands, `--venues-dir`) override them. The library is always the project's
`lighting/library/`
([Where the lighting files live](../lighting/configuration.md#where-the-lighting-files-live)).
`migrate` takes the project directory or config file as its argument instead
(`mtrack migrate [path]`, default the current directory).

### `mtrack import-gdtf`

```sh
mtrack import-gdtf fixture.gdtf --list-modes      # the modes and their footprints; writes nothing
mtrack import-gdtf fixture.gdtf                   # copy it into lighting/library/
mtrack import-gdtf fixture.gdtf --name "House Brick"
```

Copies a GDTF into `lighting/library/`, where it is a fixture type with all of its modes. A
fixture type has no mode: each venue fixture of it names its own (`mode "…"` on the fixture
line). `--name` gives the type a name other than the one in the file, which writes a small
record for it. See [GDTF fixture types](../lighting/configuration.md#gdtf-fixture-types).

### `mtrack import-mvr`

```sh
mtrack import-mvr venue.mvr                           # the plan; writes nothing
mtrack import-mvr venue.mvr --origin 0,-3500,0 --write
```

Seeds a `.venue` from an MVR (or merges a revised one into it), copying its GDTFs into the
library. `--name` names the venue. See
[Importing a venue's MVR](../lighting/configuration.md#importing-a-venues-mvr).

### `mtrack export-mvr`

```sh
mtrack export-mvr house                      # lighting/export/house.mvr
mtrack export-mvr house --output tour.mvr --layers-from-tags
```

Writes a venue as an MVR for a console or pre-viz tool, under `lighting/export/`.

### `mtrack migrate`

```sh
mtrack migrate              # what it would change; writes nothing
mtrack migrate --apply      # do it, backing up each file it overwrites to <file>.bak (or .bak-N)
```

Moves an old single-file `mtrack.yaml` onto the current layout: inline hardware profiles into
a profiles directory, the legacy playlist into a playlists directory, and legacy top-level
hardware settings out of the file once they live in profiles. For lighting, it
moves retired inline fixtures (a `fixtures:` map under `lighting`, which a config may no longer
carry) into a new venue, `lighting/venues/inline_migrated.venue` (`inline_migrated_2`, and so on,
when that name or file is taken), and clears them from the config. Make that venue current, or
copy its lines into yours, for the fixtures to light. It does not touch fixture
types, GDTFs or venues that already exist. Every file it overwrites (the config, a profile or
playlist file already there) is first copied to `<file>.bak`, or `<file>.bak-2` and so on when
an earlier backup has that name.
