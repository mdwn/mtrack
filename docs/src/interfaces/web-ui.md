# Web UI

`mtrack` includes a web-based interface for controlling and monitoring the player from a browser.
The web UI is always available when running `mtrack start`, served on all interfaces at
port 8080 by default (`http://0.0.0.0:8080`).

Use `--web-port` and `--web-address` to customize:

```
$ mtrack start /path/to/project --web-port 8081 --web-address 127.0.0.1
```

The web UI answers to an IP address, `localhost`, and the machine's hostname: as the OS has it,
its first part, and its mDNS name (`<hostname>.local`, or `<hostname>-2.local` when avahi renames
a second machine of the same name). A request addressed by any other name is refused with `403`:
that is what keeps a web page on another site from reaching the player through DNS rebinding.
If you reach the player by a name of your own (an entry in the venue's DNS, say), allow it, once
for each name:

```
$ mtrack start /path/to/project --web-allowed-host mtrack.stage.lan
```

`--web-allowed-host '*'` answers to every name, which turns this protection off: do that only
on a network where no one else's browser is.

The UI is fully responsive — desktop layout above 720px, phone layout (slide-in drawer + sticky
mini-player) below — and supports both light and dark themes. Click the sun / moon button in
the top nav to cycle through **system → light → dark → system**; the choice is persisted to
`localStorage`.

## Lock Mode

mtrack starts in **locked mode** by default. When locked, all state-altering operations (song
edits, playlist changes, configuration updates, file uploads) are blocked. Save and delete
buttons across every editor become visibly disabled, with a tooltip explaining why. Playback
controls (play, stop, next, previous, playlist switching) always work regardless of lock state.

The lock holds on every control surface, not only the web UI. While locked, the gRPC config
and lighting write RPCs ([gRPC](grpc.md#lock-mode)) and the MCP tools that write config or project files
([MCP](mcp.md#lock-mode)) are refused too; reads and playback controls stay open on all of
them. Track gain faders are a performance control: a gain change still saves to the active
profile while locked. The lock is normally toggled from the web UI (a gRPC client or a paired phone can also do it, with
`SetLock`), so when the web UI cannot start (its address is invalid or its port is taken), mtrack
logs it and runs unlocked.

Toggle the lock from the lock icon in the top nav (or, on phone, from the mini-player). When
locked, a thin amber **LIVE — locked** stripe surfaces under the top nav as a constant
reminder. Unlocking from the topnav requires a confirmation dialog ("Unlock during a live
session?") so you can't fat-finger your way out of safe mode mid-show; locking is still one
click.

![Nav bar locked](../images/nav-locked.png)

![Nav bar unlocked](../images/nav-unlocked.png)

## Connection & Health Indicator

The dot at the right edge of the top nav reflects the worst-case state of all required
subsystems, polled every 5 seconds:

- **Green** — All required subsystems are connected.
- **Amber** — Something is initializing, or a controller is in error.
- **Red** — A required subsystem is not connected. Audio is always required; MIDI / DMX are
  required when the active profile has them configured. The current venue not loading is red
  too, and puts a banner on every page (see
  [When a venue does not load](../lighting/configuration.md#when-a-venue-does-not-load)).
- **Pulsing red** — The web UI's `Watch` stream from the player is down. The lighting editor also shows a
  yellow warning banner in this state.

Click the dot to jump to the [Status page](#status-page) for details and one-click "Configure →"
or "Fix →" actions on subsystems that need attention.

A thin progress bar along the bottom edge of the top nav shows elapsed and total playback
position while a song is playing, so you can tell where you are in the song without leaving the
page you're working on.

## Banners under the navigation

A few states that matter on every page show as a full-width line under the top nav until they
end:

- **The current venue did not load** (red): no fixture will light until the venue file is fixed.
  It names the venue and the reason, with a link to it (see
  [When a venue does not load](../lighting/configuration.md#when-a-venue-does-not-load)).
- **Test output is live** — a fixture test is sending to the lights, with the universe and
  addresses, a link to the fixture's page and **Stop** (see [Testing a fixture](../lighting/web-ui.md#testing-a-fixture)).
- **A version has arrived** — the first line of the dashboard's Arrivals card (below) while
  something has arrived, is arriving, or a take waits for the song to end; on any page but the
  dashboard it links there.
- **mtrack was updated** — the server now runs a newer web UI than this tab loaded, after an
  upgrade or restart. **Reload** loads it; the tab never reloads by itself, since you may be in
  the middle of an edit.

![The red banner when the current venue did not load, naming the fixture and the reason, with a
link to the venue](../images/banner-venue-failed.png)

![The banner while a fixture test is live: universe, addresses and fixture, with Open and
Stop](../images/banner-test-output.png)

![The notice that mtrack was updated, with Reload](../images/banner-ui-updated.png)

## Unsaved-Changes Guard

When you have unsaved edits in the Songs detail, Config, Playlists, or Lighting editors, the
**Save** button shifts to a primary (cyan) treatment with an "Unsaved" pill next to it.
Clicking a top-nav link or the back-link with unsaved changes asks you to confirm discarding
them; cancel restores the URL and your edits stay intact. Tab navigation
within the same editor (e.g. switching between Songs detail tabs) keeps the same component
mounted and does not prompt — your edits across tabs persist.

## Dashboard

The dashboard is the landing page, providing an at-a-glance view of the player state.

![Dashboard](../images/dashboard.png)

- **Arrivals card** — shown once the rig has taken a version or one has arrived in its
  arrivals folder ([Delivering a Show to a Rig](../deployment/delivering.md)): what the rig
  plays and what was changed on it, what has arrived and what a take would keep, with **Take**,
  **Not now** (puts the arrival away in this tab, and tells a paired rig's hub the rig stays where it is), **Cancel** while a take waits for the song to
  end, **Undo the take**, and the swaps of a set-aside song. Its sentences are the player's own,
  the same as the terminal UI's and `mtrack status`'s.
- **Playback card** — Play/stop/next/prev with a progress bar showing elapsed and total time
  (for a song with no audio, the total is when its last lighting effect ends).
  While a song waits out its playlist entry's [auto play](../getting-started/playlists.md#auto-play)
  gap, the card counts it down ("Opener starts in 2s"); Stop cancels it. While a looping song
  [ends over its fade-out](../getting-started/playlists.md#ending-a-looping-song) the card says
  so ("Walk-in loop is fading out (4s)"); Stop again cuts it. An **Ambient light**
  badge shows while the [ambient show](../lighting/configuration.md#ambient-light) plays, and
  **No ambient show** when the mode is On with none to play. With a DMX engine, an
  **Auto / On / Off** switch beside it sets the
  [ambient mode](../lighting/configuration.md#ambient-mode): On holds ambient up now, over any
  song; Off fades it out. Like the transport, it works while the player is locked.
  Under the song name a quiet line says what comes next and how it will arrive: "Next: Opener —
  starts by itself after 2s", "Next: The Slow One — waits for Play", or, while a looping song
  plays, "Next breaks the loop: fades out over 1 measure into Opener" (from the playlist's
  [transitions](../getting-started/playlists.md#transitions)). At the last song it reads "End of
  playlist".

  ![The playback card counting down to a song's auto play, with the Ambient light
  badge](../images/playback-auto-play.png)

  Displays the currently playing song name. The progress bar is clickable: click anywhere to
  seek — while playing everything (audio, MIDI, lighting) restarts in sync at that position;
  while stopped the position is remembered and used by the next Play (shown as a marker on the
  bar). When a song has defined sections (named, colored ranges of the song such as verse or chorus,
  edited on the [Timeline tab](#timeline-tab)), section chips appear — tinted with the section's
  color from the editor: clicking a section name seeks
  to its start, and the small loop button next to it arms a section loop. An active loop shows
  the section name and a "Stop Loop" button. Beat/measure position is displayed when the song has a beat grid (the
  detected beat and measure positions of its click track, or its tempo map), along with a visual metronome: one dot per beat of the current meter with
  the active beat highlighted, and a pulse that flashes on every beat while playing. When the
  song's metronome defines [accent levels](#metronome-feel) (per-beat loudness: silent, normal,
  half accent, accent), the dots and the pulse follow
  them — accents emphasized, half accents in amber, silent beats hollow and unflashed —
  otherwise the downbeat is accented. Pilot hints (timed on-screen cues, optionally with a spoken
  clip, edited on the [Timeline tab](#tempo-and-pilot-layers)) appear as markers on the progress bar, and
  upcoming hint labels are shown a few seconds ahead of their position. Hints that follow each other closely
  (e.g. a "bridge" label and its "3..2..1" countdown) stay visible together, with only the
  live one highlighted — while its sample plays, or briefly at the anchor for label-only
  hints.
- **Playlist selector** — Dropdown to switch between all available playlists. The current
  playlist's songs are listed below. Songs are clickable to jump directly to a song during
  playback.
- **Tracks** — Per-track waveform peak display for the current song. Each track row also has a gain slider
  (double-click resets to 0 dB) and an **M** mute button. Muting silences the track
  immediately without touching the fader value, so unmuting restores the exact gain you
  had — mute state is runtime-only and resets on player restart.
- **Stage view** — Interactive canvas with real-time RGB color rendering, glow effects, and
  strobe animation. When the current venue carries stage positions (a `.venue` file, seeded by an MVR import
  or written by hand), it is a top-down stage plot to scale: a meter grid, the
  audience at the bottom, stage-left on the right, the venue's focus points (named spots on the stage that cues can aim at) as pins, and — for
  each placed fixture — its beam, drawn in the color it is showing from the fixture to where the
  beam meets the deck (a dashed heading when it points up or level). A static fixture gets a beam
  too, out of its rest pose through its mounting, so the plot shows which way it is hung. Fixtures the venue has not placed
  wait in a tray along the bottom. On the dashboard the plot is a live view only; placing
  fixtures and editing focus points happens on the Lighting area's
  [Venues](../lighting/web-ui.md#venues) page, and the card's **Edit** button goes there. Without positions the view is
  a layout organized by tags (left, right, front, back), and dragging only rearranges the
  picture in this browser's localStorage. With a current venue the card has a **Plot | 3D**
  switch: **3D** shows the venue as a room, live, in place of the plot, without leaving the
  dashboard (see [Plot and 3D](../lighting/web-ui.md#plot-and-3d)). The dashboard does not remember the switch; a
  reload shows the plot. The **maximize** button beside it fills the browser window with the
  card until you press it again or press Escape; a playback bar along the bottom stands in for
  the transport the card covers.
- **Active effects** — Lists currently running lighting effects by name.
- **Log panel** — Streaming application logs with level filter pills
  (TRACE/DEBUG/INFO/WARN/ERROR), defaulting to INFO+. ERROR rows get a pink-tinted
  background and a left-edge stripe; WARN rows get the same treatment in amber, so they're
  hard to miss while scanning during a show. A line carries the details its event logged after
  the message, as the journal does: `Ambient light failed to load; none will play.
  show=/var/lib/mtrack/lighting/ambient.light err=...` says which file and why.

**Keyboard shortcuts** on the dashboard (inactive while a text field has focus): **Space**
starts or stops playback, **→** goes to the next song and **←** to the previous one.

## Song Browser

The song browser lists all songs in the repository, grouped by directory. Each song shows its
duration, track count, and badges for MIDI, lighting DSL, and MIDI DMX files. The currently
loaded song is marked with a pink left-edge stripe and a **Playing** or **Loaded** badge so
you can spot it at a glance while scrolling a long song list.

![Song browser](../images/song-browser.png)

### Creating Songs

Click **New Song** to create a song. Enter a name or path (e.g. `Artist/Song`) — nested
directories are created automatically. The song is created with an empty `song.yaml` that
you can then populate with tracks.

### Importing Songs

Click **Import from Filesystem** to browse the project directory (the directory containing
`mtrack.yaml`; the browser cannot go outside it) and import existing song directories.

- **Single import** — Navigate to a directory containing audio files, click "Use This Directory"
  to generate a `song.yaml` from the detected audio, MIDI, and lighting files.
- **Bulk import** — When viewing a directory with subdirectories, click "Import All
  Subdirectories" to import every subdirectory holding audio or MIDI files as a song.
  Subdirectories are scanned recursively, so nested structures (artist/album/song) are handled
  automatically. Directories that already have a song config are skipped.

![Bulk import results](../images/bulk-import-result.png)

### Deleting Songs

Hover over a song and click the X button to remove it from the song repository. This only deletes
`song.yaml` — audio, MIDI, and lighting files are preserved. The song is also removed from
any playlists that reference it.

A song that is currently playing cannot be deleted.

## Song Detail

Click a song to open its detail view with five tabs: Tracks, Samples, Timeline, Lighting and
Config. A **Loop Playback** checkbox above the tabs sets `loop_playback` for the song (see
[Song Looping](#whole-song-looping)). While it is on, **Loop crossfade** sets `loop_crossfade`
(e.g. `2measures`), and the tracks ticked under **Switch at the midpoint** go in
`loop_crossfade_cut`.

![Song detail](../images/song-detail.png)

### Tracks Tab

Edit track names, assign audio files, and upload new audio files via drag-and-drop or file
picker. When uploading a file that already exists, you'll be prompted to confirm the replacement.
The MIDI playback file is also configured here — pick from existing files, browse the project
directory, or upload a new `.mid` file. When a MIDI file is configured, a 16-channel toggle
grid (laid out eight to a row) lets you exclude specific channels from playback. Three preset chips above the grid —
**None / All / Drums only** — cover the common cases; "Drums only" excludes every channel
except 10 (the General MIDI drum channel) for the live-show pattern of mtrack running drums
while the band plays everything else.

Supported audio formats: WAV, FLAC, MP3, OGG, AAC, M4A/MP4, AIFF (`.aiff` or `.aif`).

### Samples Tab

Per-song [sample](../configuration/samples.md) definitions, stored under `samples:` in the
song's `song.yaml`. A sample defined here overrides the global sample of the same name for this
song only; with none defined the tab says so. Each sample has a file (typed, browsed in the
project directory, or uploaded), an output track or output channels, release behavior (play to
completion, stop, or fade), retrigger mode (cut or polyphonic), a voice limit, a fade time and
velocity handling (ignore, scale, or layers of velocity ranges). The same editor appears in
the [Config page](#samples) for the global samples.

### Timeline Tab

A canvas-based visual editor for the song's timeline: sections (e.g., verse, chorus, bridge),
the tempo map and pilot hints.
The timeline displays all track waveforms and beat grid measure lines. Sections can be:

- **Created** by dragging on empty space
- **Resized** by dragging edges — snapping to measure lines, or to individual beats once the
  zoom makes them distinct
- **Moved** by dragging the body, which keeps both boundaries' beat offsets
- **Edited** by tapping a section, which opens its dialog
- **Deleted** from that dialog

Zoom controls include +/-, Fit, and Ctrl+scroll wheel with anchor-point zooming. Measure label
density and snap granularity adapt to zoom level. The ruler carries two bands: measure numbers
along the top, the clock underneath.

The lanes below the timeline are the song's tracks. Generated ones are drawn too: the
metronome's click and the pilot cues are rendered from the same config the player synthesizes
them from, so a glance says whether a cue lands where you meant it to, without playing
anything. They are computed per request rather than cached, and the editor refetches after a
save, so they follow tempo and feel edits immediately.

![The click and pilot lanes rendered alongside the file tracks](../images/virtual-track-waveforms.png)

[Section looping](#section-looping) uses these sections during playback.

![Section editor](../images/song-sections.png)

#### Boundaries off the measure line

Real songs change parts mid-measure, so a section's bounds are not limited to measure lines.
`start_beat` / `end_beat` — 1-based within the boundary measure, fractional allowed, omitted
meaning the measure line — offset either end to any position on the beat grid (see
[song configuration](../configuration/song-config.md)). Seeking to a section and looping it
both follow the offsets; a section may even begin and end inside one measure. A beat stays
inside the measure that names it — the position after a 4/4 measure's last beat is the next
measure's downbeat, not a fifth beat — and both the drags and the capture buttons order the
two bounds by the time they resolve to rather than by their measure and beat numbers.

![A section starting and ending off the measure line](../images/section-beat-boundaries.png)

There are three ways to set one, none of which involve counting beats in your head: the
dialog's [position pickers](#positions-one-picker-everywhere), an edge drag once the zoom makes
beats distinct, and — when the song is the one loaded in the player — capturing the playhead.
Play up to the transition, pause, and press **Start here** or **End here**; the capture snaps
to the nearest half beat, and the buttons disable when they would invert the section.

#### The section dialog

Tapping a section opens a bottom sheet with everything drag editing cannot do precisely on a
phone: its name, its start and end — each on its own
[position picker](#positions-one-picker-everywhere) — and its color. Colors come from a
palette — new sections rotate through it automatically — and are stored as `sections[].color`
in `song.yaml`.

![Section dialog](../images/section-dialog.png)

The color follows the section out of the editor: the player's section chips are tinted to
match, so the part you are in is recognisable at a glance from across a stage.

![Section chips in the player](../images/player-section-chips.png)

#### Preview transport and the playhead

When the song being edited is the one loaded in the player, the editor grows a playhead — a
draggable line across every lane — plus play/pause and stop buttons and a readout of the
musical position, time, BPM and meter under it. Drag the line to seek, or use the arrow keys
for five-second jumps (the arrow keys work while the playhead has focus). You can audition a
boundary without switching to the player.

![Preview transport and playhead](../images/section-preview-transport.png)

#### Metronome

Under the timeline, the song's metronome panel routes and shapes its click. The tri-state at
the top — **Default / On / Off** — decides whether the song follows the player-wide default
(see [Metronome defaults](#metronome-defaults)) or overrides it:

- **Default** removes the song's `metronome:` block, so the song follows the player-wide default.
- **On** writes a `metronome:` block (with no `enabled` key), which turns the click on for this
  song whatever the default is.
- **Off** writes `enabled: false` in the block, keeping the block's other settings.

Below it: the track name the click is routed to, the click volume, presets, and the four click
sounds. Volume and sounds both start _inherited from player defaults_ rather than silenced or
pinned — tick the volume to trim this one song against the rest, and a sound left unchecked
stays the player's. A song only carries what it actually changes. Accents and
subdivisions are not here; they live on the tempo markers, since they change mid-song.

![The song's metronome panel](../images/song-metronome-panel.png)

#### Positions: one picker everywhere

Every position in these dialogs — a section's start and end, a tempo marker, a pilot hint — is
edited with the same control:

- A **three-measure ruler** you tap or drag along, one tick per beat and a shorter one per half.
  It follows the meter in effect, so a 3/4 measure draws three beats and is labelled with its
  signature. Holding a drag at either end walks the window along, beat by beat.
- A **transport row** above it: `◀◀ ◀` and `▶ ▶▶` step by measure and by beat, rolling over
  measure lines, and repeat when held. The readout between them can be tapped to type a position
  (`13.4.5`) or a time (`1:23.4`).
- A **beat / time toggle**. What it does depends on what the dialog can store. A pilot hint can
  keep an absolute time, so time mode decouples it: the cursor leaves the grid and the steps
  become 0.01/0.1/1 second. A section boundary or tempo change can only keep a beat, so there
  time is a unit — the ruler still snaps and the clock reads the time of the beat you are on.
- A **playhead capture** row, when the song is in the player: play up to the spot, pause, and
  take it. A hint takes the exact time when it is time-anchored, everything else takes the beat
  it lands on. A tempo change refuses a capture onto a beat another change already holds.

Everything readable sits above the ruler, which is the touch surface: on a phone your hand
covers the ticks and nothing else.

![A position picker in time mode, with the playhead marked](../images/position-picker-time.png)

The [section dialog](#the-section-dialog) above shows two of them, with the capture row.

#### Tempo and pilot layers

The timeline shows two DAW-style marker layers, the tempo layer above the section lane and the
pilot layer below it, so the song's tempo map and pilot hints can be authored against the same
beat grid:

- **Tempo layer** — one marker per tempo event (the starting `bpm`/`time_signature` plus each
  `change`). Clicking a marker opens the **tempo change** dialog to edit the measure/beat
  position, BPM (with a Tap helper), time signature, and an optional transition (snap, or ramp
  over a number of beats/measures). Clicking empty space adds a change at that measure.
- **Pilot layer** — one marker per voice hint. Clicking a marker opens the **pilot hint** dialog
  to edit the label, the position — anchored to a beat or to an absolute time, converted through
  the beat grid when you switch — and an optional audio clip; a hint with no clip is a visual cue
  only.

![Section timeline with tempo and pilot layers](../images/section-timeline-editor.png)

![Tempo change dialog](../images/section-timeline-tempo-dialog.png)

The base marker's dialog also imports: **Detect from MIDI** reads the map from the song's MIDI
file (or **Guess from beat grid**, which estimates one from the detected clicks, when the song
has no MIDI file), and **Import from _file_** appears for every light show that has its own
`tempo` block, which makes an existing show a useful seed for the song's map. Measure-anchored changes copy across as they are; time-anchored ones
snap to the nearest beat on the grid, and the dialog says how many were snapped and how many
had to be dropped — a lossy import is never silent. A show is also free to list its changes
in any order and to put two of them on one position, neither of which a song's `tempo:` block
accepts, so the import sorts them and keeps the last of any repeat — the one the show itself
was playing. Repeats it drops are reported like the rest. The reverse direction lives in
[the show's own tempo editor](#tempo-detection).

![The base tempo marker importing a light show's map](../images/tempo-import-dialog.png)

![Pilot hint dialog](../images/section-timeline-pilot-dialog.png)

#### Metronome feel

Tempo markers also carry the metronome's _feel_ — the accent pattern and the subdivision in
effect from that measure on. The base marker edits the song-level values; any later marker can
change either one, on its own or alongside a tempo change. Each marker's chip labels what it
changes, with the accent pattern drawn as a per-beat glyph and the subdivision as its note value
(`1/8`, `1/8t`, `son`, …).

![Tempo markers carrying accent patterns and subdivisions](../images/metronome-feel-timeline.png)

The dialog's accents and subdivision sections are individually toggleable. **Accents** are tapped
per beat, each tap cycling that beat one step — silent, normal, half accent, accent. **Subdivision**
is picked from note values relative to the meter's beat (in 4/4: quarter, eighths, triplets,
sixteenths, sextuplets), plus the son and rumba claves, which play their hit pattern over a
two-measure cycle.

![Base tempo marker with accent pads and the subdivision picker](../images/metronome-feel-dialog.png)

A change marker shows only the aspects it overrides; here a tempo change with an 8-beat transition
that also switches the feel to a son clave.

![Tempo change marker carrying a feel change](../images/metronome-feel-change-dialog.png)

While playing, the visual metronome on the [dashboard](#dashboard) mirrors the resolved
levels, so what you see matches what the click plays.

![Visual metronome showing accent, silent, half and normal beats](../images/metronome-visual-click.png)

### Lighting Tab

The lighting tab contains the **timeline editor** — a DAW-style visual editor for authoring
lighting cue shows. See [Timeline Editor](#timeline-editor) below.

Light show files (`.light`) can be added and removed directly from this tab. **+ DSL** prompts
for a name and creates an empty show; the tab has no picker for existing `.light` files. Adding or
removing files is deferred until Save, so navigating away without saving leaves the disk
untouched.

### Config Tab

Edit the raw `song.yaml` configuration directly. Song-specific notification audio overrides
are also configured here — these let you override profile-level notification sounds for
individual songs, with section names autocompleting from the song's defined sections.

### Saving

The **Save** button in the tab bar saves both the song configuration and any lighting file
changes. The button shows "Unsaved" when there are pending changes. Changes to the song's samples are
saved by the same button.

## Timeline Editor

The timeline editor provides a visual interface for creating and editing lighting shows,
with integrated playback preview.

![Timeline editor](../images/timeline-editor.png)

### Layout

- **Toolbar** — Transport controls, zoom, snap-to-grid, and add show/sequence buttons.
- **Time ruler** — Shows absolute timestamps and measure/beat grid (when tempo is defined).
  Click the ruler to set the play cursor position.
- **Waveform lane** — Reference waveform of the song's audio.
- **Show lanes** — Each show has three layer lanes (Foreground, Midground, Background) plus
  Commands and Sequences lanes. Effect blocks display their actual duration as block width and
  can be resized by dragging a right-edge handle. Sequence references are expanded inline,
  showing each iteration's effects at their correct timeline positions (visually distinct with
  dashed borders and pink tint).
- **Bottom panel** — Stage preview (left) and cue properties editor (right). The bottom panel
  is collapsible with a toggle button.

### Transport Controls

The toolbar includes a full transport:

| Button | Action                                        |
| ------ | --------------------------------------------- |
| ⏮     | Skip to start of timeline                     |
| ■      | Stop playback and reset cursor to start       |
| ▶ / ⏸  | Play from cursor / Pause (remembers position) |
| ⏭     | Skip to end of timeline                       |

**Keyboard shortcuts:**

- **Space** — Toggle play/pause
- **Home** — Skip to start (while stopped or paused)
- **End** — Skip to end (while stopped or paused)

The shortcuts apply while the timeline has focus and no text field does.

When you press **Play**, mtrack plays the song's audio with synchronized lighting effects.
The green playhead line animates across the timeline and all show lanes, and the stage
preview shows the real-time fixture output. If there are unsaved lighting changes, they
are auto-saved before playback starts.

Pressing **Pause** stops playback and remembers the playhead position — pressing Play again
resumes from that point. Pressing **Stop** resets the cursor to the beginning.

![Timeline during playback](../images/timeline-playing.png)

### Stage Preview

The bottom-left panel shows a compact stage visualization with real-time fixture RGB output,
glow effects, strobe animation, and active effect names. It draws the same picture as the
dashboard stage view: a stage plot with focus pins when the venue has positions, the tag layout
otherwise. Fixture positions are edited on the Lighting area's [Venues](../lighting/web-ui.md#venues) page; here, dragging only rearranges the tag layout.

### Editing Cues

- **Double-click** a layer lane (foreground/midground/background) to create a new effect
  at that position, assigned to the correct layer with a default `1measure` duration
  (when tempo is available).
- **Click** a cue block to select it and open its properties in the bottom-right panel.
- **Drag** a cue block to reposition it. When snap-to-grid is enabled, cues snap to
  beat or measure boundaries.
- **Resize** — Drag the right edge of an effect block to change its duration. Resizing
  snaps to the nearest beat or measure boundary (matching the snap resolution setting).
  Hold Ctrl/Cmd while releasing to bypass snap for free-form sizing. Durations prefer
  measure/beat units (e.g. `1measure`, `2beats`) when aligned to the tempo grid.
- **Delete** — Select a cue and use the delete button in the properties panel.

### Effect Properties

When a cue is selected, the properties panel shows its effects, commands, and sequences.
Each effect has:

- **Group** — A text field that suggests the venue's fixture groups; any group name can be
  typed.
- **Effect type** — Static, cycle, strobe, pulse, chase, dimmer, rainbow, move.
- **Parameters** — Type-specific controls (colors, speed, frequency, direction, etc.)
  with appropriate dropdowns for constrained values.
- **Layer & blend** — Layer assignment and blend mode for compositing effects.
- **Timing** — Fade up/hold/down times.

### Zoom and Navigation

- **+/- buttons** or **Ctrl+scroll** to zoom in/out. The view anchors on the center
  (toolbar buttons) or the mouse position (scroll wheel).
- **Click and drag** the ruler to pan.
- **Fit** button to fit the entire timeline in view.
- **Snap** toggle with beat, measure, or subdivision resolution (1/2, 1/4, 1/8, 1/16 beat)
  when tempo is defined.

### Tempo Detection

The tempo lane in the timeline shows the song's tempo map. Clicking it opens the tempo editor
with controls for BPM, time signature, start offset, and tempo changes.

- **Detect from MIDI** — When the song has a MIDI file, the tempo marker dialog can extract an authoritative
  tempo map directly from MIDI `SetTempo` and `TimeSignature` meta events. Consecutive
  monotonic BPM changes (ritardandos/accelerandos) are automatically collapsed. If the
  MIDI-predicted beat positions don't align well with click-track detections (RMSE > 15ms),
  a warning badge indicates the MIDI file may not match the recording.
- **Guess from beat grid** — When no MIDI file is available but the song has a click track,
  the button reads **Guess from beat grid** instead and estimates a tempo map from the detected
  beat grid. Results are displayed with
  an "estimated from beat grid" badge.
- **Copy from song timeline** — When the song already carries a tempo map of its own, the
  show can take it wholesale rather than being authored twice.

![A light show's tempo editor, with the song timeline as a source](../images/tempo-import-lighting.png)

### Sequences

Click **+ Sequence** in the toolbar to create a reusable cue sequence. Sequences appear
as chips in the detail area and can be edited in a modal with its own timeline. Reference
sequences from show cues to reuse patterns.

### Raw DSL Tab

Switch to the **Raw DSL** tab to edit the lighting DSL text directly. A **Validate** button
checks the syntax without saving. Switching back to the Timeline tab re-parses the DSL.

A save changes only what was edited: the lines an edit changed are written at the file's own
indent, and the rest of the file (its comments, blank lines and spacing) is kept as it was. Text
typed in the Raw DSL tab is saved as typed.

### Palette

Above the timeline, a collapsed **Palette** card edits each of the song's `.light` files'
[`palette { }`](../lighting/cueing.md#palettes) block: add a slot (a name and its default
colour), change its colour, rename it, or remove it. Renaming rewrites every `palette.<slot>`
the file writes; removing a slot that something still uses is refused, and the uses are listed.
A colour input in an effect or a sequence reference's colour argument then offers **Palette:
slot** beside **Custom color**, and a timeline block paints the colour of the slot its effect
uses.

Under the song's **Lighting** tab, **Palette overrides** lists every slot the song's shows
declare, with the show's default as a swatch and a picker that writes the song's `palette:`
(**Reset** removes the key). An override for a slot no show declares is kept and marked **Not
declared**. See [Palette overrides](../configuration/song-config.md#palette-overrides).

## Playlist Editor

The playlist editor provides a left panel for browsing, creating, and deleting playlists,
and a right panel for editing song order (reorder, add, remove) with a searchable
available-songs list. Each song has an **Auto play** box (and a gap once ticked), and the
playlist an **Ambient light** setting: the profile's, none, or its own. See
[Playlists](../getting-started/playlists.md#auto-play).

Each song's **Transitions** button opens a panel under it for its fade out and fade in: a length
(`3s`, `500ms`, `6beats`, `1measure`; empty for none), the curve, the song's tracks that do not
fade, and for the fade out how long the lights take to cross. Closed, the button sums the fades
up ("fade out 1 measure · fade in 4 beats"). The fade out applies only to loop breaks of a
looping song. A save the player would not load (a bad length or curve, or a track the song does
not have) is refused and nothing is written. See
[Transitions](../getting-started/playlists.md#transitions).

When any song in the playlist has a [palette](../lighting/cueing.md#palettes), a **Colors across
the set** strip sits above the song list: one column per song, in playing order, with a band for
each of the song's palette slots, painted in the colour it will play in (the show's default,
then the song's override, then this entry's). A set full of the same colour shows as a row of
matching columns. Click a column to open that entry's panel, where **Colors for this song**
has a picker for each of the song's slots; **Reset** drops an override. An override naming a
slot the song's shows do not declare is kept and marked **Not declared**. See
[Palette overrides](../getting-started/playlists.md#palette-overrides).

![The playlist editor: two songs set to auto play, one after a 2s gap, and the playlist's own
ambient show](../images/playlist-auto-play.png)

![Playlist editor](../images/playlist-editor.png)

Playlists are stored as individual YAML files in the `playlists/` directory. The `all_songs`
playlist is always present and auto-generated from the song repository.

Use the **Activate** button to switch the player to a playlist. This can also be done from
the dashboard's playlist dropdown.

## Lighting

The **Lighting** item in the top navigation holds everything about lights, as five tabbed pages
plus an import wizard. [Lighting in the Web UI](../lighting/web-ui.md) covers each page in
detail; [First Light](../lighting/first-light.md) is a walkthrough from a GDTF file to a show.

| Page | What it holds |
|---|---|
| Overview | The readiness checks: will your show reach the lights? |
| Fixture types | The kinds of fixture in your rig: GDTF files and hand-written types |
| Venues | Where fixtures sit, the stage plot and the 3D view; the MVR import and export |
| Groups | Logical groups and the current venue, for one hardware profile |
| Fit shows | Fit your shows to the venue and the rig: tags, focus points, outputs |

## Configuration Editor

The config editor lists hardware profiles (add one with **Add Profile**), followed by two
top-level sections that belong to the whole project rather than one profile: **Samples** and
**Metronome defaults**. Ctrl+S / Cmd+S saves the open profile.

Opening a profile shows its settings in tabs:

- **Audio** — Device selection, sample rate, format, buffer size, track mappings
- **MIDI** — Device selection, playback delay, beat clock
- **Lighting** — The DMX hardware: the olad port and universe mappings. Below it, a summary of
  the profile's current venue and group count, with an **Edit in Lighting** link. Fixture types,
  venues and groups are edited in the [Lighting area](../lighting/web-ui.md)
- **Triggers** — Audio and MIDI trigger inputs with [calibration](#calibrating-a-trigger-input)
- **Controllers** — gRPC, OSC, MIDI, and Bluetooth controller configuration. The MIDI controller
  section supports full editing of event mappings (play, prev, next, stop, all_songs, playlist)
  with optional section_ack, stop_section_loop, ambient_on, ambient_off, ambient_auto and
  cancel_auto_play events, plus Morningstar preset naming integration. The Bluetooth card sets
  the advertised name and, once the configuration is saved, opens the pairing window and lists
  and forgets paired phones ([Bluetooth Control](bluetooth.md#pairing-a-phone-from-the-web-ui))
- **Notifications** — Custom audio files for loop armed, break requested, loop exited, and
  section entering events, plus per-section-name overrides
- **Status Events** — MIDI events emitted on player state changes (off/idling/playing) for
  hardware LED feedback, plus optional auto-play events, sent in place of the idling events
  while an auto play waits to start its song

![Configuration editor](../images/config-editor.png)

Click a profile to open its settings with tabs for each subsystem:

![Profile editor](../images/config-editor-profile.png)

Changes are saved with optimistic concurrency (checksums) and trigger automatic hardware
reinitialization.

### Testing an audio device

The **Test** button beside the device picker opens the selected device with the settings
currently in the form, waits for its output callback to run, and closes it. It answers the
question the picker cannot: a device's name resolving proves it exists, not that the format
will be accepted or that a callback will ever fire.

It is silent. No audio is played — the device is handed zeroes and the liveness counter
confirms the callback ran — so it is safe to run with the PA up, which is the point. It takes
up to about two seconds.

The settings matter. A device that opens at one sample format and refuses another is the
failure this catches, so the result is cleared whenever a setting changes: it describes the
settings it was run with, not the device in general.

If the device you test is the one mtrack is already playing through, it is reported from its
live health rather than reopened — it would refuse a second open. Testing a *different* device
is rejected during playback, as with every other hardware change.

What it cannot prove is that sound reached the room. A device can accept every buffer and
produce nothing; this rules mtrack out, not the rig. The same check is available headless as
`mtrack test-audio <config>`, which exits non-zero when the device cannot stream.

### Calibrating a trigger input

Each audio trigger input on the Triggers tab has a **Calibrate** button that opens a wizard
beside it. Pick the input device, the channel and a duration, then **Start**:

1. **Measuring noise floor** — keep all pads silent while the countdown runs.
2. **Hit your trigger now** — play the pad for the rest of the duration, then **Stop**.
3. **Calibration Results** — the hits detected and the suggested threshold, gain, scan time,
   retrigger time and, when relevant, highpass, dynamic threshold and maximum hit amplitude.
   **Apply** copies them into the input; **Discard** throws them away. With no hits detected,
   the wizard says so and suggests stronger hits or a quieter setup.

### Samples

The Samples section edits the global sample definitions (`samples:` in `mtrack.yaml`, or the
file named by `samples_file`; when the samples come from a separate file, a banner names the
file, there is no Save button and you edit the file directly). It also holds **Max Sample Voices** (default 32).
Add a sample, give it a file and optionally an output track or channels, release behavior,
retrigger mode, voice limit, fade time and velocity handling; **Save Samples** writes it.
See [Samples](../configuration/samples.md) for what each setting does. A song can override
a sample by name from its [Samples tab](#samples-tab).

### Metronome defaults

With a dozen songs, click levels and sounds are a player decision rather than a per-song one.
The Metronome section edits the `metronome:` block of `mtrack.yaml`: a master click volume
over the whole mix, the four click roles (accent, half, normal, sub) with volume, frequency
and an optional sample file each, four presets to start from, and a checkbox that turns the
click on by default for every song with a tempo map. Each sound previews in the browser — the speaker button synthesizes the same
envelope the player uses, so you can audition without routing audio.

Songs inherit all of it and override only what they set; see
[the song's metronome panel](#metronome).

![Player-wide metronome defaults](../images/config-metronome.png)

## Song Looping

mtrack supports two levels of looping:

### Whole-Song Looping

Songs with `loop_playback: true` in their `song.yaml` loop indefinitely. Audio crossfades
seamlessly at loop boundaries (a 10 ms crossfade), MIDI restarts from the beginning, and
lighting/DMX timelines reset cleanly. During a looping song, pressing Play or Next breaks out
of the loop, advances the playlist, and auto-plays the next song. Next on the last song, or
Stop when its playlist entry has a `fade_out`, ends it instead (see
[Ending a looping song](../getting-started/playlists.md#ending-a-looping-song)).

With `loop_crossfade` set, consecutive passes overlap instead: the audio, lights and MIDI cross
from one pass to the next over seconds or measures. See
[Long crossfades](../configuration/song-config.md#long-crossfades).

### Section Looping

Named sections (defined by measure — and optionally beat — ranges in the Timeline tab or
`song.yaml`) can be looped
during playback. Activate a section loop from the dashboard's section buttons, or via gRPC
(`LoopSection`/`StopSectionLoop`, see the [RPC table](grpc.md#rpcs)) or MIDI controller events
(`section_ack`, `stop_section_loop`).

When a section loop is active:

- Audio crossfades at section boundaries (a 10 ms crossfade)
- MIDI restarts from the section start with hard cut
- DMX/lighting timelines reset to the section's start time
- A confirmation tone plays on the outputs mapped to the reserved track name `mtrack:looping` in
  the profile's track mappings (see [Hardware Profiles](../configuration/hardware-profiles.md))
- Next/Prev navigation is allowed during looping
- In a looping song, the section loop comes first, even in one with `loop_crossfade`: the song's
  own loop waits until the section loop is broken

Section activation is rejected if playback has already passed the section end.

## Status Page

The status page shows build information and hardware subsystem status in a two-column grid
layout:

- **Audio, MIDI, DMX, Trigger** — Each shows "connected", "initializing", "failed",
  "not connected" or "not configured", with the device name when connected. Audio can also show
  "Open, but not playing out" (the stream is open but stalled) or "Reconnecting to the
  interface" (it is recovering). "Failed" means
  initialization gave up and needs attention. Subsystems that aren't currently
  connected get a **Configure →** or **Fix →** pill that deep-links to the relevant section
  in the config editor for the active profile.
- **Controllers** — Per-controller status (running / error) with a Restart button.
- **Profile** — The matched hostname and active profile name.

The page is live: the player sends its status when the page opens and again whenever it changes
(within about a second), and the page says "Updating live" while it does. If the stream is lost
it says how long ago the status it still shows was current. **Refresh** opens the stream again,
which sends the status as it is now. The top nav
health dot reflects the worst-case state of all required subsystems on this page (see
[Connection & Health Indicator](#connection--health-indicator)).

![Status page](../images/status-page.png)

## Phone Layout

Below 720px viewport width, the UI swaps in phone-friendly chrome:

- The top nav's tabs collapse behind a **hamburger drawer** (slide-in from the left). Tab and Shift-Tab cycle focus inside the drawer; Esc and a backdrop click close it.
- A sticky bottom **mini-player** with prev / play / next, a song title that taps through to
  the Dashboard, and a lock toggle stays visible across all pages.
- The Songs detail tab bar scrolls horizontally with a fade on the right edge, and the Lighting tab swaps the timeline editor
  (which needs at least ~1000px to be usable) for a read-only summary listing tempo, show
  and sequence cue counts, and the distinct effect types in the song.
- Editing the Lighting timeline is desktop-only by design. Use a laptop or tablet in
  landscape for cue authoring.

## Directory Structure Requirements

The web UI's management features (song editing, file uploads, lighting file editing, playlist
management, bulk import) expect all project files to live under a single project root directory
— the directory containing `mtrack.yaml`. All file paths in the UI are resolved relative to
this root, and path traversal outside it is blocked.

If your `mtrack.yaml` references files outside the project root (e.g. absolute paths to songs
on a different mount, or a `songs` directory on a separate drive), the web UI will not be able
to manage those files. Songs discovered from external paths will appear in the song list and
play correctly, but editing, uploading, and lighting file management will only work for files
under the project root.

mtrack must have **write access** to the project root and its contents for management features
to work. Read-only filesystems will allow playback but not song creation, file uploads, or
configuration changes from the web UI.

## The web UI's API

The web UI has no REST API: nothing is served under `/api`. Every call it makes is gRPC-Web on
the web port, the same services, behind the same lock, as native gRPC on the gRPC port.
Playback control uses gRPC-Web (PlayerService), and so do the playlists, the song list, the lock toggle and the
config store with its profiles (see [gRPC](grpc.md)), and the samples, the metronome defaults, the
profile files, the device lists, the audio device test, the trigger calibration, the controller
restart, and a song's config, files, waveform and tempo guess with the browsing and importing of
songs, which are `ConfigService` calls; the light show files with their validation and evaluation, the
Lighting overview's readiness checks, the Fit shows page, the groups a cue can target, the
fixture test, the fixture types with their GDTF details and settings, and the venues with the MVR
export's summary and keep, and the GDTF and MVR imports, which are `LightingService` calls; and so does everything the page watches: the `Watch` stream
carries the playback status, log lines, the waveform, show reload notices and the build, hardware
and controller status (one stream per tab), and the light view (the stage plot and 3D) reads the
`WatchStage` stream, opened when a page first shows the stage (see [gRPC](grpc.md)). There is no
websocket, and no `/api/status`: the player's status is the `hardware` event of `Watch`.

What is left of HTTP is bytes. A file the page sends (a track, a sample, a GDTF, an MVR) is
announced with `BeginUpload`, sent as the body of `PUT /uploads/{id}` on the web server, and used
by the call that takes it (`AddTrackFiles`, `AddSampleFile`, `ImportGdtf`, `InspectMvr`,
`ImportMvr`); an MVR export is staged by `ExportMvr` and fetched with `GET /downloads/{id}`,
which the browser saves; and the 3D models and thumbnails are `GET /lighting-assets/...`. Beside the page itself, those
three are the only HTTP the web server answers, and none of them is checked against the lock: an
upload or download id was issued by a call that was, and the assets are a read.
The upload and download paths are served by the web port only, not the gRPC port (see
[gRPC](grpc.md#files)). A reverse proxy in front of the web UI must let a request body through
at the size of the file (for nginx, `client_max_body_size 0;` for `/uploads/`).

A reverse proxy in front of the web UI must pass streamed responses without buffering them
(for nginx, `proxy_buffering off;` for these paths), or the live feeds stall.

To check that a player is up from a script, fetch the page (`curl -sf http://host:8080/`), or use
the standard gRPC health service (`grpc.health.v1.Health`) on either gRPC port.

The gRPC calls that write refuse with `FAILED_PRECONDITION` when the player is in lock mode
(there is no other way to write). So do the announcements of files to send
(`BeginUpload`), except that of an MVR to inspect; the `PUT` of the bytes of an upload that was
announced is not checked again. These always work: read calls, playback control, the lock toggle
(`SetLock`), playlist activation (`SwitchToPlaylist`), the light show validation
(`ValidateLightShow`), the controller restart (`RestartControllers`), and the lighting calls that
only compute or inspect and write nothing (preview evaluation, `EvaluateSongLighting`, MVR
inspection, `InspectMvr`, and staging an MVR export for download, `ExportMvr`). Releasing a fixture test
(`StopFixtureTest`) also works, since it only returns the lights to the
show. Opening the Bluetooth pairing window and forgetting a paired phone are refused, since they
change who may control the player.
