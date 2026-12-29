# Song Configuration (YAML)

> **Note:** This page documents the YAML format for song definitions. For most users, the web
> UI is the easiest way to create and manage songs.
> See [Importing Songs](../getting-started/importing-songs.md).

## Song Repository

The song repository is a location on disk that houses your backing tracks, MIDI files, and song
definitions. mtrack walks the repository recursively and tries every `.yaml`/`.yml` file as a
song definition, skipping files whose `kind` is something else (a `kind: playlist` file, for
example). A song is usually `song.yaml` in its own directory, but `<name>.yaml` next to the
audio works too. Songs can be organized in any directory structure — flat, by artist, by album,
or any other scheme. Paths inside a song definition are relative to the directory holding it.

A file with `kind: song` that fails to load is reported as an error in the web UI; a file with no
`kind` that fails to load is skipped silently.

The repository path is configured via the `songs` field in `mtrack.yaml`. For zero-config
startup (no existing `mtrack.yaml`), it defaults to `.` (the project root directory).

## Songs

A song comprises of:

- One or more audio files.
- An optional MIDI file.
- One or more light shows (using `.light` DSL files, or MIDI files interpreted as DMX).
- A song definition (`song.yaml`).

The audio files do not need to share a sample rate, format or length: each track is decoded and
resampled to the audio device's sample rate, format and bit depth on its own (the algorithm is
the profile's `audio.resampler`). mtrack plays until the last audio (or MIDI) file is complete.

Supported audio formats: WAV, FLAC, MP3, OGG, AAC/M4A, AIFF.

## song.yaml Format

```yaml
# Identifies this file as a song configuration.
kind: song

# The name of the song. This name is primarily used when constructing
# playlists for mtrack.
name: The Song Name

# An optional MIDI event to emit when the song is selected on the
# playlist. This will occur even if the song is not playing. This is
# useful to trigger events on a remote device, such as a MIDI controller.
midi_event:
  type: program_change
  channel: 16
  program: 3

# Light shows written in the lighting DSL (.light files). They reference the logical
# groups of the active profile's lighting configuration. See the Lighting chapter.
lighting:
  - file: lighting/main_show.light
  - file: lighting/outro.light

# (Optional) Recolour the palette slots the song's .light files declare, without editing
# the shows. A slot is named alone, and takes any colour the lighting DSL reads: "#2040ff",
# rgb(32, 64, 255), cmy(0%, 25%, 20%) or a name. A slot not named keeps the show's colour. See "Palettes" in
# the Lighting chapter.
palette:
  primary: "#2040ff"
  secondary: cyan

# MIDI files interpreted as DMX (the MIDI-based DMX path). Each entry names the
# universe (as in the profile's dmx.universes), the file, and optionally the MIDI
# channels to read lighting data from (all channels when omitted). See MIDI-Based DMX.
light_shows:
  - universe_name: light-show
    dmx_file: Song Automation.mid
    midi_channels:
      - 15

# An optional MIDI playback configuration.
midi_playback:
  file: Song Automation.mid

  # MIDI channels from the MIDI file to exclude.
  exclude_midi_channels:
    - 15

# The tracks associated with this song.
tracks:
  - name: click
    file: click.wav
  - name: cue
    file: /mnt/song-storage/cue.wav
  - name: backing-track-l
    file: Backing Tracks.wav
    file_channel: 1
  - name: backing-track-r
    file: Backing Tracks.wav
    file_channel: 2
  - name: keys
    file: Keys.wav
    file_channel: 1

# A song does not need tracks. One with no audio plays until its last section ends or
# its last lighting effect does (counting any `clear`), whichever is later. Sections
# count only with a `tempo:`. A `metronome:` that is routed clicks for that whole time,
# so a new song can be rehearsed from its tempo and sections alone.

# (Optional) Loop the song indefinitely. Audio crossfades seamlessly at loop
# boundaries. Press Play or Next to break out and advance the playlist.
loop_playback: true

# (Optional) Overlap consecutive passes of a looping song: each pass starts this
# long before the last ends, and the audio, lights and MIDI cross over the
# overlap. 6s, 1.5s, 500ms, 2m (minutes), 8beats or 2measures; beats and
# measures count back from the end of the song. See "Song Looping" below.
loop_crossfade: 2measures

# (Optional) Tracks that switch over at the crossfade's midpoint instead of
# fading, so a click or cue track is never heard twice.
loop_crossfade_cut: [click]

# (Optional) The song's tempo map. When present, this is the canonical source
# of the beat grid — it takes precedence over click track analysis. BPM is in
# quarter notes per minute.
tempo:
  bpm: 118
  time_signature: 4/4
  # Seconds of lead-in before measure 1 beat 1 (optional).
  start: 0.35
  # Tempo and/or time signature changes at measure positions (optional).
  changes:
    - measure: 33
      bpm: 126
      # Ramp gradually over 2 measures; omit `transition` for an instant change.
      transition: { measures: 2 }
    - measure: 65
      bpm: 96
      time_signature: 6/8

# (Optional) A generated metronome click track, derived from the beat grid
# (tempo map or click analysis). It appears as a virtual output track —
# route it via track_mappings in the profile like any other track. All keys
# are described under Metronome below.
metronome:
  track: metronome # output track name (default "metronome")
  accent: [3, 2, 2] # optional accent grouping within a measure
  sounds: # optional; synthesized clicks by default
    accent: { freq: 1600, volume: 1.0 }
    normal: { file: clicks/lo.wav }

# (Optional) Samples and MIDI triggers for this song only, loaded over the
# player-wide ones when the song is selected or played. See Samples.
samples:
  kick:
    file: samples/kick.wav
    output_channels: [3, 4]
sample_triggers:
  - trigger: { type: note_on, channel: 10, key: 60 }
    sample: kick

# (Optional) Voice pilot hints: labeled cues at song positions, each with an
# optional short audio sample rendered onto a virtual "pilot" track.
pilot:
  track: pilot
  hints:
    - at: { measure: 25 }
      label: "bridge in 3..2..1"
      file: hints/bridge.wav
    - at: { time: 84.2 }
      label: "solo"

# (Optional) Named sections defined by measure boundaries. Used for section
# looping during playback. Measure numbers are 1-indexed; end_measure is exclusive.
sections:
  - name: verse
    start_measure: 1
    end_measure: 17
  - name: chorus
    start_measure: 17
    end_measure: 25
  - name: bridge
    start_measure: 33
    end_measure: 41

# (Optional) Per-song notification audio overrides. These override the
# profile-level notification sounds for this song only.
notification_audio:
  loop_armed: notifications/loop-armed.wav
  break_requested: notifications/break.wav
  loop_exited: notifications/exit.wav
  section_entering: notifications/section.wav
  # Per-section-name overrides:
  sections:
    chorus: notifications/chorus-entering.wav
    bridge: notifications/bridge-entering.wav
```

## Palette Overrides

A `.light` file can name its colours in a [`palette { }` block](../lighting/cueing.md#palettes).
A song's `palette:` recolours those slots for the song: each key is a slot, each value a colour
(`"#2040ff"`, `rgb(32, 64, 255)`, `cmy(0%, 25%, 20%)` or `cmyk(...)`, or a colour name; quote a hex colour, since a bare `#` starts a
comment). It is mostly for trying a look without touching the show; a [playlist
entry](../getting-started/playlists.md#palette-overrides) can recolour the song for one playlist.

- A colour that does not read is an error naming its slot, and the song is not loaded; the web
  UI refuses to save it.
- A slot that none of the song's shows declares is a warning, not an error: it is logged, and
  the Lighting overview lists it for the song (`palette-override-unknown-slot`). It changes
  nothing.
- A slot is named by its name alone, so it recolours that slot in every `.light` file of the
  song that declares it.
- The colours are decided as the song starts. Editing the song file while it plays changes
  them from the next start.

## Directory Structure

Songs can be organized in any directory structure. mtrack recursively scans for YAML song
definitions:

```
songs/
├── Song One/
│   ├── song.yaml
│   ├── click.wav
│   └── backing.flac
├── Artist/
│   ├── Album/
│   │   ├── Song Two/
│   │   │   ├── song.yaml
│   │   │   └── tracks.wav
│   │   └── Song Three/
│   │       ├── song.yaml
│   │       └── tracks.wav
│   └── Single/
│       ├── song.yaml
│       └── audio.mp3
└── Covers/
    └── Cover Song/
        ├── song.yaml
        └── audio.wav
```

## Song Looping

Setting `loop_playback: true` causes the song to loop indefinitely when it reaches the end:

- **Audio** crossfades at loop boundaries (10 ms linear fade)
- **MIDI** restarts from the beginning
- **Lighting/DMX** timelines reset cleanly

During a looping song, pressing Play or Next breaks out of the loop, advances the playlist,
and auto-plays the next song. Stop cancels everything as usual.

### Long crossfades

For an interlude or bed that should wash from its end back into its start, set
`loop_crossfade`. Each pass then starts that long before the last ends, and the two overlap:

```yaml
loop_playback: true
loop_crossfade: 2measures
loop_crossfade_cut: [click, cues]
```

- **Length**: `6s`, `500ms`, `8beats` or `2measures`. Beats and measures need a beat grid (a
  `tempo:` block or a click track) and count back from the end of the song, through any tempo
  or meter changes. It can be at most half the song, so no more than two passes overlap.
- **Audio** fades over the whole overlap on an equal-power curve, so the level holds through
  the middle. Tracks in `loop_crossfade_cut` instead switch over at the midpoint with the
  short 10 ms crossfade: a click heard twice for several seconds is no use to anyone.
- **Lights** cross over the overlap as a console crosses cues. The outgoing pass keeps playing
  -- including any cues still to come in it -- while the incoming one starts from the top, and
  each frame blends the two channel by channel: intensity and colour fade; pan and tilt fade,
  but a mover only one pass drives holds its position; discrete channels (strobe, gobo,
  prism, anything else whose in-between values are other settings) switch at the midpoint.
- **MIDI** from both passes plays through the overlap, in time order. Something sent at the
  top of the song, such as a program change, lands mid-crossfade, so keep those out of songs
  that loop this way.
- **MIDI DMX** restarts with the new pass rather than crossing.
- The playhead restarts with each new pass, which arrives a pass's length less the
  crossfade after the last. Playback started inside the overlap starts the next pass at once.
- Sections loop in a song with `loop_crossfade` as in any other, and are offered for reactive
  looping. An armed section always comes first: one reaching into the crossfade, or ending on
  the song's end, goes round on its own short seam, and no pass starts under it. Once its loop
  is broken the song goes round as a whole again, the next pass starting where playback then
  is -- at once, over what is left of the crossfade, if it is already inside it.

At a steady tempo, with the crossfade in whole beats or measures and a song whose audio is a
whole number of beats long, the new pass's beats fall on the old pass's, so the overlap stays in
time. Pressing
Play or Next during the overlap breaks out of the loop as usual, fading both passes out at
once.

To have a looping song fade out under the next one when Play, Next or Previous breaks its loop,
set a `fade_out` in the playlist: see [Transitions](../getting-started/playlists.md#transitions).

## Tempo Map

The optional `tempo:` block describes the song's tempo and meter explicitly. When present it
is the canonical source of the song's beat grid, used for section resolution, the beat/measure
display, pilot hints and metronome generation — taking precedence over click track analysis.
It also drives the [MIDI beat clock](player-config.md) when that is on, unless the song's MIDI
file has tempo events of its own, which come first.

```yaml
tempo:
  bpm: 152 # quarter notes per minute
  time_signature: 7/8 # odd meters welcome; the grid gets one beat per eighth
  start: 0.2 # optional lead-in seconds before measure 1 beat 1
  changes: # optional tempo/time-signature changes
    - measure: 33
      bpm: 126
      transition: { measures: 2 } # linear ramp; or { beats: 4 }; omit to snap
    - measure: 65
      time_signature: 6/8
```

- `bpm` — Initial tempo in quarter-note beats per minute (required)
- `time_signature` — Initial meter as `numerator/denominator` (default `4/4`)
- `start` — Offset in seconds of the first downbeat within the audio (default 0)
- `changes` — List of changes in ascending measure order. Each entry names a `measure`
  (1-indexed, with an optional fractional `beat`, default 1) and provides a new `bpm` and/or
  `time_signature`. An optional `transition` ramps the tempo linearly over `{ beats: N }` or
  `{ measures: N }`; without it the change is instant. The ramp spans exactly N beats (or the
  beats in N measures), as a DAW renders it, so it ends on its bar and the changes after it land
  on theirs.

**Two beat units.** Inside the `tempo:` block, `bpm`, `changes[].beat` and
`transition.beats` are all in **quarter notes**, the same unit as the lighting DSL's `tempo {}`
block: a `beat: 2` change in 7/8 lands one quarter note (two eighths) after the downbeat.
Everywhere else in `song.yaml` — section `start_beat`/`end_beat`, pilot hint `beat`, and the
metronome's `accent`/`accents` patterns — a beat is one **grid beat**, one per numerator unit
of the meter, so a 7/8 measure holds seven of them and beat 3 is the third eighth. The
generated beat grid clicks one beat per denominator note, matching how a metronome would count
it.

A tempo map can be added in the web UI's Timeline tab, including a one-click "detect" that
prefills it from the song's MIDI file or an analyzed click track.

A DSL light show without a `tempo {}` block of its own uses the song's tempo map for
measure-based cues and beat-based effect parameters.

## Metronome

The optional `metronome:` block generates a click track from the song's beat grid — no click
audio file needed. It replaces external metronome tools: the clicks always stay locked to the
song (including seeks and section loops), follow tempo changes and odd meters from the tempo
map, and route anywhere.

```yaml
metronome:
  enabled: true # optional; omit to enable, false to switch off and keep the settings
  track: metronome # the output track name (default "metronome")
  accent: [3, 2, 2] # optional accent grouping (7/8: accents on beats 1, 4, 6)
  # accents: [3, 1, 1, 2, 1, 1, 1] # or one level per beat: 0 silent, 1 normal, 2 half, 3 accent
  subdivision: 2 # optional ticks per beat (1-12, default 1), or a clave: son / rumba
  changes: # optional changes of feel, each in effect until the next
    - measure: 33
      accents: [3, 1, 2, 1]
      subdivision: 3
  volume: 1.2 # optional master level (0.0-2.0); omit to follow the player
  sounds:
    accent: { freq: 1600, volume: 1.0 } # synthesized click, or:
    normal: { file: clicks/lo.wav } # a sample file (relative to the song dir)
    half: { freq: 1400, volume: 0.9 } # half-accent clicks (level 2)
    sub: { freq: 1000, volume: 0.45 } # subdivision and clave ticks
```

- `enabled` is a tri-state switch. A `metronome:` block without it enables the click. A song
  with no `metronome:` block at all follows the player-wide `metronome.enabled` default in
  `mtrack.yaml`, which gives every song with a `tempo:` block a default metronome;
  `enabled: false` switches the click off while keeping the rest of the block in the file.
- The metronome is a **virtual track**: add its track name (`track`, default `metronome`) to
  the profile's `track_mappings` to route it (e.g. to your in-ear mix), and adjust its level
  in the track gains mixer. Without a mapping it is silent and costs nothing.
- One click per denominator note: a 7/8 song clicks seven eighths per measure. Accents fall
  on beat 1, or on each group start when `accent` is set.
- `accents` gives one level per beat of the measure and takes precedence over `accent`:
  `0` silent, `1` normal, `2` half accent (the `half` sound), `3` accent. A measure with more
  beats than the pattern pads the tail with normal clicks; one with fewer truncates it.
- `subdivision` adds ticks between beats using the `sub` sound: an integer from 1 (none) to
  12 (2 = eighths, 3 = triplets, ...), or `son` / `rumba` for a 3-2 clave pattern spanning a
  two-measure cycle.
- `changes` switches `accents` and/or `subdivision` at a 1-indexed `measure`; each change
  stays in effect until the next one.
- Sounds default to short synthesized sine clicks (accent 1600 Hz, normal 1200 Hz, half
  1400 Hz, sub 1000 Hz); each can be overridden with a `freq`/`volume` pair or a sample
  `file`. A `file` wins over `freq`.
- `volume` is a master level over the whole click mix, scaling every sound uniformly and
  preserving the accent/half/normal/sub ordering. Omitting it follows the player-wide
  `metronome.volume`; setting it — even to `1.0` — overrides that for this song.
- Player-wide default sounds and volume can be set once in `mtrack.yaml` (see the
  [player configuration](player-config.md)); a song then just needs `metronome: {}` to enable
  the click with your preferred sound. Song-level sound fields override the defaults per field.
- The metronome track name must not collide with a real track. A beat grid (tempo map or
  analyzed click track) is required.
- A song with no audio clicks for as long as it plays: until its last section ends, or its
  last lighting effect ends if that is later, following every tempo and meter change. Seeking
  and section loops work as they do over audio. The song lasts that long even where nothing
  sounds (no metronome, one the profile does not route, or no audio device): it plays out its
  length silently, then the playlist moves on. With no `sections:` and no lighting, such a song
  has no length and the click has nothing to play; add a section to rehearse a song from its
  `tempo:` alone.

## Pilot Hints

The optional `pilot:` block defines voice hints: short cues ("bridge in 3..2..1") anchored to
positions in the song. Each hint has a **label** shown in the web UI as the position
approaches, and optionally a short **audio sample** rendered onto a dedicated virtual track.
Because hints are individual clips placed by config, moving one is an edit in the UI or YAML —
no re-recording of a full-length pilot track.

```yaml
pilot:
  track: pilot # the output track name (default "pilot")
  hints:
    - at: { measure: 25 } # or { measure: 25, beat: 3 }, or { time: 84.2 }
      label: "bridge in 3..2..1"
      file: hints/bridge.wav # optional — label-only hints are purely visual
      align:
        end # default: the sample ENDS at the position (countdowns);
        # "start" begins it there
      # offset: -0.5          # optional fine shift of the anchor, in seconds
```

- `at` positions use measures/beats (requires a beat grid — tempo map or click track; beats
  are grid beats, so beat 3 in 7/8 is the third eighth) or absolute `time` in seconds.
- Hint audio plays on the **pilot virtual track**: add its name to `track_mappings` to route
  it (e.g. only to your in-ears), with its own gain in the track mixer. Label-only hints need
  no routing.
- With `align: end`, a countdown sample finishes exactly on the target beat — even one that
  overlaps the start of the song plays its remaining tail correctly, and seeks are
  sample-accurate (seeking mid-hint plays the rest of the clip).

**Migrating from a full-length pilot track:** slice the useful cues out of the old track into
short files (any audio editor), drop the full-length track from `tracks:`, and reference the
clips from `pilot.hints` at the right measures. From then on, moving a cue is a config edit.

Hints are edited in the web UI's Timeline tab and shown during playback as markers on the
progress bar plus the current hint's label.

## Sections

Sections define named regions of a song by measure boundaries. They enable section looping
during playback — activating a section loop causes playback to repeat that section until
stopped.

A song with no audio runs until its last section ends, or until its last lighting effect ends if
that is later.

Sections require a beat grid — from an explicit `tempo:` block or from click track
analysis — so that measure boundaries can be resolved to audio positions. Click track analysis
finds a bar line at each accented click; a click whose clicks all sound alike has no accent to
find, and is read as bars of four from its first click. Each click counts as one beat, so a 6/8
click that clicks every eighth note reads as bars of six beats (6/4 at the click's tempo, which
places its bars as 6/8 at half that tempo does).

```yaml
sections:
  - name: intro
    start_measure: 1
    end_measure: 5
  - name: verse
    start_measure: 5
    end_measure: 21
  # A section that doesn't sit on measure lines: from beat 4 of measure 21
  # to halfway between beats 2 and 3 of measure 29.
  - name: outro-riff
    start_measure: 21
    start_beat: 4
    end_measure: 29
    end_beat: 2.5
```

- `name` — Display name for the section (must not be empty)
- `start_measure` — Start measure, 1-indexed, inclusive
- `end_measure` — End measure, 1-indexed, exclusive (the end position must come
  after the start position)
- `start_beat` / `end_beat` — Optional beat within the boundary measure
  (1-based; omitted means beat 1, the measure line). Fractional values land
  between beats: `2.5` is halfway between the measure's second and third beats.
  With beats, a section may start and end inside the same measure.

  A beat has to stay inside the measure that names it: in 4/4 the last position
  is anything below `5`, since beat `5` is the next measure's downbeat and is
  written `start_measure: 22` instead. (Counting follows the beat grid, so a
  measure holds as many beats as the meter's numerator — six in 6/8, not
  three.) A beat past the end of its measure is a config error when the song
  has a `tempo:` block; without one the measure lengths come from click
  analysis, and the section simply fails to resolve, so seeking to it and
  looping it both report the section as unresolvable.

Sections can also be created visually in the web UI's Timeline tab with a canvas-based
timeline editor that supports drag-to-create, resize, move, rename, and delete.

## Beat Grid and Song Analysis Cache

A song's beat grid comes from the explicit `tempo:` block when one is configured. Otherwise,
when a song has a track named "click", mtrack analyzes it offline to detect beat positions and
measure boundaries. The result is a `BeatGrid` with absolute beat times and accented-beat
indices. Beat grid data is exposed via gRPC and displayed in the web UI (measure/beat position
during playback, beat/measure counts in song detail).

Computed song data (waveform peaks, beat grids) is persisted to `.mtrack-cache.json` in each
song's directory. The cache uses file mtime+size for invalidation — if an audio file changes,
its cached data is recomputed on next access, as is all of it when an mtrack upgrade changes how
it is computed.

## CLI: Listing Songs

```
$ mtrack songs /mnt/song-storage
Songs (count: 23):
- Name: The first really cool song
  Duration: 5:10
  Channels: 11
  ...
```

## CLI: Generating Default Song Configurations

Song configurations can be generated using the `songs` command:

```
$ mtrack songs --init /mnt/song-storage
```

This creates a `song.yaml` in each song folder under `/mnt/song-storage`: a folder holding
audio or MIDI files, found at any depth (`artist/album/song`). Hidden and symlinked folders are
skipped, and so is a song folder that already has a song config (or a `song.yaml` of another
kind), which is left as it is. A new song is named after its folder. If another new song, or a
song already configured there, has that name, it is named by its path below
`/mnt/song-storage` instead (`SongA/stems`), followed by ` (2)`, ` (3)` and so on if that is
taken too. Audio files are used as tracks (stereo and multichannel
files are split into per-channel tracks). MIDI files are used as MIDI playback, and files
prefixed with `dmx_` are treated as MIDI DMX light shows. `.light` files are auto-detected as
DSL lighting shows. They are read against the default lighting layers unless the project is passed with
`--config` (`mtrack songs --init --config . songs`): in a project that configures its own
layers, a show that uses one of them is otherwise refused as naming an unknown layer.
