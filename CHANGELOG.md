# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **A rig paired while its player runs follows the hub within seconds**: `mtrack hub pair` needs no
  restart after it. Pairing the project again, with another hub or project, is taken up as quickly.

- **A song with no audio plays its click, for as long as its sections last**: a song with a
  `tempo:`, sections and a routed `metronome:` but no tracks runs until its last section ends (or its
  last lighting effect, if that is later), the click sounding throughout and following its tempo and
  meter changes. The progress bar, seeking, section loops, a looping song and the move to the next
  playlist entry all use that length, so a new song can be rehearsed from its tab alone. The pilot
  track plays for as long too, and a MIDI file longer than the sections still plays to its end. The song lasts that long whatever sounds: with no metronome, one the profile does not route, or no audio device at all, it still runs to the end of its sections (the playlist moves on then, and Stop cuts it at once). A song with no audio, no sections and no lights is as long as it was, and a
  song with audio plays exactly as before.

- **A rig sends a show's long files to the hub in parts, straight to where the hub keeps them**: with
  a hub that takes them so, `mtrack hub upload` sends a file of more than a megabyte to storage
  itself, 32 MB at a time. An upload cut off carries on from the part it was cut in, where it used to
  send the whole file again. With a hub from before this, files go through the hub as they did.

- **Raspberry Pi Imager offers its customisation for the mtrack image**: every release
  carries `mtrack-raspberrypi-arm64.rpi-imager-manifest`, and opening it in Imager (double-click
  it, or set
  `https://github.com/mdwn/mtrack/releases/latest/download/mtrack-raspberrypi-arm64.rpi-imager-manifest`
  as Imager's content repository) lists mtrack with the username, password, wifi and ssh settings
  on. Imager 2 greys those out for an image file picked with **Use custom**, which left a card
  that wanted a keyboard and a monitor on first boot. The
  [Raspberry Pi guide](docs/src/getting-started/raspberry-pi.md) flashes this way now.

- **A show is taken from the phone app**: the Now tab has a strip with the rig's own line of its
  deliveries (what has arrived, is arriving, waits for a song to end, or can't be taken; else the
  version it plays), which opens the show: every line the web page's Arrivals card says, in its
  words, with **Take**, **Not now**, **Cancel**, **Undo the take**, and the swaps of a song set
  aside. It says a song is playing before Take is pressed, and that the take waits for it. Over
  Wi-Fi the delivery comes with the status; over Bluetooth, whose status has no room for it, the
  app asks every five seconds while it is on screen, and when a song starts or stops. Over Wi-Fi
  the app's calls to the player it connected to now name the phone (`mtrack-client-name`, its
  name in Android's settings; iOS gives apps only "iPhone"), so the rig says a change or a take
  was made "from Moose's Pixel"; the player reads that name as UTF-8, where it dropped one that
  was not ASCII. The demo answers as a player with no project, and shows no strip. Against a
  player from before deliveries, the settings sheet lists the show strip among what the player is
  too old for.

- **A paired rig follows the mtrack hub by itself, in released players**: the `hub` feature is a
  default one. While the player runs on a project paired with a hub, it tells the hub where the
  rig stands, asks which version the rig is to be on and which is newest, fetches the one it does
  not have into the arrivals folder (carrying on from what is there, by file, and a file cut
  part-way from where it stopped), and takes the one it is to be on once it has it whole, waiting
  for the song playing to end, as any take does. It does this on start, every five minutes, and at
  once after a take, an undo, a swap or Not now; after a round that fails (the hub out of reach, a
  fetch cut short) the next comes after 30 seconds, then a minute, two, four, and five from then
  on. It fetches only while no song plays: a fetch under way when a song starts stops, carries on
  part-way through the file five seconds after the song has ended, and the rig says so ("v15 waits
  at 130 of 240 MB until Hold On ends"; gRPC and `mtrack status --json`: `fetch_waits`). On a rig
  whose songs are on an SD card, writing an arrival to it made the song playing fall silent.
  The rig's status counts the part of a file fetched so far as arrived.
  The newest version arrives and waits for a Take; it is never taken for being newest. A take
  carried out for the hub keeps a song changed on the rig, as any take does, and is said to be
  "because it was taken in the hub". An arrival from another source is left alone until it is
  taken, and a version from another source taken at the rig, or undone back to, is not replaced
  by the hub's target until someone takes another version for the rig in the hub. A take the hub
  decides is made on a locked player too: the lock keeps out what is done at the rig. The hub hears, with `PUT rig`, the
  version the rig plays, what has arrived from it and how much, the songs kept as changed on the rig, the last take and where it was made, whether a
  take waits and which song plays, and Not now; each field is optional both ways, and `GET
  project`'s new `newest` is read as the target from a hub that does not send it. The messages
  are mtrack-core's (`project::protocol`: `ProjectState::newest`, `Newest`, and `RigReport`'s
  `arrived`, `kept`, `taken`, `waits_for_song`, `playing` and `declined`); the Nonchord hub, which
  links mtrack-core, has to follow `ProjectState`'s new field where it builds one, and answer a
  `Range` request for `GET blobs/<sha256>` with a 206 for a file cut part-way to carry on (a hub
  that does not sends the whole file, which is fetched again). See
  [The hub](docs/src/deployment/delivering.md#the-hub).

- **Not now is said to the player**: gRPC `NotNow` (also over Bluetooth) records Not now for the
  version that has arrived, which the web page's and the phone app's Not now now call, and
  cancelling a take that waits counts as Not now. In the phone app a refusal keeps the sheet open
  with the rig's reason ("v15 is not what has arrived, so Not now changes nothing."). Nothing on the rig changes; a paired rig tells its hub that it stays
  where it is, and does not take that version for the hub until the hub names another.
  `.arrival.json` takes an optional `source_id`, the source's own name for the version, which a
  take records and the hub is told.

- **A show can be published as plain files, and pulled by any rig**: `mtrack publish <project>
  <dir>` writes a project into a folder as an open, static layout (`project.json`, the version's
  manifest, and each file once by its SHA-256), in an order that never shows a reader a version
  whose files are not all there; it removes nothing unless `--prune-keep <n>` says. Serve the
  folder from any HTTPS host, or carry it on a disk. `mtrack pull --from <https-url|dir>` brings
  the version into the rig's arrivals folder, where it is taken as anything that arrives is:
  nothing that plays changes. A pull checks every file's hash, links in the files the project has
  already, keeps what it fetched when it stops part-way ("v15 stopped arriving at 130 of 240 MB:
  the connection dropped at 17:52", exit 75), and fetches only the rest when run again, a file it
  was part-way through from where it stopped when the host answers a `Range` request. It takes
  versions from a source forward (an older one needs `--allow-older`), refuses another format, a
  bad manifest or a file with other bytes (exit 4), and makes only three kinds of `GET`. Access is
  whatever the address allows: credentials in the URL, `~/.netrc`, or headers from
  `MTRACK_PULL_HEADERS` or `.mtrack/sources.json`; plain `http://` only to this machine, and
  redirects only to HTTPS. Released players now carry an HTTPS client for it. The layout's types
  and its publisher are mtrack-core's `project::layout`. See
  [Publishing a Show for Rigs to Pull](docs/src/deployment/publishing.md), which describes the
  format fully, with a 30-line Python publisher that mtrack's tests run.

- **A show reaches a rig as an arrival it takes**: any tool (rsync, a USB stick, a script, the
  hub later) fills `.mtrack/arrivals/next/` beside the project and writes `.arrival.json` last;
  nothing the player reads changes until someone takes it. A take checks that every file is there
  at its hash and size and that the project loads with the player's own loader, waits for the song
  playing to end (Cancel stops the wait), and is journaled, the journal and each move synced to
  the disk, so one cut short, by the power going too, is finished by the next command or the
  player's start. Each source numbers its own versions: when two versions the rig names share a
  number and not a source, it names each by its source ("This rig takes v4 from the hub when Long
  Haul ends. It keeps playing v4 from .mtrack/arrivals/next until then."), and `GetDelivery`
  carries `plays_source` and the undo's `source` for it. A Take refused by the player's lock says
  what it would take ("Player is locked. Unlock it to take v15."), and a read of the delivery
  while a command works on the project for longer than it waits (a take checking a large
  arrival) says what it last read rather than that another command is working. It works song by song: a song changed on the rig is kept,
  and the arrival's copy is set aside in `.mtrack/arrivals/set-aside/v<n>/`, from where "Use
  v15's Hold On instead" swaps it in and "Use the rig's Hold On again" swaps it back. One Undo
  puts back what the last take replaced, with no network. The rig records where each song was
  changed (the web page, a phone, the MCP, a terminal, or by hand) in `.mtrack/changes.json`, and
  what it took in `.mtrack/delivered.json`. A rig's first take, when it knows no version's files
  to compare with, keeps the songs mtrack recorded as edited on the rig (and leaves removed the
  ones it recorded as removed) and takes the arrival for every other song: a change made by hand
  before it is replaced, and one Undo brings it back. New
  commands `mtrack take [--cancel] [--wait]`,
  `mtrack undo`, `mtrack arrivals [open]`, `mtrack use-set-aside` and `mtrack use-rigs`, each
  with `--json` and the exit codes 0, 3 (nothing to do), 4 (refused) and 75 (try again: another
  command held the project for 30 seconds); `arrivals open` links the project into the folder
  so rsync sends only what differs. The web page's dashboard has an Arrivals card, with a line
  above every page while something has arrived, and the terminal UI a line; gRPC gains
  `GetDelivery`, `Take`, `CancelTake`, `Undo` and `UseSetAside` (also over Bluetooth), and
  `WatchStatus` streams the delivery. See
  [Delivering a Show to a Rig](docs/src/deployment/delivering.md), which gives the folder's
  contract and the rsync recipes.

- **A cue just off the beat is a lint finding**: `cue-off-beat` reports each cue of a show that
  sits within 50 ms of a beat of the song's beat grid (and within a tenth of the beat) but more
  than 5 ms from it, with its time, the bar and beat it misses, by how many milliseconds and
  which way, and the section it plays in. `tempo-grid-mismatch` compares only a `tempo` block
  with the grid, at its first diverging bar; this compares every cue, however it was placed.
  mtrack-core's `lighting::lint::cues_off_the_beat` gives the same findings as data, which the
  Nonchord hub's checks use. See the [lint table](docs/src/lighting/configuration.md#lint-warnings).

- **The patch tools' replacement is mtrack-core's**: `edit::replace::Replace` replaces one
  occurrence of a file's text, or every one, and refuses text that is missing, empty, unchanged
  or, for one, not unique, so MCP's `patch_*` tools and the Nonchord hub make the same edit. The
  patch tools' refusals now say "the text to replace" where they said `old_string`.

- **A song's sections replaced whole, as one operation**: `edit::song`'s `replace_sections` makes a
  song's `sections:` the list it is given in one operation, with one inverse that gives back the file
  it was applied to, comments and all. The sections the old and new lists share stay as written, and
  the others are put in, taken out or changed among them; an empty list leaves `sections: []`. The
  Nonchord hub uses it to bring a chart's sections into a song as one change with one undo.
  `edit::song::set` of a song's `sections` is now this operation.

- **A rig tells the hub which host it picks its hardware profile by**: with each report of the
  revision it is on (`PUT rig`), a rig's hub client now says the hostname the player matches
  profiles on, `MTRACK_HOSTNAME` when it is set and the machine's hostname otherwise
  (`RigReport::hostname`). The Nonchord hub uses it to tell which profile a rig plays, instead of
  guessing from the rig's name. It is optional both ways: a hub that predates it ignores it, and a
  report without it still reads. The hostname is resolved by the `mtrack hub` process, so run it
  with the same `MTRACK_HOSTNAME` as the player. mtrack-core's `config::profile::profile_for_host`
  and `Profile::is_for_host` are the player's profile choice as one rule (the first profile, in
  order, that names the host or no host), which the player, saving track gains and the hub all
  take.

- **A first pass at a song's lights, from its sections, in mtrack-core**: `edit::looks::first_pass`
  gives every unlit section of a song a look, from what its name says it is (an intro glows, a
  pre-chorus lifts, a chorus is full, a bridge sweeps, a last outro fades out), how lively the song
  is there by its tempo, and, for a section its name says nothing of, how loud it is against the
  rest (`section_energy`, from the tracks' waveform peaks). It never adds a strobe and never goes
  dark before the end, leaves a section with a look or made by hand as it is, adds a show to a
  file with none, and answers the operations as one change, which the Nonchord hub applies as one
  undo ("Suggest lights"). `songs::Song::section_times` places a section by its place rather than
  its name.

- **A section of a song that nothing lights is reported**: the lint's `unlit-section` names a
  section (`Chorus 2`) in which no effect of the song's shows runs at all, in the web UI's Lighting
  overview and MCP's `validate_lighting`.

- **A section lit by a look, in mtrack-core**: `edit::looks` names eight ways of lighting a
  section of a song (Glow, Steady, Pulse, Lift, Sweep, Full, Strobe, Fade out), each a recipe of
  ordinary effects over the parts of a rig (`LookRig`: its front, back, moving lights and strobes,
  read from a profile's groups by `LookRig::from_groups`), in the song's main or second colour (the
  palette's `primary` and `accent`, written as references) or a colour of the section's own, timed
  in bars and beats so it follows the tempo. `apply_look` answers the light show operations that
  write a section's look as one cue at its start (adding the palette slots it names when the file
  has none), which take back as any operation does; `set_colour` recolours a section's look;
  `recognise` reads which look each section has from the cues themselves, so a look written by hand
  reads as one and a look edited by hand reads as hand-made. A hand-made section is never rewritten
  by a look: both refuse it. `edit::light_show::apply_all` applies several operations as one
  change, all or none. Nothing of a look is stored but its cue, so the file plays on any mtrack.
  The Nonchord hub lights a song's sections by these. See `design/looks_design.md`.

- **A strobe flashing more than three times a second is reported**: the lint's `fast-strobe`
  finding names the group, the time and bar, and the rate, once per group, in the web UI's
  Lighting overview and MCP's `validate_lighting`: flashing that fast can trigger seizures in
  people with photosensitive epilepsy.

- **A song brought back as it was, and one edit said in musical terms, in mtrack-core**:
  `edit::song::restore` (`song.restore`) brings a song back from an older state of its project
  into the current one: its `song.yaml`, its tracks' audio, its MIDI files and its light shows,
  each as it was, as changes of files by their manifest entries, with the changes that take it
  back, and the files it puts back that other songs play too. A song whose `song.yaml` moved
  folder since comes back where it was and the newer one is taken out; a song removed since comes
  back. It is refused for a song that was not there, did not load then, has been renamed since
  and is named by its new name in a playlist, or whose name another song has now. And
  `project::changes::describe_edit` says what one edit of a song's `song.yaml`, a light show (with
  its song) or a playlist changed, from the file's text before and after, in the same terms as
  `describe_changes`. The Nonchord hub brings back one song as it was, and says who changed what in
  its draft, by these.

- **What changed between two states of a project, in musical terms, in mtrack-core**:
  `project::changes::describe_changes` compares two `project::changes::Snapshot`s (each a project
  read as the player loads it, `Snapshot::read`, from its config and the manifest of its files) and
  says what changed as data a page can word: a playlist's songs before and after, each song added,
  taken out or moved against the others, with positions; a song added, taken out, renamed or moved
  to another folder; its length, starting tempo and time signature, count-in (in seconds and in
  beats) and each tempo change by its bar; its tracks added, taken out, renamed and their audio
  replaced (with both lengths); its sections added, taken out, renamed, resized and moved, in bars,
  a repeated name numbered (`Chorus` 2), and a section that only followed an earlier one's resize
  left unsaid; its palette overrides and other settings by key; its light shows' palette, and their
  cues added, taken out, moved or changed, each placed at its bar, beat and section, with its
  effects' groups and colours (as written, the palette slot they name, and the colour they play
  as); and a cue that stayed where it is written while the music moved under it, such as one set in
  seconds that lands in another section after a tempo change. A hardware profile's routing is said
  track by track and its other settings by key, a venue's fixtures by name, the config's settings
  by key, and a file nothing else accounts for by its path. What cannot be said in musical terms
  is said for what it is: a song that does not load says why, and a light show that does not read
  as a document says that it changed. `songs::Track::duration` gives how long a track's file plays.
  The Nonchord hub says what a version changed by these.

- **A song made from a set of audio files, and where a song's tracks come out on a machine, in
  mtrack-core**: `edit::song::propose` reads a set of files and says what song they make: a
  track per channel of each audio file, named from the file (the start the files' names share
  left off, so `Paper Moon - Bass.wav` gives `bass` and the song `Paper Moon`), or by the one
  name the project's profiles route that its words hold (`PM_Bass DI.wav` gives `bass` when a
  profile routes `bass`); the click found by its name (`click`, `clk`, `metronome`) and named
  `click`, one track even from a stereo file, and a guide by its name; the MIDI and light show
  files; the tempo read from the MIDI file or the click, through the one guess the web UI's
  makes (`audio::midi_tempo::guess`), and written as the song's `tempo:` only when no click
  gives it its beats; and each file it leaves out, with why. It guesses no sections and no
  lighting. `edit::song::create` writes the `song.yaml` of the proposal as confirmed or changed,
  refusing a taken name, a file outside the song's folder, two tracks of one name, or a song
  mtrack would not load; `song.remove` takes it back. `audio::routing::of_song` says, for a song
  and a hardware profile, the output channels each track is sent to and which are silent, and
  `routed_names` the names a project's profiles route. They are what the Nonchord hub is to make
  a song from a folder of stems by, and say which tracks are silent on which rig.

- **A venue renamed across its project, a guessed tempo as a show's tempo block, and a config's
  part read as written, in mtrack-core**: `edit::venue::rename` renames a venue in a project kept
  as text: its opening line, its file moved to the new name's when it is at the old name's own
  place, and every hardware profile whose `current_venue` names it, in `mtrack.yaml` or a file of
  the profiles folder, each changed only on that line; it is refused when the new name or its file
  is taken, and gives back what puts every file back. `GuessedTempo::to_section` (and
  `TempoConfig::to_section`, a song's `tempo:` as a show's `tempo { }` block) writes a guessed
  tempo map as a light show's tempo block that times the show as the song's guessed `tempo:`
  would, and is what the web UI's light show tempo editor now fills in from a guess.
  `edit::song::part_text`, `edit::config::part_text` and `edit::profile::part_text` read a part
  of a file as it is written, comments and all. The Nonchord hub renames a venue, offers a guessed
  tempo for a show, and shows a config's text as the player does.

- **A song's show evaluated offline, in mtrack-core**: `lighting::evaluate::of_project` answers
  what a song's fixtures would be doing at each of a list of times (their channel bytes and cells,
  their strobe rates, where each mover points, the effects running) from a project's files, with
  no hardware and in one replay for all the times, as the web UI's Preview it now builds; and
  `lighting::look` says what to draw a fixture and each of its cells as (colour, brightness,
  strobe half, lit), which the web UI's plot, timeline preview and 3D scene now draw by. The
  Nonchord hub's 3D view plays a show as the player's Preview does.

- **Fit shows, Arrange and Aim in mtrack-core**: `lighting::fit::of_project` gives the Fit shows
  report (the groups the shows use, each one's suggested fixtures and why, the focus points they
  want, the universes with no output) from a project's files, with no hardware, and the web UI's
  Fit shows page and MCP's `suggest_group_tags` are built on it, the player adding only what olad
  says. `lighting::arrange` (align on a line, space evenly, mirror across the centre, nudge) and
  `lighting::aim` (face a direction tipped up from the floor, aim at a focus point, movers left to
  the show) are the venue inspector's, which now calls them through the rules module, and
  `fit::with_tags` with `edit::venue::tag_fixtures` is how Apply and Tag N fixtures give a group's
  tags. The Nonchord hub's stage plot arranges, aims and fits as the player does.

- **A project's lighting readiness from its files, in mtrack-core**: `lighting::readiness::of_project`
  answers the Overview's five checks (fixture types, the venue, groups, shows, output) and their
  findings from a project's files and songs, with no hardware, and `gather` from a loaded lighting
  system. The web UI's Overview and MCP's `validate_lighting` are built on them, the player adding
  only what olad says of its outputs, so the Nonchord hub's Setup page reports what the player
  does.

- **Removing a song as an operation**: `edit::song::remove` says what removing a song does to a
  project's files (its config goes, it comes out of every playlist that names it, the legacy
  playlist included, its other files are kept) and gives back what takes it back, each playlist
  edited by its operations so its comments stay. `playlist::SongSources`, which says where a
  config's songs and playlists are, and its `playlist_files`, move into mtrack-core with it. The
  web UI's and gRPC's song deletion use it.

- **A project's lighting edited through mtrack-core's operations**: `edit::venue` sets, adds or
  takes out a venue's fixture line, focus point or `imported from` line, renames the venue,
  retypes a fixture type in it, or puts its whole file; `edit::fixture_type` renames a type, sets
  or takes out its movement limits or strobe curve, or puts its whole file, and writes a GDTF's
  record, a GDTF fixture's settings and the channel-map form. Each changes only what it is about,
  keeps comments and everything else as written, is refused when the file would not read back as
  meant, and answers its inverse, which gives the text back byte for byte. `edit::exchange`
  imports a GDTF or an MVR and exports a venue as an MVR; its inverse is a take-back, every file
  the operation made, rewrote or removed as it was before, which `exchange::take_back` applies.
  The files rule, the GDTF and MVR readers, the importer, the exporter and the loader move from
  the player into mtrack-core (the player re-exports them), and the web UI, gRPC, MCP and the
  command line edit lighting through these operations alone.

- **MCP `status` says whether the player is locked, and the section loop**: `locked`,
  `section_loop` and `loop_state`, which the `mtrack://status` subscription already woke an agent
  for without saying. An agent can now see the lock before a write is refused.

- **A file brought to a new value through the operations**: `edit::song`, `edit::playlist`,
  `edit::config` and `edit::profile` each have `bring`, which brings a file's text to a new value
  through that kind's operations, changing only what differs: a list entry by entry, a map key by
  key, so the comments, and keys mtrack does not know, are kept. Each also has `put` (a whole
  file's text, checked) and `new_file`, and `edit::song::set` sets one part of a song by its key.
  `edit::profile::without_inline_fixtures` takes the retired `dmx.lighting.fixtures` out of a
  profile's file.

- **The player's config and a hardware profile as operations**: `edit::config` and
  `edit::profile` each have `set_part`, which sets a part of `mtrack.yaml` or of a profile's file
  whole (the player's samples, metronome defaults, active playlist, profiles and folders, and its
  legacy hardware; a profile's host, audio, MIDI, DMX, triggers, controllers, notifications and
  status events), or takes it out, refused when the config would not read with it, and answers its
  inverse. `checked` reads and validates each as mtrack does. Each part enum lists its parts
  (`ALL`).

- **A song's tempo guess in mtrack-core**: `audio::midi_tempo` and `audio::guessed_tempo` move from
  the player into mtrack-core, and `midi_tempo::guess_for_song` is the rule the web UI's tempo
  guess follows (the song's MIDI tempo events, aligned to its click, else its beat grid), for any
  editor to suggest a song's `tempo:` with. The player re-exports both as before.

- **A song's tracks and the rest of its settings as operations**: `edit::song`'s `insert_track`,
  `remove_track` and `replace_track` add, take out and change a track among the song's, as a
  section is; `set_part` sets any other part of a `song.yaml` whole (its name, MIDI event, file and
  playback, MIDI light shows, `.light` shows, samples, sample triggers, loop settings, metronome,
  pilot, notification sounds), or takes it out, refused when the song would not read with it. Each
  leaves the rest of the file as written and answers its inverse. `Track` derives `Debug` and
  `PartialEq`.

- **A playlist's ambient light as an operation**: `edit::playlist`'s `set_ambient` sets a
  playlist's own `ambient:` (settings over the player's, `false` for none, or none written) and
  answers its inverse, which puts the part back as it was written and where it was, the comments
  above it with it. A song's `set_tempo` and it now share how a part of a file is set or taken out.

- **A playlist's entries as operations**: `edit::playlist` edits a playlist's file as text:
  `insert_entry`, `remove_entry` and `replace_entry` put a song in, take one out, or change an
  entry (another song, or its fades, auto play, ambient light and palette in the playlist), and
  `move_entry` moves one, as written, comments and all. Each changes only its entry and leaves the
  rest of the file as written, and answers its inverse, which gives back the file it was applied to.
  An entry with no settings is written as its song's name alone. `edit::playlist::checked` reads
  each entry's settings as the player does, and `edit::playlist::NEW` is a new playlist's file.
  The YAML editing the song's operations did is now shared by both (`edit::yaml`).

- **A song's sections, tempo map and palette overrides as operations**: `edit::song` edits a
  song's `song.yaml` as text: `insert_section`, `remove_section` and `replace_section` add, take
  out and change a section among the song's others; `set_tempo` sets the song's `tempo:` map or
  takes it out; `set_palette_color` sets the colour a palette slot plays in for the song, over its
  shows', or takes the override out. Each changes only its part of the file and leaves the rest,
  comments included, as written, and answers its inverse, which gives back the file it was applied
  to: a section or an override taken out comes back where it was, with the comments above it. Each
  checks that the file reads back as the song it meant, and is refused otherwise; `edit::song::checked`
  says whether mtrack would save the result, and `edit::song::read` reads a song's text as mtrack
  does, unchecked. `edit::OPERATIONS` lists the song's operations after the
  light show's.

- **A cue's measure numbering as an operation**: `edit::light_show`'s `set_cue_measures` sets what a
  cue's `offset N measures` lines add up to, or takes them out, and whether it holds a
  `reset_measures`, on a show's cue or a sequence's, and answers its inverse, which puts the lines
  back as they were written. It keeps the order of the cue's other lines (a line it puts in goes
  last), and its inverse carries that order, so an editor that reads the file again in between gets
  it back. A `reset_measures` taken out leaves its comments where it was, as
  offset lines already did.

- **A light show's sequences, and their cues, as operations**: `edit::light_show`'s
  `define_sequence` and `undefine_sequence` add a sequence to a `.light` file and take one out (a
  file's first goes just before its first show); `rename_sequence` renames one and every reference
  to it in the file, refusing a name the file defines or refers to already; `set_sequence_head`
  sets its parameters and `length:`. Each answers its inverse. The cue operations work on a
  sequence's cues as on a show's: they name what they work on by `Timeline`, `on: 0` for a show and
  `on: {"sequence": 0}` for a sequence, and still read `show: 0` as they were written before.
  `Sequence::named` is a sequence with no cues, as an editor defines one.

- **A light show's shows, and the whole file, as operations**: `edit::light_show`'s `insert_show`
  and `remove_show` add a show to a `.light` file and take one out, its cues and comments with it;
  the inverse of a removal puts it back between the items it was between. `set_document` puts the
  whole file, as its text reads, and answers the file as it was; it says that any place may have
  moved (`Moved::Everything`), for whoever keeps names for them. `LightShow::named` is a show with
  no cues, as an editor adds one.
- **A light show's tempo as an operation**: `edit::light_show`'s `set_tempo` makes a `.light` file's
  `tempo { }` block another (its start, tempo, time signature and changes) or takes it out, and
  answers its inverse, which puts the block back as it was, comments and its place among the file's
  items included. Whether the file still plays with it is `checked`'s to say, as for every operation.
- **A light show's palette edits as operations**: `edit::light_show` has `edit_palette`, which makes a
  slot added, recoloured, renamed (every reference with it) or taken out as the editor's palette card
  does (`Document::palette_edited`), and `set_palette`, the block put back whole, comments and its
  place among the file's items included. Each answers its inverse: a rename renames back, the rest
  set the block back. A refusal says why in words, and for a slot still used, where.
- **A cue's layer commands and sequence references as operations**: `mtrack-core`'s light-show
  operations (`edit::light_show`) put in, take out and replace a cue's commands (`clear`, `freeze`,
  `unfreeze`, `master`) and its sequence references, as they do its effects: each answers its
  inverse, which puts the line back between the lines it was between, comments and all. The
  vocabulary says each command's parameters (`commands`): `layer` on every one, required but on
  `clear`, and `intensity` and `speed` on `master` alone, `speed` a new kind of field, `scale`.
- **A light show's grid in parts of a beat, and each line's written beat**: `mtrack-core`'s
  `layout_in_parts` lays a show out with each beat in even parts (a half, a quarter, an eighth, a
  sixteenth), lines of a new kind, `part`, between the beats, for a timeline snapping finer than a
  beat. Every grid line now says the beat a cue on it is written at (`cue_beat`): a timestamp
  counts quarter notes, so in 6/8 the fourth line is `@1/2.5`, where its `beat` is 4.
  `lengths::grid_step` is the step a dragged length snaps by for the grid's beat, or a part of it,
  in the quarter-note beats `snapped_length` takes. `layout` is as it was.
- **A demo mode in the phone app**: **Try the demo**, a quiet button on the connect screen, lets
  anyone use every tab of the app with no player, no Bluetooth and no network, against a player
  simulated inside the app: invented songs, playlists, levels, a lock, the ambient light and a small
  stage that chases colours while a song plays. Play runs a clock and a song that ends moves on,
  and editing works, with the real player's refusals; everything is gone when the demo is left.
  Nothing leaves the phone, nothing is written to disk, no permission is asked for, and the demo is
  never remembered: the player remembered before it is left alone and connected to again on
  leaving. A line across the top says "Demo: nothing here is a real player" and offers **Leave**.
  It has no audio and no 3D models.
- **An icon for mtrack**: the web UI's 3×3 mark on the brand ink is now the phone app's launcher
  icon (an adaptive icon on Android 8 and up) and the tab icon of the web UI and of the
  documentation. The masters are SVG in `design/brand/`; `scripts/gen-icons.sh` regenerates the
  rest. The app showed Flutter's default icon before, and the web UI none.
- **The player advertises itself over mDNS**: the gRPC controller registers `_mtrack._tcp` (DNS-SD)
  on the port it bound, so a phone on the player's network can find it without an address. The
  instance name is the host name; the TXT records are `v` (the mtrack version) and `web` (the web
  UI's port, when it is not bound to loopback). It is advertised on the interfaces gRPC listens on
  only (every non-loopback address, or the one `bind_address`) and not at all when gRPC is bound
  to loopback. Its host label is `<host name>-mtrack.local`, never the machine's own name, so avahi
  keeps `<host name>.local`. On by default; `advertise: false` on the gRPC controller starts no
  mDNS at all. If it cannot start, the player logs one warning and gRPC runs as before. See
  [gRPC](docs/src/interfaces/grpc.md) and [Security](docs/src/deployment/security.md).
- **The phone app lists the players on its network**: the connect screen is one list, with the
  players found over Wi-Fi (by the `_mtrack._tcp` advert, shown by name and first address) and over
  Bluetooth, each row saying which. Tap a Wi-Fi row to connect: no pairing, as with a typed
  address. It works with Bluetooth off or refused, and says in one line when the network could not
  be searched; **Enter an address** stays under the list. A player found this way is remembered by
  its name as well as its addresses, and when none of them answers the app looks for the name for
  a few seconds and takes the address the player has now. Neither phone asks for anything new: Android
  only declares multicast (a normal permission, no prompt) for the lookup, and iOS lists
  `_mtrack._tcp` for the local network prompt it already shows. Run on Android; not yet on iOS.
- **Scan this network, in the phone app**: beside **Enter an address**, a button that looks for
  players on a network that drops mDNS. It tries the 254 addresses of the phone's own Wi-Fi
  network, a few dozen at a time, and asks each one that answers who it is; whatever is a player joins
  the list, named by its host name, and is remembered by its address like a typed one. Only on the
  button, only on the Wi-Fi (not mobile data or a VPN), only on a private address, and only the
  phone's own /24; on any other network it says the phone is not on a network it can scan. It ends by
  itself within seconds, and when a player is chosen. No new permission. Run on Android, where a
  sweep of a home network takes about four seconds; not yet on iOS.
- **`ConfigService`, a second gRPC service for the editor pages**: `UpdateSamples`,
  `UpdateMetronome`, `ListProfileFiles`, `GetProfileFile`, `SaveProfileFile`,
  `DeleteProfileFile`, `ListAudioDevices`, `ProbeAudioDevice`, `ListMidiDevices`,
  `StartCalibration`, `CaptureCalibration`, `StopCalibration`, `CancelCalibration`,
  `RestartControllers`, `GetSongConfig`, `CreateSong`, `SaveSongConfig`, `DeleteSong`,
  `GetSongWaveform`, `GuessSongTempo`, `ListSongFiles`, `ImportSongFile`, `BrowseDirectory`,
  `CreateSongInDirectory`, `BulkImportSongs`, `GetBluetooth`, `SetBluetoothPairing`,
  `ForgetBluetoothDevice`, and the three that take a file: `BeginUpload`, `AddTrackFiles` and
  `AddSampleFile` (`player.v1.ConfigService`, in `player.proto`;
  the rest of the config editor's calls follow it in later releases). It is served on the gRPC
  port and by the web UI's gRPC-Web, behind the same lock as `PlayerService` (the writes, the
  audio probe, the calibration calls, the song writes and imports and the file uploads, but for an
  MVR inspection, are refused while locked;
  the reads, the device lists, the song reads, the Bluetooth status and the controller restart are open), listed in reflection and reported by the health service. It is not
  reachable over Bluetooth: the phone's allowlist names `PlayerService` methods only. See
  [gRPC](docs/src/interfaces/grpc.md).
- **`LightingService`, a third gRPC service for the lighting pages**: `GetLightShow`,
  `SaveLightShow`, `DeleteLightShow`, `ValidateLightShow`, `GetLightingReadiness`,
  `GetLightingFit`, `EvaluateSongLighting`, `ListLightingGroups`, `StartFixtureTest`,
  `StopFixtureTest` and `GetFixtureTestOptions`, and the fixture types: `ListFixtureTypes`,
  `GetFixtureType`, `SaveFixtureType`, `DeleteFixtureType`, `GetFixtureTypeGdtfDetails` (a GDTF
  fixture's modes, the venue fixtures using it and the paths of its rig model and thumbnail; not
  the archive), `GetFixtureTypeSettings` and `SaveFixtureTypeSettings`, and the venues:
  `ListVenues`, `GetVenue`, `SaveVenue`, `DeleteVenue`, `GetVenuePatch`, `GetVenueScene`,
  `AddVenueAimPoints`, `GetMvrExportSummary` and `KeepMvrExport`, and the GDTF and MVR files:
  `ImportGdtf`, `InspectMvr`, `ImportMvr` and `ExportMvr` (`player.v1.LightingService`, in
  `player.proto`). It is
  served on the gRPC port and by the web UI's gRPC-Web, behind the same lock as the other services
  (saving and deleting a light show, a fixture type or a venue, saving or planning a fixture's
  settings, adding aim points, keeping an MVR export, importing a GDTF or an MVR and starting a
  fixture test are refused while
  locked; the reads, the validation, the evaluation, the release of a test, the MVR inspection
  and the MVR export's staging are open), listed in
  reflection and reported by the health service. It is not reachable over Bluetooth. The
  answers are typed messages, not JSON strings: the Lighting overview's readiness checks and the Fit
  shows page's report are messages a client can read field by field. Validation answers normally
  with the list of problems. A fixture type is saved from the file's text or from the channel-map
  form; a settings save that finds the record changed since it was read (`expected_revision`) is
  `ABORTED` with the revision it is at in the `x-current-version` metadata, and so is a venue save
  or an aim point addition that finds the venue's file changed. A venue is saved from the file's
  text or from its fixtures as rows, which patches the file and keeps its comments. See
  [gRPC](docs/src/interfaces/grpc.md).
- **`bind_address` for the gRPC controller**: the address it listens on, every interface
  (`0.0.0.0`) by default as before. `bind_address: 127.0.0.1` keeps gRPC to the player's own
  machine; the phone app then stays on Bluetooth, since `GetNetworkInfo` names no port.
- **Bluetooth controller**: a phone can control the player over Bluetooth Low Energy with no
  network at all. Add `- kind: ble` (optionally with a `name` to advertise, which defaults to the
  hostname) to a profile's `controllers`. Phones pair once and are trusted from then on. The
  pairing window is closed unless you open it: from the Bluetooth card in Config, Controllers
  (**Pair a phone**, with a countdown, and **Forget** for each paired phone; both refused while
  the player is locked), or by itself for five minutes after start while no phone is paired, so
  the first phone can claim a fresh player. Devices that connect without pairing are dropped,
  except a device you have marked trusted in BlueZ yourself (a BLE MIDI pedal, say), which is
  left alone and not listed. The phone sends the performance calls of the gRPC service
  (transport, seek, playlists, section loops, track gains and mutes, the ambient mode) and receives a slim status, which says whether the player is locked.
  It can also make, reorder and delete playlists, set each song's fade out, fade in, auto play
  and ambient light and the playlist's own ambient light, as the web UI's playlist editor does
  (the phone app edits a fade's length; its curve, the tracks it leaves out and its lights are
  kept as they are), read the song library and change a song's looping, tracks and samples (see
  `UpdateSongSettings` below), and lock and unlock the player to do so, since a player with no
  network would otherwise never be editable from a phone. The adapter must not be
  soft-blocked (`rfkill unblock bluetooth`); mtrack does not unblock it, and while the radio is blocked or
  missing only this controller waits, retrying until it is there. The Raspberry Pi image unblocks Bluetooth on first boot, which
  Raspberry Pi OS does not (it blocks every radio until a wifi country is set); wifi is left as
  it was. The Linux build now needs `libdbus-1` (`libdbus-1-3` for the `.deb`, which declares it;
  `libdbus-1-dev` to build); a build without the `ble` feature, and macOS, report "this build has
  no Bluetooth support" for a configured `ble` controller. See [Bluetooth
  Control](docs/src/interfaces/bluetooth.md) for pairing and the protocol.
- **`ListPlaylists` and `GetPlaylist` gRPC RPCs**: the first names the player's playlists and the
  active one; the second returns a playlist's entries (each song's name, duration and its fades,
  auto play and ambient light as the file has them), the playlist's own ambient light, a
  `revision` of all of it, and the entry it is on, for the active playlist or one by name. Both
  are reads, open while the player is locked.
- **`ListLightShows` gRPC RPC**: the `.light` files an ambient light can play, as paths relative
  to the project, for a client that picks a playlist's ambient show. A read, open while the
  player is locked, and allowed over Bluetooth.
- **`ListSongs`, `GetSong` and `UpdateSongSettings` gRPC RPCs**, also allowed over Bluetooth:
  the first pages through the song library (loaded songs and failed ones, sorted, each with its
  duration and whether it loops, has lights, MIDI or samples, or why it failed to load, and its
  folder under the songs directory as the web UI's song list has it, `base_dir`; a page fits one
  Bluetooth message, a library of 200 songs in nested folders one page); the second returns a song's
  looping, tracks and samples as its file has them, what else it has (tempo, sections,
  metronome, pilot, MIDI, light shows), its sample triggers in words, the audio files in its
  folder with their channel counts, and a `revision` of its file; the third changes the looping
  (`loop_playback`, `loop_crossfade`, `loop_crossfade_cut`), the tracks (name, file, channel) or
  the song's own samples (file, output, release, retrigger, voices, fade time), each group
  optional. It writes the song's file as the web UI's song save does, changing only what it
  names (a sample's velocity and every other key stay as they are; comments do not survive, as
  with the web UI's editor), refuses a file outside the song's folder, a change the song would
  not load with, or one that would stop a playlist playing the song from loading
  (`INVALID_ARGUMENT`, saying why), and a file changed since it was read (`FAILED_PRECONDITION`).
  The reads are open while the player is locked; the change is not. A change to the song that
  is playing is written at once and takes effect the next time it plays, as a web UI save does:
  the pass playing keeps its tracks, loop and samples, but turning looping on or off changes at
  once whether Play and Next break out of it. The phone app's second tab, **Library**, switches
  between the playlist and these songs, grouped under their folders as the web UI groups them.
- **`SavePlaylist`, `DeletePlaylist` and `SetLock` gRPC RPCs**: the first sets a playlist's songs
  and their order (or makes the playlist), keeping each entry's own settings with its song, or,
  with `set_settings` and `set_ambient`, setting them, checked as the web UI's save checks them
  (one it would not load is `INVALID_ARGUMENT`, saying why); it refuses a save made from a
  playlist that has since changed, songs or settings (`check_expected`, with `expected` and the
  `revision` `GetPlaylist` answered); the second deletes one; the third locks or unlocks the
  player. The playlist writes are refused while the player is
  locked, as the web UI's are; `SetLock` is open while locked.
- **`WatchStage` gRPC RPC**: a server stream of what the stage looks like, as the web UI's stage
  view is fed: a layout (the venue's fixtures, their placement and channel names) and then a
  compact frame of channel values whenever something changes, with the layout sent again when
  the venue does. `max_rate` caps the frames a second. A read, open while the player is locked.
- **The stage over Bluetooth**: a phone can open `WatchStage` through the Bluetooth controller,
  the first server stream it carries. A stream's messages come on a fourth characteristic,
  `stream`, so they never sit in front of a call's answer, and the player sends a stream one
  packet at a time, with anything waiting on `response` or `status` going first. When the stage
  changes faster than the link carries it the newest frame replaces the one waiting, so a slow
  phone sees fewer frames instead of falling behind; a layout is never dropped. The envelope
  gains `Response.more` and `Request.cancel`, which a client that opens no stream never sets or
  sees. A phone may have two streams open. The phone app shows it on a new **Lights** tab: the
  web UI's stage plot or its 3D view, live, under the ambient light's Auto / On / Off control,
  which moved there from the app's settings. The 3D view's fixture models and scenery come from
  the player with the `GetLightingAsset` stream, one file at a time, and the app keeps them; it
  says while they load, draws one that did not as a box with a way to try again, and remembers
  which view was showing. Against a player older than this release the tab says the player is
  too old to show its lights. See [Bluetooth
  Control](docs/src/interfaces/bluetooth.md#streams).
- **`GetLightingAsset` gRPC RPC**: a server stream of one file of the lighting asset store (the
  rig description, models and scenery the stage layout names) in chunks of 8 KiB, under the same
  rules as the web UI's `/lighting-assets/`: the same file types, size cap and containment
  in the store. `gzip` sends it compressed. A read, open while the player is locked. A phone can
  open it over Bluetooth beside `WatchStage`; none of its chunks is dropped, and the stage's
  frames still go out between them.
- **`WatchStatus` gRPC RPC**: a server stream of the compact status the Bluetooth controller
  pushes to a phone (`RemoteStatus`: the playlist and song, whether it plays and how far in, the
  playlist position, the section loop, the track gains' revision, the ambient light and the lock).
  The current status comes at once, then another whenever it changes and once a second while a
  song plays; a client that reads slowly is sent the latest and skips the rest. A read, open
  while the player is locked. The Bluetooth status message moved into the player's proto as
  `RemoteStatus` with the same field numbers, so it is the same bytes on the air.
- **`GetNetworkInfo` gRPC RPC**: the player's host name, its IPv4 and IPv6 addresses (not
  loopback or link-local) and the port its gRPC controller listens on. A phone connected over
  Bluetooth can call it, locked or not, to learn where to reach the player over Wi-Fi. Reading the
  addresses needs netlink: the unit `mtrack systemd` prints now has `AF_NETLINK` in
  `RestrictAddressFamilies`. Under a unit installed earlier the call still answers, with no
  addresses (the player says so once in its log), until the unit is replaced.
- **The phone app can use Wi-Fi as well as Bluetooth**: it talks gRPC to the player's gRPC port
  (the `grpc` controller must be enabled) and prefers the network when the player answers there,
  falling back to Bluetooth after two seconds and moving back by itself when the player returns.
  A phone connected by Bluetooth learns the player's addresses with `GetNetworkInfo` and
  remembers them; **Enter an address** on the connect screen takes a host name or IP (and
  optionally `:port`), such as `mtrack.local`, for a player never paired, which is then reached
  over Wi-Fi alone. The app checks that the host name at a remembered address is the player's
  before using it. Anyone on the player's network can connect over Wi-Fi, as they can to the
  web UI; Bluetooth keeps its pairing, and the lock still guards edits. The app is not
  released; see [Bluetooth Control](docs/src/interfaces/bluetooth.md#over-wi-fi).
- **`NavigateToSong` gRPC RPC**: makes an entry of the active playlist (by its index, with the
  song's name to catch a playlist that changed) the current one without playing it, with the
  effects of `Next` and `Previous` on pauses, auto-play and ambient light. Like them it leaves the
  playlist where it is while a song plays, and it is open while the player is locked. A position
  past the end is `OUT_OF_RANGE`; a name that is not the entry's is `FAILED_PRECONDITION`.
- **gRPC health service**: the player answers the standard `grpc.health.v1.Health` service, on the
  gRPC port and on the web UI's port (over gRPC-Web), reporting `SERVING` for the server as a whole
  and for `player.v1.PlayerService`. `grpcurl -plaintext host:43234 grpc.health.v1.Health/Check`,
  `grpc_health_probe` and load balancers can use it to tell the player is up. It answers while the
  player is locked. See [gRPC](docs/src/interfaces/grpc.md#health-checking).
- **`Watch` gRPC RPC**: one stream of what the web UI's live feeds carry, for a client that draws the
  whole dashboard: the playback status (about five times a second), the player's log lines, the
  waveform of the song the playlist is on, that the config changed, that a song's light show was
  reloaded (or failed to), and the build, hardware and controllers that the status page shows,
  sent when the stream opens and again whenever they change. The request names the topics it
  wants; none means all, so `grpcurl -plaintext -d '{}' host:43234 player.v1.PlayerService/Watch`
  shows everything. It works on the gRPC port and, over gRPC-Web, on the web UI's port, and is open
  while the player is locked. It is not allowed over Bluetooth, which has `WatchStatus`'s compact
  status. See [gRPC](docs/src/interfaces/grpc.md).
- **Palettes: a show's colours named in one place, and recoloured per song and per playlist
  entry**: a `palette { }` block in a `.light` file names its colours as slots
  (`primary: "#c01020"`), and an effect or a sequence argument says `palette.primary` where it
  would write the colour. A song's `song.yaml` and a playlist entry can each carry a `palette:`
  that recolours slots without editing the show: a slot's colour is the show's default, then the
  song's, then the entry's, slot by slot. The colours are settled as the song starts and hold for
  that play. A slot a file does not declare, a second `palette` block, a slot declared twice or a
  colour that does not read is an error with its place; an override naming a slot none of the
  song's shows declares is logged and changes nothing. An included file's palette serves its own
  sequences and joins the including file's, whose colours win. A show with no palette plays as
  before. In gRPC, a playlist entry's `settings.palette` is the entry's override: `SavePlaylist`
  keeps an entry's palette when its settings carry none, so a client that does not know palettes
  drops none. `GetPlaylist` returns the slots of each song's shows (`song_palettes`, with
  `with_library` or `with_palettes`), and a detailed `ListSongs` each song's (`palette`). See
  [Cueing](docs/src/lighting/cueing.md#palettes),
  [Song Configuration](docs/src/configuration/song-config.md) and
  [Playlists](docs/src/getting-started/playlists.md#palette-overrides).
- **Palettes in the web UI and the phone app**: the show editor has a Palette card for each
  `.light` file, to add, recolour, rename and remove slots. A rename rewrites every use, and
  removing a slot still in use is refused with the uses listed. A colour field offers the
  file's slots as well as a colour. The song editor's Lighting tab sets the song's overrides
  beside each slot's show colour. The playlist editor sets an entry's (**Colors for this song**)
  and shows **Colors across the set**, each slot's colour song by song in play order, marking
  overrides and overrides of slots a song does not have. The phone app's entry sheet has a
  **Colours** section that shows each slot and where its colour comes from, sets the entry's
  colour from a grid or a hex code, resets it, and removes an override of a slot the song does
  not have. A save that leaves the colours alone sends them back as they were read.
- **The lighting layers are configured**: a profile's `dmx.lighting.layers` lists the layers
  effects are drawn on, bottom to top, between one and sixteen names
  (`[background, midground, foreground, accents, blinders]`). Left out, it is the three there
  have always been, and a save does not add it. `layer:`, `clear`, `freeze`, `unfreeze` and
  `master` take the player's names, and a show naming a layer the player does not have fails to
  load with the layer, its place and the player's layers. A saved change reloads the engine and
  the songs' shows; a change that removes or renames a layer a loaded show uses is refused,
  naming the shows (`FAILED_PRECONDITION` over gRPC). The Groups page edits the list, the
  timeline draws one lane per layer and an effect's layer is a dropdown of them. `mtrack songs`
  and `mtrack playlist` take `--config <project>` to read shows against a project's layers, and
  the stage stream's `StageLayout` names them (`layers`). See
  [Lighting Configuration](docs/src/lighting/configuration.md#layers).
- **Colours in CMY**: wherever a colour goes (`color:`, a cycle's colours, a palette slot, a
  song's or playlist entry's `palette:`), `cmy(0%, 25%, 20%)` gives it as the inks it prints
  with, and `cmyk(0%, 25%, 20%, 10%)` adds black. It is read as the RGB it prints as, so it is the
  same colour on every fixture: an RGB fixture gets that RGB, a CMY head the inks as written. See
  [Effects](docs/src/lighting/effects.md).

### Changed

- **`mtrack hub pull` and `mtrack hub undo` go through the arrivals folder**: `hub pull` fetches
  the version the rig is to be on into `.mtrack/arrivals/next/` and takes it as `mtrack take`
  does, so a song changed on the rig is kept and the hub's copy set aside instead of the whole
  pull stopping; `hub undo` is `mtrack undo`. `--discard-local-changes` is gone from both. With
  no player running, `mtrack take`, `undo`, `use-set-aside` and `use-rigs` tell a paired rig's
  hub where it stands afterwards. The `hub` feature was never in a release, so nothing released
  changes.

- **An arrival can say it stopped arriving**: `.arrival.json` takes an optional `stopped` (`at`,
  `cause`), which `mtrack pull` writes when it stops part-way; the rig's surfaces then say "v15
  stopped arriving at 130 of 240 MB: …" instead of that it is arriving, and `status --json` and
  `GetDelivery` give it as `arrived.stopped`. A marker with `files` may be written before the
  files, as the delivery docs now say.

- **A take that waits for a song takes the version it was asked for**: when another version
  arrived in its place before the song ended, the take is not made, and the rig says "v15 was not
  taken: v16 has arrived in its place."

- **`mtrack status` says where the rig stands with its deliveries**: after the player's playback
  status, as before, it says what version the rig plays, what was changed on it and what has
  arrived. It now takes a project (the packaged player's `MTRACK_PATH` when left out) and
  `--json`, and says the delivery with no player running too.

- **A show's analysis, the comparison of two versions and the DSL reference are in mtrack-core**:
  `lighting::analyze` (where the rig goes dark, each group's and layer's share), `lighting::diff`
  (two versions compared by resolved time) and `lighting::dsl_reference` (the `.light` format's
  reference, filled from the parser's tables) moved from the player into mtrack-core unchanged.
  MCP's `analyze_show`, `diff_shows` and `lighting_dsl_reference` answer as before, and the
  Nonchord hub can give the same answers without a player.

- **A fixture type's rename changes only the type in each venue line that names it**: the
  type's word is replaced where it is written, so a wrapped fixture line keeps its layout; the
  rest of the line was written anew before.

- **`mtrack migrate` writes the venue it makes from inline fixtures as mtrack writes any venue**:
  the fixtures in patch order (they were in name order), each line read back before the file is
  written.

- **The song list reads waveforms as their rows come into view**: it asked for every song's at
  once, and on a cold cache each one decoded the song's audio on the player, which may be
  playing. They load two at a time, and leaving the page drops what has not been read.

- **The first save to a legacy `mtrack.yaml` moves it into the profile layout**: a config with
  top-level `audio`, `midi`, `track_mappings` and the rest and no `profiles:` had any save (a
  playlist switch, a track gain, an edit from the web UI, gRPC or MCP) add a `profiles:` block,
  keep the top-level keys, which that makes ignored, and drop a top-level `status_events`. Now
  the first save folds those keys into one profile, `status_events` with them, and keeps the file
  as it was as `mtrack.yaml.bak`. The log says so, and so does the reply to a save from the web UI's
  config editor, gRPC (a new `migrated` field of `UpdateConfigResponse`) or MCP (`migrated`); a
  playlist switch or a fader move says so in the log only. Profile files, the playlists directory
  and lighting are still `mtrack migrate`'s, on request. Setting the first device on a config with
  none now starts a profile, rather than writing the legacy keys.

- **Breaking: the web UI answers only to the player's own names.** A request whose `Host` is not
  an IP address, `localhost`, the machine's hostname or its mDNS name (`<hostname>.local`, or
  `<hostname>-2.local` as avahi renames a second machine of one name) is refused with `403`, so a page on another site cannot reach the player through DNS rebinding and unlock
  it or rewrite its config. If you reach the web UI by a name of your own (a DNS entry for the
  stage machine, say), start the player with `--web-allowed-host <name>`, once for each name; the
  `403` says which.

- **Breaking: an MCP `bearer_token` is no longer served by the config reads.** `GetConfig`, every
  config write's reply, `GetProfileFile` and the MCP `get_config` tool show it as `(hidden)`,
  since they answer on the unauthenticated gRPC port and the web UI, and serving the token let
  anyone on the network through the MCP server's one guard. Sending `(hidden)` back keeps the
  stored token, so saving a config or profile from the web UI keeps it as before. A client that
  read the token from the config must now be given it some other way.

- **Building from source no longer reaches buf.build**: the web UI's protocol bindings are
  generated by the protoc-gen-es in its own npm dependencies, at the version its lockfile pins, so
  `make build` works offline and gives the same bindings every day. `buf` is one of those
  dependencies too, so `setup.sh --dev` no longer installs it globally; `scripts/install-wasm-tools.sh`
  installs the pinned wasm-pack and wasm-bindgen CLI the rules module needs.

- **The player's edits keep what they do not change**: every write of a song, playlist,
  `mtrack.yaml` or hardware profile by the gRPC services, the web UI, MCP and `mtrack migrate` goes
  through mtrack-core's operations, so a save changes only what it changes and a file's comments
  and keys mtrack does not know are kept; they were rewritten whole. A song and a playlist are
  read and checked by mtrack-core's rules, not a copy of them. The player's own YAML editors (the
  gRPC song settings' tree of the file, MCP's line editor for a song's light shows) are gone. A
  test fails when the player serialises YAML anywhere else. A file the operations cannot edit is
  written anew, and the log says so.

- **An effect made a `move` in the timeline editor is aimed straight ahead**: changing an
  effect's type to `move` gives it `pan: 0deg, tilt: 0deg` when it keeps no target, so the show
  still plays, where it was a move with nowhere to go until a target was typed.

- **The lighting engine does far less work for every frame**: a fixture's channels, a frame's
  fixtures and an effect's targets are found by a name held once for the life of the player and
  compared as a pointer, where each was found by hashing its name's text, thousands of times a
  frame. A frame also no longer copies every fixture's state, works out again which channels go
  dark or names a pixel fixture's cells again, and the stage view's reading of a frame follows a
  layout worked out once for each fixture. On a test rig of sixteen moving heads, eight eight-cell
  pixel bars and twenty-four pars, rendering a frame and reading it for the stage view each take
  about a third of the time they did. What the rig is sent and what the stage view shows are
  unchanged. The names a player has loaded (channels, fixtures, cells) are kept until it exits.
- **The player's hardware-free code is a crate of its own, `mtrack-core`** (`crates/mtrack-core`):
  the configuration files' types and loaders, tempo maps, positions, the light show language (its
  parser, effects and fixture types) and the file helpers they share moved there from `src/`. What
  they do is unchanged; what the player uses across the new boundary became `pub`, and the
  constructors and write faults its tests use are behind the crate's `test-util` feature. The player
  re-exports each module at the path it had, so every `mtrack::…` path is still there, and some that
  were private are now public (`mtrack::config::player`, `mtrack::lighting::parser::utils` and the
  like). The crate builds with no audio, MIDI, DMX or Bluetooth library, and CI reads its
  dependencies, for every target and feature, to hold it to that. A log line from the moved code
  names `mtrack_core::…` as its target where it named `mtrack::…`: the default filter
  (`mtrack=info`) takes both, and a filter of your own on a moved module
  (`RUST_LOG=mtrack::config=debug`) has to name `mtrack_core::config` now. It is
  published to crates.io with each `mtrack` release, at the same version and just before it,
  because crates.io takes no crate whose dependency it does not have; it has no stable API of its
  own.
- **Songs, playlists and the light show engine are in `mtrack-core` too**: loading a song (its
  config, its audio files' lengths and channels, its click-derived beat grid, its MIDI file and its
  light shows), playlists, the song cache, the effect engine, the timeline of a song's shows and the
  lint moved there with what they are built from (sample sources and audio decoding, crossfades, the
  metronome and the pilot, MIDI playback timing, the store of MIDI-set DMX values), so a project can
  be loaded, its shows linted and run through the engine, with no hardware. Audio devices and the
  mixer, MIDI devices, DMX output, the controllers, the offline evaluation against a venue and
  `mtrack verify` stay in the player, and the same `mtrack::…` paths are re-exported. One call
  changed for code that uses `mtrack` as a library: `Song::to_proto` is now the method of a trait,
  `mtrack::songs::SongProto`, which has to be in scope to call it. More of what was private to the
  crate is public through those paths (among it `EffectEngine::replay_sampled`,
  `timeline::effect_ends`, `MidiSheet::precomputed` and the DMX frame rate), and the moved modules
  log as `mtrack_core::songs`, `mtrack_core::playlist`, `mtrack_core::lighting::engine` and so on,
  as above.
- **The web UI's light view reads the gRPC stream `WatchStage`**: the stage plot, the 3D view,
  the fixture test and the lighting editor's live plan now take the stage (the venue's fixtures,
  their values, poses and cells) from the same gRPC-Web stream the phone app uses, instead of the
  websocket's JSON. The stream is opened when a page first shows the stage and closed a few seconds
  after the last page that does goes away, so the Songs and Config pages do not hold it open.
  Frames arrive at the player's own rate (20 a second). Arrival timing can be read in the browser
  console with `?stageTiming=1` (`window.__stageTiming.summary()`).
- **The web UI's live feeds are gRPC too**: the dashboard's playback, log lines, waveform, show
  reloads and the build, hardware and controller status now come from one `Watch` gRPC-Web
  stream per tab, instead of a websocket and a poll of the status route. The status page and the
  health dot update within about a second of a change instead of every five seconds, and the
  connection indicator and the "connection lost" banner follow that stream. The status page's
  Refresh button opens the stream again, which sends everything as it is now. A reverse proxy in
  front of the web UI must pass streamed responses without buffering them, as it had to for the
  websocket.

### Removed

- **Breaking: the web API (`/api`) is gone, and the lighting assets moved.** The routes removed
  above were all of it but one: the 3D models, rig descriptions and thumbnails of the lighting
  asset store, which were `GET /api/lighting/assets/<path>`, are now `GET /lighting-assets/<path>`
  on the web port, with the same file types, size cap, containment, content types and
  caching. Nothing is served under `/api` any more: a request there gets what any unknown path gets (the web UI's page for a
  path without an extension, a 404 for one with). What the web server answers is now the page and
  its files, gRPC-Web for the three services and the health check, `PUT /uploads/<id>`,
  `GET /downloads/<id>` and `GET /lighting-assets/<path>`; the last three are not checked against
  the lock (an upload or download id comes from a call that is, and the assets are a read), and
  every other operation is held to the lock by the gRPC services alone. A script, a bookmark or a
  reverse proxy rule that named `/api/` should use the gRPC calls listed above, and
  `/lighting-assets/`. The `GetLightingAsset` RPC is unchanged. See [gRPC](docs/src/interfaces/grpc.md).
- **Breaking: the web API's routes for light show files, validation, evaluation, readiness, fit,
  groups and the fixture test**: `GET`, `PUT` and `DELETE /api/lighting/<name>`,
  `POST /api/lighting/validate`, `GET /api/lighting/readiness`, `GET /api/lighting/fit`,
  `POST /api/lighting/evaluate`, `GET /api/lighting/groups`, `POST` and
  `DELETE /api/lighting/fixture-test` and `GET /api/lighting/fixture-test/options` are gone; the
  web UI calls `LightingService` for them. A script that used them should call `GetLightShow`,
  `SaveLightShow` and `DeleteLightShow` (the text is the `source` string; a show that does not
  parse is `INVALID_ARGUMENT` with the problems in the message, where `PUT` answered 400 with an
  `errors` list), `ValidateLightShow` (which now answers `valid` and `errors` as a normal reply,
  where the route answered 400 for a show that does not parse), `GetLightingReadiness`,
  `GetLightingFit`, `EvaluateSongLighting` (was `evaluate`: the song and `times` in seconds),
  `ListLightingGroups`, `StartFixtureTest` (its controls are typed fields, with channel levels in
  `levels`; a refusal's reason is in the `x-refusal-reason` metadata, where the route's body had
  `reason`), `StopFixtureTest` and `GetFixtureTestOptions`, over gRPC or gRPC-Web; for example
  `grpcurl -plaintext -d '{"name":"my_song/lighting/show.light"}' host:43234
  player.v1.LightingService/GetLightShow`. A locked player is `FAILED_PRECONDITION` where it was
  HTTP 423. See [gRPC](docs/src/interfaces/grpc.md).
- **Breaking: the web API's routes for fixture types and their settings**: `GET`, `PUT` and
  `DELETE /api/lighting/fixture-types/<name>`, `GET /api/lighting/fixture-types`,
  `GET /api/lighting/fixture-types/<name>/gdtf` and `GET` and
  `POST /api/lighting/fixture-types/<name>/settings` are gone; the web UI calls `LightingService`
  for them. A script that used them should call `ListFixtureTypes`, `GetFixtureType`,
  `SaveFixtureType` (the file's text as `dsl`, or the channel-map form as `channel_map`;
  `file_form` is the old `?ext=`, `from` and `venues_dir` the old query of a rename),
  `DeleteFixtureType`, `GetFixtureTypeGdtfDetails` (was `/gdtf`), `GetFixtureTypeSettings` and
  `SaveFixtureTypeSettings` (the old `If-Match` is `expected_revision`, the old `venue_versions`
  `venue_revisions`; a changed record or venue file is `ABORTED`, where the route answered 409 with
  `conflict`). `dir` and `venues_dir` are request fields with the old meaning and the same checks.
  A refusal is a status with the same message the route's `error` carried (a file that is not
  its type's alone is `FAILED_PRECONDITION`, a text that does not parse `INVALID_ARGUMENT`); the
  extra fields of the old 409 body (`read_only`, `files`, `others`) are in the message only. A
  channel-map save no longer accepts offsets that are not whole numbers or are negative, which the
  typed message cannot say. For example `grpcurl -plaintext -d '{"name":"Par"}' host:43234
  player.v1.LightingService/GetFixtureType`.
- **Breaking: the web API's routes for venues and the MVR export's summary and keep**:
  `GET /api/lighting/venues`, `GET`, `PUT` and `DELETE /api/lighting/venues/<name>`,
  `GET /api/lighting/venues/<name>/patch`, `GET /api/lighting/venues/<name>/scene`,
  `POST /api/lighting/venues/<name>/aim-points`, `GET /api/lighting/mvr/export/summary` and
  `POST /api/lighting/mvr/export/keep` are gone; the web UI calls `LightingService` for them. A
  script that used them should call `ListVenues`, `GetVenue`, `SaveVenue` (the file's text as
  `dsl`, or the fixtures as rows in `form`; the old JSON body is `form`, with `tags`, `position`,
  `rotation`, `mode` and `beam_angle` on each row, and `from` is the old query of a rename),
  `DeleteVenue`, `GetVenuePatch` (`fixture_types_dir` is the old query), `GetVenueScene`,
  `AddVenueAimPoints`, `GetMvrExportSummary` and `KeepMvrExport`. The old `If-Match` is
  `expected_revision` and the old `version` is `revision`; a file that has changed since is
  `ABORTED` with its current revision in `x-current-version`, where the route answered 409 with
  `conflict`. `dir`, `venues_dir` and `fixture_types_dir` are request fields with the old meaning
  and the same checks. A refusal is a status with the message the route's `error` carried (a file
  that is not its venue's alone is `FAILED_PRECONDITION`, a text or a venue that does not hold
  `INVALID_ARGUMENT`); the extra fields of the old 409 body (`read_only`, `file`, `others`) are in
  the message only. A keep that finds the file already there is no longer an error: the answer
  names it as `existing` instead of `kept`. A venue's fixtures are rows with numbers, so a figure
  that is not a number, or a mode that is not a string, can no longer be sent; an empty list of
  fixtures is a venue with none, where a body without `fixtures` was refused. The listing answers
  empty `errors` and `revisions` for a directory that is not there, where the route left them out.
  For example `grpcurl -plaintext -d '{"name":"house"}' host:43234
  player.v1.LightingService/GetVenue`.
- **Breaking: the web API's routes that carried file bytes**: `PUT /api/songs/<name>/tracks/<file>`
  and `POST /api/songs/<name>/tracks` (multipart), `PUT /api/samples/upload/<file>`,
  `POST /api/lighting/gdtf/import`, `POST /api/lighting/mvr/inspect`,
  `POST /api/lighting/mvr/import` and `GET /api/lighting/mvr/export` are gone, with the multipart
  forms. Calls are gRPC and bytes are HTTP: a file is announced with `ConfigService.BeginUpload`
  (its `purpose` `TRACK` of a `song`, `SAMPLE`, `GDTF_IMPORT`, `MVR_INSPECT` or `MVR_IMPORT`, its
  `file_name`, and its `size`, which is required), which answers an `upload_id` and a `path`;
  the bytes are the body of `PUT <path>` on the web server (the web port, not the gRPC port, serves
  it); and the call that uses the file names the upload: `AddTrackFiles` (replaces both track
  routes; it answers `replaced` for each file, where the single route's `status` said `replaced`
  and the multipart route's did not), `AddSampleFile`, `LightingService.ImportGdtf` (the old
  `?name=` is `name`), `InspectMvr` and `ImportMvr` (the old form fields are `options`: `name`,
  `origin_mm`, `venues_dir`, `fixture_types_dir` and `keep`, and `write` is a field of the
  request). The answers are typed messages with the routes' fields; a sample's no longer says
  `status: "uploaded"`. An MVR export is `ExportMvr`, which stages the archive and answers a
  `path` (`/downloads/<id>`) to `GET` from the web port, as often as needed for ten minutes. For
  example:

  ```
  $ grpcurl -plaintext -d '{"purpose":"UPLOAD_PURPOSE_SAMPLE","file_name":"kick.wav","size":441044}' \
      host:43234 player.v1.ConfigService/BeginUpload
  { "uploadId": "9f0c…", "path": "/uploads/9f0c…" }
  $ curl -sf -T kick.wav http://host:8080/uploads/9f0c…
  $ grpcurl -plaintext -d '{"upload_id":"9f0c…"}' host:43234 player.v1.ConfigService/AddSampleFile
  { "file": "kick.wav", "path": "samples/kick.wav" }
  ```

  The name and song are checked by the same rules as before, when the upload is announced and
  again when it is used. An upload nobody uses is dropped ten minutes after its last byte (ten after
  `BeginUpload` if none was sent), at most 32 uploads and staged downloads are pending, a GDTF may
  declare at most 256 MiB and an MVR 512 MiB, what the importers open (an MVR to inspect while the
  player is locked, 128 MiB), a body longer than announced is refused (413) and one shorter is
  refused by the call that uses it. `BeginUpload` is refused while the player is locked
  (`FAILED_PRECONDITION`, as HTTP 423 was) for every purpose but `MVR_INSPECT`, and so are the
  calls that use an upload, but `InspectMvr`; `ExportMvr` is open, as the `GET` was. See [gRPC](docs/src/interfaces/grpc.md#files).
- **Breaking: ten web API routes nothing in mtrack called**: `GET /api/config`, `PUT /api/config`,
  `GET /api/config/parsed`, `POST /api/config/validate`, `PUT /api/config/audio`,
  `PUT /api/config/midi`, `PUT /api/config/dmx`, `PUT /api/config/controllers`, `GET /api/lock` and
  `GET /api/lighting` (the list of `.light` files). The web UI never
  used them. A script that did should use the gRPC `GetConfig`, `UpdateAudio`, `UpdateMidi`,
  `UpdateDmx` and `UpdateControllers` calls (see [gRPC](docs/src/interfaces/grpc.md)), which
  `GetConfig` also reads the YAML with its checksum for, and read the lock from the gRPC `Status`. Replacing the whole config file in one
  request has no equivalent; edit the file on disk, or save by section.
- **Breaking: the web UI's websocket (`/ws`) and `GET /api/status`**: both are gone. Anything
  that read the websocket (a script, a dashboard of your own) should open the `Watch` gRPC stream
  instead: it carries the same playback status, log lines, waveforms and reload notices as
  messages of the `WatchEvent` protobuf, and `WatchStage` carries the stage (the websocket's
  `metadata` and `state` messages went earlier in this release). The venues directory the
  `metadata` message named is not on the stream: a client that saves venue edits reads and writes
  the venue through `GetVenue` and `SaveVenue`, which use the configured directory when none
  is given. `GET /api/status`'s build, hardware and controller status is the `hardware` event of
  `Watch`, which opens with it and sends it again when it changes
  (`grpcurl -plaintext -d '{"topics":["WATCH_TOPIC_HARDWARE"]}' host:43234
  player.v1.PlayerService/Watch`). To check that a player is up, use the standard gRPC health
  service (`grpc.health.v1.Health`, for `grpc_health_probe` and the like), or, with only `curl`,
  fetch the web UI's page (`curl -sf http://host:8080/`). See [gRPC](docs/src/interfaces/grpc.md).
- **Breaking: the web API's routes for playlists, the lock and the song list**: `GET /api/playlists`,
  `GET`, `PUT` and `DELETE /api/playlists/<name>`, `POST /api/playlists/<name>/activate`,
  `PUT /api/lock` and `GET /api/songs` are gone; the web UI calls the gRPC service for all of
  them. A script that used them should call `ListPlaylists` (with `detailed: true` for each
  playlist's song count and whether it is the player's own `all_songs`), `GetPlaylist` (with
  `with_library: true` for the songs a playlist could have and each one's tracks), `SavePlaylist`
  (`create: true` makes a new playlist and refuses a name that is taken; a playlist that does not
  exist is otherwise `NOT_FOUND`, where `PUT` made it), `DeletePlaylist`, `SwitchToPlaylist`,
  `SetLock` and `ListSongs` (with `detailed: true`, every song at once with its tracks, files, beat
  grid and sections, and a failed song's error in full), over gRPC or gRPC-Web; for example
  `grpcurl -plaintext -d '{"detailed":true}' host:43234 player.v1.PlayerService/ListSongs`. Each
  refusal is a status: a locked player is `FAILED_PRECONDITION`, a playlist that is not valid or
  names a song the player does not have is `INVALID_ARGUMENT`, a missing one is `NOT_FOUND`. See [gRPC](docs/src/interfaces/grpc.md).
- **Breaking: the web API's routes for the config store and its profiles**: `GET /api/config/store`,
  `POST /api/config/profiles`, and `PUT` and `DELETE /api/config/profiles/<index>` are gone; the
  web UI calls the gRPC service for them. A script that used them should call `GetConfig` (the YAML
  and its checksum), `AddProfile`, `UpdateProfile` and `RemoveProfile`, over gRPC or gRPC-Web; for
  example `grpcurl -plaintext host:43234 player.v1.PlayerService/GetConfig`. A write sends the
  checksum it read as `expected_checksum` and the profile as a JSON string (`profile_json`), where
  the route took a JSON body with the profile in it, and the checksum of `DELETE` in the query. Each
  refusal is a status: a checksum that is no longer the config's is `FAILED_PRECONDITION` (the route
  answered 409), a profile that is not valid or an index that is not there is `INVALID_ARGUMENT`
  (400), a locked player is `FAILED_PRECONDITION`, and a player with no config store
  `UNIMPLEMENTED` (503). A write that sends no checksum is a stale one, not a missing one. The
  answer of the three writes, `UpdateConfigResponse`, now also says which reload it was
  (`reload`: `applied`, `deferred` or `failed`), a song reload that failed beside it
  (`songs_error`), and for a deferred reload the generation it waits for (`awaits_reload`) and the
  process that counts it (`awaits_process`), as the routes' answers did; the fields it had are
  unchanged, and the section updates (`UpdateAudio`, `UpdateMidi`, `UpdateDmx`,
  `UpdateControllers`) answer them as well. See [gRPC](docs/src/interfaces/grpc.md).
- **Breaking: the web API's routes for the samples, the metronome defaults and the profile
  files**: `PUT /api/config/samples`, `PUT /api/config/metronome`, `GET /api/profiles`, and `GET`,
  `PUT` and `DELETE /api/profiles/<file>` are gone; the web UI calls the new `ConfigService` for
  them (see Added). A script that used them should call `UpdateSamples`, `UpdateMetronome`,
  `ListProfileFiles`, `GetProfileFile`, `SaveProfileFile` and `DeleteProfileFile`, over gRPC or
  gRPC-Web; for example `grpcurl -plaintext host:43234 player.v1.ConfigService/ListProfileFiles`.
  The samples and the metronome defaults are JSON strings (`samples_json`, `metronome_json`; an
  empty string or `null` removes the defaults), and a write sends the checksum it read as
  `expected_checksum`, as `UpdateProfile` does: a stale one is `FAILED_PRECONDITION`, and one
  not sent is a stale one, where the routes answered 400 ("missing expected_checksum"). A profile
  file's `If-Match` is `expected_version` and its `If-None-Match: *` is `create: true`; a save
  against a version the file has since left, and a create onto a file already there, are `ABORTED`
  (the routes answered 409), the first with the version the file is at in the `x-current-version`
  metadata. A new name that differs from a file only in case is `ALREADY_EXISTS`. A name or a
  profile that is not valid (a name that leaves the directory included) is `INVALID_ARGUMENT`, a
  missing file `NOT_FOUND`, and a config that sets no `profiles_dir` `FAILED_PRECONDITION` (the
  routes answered 503). The profiles directory is read from the config as it stands, not as it was
  when mtrack started, so a `profiles_dir` saved from the config editor is used at once. A save or
  delete answers `ProfileFileSaved`: the file's new version and the reload facts
  `UpdateConfigResponse` carries. See [gRPC](docs/src/interfaces/grpc.md).
- **Breaking: the web API's routes for the device lists, the audio probe, the trigger calibration
  and the controller restart**: `GET /api/devices/audio`, `POST /api/devices/audio/probe`,
  `GET /api/devices/midi`, `POST /api/calibrate/start`, `POST /api/calibrate/capture`,
  `POST /api/calibrate/stop`, `DELETE /api/calibrate` and `POST /api/controllers/restart` are
  gone; the web UI calls `ConfigService` for them. A script that used them should call
  `ListAudioDevices`, `ProbeAudioDevice`, `ListMidiDevices`, `StartCalibration`,
  `CaptureCalibration`, `StopCalibration`, `CancelCalibration` and `RestartControllers`, over gRPC
  or gRPC-Web; for example `grpcurl -plaintext host:43234 player.v1.ConfigService/ListAudioDevices`.
  The answers are messages, not JSON: a probe's `outcome` is the enum `ProbeOutcome`
  (`PROBE_OUTCOME_STREAMING`, `..._IN_USE` and so on) and the held device's health is the
  `AudioOutputHealth` the `Watch` stream carries; `stream_buffer_size` is a message of either a
  `StreamBufferKind` (`DEFAULT`, `MIN`) or a number of `frames`. A calibration's `duration` is
  absent for the 3 seconds the route defaulted to, and a `channel` of 0 or one the device does not
  have is `INVALID_ARGUMENT`. The refusals are statuses: a probe with no device is
  `INVALID_ARGUMENT`; a probe, or a controller restart, during playback is `FAILED_PRECONDITION`
  (the routes answered 409); a calibration for a device that is not there is `NOT_FOUND`, one for
  a format the device cannot stream or a channel it does not have `INVALID_ARGUMENT`, and one the
  device would not open for `UNAVAILABLE` (the routes answered 400 for all three); a capture or a
  stop with no session, or a stop before a capture, is `FAILED_PRECONDITION` (400), and its
  message names the RPC to call first where it named the route. The probe and the calibration
  calls are refused while the player is locked, as the routes were; the device lists and the
  controller restart work while locked, as the routes did. The calibration walks through at most
  one session at a time for the whole player, whichever port the calls arrive on. See
  [gRPC](docs/src/interfaces/grpc.md).
- **Breaking: the web API's Bluetooth pairing routes**: `GET /api/bluetooth`,
  `POST /api/bluetooth/pairing` and `DELETE /api/bluetooth/devices/{address}` are gone; the web UI
  calls `ConfigService` for them. A script that used them should call `GetBluetooth`,
  `SetBluetoothPairing` (`open`, and `seconds` for the time, kept between 10 and 600, 120 when
  absent) and `ForgetBluetoothDevice` (`address`), over gRPC or gRPC-Web; for example
  `grpcurl -plaintext -d '{"open":true}' host:43234 player.v1.ConfigService/SetBluetoothPairing`.
  All three answer a `BluetoothStatus` message (`configured`, `running`, `error`, the `pairing`
  window and the `devices`) where the routes answered the same fields as JSON. `GetBluetooth` is
  open while the player is locked; opening or closing the window and forgetting a phone are
  refused while locked (`FAILED_PRECONDITION`, as the routes answered 423). The other refusals
  are statuses: Bluetooth not running is `FAILED_PRECONDITION` (409), an address that is none
  `INVALID_ARGUMENT` (400), one that is not a phone paired with the player `NOT_FOUND` (404) and a
  radio stack that refused `UNAVAILABLE` (502). The pairing calls are on both ports, and are not
  reachable over Bluetooth. See [gRPC](docs/src/interfaces/grpc.md).
- **Breaking: the web API's routes for a song's config, files, waveform and tempo guess, and for
  browsing and importing**: `GET`, `POST`, `PUT` and `DELETE /api/songs/<name>`,
  `GET /api/songs/<name>/waveform`, `/tempo-guess` and `/files`, `POST /api/songs/<name>/import`,
  `GET /api/browse`, `POST /api/browse/create-song` and `POST /api/browse/bulk-import` are gone;
  the web UI calls `ConfigService` for them. A script that used them should call
  `GetSongConfig`, `CreateSong`, `SaveSongConfig`, `DeleteSong`, `GetSongWaveform`,
  `GuessSongTempo`, `ListSongFiles`, `ImportSongFile`, `BrowseDirectory`, `CreateSongInDirectory`
  and `BulkImportSongs`, over gRPC or gRPC-Web; for example
  `grpcurl -plaintext -d '{"name":"My Song"}' host:43234 player.v1.ConfigService/GetSongConfig`.
  The song's YAML is a string (`yaml`) in the request and the answer, where the routes took and
  gave `text/yaml`; the song's name is a field, so a nested song's `Artist/Album/Song` needs no
  escaping. The answers are messages, not JSON: file kinds are the enum `FileKind`, a waveform is
  the `Waveform` message `Watch` carries (packed floats), and a tempo guess is typed
  (`GuessSongTempoResponse`). A song with a config file that is gone answers `GetSongConfig` with a
  `summary` where the route answered a JSON summary in place of the YAML. The writes, the imports
  and the creates are refused while the player is locked, and the reads are open, as the routes
  were. The refusals are statuses: a song or folder that is not there is `NOT_FOUND`; a name,
  path, file type or config that is not valid is `INVALID_ARGUMENT` (an import source outside the
  project, a file that is not a file and a config with several problems included: the problems
  are in the message, separated by `; `); a song or config that exists, or a name another song
  holds, is `ALREADY_EXISTS` (the name is in the `x-taken-name-bin` metadata, where the routes
  answered 409 with `taken`); a delete of the song playing, a save over a `song.yaml` that is
  another song's, and a beat grid with too few beats to guess from are `FAILED_PRECONDITION` (409
  and 422). The routes had no version to check and the RPCs add none: the last save wins, as it
  did. See [gRPC](docs/src/interfaces/grpc.md).

### Fixed

- **A track that falls silent comes back in time**: when a song's file could not be read in time (the
  disk is slow, or busy with something else), its tracks carried on from where they had stopped, and
  were late against the other tracks, the lights and MIDI for the rest of the song. They now pass over
  what was missed. While the disk stays too busy to catch up, they stay silent rather than play late. The log warns when a track falls silent and when it is back, where it said nothing.
- **A song stops when one of its files fails part-way, wherever in the file that is**: when the last
  of what could be read did not fill an audio buffer, the track was taken to have ended, and the
  song played on without it.
- **Large files are written to the disk a little at a time**: a show pulled with `mtrack pull` or
  `mtrack hub pull`, an upload or a copy made in the web UI, and a published version go onto the
  disk every four megabytes. The system saved them up and wrote them in one go, up to half a
  minute later, and a song playing from the same SD card fell silent meanwhile.

- **A click track's tempo is read to the sample, and its bars from every accent**: click analysis
  placed each click at the middle of the 512-sample window it was loudest in, so a beat was up to a
  hop (5.8ms at 44.1kHz) off its click, by a different amount each time, and mostly late: a song
  guessed from a click that starts at once got a `start` of up to 7ms, and its tempo was off by up
  to 0.1 BPM (132 read as 132.1, 97.5 as 97.58). The accent was then told by pitch over a window
  centred on that late time, which for some clicks held more silence than for others, so an accent
  could read as a plain click: a plain 4/4 click at 120 was guessed as an 8/4 first bar and a change
  to 4/4 at bar 2, and a 6/8 click as 4/4 with a tempo change every bar. A click's time is now its
  first sample, and its pitch is measured from there. A click with six to a bar is guessed as 6/4 at
  the click's tempo, which plays its bars where 6/8 at half that tempo would. Beat grids cached in
  `.mtrack-cache.json` by an earlier version are analysed again.

- **What changed says the song that moved, a new song's sections and lights, and a cue's bar
  with no tempo, in mtrack-core**: `project::changes` now says two neighbouring songs swapped as
  the one that went up ("Undertow to the top", not "Breakwater down one"); it said the other. A
  song new in the later state is followed by a `SectionAdded` for each of its sections and a
  `LightShowAdded` for each of its light shows, which were left unsaid, so someone who did not
  have the song saw only its tracks. A cue written at a bar is placed at that bar (`Place::bar`,
  `beat`, `section`) though its song has no tempo, as in one edit of a light show whose song
  takes its beats from its click, where it was placed nowhere. `Place::starts_section` says a cue
  is at the very start of its section, and `CueSummary::look` which look (`edit::looks`) a cue
  is, if it is one, so a section's look changing can be said as that. The Nonchord hub says
  these.

- **`mtrack verify` says when a song does not load**: a song the player cannot load (a light show
  that does not parse, a track file missing, a crossfade naming no track) is skipped whole when the
  player starts, its audio, MIDI and lights all, but `verify` checked only the songs that loaded and
  could report "All N song(s) passed" without it. Each one is now an error, under the new `loads`
  check (`--check loads`), naming the song and why, and `verify` exits 1.

- **`mtrack verify-light-show` reads a song's show with the song's tempo**: a show timed in bars
  with no `tempo` block of its own, which the player counts by its song's tempo map or click, failed
  here with "requires a tempo section" although it played. When a song config in the show's folder
  (or the nearest one above with a song config) names it, the show is now checked with that song's
  tempo, as the player loads it, and a song that does not load is reported as such. mtrack-core's
  `songs::song_of_show` finds and loads the song.

- **A look or a first pass at a song's lights is refused with no tempo to count bars by**:
  `edit::looks::apply_look` and `first_pass` write cues and lengths in bars, so with no tempo given
  and none in the file they wrote a show the player would refuse, skipping the song with it. They
  now refuse with the new `LookError::NoTempo`, unless the file has a `tempo` block or an
  `include` that may bring one.

- **A click track with no accent has bars**: click track analysis took the minority of two kinds
  of click as the downbeats even when every click sounded alike, so the small differences in how
  each was caught put bar lines at random, or none at all. A song with such a click had beats but
  no tempo map, its sections had no bars to sit on, and a light show cued in bars on it would not
  parse ("requires a tempo section"). Now two kinds of click must differ by at least 15% to be
  told apart, and a click with no accent is read as bars of four from its first click.

- **Setting a part of a config file whole keeps the rest of it as written**: `edit::profile` and
  `edit::config`'s `SetPart` wrote the part anew from its value, so routing one track in a
  profile's `audio` re-sorted its keys, wrote `[5, 6]` as a list a line, and dropped quotes and
  comments across the whole part. The part is now brought to its new value key by key, as `bring`
  already did, so only the lines that change change; a list of plain values goes on its key's line
  when the map around it writes its lists so. A part that cannot be brought so is written anew, as
  before.

- **An edit to a light show changes only what it edits**: saving a `.light` file from the web
  UI's lighting editor, or an edit through `mtrack-core`'s light show operations (as the Nonchord
  hub makes one), wrote the whole file in the writer's own layout, so one colour changed in a file
  indented by two spaces rewrote every indented line, and a file saved untouched was reformatted
  too. A save now writes over the file as it was: the lines an edit changed are written, at the
  file's own indent and line ends, and every other byte is kept, blank lines and a line's own
  spacing included; a file saved untouched is saved as it was. Text typed in the Raw DSL tab is
  saved as typed. `writer::write_over` is the writer this is done by, and
  `edit::light_show::checked` takes the file's text the edit was made to, to write over.

- **`mtrack verify` flags a track mapped to no channels**: a profile's `keys: []` sends `keys`
  nowhere, as no entry does, but `verify` passed it and the warning a song logs as it starts
  left it out. `verify` now names it ("is mapped to no channels in track_mappings") and the
  warning lists it among the silent tracks, by the rule `audio::routing::is_routed` that
  mtrack-core's routing answers by.

- **A pull that cannot reach the hub says what the rig is left on**: with the hub down or the
  network gone, `mtrack hub pull` said only "talking to the hub failed: error sending request for
  url (...)". It now says the hub at that address can't be reached and why (Connection refused),
  that nothing here was changed, and which revision the rig is still on and plays from its own
  copy (or that it has none from the hub yet), and to pull again once the hub can be reached. An
  upload, a pairing or any other request that cannot reach the hub says "the hub can't be
  reached" too.

- **A previewed strobe on a fixture with no strobe channel flashes its colour**: the Preview, the
  gRPC `EvaluateSongLighting` and the Nonchord hub's 3D view gave such a fixture's channels as they
  were at the instant asked for, dark in the off half of its cycle, so the Preview flashed it dark
  on dark about half the time, and the hub's view, sampling a song 30 times a second, flashed a
  strobe faster than 15 Hz irregularly. They now give the colour beneath the strobe, beside its
  rate, as they do for a fixture with a strobe channel. `lighting::evaluate::evaluate_with_system`
  takes `SoftwareStrobes` to say which; MCP's `evaluate_show` still gives the bytes the rig is
  sent. What the rig is sent does not change.

- **Renaming a venue renames it in the profiles too**: a profile whose `current_venue` named a
  venue kept the old name when the venue was renamed (the web UI's venue editor, gRPC's
  `SaveVenue` with `from`, MCP's `write_venue` with `from`), so the next time it loaded it had no
  venue and the rig stayed dark. A rename now also changes `mtrack.yaml` or the profile's own file,
  on that one line, and the running engine plays on against the venue under its new name.

- **A value changed in a config keeps the comment beside it**: a save that changes one setting of
  `mtrack.yaml`, a profile or a song (`volume: 0.5  # quiet`) wrote its line anew and lost the
  comment on it; the comment now stays.

- **A file at another sample rate than the audio interface's plays on time**: the resampler's own
  delay was played before it, so the file was late against its MIDI, its click, its light show and
  the song's tracks at the interface's rate, by about 3 ms with the default resampler and 7 ms with
  `audio.resampler: fft` at 44.1 to 48 kHz, and it ran on past its end by up to a block of silence
  (20 and 13 ms). It now starts and ends where the file does. A show nudged later to match the late
  audio will now be that much off: take the nudge back out.

- **A venue saved as text is refused at a universe or address of 0**, as the venue editor's form
  already refused it: no universe has address 0, so such a fixture's first channel was never
  sent, and only the next load said so.

- **`mtrack migrate` refuses an inline fixture whose patch does not read**, naming it and what it
  says, rather than writing a venue file the loader would not take.

- **A phone that subscribes over Bluetooth and asks at once is answered**: a response that went
  out as the phone's subscription arrived could be dropped as heard by nobody.

- **The MCP server's token check no longer shows the token's length in its timing**: a token of
  the wrong length was refused at once, faster than one of the right length.

- **The lighting timeline places the pointer's time where the pointer is**: the time the toolbar
  shows under the pointer, and the point Ctrl and the wheel zoom about, were 20 pixels to its
  right, and an offset's menu opened 20 pixels left of its marker.

- **A fixture type or venue may be called `lock`, `validate` or `activate`**: the names were
  refused as clashing with web API routes that no longer exist.

- **A lighting configuration that fails to load says so in the log**: the player went on without
  its venues and fixture types, so no fixture lit, with no line saying why.

- **`mtrack playlist --help` says what it does**: it checks a playlist against the songs and
  prints it; the help said it played a song.

- **The error for DMX dropped on an unconfigured universe reads as one sentence**: "Dropping DMX
  for universe N: the venue patches fixtures there, but this profile configures no such
  universe" had a run of spaces in the middle.

- **A build no longer asks for libudev or OpenSSL, and the Debian package no longer depends
  on `libudev1`**: nothing links either. The build's warnings, `setup.sh`, the installation
  docs and the package now name only ALSA and D-Bus.

- **`./setup.sh` checks for Node.js on every platform**: it reported setup complete on a Linux
  machine without npm, and `make build` then failed at `npm ci`. It now stops and says to
  install Node.js, as it does for Rust.

- **An edit made while a save is in flight is no longer marked saved**: the song config editor,
  the playlist editor, the Config page's profiles, samples and metronome, and the Groups page took
  what they held after the save answered as saved, so text typed or a song moved meanwhile was
  never sent, and leaving the page asked nothing. Now what was sent is what is saved, and a later
  edit stays, unsaved. A save of one section of the Config page also no longer reads the config
  back over another section's unsaved edits, nor a save answered after another profile was
  opened over that one's.

- **Leaving the Config page with only a metronome edit asks first**: the browser's leave prompt
  had its own copy of what counts as unsaved, without the metronome.

- **The dashboard is live again after Back**: a page restored from the browser's back/forward
  cache kept its playback and stage streams closed while showing them connected. Both open
  again when the page is shown, and the playback stream shows itself disconnected while the page
  is hidden.

- **A venue file shows its moving heads as movers**: the stage plot of a venue that is not
  running decided which fixtures move by a rule of its own (written `pan` and `tilt` channels),
  so a GDTF moving head or a pan-only fixture drew as fixed, with fixed-fixture controls. It now
  takes what each fixture can do from the player. In the plot and the 3D view, a newer read of
  the file also always wins over an older one answering late.

- **A profile's empty lighting directory means the default, for every host**: editing another
  host's profile listed this host's venues for its current venue. The Lighting pages now leave
  the directory to the player, which reads this host's as the engine does.

- **A light show's time signature is held to the player's rule**: the tempo editor capped both
  numbers at 32, though a show may have any numerator over a denominator up to 64, and wrote a
  signature the parser refuses without a word. It now takes what the player takes, and says why
  it refuses the rest.

- **No save can take a lighting layer from a show that uses it**: a profile update refused one,
  but a DMX section update (gRPC `UpdateDmx`, MCP `update_dmx`), removing a profile, or deleting
  a profile file did not, and the songs whose shows named the layer then failed to load. Every
  save of the config is now held to the one check, against the layers each host would run after
  it: this one, each host a profile names, and any other. So a new profile file that would load
  ahead of the one a host runs, or a removed profile a host fell back from, is checked too. The
  refusal is `FAILED_PRECONDITION` over gRPC, as before.

- **A symlinked `mtrack.yaml` keeps every surface in one project**: the web UI's lighting
  editor, its file browser and gRPC's lighting service followed the link to the directory it
  points into, while the player, MCP and sample uploads used the directory the link is in. A
  venue saved from the web UI could land where the rig never loads it. All of them now use the
  directory the config path names, as the player does.

- **Saving a config change no longer crashes when a comment is indented under the part before
  it**: taking out a file's last part, when the part above it ended in an indented comment line,
  panicked, and otherwise took that comment out with it.

- **A change to one inline profile keeps the rest of `profiles:` as written**: changing one field
  of a profile written in `mtrack.yaml` rewrote the whole `profiles:` block, losing its comments,
  writing `~` for every unset field and adding `kind: hardware_profile`. Only the profile's field
  that changed is written now, where the profiles are written a key a line. A part mtrack writes
  anew (a new profile, or a `profiles:` it cannot change in place) leaves out the options that are
  not set.

- **`mtrack migrate` moves a top-level `status_events` into the profile**: the loader's warning told
  the operator to, and the migration left it where it was. Beside `profiles:`, it goes into each
  profile that has none of its own, which is what it was standing in for; beside a `profiles_dir`
  it stays, as the profile files are not rewritten.

- **OSC answers at most 16 senders, and only ones that sent OSC it acts on**: every UDP datagram's sender,
  even one that was not OSC, was added to the clients sent the status every 500 ms, and never
  taken off: a stream of datagrams from changing addresses on a shared stage network grew the
  list, and the traffic, without end. The docs also said nothing is broadcast by default; they say
  now that each control surface that sends the player OSC it acts on is answered; OSC to an
  address the player does not know earns its sender nothing, so it cannot push a control surface
  out of the 16.

- **The audio and trigger callbacks no longer wait on other threads' locks, free, or allocate as
  they play**: the audio callback took locks that fades, loop jumps and cuts held on ordinary
  threads while they walked every source, asked for a track's refill through a pool that
  allocated, and could free a finished track's decoder and close its file itself; the trigger
  input callback allocated for every audio frame and for every trigger it fired, and logged when its
  queue was full. On a loaded Raspberry Pi any of these could keep the callback past its deadline,
  which is a dropout. What allocation is left is once: when a callback first runs, or first meets a
  larger buffer than before. (Not measured on hardware.)

- **An output that fails stops the song, the other outputs with it**: on stage a partial
  failure is worse than a full one. When the audio failed at a song's start, the MIDI and the
  lights played the whole song without it, and when it panicked the song was reported a success; a
  MIDI or lighting failure was logged and the rest played on. Now an output that fails or panics
  stops the others with it: the song ends as failed, the playlist moves on without auto play, and
  the error is in the log. A MIDI port that fails to open at a song's start now stops the song
  rather than leaving it to play without its MIDI.

- **A track that fails to decode mid-song stops the song**: a decode error or a decoder panic
  ended that one track (logged as a warning) while the others, the MIDI and the lights played the
  song out, and the missing stem was found by ear. The song now stops with all its outputs, and
  the error says which song.

- **A MIDI port gone mid-song stops the song, and a failed send is an error**: every send to a
  MIDI output that disappeared failed silently (at debug level) while the audio and lights played
  on. The first failure of a run is now logged as an error, and three in a row, a port gone rather
  than a glitch, stop the song.

- **A stop with no ambient light leaves the stage dark**: with ambient in `auto` and none
  configured (or `ambient: false` in the playlist), a stop held the stopped song's look until the
  next song. A stop, or a song that failed, now fades the stage to dark over 1 s; a song that ends
  by itself still leaves its last frame lit.

- **A fixture patched past address 512 no longer stops the lights**: the venue loaded, with the
  warning that its last channels are never sent, and then every frame of the effects loop panicked
  on those channels, so no light changed again. Its channels up to 512 play and the rest are not
  sent, as the warning says. A fixture test of such a fixture lists only the channels up to 512. A
  fixture patched at address 0, which no universe has, is now reported with the venue's other
  patch problems.

- **The lights come back after olad restarts**: the player only tried to reconnect to olad when
  a light changed, so a held look never brought it back, and once back it sent only the one
  universe that changed. It now retries on its own every few seconds and, once back, sends every
  universe's look.

- **A lighting reload cannot panic the effects loop**: when a reload dropped the old lighting
  engine during an effects-loop frame, the loop's thread was left to join itself, which panics.

- **A GDTF whose geometries reference each other in a fan no longer takes the player down**: a few
  kilobytes of description whose references fan out level on level (ten per level, seven levels)
  drew ten million nodes for the fixture's 3D view, and the allocation aborted the player, from
  an upload, an MVR import or a project pulled from the hub. A fixture draws at most 16,384 nodes
  now, and says so in its warnings past that.

- **A `.light`, `.fixture` or `.venue` file nested thousands deep is refused, not fatal**: steps
  or blocks nested past what the parser's stack could hold overflowed it and aborted the whole
  player, from an upload, a save or a project pulled from the hub. The file is now refused with an
  error ("stack limit reached"), as any other file that does not parse, and nesting a real show
  uses still reads.

- **A song whose tempo starts too late for a time is an error in that song**: a `tempo.start`
  of more seconds than a time can hold (`1e20`) panicked while the song loaded, which took down
  the whole song library's load and any save that checked the song. It is now that song's error,
  saying the start is longer than any song, and the other songs load.

- **An MVR's embedded GDTFs are held to a budget together**: inspecting or importing an MVR read
  each embedded GDTF (up to 256 MB each, decompressed) and kept them all, those that failed to
  parse too, so a small archive of highly compressible entries could exhaust a Pi's memory. They
  may come to at most 512 MB together now, the size of the largest MVR accepted; an MVR whose
  GDTFs come to more is refused with an error saying so. The bytes of one that does not parse are
  let go.

- **The MVR view finds a mesh whose name the archive stored in another encoding**: an archive
  that stores a non-ASCII name ("Bühne.glb") without the UTF-8 flag lists it as cp437
  ("B├╝hne.glb"). The import's scenery already found such a mesh by its ASCII letters and digits;
  the venue view's deck bounds now find it the same way, through the one rule both share. The view
  also reads a mesh many objects use once, rather than once per object, and a scene that refers to
  meshes many times over no longer scans the archive for each reference: 100,000 references took
  23 seconds to resolve on a desktop, and take a fraction of one now.

- **An MVR's fixture specs and modes keep their escaped characters**: a GDTF file name or mode
  written with `&amp;`, `&lt;` or a character reference (as an MVR writer escapes `&`) lost the
  character on import, so "8 &amp; RGB" read as "8  RGB" and matched no mode of the GDTF. They read
  back whole now, and a reference to an entity the scene never declares is refused.

- **A light show reloads after the file watcher loses events**: when the watcher's backend reports
  that it missed events, the shows' files are checked for changes and reloaded if they changed,
  rather than waiting for the next event.

- **Fixtures added quickly to a venue are placed after one another**: in the web UI's venue form,
  Add Fixture places a fixture from a GDTF by its mode's addresses, which are read from the archive
  only once the first row of it is in the form. Rows added before that read finished (a quick second
  click, or a Pi slow to read the archive) sat one address apart, overlapping; Add Fixture now waits
  for the archive's modes, and for the list of fixture types, before placing a row.

- **A part of a config file taken out and put back lands where it was**: the inverse of taking out
  a whole part (a song's tempo map or other part, a playlist's ambient light) carries how many lines
  it was from the part after it (`gap`), so it comes back on its own side of a comment paragraph
  set apart from it by blank lines, rather than just above the next part's comments.

## [0.18.5] - 2026-11-25

Upgrade notes: what an existing setup can notice. Each is described in full below.

- **Pause in the web UI pauses.** The dashboard's pause button, Space and the mini player now hold
  the song where it is, and Play carries on from there. They used to stop it, so the next Play
  started the song from the top. The **Stop** button still rewinds to the top.
- **Stop after a pause answers with the song.** A gRPC `Stop` or MCP `stop` while a song is paused,
  or while a position is cued by a seek with nothing playing, clears that position and returns the
  current song. It used to answer "song not playing" (gRPC) or `"stopped": null` (MCP).

### Added

- **A `Pause` call on the gRPC player service.** It holds the current song's position for the next
  `Play`, as OSC's pause already did, and is allowed while the player is locked. The web UI's
  playback status carries `is_paused`, and the dashboard shows **Paused**.

### Fixed

- **The web UI's pause stopped the song.** The dashboard's pause button, Space and the mini player
  sent a stop, so the next Play started the song over. They now pause on the player's own clock,
  with the player locked or not. The song editor's preview pause did a stop and a seek, and resumed
  a little off where it stopped. It now pauses the same way.

## [0.18.4] - 2026-11-14

Upgrade notes: what an existing setup can notice. Each is described in full below.

- **A cue plays on the fixtures in its group that can do it.** A group that mixes kinds of
  fixture now plays a cue on every fixture that can take it, where one fixture that could not
  used to drop the cue for the whole group. Most visibly, a `color` cue on a group holding a
  dimmer-only fixture lights the rest of the group again (it went dark in 0.18.0 to 0.18.3), and
  the dimmer-only fixture takes the cue's level.
- **A CMY head shows the colour a cue names.** A cue naming some of red, green and blue and not
  the others (`red: 100%`) showed white on a fixture with cyan, magenta and yellow flags; it now
  shows the same colour as on an RGB fixture. Colours given whole (`color:`) look as before, up to
  one step of a flag at half levels.

### Fixed

- **A fixture that cannot do a cue sits it out; the rest of the group plays it.** 0.18.0 began
  refusing a whole effect when any one of its fixtures lacked what it needs, and counted a
  `static` naming red, green or blue as needing all three. So a `color` cue on a group with a
  dimmer-only fixture was dropped for every fixture in the group, and a fixture with only some
  colour channels (a mover with just `red`) got nothing from such a cue. Colour cycles, rainbows,
  strobes, chases and moves were refused for the whole group the same way. A fixture is now left
  out only of a cue it cannot do, and a cue is refused only when none of its group can, which is
  what the lint's `capability-gap` already reports. A `static` plays on any fixture that has one
  of the channels it sets: its level reaches a fixture with a dimmer or colour channels.
- **Every colour is the same colour on RGB and CMY fixtures.** A CMY fixture's flag left alone is
  open, that primary at full, where an RGB fixture's channel left alone is dark, so a cue naming
  some primaries and not others looked different on the two. A primary a cue does not name is now
  none of it on a CMY head too (its flag closed); flags a show sets itself (`cyan: 40%`) are
  driven as written. Each flag is the exact complement of the byte an RGB fixture is sent, so
  pink (255, 192, 203) is cyan 0, magenta 63, yellow 52.

## [0.18.3] - 2026-11-13

Upgrade notes: what an existing setup can notice. Each is described in full below. Run
`mtrack brightness-changes` on your project first; it lists every cue in your shows that will
look different, with how to keep the old look.

- **A colour on a higher layer is no longer dimmed by dimmers on the layers below it.** This is
  most visible on fixtures with a dimmer channel: a show that sets the level on `background` and
  replaces the colour on a higher layer now plays that colour brighter. To keep the old look, put
  the level beside the colour (`dimmer:` on the same effect or layer), or blend the colour with
  `blend_mode: multiply`.
- **On fixtures without a dimmer channel, a level that replaces sets the level.** A dimmer,
  pulse, chase or strobe with the default blend (`replace`) over a dimmed layer used to multiply
  with it; it now sets the level, as it always did on fixtures with a dimmer channel. Add
  `blend_mode: multiply` to keep the old result.
- **On fixtures with a dimmer channel, a colour with no dimmer running is at full.** It used to
  keep whatever dimmer value was last sent, so a fade-out that ended while its colour ran on
  stayed dark; it now comes back up. End the colour with the fade, or run the fade to the
  colour's end.
- **A level with no colour beneath it shows white**, on every fixture: a strobe, dimmer, pulse
  or chase over no colour no longer reuses the last colour sent (fixtures with a dimmer channel)
  or shows nothing (dimmers and pulses on fixtures without one).

### Added

- **`mtrack brightness-changes [PROJECT]`** lists, song by song, each cue whose look the
  brightness fix below changes, what will look different, and how to keep the old look. Run it
  before upgrading a rig.

### Fixed

- **Brightness means the same on every fixture, and dimming never reaches a layer above it**:
  dimming on a layer applies to that layer and the layers beneath it, never to the layers above,
  whatever the blend mode and whatever the fixture. Fixtures with a dimmer channel and fixtures
  without one used to disagree: dimmers reached every layer above them on the former, and every
  layer but a foreground `replace` on the latter; a level that replaced set the level on the
  former and multiplied on the latter; a colour with no dimmer was full on one and held the last
  dimmer value on the other; and a strobe over a colour flashed that colour on one and white on
  the other. A fixture's hardware now decides only how a level is sent: a fixture with a dimmer
  channel gets the level on its dimmer and the colour at full, so a look built on one layer
  sends exactly the values the show wrote, and one without carries the level in its colour.
  Colour added on a higher layer (`add`, `screen`) sits over the dimmed light beneath without
  being dimmed by it; a `multiply` colour filters it. Pixel bars with a master dimmer get the
  brightest of their cells on the master and each cell's colour against it. Output from a MIDI
  DMX show alone is unchanged.

## [0.18.2] - 2026-11-13

Upgrade notes: what an existing setup can notice. Each is described in full below.

- **Sequences whose first cue is not at `@1/1` move.** A sequence now starts at its own `@1/1`,
  not at its earliest cue, so one opening on a later beat plays later than it did, where it is
  written. A sequence that already opens at `@1/1` does not move.
- **A sequence numbered from the score no longer loads without a `length:`.** One whose first cue
  is a whole bar or more past its own `@1/1` (cues at `@17/1` onward, say) and that declares no
  `length:` is refused at load. Renumber it from `@1/1`, or declare a `length:` if it is meant to
  rest first. Run `validate_lighting` or `mtrack verify-light-show` over your shows first.

### Fixed

- **A looping sequence opened with an empty cue plays every pass**: a sequence whose first cue
  has nothing under it (an `@1/1` anchor, say) played its first pass on `loop: N` and was silent
  from the second on, live and after a seek. Each later pass starts by stopping the pass before
  it, and that stop was taken for a `stop sequence` when the cue started none of the sequence's
  own effects. An anchor with an effect under it was not affected.
- **A sequence starts at its own `@1/1`, not at its earliest cue**: a sequence's cues were placed
  from its earliest cue, so a figure resting on beat 1 (a backbeat on 2 and 4, a fill on the last
  two beats of a bar) played early by however far its first cue was from beat 1, and an invisible
  anchor at `@1/1` was needed to hold it in place. Its cues now count from its own `@1/1` (or
  `@0.000` when any cue is written as a time), which lands where the sequence is used; its pass
  length under `loop:`, a declared `length:`, and inline `loop { }` bodies count from there too.
  A sequence numbered from the score would now rest that many bars at every use, so without a
  `length:` it is refused at load with a message saying how to fix it.

## [0.18.1] - 2026-11-09

### Fixed

- **The beat indicator's dot no longer flickers through a song's first bar**: in the web UI the
  dot marking the current beat went out for a frame at a time, many times over the first bar
  of a song whose click starts a little after 0, and settled from the second bar on. The
  indicator took a rounding error in the playhead's position for the moment before the first
  beat. New in 0.18.0.

## [0.18.0] - 2026-11-09

Upgrade notes: what an existing setup can notice. Each is described in full below.

- **Tempo ramps and time signatures.** A tempo ramp now lasts exactly the beats it is written
  over, so a song or show with a ramp has everything after the ramp move: the click, the beat
  clock, the beat grid and `@bar/beat` cues. A time signature change written mid-bar governs from
  the next bar, and tempo changes resolve in time order however they are positioned, so a show
  mixing `@time` and `@bar/beat` changes may move too. Check the timing of such shows.
- **Light shows that no longer load.** A `tempo {}` block with `bpm: 0`, a ramp of no length, a
  time signature of `0/4` or `3/0` or a denominator over 64, or a change timed before its
  `start`; a unit written twice (`5msms`); and an effect the fixture cannot do (a `static` naming
  a colour on a fixture without colour channels, a `dimmer` or a `pulse` on one with neither a
  dimmer nor colour channels) are now refused. Run `validate_lighting` or `mtrack verify-light-show` over your shows first.
- **Light show output.** A level rounds to its nearest DMX byte, so an 8-bit channel can go out one
  count higher (`dimmer: 50%` is 128, was 127). A level or colour no effect drives any more goes to
  0, so a song whose first cue comes after its start starts from dark; a position or setting
  holds. Same-time effects on one layer stack in the order the show starts them, which is file
  order: `sequence "b"` then `sequence "a"` at one cue now puts `a` on top, where the sequence
  names decided.
- **Fixture state reports the bytes on the wire** (MCP `get_fixture_state` and `evaluate_show`,
  the web UI's stage views and preview, the TUI): settings an ended effect left (gobo, zoom), a CMY
  head's cyan, magenta and yellow rather than red, green and blue, and a 16-bit channel's coarse
  byte. A fixture is dark when it emits no light: on a fixture with a dimmer channel, a
  colour-only static (`static color: "blue"`, no `dimmer`) now reads dark (`dark: true`, drawn
  dark), as the rig shows it. Give it `dimmer: 100%`.
- **Lighting files.**
  - The web UI and MCP create a new venue as `<stem>.venue` and a new fixture type as
    `<stem>.fixture`, where they wrote `.light`; the stem keeps `-` and non-ASCII letters and
    collapses other runs ("Wash (Front)" is `wash_front`).
  - A venue or fixture type whose file also holds anything else, whose name is declared in two
    places, or whose file does not parse is read-only to the web UI, MCP, the importers and the
    fixture settings (409, `read_only`). Edit such a file by hand.
  - A `.light` venue or type is moved to its own `.venue` or `.fixture` beside it when an edit
    needs the newer format, its fixture settings are saved, or an MVR import merges into it.
  - GDTF and MVR imports, and a library fixture's first settings save, refuse a name whose file is
    taken or that another type or venue declares, where they wrote a `_2` file or patched a shared
    file.
- **MCP.**
  - Tools refuse arguments they do not take, instead of ignoring them.
  - `write_venue`, `patch_venue`, `delete_venue`, `write_fixture_type`, `patch_fixture_type` and
    `delete_fixture_type` take the venue's or type's `name` (and `from` to rename) where they took
    a file name, and `source` must declare that one name. `list_venue_files` and
    `list_fixture_type_files` list nested files with each name's owner.
  - `write_song`, `patch_song`, `write_playlist`, `patch_playlist`, `write_song_lighting`,
    `patch_song_lighting` and `delete_song_lighting` follow the web UI's rules and give its
    messages; a failed write says `could not write <file>: <reason>`.
  - The lighting tools use the directories of the profile this host runs, not the first profile's.
  - A write while the player is locked is refused, and a caller's mistake (a stale checksum, a
    refused seek) is `invalid_params`, not `internal_error`.
- **HTTP API.**
  - `PUT` and `DELETE /api/lighting/{path}` refuse a path in the venues or fixture types directory
    (400), write `.light` files only (a `.light` link to another kind of file can no longer be
    written), and delete a link, not what it leads to.
  - A config or profile save during playback is saved and answers 200 with `applied: false`, its
    hardware reload waiting until the player is idle, where it answered 409.
  - `PUT /api/config/{audio,midi,dmx,controllers}` answers `{"error": "Validation error: ..."}`
    where it answered `{"errors": [...]}`; `GET /api/lighting/venues/{name}/patch` names overlap
    fields `first`, `second`, `first_gang` and `second_gang`.
  - The lighting endpoints default to this host's profile's lighting directories.
- **Lock mode holds over gRPC and MCP** as well as the web UI. mtrack starts locked, so unlock it
  from the web UI before changing config with the `mtrack` CLI or MCP.
- **CLI.**
  - `mtrack import-gdtf`, `import-mvr` and `export-mvr` use the directories the project's
    `mtrack.yaml` gives this host's profile, unless `--fixture-types-dir`/`--venues-dir` are
    given.
  - `mtrack migrate` backs up every file it overwrites as `<file>.bak` (`.bak-2` and on when
    taken; a `mtrack.yml` as `mtrack.yml.bak`, not `mtrack.yaml.bak`), and writes the retired
    inline fixtures to the venue `inline_migrated` in `lighting/venues/inline_migrated.venue`
    (was `.light`).
  - `mtrack songs --init` no longer writes a `song.yaml` into folders without audio, MIDI or a
    song config, nor over an existing config, and finds nested song folders.
  - gRPC `next`/`previous` (and `mtrack next`/`previous`) answer with the song the player is on
    instead of failing while a song plays or at the end of the list. `mtrack verify --check`
    refuses an unknown category.
- **Logging.** Log lines go to stderr, not stdout, with ANSI colour only when stderr is a terminal
  and `NO_COLOR` is unset. The legacy-config warnings are logged once per config, not on every
  read.
- **Audio.**
  - A plug device, or `default`/`sysdefault` naming a card, opens at the hardware's real channel
    count (8 on a Pi's headphones, where it opened at 64).
  - A song mapping a track past that count is reported at startup (logged, and on the status
    page) and refused when played, where it played with the track going nowhere.
  - A new warning names sustained buffer underruns and the setting to raise.
- **MIDI.** The beat clock now runs for songs with a `tempo:` block or only a click track, loops
  with a looping song, follows section loops, and sends a Song Position Pointer when playback
  starts part way in. A second MIDI controller is refused by config validation. A trigger's
  velocity is held to 1-127 (`fixed_velocity: 0` plays at 1, `200` at 127).
- **Config.**
  - `midi.midi_to_dmx` is gone. A profile that still has it loads, the key ignored, and the next
    web UI save drops it.
  - New optional keys: `midi.beat_clock_seams`, `dmx.lighting.ambient`, a playlist's `ambient:`,
    playlist entries as maps (`song:` with `auto_play`, `fade_out`, `fade_in`, `ambient`), a
    song's `loop_crossfade` and `loop_crossfade_cut`, MIDI controller `ambient_on`, `ambient_off`,
    `ambient_auto` and `cancel_auto_play`, and status events' `auto_play_events`.
  - `playback_delay` is read by the one duration parser: decimals and summed units (`1m30s`) are
    taken, and a bad value says `playback_delay '<text>' is not a valid duration`.
  - With both `set.yaml` and `set.yml` in the playlists directory, `set.yaml` is read (with a
    warning), where `set.yml` was. The web UI no longer loads an unconfigured `playlist.yaml`
    beside the config, and MCP's playlist tools use `--playlist`.
  - Every read of the lighting section (the web UI's groups, `verify-light-show --config`, MCP)
    uses the profile this host runs, not the first profile.

### Added

- **MIDI Song Position Pointer with the beat clock**: playing from part way into a song (play
  from, a seek) sent Continue without a position, so gear that follows song position went on
  from wherever it last stopped. The beat clock now sends a Song Position Pointer and Continue
  there, and Start at the top of the song. The pointer counts 16th notes, so the clock goes on
  from the 16th at the point (or within half a pulse before it), else the next, and the pulses
  before it are not sent. Past the pointer's reach (16,383 16ths, about 34 minutes at 120 BPM)
  it is clamped.
- **`midi.beat_clock_seams`**: what the beat clock does where a section loop or a looping song
  goes back. `run_through`, the default, keeps the clock running straight through the loop, as
  before. `relocate` sends Stop, then a Song Position Pointer to where the loop goes back to and
  Continue (Start at the top of the song), so gear that follows song position goes back with it.
  A section with no 16th in it runs through either way. Set in the web UI's MIDI settings too.

- **Ambient light per playlist entry** (#614): an entry's own `ambient:` sets the ambient light in
  the gap before its song, while the player waits on it -- the next song after the one before ends,
  or Next or Previous lands on it while stopped; the same song after a stop. It takes the playlist's
  form: `false` for none, or `show`, `delay`, `fade_in` and `fade_out`, each overriding the
  playlist's, which override the profile's. An entry naming a show plays it even under a
  playlist's `ambient: false`. After the last song plays to its end, the playlist's ambient light
  plays, not the last entry's. Next or Previous while stopped crosses into the new entry's light
  when it is another. The status (dashboard, MCP `status`, gRPC `Status`) gives the ambient
  light's `source`: `profile`, `playlist` or `entry`. In the web UI's playlist editor, each entry's
  transitions panel holds what happens before its song (the auto play gap, ambient light, fade in)
  and after it (fade out), and its button sums up what the entry sets. A playlist save while stopped that changes the
  gap's ambient light crosses into the new light.

- **Section loops in every song**: a section now loops the same way whether the song does not
  loop, loops plainly, or loops with a `loop_crossfade` (`loop_section` and reactive looping take
  a crossfading song's sections too). An armed section always
  takes precedence over the song's own loop: one reaching into the crossfade, or ending on the
  song's end, goes round on its own 10 ms seam, and the whole-song crossfade does not start
  early under it. Once it is broken, the song goes round as a whole again; broken inside the
  crossfade, its next pass comes in half a second on, where a pass begun on time would be by then,
  over what is left of the crossfade, so the click stays on the song's grid. Playback started or
  sought inside the crossfade does the same. The lights go with the audio: a pass begun late
  starts from its state at the join point and crosses over the overlap left, and a section going
  round while the previous pass still crosses out plays that pass's lights out to the end of the
  crossfade, as its audio and notes do. In reactive looping, a section that lies inside the
  crossfade is offered while the outgoing pass plays it; taken up, it loops the next time playback
  reaches it, the song's pass held off for it.

- **The beat clock follows a song's tempo without a MIDI file** (#602): the MIDI beat clock
  came only from tempo events in a song's MIDI file, so a song with a `tempo:` block, or only a
  click track, sent none. It now follows the MIDI file's tempo, else the song's `tempo:` (tempo
  changes and ramps included), else the click track's tempo as the lighting reads it. A count-in
  before bar 1 pulses in whole bars and whole quarters, so gear counting from Start has bar 1 on
  a downbeat. Every clock runs to the end of the song, a MIDI file's on at the file's last tempo
  past where the file stops. A MIDI file's first pulse now falls at Start, beat 1, as the MIDI
  spec has it, not a pulse (about 20ms at 120 BPM) after. Every clock's first pulse follows the
  Start or Continue message by at least a millisecond, as the spec asks. A looping song's clock
  now loops with it, going round where the audio does, where it used to play the first pass and
  stop; a loop of whole pulses keeps them across each seam, though a count-in's leftover before
  its first whole bar has no pulses in later passes. Breaking the loop stops the clock.

- **Ending a looping song gracefully**: Stop on a looping song whose playlist entry has a
  `fade_out` now fades it out over that fade, lights included, instead of cutting; the playlist
  stays put, nothing starts after it, and ambient light comes in over the fade's tail (its delay
  counts from the Stop). Beats and measures count on the next song's grid, as for a loop break,
  so a prelude with no grid of its own fades too. A second Stop cuts the audio at once, and the
  lights go to dark over the ambient `fade_out` as ambient light comes in without waiting. Next
  on the last entry (or Previous on the first) while it loops ends the song the same way instead
  of restarting it. The dashboard shows "… is fading out — Stop again to cut", and the MCP
  `status` tool reports it as `ending`. A pause during the ending stops the song, as a second Stop
  does. The dashboard keeps Next on the last entry (and Previous on the first) enabled while such
  a song plays, the next-up line reading "Next ends the loop: fades out over 2 measures", and the
  playback feed's `next` carries `ends_loop` and the `fade_out`; with no `fade_out`, where the
  press would only cut, they stay off.
- **Ambient mode: Auto / On / Off**: On brings ambient light up now and holds it over any song,
  crossing back to the song's show where it has got to when set back to Auto; Off fades ambient
  out to dark, and a song that ends or is stopped while Off fades to dark too: whatever the rig
  still holds lit that nothing writes any more (a show's last frame, MIDI DMX) fades out over the
  ambient `fade_out`, between songs and in an auto play's gap too. Set it from the dashboard's playback card, gRPC (`SetAmbientMode`), OSC
  (`/mtrack/ambient/on|off|auto`), a MIDI controller (`ambient_on`, `ambient_off`,
  `ambient_auto`) or MCP (`set_ambient_mode`); it shows in `status` and the playback feed.
- **Auto-play controls**: a song waiting to auto play can be called off without stopping
  anything else, from gRPC (`CancelAutoPlay`), OSC (`/mtrack/auto_play/cancel`), a MIDI
  controller (`cancel_auto_play`) or MCP (`cancel_auto_play`). gRPC `Status` reports the wait,
  and status events can show it on a controller (`auto_play_events`). Stop on the dashboard is
  enabled during the wait.
- **Fades in the playlist editor**: each song's fade out and fade in (length, curve, tracks that
  don't fade, lights) are edited under a per-song Transitions panel; the playlist API returns
  and accepts `fades` and refuses ones the player would not load, including an `exclude` naming
  a track the song lacks.
- **What comes next, on the dashboard**: the playback card says what follows and how: a loop
  break with its fade, a song starting by itself after its gap, one waiting for Play, or the end
  of the playlist. The playback feed carries it as `next`.
- **Auto play and ambient light in the web UI**: the playlist editor sets each song's auto play
  and gap, and the playlist's ambient light (the profile's, none, or its own); Lighting › Groups
  sets the profile's ambient show and timings; and the dashboard's playback card counts down a
  song about to start by itself and shows when ambient light plays. The playlist API carries
  `auto_play` and `ambient`, refusing a gap or setting the player would not load.
- **Auto play (#40)**: a playlist entry's `auto_play: true` starts its song by itself when the
  playlist reaches it -- the song before it ending, or Next/Previous while stopped -- and
  `auto_play: 2s` waits that long first, holding the last song's lights as a segue. Play, Stop,
  navigation or a playlist switch during the gap calls it off, as does a playlist save that
  removes the waiting song or its `auto_play`; a config save during the gap is made, and its
  hardware reload waits for the song. The MCP `status` tool reports a
  song waiting out its gap as `auto_play` (`song`, `starts_in_seconds`).
- **Ambient light between songs**: `dmx.lighting.ambient` names a `.light` show the rig plays
  while no song is -- at startup, and once a song ends or is stopped, after an optional `delay`
  that holds the song's last frame. It fades in from whatever is lit over `fade_in` (2 s by
  default), starts again from the top when its last effect ends, and fades out under the next
  song's show over `fade_out` (1 s); a song with no lights leaves it playing, and a pause holds
  the song's lights. A playlist's top-level `ambient:` overrides the settings one by one, or
  `ambient: false` turns it off. The MCP `status` tool reports it as `ambient`.
- **Playlist transitions: fading a looping song out under the next one (#546)**: a playlist
  entry's `fade_out: 1measure` (or `3s`, `6beats`) makes Play, Next or Previous on a looping song start the next song at once
  while the looping song plays on and fades out underneath it, instead of cutting in 10 ms. The
  song it gives way to can `fade_in` under it. Beats and measures in a fade-out count on the next
  song's grid from its first bar, so `1measure` fades over its count-in. Each fade takes a
  `curve` (`equal_power` or `linear`) and tracks to `exclude` (a fade-out's default to the song's
  `loop_crossfade_cut`); a fade-out's lights cross into the next song's show over its `lights`
  (the length by default). Only the looping song's own sources fade, each from the gain it has
  (no jump mid-crossfade); a fade outlasting the pass carries on into as many more passes as
  it takes, crossing them over the song's `loop_crossfade`. The fade runs over
  what the looping song was doing: a crossover carries on crossing, and a section jump already
  scheduled is made. Next during a `loop_crossfade` fades the blend out, the older pass carrying
  on inside the fade, its cues still firing, until its own crossfade ends. The fade's lights
  cross out over everything after it at their own length, the oldest outermost, the next song
  looping or ending by itself included. Stop and seek cut the fade's audio, and a Stop, pause or
  seek takes its lights the rest of the way out over the ambient `fade_out`. A fade lasts at most
  the song it plays under, counted on the grid it counts on (a `fade_out` the next entry's song,
  a `fade_in` its own): the playlist editor, the API and MCP refuse a longer one, and one already
  in a file is cut short to that song with a warning. Playlist entries can now be maps (`song:` with its settings) as well as names, and the
  playlist editor keeps them when it saves.
- **Long crossfades for looping songs**: `loop_crossfade: 2measures` (or `6s`, `500ms`,
  `8beats`) in `song.yaml` makes each pass of a looping song start that long before the last
  ends, and crosses the two over the overlap. Audio fades on an equal-power curve; the lights
  run both passes -- the outgoing one still firing its own cues -- and blend them channel by
  channel, as a console crosses cues (intensity and colour fade, pan and tilt fade but hold
  where one pass drives none, strobe/gobo and other discrete channels switch at the midpoint);
  MIDI from both passes plays through the overlap. Tracks listed in `loop_crossfade_cut`, such
  as a click, switch over at the midpoint instead of fading. Beats and measures count back from
  the end of the song on its beat grid, and the crossfade can be at most half the song. The web UI's stage views and MCP
  `get_fixture_state` show the blend the rig gets, here and in a loop break's fade, through the
  frame the outgoing pass ends in. The song editor has fields for both.
- **Sequence parameters (#540)**: a sequence can declare parameters, `sequence "x"(hit, bed:
  "#1E6FE0") { … }`, use them as `$hit` in its body, and bind them where it is used:
  `sequence "x"(hit: "#FFD870"), loop: 4`. Colours, groups, levels, durations and loop counts can
  all be parameters, and a sequence can pass its own on to one it uses. A parameter with no
  default must be bound at every use. Errors name both the line of the use and the line in the
  sequence. The web UI's lighting editor keeps parameters and arguments when it saves.
- **`include` (#540)**: `include "../common/looks.light"` brings in the sequences another file
  defines, its path relative to the including file. An included file defines only sequences (and
  may include others); they play under the including file's tempo. A sequence defined in two
  files is an error, and errors in an included sequence name its file. Editing an included file
  reloads the shows that use it. Sequences from an included file are checked where they are used,
  so a shared library may hold sequences a song without a tempo never plays. The web UI and the
  MCP lighting tools resolve includes where the file is or will be saved (`validate_lighting`
  takes an optional `file`), and keep them inside the songs folder.
- **Hue-wheel fades on cycles (#541)**: `cycle … transition: hue` fades around the colour wheel,
  turning the hue the short way while blending saturation and brightness. A plain `fade` blends
  red, green and blue separately, so colours far apart pass through a dull midpoint (yellow to
  blue is grey halfway); a hue fade stays vivid. `fade` is unchanged.
- **`"pink"` is a named colour**: `color: "pink"` is CSS pink, `#FFC0CB`, the pink the web UI's
  colour picker offers; the player refused it as an invalid colour.
- **Sequence `length:` (#541)**: `sequence "x", length: 1measure { … }` fixes how long one pass of
  a sequence lasts, in the same units as `duration:`. A looped sequence whose effects end before
  the bar now restarts on the bar without a padding cue to stretch it, and an effect that runs
  past the length is cut when the next pass starts. A cue starting at or past the length is a
  parse error. The web UI's lighting editor keeps the length when it saves the file.

- **A warning when audio keeps underrunning**: the output callback counted buffer underruns
  (`host_info.audio_output.underruns`, and the status page) but never said so, so the journal was
  silent about a device underrunning twelve times a second -- which, as the clock follows
  delivered audio, also runs songs slow. The output thread now warns when underruns are
  sustained: at least 3 in each of two consecutive 10-second windows. It names the device, the
  count and rate in the last window, the total, and the period in frames and milliseconds, and
  names the setting to change: `audio.buffer_size` (or setting `audio.stream_buffer_size`) where
  `stream_buffer_size` is unset, `stream_buffer_size` where it is a frame count or `default` --
  `buffer_size` does not set the period then -- and, for `min`, whether the device's minimum or
  the `buffer_size` fallback is in force. At most one warning a minute, and none for an isolated
  underrun, a single burst, or the underruns around a stream rebuild. The health verdict is
  unchanged.

### Changed

- **One file name rule for venues and fixture types** (`lighting::files::stem`): the name is
  NFC-normalised and lowercased one character at a time, so "Café Par" typed on a Mac
  (decomposed, `e` and a combining accent) and elsewhere give one stem, `café_par`, and "ΟΔΟΣ"
  gives `οδοσ`; letters, digits and `-` kept, with any combining mark on a kept letter
  ("Spın̈al Tap" gives `spın̈al_tap`, "İstanbul" gives `i̇stanbul`, the dot kept), and a mark after
  a separator a separator, even one that is also a letter ("a \u{93F}b" gives `a_b`); any other run
  of characters one `_`; no `_` at either end; at most 247 bytes, cut before a letter and its
  marks rather than through them (a 300-letter name gives a 247-letter stem); `untitled` when
  nothing is left. It replaces the web UI's rule and the importers' rule, which differed. Files already there load and are found by what they declare, as before; only the
  name a new file is given changes:
  - A new fixture type saved in the web UI (`PUT /api/lighting/fixture-types/<name>`) and a new
    venue (`PUT /api/lighting/venues/<name>`) collapse and trim the runs: the type "Wash (Front)" is
    written as `wash_front.fixture` (a venue, `wash_front.venue`; see below), where it was
    `wash__front_.light`. A name of nothing but punctuation ("///") is written as
    `untitled.fixture` (or `untitled.venue`), where it was `___.light`. A name too long for a file name is cut to fit, with room for `.fixture`,
    where the save failed.
  - A GDTF imported under a pinned name (`mtrack import-gdtf --name`, the web UI's GDTF import,
    MCP `import_gdtf`) and a record the Fixture settings save writes for a library fixture keep
    `-` and letters outside ASCII: "Astera-PixelBrick" is written as
    `astera-pixelbrick.fixture`, where it was `astera_pixelbrick.fixture`, and "Café Par" as
    `café_par.fixture`, where it was `caf_par.fixture`. A name of nothing but other characters
    ("///") gives `untitled.fixture`, where it gave `fixture.fixture`. A name whose file is
    taken is refused, where it got a `_2` suffix (see the importers' entry below).
  - A venue seeded from an MVR (`mtrack import-mvr --write`, the web UI's MVR import, MCP
    `import_mvr`) is written as `built-in.venue` for "built-in", where it was `built_in.venue`.
  - An MVR export keeps its own file name: the venue "built-in" still exports as
    `lighting/export/built_in.mvr`.
- **The web UI writes only venue and fixture type files it can prove are one thing's**
  (`PUT`/`DELETE /api/lighting/venues/<name>`, `PUT`/`DELETE /api/lighting/fixture-types/<name>`,
  the Venues and Fixtures pages): a name's file is the one the loader read it from, and it is
  written only when it parses and holds that one venue or type and nothing else. What changes:
  - A venue or type whose file holds anything else (another venue or type, a show, a fixture type
    beside a venue) or whose name is declared twice is read-only. A save, rename or delete answers
    409 with `read_only: true`, the `file`, the reason, and the file's `others` or the name's
    `files`, and writes nothing. Saving "Club" from `tour/all.light`, which also holds venue
    "Arena", answers "Defined in tour/all.light alongside venue "Arena"; edit that file by hand.",
    where a form save patched Club's block inside the file and a text save replaced the whole
    file. A type in both `mover.light` and `mover.fixture` is read-only, where a text save kept
    one and removed the other.
  - The venue and fixture editors show a read-only venue or type with its file and that reason,
    and its Save, Name (rename) and Delete are disabled.
  - A new venue is written as `<stem>.venue` and a new type as `<stem>.fixture`, whatever they
    hold: "Club (Main)" goes to `lighting/venues/club_main.venue` and the channel map's "Wash Par"
    to `lighting/fixture_types/wash_par.fixture`, where both were `.light`. `?ext=light` no
    longer makes a new `.light`. A `.fixture` is not written back as `.light`: `?ext=light` on
    one answers 400, where it moved the type to a `.light`.
  - The channel map edits only a type it can say all of: a file holding that one type and only
    `channels`, `channel_map` and the strobe frequencies and offset, with no comment. The listing
    says which, `form_editable`; any other type opens as text, and a form save of it answers 400
    ("edit this type as text"), where it answered 409 (for a `.fixture`). The count, if
    given, must be the map's, and no field or channel may be given twice. A data-loss fix: a `.light` type with a comment, a
    `strobe_curve`, `special_cases` or `movement` limits opened in the channel map, and its save
    regenerated the file without them. A plain `.fixture` (as a new type from the channel map
    is) opens in the channel map, where every `.fixture` opened as text.
  - A new name whose file is taken is refused with 409: "club main" when `club_main.venue` holds
    "Club Main" answers "club_main.venue is taken by "Club Main"; choose another name", and a new
    type at a `<stem>.light` or `<stem>.fixture` declaring another type is refused, where that
    file was overwritten. A new type may not take the name of a GDTF in the library with no
    record.
  - A text body must declare this one venue or type and nothing else, or the save answers 400:
    `venue "House" { … }` followed by `venue "Annex" { … }`, or by a `show`, where the file
    became whatever the text declared.
  - A `.light` whose edit needs the newer format moves to a `.venue` or `.fixture` of its own
    name beside it, as before ("Big Room" in `tour/old.light` gaining a GDTF mode is written to
    `tour/old.venue`); a `.light` type saved with rich channels now moves too, where it was
    refused with 400. It is refused with 409, nothing written, when that file or one of the same
    stem in another case (`tour/OLD.venue`) is there; a case variant was not looked for. If the
    `.light` cannot be removed after, the new file is removed again and the save fails, where the
    two were left declaring the name twice.
  - A rename in either editor is one save, `PUT …/<new name>?from=<old name>` at the old file's
    version, where it saved the new name to a new file and then deleted the old one (and a venue's
    comments went with it). A file at the old name's own place (`<dir>/<stem>.venue`, `.light` or
    `.fixture`) moves to the new name's: "House" in `house.venue` renamed "Big Room" becomes
    `big_room.venue`, comments kept, refused when `big_room.venue` is taken. Any other file keeps
    its name and the block is renamed in it: "House" in `tour/2024.venue` renamed "Arena" stays in
    `tour/2024.venue`. A new name declared anywhere, or a library GDTF's, is refused.
  - A file that does not parse is never searched for a name, and a file at a name's stem that
    does not declare it is not that name's. A venue only `rig.venue`, which does not parse,
    mentions is not found: GET answers 404 (was 500), DELETE 404 (was: `rig.venue` deleted), and
    a save writes a new `house.venue` (was 409); a broken `house.venue` itself refuses that save
    (409), untouched. DELETE and the fixture settings of a type named only by a stem file that
    does not declare it answer 404, where DELETE deleted that file and the settings read it;
    `GET /api/lighting/fixture-types/<name>` and `…/<name>/gdtf` for a name whose stem file does
    not parse answer 404, or the library's GDTF of that name, where they answered 500.
  - A data-loss fix: DELETE of a venue whose file also holds a fixture type or a show, or of a
    type whose file also holds a venue, answers 409 and deletes nothing, where it deleted the
    whole file and everything else in it (only other venues, or other types, were checked for).
  - Adding aim points to a venue (`POST /api/lighting/venues/<name>/aim-points`, the MVR export
    dialog) writes by the same rule: a venue whose file is not its alone answers the same 409 and
    the dialog does not offer it, saying why, where the points were patched into the shared,
    mixed or first duplicate file; and a `.light` venue moves to its `.venue`, which focus points
    need, where they were written into the `.light`.
  - The listings say who owns each name: `GET /api/lighting/venues` adds `owners`, and
    `GET /api/lighting/fixture-types` and `GET /api/lighting/fixture-types/<name>` add each type's
    `owner` (`null` for a library GDTF with no record), as `{file, editable, reason}`. A file that
    does not parse is in `errors`, with no name.
  - The harness's files stay editable where they are: `astera_pixelbrick.fixture` (declaring
    "Astera-PixelBrick", whose own file would be `astera-pixelbrick.fixture`), `built-in.venue` and
    `test.venue`.
- **The importers and fixture settings write venue and fixture type files by the web UI's
  rules**: a new record or venue is claimed at its own file, an existing one is written only
  where its file is its alone, and nothing is suffixed. What changes:
  - A GDTF import that pins a name (`mtrack import-gdtf --name`, `POST /api/lighting/gdtf/import?name=`,
    MCP `import_gdtf`, an MVR import's `Name (stem)`) writes its record at `<stem>.fixture` only
    if that file, and every file of its stem in another case, is free: importing "Par" when
    `par.fixture` holds "Old Par" is refused with "par.fixture is taken by "Old Par"; choose
    another name", where it wrote `par_2.fixture`; "wash" when `Wash.fixture` is there is refused
    too, where Linux wrote `wash.fixture` beside it. A name another type declares (in any case)
    is refused naming its file ("fixture type "Brick" is already declared in brick.fixture"), and
    the web import answers these with 409, where it answered 400. The record is made with
    `create_new`, never written over one made meanwhile. The library's own naming of an
    unrecorded archive ("Synth Brick (v2)", `#2`) is unchanged.
  - An MVR import (`mtrack import-mvr --write`, `POST /api/lighting/mvr/import`, MCP
    `import_mvr`) writes its venue by the venue save's rule. A new venue is claimed at
    `<venues dir>/<stem>.venue`: "Club (Main)" goes to `club_main.venue`, and a name whose file
    is there in any case is refused ("cannot import venue "kellys": Kellys.venue is taken by
    "Other"; choose another name"), as is one whose file does not parse ("broken.venue already
    exists"), where those said the file "exists but does not define" the venue or "does not
    parse"; `Kellys.venue` was not looked for on Linux. A re-import merges into the venue's file
    where it lives only when that file is the venue's alone: "kellys" in `all.venue`, which also
    holds venue "Annex", is refused ("cannot import venue "kellys": Defined in all.venue alongside
    venue "Annex"; edit that file by hand.") and nothing is written, the library's MVR included,
    where the import patched kellys' block inside the shared file. The web import answers these
    with 409 (it answered every refusal with 400), the plan (`write=false`) too. A `.light`
    venue moves to its own `.venue` beside it when merged (`tour/old.light` to `tour/old.venue`,
    the `.light` removed), as a web save does, where the provenance was written into the
    `.light`; refused when that `.venue` is there, in any case. A venue declared twice (in two
    files, or twice in one) or sharing its file with a show or a fixture type is refused the
    same way, where the first file's block was patched.
  - An MVR inspection (`POST /api/lighting/mvr/inspect`, MCP `inspect_mvr`) refuses what the
    import would: inspecting "kellys" above answers 409 with the same reason, where it answered
    with a plan (and the web, with 400 for other refusals). The web's refusals of an import or
    inspection carry `kind` (`venue`, `record`, `name`, `library`, `write`). After a `venue`
    refusal the import wizard keeps the venue name field, with "Check again" (an empty name
    checks the file's own), so another name can be inspected; it showed only the error. Other
    refusals show their message alone.
  - An MVR whose embedded GDTF needs a pinned record whose file is taken is refused as a whole,
    with what to do, never written beside it as `_2`: "lighting/fixture_types/
    synth_brick_astera_pb15.fixture holds "Other"; rename or move that file, or import
    Astera_PB15.gdtf on its own first under a name of your own (`mtrack import-gdtf --name
    <name>`, or the Fixtures page)". Two of one MVR's GDTFs whose records would be one file
    ("Synth Brick (X_1)" and "Synth Brick (x 1)" both `synth_brick_x_1.fixture`) are refused
    when planned, "… would also be the record of "Synth Brick (X_1)", another GDTF in this MVR",
    where the second's write failed after the first was written. The web answers these with 409.
  - A GDTF fixture's settings (`POST /api/lighting/fixture-types/<name>/settings`, the fixture
    page's form) write its record by the same rules. The first change to a library fixture with
    no record claims `<stem>.fixture` for the name it will hold: "Synth Brick" when
    `synth_brick.fixture` (or `Synth_Brick.fixture`) holds "Old" answers 409 "synth_brick.fixture
    is taken by "Old"; choose another name", where it wrote `synth_brick_2.fixture` (and, on
    Linux, `synth_brick.fixture` beside `Synth_Brick.fixture`); a pin for a fixture sharing its
    name is claimed alike. A record whose file is not its alone is read-only: changing "Brick"'s
    limits in `brick.fixture`, which also holds "Old", answers 409 "Defined in brick.fixture
    alongside fixture type "Old"; edit that file by hand.", where the block was patched inside
    the shared file; a record declared twice, or beside a venue or show, likewise, where the
    first file's block was patched. A record in a `.light` file moves to its `.fixture` beside it
    when its settings are saved (`types/brick.light` to `types/brick.fixture`, the `.light`
    removed), as a GDTF record needs, where the `.light` was patched.
  - A rename there moves the record by the editor's rule: "Brick" in `brick.fixture` renamed
    "PixelBrick" becomes `pixelbrick.fixture`, comments kept, where the file kept its old name;
    the harness's "Astera-PixelBrick" in `astera_pixelbrick.fixture` (not its own name's file)
    is renamed in place. A rename onto a name another type declares answers "fixture type "Other"
    is already declared in other.light; choose another name", where it said "there is already a
    fixture type named".
  - A rename retypes every venue line naming the type only if every venue using it is its file's
    alone; otherwise nothing is written and the 409 names each such venue: renaming "Brick" when
    venue "arena" in `all.venue`, which also holds venue "annex", uses it answers "fixture type
    "Brick" cannot be renamed, so nothing was written; venue "arena" in all.venue uses it: Defined
    in all.venue alongside venue "annex"; edit that file by hand.", where every venue in the
    shared file was patched. A file that does not parse refuses the rename, as before.
  - Renaming a fixture type in the type editor (`PUT /api/lighting/fixture-types/<new>?from=<old>`,
    now with `venues_dir`) is the same rename: the venue lines naming the old name are retyped
    with it, refused by the same rule, and the answer adds `rename` (`{from, to, venues, lines}`)
    and `venue_error`; the engine reloads its types and venues once after. Renaming "Par" to
    "Wash" rewrites `fixture "A" Par @ 1:1` in `club.venue` to `fixture "A" Wash @ 1:1`, where
    the venues were left naming a type that no longer existed. The editor says so as the
    settings form does ("Saved. Renamed in 2 venue lines: club (1), arena (1).", or that the
    current venue no longer loads).
  - The web UI's, MCP's and the importers' writes of venue and fixture type files are all or
    nothing (MCP's `write_venue`, `write_fixture_type`, `patch_venue` and `patch_fixture_type` now
    write through the web UI's own writers): a web or MCP save, the fixture settings, an MVR import's revised MVR, records and venue, a GDTF
    import's record, and both renames, which write the type's file, then the venue files, and
    remove the old type file last. Any failure, the old file's removal included, puts back what
    was written before it and what the failing write itself changed (a file it made is removed,
    a file it began rewriting is restored), and never a file someone else made since it was
    claimed; the answer ends "nothing was saved", or "nothing was saved, but <file> (<why>) could
    not be put back". Renaming "Brick" (in `brick.fixture`) to "PixelBrick" when
    `brick.fixture` cannot be removed answers 500 "cannot remove brick.fixture: …; nothing was
    saved", `pixelbrick.fixture` removed and the venues as they were, where the venues were left
    renamed. A failed venue or type write likewise, where the venues written before it stayed
    renamed. An import's new library copies stand, as before, and the answer says so: an MVR
    import whose venue cannot be written removes the GDTF records it wrote, puts back a revised
    MVR's previous copy (the baseline the next re-import merges against) and ends "only the
    library copies lighting/library/k.mvr and lighting/library/Astera_PB15.gdtf were saved",
    where the records and the revised MVR stayed and the answer did not say what had been
    written. Everything an import can check without its copies is done before the first is
    written, and a copy that fails names those written before it the same way; a copy that
    fails part way is removed with its staged copy, so no partial `.gdtf` or `.mvr` (nor a
    `.mtrack-new` beside it, which a re-import took for the same archive) is left in the
    library.
  - A file one of these writes cannot put back is left as the failed write left it, and its
    original goes to a new file beside it that no later save writes over,
    `<file>.mtrack-original` (`-2`, `-3`… when taken), a link to the staged copy that holds it
    (so a full disk loses nothing), else written out: "nothing was saved, but club.venue (<why>;
    it is left as the failed save wrote it, perhaps empty, and its original is in
    club.venue.mtrack-original) could not be put back". When no such file can be made, the
    staged copy (`<file>.<pid>.mtrack-new`) is kept and named instead ("its original is only in
    club.venue.1234.mtrack-new; keep that file"), or the answer says the original could not be
    kept. Otherwise these writes' staged copies are removed once the file is put back or its
    original kept; a write interrupted by a crash still leaves its staged copy.
  - A web save's file that was removed since it was read is not made again (409): "club.venue
    was removed while saving and was not made again; try again", where the save made it anew
    (or left it empty). MCP's writes, which now go through the same writers, do not make it again
    either.
  - A file a save claimed that appears before it is written is refused in one wording wherever
    it happens, shown as its writer's user knows it (relative to the venues or fixture types
    directory, or the project for a GDTF record): "pixelbrick.fixture appeared after it was
    claimed and was not written over; move or remove it by hand, then try again", where the web
    showed the full path and said "already exists" and a settings pin said "is there now".
  - A failed write reported with its file (a web save of a venue or fixture type, the player
    config, a playlist or profile, a song's files, the config store, the song cache) says "could
    not write <file>: <reason>", where it said "Failed to write <file>: <reason>" (a playlist or
    profile, "Failed to write playlist: Failed to write <file>: <reason>"), as the importers and
    the startup writes already did.
  - A directory that cannot be read while a name is claimed answers 500 wherever it happens,
    the GDTF import (`POST /api/lighting/gdtf/import?name=`) and the MVR import and inspection
    included, where those answered 400 (the GDTF import answered 409 only for a different
    archive of the same file name, as it still does).
- **MCP's venue and fixture type tools write by name, by the web UI's rules**: `write_venue`,
  `patch_venue`, `delete_venue`, `write_fixture_type`, `patch_fixture_type` and
  `delete_fixture_type` take the venue's or type's `name` (and `from` to rename; `ext` for a type)
  where they took a file name, and go through the web UI's own save, rename and delete. What
  changes:
  - A new name is written at its own file: `write_venue {name: "Club (Main)", source}` writes
    `<venues dir>/club_main.venue`, and `write_fixture_type {name: "New Par"}` writes
    `<fixture types dir>/new_par.fixture`, where the caller's file name was used as given. A name
    another file declares, or whose file is there in any case, is refused as on the web ("old.light
    is taken by "Old"; choose another name"), as is a fixture type named like an unrecorded
    library GDTF.
  - An existing name is written where it lives, only when its file is its alone; otherwise it is
    read-only and the tool is refused with the web UI's reason: writing, patching or deleting
    venue "A" in `tour/shared.light`, which also holds venue "B", answers "Defined in
    tour/shared.light alongside venue "B"; edit that file by hand.", where the whole file was
    overwritten, patched or deleted. `source` (and a patch's result) must declare this one name
    and nothing else ("the DSL declares no venue named "New" (it declares "Else")…"), where any
    number of blocks, of any names, was written.
  - `from` renames as the editors do: "Club (Main)" in `club_main.venue` renamed "Hall" moves to
    `hall.venue`; a fixture type's rename retypes every venue line naming it, and the answer
    carries `rename`.
  - A `.light` venue or type whose new text needs the newer format moves to its own `.venue` or
    `.fixture` beside it: `write_venue {name: "Old"}` with a fixture `mode` turns `old.light` into
    `old.venue`, and rich channel syntax turns `old_par.light` into `old_par.fixture`, where a
    venue was written into the `.light` and a type was refused ("write it as … .fixture instead").
  - `delete_fixture_type` also removes the type's GDTF archive when no other type uses it, and
    deletes an unrecorded library GDTF by its name, as the web UI does. `delete_venue` of a name
    no file declares answers "Venue not found: Hall".
  - `read_venue` and `read_fixture_type` still read any file in the directory, now by its path
    relative to it, nested too (`tour/shared.light`), where only a top-level basename was taken.
  - A write that fails says "could not write <file>: <reason>", as the web UI does, where MCP said
    "write failed: <reason>"; this holds for every MCP file write.
  - The venue and fixture type tools no longer make the configured directory on every call (a
    listing, a read, a refused write): a save makes it once its text has passed its checks, and a
    fixture type save makes only the fixture types directory.
- **MCP lists venues and fixture types as the loader reads them, in the host's directories**:
  `list_venue_files` and `list_fixture_type_files` list every venue or type file at any depth
  (`tour/shared.light`), where only top-level files were listed, and add each name's owner
  (`venues` / `fixture_types`: `{name, file, editable, reason}`, `name` null for a file that does
  not parse) and, for types, the library's unrecorded GDTFs (`library`: `{name, archive}`). Every
  MCP lighting tool (these, the writes, `import_gdtf`, `import_mvr`, `export_mvr`) now uses the
  directories of the profile this host runs, as the engine does, where it used the first
  profile's: with a profile for `pi-a` naming `other/venues` listed before one for this host
  naming `rig/venues`, MCP now reads and writes `rig/venues`.
- **Every config read of the lighting section uses the profile this host runs**: with no engine
  running, the web UI's lighting groups (`GET /api/lighting/groups`), the current venue a venue or
  fixture type save checks (`venue_error`), and `mtrack verify-light-show --config` now read this
  host's profile, as the engine does, where they read the first profile: with a profile for
  `pi-a` declaring group `elsewhere` listed before this host's declaring `here`, the groups are
  `here`. `verify-light-show` says "No lighting configuration found in this host's profile" where
  it said there was none in the DMX config, or no DMX configuration.
- **`PUT` and `DELETE /api/lighting/<path>` write song light shows only**: a path inside the
  venues or fixture types directory this host's profile gives is refused with 400 ("lighting/
  venues/club.light is in the venues directory (lighting/venues): a venue is saved by name, on
  the Lighting page or with MCP's venue tools; this endpoint is for song light shows"), however
  it is spelled (`shows/../lighting/venues/club.light`, a symlink into the directory, another
  case on a file system that folds case), where, with the songs root holding the lighting
  directories (`songs: "."`), it replaced or deleted a venue or type file.
- **`mtrack import-gdtf`, `import-mvr` and `export-mvr` use the project's configured
  directories**: without `--fixture-types-dir` or `--venues-dir`, they use the directories the
  project's `mtrack.yaml` gives this host's profile, as the player, the web UI and MCP do, where
  they used the defaults: with `directories: {fixture_types: rig/types}`, `import-gdtf
  x.gdtf --name Brick` writes `rig/types/brick.fixture`, not
  `lighting/fixture_types/brick.fixture`. `--project` also takes the config file itself
  (`--project live/mtrack.yaml`). A project with no `mtrack.yaml` keeps the defaults; one whose
  config does not load is refused, saying why.
- **One walk finds the song folders for `songs --init` and the bulk import**
  (`songs::song_dirs`): a song folder is a directory holding an audio track or a MIDI file (a
  regular file, not a hidden one or a symlink, which a new config leaves out) or a song config,
  found at any depth below directories that hold none, and not looked into. Hidden and symlinked
  directories are passed over, and the folder walked is never a song itself. `songs --init` and
  the web UI's bulk import (`POST /api/browse/bulk-import`) both take it. The player's song
  loader loads what it loaded. What changes:
  - `mtrack songs --init .` in a project no longer writes a `song.yaml` into `.git/`,
    `lighting/`, `playlists/`, `profiles/` or any other folder with no audio, MIDI or song config;
    it wrote one into each folder directly under the path. A folder holding only light shows
    (`Intro/show.light`) no longer becomes a song with no tracks.
  - `songs --init` finds nested songs: `songs --init /mnt/library` writes
    `artist/album/Song/song.yaml`, where it wrote an empty `artist/song.yaml`.
  - The bulk import takes a MIDI-only folder (`Backing/notes.mid`) as a song; it needed audio.
    It no longer imports a folder whose only audio is hidden (`._Bass.wav`) or a symlink as a song
    with no tracks.
  - The bulk import no longer follows a symlinked folder (`lib/Linked -> /elsewhere`), so it
    writes no `song.yaml` outside the folder imported; `songs --init` never followed one.
  - The bulk import skips a folder whose song config is not `song.yaml` (`Ballad/song.yml`,
    `Ballad/album.yaml`, the hidden `Ballad/.song.yaml`, any file declaring `kind: song`), with or
    without audio beside it, and does not look into it; beside audio it wrote a second config,
    `song.yaml`, and without audio it looked into the folder. A folder holding only a `song.yaml`
    of another kind (`kind: playlist`) and no audio or MIDI is now looked into rather than
    reported skipped.
  - A subdirectory that cannot be read is passed over with a warning by both; the bulk import
    passed over it silently, and `songs --init` failed. A directory to import from that cannot
    be read is now an error (`500`, "Failed to read directory") from the bulk import; it answered
    with nothing imported. The player's loader still fails on an unreadable folder.
- **Nothing is written over a song config, or a `song.yaml` of another kind**
  (`songs::song_config_to_write`): the one guard of every writer of a new song config:
  `songs --init`, the bulk import, the web UI's create-song from a folder, `POST
  /api/songs/<name>` and the config a track upload writes. What changes:
  - `songs --init` leaves a folder that has a song config as it is: `songs --init songs` no
    longer overwrites a hand-edited `songs/Foo/song.yaml`, nor writes a `song.yaml` beside
    `Foo/song.yml` or `Foo/album.yaml`.
  - A `song.yaml` or `song.yml` of another kind (`Pl/song.yaml` holding `kind: playlist`) is
    kept: `songs --init` and the bulk import skip the folder, create-song from it (`POST
    /api/browse/create-song`, `{"path": "/Pl"}`) and `POST /api/songs/Pl` answer 409, and a track
    uploaded to it writes no config; each wrote over it.
- **One naming rule for new songs** (`songs::new_songs`): a song new to `songs --init` or the
  bulk import takes its folder's name, unless another new song has that name too, or a song
  configured under the folder walked (loaded, or failing to load under the name its config
  declares), or, for the bulk import, one the player has or one configured under the songs
  folder, has it; then it takes its path below the folder walked, and if that is taken too, the
  first free ` (2)`, ` (3)`, and so on. The names are read from the configs without loading the
  songs. `lib/SongA/stems/a.wav` and `lib/SongB/stems/b.wav` are now `SongA/stems` and
  `SongB/stems`, where both were `stems` and the player loaded one; a new `Intro/` beside an
  `Old/song.yaml` naming its song "Intro" is `Intro (2)`, where the player loaded one of the two.
  A song that nothing contests keeps its own name before another is given a suffix: beside
  `Old/song.yaml` naming "B", new `B/` and `B (2)/` are `B (3)` and `B (2)`. A failed save from
  `songs --init` now reads "Failed to save: ...", as the bulk import's does. A bulk-imported
  folder whose name is not UTF-8 is named "unreadable file name", as `songs --init` names it;
  it was "unknown".
- **The web UI opens a song whose name holds a `/`**: the address takes the song's name as one
  encoded segment (`#/songs/SongA%2Ftracks`), read before it is decoded. A song named
  `SongA/tracks` (or ending in `/config`, `/lighting` and the other tabs) opened the song
  `SongA` on that tab, and the page title named `SongA`.

- **The auto play gap is shown as the player writes it**: the playlist entry's summary and the
  dashboard's next-up line show the gap unrounded, both by the same rule, as a fade's length is
  shown (`auto_play: 1234ms` reads `1.234s gap`, where it read `1.2s gap`; `auto_play: 1.0005s`
  reads `1.0005s` on both, where the next-up line said `1s`, and `auto_play: 0.5ms` is a gap
  there too, where it said the song starts at once). The status's `next.auto_play_ms` is exact
  (a fraction of a millisecond where there is one), where it was truncated to whole milliseconds.
- **One clock for config lengths of time**: `auto_play`, the ambient `delay`/`fade_in`/`fade_out`,
  `playback_delay` and the time of a `loop_crossfade` or playlist fade are all read by one parser:
  decimal numbers with `ms`, `s`, `m` (minutes), `h`, `ns`, `us`, `d`, `w` or `y`, summed (`1m30s`);
  fades take `beats` and `measures` as well. Newly accepted: `auto_play: 1.5s` (and `1.5s` anywhere
  the `duration_string` crate read integers only), `fade_out: 2m` (two minutes), `0.0s` or `0h` as a
  fade of none, and fade times from 1,000 to 1,000,000 seconds written in ms (`2000000ms`, which was
  "longer than any song"; the bound is now 1,000,000 seconds in every unit). The crate's other units
  read as they did: `ns`, `us`, `d`, `w` and `y` (a year being 31,556,926 seconds), now with
  decimals too, and a fade takes them as well. No longer accepted: a fade of `0mm`, `0ss` or `0sm`,
  which read as none. A YAML number for `auto_play` (`auto_play: 1.5`) is kept as `1.5s`, not
  `1500ms`; a `playback_delay` the clock refuses now says `playback_delay '<text>' is not a valid
  duration`. The `duration-string` dependency is gone. The clock reads a number as Rust reads a
  decimal, so `1e2s`, `+2s`, `-0s` (none), `5.s` and `.5s` are now taken in every clock field. A
  fade of `00s` or `-0s` is now none (a cut) and `1 000ms` (a space in the number) is one second;
  both were refused.
- **The TUI and the web UI show a fixture in the same colour**: the TUI drew a fixture in its raw
  red, green and blue, so `red 255` under `dimmer 0` showed full red, a dimmer-only fixture black,
  and a CMY fixture, a GDTF profile's sections and an amber-only fixture no colour, where the web
  UI's stage views drew their own reading. Both now draw the player's one reading, beside its test
  of a lit fixture: each emitter of each part that lights the fixture -- red, green, blue, white,
  amber, lime, UV, warm and cool white, ... -- in its own colour at its level, added, times the
  part's dimmer; a fixture mixing subtractively in the white its cyan, magenta and yellow flags
  pass; a dimmer alone a warm white; and black exactly where nothing lights it. In the TUI, `red
  255` under `dimmer 0` is black, a dimmer alone a warm white, white adds to the mix, a CMY fixture
  shows the white its flags pass, a GDTF profile's sections (`red:2`) and ganged mirrors (`red#2`)
  show their colours under their own dimmers, and amber alone shows amber. In the stage views: `cyan
  255` under a full dimmer on a CMY fixture is cyan (was a warm white); sections and mirrors show
  their colours under their own dimmers (they showed as a warm white at the fixture's dimmer, or
  full with none); `white 0` under a full dimmer, or a fixture with no level channel, is black (was
  a warm white); and an RGBA, RGBW+UV or RGB+WW fixture lit by its amber, UV or warm white shows
  that colour (`red 0, green 0, blue 0, amber 255` is amber, was black; amber or UV alone was a warm
  white at the dimmer).

- **A level rounds to its DMX byte**: a light show's level on an 8-bit channel was truncated to its
  byte, while MIDI DMX rounded, so the same 50% went out as 127 from a show and 128 from MIDI DMX.
  Both now round to the nearest by one rule, so a show's 8-bit channel may go out one count higher
  than before: `dimmer: 50%` is 128 (was 127), `0.999` is 255 (was 254), and a colour byte or a
  crossfade's level likewise. A `rainbow`'s colours, and a `cycle`'s hue fade, round too: hue 30 at
  full is 255, 128, 0 (was 255, 127, 0). 16-bit channels are as they were. The fixture snapshot (the
  web UI's stage views, the TUI, MCP `get_fixture_state`) shows the same rounded byte. A strobe rate
  on a fixture without a step table may go out one count higher too, and the rate the player reports
  for a strobe byte is read at the byte rather than half a byte above it; 10 Hz on a PixelBrick's
  period curve is 249 (was 248), and 0.04 Hz on a 20 Hz unit with no strobe function is byte 1, its
  slowest rate (was 0, off). A step table's 8-bit bytes are as they were; on a 16-bit strobe channel
  a step table's coarse byte is now exactly the step's (a step at DMX 127 to 254 went out one
  higher, 128 to 255). A MIDI DMX value that is not a number goes out as 0 (was 255).

- **Dark is no light emitted**: a fixture counts as lit when the light it emits is above zero --
  its dimmer times its brightest emitter (red, green, blue, white, amber, UV, ...); a dimmer-only
  fixture follows its dimmer and one without a dimmer its colour. On a fixture that mixes
  subtractively (cyan, magenta and yellow, no red, green or blue), the three are flags filtering
  white: open is lit, all three closed is dark; elsewhere they are emitters. Each section of a GDTF
  profile (`red:2`) and each cell is lit by its own dimmer -- else its section's, else the
  fixture's -- times its own emitters, and a section that is a dimmer alone is lit by it. A colour
  under a closed dimmer (red 255, dimmer 0) and an open dimmer with no colour (RGB 0, dimmer 255)
  were counted lit; MCP's `evaluate_show` now reports `dark: true` for both, and the web UI's stage
  views draw every fixture lit or dark by the same rule.

- **A fixture type's strobe rate is its first strobe function's**: the strobe fields
  (`strobe_dmx_offset`, `min_strobe_frequency`, `max_strobe_frequency`) come from the first
  function named `strobe` on the `strobe` channel, the one the engine drives. Where that one has
  no rate range and a later `strobe` function does, they came from the later one and the first
  was rewritten to its range; the type now has no strobe rate, as its strobe function has none.
- **The lighting timeline's beat lines are the click grid's beats**: one line per beat of the
  time signature's denominator, so a 6/8 bar has six, where it had three quarter-note lines. The
  timeline and the song's beat grid walk the bars once, the same way.
- **A section's unset bounds are left out of its JSON**: a section with no `start_beat`,
  `end_beat` or `color` now leaves the field out instead of sending it as `null`, as the song's
  YAML does -- in the web UI's playback updates, `GET /api/songs` and MCP's song summary.
- **`GET /api/lighting/venues/{name}/patch` names an overlap's fields as the player does**:
  `first`, `second`, `first_gang` and `second_gang` instead of `a`, `b`, `a_gang` and `b_gang`.
- **The web UI's lighting timeline lays shows out with the player's own parser**: the editor
  reads a `.light` file through the player's grammar (its document model, compiled to
  WebAssembly with the parser) and places every cue, effect and sequence pass where the player
  fires it, under the player's own tempo map; it no longer re-derives the DSL, the tempo map
  or sequence expansion in TypeScript. What this corrects on the timeline: a sequence placed by
  its earliest cue rather than its first-written one; a pass as long as its effects' fade in,
  hold and fade out (`up_time`/`down_time` counted, as the player counts them); nested sequence
  references and inline `loop { }` blocks drawn; a `loop:` reference running to the song's end;
  several `offset`s under one cue added up. A file the player refuses -- an effect with no
  duration, a cue past its sequence's length, a bar-and-beat cue with no tempo, a missing
  include, an unquoted `#` colour (a comment, to the grammar) -- is refused in the editor with
  the player's words, where the old timeline drew it anyway. A file that defines a fixture type or a
  venue, or gives a show its own `tempo` block, is edited as text. Inline loops and every
  parameter a line carries are written back as read, where a save used to drop them.
  Included files are fetched for the layout (each file's resolve against its own folder), and a
  file's `include` lines survive a save. One difference from the player remains: it reads an
  included file by its canonical path, so one reached through a symlink is read once and must
  lie inside the songs folder; the editor resolves the path as written (`..` folded) and asks
  the server for it, so a symlinked include is fetched by its written path. Comments are kept
  where they were, as written, and written back; parameters as written, repeats included.

- **A Format 1 MIDI file's tempo lives on its conductor track**: the web UI's tempo guess read
  tempo and time-signature events from every track; it reads the conductor track (track 0) as
  playback does, so a file with its tempo events elsewhere now gets no suggestion from the
  MIDI file (the click track's, if any, instead) rather than one playback does not follow.
- **The web UI's tempo guess from a click track is the map lighting plays to**: the suggestion
  for a song without a MIDI file is derived from the beat grid as `@bar/beat` cueing derives it
  (each steady run's measured tempo, to a hundredth of a BPM, a change where the tempo moves by
  more than half a percent or the bar length changes), in place of a separate estimator that
  rounded to whole BPM and snapped boundaries by its own rules.
- **gRPC `next` and `previous` answer as the player does**: the song the player is on after
  the move -- the one it moved to, or the one it stays on while a song plays or at the list's
  end -- as MCP has answered. They refused with `FailedPrecondition` ("can't navigate while
  playing") and `OutOfRange` ("already at the end") before, from a check of their own, so
  `mtrack next` while a song plays now prints the song still playing. MCP's
  `play` says `started` and why not (`reason`), as `play_from` does, the reason read from the
  player as gRPC reads it.
- **One rule for a path that must stay inside the project**: the web UI's lighting file paths,
  new song folders and file names are held to the rule a playlist's ambient show path is held
  to -- absolute, or with a `..` component, is refused -- so a name with `..` inside it
  (`v1..2`) is now taken, where the web UI refused any two dots; `.` is refused as a folder to
  create, as it is as a name.
- **Milliseconds may be fractional**: `1.5ms` is a duration, a rate and a tempo `start:` like any
  other; it was an error, milliseconds being read as a whole number. Every time is read through
  one table of units, so a space before the unit is allowed everywhere, as a tempo `start:`
  allowed it.
- **An inline loop follows the tempo map**: a `loop { } repeats:` lays its passes in beats
  through the tempo changes they run through, as a referenced sequence does, and reads each
  pass's `beats` and `measures` durations at the tempo where it plays; its passes used to be
  placed a fixed number of seconds apart, the first pass's length, their durations read at
  the loop's own start. Its effects carry the show `offset` in force at the loop, as a
  sequence's do. A loop under one tempo is placed as it was.
- **An effect is refused at load, and reported by lint, by one rule**: a `strobe` needs a
  strobe channel, a dimmer or colour channels (the engine strobes a dimmer or colour in
  software; lint used to report a strobe on a group with no strobe channel), a `static`
  naming a colour, a `cycle` and a `rainbow` need colour channels (RGB or CMY), a `dimmer` and
  a `pulse` a dimmer or colour channels, a `move` pan or tilt, and a `chase` nothing in
  particular (it used to need colour channels or a dimmer). A `static` naming a colour, a
  `dimmer` and a `pulse` on a fixture without what they ask used to load; a `chase` on one
  with neither colour nor a dimmer used to be refused. The warning printed to stderr at
  registration for a fixture type named `RGB`, `Strobe` or `MovingHead` without the channels
  its name suggests is gone; what a fixture can do is read from its channels alone, and lint
  reports the same.
- **A fade to dark counts its ticks as a MIDI dim does**: what MIDI DMX holds fades to dark
  over the ticks `dim_ticks` gives the fade -- one for none, as before, so the bytes sent are
  the same; there is one rule for it now.
- **A cue's own effects merge with each sequence it references, inside a sequence as in a show**:
  a sequence cue holding `sequence "a"`, `sequence "b"` and an effect of its own makes one cue
  at that time, its own effect first, as a show cue always has; it used to make two, with its
  own effect after the first sequence's. A block's sequence references are placed after its
  cues are parsed, in a show as in a sequence: a later cue's parse error is reported before a
  reference's error, and a reference's error names the reference's line, where it used to
  name the earliest line in the enclosing sequence. A standalone `offset` in a zero-time cue
  anchors to the latest cue before it, the passes of a referenced sequence included, inside a
  sequence as a show always had it.
- **A unit written twice is no unit**: `5msms` or `2ss` in a duration, rate, angle or tempo
  `start:` is an error; the unit used to be stripped as often as it repeated. A non-numeric
  tempo `start:` names the whole value in its error, and an inline loop's `repeats:` is read
  as a reference's `loop:` is: `repeats: 0` says "Loop count must be at least 1" and
  `repeats: 2.5` "Invalid loop count: '2.5'. Expected 'once', 'loop', 'pingpong', 'random',
  or a number".
- **A ramp written at the same instant as a snap ramps from the snapped tempo**: tempo-aware
  effect rates during such a ramp now ramp from the snapped tempo, as the beat grid already did
  (the tempo lookup used to read the tempo a nanosecond before the change and ramp from there).
- **A light show's `tempo {}` refuses a zero time signature**: `time_signature: 0/4` or `3/0`
  parsed (and made a bar of no length, or of infinite length); the one signature parser now
  refuses them with a clear error, as a song's `tempo:` always has.
- **The lint judges an effect by when it really ends**: `past-end-of-song` and `replace-overlap`
  now take each effect's end as the show plays it, the same end the show's end and `analyze_show`
  use. A freeze or a slowed layer carries an effect past its written end (now reported if that
  overruns the song), a sped-up one ends early, a move another takes every head from ends there,
  and a sequence's passes that never fire, the sequence stopped first, are not checked. They used
  to cap the written end by clears and stops alone.
- **A show that leaves a look frozen for good ends by its other looks' real ends**: without audio
  to cap it, such a show ran to the latest written end of any of its effects; now an effect the
  speed master sped up counts by when it really ends, as in a show without a held look, and the
  held look by the end it was written with.

- **A tempo ramp spans exactly its beats**: a ramp written over N beats now lasts exactly N beats,
  as a DAW plays it. One over N measures lasts exactly the beats in those bars. It used to last as
  long as N beats at the starting tempo, so it covered more or fewer beats than written. A ramp
  from 120 to 180 over 8 beats covered 10. Existing songs and shows with a ramp shift their timing
  after the ramp: the click, the beat clock, the beat grid and `@bar/beat` cues all move. Snaps
  and steady tempos are unchanged.

- **A config change while a song plays is saved, and applied once the player is idle, on every
  surface**: the web UI's config and profile saves answered 409 while a song played or was
  paused, while the same change over gRPC or MCP was saved and its
  hardware reload deferred. All three now save it and defer the reload, and the reply says so:
  `applied: false` with a `message` (and, from the web UI, `reload`: `applied`, `deferred` or
  `failed`), the web UI's status still 200 (201 for a new profile). The web UI's config and profile
  saves (profiles, samples, metronome, groups, Fit's added output) show "Saved. The hardware
  reloads when playback stops." for a deferred save until that reload has started: the save's reply
  names the deferred reload it waits for (`awaits_reload`), and the playback updates count those
  started (`hardware_reload_started`), so the notice clears even when the song stopped before the
  page's next update. The notice covers the wait for playback to stop and nothing after it: how
  each device then comes up, a failure arriving late included, is shown per subsystem on the
  status page, as for any reload. A reload that cannot start at all is known at once
  (`hardware_reload_refused`, the recent ones by generation) and turns that save's notice into its
  reason. The generations are the process's (`process_id`, `awaits_process`): after a restart,
  which loads the saved config, the notice goes. A failed hardware or song
  reload is said, both when there are both. A
  reload that fails after the save is answered the same way on all three, with the new checksum
  and the reason in `message`; gRPC answered `failed_precondition` and MCP `internal_error`,
  leaving the client the old checksum of a config already saved.

- **Songs and playlists reload from one place**: the paths songs and playlists are read from are
  resolved by one resolver, from the config as it is now, whichever surface asks. The web UI no
  longer loads a `playlist.yaml` beside the config that nothing configured (it used to on its
  first song or playlist edit, though mtrack had not loaded it at startup), MCP's playlist tools
  read and write the playlist named with `--playlist` on the command line rather than ignoring it,
  and a config change to `songs:` or `playlists_dir:` no longer has the web UI and MCP reloading
  different sets: the save reloads the new set at once, making a new songs directory inside the
  project as startup does, and both read and write it from then on (the web UI used to keep the
  startup paths until a restart). A config that moves `songs:` or `playlists_dir:` somewhere that
  cannot be used (a songs directory outside the project that is not there, or one that cannot be
  read) is refused before it is saved, with a 400 saying why, and the config, songs and song paths
  are left as they were; only the web UI's whole-config save can change them, and a save that
  leaves them where they are is not checked. A move read in some other way (a hand edit) has the
  same check, and the songs directory made inside the project, before its songs are reloaded. A song reload that fails after a
  save all the same is reported beside the hardware's outcome (`songs_error`), not in place of
  it. A song or playlist
  change whose reload fails (the songs directory unreadable, say) is now answered with an error
  saying the change was written but not taken up -- a 500 from the web UI, an `internal_error`
  from MCP -- rather than as saved while the player kept its old songs.

### Removed

- **The live MIDI to DMX pass-through** (`midi.midi_to_dmx`, with its `note_mapper` and
  `control_change_mapper` transformers) and its web UI editor. Ambient light and its Auto / On /
  Off mode replace it. A profile that still has `midi_to_dmx` loads, and the key is ignored;
  the next save from the web UI drops it, so a profile kept in git shows that as a diff.
  MIDI-file light shows (`dmx_file`) are unaffected.

### Fixed

- **A fixture's state reports the bytes the rig holds, including what an ended effect left set**:
  a DMX universe holds a byte until it is sent another, and when an effect ends only its levels
  and colours are sent 0 (#581); a gobo, zoom, focus, iris, prism, colour wheel or mode it set is
  held. The fixture's state (the live stream behind the web UI's stage views and the TUI, MCP
  `get_fixture_state`, `evaluate_show` and its `dark`, and the web UI's preview) read every
  channel nothing drove any more as 0, or left it out. With `static dimmer: 100%, red: 100%,
  gobo: 50%, zoom: 40%, duration: 5s` and then, at 5 s, `static dimmer: 100%, red: 100%`, the
  head keeps gobo 128 and zoom 102 from 5 s on, and the state now says `gobo: 128, zoom: 102`
  where it said nothing. Live, every channel of a fixture the show has written reads the byte the
  universe holds -- across a seek, a song change and a stop alike, as the universe does not reset
  at any of them -- so a fixture no effect drives any more stays in the state at its held bytes
  rather than dropping out. An evaluation (MCP `evaluate_show`, the web UI's preview) reads the
  rig playing the show through from its start leaves at that time: what each effect ended before
  it last sent, a strobe nobody drives any more sent off. Levels and colours read as before, and
  a CMY head's flags read as the wire holds them (open once nothing drives them).
  A dimmer channel nothing has ever sent a byte reads 0, as the universe holds it, where the
  state used to leave it out and so judged the fixture by its colour alone: on a fixture with a
  dimmer channel, `static color: "blue"` with no `dimmer` now reads dark (MCP `dark: true`, drawn
  dark), as the head is -- give it `dimmer: 100%` to light it.
  Live state after a seek holds what was last sent before the seek, as the universe does, which is
  not always what playing through to that time would leave (a gobo set only by an effect the seek
  jumped over reads as before the seek); `evaluate_show` at that time gives the play-through
  answer. A setting still moving when its effect ends or a cue cuts it (a zoom fading down, a head
  mid-move) evaluates where it got to at that instant; live, the last frame lands up to a frame
  earlier (about 23 ms on a Pi, longer under load), so the rig can hold it one frame short of
  that. A mover a clear released from pose memory is drawn where its held pan and tilt point,
  not at rest, and a fixture patched on a universe the profile has no output for reads 0 on every
  channel, as nothing reaches it.
  DMX output is unchanged: the live output and the state now share one record of what each
  channel was last sent (`Wire`), which also carries the release of a level nothing writes (#581)
  that the output did on its own.

- **A plug node opens at the width of the hardware behind it**: `alsa:plughw:CARD=Headphones,DEV=0`
  (and any plug node) was opened at cpal's clamped 64 channels, because opening took the node's
  own report while only the device listing looked up the hardware sibling's real count. The mixer
  filled 64 channels on every callback for ALSA's plug layer to drop all but the hardware's 8.
  Opening now takes the listing's count, by the same rule: the plug node opens at 8, as
  `/proc/asound/card0/pcm0p/sub0/hw_params` already showed. The count is read from the `hw` node's
  own hw_params through ALSA, before the plug node is held, so it holds where cpal cannot list
  the raw node at all: `alsa:plughw:CARD=WING` opens at the WING's real width (cpal knows none of
  its `S24_3LE` formats). Where ALSA cannot say (the `hw` node busy, `default` naming no card),
  the `hw` node in cpal's listing stands in, and failing that the node opens at its own report,
  as before, with a warning naming it. A node narrower than its hardware keeps its own width:
  `alsa:dmix:CARD=Headphones,DEV=0` lists and opens at its 2 channels, not the `hw` node's 8.
  Only the raw `hw` node counts as the hardware: `front:` and the `surround` nodes, which name the
  same card with widths of their own, no longer stand in for it. Finding a plug node probes only
  its own card, and nothing until its name is listed, so waiting for a device at boot does not
  query every device twice a second. A song mapping a track past the real count -- channel 9 on
  that node -- fails to play with "9 channels requested for song …, audio device … only has 8",
  where it played with the track going nowhere; and the player now says so at startup, logging an
  error naming the tracks and channels and showing it on the status page beside the connected
  audio device, which it keeps.

- **A route node reporting no channel limit takes its card's width**: `alsa:surround71:CARD=MAT,DEV=0`
  listed as `Channels=64+` on a card every other node lists at 8, and would have opened at 64.
  ALSA's `surround71` on a USB card is a plug/route chain that accepts any channel count, so cpal
  reports its clamp, but it is not one of the plugin nodes whose width is borrowed from the `hw`
  node. Any node naming a card, other than the `hw` node itself, now takes the card's width when
  its own report is cpal's clamp, by the same rule for the listing and the open: `surround71` lists
  and opens at 8. Nodes reporting an honest width (`front`, `surround40`) keep it, `dmix` keeps
  its narrower one, and `alsa:default`, naming no card, stays unknown.

- **Startup log lines lost under systemd**: audio device enumeration silenced ALSA by swapping the
  whole process's stdout and stderr for a pipe, and whatever any other thread wrote in that window
  went into the pipe and was discarded. Started under systemd with olad already running, the DMX
  engine comes up while the audio device is opening, so "DMX engine initialized", "Effects loop
  started", olad's "no output port patched" warning, "Web UI listening" and "mtrack is running"
  never reached the journal; a web UI device refresh lost other threads' lines the same way,
  panics and real ALSA errors (a MIDI port failing to open) among them. Enumeration now quiets only
  ALSA's own error reports (and, on alsa-lib 1.2.15 or later, its log messages), and only on the
  thread that walks the devices; stdout and stderr are never touched. Input device lookups (the
  trigger engine and calibration) are now quieted and serialised with the output walks too.
- **Log lines go to stderr**: headless log lines were written to stdout, mixed into the output of
  commands such as `mtrack devices` that scripts read. They now go to stderr, which the journal
  takes the same way. They carry ANSI colour only when stderr is a terminal and `NO_COLOR` is
  unset: under systemd the escape codes went into every journal line, which the journal then
  stored as binary data.
- **Legacy config warnings once per config**: the warnings about legacy top-level config fields
  -- `status_events` (legacy; used only when the matched profile has none), and
  `audio`/`audio_device`, `midi`/`midi_device`, `dmx`, `trigger`, `track_mappings`,
  `sample_triggers` and `controller`/`controllers` ignored beside `profiles`, and inline
  `profiles` ignored for `profiles_dir` -- were logged again every time the web UI or the API
  read the config. Each is now logged once, and again only after the config is saved as raw YAML,
  so a saved config that brings a legacy field back says so. Typed edits such as a playlist switch
  or a gain change cannot bring one back and do not repeat them. A draft checked with the web UI's
  validate, or before a save, gives none of them.

- **MCP's song, playlist and song light show tools write by the web UI's rules** (#675):
  `write_song`, `patch_song`, `write_playlist`, `patch_playlist`, `write_song_lighting`,
  `patch_song_lighting` and `delete_song_lighting` wrote and deleted files directly, each with
  checks of its own. Each now goes through the web endpoint's own writer, with its checks,
  refusals and messages (the error carries the web answer's body as its data):
  - `write_song` saves a song it finds (loaded, failed, or a folder of that name) as
    `PUT /api/songs/<name>` does, and creates any other as `POST /api/songs/<name>` does, nested
    names included. `patch_song` saves as `PUT` does, so a patch renaming `Foo` onto `Bar` while
    another song is Bar is now refused (`a song named "Bar" already exists; choose another
    name`), as `write_song` already was. Both now also run the song editor's validation, whose
    messages they now give.
  - A song name that resolves to the songs folder itself (`.`, an empty name, `Foo/..`) is
    refused by `PUT /api/songs/<name>` and `write_song` alike: it named no song, and the save
    wrote `song.yaml` in the songs folder.
  - Creating a song with a name the config declares that another song holds is now refused by
    `POST /api/songs/<name>` (409, naming it in `taken`) and MCP `write_song` alike, before any
    folder is made: `POST /api/songs/Fresh` with `name: Foo` while Foo exists wrote a second
    config declaring Foo.
  - `write_playlist` and `patch_playlist` with a `name` take the web UI's playlist file rules:
    an unsafe name is `Invalid playlist name`, `all_songs` is `'all_songs' is the player's own
    playlist and has no file` (now also from `PUT` and `DELETE /api/playlists/all_songs`, which
    said `Invalid playlist name`), a new name the file system takes
    for an existing file's is refused, and a new playlist's file is made new (``a playlist file
    `x.yaml` already exists`` when one appeared since). Their checks of the songs and
    transitions are the web UI's. A save that is refused no longer leaves behind a playlists
    directory (or the top-level playlist's directory) it made: the directory is made only once
    the save is checked, by `PUT /api/playlists/<name>` and these tools alike.
  - `write_song_lighting`, `patch_song_lighting` and `delete_song_lighting` refuse a file in this
    host's venues or fixture types directory, as `PUT` and `DELETE /api/lighting/<path>` do
    (`foo/lighting/show.light is in the venues directory (rig/venues): ...`), before anything is
    written. A show that does not parse is refused with `Invalid light show DSL: <the parser's
    message>`, as the venue and fixture type tools say theirs, where it said `invalid .light
    source:` or `patched .light is invalid:`; `PUT /api/lighting/<path>` now gives each of its
    `errors` the same prefix. They also hold the show to the songs folder, as the web UI's
    lighting endpoints do: a song whose `lighting/` folder is a link out of the songs folder, or
    whose `lighting:` names a file outside it (`../../x/show.light`), is refused (`Path is outside
    the allowed directory`), where they wrote, patched or deleted the file there. So is a show
    that is a link leading nowhere, which a write would have made wherever it pointed, by these
    tools and `PUT /api/lighting/<path>` alike; `read_song_lighting` and `patch_song_lighting`
    say so (`show.light is a link that leads nowhere; delete it or point it at a show`). Both write only `.light` files, the name written
    and what a link there leads to: `PUT /api/lighting/b%2Fsong.yaml`, or MCP through
    `lighting/show.light -> ../song.yaml`, wrote show DSL over the song's config and is now
    refused (`Can only write .light files`). This is a change for any `.light` link whose target
    is not a `.light` file: it can still be read and deleted, but it can no longer be written,
    where before it could be. A show that is a link is deleted as the link, by
    `delete_song_lighting` and `DELETE /api/lighting/<path>` alike: both deleted what it led to
    (another song's show, or with `lighting/show.light -> ../song.yaml`, the song's own config),
    and checked the `.light` name of the target, not of the link. Where the link leads no longer
    matters to a delete: one leading into the venues directory, or nowhere, is removed (MCP did
    not find one leading nowhere). A show saved through a link has
    its `include`s checked beside the link, where the song loader reads them, not beside what it
    leads to. The song's
    `lighting:` entry they add or remove is saved as `PUT /api/songs/<name>` saves.
  - None of these set an old file aside, as the web UI's saves do not.

- **`mtrack migrate` backs up every file it overwrites, and writes none beside one** (#671):
  only `mtrack.yaml` was backed up. A profile file already in `profiles/` (say `profiles/pi-a.yaml`
  when an inline profile has `hostname: pi-a`), a playlist already in `playlists/`, and a profile
  file rewritten without its inline fixtures were written over with no copy kept. Each is now
  copied first, by one rule: to `<file>.bak`, or `<file>.bak-2` and so on when an earlier backup
  has that name (an earlier `mtrack.yaml.bak` used to be written over too). A config named
  `mtrack.yml` is now backed up as `mtrack.yml.bak`, not `mtrack.yaml.bak`.
  - The legacy playlist goes to the file the playlists directory already has for its name, by
    the loader's lookup: `playlist: set.yaml` with `playlists/set.yml` there writes `set.yml`
    (backed up), where it wrote a `set.yaml` beside it that the loader did not read. A profile's
    file is looked up the same way. A legacy playlist already in the playlists directory is left
    where it is, where it was copied over itself and deleted.
  - The retired inline fixtures go to a new venue by the rule for new venue files: `inline_migrated`
    in `lighting/venues/inline_migrated.venue` (was `inline_migrated.light`), or the first of
    `inline_migrated_2`, `_3`, ... that no venue file declares and whose file is free, where it
    wrote over an `inline_migrated.light` already there and could declare a second venue named
    `inline_migrated`. The venue file is made new, never written over, and before any other file
    is backed up or rewritten: a venue that cannot be made leaves the profiles with their
    fixtures. A failure after a folder or the venue is made, or the backups are taken, names them
    (`... (folders made: ...; files made: lighting/venues/inline_migrated.venue; backups taken:
    profiles/pi-a.yaml.bak, ...)`).

- **A failed save whose own recovery fails keeps its original safe** (#685): these cases come up
  only when a save fails and then putting the file back fails too.
  - When the original could be neither hard-linked nor written out to `<file>.mtrack-original`
    (a filesystem without hard links that is also full), it stayed only in the save's staged
    copy, `<file>.<pid>.mtrack-new`, which the next save of that file from the same mtrack wrote
    over. The staged copy is now renamed to `<file>.mtrack-original` (or `-2`, `-3`, ...), which
    needs neither. If even that fails, the answer now says the next save writes over the staged
    copy, so copy it somewhere else first.
  - The directory is now synced after the original is kept and after the staged copy is removed,
    and after a save that makes its file, before its staged copy goes, so a crash cannot keep the
    removal and lose the new name. A save over a file already there is rewritten in place and
    needs no directory sync.
  - A GDTF import whose library copy fails part way, and whose cleanup of the partial copy fails
    too, now says so: `...; lighting/library/<file> is left, perhaps partly written, as removing
    it failed too: remove it by hand`.

- **A light show's song is found by its resolved folder**: `PUT /api/lighting/<path>` found the
  show's song, for its tempo, by comparing the resolved show path with the song's folder as
  spelled. A song whose folder was spelled through a link matched nothing, and a show timed in
  bars and beats was refused (`Measure-based timing requires a tempo section`). The song loader
  resolves the folders it loads, so loaded songs were not affected; both sides are now compared
  resolved.

- **The current venue picker waits for the venue list** (#622): on the Lighting area's Groups
  page, the current venue field was a text input until the venue list arrived, and then a
  dropdown; a venue typed or picked as the list arrived went into the input the dropdown replaced.
  Until the list arrives the field is now a disabled dropdown showing the current venue, then the
  dropdown of venues, or the text input when none are listed.

- **gRPC and MCP controllers log the address they listen on**: `Starting gRPC server on
  0.0.0.0:43234`, and the MCP server's start line, name the address bound, so a controller
  configured with `port: 0` names the port the system picked. A controller that cannot bind its
  port fails before logging that it started.

- **A DMX reload asks olad afresh about its patch**: olad's patch report (the readiness hub, the
  fit view, the fixture test's warnings) was cached for 10 s per port across the whole process; it
  is now cached per DMX engine, so a profile reload asks again rather than answering from the
  engine before it.

- **A CMY fixture driven through red, green and blue is judged by what it emits** (#661): on a
  fixture with cyan, magenta and yellow and no red, green or blue, the engine sends an effect's
  red, green and blue as the flags that remove them (`cyan = 1 - red`), but the fixture's state
  still reported `red`, `green` and `blue`, so whether it was lit and the colour drawn for it went
  by those raw values. A dimmer-and-CMY wash at open white (`static dimmer: 100%, cyan: 0%,
  magenta: 0%, yellow: 0%`) then `static red: 0%` was reported dark by MCP `evaluate_show`
  (`dark: true`) and drawn dark in the web UI's stage views, while the head passes green and blue.
  The fixture's state (the live stream, MCP `evaluate_show` and `get_fixture_state`, the web UI and
  TUI views) now holds what the head is sent: `cyan: 255, magenta: 0, yellow: 0` and no `red`,
  `green` or `blue`, so it is lit and drawn cyan. The DMX output is unchanged, and the state reads
  the flags from the bytes the head is sent (see the fixture state entry above). A flag nothing
  drives is open on the wire, and the state says so: `static dimmer: 100%, red: 100%` alone, or
  `static dimmer: 100%, cyan: 0%` alone, reads as open white (`cyan: 0, magenta: 0, yellow: 0`),
  not dark. A fixture with both red, green and blue and cyan, magenta and yellow mixes
  additively, as before: each channel is its own emitter.

- **A 16-bit channel's state shows the coarse byte on the wire**: a fixture's state showed a
  16-bit channel at its value on the 8-bit scale, while the wire carries the high byte of the
  16-bit value: a dimmer at 0.3 showed 77 and went out as 76 (0x4CCD). The state now shows the
  byte the channel goes out as (`physical::coarse_byte`, the DMX output's own rule), a pixel
  fixture's cells' channels too.

- **Going from one song's page straight to another's shows the new song** (#632): changing the URL
  from one song's page to another's (`#/songs/Battle%20Scarred/lighting` to
  `#/songs/Rime/lighting`, as the browser's Back and Forward or a pasted link do) changed the
  heading and title but kept everything else on the first song: its duration, tracks, beat grid,
  lighting timeline and config. The song page now loads afresh for each song.

- **Saving or deleting a song does not touch another song's config** (#680): with `Foo/song.yaml`
  declaring `name: Bar`, so that the player loads it as Bar, `PUT /api/songs/Foo` and MCP
  `write_song{name: "Foo"}` found no song named Foo, fell back to the folder `Foo/` and overwrote
  Bar's config; `DELETE /api/songs/Foo` deleted it. Each is now refused, the web UI's with a 409
  and MCP's with an error, naming the song: `Foo/song.yaml is the config of the song "Bar", not of
  "Foo"; it is left as it is`. One rule (`songs::check_song_config_for`) for both, as the loader
  names the config's song (a song config that does not read goes by its folder). A save whose
  config declares the song the file already does is that song's own edit, and is taken: after the
  song editor renames Bar to Baz in `Bar/song.yaml`, a save sent as `PUT /api/songs/Bar` with
  `name: Baz` writes it (a delete as Bar is still refused). The song page moves to the new name's
  page after a save that renames the song, so its next save or delete goes there. Writing a song
  that has its own config, renaming one in it, and writing a new song are as before.

- **A rename onto a name another song holds is refused** (#689): saving `Foo/song.yaml` as
  `name: Bar` while another song is Bar, through `PUT /api/songs/Foo` or MCP `write_song`, was
  written, leaving two configs that declare Bar (the loader kept one), and the song page then went
  to Bar's. Each is now refused, the web UI's with create-song's 409 naming the song in `taken`
  and MCP's with an error, and the file is left as it is. One rule
  (`songs::check_song_name_free`) for both and for create-song with a name. A save that keeps the
  name, or renames onto a free one, is as before.

- **A track upload's new song is named past the names already taken** (#674): the config a track
  upload writes for a new song named it after its folder, with no check against the songs already
  loaded or configured, so it could duplicate one and the loader dropped one with a warning:
  `PUT /api/songs/Fresh/tracks/kick.wav` with `Other/song.yaml` declaring `name: Fresh` wrote a
  second `Fresh`. It now takes the bulk import's naming rule (`songs::new_song`, the one rule of
  `songs --init` and the bulk import): its folder's name, else its path below the songs folder,
  else the first free ` (2)`, ` (3)`, …; here `Fresh (2)`. The upload's answer gives the name the
  song got (`"song": "Fresh (2)"`), and the song page opens that song's page after it. The web
  UI's create-song from a folder (`POST /api/browse/create-song`) takes the same rule: with no
  name, the folder's (`Song A/` beside a loaded Song A is `Song A (2)`); a name given that a song
  loaded or configured under the songs folder has already is a 409 naming it (`a song named
  "Fresh" already exists; choose another name`), which the import dialog shows, where the
  config used to be written under it.

- **The web UI's lighting endpoints default to this host's lighting directories** (#673): an
  endpoint given no directory (`?dir=`, `venues_dir`, `fixture_types_dir`) used the default ones,
  `lighting/fixture_types` and `lighting/venues`, even where this host's profile sets others
  (`lighting.directories.fixture_types: rig/types`). The GDTF import, which takes no directory,
  always did: its name check and the record it pins (`?name=Brick`) went to
  `lighting/fixture_types/brick.fixture`, which the player does not read. They now take the
  directories this host's profile sets, by the same reader as the CLI and MCP: the GDTF import,
  the fixture type and venue endpoints, fixture settings, the fixture test and MVR import and
  export. A directory a request names still wins, and with none configured the defaults are as
  before. A config that does not load is now a 500 there, as it is to MCP, and at
  `PUT /api/lighting/<file>`, whose check that a light show is not in the venues or fixture types
  directory used to take the defaults then.

- **The position reads the start position while a play from part way in starts** (#634): after
  `play_song_from` with `start_time: "95s"` (or any play, seek or resume from a position), the
  status (dashboard, MCP `status`, gRPC `Status`) gave `elapsed: 0:00.000` with `playing: true` for
  most of a second, until the audio, MIDI and DMX were ready and the clock started, while the
  lights already showed the show at 95 s. It now reads 1:35.000 from the moment the start goes in
  until the clock starts, and runs on from there. A start turned down (a lighting show that does
  not validate) leaves no position, as before.

- **A seek into MIDI DMX no longer runs a step ahead of the live run**: a seek put a dim back at
  the level the live run had reached by the seek frame, and the first frame then stepped it once
  more, so for the rest of the dim every frame went out as the live run's next one (up to 24 bytes
  ahead; 126 frames in 13 of 90 seeks into the rig's shows, rendered on an exact 44 Hz grid against
  their own play-through). A note or CC due in the seek frame itself went out a frame early too.
  The replay now follows the live frame's order -- tick, then dispatch: a channel MIDI DMX holds goes
  back where the frame before the seek left it, and the first frame dispatches what is due in it.
  On that grid a seek's frames are the play-through's from the first one; on a rig, where the
  frames fall where they will against the song's time, a seek is within a step of a play-through.
  A channel no fixture patches, which the universe dims on its own, goes back at the seek frame's
  level. The same holds where a section loop goes back or a crossfading pass joins late.
- **The effects loop runs at 44 Hz**: it waited for a whole frame from the time each frame ran, so
  every frame's lateness carried into the next: it ran at about 43 Hz, and a MIDI DMX dim on a
  patched fixture took 2 to 4% longer than its time. It, and each universe's output thread, now
  runs on deadlines a 44th of a second apart; one fallen more than a frame behind (a stall) goes on
  a frame later, where the output thread used to send the missed frames back to back.
  So after a stall, a channel no fixture patches, which the universe dims itself, carries on its
  dim from where it was rather than catching up in a burst.
- **Log lines are no longer labelled as the OSC driver's**: the OSC driver entered its log span
  across awaits, so other work on the same thread (stop, seek, loop breaks, a config save's
  hardware reload) was logged as "OSC Driver: ...". Each line now carries its own task's label.

- **A seek into a MIDI DMX dim sends the byte the live run sent** (#646): the player dims a
  MIDI-written channel a tick at a time, while a seek's replay worked the level out as
  `from + rate × ticks`, which rounds differently: a dim from 0 to 35 over 44 ticks was 17 live at
  tick 22 but 18 after a seek there (some 15,000 of 12 million dims and ticks differed by a byte).
  The replay now takes the same steps, a whole tick at a time, so it lands on the live run's level
  exactly; part way into a tick it is where that tick's step left it, so every level it gives is one
  the live run sends.

- **A strobe's DMX offset holds without a minimum frequency** (#633): on the period curve, a fixture
  type with `strobe_dmx_offset` but no `min_strobe_frequency` drove its strobe channel to `hz / max`
  of the whole channel, so a slow strobe landed below the offset, where the fixture does not
  strobe: with `max_strobe_frequency: 20` and `strobe_dmx_offset: 64`, 0.3 to 5 Hz wrote bytes of
  64 and under, and the state stream read most of them back as no strobe. Any rate over 0 now writes a
  byte from the offset to 255 (5 Hz: 112), and the state stream reads it back through the same
  map. A type with no offset writes what it wrote.

- **A `#` or `//` inside a quoted show, sequence or channel name is part of the name** (#656): the
  grammar skipped comments inside the quotes of a show's or sequence's name, a fixture type's
  `channel_map` key and a `special_cases` entry, so `show "Truss #3" { … }` read the name as
  `"Truss ` and the rest of the line as a comment, and the file failed to parse; `show "A // B"`
  the same. Those names now read exactly as written, as any other quoted string does, in the
  player and in the web UI's light-show editor. A `#` in a channel name is still refused by its own
  rule (it marks a ganged repeat).

- **A light show's time signature has a denominator of at most 64** (#635): a `tempo {}` block
  took any nonzero signature, and under `time_signature: 1/4294967295` a `1measure` duration
  rounded to nothing, so the show failed, after some 15 s, with `Effect 'static' requires a
  'duration'`. A denominator over 64 is now refused, naming the signature: `time signature
  "1/4294967295" has denominator 4294967295; the most it may be is 64`. Any denominator from 1 to
  64 is still taken, as before (`4/3`, `4/64`); a song's `tempo:` range is unchanged.

- **A near-flat tempo ramp is timed to the nanosecond** (#638): the time a ramp takes to cover some
  beats was solved in a form that cancels when the ramp is nearly flat, so `{bpm: 60.000001,
  transition: 16}` after 60 BPM placed its beats tens of nanoseconds off (and up to microseconds
  for flatter ramps). The solve now uses the numerically stable form of the same root.

- **Same-time cues stack in the order they start, past every power of ten** (#669): two effects on
  one layer at one priority, cued at the same time, were ordered last by their ids compared as
  strings, and the ids come from a counter that runs all night. Where the two ids straddled 10, 100,
  1,000, 10,000 and so on (`song_effect_9999`, `song_effect_10000`), the earlier cue went on top:
  two shows each cueing a `replace` wash at `@1.500` on `midground` showed the first show's colour
  instead of the second's, played through and after a seek. The engine now numbers each effect as
  it starts and puts the one started later on top, so the later cue in the file wins every time.
  Away from those boundaries the order is as before, save one case: effects from two different
  sequences cued at the same time on one layer went by the sequences' names (`seq_a_…` under
  `seq_b_…`); they now go in the order the show starts them, so `sequence "b"` then
  `sequence "a"` at one cue puts `a`'s look on top where `b`'s used to win. A sequence's effects
  still go under the show's own at the same time (#599).

- **A song folder's config is found by one rule** (`songs::is_song_config_name`,
  `songs::has_song_config`, `songs::song_config_file`): a song folder's own config is named
  `song.yaml` or `song.yml`, exactly as written; a folder already has a song config when it holds
  a file the song loader takes as a song's (`song.yml`, `album.yaml`, the hidden `.song.yaml`),
  or a `song.yaml`/`song.yml` that does not read; and a song's config is read from and written to
  its `song.yaml`, else its `song.yml`, else a new `song.yaml`. The song loader, the song files
  listing, MCP's song lighting tools, a track upload, the web UI's create-song from a folder and
  `POST /api/songs/<name>` all take it; the loader still loads what it loaded. A `song.yml` that
  reads as another `kind` (`kind: playlist`) is no song config, as to the loader. What changes:
  - A track uploaded to a song whose config is `song.yml` (`PUT
    /api/songs/Ballad/tracks/guitar.wav`, `Ballad/song.yml`) leaves that config as it is; a
    second config, `song.yaml`, was written beside it, so the folder held two songs' configs.
    The same holds for a folder whose song config is `album.yaml`, or a `song.yml` that does not
    read. A track uploaded to a flat-layout song at the songs root (`songs/flat.yaml`, `PUT
    /api/songs/Flat/tracks/guitar.wav`) no longer writes a stray `songs/song.yaml`.
  - MCP's song lighting tools take a song loaded from `Ballad/song.yml` as in its own folder:
    `write_song_lighting` creating a new light show file for it was refused as "in flat layout".
  - The web UI's create-song from a folder (`POST /api/browse/create-song`, `{"path":
    "/songs/Ballad"}`) and `POST /api/songs/Ballad` answer 409 for a folder holding `song.yml`
    (or `album.yaml`, `.song.yaml`); they wrote a `song.yaml` beside it. The create-song error
    now reads "a song config already exists in this directory" (it said `song.yaml`).
    Create-song at a songs root that holds flat-layout songs (`{"path": "/songs"}` beside
    `songs/flat.yaml`) answers 409 too; it wrote a `songs/song.yaml`.
- **A hidden file is passed over by one rule** (`songs::is_hidden`): a name starting with a dot
  (`.git`, `.draft.light`), the AppleDouble files macOS writes beside each file (`._Bass.wav`)
  among them. The songs walk passes over hidden directories and the file browser and bulk import
  hidden entries, as before; a hidden config is still loaded (`Ballad/.song.yaml`). What changes:
  - A new song config (`songs --init`, the web UI's create-song from a folder and bulk import,
    the config a track upload writes) leaves hidden files out. A folder holding `._Bass.wav`
    beside `Bass.wav` now gets a config with the one track; the init failed, reading the
    AppleDouble file as audio. A `.click.wav` is no longer taken as a track, nor a `.draft.light`
    as a light show.
  - The song files listing (`GET /api/songs/Ballad/files`, the song editor's file list) leaves
    out hidden files the song's config does not name: `.draft.light` and `._Bass.wav` were
    listed. One it names (a track's `file: .click.wav`) is still listed.
- **A trigger hit's velocity is held to 1-127 by one rule, whatever its curve**
  (`config::trigger::TRIGGER_VELOCITY`): the `linear` curve could give 0, which plays nothing (a
  peak of 0.006 over `threshold: 0.005`); it now plays at 1, as the `logarithmic` curve's lowest
  already did. A `fixed_velocity: 0` plays at 1 and `fixed_velocity: 200` at 127, where they were
  sent as written. The web UI's trigger editor takes the range from the same rule: its fixed
  velocity field and tooltip said 0-127, and a typed 0 or 200 was saved as typed; it is now held to
  1-127 (0 becomes 1, 200 becomes 127) and a blank field to the default.
- **A file's kind is read by one rule, in any case** (`songs::FileKind`): an audio, MIDI or
  `.light` file's extension now counts whatever its case everywhere on the song side, as the
  song file listing and the file browser already read it. `songs --init`, a web song create or
  bulk import, and the song config an upload writes take `Bass.WAV` as a track, `Song.MID` as
  the MIDI playback, `dmx_Lights.MID` as a MIDI DMX light show and `Show.LIGHT` as a light show;
  each was passed over as an unknown extension. A track upload or server import of `Bass.WAV`,
  `Notes.MID` or `Show.LIGHT`, a MIDI DMX upload or server import of `Show.MID` (named
  `dmx_Show.MID`), and a sample upload of `Kick.WAV` are taken; each was refused (400) as an
  unsupported file type. The web UI's lighting file list shows `Show.LIGHT`, its delete removes
  it (it was refused, "Can only delete .light files"), a new light file named `Show.LIGHT` keeps
  that name (it became `Show.LIGHT.light`), and MCP's song lighting tools take its name (they
  refused it: "lighting filename must end with .light"). Two consequences of
  counting every case in `--init`: a corrupt or empty `X.WAV`, or a `.LIGHT` that does not parse,
  now fails that song's init, as a lowercase one already did, where it was passed over; and the
  MIDI playback, the last MIDI file by name, may change (`notes.mid` with `old.MID` now gives
  `old.MID`, where it gave `notes.mid`). A song, playlist or profile config's `.yaml`/`.yml`
  stays lowercase: `song.YAML` is not a song config, as before. The web UI's file pickers take
  their lists from the same rule: the notification sound picker now offers `.mp4`, which the
  upload always took, and the light show's MIDI DMX picker no longer offers `.midi`, which the
  upload refuses and `--init` passes over.
- **A playlist's or profile's file is found by one rule** (`util::yaml_file_at`,
  `playlist::playlist_file`, `playlist::playlist_files`, `config::profile_file`): a name's file
  is `<name>.yaml`, else `<name>.yml`, else a new `<name>.yaml`, matched against the names the
  directory lists (so a `set.YML` on a case-insensitive filesystem is not taken for `set.yml`).
  It is used by the playlist loader, the web UI's playlist save and delete, MCP
  `read_playlist`/`write_playlist`/`patch_playlist`, a song delete taking the song off the
  playlists, and the web UI's profile read, save and delete. The profile list the config loads
  is unchanged: profiles are matched by the `hostname` inside them, so every profile file loads,
  `stage.yaml` and `stage.yml` alike, and the web UI lists both, as before. What changes:
  - A playlist kept as `set.yml` is saved by the web UI's playlist editor and MCP `write_playlist`
    (`name: set`) into `set.yml`; a new `set.yaml` was written beside it, and the loader went on
    reading `set.yml`, so the save had no effect. MCP `read_playlist` and `patch_playlist`
    (`name: set`) take `set.yml`; they failed, finding no `set.yaml`.
  - With both `set.yaml` and `set.yml` in the playlists directory, the loader now takes
    `set.yaml` and logs once, as it loads, "Playlist has two files: .../set.yaml is read,
    .../set.yml is not"; it took `set.yml` (the later file name) without a warning.
  - MCP `write_playlist`, `read_playlist` and `patch_playlist` with `name: all_songs` are refused
    ("'all_songs' is the player's own playlist and has no file"): `write_playlist` wrote an
    `all_songs.yaml` the loader never reads.
  - Deleting a song takes it off each playlist's file as the loader reads it: with both
    `set.yaml` and `set.yml` only `set.yaml` is rewritten (both were), and an `all_songs.yaml`
    is left alone (the song was taken off it). A playlists directory that cannot be listed is
    logged, where the song stayed on every playlist silently.
  - A directory entry that cannot be read is passed over with a warning ("unreadable entry")
    wherever the playlists or profiles directory is listed or a name looked up in it: the
    playlist loader and the web UI's profile list passed over it silently, the config's profile
    load failed with an error, and `mtrack migrate`'s profile step left every profile file
    unmigrated.
  - The web UI's playlist list (`GET /api/playlists`) gives each playlist `reserved`, true for
    `all_songs`; the playlist editor hides the playlist by it, holding no copy of the name.
  - A new playlist or profile whose file would differ only in case from one already there is
    refused, on every filesystem, since a case-insensitive one (macOS) would write into that
    file, which the player then ignores or reads under another name. `PUT /api/playlists/set`
    beside `Set.yaml` answers 409 "`Set.yaml` already exists; names differ only in case", as do
    MCP `write_playlist` (`name: set`) and `PUT /api/profiles/Stage` beside `stage.yaml`. Before,
    the first two created `set.yaml` beside `Set.yaml`, and the third `Stage.yaml` beside
    `stage.yaml`. A read or delete of such a name gets the same answer: `DELETE
    /api/playlists/set` and `GET`/`DELETE /api/profiles/Stage` answer 409, and MCP
    `read_playlist`/`patch_playlist` (`name: set`) give the clash error, where each said the
    playlist or profile was not found.
- **Profile files sharing a stem are each shown and edited in the web UI**: with `stage.yaml` and
  `stage.yml` in `profiles_dir`, the config editor's profile list and the lighting groups page
  threw (`each_key_duplicate`) and showed nothing, and the `stage.yml` row opened, saved and
  deleted `stage.yaml`. The web UI now addresses, links and selects a profile file by its full
  file name (`#/config/stage.yml`, `#/lighting/groups?profile=stage.yml`), and each row acts on
  its own file. A row shows the stem, or the full file name when the stem could be taken for
  another file (`stage.yaml` beside `stage.yml`, or beside `stage.yaml.yaml`); a stem no other
  file shares or is named shows as before (`pi-a`). A link by stem from before (`#/config/stage`)
  opens the stem's `.yaml`, else its `.yml`. A file whose name is not UTF-8 is listed read-only.
  `GET /api/profiles` gives each file's full name as `file` beside its stem `filename`, and
  `addressable`, false for a name the API cannot take back. `/api/profiles/<name>` takes a full
  file name the directory lists, else a stem (`.yaml`, else `.yml`):
  - `GET /api/profiles/stage.yml` reads `stage.yml`; it looked for `stage.yml.yaml`, which was
    not there (404). `GET /api/profiles/stage.yaml` with only `stage.yaml.yaml` there still
    reads that.
  - `PUT /api/profiles/x.yml` with neither there creates `x.yml`; it created `x.yml.yaml`.
  - A save with `If-None-Match: *`, which the web UI sends for a new profile, is only a create:
    one whose name reaches a file already there is refused (409 "a profile file
    `stage.yaml.yaml` already exists"), where it was merged into that file (`stage.yaml` with
    only `stage.yaml.yaml` there, or `stage` with only `stage.yml`).
  - A file that does not parse is listed by `GET /api/profiles`, with `error` saying why and its
    sections all false, where it was left out of the list though the API still reached it. The
    config editor shows the row with the error and does not open it; the groups page's picker
    leaves it out.
  - A link naming no profile file (`#/config/gone.yaml`, `#/lighting/groups?profile=gone`, or a
    name differing only in case) says so and opens none; the groups page opened the running
    profile in its place.
  - The status gives the running profile's file as `hardware.profile_file`, and the fixture
    test's "set up DMX" link opens that file (`#/config/stage.yml/lighting`), where it went by
    the hostname; an inline profile is linked by its hostname as before.
- **A new playlist or profile file is only ever created, never written over**: the web UI's and
  MCP's saves of a new playlist and the web UI's save of a new profile create the file with the
  filesystem refusing one already there (`create_new`), so a file made since it was looked up,
  or one the filesystem takes for the same name (case, or Unicode normalization on macOS), is
  refused (409; MCP: "a file `set.yaml` already exists") and left as it was.
- **The MCP lighting DSL reference is written from the parser**: `lighting_dsl_reference` left
  out the `move` effect, called a `dimmer`'s `start_level`, `end_level` and `duration` required
  (each has a default: 0%, 100%, 1s), said every effect must state a `duration` (a `dimmer` need
  not, and `hold_time` stands in for it on the others), listed only the `linear` dimmer curve
  (there are five) and left `white` off `static`. Its effects table -- each effect, the
  parameters it reads and their defaults -- and every keyword list (units, named colours,
  directions, patterns, transitions, curves, easings, layers, blend modes, layer commands,
  `per` values, the effects that read `color`) now come from the parser's own tables, so they
  cannot drift. Its closing tip faded out with `dimmer end_level: 0%`, which fades from 0% to
  0%; it now writes `start_level: 100%`.
- **Position help names every form**: the MCP `play_from`, `play_song_from`, `seek` and
  `evaluate_show` argument descriptions and the CLI's `play --from` and `seek` help now say a
  bare number of seconds (`90`) is a position too, as it always was.
- **Docs**: the OSC `status` message carries `Playing` or `Stopped` only (player configuration
  said it carried the elapsed time and duration); a `tempo {}` block may sit anywhere in a show
  or sequence body, the last one winning; `master`'s `speed` may go above 1; the lighting CLI
  commands use `--fixture-types-dir`/`--venues-dir`, not the config's `directories`; `migrate`
  takes a positional path; MIDI sample triggers match other event types exactly; MCP `status`'s
  `ambient` has a `source`; the web UI page lists MP4 and `.aif`, the MIDI controller's ambient
  and auto-play events, auto-play status events, and the audio stalled and reconnecting states;
  Home and End skip only while stopped or paused; a `strobe` can be flashed through a dimmer or
  colour channels. The docs' tables of effects, defaults, OSC addresses, trigger inputs, MIDI
  event kinds and CLI commands are now tested against the code.

- **A 6/8 MIDI tempo guess no longer warns of a poor fit**: the MIDI file's beats were scored
  against the click track's in dotted quarters, two to a 6/8 bar, while the click grid counts six
  eighths, so a correct 6/8 map from a click in eighths scored about 200 ms off (at 120 BPM) and the
  tempo editor showed its alignment warning. The score now counts the grid's beats (one per
  denominator note); where beat 1 falls is still found by the dotted-quarter pulse. Other metres the
  score now counts differently: 3/8 (three eighths a bar, where it was one dotted quarter), a
  whole-note denominator (one whole note, where it was a quarter) and denominators of 32 and above
  (one denominator note, where it was a quarter).
- **The editor takes as many sequence passes as the player, and a huge count no longer hangs**:
  setting a sequence's `loop` count in the timeline refused counts past 4,294,967,295 that the
  player reads; it now asks the player's own rule, which reads a count as a 64-bit number on every
  target (the web UI and a 32-bit Pi refused `loop: 5000000000`). A sequence count above 10,000
  (`loop: 5000000000`, or an inline loop's `repeats:`) plays 10,000 passes, the same as `loop`; it
  used to lay out every pass, which could hang the player and the web editor (`loop: 100000000`
  did).
- **A loop crossfade moves a 16-bit channel straight**: the DMX of a `loop_crossfade` (and of a loop
  break's fade and ambient light crossing in) faded a 16-bit channel's coarse and fine bytes each on
  its own, so pan from 0x00FF to 0x0100 went back to 0x00BF a quarter of the way through and
  overshot to 0x0180 halfway. It now crosses as the one value the two bytes make, by the same blend
  the web UI's view of the crossfade uses. A fixture's fine bytes and mirrored sections now cross by
  their channel's rule too -- any channel with a `fine` byte, from a GDTF profile or a fixture
  type's own `channel "pan" @ 1 fine 2` -- rather than fading each byte: a mirrored strobe or gobo
  switches at the midpoint (it faded); a mirrored pan or tilt holds where only one side points it
  (it faded from or to 0); and a mover's fine byte holds where one side does not point it (it faded
  to 0). Where two channels are patched over one DMX channel -- two fixtures', or one fixture's own
  (`channels: { dimmer: 1, strobe: 1 }`) -- the crossfade crosses it the same way every time and
  drops neither's byte: a 16-bit value's fine byte could go out on neither side, and the dimmer and
  strobe above crossed 0 to 200 as 50 or as 0 a quarter of the way, by run; it fades.
- **A colour fade keeps a byte both colours share**: a `cycle` with `transition: fade`, and any
  other blend of two colours, truncated each byte, so a byte the two colours share dipped by one
  mid-fade: red to orange flickered red 255 to 254, and white to white was 254 four percent of
  the way. Each byte now rounds to the nearest, by the engine's one interpolation, so a shared
  byte stays put and the rest may come out one higher (black to white halfway is 128, was 127).
- **MCP `write_song` rewrites a song that failed to load in place**: it took a song that did
  not load for a new one, and wrote `<songs>/<name>/song.yaml` beside (or over) the file the
  song came from; it now writes the file the song was read from, as the web UI's song editor
  does. A playlist listed as text says why a song is missing (`unable to find song <name>`, or
  `song <name> failed to load: ...`) where it said `(unable to find song)`.
- **MCP `set_ambient_mode` takes a mode in any case, as gRPC does**: `{mode: "On"}` was
  refused by MCP and taken by gRPC `SetAmbientMode`; both now read a mode one way (any case,
  spaces trimmed), and refuse another name with `unknown ambient mode '<name>': use auto, on or
  off`.
- **One error for a song lighting file that is not there**: MCP `delete_song_lighting`, which
  answered only "song `x` has no lighting file named `y`" now adds, as the other two did, "check
  the song's `lighting:` block for the exact filename it references".
- **One parse and validation for a config section update, on every surface**: MCP
  `update_audio`, `update_midi`, `update_dmx` and `update_controllers`, gRPC `UpdateAudio`,
  `UpdateMidi`, `UpdateDmx` and `UpdateControllers`, and the web API's `PUT /api/config/audio`,
  `/midi`, `/dmx` and `/controllers` all save through one parse and validation. What changes:
  - A body that is not the section's shape (MCP `update_audio{body: 5}`) answers `Validation
    error: invalid audio JSON: ...` everywhere. MCP said `invalid payload: ...`; gRPC said
    `invalid audio JSON: ...` (`invalid MIDI JSON`, `invalid DMX JSON`, `invalid controllers
    JSON`); the web API said `{"error": "invalid audio: ..."}`.
  - A section that parses but does not validate (an audio block with a bad sample format, say)
    is now refused by MCP and gRPC too, where only the web API checked; the web API now answers
    `{"error": "Validation error: <errors joined by "; ">"}` where it answered
    `{"errors": [...]}`.
  - gRPC `UpdateAudio`, `UpdateMidi` and `UpdateDmx` with `*_json: "null"` now remove the
    section, as an empty string always did; they were refused.
  - gRPC `UpdateControllers{controllers_json: ""}` answers `Validation error: invalid
    controllers JSON: invalid type: null, expected a sequence`, where it answered `invalid
    controllers JSON: EOF while parsing a value`.
  - `PUT /api/config/controllers` without a `controllers` field answers that same validation
    error, where it answered `missing controllers field`.
  - JSON gRPC cannot parse at all still answers `invalid <section> JSON: ...`, with the config's
    section name (`audio`, `midi`, `dmx`, `controllers`).
- **The terminal UI logs a transport key that fails**: a play, or a switch to `all_songs` or
  back to the playlist, that failed from the TUI's keys was dropped silently. The keys now run
  the transport actions the MIDI and OSC controllers run, so the failure shows in the TUI's
  log pane, as it is logged from a controller. An OSC address configured for both a transport
  action and an OSC-only one (pause, stop samples, loop section, seek, seek section) is now
  taken as the transport action.
- **One lock refusal on every surface**: MCP refused a write while locked with the player's
  `Player is locked. Unlock to make changes.` followed by its own hint naming the tool. It now
  answers that sentence alone, as gRPC and the web UI do. Which operations stay open while
  locked is one table for MCP, gRPC and the web UI; what each surface leaves open is unchanged.
- **A status that could not read ambient light says so on every surface**: when the status's
  read of the DMX engine timed out or failed, MCP `status` gave the ambient light as
  `{"available": false, "reason": ...}`, but gRPC `Status` and the web UI's playback message left
  it out, as though there were no DMX engine. gRPC's `AmbientStatus` now carries
  `available: false` and `reason` (new fields 5 and 6; mode and state are then empty), and the
  web UI's playback message carries `{"available": false, "reason": ...}`, shown on the
  dashboard as "Ambient light: no reading".
- **`mtrack verify --check` refuses a category it does not know**: `mtrack verify mtrack.yaml
  --check track_mappings` (a typo) ran no checks and exited 0. It now fails with clap's error
  listing the categories (`track-mappings`).
- **One text for "no effect engine"**: with no DMX engine, gRPC `GetActiveEffects` (and so
  `mtrack active-effects`) answered `No DMX engine available` and MCP `get_active_effects`
  answered `(no effect engine configured)`. Both now answer `no effect engine configured`, as
  MCP's lighting resource already said.
- **A song that failed to load says why on every surface**: a song whose files are there but
  did not load (a `.light` file that does not parse, say) was "unable to find song broken" to
  every MCP tool that takes a song (`evaluate_show{song:"broken"}`, `song_details`, ...) and to
  gRPC `PlaySongFrom`, and 404 `Song not found: broken` to the web API's waveform, tempo guess
  and files (`GET /api/songs/broken/waveform`, `/tempo-guess`, `/files`). They now answer
  `song broken failed to load: <the load error>` (400 on the web API). An unknown song answers
  `unable to find song <name>` everywhere: gRPC `PlaySongFrom` said `Song '<name>' not found`,
  the web API (those three, `GET /api/songs/<name>`, and the song file uploads) `Song not found:
  <name>`, and the web preview (`POST /api/lighting/evaluate`)
  `unknown song: <name>`; the preview's failed-to-load answer gains the `song <name> failed to
  load: ` prefix.
- **MCP `evaluate_show` has the web preview's bounds**: it took any number of times and any
  time, so `times: ["1e12"]` could hold a thread for a long time. Like the web UI's preview, it
  now refuses more than 64 times (`at most 64 times per request`) and a time past a week
  (`time out of range`). The web UI's preview now checks the song, and that it has lighting,
  before these bounds: 65 times for an unknown song answers 404 `unable to find song <name>`
  rather than 400, and for a song with no lighting `song `<name>` has no lighting loaded` rather
  than `at most 64 times per request`.
- **A per-section notification sound that does not load is logged like the others**: a section
  override (`notifications.sections.<name>`, global or per song) that failed to load was logged
  as `Failed to load section notification override` (or `Failed to load song section
  notification override`) with a `section` field; it is now logged as `Failed to load
  notification audio override` with `key=section:<name>`, as the event overrides are.
- **A fixture patched up to DMX address 65535 does not wrap**: a channel past 65535 was written
  to address 0 and up (or stopped the player in a debug build); it is not sent, as the fixture
  test's overlay already had it.
- **A fixture test of a type with no channels lights no venue fixture**: the web UI's fixture
  test warned that a type with no channels was lit over the venue fixture at its address. It
  occupies nothing, as the venue's patch check has it.
- **A tempo start keeps its time when its unit is switched**: in the web UI's tempo editor,
  switching a light show's tempo `start:` between ms and s relabelled the number, so `500ms`
  became `500s` and the tempo map moved by minutes. The switch now converts the value
  (`500ms` is `0.5s`, `1.5s` is `1500ms`) to the same time as the player reads it.
- **Resizing one loop on the timeline changes only that loop**: dropping a resized loop block
  wrote its pass count to every sequence reference in the cue; it now writes it to the dragged
  reference alone.
- **The stage views strobe at the rig's rate**: the plot, the timeline preview and the 3D view
  flashed a strobing fixture at a rate guessed from its strobe byte alone (2–20 Hz, the same
  for every fixture), ignoring the fixture's strobe range and curve, so a PixelBrick at 10 Hz
  flickered at about 19 Hz on screen. The player now says the rate: each fixture's strobe byte
  read back through its own strobe rule (a `strobe_rates` map beside the bytes in the `state`
  message and in `/api/lighting/evaluate`), and, in an evaluation only, the effect's own rate for a
  fixture with no strobe channel, whose colour or brightness the player flashes (on the live
  stream those bytes flash by themselves, so no rate rides with them). The views flash at
  that; the guess is gone.
- **MCP positions never read `1:60.000`**: `format_duration` rounded the seconds to the
  millisecond on their own, so 119.9996 s came out as `1:60.000`; it is `1:59.999` now, the
  minutes and seconds every surface shows with the milliseconds truncated after them.
- **A tempo guessed from a MIDI file in 6/8 lands on the right bar** (#636): the guess rolled a
  bar over every *numerator* quarter notes, so in any metre but x/4 a tempo or signature change
  was placed bars early (a 6/8 file's change at bar 5 was guessed at bar 3), further the longer
  the file. A bar is as many quarter notes as the tempo map has it. The file's tempo is now read
  as playback reads it: 120 BPM until its first tempo event, the conductor track's events for a
  Format 1 file, each track's own (offset) for a Format 2 file, the last event at a tick winning.
- **MCP reports a caller's fault as the caller's**: a stale config checksum, a profile index
  past the end, a seek or a section loop the player refused (nothing playing, no such section)
  and a play that could not start came back as `internal_error`; they are `invalid_params`
  now, as a config that would not validate already was. Every transport maps one
  classification of each error (not found, precondition, invalid, internal) to its own codes;
  gRPC answers a bad profile index with `InvalidArgument` rather than `OutOfRange`.
- **The light show watcher sees every save**: it reloaded a `.light` file only when its
  modified time had moved forward, so a second save within one tick of the clock, or a backup
  restored over the file, went unnoticed until the next edit. It now goes by the file's
  modified time and length, as the song's own reload of a show does.
- **The web UI reads a flat-layout song's own YAML**: `GET /api/songs/<name>` looked for
  `song.yaml` or `song.yml` in the song's folder, so a song kept as `<name>.yaml` beside others,
  or loaded from a `config.yaml`, answered with a bare summary (or another song's file). It now reads the file the song was
  loaded from, as every other surface does.
- **`mtrack seek 90s` seeks**: the CLI parsed a position with the lighting DSL's time parser,
  which does not take an `s` suffix, so `90s` or `1:30s` fell through to a seek to a *section*
  of that name. It now parses positions as every other surface does (`90`, `90s`, `1:30`,
  `1:30.5s`), with the leading `@` the DSL's parser took (`@1:30`), surrounding whitespace
  trimmed, and fractions kept to the microsecond where the DSL's parser cut them to the
  millisecond.
- **MIDI DMX writes a channel's fine byte and mirrors**: a 16-bit channel driven from MIDI got
  its coarse byte alone, and a ganged channel its first copy; both go out as a show's value
  does, through the one byte resolution. On a 16-bit channel the value is rounded on the
  16-bit scale, so mid-fade its coarse byte can be one above the truncated byte MIDI used to
  send; an 8-bit channel's byte is as it was.
- **`evaluate_show` reads an optic or a setting as dark**: `is_dark` counts only the levels
  going dark takes to 0 -- not zoom, focus, iris, frost, nor a snap channel such as a gobo --
  the rule the fade to dark goes by, so a zoom at its setting no longer makes a dark rig read
  as lit.
- **A head moves on a `pan:1` or a fine byte**: a fixture's panning and tilting are derived by
  the rule the crossfade goes by, so a GDTF profile's sectioned pan or tilt, or a fine byte on
  its own, makes it a mover for lint, validation and the fit, where only a channel named
  exactly `pan` or `tilt` did.
- **A GDTF export's home for a head is the centre of the span it is pointed over**: the
  `Default` of a pan or tilt goes through the one degree span the pointing math uses -- the
  channel's range, else a function's degrees, else the assumed travel -- where it took the
  range alone and fell back to 128.
- **`evaluate_show` reads a GDTF head's `pan:1` as pointing, not lit**: `is_dark` counts pan
  and tilt out by the same rule as the crossfade, so a section of either (`pan:1`, as a GDTF
  profile names it) parked at centre no longer makes a dark rig read as lit. The MVR export's
  test of whether a fixture moves goes by the same rule, so a head with only sectioned pan or
  tilt channels counts as a mover and is not linked to a focus point near its rest beam.
- **`diff_show` positions are on the map the player plays**: a song's shows all play to the first
  show's `tempo` block (or the song's tempo), and the diff's `@measure/beat` positions now report
  where each cue lands on that map. A second file's own block placed its cues' positions, so the
  diff said a cue was where that file put it, not where it plays.
- **A sequence written past a tempo change is placed by the beats it spans**: a sequence's
  cues, and its pass, are counted in beats on the map it was written against, through the
  tempo changes there, and laid down by that count where it is used. They were counted at the
  map's starting tempo whatever it did afterwards, so a sequence of one bar at `@3/1`, after a
  change from 120 to 60 BPM, was placed as two bars. The same count places a sequence inside
  another, which ran at the outer's starting tempo through every change, with its durations in
  beats or measures re-read where it plays.
- **`stop sequence` stops by chain**: an effect belongs to every sequence it was started
  through, so `stop sequence "inner"` stops every instance of the inner started through an
  outer, wherever the outer started it, and `stop sequence "outer"` -- written, or a looped
  outer's own stop at each pass -- stops the inner's effects with the outer's. Expanding the
  outer used to rename every effect to the outer's, so `stop sequence "inner"` stopped nothing.
- **A sequence of layer commands loops**: a pass with no effect in it lasts until its last cue,
  as an inline loop's always has; it lasted no time, stacking every pass on the first. A pass
  starts at its earliest cue, not the first one written.
- **Under an `offset`, the whole tempo map moves with it**: a cue at `@bar/beat` after
  `offset N measures` is its score position's time plus the offset, with every tempo change,
  positioned by bar or in time, moved by the same offset -- the rule lengths and tempo lookups
  already followed. The position walk moved only the time-positioned changes, by the offset's
  worth of beats on the unshifted map (a cue at @5/1 after a change at 6 s under a one-bar offset
  fired at 11 s; it fires at 12 s), and the lighting timeline placed, dragged and snapped cues the
  same wrong way; it follows the one rule now.
- **A length in measures at a tempo that is not a number no longer hangs**: the bar walk it
  used looked for a beat position that is not finite for ever; the one bar walk now stops, as the
  bar-and-beat lookup already did.
- **A song without a show no longer brings the last song's back on an edit**: the last song's
  light show file watcher went on running under a song with no show of its own (MIDI DMX only,
  or no lights, and with ambient light fading in over the last song until it was all the way in),
  and saving that file put its show back on the rig. It stops with the song now, as it already
  did when the stage went dark between songs, and an edit it took in just before the song
  changed reloads nothing.
- **Status answers while the effects loop is stalled**: the gRPC `Status` call and the web UI's
  playback updates read the ambient light without a bound (the web UI on a runtime worker), so an
  effects loop wedged holding its lock hung them too. Every surface now reads the player's status
  one way, its reads of the lights bounded at 500 ms as MCP's `status` already was: a read that
  does not answer leaves the ambient light out (gRPC, web UI) or says so (MCP), and a read still
  outstanding is waited on by the next status rather than started again, so a stalled lock holds
  one thread, not one per poll. The web UI's
  position no longer wraps within an armed section on its own: the position every surface reports
  is already the song's, every loop jump put back as it falls due.

- **MIDI notes on the beat clock's grid**: on a rig with audio, a song's notes took the first
  audio buffer after the start for their zero, and then went out only as the audio clock moved,
  so they sat up to a buffer behind the beat clock, and up to a buffer late again. They now share
  the beat clock's zero (measured against the audio over the song's first half second, the notes
  going on the computer's clock until then) and follow the audio's clock through a delay-locked
  loop, as JACK does: evenly spaced however unevenly the audio's callbacks come. On a sound card
  they stay within a few milliseconds of the beat clock's grid; on a device whose clock is far
  off the computer's, they follow the audio, at its own rate. An xrun or a stall puts them at
  most an audio period ahead of the audio, and they go on with it once it does. The playback
  delay is waited on that clock too, and the beat clock's Start (or Continue) goes out before a
  note due with it.
- **The beat clock keeps its count when it starts late part way in**: a start part way into a
  song (or, with `beat_clock_seams: relocate`, a loop's jump) that the beat clock noticed a 16th
  note or more late sent the pulses it had missed in a burst. It now puts the gear at the next
  16th still to come with a Song Position Pointer and goes on from there. A late start at the top
  of the song still sends Start and the missed pulses.
- **The beat clock stays with the audio after a section shorter than a pulse**: such a section
  has no pulse to go back to, and the clock ignored its jumps, so once it was broken the clock
  ran ahead of the audio by the time spent going round it. The pulses after it now fall due
  later by as much.
- **A tempo of 0 or a ramp of no length is refused in a lighting show**: the `tempo` block took
  `bpm: 0` and `transition: 0` (or `0m`). A ramp of no length gave the beat walks no number, and
  a tempo of 0 put every later beat infinitely far away. The show now fails to parse, with the
  same messages as a song's `tempo:` config.

- **The lighting timeline follows tempo ramps**: the web UI's timeline editor took every tempo
  change as a snap, so after a ramp its grid, its `@bar/beat` positions and its snapping disagreed
  with the player. It now sizes and follows each ramp as the server does. It also counts beats in
  quarter notes, as the `tempo` block does, so a bar of 6/8 holds three. It places bars after a
  time signature change in the new signature, and a change mid-bar from the next bar. A
  signature change written past its bar's end governs from the bar it falls in, as the server
  has it. The tempo lane marks a signature change from the barline it governs from, and labels
  a stretch inside a ramp with the tempo there.

- **The lighting timeline places offsets as the player does**: an `offset` lasts its bars at
  the tempo where its cue sits, before any earlier offset. The timeline used the cue's shifted
  position, so an offset issued before a tempo change could take the later tempo. A
  `reset_measures` now drops the offset for the cues after it, and effect durations are timed
  from the cue's own place in the tempo map, as the server times them. Under an offset, a tempo
  change positioned in time moves with the offset while one positioned by bar stays on its bar,
  as the player has it, so a bar-positioned cue lands where it plays. Placing a cue with a
  double-click, or dragging one, goes through the same tempo map, so it lands where it was put.
  The ruler, the grid and the tempo lane drop the offset at a `reset_measures` as the cues do. A
  resize snapped to one beat or one bar saves as `1beat` or `1measure`; float noise could save it
  as milliseconds or beats.

- **A tempo change before the tempo's start is refused**: a lighting show whose `tempo` block
  had a change timed before its `start` (`start: 5s` with a change `@2.000`) crashed the parser.
  It is now a parse error saying the change is before the start. A tempo map built some other
  way counts such a change as at bar 1.

- **A mid-bar time signature change takes effect from the next bar everywhere**: a time
  signature change on a beat other than 1 governs from the next bar in the beat grid and the
  beat clock, but the tempo map placed later bar-positioned changes as if it governed at once,
  and the show's time signature lookups (an `offset`, an effect's rate in measures) switched to
  it at once too. A tempo change a few bars after one (`@2/3 { time_signature: 3/4 }`, then
  `@4/1 { bpm: 60 }`) came in at the wrong time, out of step with the grid and the clock. Both
  now follow the grid: the new signature from the next barline, the later change on the bar the
  grid puts it on. Likewise, bar-positioned changes after a time-positioned signature change now
  resolve where the grid puts them.

- **Tempo changes resolve in time order, whichever way they are positioned**: a tempo map took
  every time-positioned change (`@10.000`) ahead of every bar-positioned one (`@20/1`), and
  counted the time before a time-positioned change at the tempo it changed to. A bar-positioned
  change after one came in at the wrong time (bar 20 after `@10.000 { bpm: 60 }` at 76s rather
  than 66s), and one before it could crash the parser. Changes are now taken in the order they
  fall, each reached through the tempo, and any ramp, of those before it; the beat grid and the
  clock likewise count a time-positioned change after an unfinished ramp through the ramp, so it
  comes in at its own time, and a time-positioned signature change after one governs from the bar
  its position falls in. The bar and beat a time is reported at (the lint, show diffs and
  analysis, the MCP tools) are counted the same way, through ramps and mid-bar signature changes.
- **Song starts no longer spin two cores**: the MIDI and lighting threads busy-waited for the
  other subsystems to be ready at every start and seek, taking CPU from the audio and lighting
  preparation they were waiting for, most noticeably on a Raspberry Pi. They now sleep until
  the start. The lights then wait at most one audio buffer for its first sample, as before; the
  notes go on the beat clock's zero (see "MIDI notes on the beat clock's grid").
- **Lock mode holds on every control surface**: the lock was enforced only by the web UI's own
  routes, so gRPC config writes (from the `mtrack` CLI, other gRPC clients, or the web UI's
  gRPC-Web endpoint) and MCP writes went through while locked. Now gRPC `UpdateAudio`,
  `UpdateMidi`, `UpdateDmx`, `UpdateControllers` and the profile RPCs answer
  `FAILED_PRECONDITION`, and every MCP tool that writes config or project files answers a tool
  error saying the player is locked. Reads and playback controls still work on both, and track
  gain changes still save to the profile. Since mtrack starts locked, unlock it from the web UI
  before changing config over the gRPC CLI or MCP. When the web UI cannot start, the player runs
  unlocked, since nothing else could release the lock.
- **A seek no longer blips or cuts other sounds**: a seek faded every sound in the mixer, a
  triggered sample or notification included, and a loop's next pass or section's next time round
  scheduled to start a moment later survived it and played a 5 ms blip once its start came. It
  now fades only the song's own audio, and nothing scheduled after the fade starts.

- **A section can end on the song's end**: a section whose `end_measure` is past the song's last
  measure ended on the last beat, a beat short of the end of that measure; it now ends with the
  measure (or the song, if that comes first).

- **Editing the show of a song with no audio moves its loop point**: a looping song with lights
  but no audio went round at the length its show had when it started, whatever the show was
  edited to while it played; it now follows the edit.

- **Notes held across a section's loop point**: a section's jump lets go of the notes it cuts,
  which were left hanging.

- **A looping song's passes are decided once, and followed by everything** (#606): the audio
  (or, with no audio, the playback's own publisher) now decides a looping song's passes as it
  decides section loop jumps, on the same trigger, and puts them in the same log, each with its
  overlap; the notes, lights, beat clock and position follow them all from there instead of
  each keeping a pass grid of its own. A plain loop now restarts on the trigger rather than when
  the audio files run out, and a loop break's fade carries on into another pass from where the
  pass actually ends. The notes and lights also follow the log until the playback is over,
  rather than stopping at their last note or cue: a show whose last cue falls inside a section
  that keeps looping is re-cued each time round, and a section armed after a song's last MIDI
  note plays its notes again. A song without loops ends as it did.

- **MCP tools refuse arguments they do not take**: an unknown argument was dropped without a word,
  so `play_song_from` given `position` instead of `start_time` played from the top. Each tool now
  refuses it, naming the arguments it takes.
- **The beat clock follows section loops, and keeps with the audio over long loops** (#604): a
  section loop took the notes and audio back to the section's start at its end, but the clock ran
  on along the song. It now goes back with them, and plays on once the loop is broken. And the
  clock, timed on the computer's clock for smoothness, is now steered onto the playback clock the
  audio follows, read at random points so no tempo lines up with the audio buffers, and moved at
  most 0.5ms every 2 seconds, so a loop played for minutes no longer drifts off the audio by the
  few ms a minute the two clocks differ.
- **Section loops: one decision, followed by everything**: the audio, lights, notes and beat
  clock each decided for themselves when a section loop went round, so they could disagree, and
  several flows went wrong: arming a section again after breaking a loop (as reactive looping
  does, section by section) left the audio on the old section's grid, so it jumped at once or at
  the wrong moment; the lights never looped again after the first break, and arming another
  section while one looped jumped them forward; and the notes stopped for good at a break, or
  went quiet into a section armed while another looped. Now each jump is decided once -- by the
  audio when it plays, otherwise (no audio, or none that starts) by the playback itself -- as it is
  committed to, and the lights, notes and beat clock follow it, playing on from wherever it
  leaves the song. A section armed loops from where playback reaches its end, counting the time
  loops so far have put back;
  a loop the audio had nothing ready for goes round a moment late rather than not at all, and the
  section the playhead is in is ready to loop after a break too. The notes' replays start on the
  loop point rather than as much as 5ms early. The reported position counts each loop as it
  falls due: it used to read past the section's end for a few ms after every loop, which with
  sections back to back flipped the reactive offer to the next section and back each time.
- **Reactive looping after a break**: breaking a loop straight into the next section (sections
  back to back) left the state on the broken loop for the rest of the song, so no section was
  offered again; and once any loop had gone round, a section armed afterwards showed as looping
  at once. The next section is now offered, and a loop shows as going round when it does.
- **The beat clock's playback delay counts from the start** (#600): it counted from whenever its
  thread noticed playback had started, so its Start and every clock could land a few ms after the
  notes and audio, by a different amount each time. It now counts from the playback clock's start,
  as the notes do.
- **A reload no longer races the round it replaced for a device** (#603): a hardware reload cancels
  the init round under way, but a device that round was opening stayed open until it finished, and
  a new round opening the same device (the trigger input, say) was refused it as busy and went on
  without it. A round now starts only once the one before it has finished, and a cancelled round
  stops waiting for olad at once rather than retrying it for up to 45 seconds.
- **A hardware reload keeps the audio triggers**: dropping the trigger engine only signalled its
  input thread, which noticed up to half a second later, so the replacement opened the input device
  while the old stream still held it, failed with "device busy", and went on with no triggers until
  the next reload. The engine now wakes the thread at once and waits for it to close the stream, and
  a retry backoff no longer outlasts shutdown.
- **A config change made over MCP takes effect**: `update_audio`, `update_midi`, `update_dmx`,
  `update_controllers` and the profile tools saved the change but never reloaded the hardware, so it
  did nothing until something else reloaded it or mtrack restarted. They now reload it, as the gRPC
  and web config changes do; during playback the reload waits for it to end.
- **A controller change restarts only the controllers it changes (#578)**: a change to any one
  controller restarted them all, so adding an OSC or gRPC controller over MCP tore down the MCP
  server answering it, and its sessions with it. Controllers whose config is unchanged now keep
  running, a web UI config save included; MIDI controllers, whose song-change notifiers go
  together, restart together, and also when a reload opens a new MIDI device, for a changed MIDI
  config or a device gone, so they listen on the new one. A reload of an unchanged MIDI config,
  or two in quick succession, keeps the device and the MIDI controllers on it, opening it afresh
  in place, so one unplugged and plugged back in is heard again; its beat clock goes on with the
  tempo it held between songs (`persist_tempo`), and a controller whose watch the reopened device
  could not take over reads as an error and is retried. "Restart controllers" still restarts them
  all, and a MIDI controller restarted on the device it had now hears it again. A changed
  controller waits for the one it replaces to let go of its port, and one that cannot bind its
  port shows the error in the status rather than "running", and is retried on the next reload. So
  is one whose predecessor has still not stopped after five seconds: it is not started on top of
  it, nor is the one replacing it, or its retry, while that predecessor still holds on. A second
  MIDI controller, which could never watch the one MIDI device, is refused by config validation;
  one that gets past it reads as that error, and is no longer retried, which restarted the
  working one each time.
- **A config change the next start would refuse is refused (#578)**: changes made over MCP,
  gRPC or the web UI (`update_controllers`, the profile tools and the other section updates)
  were saved without the checks a load runs, so a second MIDI controller, say, was written and
  applied, and mtrack then failed to start. Each change is now checked as the whole config the
  next start would load, and one that fails is not saved: MCP answers invalid params, gRPC
  `INVALID_ARGUMENT` and the web UI a 400, with the reason.
- **The latest move takes a mover, whatever its layer (#599)**: two moves on different layers
  over one head blended by layer, and where the head came to rest depended on how you got there:
  played through, after a seek and in `evaluate_show` it could land on three different poses. A
  move now takes its heads from any move already on them, on any layer, and the head carries on
  from where it is (unless the move has a `from`); the move it took them from runs on its other
  fixtures, or ends. Played through, after a seek and in `evaluate_show` alike, the head rests
  where the latest move leaves it, and a show whose last move was taken over ends when the one
  that took it does.
- **A mover cut part way through a move keeps its pose after a seek (#596)**: a layer `clear` or a
  `stop sequence` part way through a move leaves the head where it was, as the song plays, but a
  seek past the cut (or `evaluate_show`) left the head with no pose at all, so the next move
  without `from` snapped instead of sweeping from there. A seek now puts the head where the cut
  caught it. A full `clear()` still lets the head go.
- **Same-time cues from different shows fire in a steady order (#597)**: a file's shows came back
  in hash order, which changed from one timeline build to the next -- every section loop pass and
  crossfaded loop pass builds one -- so of two cues at the same time in different shows (a `stop
  sequence` and a `sequence`, two moves on one head) either could go first. Shows now keep their
  files' order and their order in each file, in the player, ambient light, `evaluate_show` and
  the MCP tools alike.
- **A stopped looping sequence no longer stretches the show's end (#594)**: the show's end counted
  every pass of a sequence, even those cued after a `stop sequence` ended it, which never play. A
  `loop: loop` sequence stopped part way put the end at its 10,000th pass, so a song with no audio
  ran for hours (its length, seek bound and progress bar), and an ambient show waited that long to
  loop. The end now counts only the passes that play.
- **Cues less than a frame apart apply in turn (#592)**: cues that landed in the same frame were
  applied all their layer commands first, so a `clear` or `stop sequence` cued a few milliseconds
  after an effect ran before it, and the effect stayed on, though a seek to the same point had it
  gone. Each frame's cues now apply time by time, as a seek replays them, everywhere a show
  plays: the song, a loop's outgoing pass, ambient light and `evaluate_show`.
- **`stop sequence` stops only the sequence it names (#591)**: stopping `verse` also stopped every
  sequence whose name starts with `verse_`, such as `verse_two`, as the song played and after a
  seek. A sequence's effects are now matched by its exact name.
- **A name that would read wrong or vanish is refused (#578)**: a playlist, profile, song or file
  name that was blank, had space at either end, started with a dot (a song directory so named is
  skipped as hidden) or held a control character was accepted. Such names are now refused for
  anything new, a song directory a new song or track upload makes included, at any level of a
  nested one; a file already named so can still be saved, renamed and deleted.
- **A show edited during playback reloads where the lights are (#593)**: with a lighting
  `playback_delay`, a hot reload of the `.light` file rebuilt the show at the song's time rather
  than the lights' one, the delay ahead of the rig: cues in between were skipped, effects jumped
  ahead and a freeze held at the wrong point. It now rebuilds at the same point a seek does.
- **A show that loops a sequence for good builds at once (#595)**: a `loop: loop` sequence expands
  to 10,000 passes, each stopping the one before, and working out the show's end checked every
  effect against every one of those stops: seconds for a looping verse under a long bed (10 s
  for 160,000 cues on a loaded x86 machine). That held up each pass of a crossfaded looping song
  and the ambient show's start, which stalled DMX output. Clears and stops are now looked up by
  layer and by sequence, and the same show builds in 40 ms. The lint's past-end and overlapping
  `replace` checks use the same lookup.
- **Show analysis counts freezes and the speed master (#598)**: `analyze_show` (MCP
  `analyze_show`) split a show at its effects' authored ends, so a look frozen for a second was
  missing that second from the span and its group's time, and a look sped up to end early hid the
  dark gap after it. It now splits at the ends the show really has, as worked out for the show's
  end and for seeks.
- **A malformed OSC address no longer stops OSC control (#574)**: one bad packet ended the OSC
  driver until a restart. It is logged and skipped.
- **A burst of OSC messages no longer deadlocks the driver (#575)**: with both its queues full,
  the receive task and the status broadcast each waited on the other. The receive task now goes
  on sending while it waits to hand on a command, so neither waits on the other, and nothing is
  dropped: neither commands nor any of a broadcast's status and track gains.
- **MIDI DMX looks come back after a seek (#583)**: a seek, play-from or section loop started a MIDI
  DMX show past every event before its start point, and since #581 a channel nothing writes goes to
  0, so a look the show set once and held stayed dark. Those events are now put back as playback
  starts: notes and CCs with their values, a dim at the level it has reached and still on its way,
  and the last dimming speed. This now happens at every section loop iteration too, with no dark
  frame in between.
- **A start at or past the song's end is turned down (#584)**: `play_from` (MCP, REST, gRPC) had no
  length check, and `seek` accepted exactly the song length. Audio then had nothing to play, and
  the playlist skipped the song. Both now refuse the position and leave the playlist where it is.
  A pause on a later pass of a looping song resumes from its place in that pass.
- **A show file edited on disk is what the song plays next (#585)**: a `.light` file was parsed
  once, when the song loaded. An edit made outside mtrack (an editor, `git pull`) never took effect
  until a restart, and one the hot reload picked up during a playback was gone at the next play. A
  show file is now parsed again once it changes; one that no longer parses keeps the last good
  show.
- **`freeze` and the speed master hold cued effects (#586)**: a cued effect on a frozen layer still
  ended at its normal end, so a frozen look went dark and was gone at the unfreeze. One on a slowed
  layer was cut off at its full-speed end. Both now end on the time they play on. An effect cued
  during a freeze now starts from its beginning at the unfreeze, without waiting out the freeze
  again.
- **A seek counts freezes and the speed master before it (#589)**: a seek, play-from or section
  loop rebuilt the show from its history on score time alone, so a look frozen for good went dark
  after a seek past its normal end, a seek into a freeze or into a slowed effect dropped it, and a
  frozen rainbow held the colour at the seek point rather than the one it froze on. The history now
  plays its freezes, unfreezes and speed masters as the engine does live.
- **An effect that has been frozen keeps to the song afterwards**: once unfrozen, a cued effect was
  timed on the lighting engine's own clock, which steps a fixed frame each tick and falls behind
  the song where frames run long, so it ended late -- 100-140 ms after a 5 s freeze on a Pi, and
  more the longer it ran. It now plays on song time less the time it spent frozen.
- **A slowed or frozen effect at the end of a show runs its course (#590)**: song time stops once
  the show is over, and the show's end was its effects' authored ends. An effect slowed by the speed
  master, or frozen with its unfreeze as the show's last cue, outlasted that end and stayed lit for
  the rest of the song. The show now runs until such an effect has really ended; one left frozen
  for good holds to the end of the song's audio.
- **A speed change applies from where a look is**: the layer speed master scaled a look's whole
  time since its cue, so slowing a fade half way dropped it back to a quarter in one frame, and a
  slow-down on a look's last instant brought it back to half way to play its second half again. A
  speed change now applies from the moment it lands: the look carries on from where it was, faster
  or slower. A look cued just before a speed change, freeze or unfreeze in the same frame runs as
  its layer did until then, as a seek has it.
- **A freeze or speed change lands on its cue's own time**: a freeze held from the frame before the
  one its cue fired in, so a look frozen on the very instant it ended was held for good, and a seek
  to the same point had it over. Freezes and unfreezes (speed 0 and back too) now take their cue's
  song time.
  A seek's rebuild of the show also follows the cues at one time as they fire live, layer commands
  and stops before effects: an effect cued at the same time as a clear of its layer or a stop of its
  sequence (from another show or file, say) now survives a seek as it does when played, and a
  sequence stopped and restarted at once comes back as it played.
- **A cue at a loop restart lands on the right pass**: a cue fired just as a section loop restarted
  could also play on top of the restarted state. One fired just as a looping song started its next
  pass could land on the new pass instead of the one fading out.
- **An effect that ends mid-song no longer leaves its lights on (#581)**: a channel no effect drove
  any more -- its effect over, or MIDI DMX on it cleared at the next song's start -- kept its last
  value on the rig, while the web UI and `get_fixture_state` showed it dark. A level or colour
  nothing writes any more now goes to 0 at once -- ganged sections and fine bytes too -- and a
  position or setting (pan, gobo, a mode) holds where it was. So a song whose first cue comes after
  its start now starts from dark, as the web UI showed, rather than holding the last song's look.
- **An edit to the active playlist keeps the song playing current (#576)**: saving a playlist
  kept the position's index and pointed it at whatever entry then sat there, so status, Stop,
  Next and the loop ending all acted on another song: a song moved under a playing one got the
  looping song's fade-out, and a looping song lost its graceful ending. Every playlist now keeps
  its place by song across a reload, and a song an edit takes away while it plays or is paused
  stays current until the playlist moves on: Play resumes a paused one where it was, and Next
  goes to the entry that took its place, as Stop or its end does; the dashboard shows it as none
  of the list's entries. Deleting or renaming the active playlist keeps the song playing current
  in all songs. A song or playlist edit no longer sends any playlist back to its first entry.
- **A Stop or pause during a loop break stops on the song it was going to (#576)**: Next or
  Previous on a looping song names the song it moves to and starts fading into it, but a Stop or
  pause in the moment before the player moved on left it on the looping song (with a `fade_out`,
  a Stop ended that song over it instead), and one just after could not keep the next song from
  starting. The player now stops on the song the break was going to, with no paused position, and
  a Stop at any point after keeps it from starting; so does a Stop as an auto play's gap runs
  out. A seek in that moment still calls the break off and seeks in the looping song.
- **Playlist saves refuse what the player would not load, and take turns (#578)**: a save naming
  a song the player does not have was accepted, and the playlist then vanished, the player falling
  back to all songs if it was the active one. `auto_play` or `fades` lists of another length than
  the songs were laid over the entries by position. Both are now refused with a 422, as is an
  ambient show outside the project (`../`, or an absolute path). MCP `write_playlist` and
  `patch_playlist` refuse an unknown song too. Saves of one file at once no longer fail with a
  500: writers of one file now take turns while they stage the new content, not only while they
  rewrite the file, and a write that fails before it rewrites the file leaves no empty file or
  staged copy behind. The playlist editor's saves, and MCP's, take turns from reading the file
  to reloading the player. The player reads a playlist, song, profile or lighting file whole,
  never caught midway through a save, which it took for broken: a playlist so read was skipped,
  an active one falling back to all songs.
- **A raw config save takes effect, or changes nothing (#578)**: `PUT /api/config` (the config
  editor's raw save) wrote the file but left the running config and hardware on the old one, so
  the next settings change wrote the old config back over the save. It now reloads the config and
  the hardware, as a profile save does; during playback the save is made and the reload waits until the
  player is idle (see "A config change while a song plays" under Changed). A save the
  player cannot load (a broken profile in its `profiles_dir`, say) puts the file back as it was
  and reports that it was not saved.
- **A config save raced by a play applies when the song stops (#578)**: a song started between a
  save's playback check and its hardware reload had the reload refused, while the save still
  answered "saved" and the rig ran on the old config until something else reloaded it. The
  reload now waits for the player to go idle, and for a song still fading out (a looping song's
  ending, or after a loop break) to be out, and runs then. A paused song is not idle: it is a
  show in progress that must resume at once, so the reload waits for it to be stopped or moved
  off. A
  position cued by a seek while stopped is not a pause, and holds neither. A config change's
  reply over MCP, gRPC or the web UI says which: `applied` is false while the reload waits, with
  a `message` saying why.
- **A stop forgets the section loop**: a section loop armed and then stopped stayed armed, so the
  next playback (the same song from the top, or another song after Next) looped that section, at
  the old song's bounds, once it got there, and the status showed it looping. A section loop, and
  the reactive loop's offer, now go with the playback they were made in: a stop, a seek, a move
  to another song or playlist, or the song ending forgets them, and a fresh start begins with
  none. A pause keeps them, and the resume loops on.
- **A song ending by itself leaves nothing running**: each song that played to its end left its
  section boundary poller running, waking every 50 ms for as long as mtrack ran. It now ends with
  its song.
- **MIDI status events no longer pile up over hardware reloads**: each hardware reload (a config
  or profile save) started another status-event loop beside the ones before, each holding the MIDI
  device it started with and all of them emitting. A reload now stops the old loop.
- **A huge seek no longer stops OSC**: a seek over OSC to a number of seconds too large for a
  duration (`1e30`, say) panicked and took the OSC receive loop with it, so OSC went deaf until
  mtrack restarted. It is now turned down as an invalid seek, and the MCP tools that take a time
  turn it down as invalid too, rather than failing the request.
- **The last song, taken off the list while it plays, ends after the last entry**: when it ended,
  the playlist settled on the entry now last and read that as having moved on to it, so that
  entry's `auto_play` started a song already played, and the gap played its ambient light rather
  than the playlist's. It now ends as the last entry ending does.
- **Playing a song by name announces it**: playing a song by name (from the web UI, MCP's
  `play_song_from`, or gRPC) moved the playlist to it without emitting the song-change MIDI event
  or telling song-change notifiers (a Morningstar controller, say), which went on showing the song
  before. It now announces it as Next and Previous do, and its move can no longer be
  lost to a playlist save landing at the same moment.
- **A playlist switch can no longer race a play**: a switch checked nothing was playing and then
  let go before switching, so a play landing in between started a song on the playlist being
  left, which the switch then took out from under it. The check and the switch are now one step.

### Security

- **Dependency advisories cleared**: Rust: `pulldown-cmark` 0.13.6 (RUSTSEC-2026-0414, exponential
  event growth with wikilinks), which only the protobuf code generator uses at build time. Web
  UI: `body-parser` (denial of service from trailing bytes after a compressed body) and its
  neighbours, in the development server only. Two remain without a fix upstream: `deepmerge`
  (prototype poisoning of merged objects), which `svelte-i18n` uses on the web UI's own bundled
  locale files, and `minimatch` in `eslint`, a development tool. Nothing in the served bundle
  changes.

## [0.17.7] - 2026-11-13

Upgrade notes: what an existing setup can notice. Each is described in full below. Run
`mtrack brightness-changes` on your project first; it lists every cue in your shows that will
look different, with how to keep the old look.

- **A colour on a higher layer is no longer dimmed by dimmers on the layers below it.** This is
  most visible on fixtures with a dimmer channel: a show that sets the level on `background` and
  replaces the colour on a higher layer now plays that colour brighter. To keep the old look, put
  the level beside the colour (`dimmer:` on the same effect or layer), or blend the colour with
  `blend_mode: multiply`.
- **On fixtures without a dimmer channel, a level that replaces sets the level.** A dimmer,
  pulse, chase or strobe with the default blend (`replace`) over a dimmed layer used to multiply
  with it; it now sets the level, as it always did on fixtures with a dimmer channel. Add
  `blend_mode: multiply` to keep the old result.
- **On fixtures with a dimmer channel, a colour with no dimmer running is at full.** It used to
  keep whatever dimmer value was last sent, so a fade-out that ended while its colour ran on
  stayed dark; it now comes back up. End the colour with the fade, or run the fade to the
  colour's end.
- **A level with no colour beneath it shows white**, on every fixture: a strobe, dimmer, pulse
  or chase over no colour no longer reuses the last colour sent (fixtures with a dimmer channel)
  or shows nothing (dimmers and pulses on fixtures without one).

### Added

- **`mtrack brightness-changes [PROJECT]`** lists, song by song, each cue whose look the
  brightness fix below changes, what will look different, and how to keep the old look. Run it
  before upgrading a rig.

### Fixed

- **Brightness means the same on every fixture, and dimming never reaches a layer above it**:
  dimming on a layer applies to that layer and the layers beneath it, never to the layers above,
  whatever the blend mode and whatever the fixture. Fixtures with a dimmer channel and fixtures
  without one used to disagree: dimmers reached every layer above them on the former, and every
  layer but a foreground `replace` on the latter; a level that replaced set the level on the
  former and multiplied on the latter; a colour with no dimmer was full on one and held the last
  dimmer value on the other; and a strobe over a colour flashed that colour on one and white on
  the other. A fixture's hardware now decides only how a level is sent: a fixture with a dimmer
  channel gets the level on its dimmer and the colour at full, so a look built on one layer
  sends exactly the values the show wrote, and one without carries the level in its colour.
  Colour added on a higher layer (`add`, `screen`) sits over the dimmed light beneath without
  being dimmed by it; a `multiply` colour filters it. Pixel bars with a master dimmer get the
  brightest of their cells on the master and each cell's colour against it. Output from a MIDI
  DMX show alone is unchanged.

## [0.17.6] - 2026-11-13

### Fixed

- **A looping sequence opened with an empty cue plays every pass**: a sequence whose first cue
  has nothing under it (an `@1/1` anchor, say) played its first pass on `loop: N` and was silent
  from the second on, live and after a seek. Each later pass starts by stopping the pass before
  it, and that stop was taken for a `stop sequence` when the cue started none of the sequence's
  own effects. An anchor with an effect under it was not affected.

## [0.17.5] - 2026-11-04

### Fixed

- **A light show added in the song editor lands in the song's folder, and the song keeps
  loading (#639)**: the editor named a song's first show file without the song's folder, so the file
  was written beside the song folders, and named an added file with the folder, which
  `song.yaml` then looked for inside the folder again. Either way the song failed to load with
  "DSL lighting show file does not exist". Removing a show left its entry in `song.yaml` for the
  same reason. The file goes in the song's folder, `song.yaml` names it from there, and a
  removal takes the entry out. New files are saved before the config, so the reload the
  config save starts finds them; the song's other files after it, so a tempo saved with them
  is the one they are checked against; removed files are deleted last, once the config no
  longer names them. What is typed in the Raw DSL tab is saved as typed, and a file name with a
  path in it, or one the song already has, is refused. A song already broken this way loads
  again once its `song.yaml` names the file by its bare name (`file: show.light`) and the file
  is in the song's folder.

## [0.17.4] - 2026-10-26

### Fixed

- **A channel a new show drives to 0 no longer keeps the last song's value (#557)**: a universe
  skipped an effect write equal to its cache of the last one written, and a song change reset
  that cache to 0 while the channel still held the last song's byte -- so a new show's 0 never
  reached the wire, and an orange with no blue came out pink after a song that left blue up.
  The web UI, `get_fixture_state` and `evaluate_show` all said 0. A universe now compares an
  effect's value with the channel itself, which MIDI DMX writes too.

## [0.17.3] - 2026-10-26

Upgrade note: a lighting show whose group names contain a space, or with a stray character after
a cue time (`@2.5s`), now fails to parse instead of silently targeting no fixtures (#549). Run
`validate_lighting` over your shows before upgrading.

### Fixed

- **A black frame at every hand-over between effects (#551)**: each tick of the lighting loop
  rendered its frame before starting the cues that had come due, so an effect reaching the end
  of its `duration` was already gone while the one replacing it had not yet started. Fixtures
  another layer kept writing went black for a frame (about 23 ms) on every hand-over -- on the
  beat, in a sequence trading colours every bar. A song's first frame was lost the same way.
  The tick now starts due cues first, then renders, both at one reading of the song time. And
  a cued effect now renders on the song time it expires on: on engine time, which ran up to a
  frame ahead, it could render past its end on the last frame before its hand-over and go dark
  for that frame. An effect on a frozen layer, or one that has been through a freeze, keeps
  engine time so it still resumes where it stopped.
- **An effect after `offset N measures` in the same cue (#549)**: an effect on the line after
  `offset` or `reset_measures` ran into it as one long group name (`offset 1 measures
  all_wash`), so the directive never applied, every later cue moved, and the effect matched no
  fixtures -- a blank line or comment between them did not help. Group names can no longer
  span whitespace, so the directive and the effect both stand. The same slip let a stray
  character after a cue time join the next group name; it is now a parse error.
- **Next and previous on a looping song name, and go to, the right song (#545)**: they break the
  loop and the player moves on a moment later, but the reply named the song still fading out,
  so a client driving the player took Next as having done nothing (the MCP `next`/`previous`
  tools said so). They now return the song playback is moving to. And previous went forward:
  the loop-break cleanup always advanced the playlist, so previous on a looping song played the
  next song instead.
- **A looping song's MIDI keeps to the song's length**: each pass of a looping song's MIDI
  restarted the moment its last event played, so a MIDI file ending before the audio drifted
  ahead of the audio and lights a little more every pass. Passes now start every song length. A
  song with no audio still loops on its MIDI, having no other length.
- **MIDI keeps playing while an armed section waits to loop**: MIDI's first play stops at the
  first event past an armed section's end, often well before the clock gets there, and took
  that as the end of the song -- falling silent, or in a looping song restarting it. It now
  waits for the section to loop.
- **The short fade-in at a song's start and a loop's restart runs its full length**: a song
  starting over one still playing, and each pass of a looping song, fade their sources in over
  a few milliseconds; the sources shared one envelope, which advanced once per source, so the
  fade finished several times too fast. Each source now has its own.

## [0.17.2] - 2026-10-25

Upgrade note: a lighting show with an invalid `color:` or level value now fails to parse instead
of silently dropping it (#538). Run `validate_lighting` over your shows before upgrading.

### Fixed

- **Quieter lint on padding cues and beat-rounded endings (#541)**: `replace-overlap` no longer
  reports a later effect that restates the one it overlaps -- the same effect with the same
  parameters, not fading in -- since nothing changes on stage; padding and anchor cues were most of
  that warning's output on real shows. `past-end-of-song` now lets an effect run up to one engine
  frame (25ms) past the audio before reporting it, so a last effect sized in beats that ends a few
  milliseconds late is not flagged.
- **An invalid color is a parse error, not silently dropped (#538)**: a `color:` value that did
  not parse was discarded without a word -- a `static` set no colour and rendered as if it were not
  there, a `cycle` ran on its other colours -- and `validate_lighting` reported the show clean. It
  is now a parse error naming the value. The same goes for a level that is not a number or a
  percentage (`dimmer`/`intensity` and colour channels on `static`, `pulse` levels, `dimmer` start
  and end, `rainbow` saturation and brightness), which used to leave the effect at its default.
  Every effect parse error now also names its line.
- **An effect lasts to its own end, not a microsecond short (#536)**: an effect was retired once
  it was within a microsecond of its end, so one ending on the downbeat the next cue starts on left
  the rig dark for that microsecond, and `evaluate_show` reported dark there while the effect's own
  duration said it was still running. Effects now end exactly at their end.
- **Back-to-back steps meet exactly; no nanosecond dark windows (#534)**: an effect lasting to
  the next downbeat ended at its rounded start plus its rounded length, a nanosecond off the next
  cue, and looped sequences crept a nanosecond later every pass. `analyze_show` reported each gap
  as a dark window -- 37 in Battle Scarred, about 200 across the Isenmor set -- burying any real
  one. Beat durations are now positions, like measure durations, snapped to a millionth of a beat
  so the end lands exactly on the next cue; loop lengths are snapped the same way. `analyze_show`
  and the replace-overlap lint ignore anything shorter than a millisecond.
- **A random chase is random on every lap (#532)**: `pattern: random` shuffled the fixtures once
  per effect and repeated that order on every lap, so the same brick lit on the same beat every
  bar -- a fixed loop, not a sparkle. Each lap is now a fresh shuffle, seeded by the cue time and
  the lap so a given moment always renders the same way, and a lap never starts on the fixture the
  previous one ended on.
- **`hold_time` in measures is as long as `duration` in measures**: a `hold_time` counted
  "playback measures" on its own path, stepping through tempo changes at their unshifted bars and
  ignoring gradual transitions, so in an offset show or a ramp it disagreed with the same length
  written as `duration` and with the cue grid. It is now resolved exactly as `duration` is.
- **Durations inside a sequence follow the tempo the sequence plays at (#529)**: a sequence's cue
  times were rescaled to the tempo where it is expanded, but its effects' `beats` / `measures`
  durations stayed resolved at the tempo the sequence was parsed at. In Esaweg (110 BPM at the top,
  sequences played at 160) the verse's `8measures` chases lasted 17.4 s instead of 12 s and
  overlapped the next half, and half-beat flashes ran 40% long. Musical durations are now kept as
  written and resolved again when the sequence is expanded, at the expanded cue's time and offset;
  durations in seconds are left as they are.
- **A measure-long effect inside a tempo ramp lasts the whole bar (#526)**: `measures` durations
  were integrated as step changes, ignoring gradual transitions, so `duration: 1measure` on the
  downbeat of a ritardando bar ended at the pre-ramp tempo -- 0.6 s short in Jotunheim, a blackout
  before the final chord -- while the next bar's cue fired where the ramp put it. A measure
  duration is now the measure position at its start plus the count, converted back through the
  same walk cue positions use, so durations and cue times agree inside ramps.
- **`offset` shifts the tempo that `beats` / `measures` speeds run at (#525)**: an `offset N
  measures` moved cue times, but the engine read tempo-aware speeds and frequencies against the
  unshifted tempo map, so a beat-based chase changed tempo `N` measures early -- Esaweg's chase ran
  at 160 for a bar before the music did. Each effect now carries its cue's offset, and its rate is
  read against the tempo map shifted by it. A `beats` / `measures` rate is also taken from the tempo
  at the instant rather than the length of the next N beats, which blended in an upcoming tempo
  change for N beats before it.
- **A profile update no longer wipes the sections it does not mention (#523)**: a whole-profile
  update -- MCP and gRPC `update_profile`, and the web UI's profile saves -- deserialized the body
  on its own, so every section it left out came back empty. Adding a controller that way wrote
  `trigger: ~`, `status_events: ~` and `notifications: ~`, and the audio trigger silently
  stopped. A section the body omits now keeps its current value and one sent as `null` is
  removed; the web UI sends `null` when a section or the hostname is removed. A profile update
  that empties a populated section is logged as a warning.
- **A strobe no longer keeps strobing after it ends**: the engine only wrote the channels an
  effect drove that frame, and DMX holds whatever it was last sent, so when a hardware strobe
  expired, was cleared, or was cut off by the next song, the fixture's strobe channel stayed at
  its last rate. The next look strobed in hardware until something drove the strobe again — an
  Esaweg ending at 10 Hz strobed straight through the gap and into the following song. A strobe
  channel driven on one frame and not the next is now sent off.
- **`write_song_lighting` puts every new show under `lighting/` (#516)**: a song with an old,
  unreferenced `show.light` beside its `song.yaml` had the new show written over that stray at
  the song root, while every other new show went to `<song>/lighting/`. An unreferenced
  root-level file in a directory-layout song is no longer reused; referenced files, drafts under
  `lighting/`, and the flat-layout pre-created file still are.
- **12/8 click tracks report the tempo the show is written in (#515)**: `song_details` counted
  one beat per click, so a 12/8 song clicked on the dotted quarter reported 112 for a 169 tempo
  block, and a bar of eighth clicks showed up as its own 240 BPM segment. When the song or one of
  its shows declares a meter, each bar's clicks are now read against that bar's length, giving
  quarter-note BPM (`bpm_unit: "quarter"`; `"click"` when there is no meter to read against). A
  short, jittery stretch at a section change is folded into the neighbour whose tempo it is
  nearer rather than the longer one, so the change is reported on the bar it happens.
- **A fading `replace` static crossfades with the bed instead of dipping to black (#521)**: an
  `up_time` / `down_time` on a `replace` static scaled the static's own colour toward zero and
  then replaced the layers beneath with it, so a lift over a coloured bed went bed → black →
  colour → black → bed. A partial replace now moves from the value beneath toward its colour by
  the fade amount; over nothing it still fades from black, and `screen` / `multiply` / `add` /
  `overlay` statics fade their own contribution as before.
- **A chase lifts the bed instead of blacking it out when the blend says so (#518)**: on an
  RGB-only fixture the chase wrote its mask into a multiplier whatever the `blend_mode`, so a
  `screen`, `add` or `overlay` chase lit one fixture and sent every other one to zero — the
  documented pass-through never happened. The lifting modes now write the mask into the colour
  channels: the active fixture brightens toward white, the inactive ones keep the bed. `multiply`
  and `replace` still gate (the classic running light). `overlay` is treated as `screen`, since
  with a zero mask it would darken a dim bed, which no chase means.
- **A looping song's lights no longer thrash after the first pass (#517)**: the DMX loop restarted
  its timeline the moment the last cue fired and measured song time from a clock that kept
  counting across passes, so a show whose cues sit near the top restarted ~40 times a second
  from the loop point on. Passes now restart on the audio's own boundaries and count song time
  from their start.
- **`repeats: N` followed by a comment parses (#514)**: the number rule admitted implicit
  whitespace, which includes comments, so the comment became part of the count.
- **Writing a file another user owns no longer fails on the mode (#513)**: the in-place rewrite
  re-applied the destination's own mode, which `fchmod` refuses to a non-owner. The mode is left
  alone when it already matches, and a refused change is logged rather than failing the write.
- **Named playlists resolve without `playlists_dir` (#512)**: `read_playlist` and
  `write_playlist` with a `name` now default to `playlists/` beside the config, as the loader
  already did, instead of refusing.

## [0.17.1] - 2026-10-23

### Fixed

- **MCP answers on the network when bound beyond localhost**: with `bind_address: 0.0.0.0` every
  request from another machine came back `403 Forbidden: Host header is not allowed`, because the
  HTTP layer's DNS-rebinding allowlist stayed at its localhost-only default. A non-loopback bind
  now accepts any `Host` (the `bearer_token` is the access control there), a loopback bind keeps
  the localhost-only list, and a new `allowed_hosts` key on the `mcp` controller sets the list
  explicitly either way.

### Security

- **Dependency advisories cleared**: every open Dependabot alert, `cargo audit` finding and `npm
  audit` finding is resolved. Rust: `rustls` 0.23.46 (four advisories, among them a TLS 1.3
  handshake-level confusion and a post-quantum downgrade), `quinn-proto` 0.11.19 (three remote
  panics), `rtrb` 0.3.5 (use-after-free when an element's `Drop` panics), `webpki-root-certs`
  1.0.11 (distrusted emSign intermediates), `tokio` 1.54 and `chacha20` 0.10.2 (yanked). The `zip`
  crate moves to 9.0, whose three advisories concern `extract()`, which mtrack never calls — GDTF
  and MVR entries are read by name into memory — but the major bump keeps the audit clean and the
  reader API now reports an entry name it cannot decode as a per-entry error. Web UI: `vite` 8.2.4
  (five advisories in the dev server and `launch-editor`), `proxy-addr` 2.0.8 (IP spoofing),
  `source-map-js` 1.2.2 and `brace-expansion` 5.0.12 (denial of service). All of the web UI's are
  development-time dependencies; nothing in the served bundle changes.

## [0.17.0] - 2026-10-03

### Added

- **Lighting has its own area in the web UI (#476–#486)**: a **Lighting** item in the navigation
  gathers what was spread across Config, the dashboard, the CLI and MCP. Its **Overview** answers
  *will my show reach the lights?* with five checks in the order a show needs them — fixture types,
  venue, groups, shows, output — each ready, needing attention, blocked, or unknown, and a list of
  everything that needs attention with a link to where it is fixed. **Fixture types** and
  **Venues** edit the project's files; **Groups** edits a hardware profile's groups and current
  venue, for the profile the player is running or one you pick. Config keeps the DMX hardware and
  shows a summary with a link, so nothing has two editors.

  **Fit shows** makes an imported venue work with the shows you have. It lists every group the
  shows use and how many fixtures each finds, suggests which fixtures to tag and why ("the 11 MAC
  Viper AirFX on the upstage truss can move and colour, which `movers` needs"), lets you place the
  focus points the shows aim at, and adds the universes the venue uses to the profile — each
  applied by you, never by an import. The same suggestion is available over MCP as
  `suggest_group_tags`.

  On **Venues**, select fixtures on the plan (click, shift-click, marquee) and **arrange** them —
  align on a line, space evenly, mirror across the stage centre, nudge with the arrow keys — or
  **aim** them: face a direction with a tilt, or aim at a focus point, and the rotation is written
  for you; movers get their two standard mountings. Any venue in the list can be edited this way,
  not only the current one. **Import an MVR** is a four-step wizard: the file, the stage origin
  clicked on a plan of the file (with the deck's front centre suggested), a review of what the
  import will do — including, on a re-import, which hand edits it would overwrite, each with a
  **keep my edits** choice — and the import, which hands you to Fit shows. **Export an MVR**
  downloads to the browser, says when pre-viz tools will show fixed fixtures aimed at the origin,
  and offers to add an aim point per fixture.

  Stage 3D gains a **Preview**: pick a song, scrub its timeline, and see the show at that moment
  evaluated offline — nothing goes to the lights — with the effects active then, the fixtures the
  show never touches, and a note when colour-wheel fixtures are shown white. What is open on the
  Fixture types and Venues pages is part of the address (`#/lighting/fixtures/<name>`,
  `#/lighting/venues/<name>?edit`), so a link, Back and a reload land where you were.

  Every web edit of a venue patches the file instead of rewriting it, so comments and an import's
  `# TODO` lines survive; two browser tabs editing the same venue or profile no longer overwrite
  each other; and a locked player refuses every write while still answering Preview.

- **Fixture types from GDTF (#422, #423, #425, #426, #441, #448, #462, #467, #470, #474, #488,
  #489, #490, #500)**: a manufacturer's GDTF archive is a fixture type. Every `.gdtf` in
  `lighting/library/` is one, named from the archive, with all of its modes; a venue fixture says
  which mode it runs in, `fixture "Brick1" Astera-PixelBrick mode "8: RGBS" @ 1:1`, and one with
  no mode is a load error that lists the archive's modes. Import from wherever you work —
  `mtrack import-gdtf <file>` (`--list-modes` reads without importing), `import_gdtf` over MCP,
  or an upload on the web UI's Fixture types page — validates the archive and copies it into the
  library, and writes nothing else. A `.gdtf` copied there by hand is a fixture like any other
  file. A mode's listed footprint counts every copy of a repeated section, so it is the one to
  patch by: the Astera PB15's four-pixel effect mode lists 21.

  What you change about a fixture is kept apart from what its file says. A different name, a
  mover's movement limits or a strobe curve, set on the fixture's page, write a `.fixture` record
  whose body is `from gdtf("lighting/library/x.gdtf")` and the overrides; a fixture nobody changed
  has none, and the record is never shown or edited as a file. A referential type that declares
  its own `channel_map` is a parse error, since its channels come from the archive. Renaming a
  type rewrites every venue line that uses it and reports the count per venue; if any venue file
  cannot be patched, nothing is written.

  A GDTF fixture's page shows the archive: a 3D view from its rig, beam, output, power and
  description, every mode with what a show can do in it ("Set any colour", "Strobe, 0.4 to 25
  flashes a second") and its channels, and which venue fixtures run in each. **Test this fixture**
  on the same page asks whether the light works at all through mtrack before any show is written:
  pick a mode, a universe from the active profile and a start address, switch **Send to lights**
  on, and a healthy fixture goes to full white; then swatches, brightness, strobe in Hz, pan and
  tilt in degrees, and every raw channel behind a disclosure, with a line saying exactly what is
  being sent to which addresses. It drives the fixture through the effect engine a show would use,
  laid over the frame as it leaves for olad so the show's buffer is never touched; it is refused
  while locked or playing, released when either happens, expires five seconds after the last
  update, and a banner on every page says while it is live. **Nothing happened?** lists what mtrack
  can check first — olad unreachable, no output patched to the universe — then what to check on
  the unit.

  A strobe rate in Hz becomes a DMX value on the curve the fixture's file declares: its step
  table where it has one (Robe's files carry ten to twelve steps), linear in Hz where it has only
  endpoints. A fixture that runs on flash period instead — the Astera PixelBrick, measured on the
  unit — says so with `strobe_curve: period` in its record; a hand-written type keeps `period`.
  The fixture page shows the curve in effect and the declared table, and suggests checking with a
  2 Hz strobe.

  Real fixtures are more than a channel list, and the import follows what their files say. Sections
  that repeat exactly — a pixel bar's cells, a batten's segments — are ganged: the fixture shows one
  colour across them, and they are recorded as cells for per-cell control. Sections that differ keep
  their own channels under section-suffixed names (`dimmer:background`), with the fixture's own
  `dimmer` and `strobe` the master's, on the head, yoke or base, so a show's `dimmer: 80%` on a Robe
  Spiider lights the beam and not its background ring. Colour follows how the fixture mixes it:
  RGB(W) fixtures take a show's colours directly; a mover with CMY flags (a MAC Viper, Encore or
  Ultra, a Robe Esprite or LedPOINTE) imports them as `cyan`, `magenta` and `yellow` and takes the
  same colours as their complement, so `color: "red"` opens cyan and closes magenta and yellow. A
  colour wheel is not driven by `color:`, a colour cycle or a rainbow; a `static` naming the wheel's
  channel chooses a slot, and lint reports a colour cue on a group with nothing to mix. A
  geometry's `Position` matrix is read with its rows as the node's axes, as Blender DMX reads it,
  so a manufacturer's yawed yoke or lens points the way the file means. GDTF's `NoFeature`
  placeholder is skipped.

  Distilled modes are cached per project under `lighting/.cache/`, keyed on the archive, the mode,
  the distiller and any overrides; a cold cache fills loudly at load rather than mid-show. Commit
  the archive and gitignore the cache, and note that `lighting/.cache` must be writable under
  `ProtectSystem=strict`, or referential fixtures cannot expand. Pixel and matrix modes the
  distiller cannot represent are refused with a reason, a name that collides with the library says
  what collided and leaves the project untouched, and both untrusted-input layers — the zip archive
  and the description XML — carry hard size and nesting caps and have cargo-fuzz targets.

- **Rich `.fixture` files (#439, #448, #457, #474)**: a hand-written fixture type can say what a
  GDTF would: `channel "pan" @ 1 fine 2 range -270deg..270deg`, and `function` lines dividing a
  channel into DMX sub-ranges with their physical spans (`function "strobe" 16..255 0.5hz..20hz`).
  This is what a `move` resolves degrees through, with 16-bit precision where the fixture has it.
  A pixel fixture declares its cells with `cell "n" at (x, y, z) { channel ... }` blocks, and a CMY
  mover names `cyan`, `magenta` and `yellow`. `.fixture` files load beside `.light` as peers and
  nothing renames or migrates; the rich form lives in `.fixture` files only, and the loader and the
  MCP fixture-type tools refuse it in a `.light` file and say where it belongs. `#` is reserved in
  channel names. A `cheap_mover.fixture` example shows the syntax.

  The web UI's fixture-type panel covers both hand-written extensions: cards carry an extension
  badge and file name, and a rich `.fixture` type opens as a text editor. A `.light` card has
  "Edit as text" and a save-as choice, which is the path from `.light` to `.fixture`; new types
  choose `.light` (form) or `.fixture` (text, prefilled template). Saving one extension retires a
  stale twin of the other, so a name never resolves to two files, a save must declare the type the
  URL names, and a name declared in two files is reported rather than last-wins. A GDTF fixture
  has no file to edit here; what it shows is the archive.

- **A venue that does not load is obvious, and a patch that overlaps is reported (#488, #489)**:
  a venue still registers whole or not at all, and now the player says so. `/api/status` carries
  `hardware.lighting_venue`, the navigation shows a standing banner, readiness and Fit shows name
  the fixture and the reason instead of an empty rig, and a save that leaves the current venue
  failing says so. A failed reload clears the registered fixtures rather than keeping the previous
  venue's until the next restart, so a running player and a freshly booted one behave the same;
  and the engine registers the current venue at boot, not at the first song.

  Two fixtures whose address ranges partly intersect, or a span past 512, are reported at load and
  in readiness; fixtures at an identical span are a gang and are not. The venue inspector refuses a
  mode or address that would run over a neighbour before the save, naming the neighbour. In the
  venue editor nothing is dropped silently any more: a row with no name, no type, a duplicate name
  or an address below 1 blocks the save and is marked, and **Add Fixture** continues the patch
  from the previous row's address plus its footprint, rolling to the next universe past 512.

- **Venues that know where things are (#433, #434, #453)**: a venue can say where its fixtures
  hang — `position (x, y, z)` and `rotation (rx, ry, rz)` per fixture, in meters and degrees from a
  downstage-center origin — and name the stage points a show may aim at with
  `focus "drummer" (0, 2.8, 1.4)`. Files using this syntax take the `.venue` extension and load
  beside `.light` venues as peers; the web UI, MCP venue tools and the loader see both, and
  `list_venues` reports placed-fixture counts, focus points and MVR provenance.

  The mounting and pose convention is GDTF's, so an MVR's rotations come through unchanged: an
  unrotated fixture points straight down, positive pan is counter-clockwise seen from above,
  positive tilt swings the beam toward +Y (upstage), and a `.fixture`'s pan and tilt ranges are in
  the same degrees. A mover hung facing downstage is `rotation (0, 0, 180)`; one standing on the
  deck is `rotation (180, 0, 0)`. The documentation's "Mounting and pose convention" section has
  the diagram and a worked example of aiming a fixed fixture at a point.

- **MVR import (#433, #434, #441, #467)**: `mtrack import-mvr <file>` seeds a `.venue` from the MVR
  a venue or console sends, importing every embedded GDTF as a referential `.fixture` on the way;
  `--origin x,y,z` (millimeters) picks the point that becomes downstage-center, and the bare form
  reports the whole plan without writing. `inspect_mvr` and `import_mvr` do the same over MCP. The
  seeded file records `imported from mvr(...)` as provenance, not a reference — the player never
  opens the MVR — and re-running the import merges a revised MVR into it: rig facts from the new
  file, tags and focus names kept, fixtures the venue removed dropped and reported, hand additions
  kept. A hand-written venue is never overwritten.

  Positions and rotations come through exactly, gimbal-locked mountings included. Consoles name
  every fixture by its type and tell them apart by fixture ID, so a repeated name takes its ID
  ("Robe Spiider 12"), and a reference written without the manufacturer prefix ("Cluster S2" for
  `Roxx@Cluster S2.gdtf`) resolves. A patched fixture whose GDTF or mode cannot be resolved becomes
  a `# TODO` line carrying what the MVR knew rather than vanishing, and import warnings collapse to
  one line per kind. Against ten console and pre-viz exports from gdtf.eu (grandMA3, Capture,
  festival and arena rigs, 146 to 176 fixtures each) every file imports, with one TODO across all
  ten: a fixture whose file has no GDTF mode.

- **MVR export (#445, #461, #471)**: `mtrack export-mvr <venue>` and the `export_mvr` MCP tool write
  a venue as an `.mvr` a console or pre-viz tool can open: every fixture with its address, position
  and rotation (the import's origin restored), focus points, stable UUIDs, one layer
  (`--layers-from-tags` makes one per fixture's first tag), fixture IDs from the number a name ends
  in, and each fixture type's GDTF embedded from the library. A fixture with no pan or tilt is linked
  to the focus point its beam passes within a degree of, because pre-viz tools such as Blender DMX
  aim a fixed fixture at its linked focus point and, without one, at the origin.

  A native type (`.light` or a hand-written `.fixture`) has no GDTF, so one is generated from its
  channels, functions, 16-bit channels and cells, with the spec's own attribute definitions so a
  console patches it and groups its encoders sensibly, and so mtrack's importer reads it back as the
  same type. It is valid GDTF — a strict checker reads every generated file by the spec's rules in
  the tests — and says in a `Revisions` entry that it has no physical model: mtrack is not a
  fixture-modelling tool, and there is no `export-gdtf` command. Exports land in `lighting/export/`
  under a bare `.mvr` name (`-o` names it; the default is the venue name, file-name-safe), and the
  directory must resolve inside the project. A venue seeded from an MVR round-trips: importing the
  export merges it with nothing changed, across all ten corpus files.

- **The `move` effect (#438, #451, #453, #454, #455)**: shows can move fixtures.
  `spots: move focus: "drummer", duration: 2s, easing: smooth` aims a group at a venue focus point
  through each fixture's position and mounting; `pan: 45deg, tilt: -20deg` aims explicitly; `from:`
  names a starting point, else the move starts from wherever each fixture is. Travel is interpolated
  in degrees and resolved through the fixture's pan and tilt ranges with 16-bit precision (±270° pan
  and ±135° tilt, centered on rest, where a type declares none). Of the two poses that reach a
  target, the one inside the tilt range whose pan is nearest where the head is wins, as a desk
  would. A mover holds its pose until the next move or a `clear`, and a type that declares
  `movement { max_pan_speed, max_tilt_speed }` is never driven faster.

  A GDTF-backed mover is aimed through its own joint chain — a yoke the manufacturer yaws in the
  file, as the Ayrton MagicDot SX does, still aims true — and from its lens, which moves with the
  pose, not from the mounting point; a geometry that does not reduce to pan and tilt is refused with
  a reason and the plain convention stands in. Seeking into a song replays the moves before the
  seek point, so a head is where it would have been. Snapshots carry each head's pan and tilt bytes,
  so `get_fixture_state` and `evaluate_show` say where it points. Lint reports `unbound-focus-point`,
  `move-without-positions`, `move-imprecise`, and a `move` on a group that cannot move. The timeline
  editor's effect form offers `move` with the venue's focus points, and
  `examples/lighting/shows/movers_demo.light` aims the example venue's movers. The pointing was
  checked against Blender DMX, the GDTF group's reference renderer, with real manufacturer files:
  the MAC Viper AirFX and MagicDot SX hit their targets to 0.1 mm.

- **Per-cell control (#448, #449, #450)**: a pixel fixture's cells can be driven separately. A GDTF
  pixel mode's cells come from its template geometry and the `GeometryReference`s that instance it,
  nested references included — a Robe Spiider's pixel mode has 19 — and a hand-written type
  declares them in its `.fixture`. In a show, `per: cell` on an effect expands a group's fixtures to
  their cells when the effect starts, so a chase runs along the cells in stage order and a group of
  mixed fixtures still works; a `move` never expands. `spread: 360deg` offsets each target's phase
  for `rainbow` and `cycle`, painting one rainbow along a bar. A show that never asks for cells gets
  the ganged, one-colour fixture. Lint reports `per: cell` or `spread` doing nothing. The websocket
  `state` message carries a `cells` map for fixtures with a per-cell effect running, and MCP
  `get_fixture_state` and `evaluate_show` report the same.

- **The stage plot (#435, #440, #453)**: when the current venue places its fixtures, the
  dashboard's stage view is a top-down plot to scale — meter grid, audience at the bottom, focus
  points as pins, each fixture's beam in the colour it is showing from the fixture to its footprint
  on the deck — and an editor: dragging a fixture or a pin writes the coordinates to the venue file,
  a **+ Focus point** button and a list beneath the plot add, rename and delete pins, and unplaced
  fixtures wait in a tray to be dragged onto the stage. The running engine reloads the venue after
  every save (MCP `write_venue`/`patch_venue` too) and pushes the new geometry to every open view. A
  pixel fixture draws as a segmented bar or a wedge disc, one segment per cell. The timeline
  editor's preview draws the same plot, read-only; venues without positions keep the tag layout.

  Chase directions mean what they say when every fixture in the group is placed: `left_to_right`
  runs stage-right to stage-left as the audience sees it, `top_to_bottom` upstage to downstage,
  `clockwise` around the group's center. Unplaced or partially placed groups keep list order. Lint
  gains `capability-gap` (a cue none of the group's fixtures has the channels for) and
  `unconfigured-universe` (venue fixtures the active profile has no output for).

- **Stage 3D (#443, #444, #446, #450, #468, #491, #495, #496, #497)**: the stage card on Lighting's
  **Venues** page, and the one on the dashboard, has a **Plot | 3D** switch that shows the venue as
  a room in place of the plot: the deck with the audience edge, focus-point markers, an orbit
  camera that opens from front of house, fixture names on a rig of up to 40 fixtures, and unplaced
  fixtures on a tray downstage. Fixtures are drawn from their GDTF — the archive's meshes when it
  ships them, its primitives with their sizes otherwise, a generic box with a 20° beam for a
  hand-written type — and pan and tilt turn the nodes the GDTF names. Beams are translucent cones
  in the colour and level the engine sends each fixture, styled by beam type; a fixture with no
  colour to mix, a wheel-only spot among them, draws white, and a fixture the player has reported
  nothing for is dark, so an idle rig looks as dark as the real one. A pixel fixture lights each
  lens in its cell's colour.

  The beams light the deck as well: each puts its whole cone on the floor, soft at the edge and
  weaker with distance, so a fixture standing on the floor and aimed up at the band still colours
  the floor in front of it. A venue fixture can state its own `beam_angle` (**Beam angle** in the
  Venues inspector) for a unit whose diffuser or filter makes it wider than its type says; it
  changes the drawing only, never the DMX. A **maximize** button on the card, on the dashboard and
  on Venues, fills the browser window with it — plot or 3D, with the inspector on Venues — until
  it is pressed again or Escape; a playback bar stands in for the transport it covers.

  A venue seeded from an MVR shows its scenery too: trusses, supports, screens, projectors and
  scene objects, where the MVR carries them as glTF; other formats (`.3ds` is common in console
  exports) are reported and skipped. Models and rig data live in a rebuildable asset store under
  `lighting/.cache/assets/`, served with an extension allowlist, size caps and containment to the
  asset root, and three.js loads the first time 3D is pressed. It is a sketch, not a render: no
  haze, no shadows, no photometrics.

- **OSC pause and structured timeline feedback (#432)**: `/mtrack/pause` records the current
  elapsed position and stops playback, and the next Play resumes from it; Stop clears the preserved
  position. `Player::elapsed()` keeps reporting the preserved position while paused.
  `/mtrack/timeline`
  broadcasts elapsed seconds, total duration and one name, start, end tuple per song section
  (`/mtrack/timeline 18.25 240.0 "Intro" 0.0 12.5 "Verse" 12.5 42.0`). Both addresses are
  configurable under the OSC controller's `events` (`pause`, `timeline`).

  Also fixed: restarting the OSC controller left its UDP and broadcast tasks alive, so the old task
  kept the socket and logged `Error sending packet on channel. err="channel closed"`. Both tasks
  are now aborted with the controller.

- **A warning when olad has no output port patched to a configured universe (#456)**: olad silently
  drops DMX streamed to a universe with no output port patched. At DMX engine start, and on config
  reload, mtrack asks olad's web server about each universe under `dmx.universes` and logs one
  warning per unpatched one, naming the `ola_patch` command to fix it. A universe olad has never
  seen counts as unpatched. The probe runs on a detached thread with a 2 second deadline and never
  touches the output path; an unreachable web server ends it quietly at debug level. The web
  server's port is `dmx.ola_http_port` (default 9090).

- **Raspberry Pi image**: a flashable Raspberry Pi OS Lite image with mtrack installed and running
  on boot, built as a pi-gen stage and attached to each release. It carries `avahi` so the player
  answers at `http://mtrack.local:8080` on a machine with no monitor, and `olad` for DMX output.

  The image ships no default username or password: pi-gen leaves the account locked and runs the
  setup wizard on first boot, so the headless path is Raspberry Pi Imager's customisation dialog,
  which writes the username, wifi and ssh keys to the boot partition before the card is booted.

  Not covered yet: 32-bit Raspberry Pi OS, a library on a USB drive rather than the card, a wifi
  hotspot fallback, and `apt upgrade` on a running Pi, which waits on the apt archive.

- **Debian packages**: `sudo apt install ./mtrack_<version>_arm64.deb` on Debian, Ubuntu or
  Raspberry Pi OS installs the binary, creates the `mtrack` service account, creates and chowns the
  project directory, generates the systemd unit and enables the service — the whole of the
  deployment guide's manual setup, done for you. Because `/etc/default/mtrack` is in place before
  the unit is rendered, the unit gets `ProtectSystem=strict` and a matching
  `ReadWritePaths` by default, rather than the weaker pathless fallback that forgetting the
  argument leaves you with.

  An upgrade re-renders the unit against the new binary, which is the "regenerate your unit" step
  the deployment guide otherwise has to ask for. A unit you have edited yourself is kept, and the
  upgrade prints what it would have written instead.

  Purging keeps `/var/lib/mtrack` and the account that owns it — a purge should not take a band's
  set with it. Packages are attached to each release; an apt archive for `apt upgrade` is wired up
  behind the `APT_R2_BUCKET` repository variable and dormant until it is set.

- **Built Raspberry Pi images are checked before they are published**: a new inspection step mounts
  the image's root filesystem and asserts what the pi-gen stage should have left there — the arm64
  binary, the generated unit and its strict sandbox, the service account and its `audio` membership,
  the project directory's ownership, avahi, the hostname, and olad's SysV link.

  It exists for one case in particular: the package's `postinst` deliberately does not enable the
  service in a chroot, so the stage enables it instead, and if that step is ever lost the image
  still builds, still contains mtrack, and boots to nothing listening. Nothing else in the pipeline
  would catch that.

  A second step boots the image (#492): its root filesystem starts under its own systemd in a
  container and the check asserts that the system settles, that `mtrack.service` is enabled,
  running as `mtrack`, started once and stayed up with no errors logged, that the API answers on
  8080 with the package's version and comes up locked, that the player can save a fixture type
  and a venue into `/var/lib/mtrack` and read them back, and that avahi, the hostname, olad and
  ssh are as the image intends. It runs on a copy, so the image uploaded is the one that was
  built; `make test-pi-image-boot IMAGE=…` runs it by hand. The image's kernel, firmware, wifi,
  audio and DMX still need a card in a Pi. `gh workflow run pi-image.yaml -f from_source=true
  -f ref=<ref>` builds an image of any ref and attaches it to the run, never to a release.

- **Open Fixture Library definitions, by hand (#463)**: the fixture documentation gains a "From an
  Open Fixture Library definition" section with the capability-to-channel mapping and a worked
  example. There is no OFL importer: its JSON sits at the level of the `.fixture` DSL, so an importer
  would be a second format to maintain for output no richer than a hand-written file.

- **The hardware harness reads DMX back (#440)**: a `dmx-output` area reads what olad is outputting
  through its web server and asserts on the bytes: a hardware strobe lands in its strobe function's
  range, a slow pan sweep is continuous across both bytes of a 16-bit channel, a declared slew limit
  bounds a sweep on the wire, and a focus point resolves to the pan and tilt the pointing math
  predicts through the venue's placement. It runs wherever olad's web server answers and skips,
  loudly, where it does not. olad silently drops streamed frames for a universe with no output port
  patched, and a fresh olad has none, so the harness patches the Dummy Device's output port for the
  run and says so; a real rig needs its output port patched to the universe (`ola_patch`).

- **A headless Blender DMX check (#462)**: `tools/blender-dmx-check.py` loads a manufacturer's GDTF
  in Blender DMX, the GDTF group's own reference renderer, mounts the fixture where the venue has
  it, writes the DMX bytes mtrack would send, and reads the beam's world ray back from Blender's
  scene graph, reporting how far the beam passes from the target. It refuses a wrong mode name and
  a beam pointing away from the target. It needs Blender 4.2 or later with the BlenderDMX extension
  installed for the user; the script's docstring says how. Against it, the Martin MAC Viper AirFX
  hits its target to 0.1 mm at 5.9 m, which checks the pointing convention end to end with a real
  file.

### Changed

- **Inline fixtures in a profile are retired (#502)**: `dmx.lighting.fixtures`, a map of name to
  `"Type @ universe:address"` in a profile, was parsed and never read by anything that patches a
  fixture, so those fixtures never lit. Fixtures are patched in venue files. A profile that still
  has the field is refused at load with the way out: `mtrack migrate --apply` reads it from the
  top-level `dmx`, every inline profile and every profile file, merges them into
  `lighting/venues/inline_migrated.light`, and rewrites each profile file without the field after
  a `.yaml.bak` backup. An empty `fixtures: {}` loads. `verify-light-show` validates a show
  against groups only.

- **The engine reads the default lighting directories (#494)**: fixture types and venues load
  from `lighting/fixture_types` and `lighting/venues` whether or not the profile names them in
  `dmx.lighting.directories`, which is where the web UI writes them. Before, the engine loaded
  those directories only when the profile set them, so a venue made in the Lighting area on a
  fresh install was "not found" until the directories were named by hand. A configured directory
  behaves as before; a default one that does not exist is empty. A project that kept unrelated
  files under those paths without naming them will now load them.

- **The documentation describes the program that ships (#501, #503, #504)**: the book was read
  front to back as a first-time user and checked claim by claim against the source. Quick Start
  now ends with sound, Player Configuration is written around hardware profiles with a table of
  every key, the Lighting area has its own chapter with a First Light walkthrough, and the
  reference pages say what the code does — `key:` in MIDI event examples (a song using `note:`
  was silently skipped), the real gRPC subcommands and all 27 RPCs, `profiles_dir` replacing
  inline profiles rather than preceding them, a 10 ms loop crossfade, the effect defaults, the
  measure-offset arithmetic, the DSL's layer commands and lint codes, and one audio-format list.
  The shipped examples use the documented layout and pass `mtrack verify` on every profile.

- **A song with no audio is as long as its lighting (#455, #459)**: a lighting-only song used to
  report zero length -- no progress bar in the TUI or web UI, no total in MCP song info, and every
  seek refused as "beyond song duration" -- and it ended the moment its last cue fired, cutting that
  cue's fade or hold, so demo shows needed a late terminator cue. Its length is now when the last
  lighting effect really ends, with every `.light` file of the song merged as the DMX engine merges
  them; a `clear`, `clear(layer:)` or `stop sequence` cuts an effect short, as it does in playback.
  The song ends there, and seeks up to it work. A song with audio ends with its audio, as before.
  Not covered: a MIDI-only song still reports zero length, and a `.light` edited while a
  lighting-only song plays is picked up by the engine at once but by the reported total on the
  song's next load.

- **MCP server moves to rmcp 3.4 (#465)**: clears three advisories in rmcp 1.7 -- a session-table
  leak in the Streamable HTTP server, OAuth protected-resource metadata validation, and custom
  headers leaking on cross-origin redirects. Older protocol versions, including the `2024-11-05`
  mtrack
  advertises, are still served. Web UI dependencies `devalue`, `postcss-selector-parser` and `qs`
  are updated and `npm audit` is clean.

- **Venue universes the active profile cannot drive are now reported (#424)**: a venue can patch
  fixtures onto universes the profile configures no output for, and the engine used to drop their
  DMX silently — three quarters of a four-universe house rig staying dark at a gig with nothing to
  explain it. Venue registration now reports each unconfigured universe once, naming the fixtures
  patched there, and the effects loop's routing warns once per universe — not once per 44Hz tick —
  if commands are dropped anyway.

  The rule this makes visible: shows never mention universes, and every universe a venue references
  needs an output under `dmx.universes`. A multi-universe example venue and the documentation cover
  it.

- **protoc is installed directly rather than through a third-party action**: `arduino/setup-protoc`
  supplied a protoc newer than ubuntu-22.04's, which ships 3.12 and refuses the proto3 `optional`
  fields in the player protos. The action is unmaintained -- its last release was January 2026's
  predecessor, its default branch has been untouched since September 2024, and every ref still
  declares the deprecated Node 20 runtime, so it was the only remaining source of that deprecation
  warning and will not be fixed.

  `scripts/install-protoc.sh` fetches the upstream release zip instead, extracting both `protoc`
  and the bundled well-known types -- the player protos import `google/protobuf/duration.proto`,
  which comes from there. The version is now pinned rather than floating on `29.x`, so the protoc
  that compiles a release is a fact rather than whatever was newest that day.

- **CI actions are up to date, and off the deprecated Node 20 runtime**: GitHub is removing the
  Node 20 runtime that several pinned actions declared, and runners had already begun forcing them
  onto Node 24 and warning about it. Every action with a newer release moves to it:
  `checkout` v6→v7, `setup-node` v4→v7, `cache` v5→v6, `upload-artifact` v4→v7,
  `download-artifact` v4→v8, `setup-buildx-action` v3→v4, `build-push-action` v6→v7 and
  `codecov-action` v5→v7.

  `setup-buildx-action` and `build-push-action` were also still on Node 20. They are used only by
  the systemd integration test, which runs on pushes to `main` rather than on pull requests, so
  their warnings never appeared in a pull request's logs.

  Every input this repository passes was checked against the new version of each action and is
  unchanged. `Swatinem/rust-cache`, `taiki-e/install-action` and `ffurrer2/extract-release-notes`
  were already on their newest major. `arduino/setup-protoc@v3` still declares Node 20 and has no
  newer release, so one warning remains until it does.

- **`systemctl enable mtrack` no longer reports a failure it did not have**: the generated unit
  carried `Alias=mtrack.service` while being installed as `mtrack.service`, so systemd tried to
  create the alias symlink over the unit file itself. Enabling the service printed
  `Failed to enable unit, file /etc/systemd/system/mtrack.service already exists` and exited 1 --
  after creating the `WantedBy` symlink, so it had in fact worked. That is the exact sequence the
  deployment guide tells operators to run.

  The nonzero exit is what bites: it aborts any `set -e` caller automating the install. An alias
  to a unit's own name conveys nothing, so it is gone rather than worked around. Regenerate your
  unit to pick this up, or let the Debian package do it on the next upgrade.

### Fixed

- **Calibration capture sizes are bounded (#465, #466)**: `POST /api/calibrate/start` sized its
  capture buffers from a duration and a sample rate taken straight from the request, for every input
  channel, and reserved them before the device could refuse a rate it cannot run at. A request with
  `"sample_rate": 4294967295` asked for hundreds of GB per channel, and a failed allocation aborts
  the process, so one request could stop a show. Requested rates outside 8k to 768k are now
  rejected, by the CLI `calibrate` path as well; the duration is compared explicitly, which also
  fixes a NaN that would have panicked; and each channel's up-front reservation is capped at 4Mi
  samples (about 87 seconds at 48kHz) and grows with the audio that actually arrives. A 64-channel
  192kHz hit capture no longer reserves about 2.9GB on valid input.

- **The hardware harness's `--no-build` runs the newest harness binary (#464)**:
  `scripts/hardware-test.sh --no-build` preferred a release `mtrack-harness` whenever one existed,
  so a stale one judged a fresh player by old expectations and reported correct bytes as failures.
  The newest of debug and release now wins, as it already did for the player, and the header prints
  the harness's path and age.

- **The hardware harness builds the web UI, or says it could not (#472)**: the player serves its web UI
  from `src/webui/svelte/dist`, which cargo does not build, and `scripts/hardware-test.sh` only
  ran cargo. On the test rig the UI was two months old at a bless, so Stage 3D answered "Not
  Found" and the report said nothing. The script now builds it with `make build-ui` wherever npm
  exists, and wherever the build stamp does not match the sources it prints a warning above and
  below the report: the run vetted the player, not its web UI.

## [0.16.0] - 2026-08-19

### Added

- **MCP surface consistency (#335)**: several small inconsistencies that were most of the friction
  in scripting against the server.

  `get_cues` takes an optional `song`, so another song's cues can be read without making it
  current — a read should not have the side effect of changing what is queued.

  `play_song_from` and `play_from` no longer report success for a no-op. The player refuses to
  start a song while one is already playing; these echoed the requested `start_time` back anyway,
  which reads as a successful seek. They now return `started: false` with the reason and a pointer
  to `seek`, and omit the misleading time entirely.

  `delete_song_lighting`, `delete_venue` and `delete_fixture_type` exist. Deleting a song's
  lighting file also removes its `lighting:` entry — the inverse of registering it on write —
  since deleting the file alone leaves a dangling reference that fails the song's next load.

  The DSL reference's `pulse` entry was incomplete rather than wrong: it listed only `intensity`,
  omitting `base_level` and `pulse_amplitude`, which the parser accepts and the effects
  documentation already described. It now also carries the sweep semantics — amplitude is added
  *on top of* the base level, so `intensity: 16%` at the default base sweeps 50%–66%, not ±16%.

- **Lighting arming is guarded and observable (#332)**: a seek or song change starts a new
  playback while the outgoing one's song-time tracker is still winding down, carrying the
  *previous* start offset. One stale write from it is enough to silence a show for its whole
  duration — the cue pointer only moves forward, so a write past the last cue exhausts the
  timeline permanently, and active effects expire against score time that jumped. Song-time
  writers now carry a playback generation and a write from a superseded playback is dropped.

  `status` reports `lighting.armed`, `cues_total`, `cues_remaining` and `next_cue_seconds` when a
  show is loaded, so "will this fire?" is one call instead of polling for effects and inferring
  from their absence. A show that is armed with no cues ahead of its pointer also logs a warning,
  since that state produces silence and otherwise says nothing about it.

  Note this is a guard against a race that was identified by inspection, not one reproduced from
  the original report. The failure was only ever seen under heavy MCP polling, which
  `mtrack://lighting/state` now removes the need for.

- **`mtrack://lighting/state`: subscribe to lighting instead of polling it**: a new MCP resource
  carrying per-fixture DMX values, the effects running, and which effects drive each fixture —
  the same payload `get_fixture_state` returns, through the same builder so the two cannot drift.
  Subscribers get `notifications/resources/updated` with the payload attached, so a listener
  never needs a follow-up read.

  Verifying a 124-cue show previously meant polling `status` + `get_active_effects` in a tight
  loop — around 120 requests a second — reconstructing by hand a stream the server already
  maintains internally. That polling is the load #332's failures clustered under.

  Notifications are coalesced to at most ten a second rather than firing on every 20Hz sampler
  tick, and a tick that produced identical state sends nothing at all, so a client attached to an
  idle rig stays quiet instead of being woken ten times a second forever.

- **`diff_shows`: what changed between two versions of a light show**: reports added, removed and
  changed effects, plus the dark windows the revision opened and closed. Each side takes either a
  song or DSL source.

  It compares *resolved* effects — real times and durations, after the tempo map — rather than
  text. Diffing the text is close to useless here: changing one bed's duration from `8measures`
  to `31beats` is a one-line edit that shifts a section boundary and creates a blackout, while a
  cue moving from `@63/1` to `@63/3` looks equally small and is a completely different edit. Two
  cues can also be character-for-character identical and land seconds apart if the tempo block
  changed between versions.

  Effects are matched on the groups they target and their kind, so a cue nudged by a beat reads
  as a changed `time` rather than an unrelated removal and addition, while retargeting an effect
  to a different group reads as the swap it is.

- **`write_song_lighting` registers the show it writes**: it previously wrote the `.light` file and
  reloaded the song registry without adding a `lighting:` entry pointing at it. The result was a
  success response with a real path, a valid file on disk, and a rig that did nothing —
  `song_details` would report `dsl_lighting_shows: []` immediately afterwards. Registering it took
  a separate hand-written `patch_song`.

  The song's `lighting:` block is now updated when the file is not already referenced, and the
  response reports `registered` along with the `reference` as spelled in `song.yaml`. Rewriting an
  already-referenced show changes nothing and says so.

  `song.yaml` is edited as text rather than round-tripped through the config types: it is a file
  someone wrote by hand, and reserialising it would discard their comments, ordering, and
  formatting to add one line. The result is checked to still parse as a song before it is written,
  the same guard `patch_song` uses.

- **`validate_lighting` reports lint-level warnings, not just parse success**: several classes of
  mistake are perfectly legal DSL and silently do nothing. The response now carries a `warnings`
  array — non-fatal, so `ok: true` still means "parses" — covering a group that resolves to no
  fixtures, an effect whose duration runs past the end of the song, two `replace` effects
  overlapping on the same layer *and* group (last writer wins, the earlier one appears to do
  nothing), a `tempo` block that drifts from the click track it describes, and a cue positioned
  past the song's last bar.

  Each check is skipped when its input is missing rather than guessed at. Validating a bare
  source with no song and no venue reports nothing rather than reporting everything as
  suspicious, and the group check does not run at all without a loaded venue, where every group
  would resolve to nothing.

  The overlap check honours `clear`: an effect authored for 30s but cut at 5s does not overlap a
  cue at 8s, and reporting one would be a false alarm. The tempo check reports only the first bar
  where the block and the audio diverge, since the rest follow from it.

  `analyze_show` sources its warnings from the same checks, so the two surfaces cannot disagree
  about the same show.

- **A light show inherits the song's tempo, so `@bar/beat` works without hand-writing one**:
  musical timing — `@bar/beat` cues, `Nbeats` durations, `Nbeat` frequencies — is resolved when
  the `.light` file is parsed, so a file with no `tempo` block could not use any of it. The song's
  timing now reaches the parser: its `tempo:` config if it has one, otherwise a tempo map derived
  from the click track's beat grid. A `tempo` block in the file still wins, keeping precedence
  author-first.

  The derived map takes the grid as ground truth. It does not round to a "nice" BPM, which would
  drift a cue by half a second across a long song; instead it keeps the measured per-measure
  tempo and emits a change only when the tempo moves more than 0.5% or the bar length changes.
  A steady song therefore produces no tempo changes at all, and a song with two 2/4 bars produces
  exactly the two meter changes around them.

  Bar 1 beat 1 is placed at the first detected beat rather than at zero. `song_details` now
  reports that as `lead_in_seconds`, so an author writing a `tempo` block by hand can see what
  `start: 0ms` would get wrong.

  `validate_lighting` takes an optional `song` so a bar/beat show can be checked against the
  tempo it will actually load with, and `write_song_lighting` validates against its own song's
  tempo rather than rejecting a show that would load fine.

- **`validate_lighting` returns resolved cue times**: on success each show now carries its cue
  timeline — every cue's index, the absolute time it resolves to, the number of effects on it,
  and, when the show has a tempo map, the bar/beat that time corresponds to. "It parses" and
  "the cues are where I think they are" are different claims, and for a show written in
  `@bar/beat` against a `tempo` block with meter changes, the second is the one worth checking.

  Confirming a measure-based rewrite lands on the same times as an absolute-time original
  previously meant writing the candidate under a second basename, repointing the song's
  `lighting:` block, reloading, reading `get_cues`, then reverting — six steps, two of them
  mutating the user's song config, to answer a read-only question. It is now one call per
  version, touching nothing.

  Pass `include_timeline: false` for a parse-only check.

- **`analyze_show`: where the rig goes dark, and what the rig is actually doing**: reports dark
  windows, per-group and per-layer coverage seconds, the show's span, and which targeted groups
  resolve to no fixtures in the current venue. Dark windows are the headline — they are invisible
  in the source and the most error-prone thing to compute by hand, because doing it correctly
  means resolving every duration through the tempo map (`1measure` is 1.5s inside a 2/4 bar) and
  honouring layer commands (a `clear` truncates effects the source says run far longer).

  Darkness means "no effect is running", not "every channel is zero". A strobe is dark half its
  life by design, and reporting its off-phase would bury the real gaps. The span likewise ends
  where activity ends, not at the furthest authored duration, so it cannot contradict the gap
  list beside it.

- **Test a device from the config editor, before saving the profile**: a Test button beside the
  device picker opens the selected device with the settings currently in the form, confirms its
  output callback runs, and closes it — reporting streaming, opened-but-silent, or could-not-open
  with the reason. The settings matter: a device that opens at one format and refuses another is
  the failure this catches, so probing at defaults would answer the wrong question. The result is
  cleared whenever a setting changes, since it describes the settings it was run with.

  A device this player already holds open is reported from its live health instead of being
  probed. It would refuse the second open, and answering "could not be opened" for the device
  currently playing is the worst answer available.

  The check itself is `mtrack test-audio`'s, exposed at `POST /api/devices/audio/probe`. Rigs get
  set up in the web UI, not in a terminal, so a check only reachable over SSH is one most people
  never run.

- **`mtrack test-audio` proves a device will actually play, before the set rather than during it**:
  `mtrack devices` says a device exists and the web UI's picker says its name resolves. Neither
  says the format will be accepted or that the output callback will ever run — a WING resolves
  happily and then refuses to open, because cpal has S24_3LE commented out of its ALSA format
  table. The new command opens the device the active profile names, the way playback would, waits
  for the callback, and closes it, reporting one of: streaming, opened-but-silent, or
  could-not-open with the reason. Exits non-zero when the device cannot stream.

  Silent by construction — no sources are added, so the device is handed zeroes and the liveness
  counter confirms the callback ran. Safe to run with the PA live, which is the point: a check you
  can only run by making a noise is a check nobody runs before a show. The hardware harness runs
  the same probe against the device it is about to play through.

  It still cannot prove sound reached the room. A device can accept every buffer and produce
  nothing, and nothing host-side can see that.

- **The status page says when audio is open but not playing out**: the audio subsystem reports
  `connected` from the moment a device handle exists, and keeps reporting it while the interface
  is physically unplugged — verified on the test rig, where pulling a USB interface mid-song left
  it green for the entire outage. `audio_output` now carries a one-word verdict — `healthy`,
  `recovering`, `stalled` or `never_started` — alongside the facts behind it, and the status page
  colours the audio row from that rather than from handle presence. A stalled callback reads
  "Open, but not playing out" in red; a stream being rebuilt reads "Reconnecting to the interface"
  in amber, because something is wrong but it is being worked on.

  Three pieces of history come with it, shown under the audio row, since none is visible at any
  single instant: a count of streams rebuilt after a backend error — the only way to notice a rig
  quietly recovering from a flaky cable several times a set — a count of buffer underruns, and the
  last error the backend reported, retained after recovery because that is the thing worth reading
  afterwards. Underruns are counted apart from errors on purpose: cpal reports every XRUN through
  the same callback and then recovers on its own, so folding them together would bury a cable fault
  under routine glitches and overwrite its message.

  `never_started` is deliberately not shown as a fault: it is the ordinary state between opening a
  device and its first callback, and flagging it would make every start look broken.

- **MIDI beat clock tempo persistence**: a new `persist_tempo` option under the MIDI player
  config keeps the beat clock free-running at the last known tempo once a song stops, until the
  next song starts. When a song ends (or is stopped), mtrack sends `Stop` and then keeps
  emitting Timing Clock messages at that song's final tempo, so downstream gear (tempo-synced
  delays, LFOs, arpeggiators, tempo displays) holds the tempo through the gap between songs
  instead of drifting or resetting. Defaults to off, preserving the previous behavior where the
  clock goes silent once a song stops. Only meaningful when `beat_clock` is enabled.

### Changed

- **Upgraded to cpal 0.18.1**, which also required midir 0.11: cpal 0.18 moves ALSA onto
  `alsa-sys` 0.4 and midir 0.10 links 0.3, and only one package in the graph may link a given
  native library.

  Device names persisted in existing configs keep working — cpal's `DeviceId` string form
  (`"{host}:{pcm_id}"`, as in `alsa:plughw:CARD=WING,DEV=0`) is unchanged.

  One audible difference: an ALSA POLLERR used to reach mtrack as a stream failure and force a
  full device reopen, around 29ms, in place of a glitch of about one. cpal 0.18 classifies it as
  an xrun and recovers in place, so it now costs the glitch alone.

- **Beat clock is now an always-on engine**: when `beat_clock` is enabled, a single device-owned
  clock thread owns the MIDI clock output for the device's lifetime. Songs retune it by handing
  it their tempo schedule instead of each spawning (and tearing down) their own clock thread and
  connection. This removes the per-song thread churn and the brief window where two producers
  could contend for the port, and makes `persist_tempo` a natural property of the engine's
  between-song state. Behavior with `persist_tempo` off is unchanged (Start, clocks, Stop, then
  silent).

- **mtrack creates directories only inside its project (#410)**: a `songs:` or
  `profiles_dir` pointing at a path that does not exist used to be created
  wherever it pointed, anywhere on the filesystem. Creation is now refused
  outside the project directory (wherever `mtrack.yaml` lives), with an error
  saying to create the directory or point the setting inside the project. A
  directory that already exists is used as-is, wherever it is.

### Removed

- **Venue-defined groups**: a `venue "..." { … }` block no longer accepts
  `group "name" = Fixture1, Fixture2`. Tag the fixtures instead and declare a
  logical group under `dmx.lighting.groups` that selects on the tag — that is
  what every shipped example, and the documented three-layer model, has done
  since tags were introduced one release after venue groups landed. Tags
  survive a venue change; venue groups did not.

  A venue still using one now fails to load with a message naming the group and
  the migration. Nothing else changes: logical groups, constraints, and tags are
  untouched.

  This was not a live feature in practice. No shipped venue has ever declared a
  group, they were absent from the documentation, they were a last-resort
  fallback behind logical groups during resolution, and the web UI's venue
  editor could neither create them nor preserve them — saving a venue there
  silently dropped any it had. A venue could not hold more than one until it was
  fixed days before this removal, which is how long the feature had gone
  unexercised.

### Fixed

- **The new timeline, metronome and pilot UI works in light mode**: several colours added
  alongside this release's timeline and metronome work were written against the dark theme
  only — either as literals, or as `var(--token, #fallback)` naming a token that was never
  defined, which resolves to the fallback in *both* themes, so the theme switch could not
  reach them.

  The worst was the drag-to-create ghost on the section bar: a white fill and a white dashed
  border on a white bar, a contrast ratio of exactly 1.00. Dragging out a new section in light
  mode drew nothing at all — the element was there, at full opacity, the same colour as what
  was behind it, so the gesture gave no feedback until the section already existed.

  The rest were amber on white at 1.8:1: the live pilot cue on the player card, the timeline's
  playhead readout and its drag pill, the live preview-transport button, the pilot hint ticks
  on the scrub bar, and the metronome's missing-beat-grid warning. The pilot cue was the one
  that mattered on stage — highlighting it made it *less* legible than the grey cues beside it,
  which sit at 5.15:1.

  There is now an amber ramp whose darker steps can carry text on a light surface, and an
  `--nc-amber-fg` that resolves to a dark step in light mode and the bright brand amber in
  dark. Fills that carry ink text on top of them are unchanged. `theme-contrast.spec.ts`
  measures the computed colours of these elements in both themes and holds them to the WCAG
  contrast floors, so the next one fails CI instead of waiting to be noticed.

  The same test scans the source for every custom property referenced with a fallback and
  fails if one was never defined, which is the trap underneath all of the above. That scan
  immediately found one more: the timeline's position picker asked for `--font-mono`, which
  does not exist — the token is `--mono` — so its numerals had been rendering in the
  browser's generic monospace rather than JetBrains Mono.

- **Software audio devices no longer advertise a channel count they cannot honour**: `alsa:default`
  and `alsa:pulse` were listed as 32-channel devices. That number is what ALSA's plugin advertises,
  not a width any hardware promised, and picking one of those for a 32-channel show would have
  found that out during the set. Plug and software nodes are now labelled `virtual` unless their
  real width can be read from the hardware node behind them, whatever count they happen to report.

- **A device that will never open no longer holds the whole rig hostage**: hardware init retried
  any device error twice a second, forever, with no way to say "this will never succeed". Because
  audio and DMX are joined for Phase 1, one unopenable device left everything behind it
  uninitialised — no MIDI, no samples, no triggers, and no controllers — so a single bad
  `bits_per_sample` took away the web UI and gRPC API that are how anyone would correct it. The rig
  was unreachable precisely because it was misconfigured.

  Failures are now classified. A device that is absent may still turn up, so that keeps retrying;
  a device that is present and refuses its configuration will still be refusing in an hour, so init
  gives up and the rest of the rig starts without it. The subsystem reports **Failed** with the
  reason on the Status page, in the nav health indicator, and over the API — and the config can be
  corrected from the running player, which is the point.

  Giving up is not instant: a device can be briefly unopenable at boot while udev and ALSA finish
  with it, so terminal failures get a short grace window first. Unclassified errors still retry
  perpetually, so a failure nobody has considered waits rather than newly abandoning a device that
  would have arrived. Repeated identical failures are also rate-limited in the log instead of
  filling a journal at 2Hz.


- **Buffer underruns no longer rebuild the output stream**: cpal reports every XRUN through the
  same error callback as a genuine failure, and mtrack tore the stream down for each one —
  replacing a glitch of about a millisecond with a full device reopen, measured at ~29ms on the
  test rig. Same outcome, thirty times the interruption. cpal has already recovered by then: an
  underrun is the one fault it handles itself, calling `prepare()` so the stream restarts once two
  periods are written. Underruns are still counted and reported. Backend errors other than
  underruns still rebuild, because cpal reports those *before* reaching its own recovery path, so
  the stream cannot come back without one.

- **A stream that fails as fast as it starts now says so**: an audio buffer too small for the
  machine to service produces a stream that dies within milliseconds, is rebuilt, and dies again —
  on the test rig, lifetimes of 7ms to 184ms, indefinitely. Nothing in the logs said why the audio
  was broken. mtrack now warns, at most once every ten seconds, with the stream's lifetime and a
  running count. It deliberately does not slow the rebuilds down: measurement showed the rebuild is
  the only thing that clears the fault, so audio delivered is a duty cycle of stream lifetime over
  rebuild interval, and backing off traded 77% choppy audio for 2% silence.

- **`stream_buffer_size: min` and `default` can now actually be set**: both were documented in the
  config, described in the web UI's own tooltip, and impossible to load — the profile failed to
  parse with `data did not match any variant of untagged enum StreamBufferSize`. The enum was
  `#[serde(untagged)]`, which matches by shape and ignores variant renames, so the two keyword
  forms matched nothing and only a bare frame count was reachable. `Min`, the device-minimum
  buffer lookup behind it, and its log line were all dead code from a config file's point of view.
  Saving was affected too: `Min` serialized as `null` and read back as `Default`, so editing any
  audio setting in the web UI silently downgraded a minimum-latency buffer to the backend default.

  All three forms now parse (case-insensitively), survive a save, and an unrecognised value names
  what was expected instead of reporting an untagged-enum mismatch. The web UI can reach `default`
  as well as `min`, and its tooltip no longer says that leaving the field empty gives you the
  backend default — an empty field uses the decode buffer size, which is a different thing.

- **Selecting an audio device from the web UI no longer fails with "no device found"**
  ([#357](https://github.com/mdwn/mtrack/issues/357)): opening a device searched a list built by
  enumerating every device at once, and each entry in that list holds an open ALSA handle. ALSA
  will not describe a device while its siblings are held, so building the list truncated it — 19
  devices on the first enumeration in a process, then 8, then 7, then 3 — and a device the picker
  had legitimately advertised could be missing from it. The operator saw "no device found" for a
  device sitting in the dropdown, and a long-running session got worse the more it enumerated.
  Opening now resolves the one device by name and holds only that handle.

- **Subsystem config edits now reach the profile that owns them** ([#358](https://github.com/mdwn/mtrack/issues/358)):
  `update_audio`, `update_midi` and `update_dmx` — the gRPC `UpdateMidi` family, the MCP tools, and
  `PUT /api/config/{audio,midi,dmx}` — wrote to the top-level `audio:`/`midi:`/`dmx:` blocks, which
  the loader *discards* as soon as `profiles:` is present. The value came back from the API, showed
  up in the served config, was covered by the checksum, and was thrown away on the next restart,
  with nothing but a log line to say so. Edits now go to the active profile whenever the config has
  profiles, and to the legacy top-level blocks only when it has none. An audio update keeps the
  profile's track mappings and gains rather than replacing the whole block, so an edit can no longer
  silence a rig by wiping its routing.

- **`profiles_dir` layouts are no longer collapsed into the main config**: with profiles loaded from
  a directory, every config mutation re-serialized the in-memory copy of them back into
  `mtrack.yaml`, inlining a duplicate of every profile into the one file the layout exists to avoid.
  The main config is now written without that copy, and only the profile files an edit actually
  touched are rewritten — so unrelated profile files keep their comments. Adding or removing a
  profile through the API is refused on a directory layout, where list position is the only thing
  identifying a profile's file, instead of being written to a guessed destination. A mutation that
  cannot be persisted is now rolled back in memory rather than being served until the next restart.
  Unset optional fields are also no longer expanded to explicit `~` on every write.

- **Saving a config file no longer changes who owns it**: mtrack rewrites its own configuration —
  profiles, playlists, song YAML, light shows, the song cache — and used to do so by writing a temp
  file and renaming it over the original. A rename swaps in a new inode, so the file that landed on
  disk carried the temp file's ownership and mode (whoever ran mtrack, mode 0600) rather than the
  ones it had a moment earlier. One `sudo mtrack` to debug something was enough to leave the
  selected profile `root:root` and mode 0600 — after which running mtrack normally could no longer
  read or write it, with no way back short of a manual `chown`.

  Config files are now rewritten through their existing inode instead, which cannot change the
  file's identity: ownership, mode, ACLs and extended attributes all survive a save by any user.
  Directories and files mtrack creates from scratch inherit ownership from the directory they land
  in, so a privileged run leaves the config tree exactly as it found it.

  An in-place rewrite is not atomic the way a rename was, so each save first stages the complete
  new content in a `<name>.mtrack-new` sidecar and flushes it to disk, removing it only once the
  destination is durable. **A leftover `.mtrack-new` file means the last write to that file may not
  have completed, and holds the content it was trying to write** — copy it over the destination to
  recover. Saves also take an advisory lock on the file, so two mtrack processes writing the same
  config serialise rather than interleave.

- **`static` no longer discards its level on fixtures without a dimmer channel**: the level was
  passed through only when its name matched a real DMX channel, so on an RGB-only fixture (an
  Astera PixelBrick, say) both `intensity:` and `dimmer:` were dropped and the colour rendered
  at full — with no error and nothing in the logs. The level now routes through the fixture
  profile, landing on the dedicated dimmer where one exists and on the RGB multiplier where it
  doesn't, so an authored intensity ladder survives the venue. `intensity` is also now accepted
  as a synonym for `dimmer` on `static`, as the reference documents.

- **`chase` modulates instead of overwriting on fixtures without a dimmer channel**: a chase on
  an RGB-only fixture wrote its value straight into red, green and blue, so the chase value
  *became* the colour — always white — and every fixture off the chase was driven to zero,
  wiping the layer beneath. It now goes to a chase multiplier the same way it already used the
  dimmer channel on dimmer-equipped fixtures, making it a moving brightness mask over whatever
  colour the lower layers provide. The same show now looks the same in both venues.

  Note for show authors: a chase supplies brightness, not colour, so a chase with nothing
  underneath it renders dark rather than white. Put a colour bed on a lower layer.

- **Layer masters and freezes no longer leak across songs**: layer intensity/speed masters and
  frozen layers survived both song changes and `clear_all_layers`, because the effect engine is
  reused across songs and nothing ever reset its layer state. A show that ducked a layer and was
  stopped before its reset cue — the tense beat before a chorus is exactly when an operator
  stops — left the rig mastered down for the rest of the set, with no way back short of
  restarting mtrack, and silently changed the meaning of every song loaded afterwards. Layer
  state is now reset when playback stops or a new song loads, and the `clear` commands reset the
  masters of the layers they kill. Both song-start paths replay the new show's layer commands
  from the timeline afterwards, so seeking still rebuilds masters from show history.

- **`dmx.playback_delay` now applies to DSL light shows**: the delay was implemented for the
  MIDI-based DMX path but never consumed by the DSL path, so latency compensation configured for
  what the docs call the primary lighting system silently did nothing — cues fired at their
  nominal times no matter what the profile said. Audio leaves late (decode/transcode, the
  CPAL/ALSA stream buffer, device latency) while DMX frames go out with only frame time and
  fixture response in the way, so uncompensated lighting runs early against what the audience
  hears; on fast material a few tens of milliseconds is a visible fraction of a subdivision. Both
  DMX paths now share one compensation knob, applied to cue dispatch, to the tempo base that
  tempo-aware effects resolve against, and to the state reconstructed when seeking.

- **The audio output thread survives a device that goes away and comes back**: any failure to
  build the output stream killed the output thread outright. Two distinct consequences. On the
  *first* build the failure was swallowed — `start_output_thread` returned `Ok`, so the device
  reported as `connected` with no live stream behind it and the perpetual retry in
  `player::hardware` never re-ran, because it only retries on an `Err`. On a *later* build, after
  a backend error, the single immediate retry was the only one: power-cycling a USB interface
  mid-set raises the error at once but re-enumeration takes seconds, so that one attempt lands
  while the card is still absent, and audio was then gone until mtrack itself was restarted.
  A first-build failure is now reported to the caller so the existing retry loop covers it
  (re-running device discovery, which is what a not-yet-present device needs), and later
  failures retry in-thread with backoff until the device returns or shutdown is requested. After
  a successful start the thread can no longer exit on its own, so "connected" can no longer mean
  "connected to nothing".

  A rebuild that fails also re-resolves the device by name before giving up. ALSA keys a device by
  name, so the original handle reopens a power-cycled interface fine — but CoreAudio keys it by
  device id and WASAPI by endpoint, and a re-plugged interface comes back under a new one, leaving
  the retry loop hammering a handle that can never work again.

  Because that retry runs twice a second forever, it now says which situation it is in: opening a
  device that was located but would not open reports `'X' was found but could not be opened`,
  distinct from `no device found with name X`. An absent device may still be enumerating
  and the retry will pick it up on its own — that is what the perpetual retry is for. A device
  sitting right there refusing to open will still be refusing in an hour, and needs a person:
  usually a sample rate, format or buffer size the interface won't accept, or another process
  holding it exclusively. Deciding to stop retrying a failure that can never succeed is a broader
  change than this — it applies equally to MIDI and DMX — and is left for its own.

- **Audio status reports whether audio is actually flowing, not just whether the device opened**:
  the audio subsystem reported `connected` purely on having constructed a device object at
  startup, and nothing was recorded about the output callback afterwards. A rig could sit there
  with an open stream, a stalled callback or a silent mix, and every observable said healthy. The
  output callback now records liveness — lock-free, no allocation, one clock read per callback —
  and `hardware_status` gains an `audio_output` section reporting whether the callback is running,
  whether non-silent audio is being written, and how long since each was last true.

  The snapshot reports facts rather than a verdict, because silence is correct whenever nothing is
  playing. Where playback *is* running, the monitor loop is the one place that knows audio is
  supposed to be coming out — and there, a callback that stops now **ends the song**, with a
  distinct `ERROR` naming it.

  Ending it is the point. The transport is driven by the callback's sample counter, so an outage
  freezes it rather than advancing it: audio, MIDI and cues stop together and would resume from the
  bar they froze on. On stage that is worse than stopping — the band has just played through the
  gap with no click and no tracks, so they are not where the frozen transport thinks they are, and
  audio reappearing mid-song hands them a second, confidently wrong reference. Nothing host-side
  can recover the state that actually matters, which is where the *band* is, so resuming cannot be
  made correct. (Fast-forwarding to a wall clock fails the same way: it assumes the band held tempo
  through the one moment they had nothing to hold it to.) The device layer keeps rebuilding so the
  next song can start the instant the interface returns; the song that was playing does not come
  back on its own. The `ERROR` is for working out afterwards what happened — in the moment there is
  nothing to read and nothing to do.

  This deliberately carries no output level. A level sampled by a status poller sees roughly one
  callback in several hundred, which makes a poor meter and adds nothing to the health question;
  metering is a separate feature with a reader of its own.

  None of it can detect a device that accepts every buffer and produces no sound — nothing
  host-side can. What it gives you is the other half of the diagnosis: if mtrack says it is
  writing signal and the room is quiet, the fault is downstream.

- **Concurrent device enumeration can no longer destroy mtrack's stdout**: enumeration silences
  ALSA's chatter by redirecting the process's file descriptors and restoring them afterwards. Two
  threads doing that at once interleave the save and restore and the real stdout is lost for the
  life of the process — a failure that, by construction, prints nothing at all. Enumeration paths
  now serialise on a single lock.

- **Playback paths survive faults that used to end the show (#415)**: a decoder
  panic on a malformed audio file aborted the whole process (rayon's no-handler
  behavior); it now ends just that source while the rest of the mix continues,
  and panics are logged through tracing so a headless rig records them at all.
  A seek whose previous playback failed to wind down wedged every control call
  forever while audio kept playing; the wait is now bounded and the seek
  reports failure instead. The MIDI input callback could block the driver's
  input thread behind a stalled consumer; it now drops under backpressure
  (with a warning) instead of wedging incoming MIDI. A stuck effects-engine
  lock froze the 44Hz lighting loop; it now skips ticks until the lock frees.
  And song start no longer allocates inside the audio callback — channel-map
  precompute happens on the producer thread.

- **The generated systemd unit covers the service user's access to the library
  (#407)**: the unit created a dedicated system user and said nothing about
  that user reading or writing the project directory, which mtrack rewrites
  routinely (config, songs, playlists, lighting). The generated unit and its
  instructions now grant and explain that access instead of leaving the
  service to fail on permissions with nothing pointing at the cause.

- **A write blocked by the systemd sandbox now explains itself (#409)**: with
  `ProtectSystem=strict`, a config whose directories live outside the unit's
  `ReadWritePaths=` failed with a bare `Read-only file system (os error 30)`
  and a restart loop. The error now names the path it could not write and
  points at the unit's sandbox settings.

- **Permission advice no longer suggests handing the service a parent
  directory (#411)**: the missing-directory hint climbed to the nearest
  existing parent and suggested `chown -R` on it — up to and including
  `/var/lib` — which grants the service account every sibling. It now advises
  creating the missing directory itself, owned by the service user.

### Security

- **Dependency updates for the open advisories against `Cargo.lock` and the web UI's
  `package-lock.json`**: `quinn-proto` 0.11.14 to 0.11.17 (RUSTSEC-2026-0185, remote memory
  exhaustion from unbounded out-of-order stream reassembly), `vite` to 8.2.1 (a `server.fs.deny`
  bypass via Windows alternate paths, and NTLMv2 hash disclosure through `launch-editor`'s UNC
  handling), `postcss` to 8.5.26 (two arbitrary `.map` file disclosures through an
  attacker-controlled `sourceMappingURL`), `brace-expansion` (three denial-of-service paths), and
  `esbuild` 0.27.4 to 0.28.2 (arbitrary file read from the development server on Windows).

  The same pass picked up advisories that were not yet alerting: `h2` 0.4.14 to 0.4.16
  (RUSTSEC-2026-0258, unbounded empty DATA frames — this one reaches the gRPC and web UI server
  mtrack actually runs), `crossbeam-epoch` 0.9.20, `anyhow` 1.0.104, the yanked `spin` 0.9.8, and
  `nanoid` and `body-parser` on the JavaScript side.

  Only `esbuild` needed a manifest change; it is a direct dependency solely to pin the version the
  `svelte-i18n` override resolves to, and nothing in the tree imports it. Everything else was a
  lockfile bump.

  The two remaining RustSec advisories are closed by moving the crates that pulled them in, both
  within the requirements already declared. `ratatui` 0.30.0 to 0.30.2 takes `ratatui-core` to
  0.1.2, which asks for `lru` 0.18 and so clears RUSTSEC-2026-0253 (use-after-free from a panic in
  `LruCache::pop()`). `serial_test` 3.4.0 to 3.5.0 drops its `scc` dependency outright, which
  removes `scc` and `sdd` from the tree and clears RUSTSEC-2026-0205 (double-free from a panicking
  compare function in `Array::insert`). `cargo audit` now reports nothing at all.

  Neither needed a manifest change: `ratatui = "0.30"` and `serial_test = "3.4.0"` already admit
  the fixed releases. Bumping `lru` or `scc` on their own would not have worked, since Cargo
  resolves a transitive crate against the requirement its parent declares — the parent has to move
  first.

## [0.15.0] - 2026-07-20

### Added

- **Per-track mute**: each output track can now be muted live without touching its fader
  value or persisted gain. Mute is a runtime-only flag — it silences the track in the mixer
  and resets on restart — exposed as a `SetTrackMute` gRPC call, a `muted` flag on the web UI
  track frames, and an `M` button per track row in the Tracks card.

### Changed

- **Jumping to a song keeps the active playlist**: clicking a song in the dashboard now
  navigates within the active playlist when the song is one of its members, only falling back
  to the session-only all-songs playlist for songs outside it. Previously any song jump reset
  the selected playlist.

### Fixed

- **Single-source dropouts are now visible in the logs**: a decode or read error ends just
  that one source while the rest of the mix continues (by design), but every path was silent
  at the default log level, making a track that vanished mid-song impossible to diagnose after
  the fact. Decode errors in the buffer-fill task and read errors in the mixer now warn.

## [0.14.0] - 2026-06-10

### Added

- **Runtime-adjustable per-output-track gain**: Each output track (a `track_mappings` key) can
  now carry a gain in dB via an optional `track_gains` map in the profile audio section
  (-60 to +12 dB; values at or below -60 mute). Gains are adjustable live from the web UI
  (per-track slider in the Tracks card), gRPC (`SetTrackGain` / `GetTrackGains`), and OSC
  (`/mtrack/track/*/gain`, with per-track feedback in the broadcast loop for motorized
  faders). Gain state is lock-free and changes ramp across one audio batch to avoid zipper
  noise, with a constant-gain fast path that keeps the mixer inner loop at a single
  load + FMA per mapping edge (criterion benchmark added in `benches/mixer.rs`). Runtime
  adjustments persist to the active profile after a short debounce — in both inline-profile
  and `profiles_dir` layouts — so they survive restarts.

### Changed

- **Configs are validated at load**: the player config and profile files now run semantic
  validation when loaded, so errors like a missing audio device, channel `0` in
  `track_mappings`, or out-of-range `track_gains` fail fast at startup with readable
  messages instead of surfacing as endless device-retry loops or cryptic playback errors.

### Fixed

- **First-profile setup in the web UI**: creating the first hardware profile through the
  config editor was nearly impossible. Switching to another section (e.g. track mappings)
  before the first save silently turned the new profile into an update of a nonexistent
  backend profile ("Invalid profile index 0 (have 0 profiles)"); saving without track
  mappings failed with a raw "missing field `track_mappings`" parse error; and saving
  without a device produced an equally cryptic "missing field `device`". New profiles now
  stay new across section switches and back-navigation, `track_mappings` is optional while
  a profile is being set up (playing a song with no mappings gives a descriptive error
  instead), a missing device reports "audio device must not be empty", file-based profile
  saves (`profiles_dir` layouts) are validated server-side before being written, and the
  web UI now surfaces the backend's full validation error list on save failures.

## [0.13.0] - 2026-05-29

### Added

- **MCP (Model Context Protocol) server**: A new `kind: mcp` controller exposes mtrack to
  MCP-compatible clients such as Claude Desktop and Claude Code over a Streamable HTTP
  transport mounted at `/mcp` (default port 43237, localhost-only). It offers ~45 tools
  spanning playback control (play, stop, next/previous, play-from, section looping),
  configuration editing, and song / playlist / lighting authoring — every write is
  parse-validated before it touches disk, and patch-style string-replacement edits are
  supported alongside full-file writes. Two live resources, `mtrack://status` and
  `mtrack://config`, can be subscribed to for push updates. An optional `bearer_token`
  enforces `Authorization: Bearer` (constant-time comparison) for non-localhost binds, and
  idle sessions are evicted after a configurable timeout (`idle_session_timeout_secs`,
  default 4 hours). See the new MCP Control documentation.
- **Pre-built release binaries**: Tagged releases now build and attach binaries for x86_64 and
  aarch64 Linux and Intel/Apple Silicon macOS, packaged as tarballs with SHA-256 checksums.
- **`cargo binstall` support**: `cargo binstall mtrack` fetches the pre-built release binaries
  instead of compiling from source.

### Changed

- **Audio decoding migrated to Symphonia 0.6**: Adopts Symphonia's reorganized decode/seek API
  and strengthens decode coverage with cross-format sample-value tests (lossless formats must
  decode bit-exactly) so the migration is trustworthy across WAV, FLAC, MP3, Ogg Vorbis, and AAC.
- **Lock-free audio read path**: `BufferedSampleSource` now uses an `rtrb` single-producer/
  single-consumer ring instead of a mutex+Condvar, so the realtime cpal callback holds no buffer
  lock and is no longer exposed to priority inversion.
- **Dependency updates**: Routine refresh of the Rust and web-UI dependency trees, including
  rubato 1→3, Tokio, rustls, vite 6→8 (Rolldown bundler), TypeScript 5→6, and
  `@sveltejs/vite-plugin-svelte` 5→7. Resolves all outstanding `cargo audit` and `npm audit`
  advisories.

### Fixed

- **Sample-accurate, glitch-free section loops**: One-measure section loops now restart exactly
  on the measure boundary with a single clean downbeat, eliminating the audible jitter and stutter
  at the loop point. Loop-back sources are prebuilt off-thread and speculatively prewarmed so the
  boundary is hit precisely the instant a loop is armed.
- **Sample-accurate seeking for lossy and block codecs**: Seeking now lands sample-accurately
  across WAV, FLAC, MP3, Ogg Vorbis, and AAC by pre-rolling a margin before the target to warm the
  decoder and anchoring the discard to the first decoded packet's timestamp. Previously MP3/AAC
  showed a few ms of warmup corruption and Vorbis a persistent ~6 ms position offset after a seek.

## [0.12.0] - 2026-04-30

### Added

- **MIDI controller configuration in web UI**: The controllers section now supports full
  editing of MIDI controller event mappings (play, prev, next, stop, all_songs, playlist)
  with optional section_ack and stop_section_loop events. Includes an "Add MIDI" button
  alongside existing gRPC and OSC controller options.
- **Reusable MIDI event editor component**: Extracted a shared `MidiEventEditor` component
  used by both the MIDI controller configuration and the song MIDI event editor. Displays
  the event type dropdown and contextual parameter fields in a compact horizontal layout.
- **Song exclude MIDI channels**: The MIDI tab in the song editor now shows a 16-channel
  toggle grid when a MIDI file is configured, allowing users to exclude specific channels
  from playback. Commonly used to skip drums (channel 10) or lighting data channels.
- **Notification audio configuration in web UI**: New Notifications tab in the hardware
  profile editor allows configuring custom audio files for loop armed, break requested,
  loop exited, and section entering events, plus per-section-name overrides. Includes
  filesystem browse and drag-and-drop upload.
- **Per-song notification overrides**: New Notifications tab in the song editor allows
  overriding profile-level notification sounds for individual songs. Per-section override
  names autocomplete from the song's defined sections.
- **Global max sample voices setting**: The samples section in the config editor now
  includes a max sample voices field (default 32) controlling the global polyphony limit.
- **Status events in hardware profile**: Status events (MIDI events emitted on player
  state changes for off/idling/playing) are now configured per-profile in the new Status
  Events tab. Each state supports a list of MIDI events. Legacy top-level `status_events`
  is automatically normalized into the profile.

- **MIDI-to-DMX editor in web UI**: The MIDI section now has a full editor for MIDI-to-DMX
  passthrough mappings, replacing the previous read-only note. Each mapping configures a
  MIDI channel routed to a DMX universe, with optional Note Mapper and CC Mapper
  transformers that remap note/CC numbers before output.

### Improved

- **Web UI: Nonchord brand redesign**: A second, brand-led redesign pass on top of the design
  system overhaul, restyling the entire UI to the Nonchord visual language (warm-paper light
  theme, Nunito display + Inter body + JetBrains Mono technical, pink and cyan identity
  accents) while keeping the existing information architecture and gRPC/WebSocket plumbing.

  **Visual treatment**:
  - New design tokens (`--nc-*`) for color, type scale, spacing, shadows, and motion. Legacy
    tokens are remapped semantically so existing components inherit the new palette without
    churn.
  - Nunito display font for titles, Inter for body, JetBrains Mono for technical readouts
    (loaded from Google Fonts with `preconnect`).
  - Hero PlaybackCard with hard-shadow "pop" treatment, pixel-eq corner accent, 48px circular
    play button (pink while playing, cyan when stopped), and 8px scrub with section regions.
  - PlaylistCard, TracksCard, LogsCard, EffectsCard, StageView all rebuilt with overline +
    Nunito title heads, `--card-border` separators, and the Nonchord badge taxonomy.
  - Songs browser with magnifier-prefixed search, group cards with overline labels, song rows
    with MIDI/LIGHT/DMX badges, hover-reveal delete, and a phone collapse to name + badges +
    chevron.
  - Songs detail with cyan back-link + chevron, Nunito 32 title, dirty-dot tab bar, MIDI
    channel grid in cyan-tinted 8-up, ink-on-inset YAML editor.
  - Playlists, Config, Status, and Lighting editor pages restyled to match the same panel-card
    chrome, cyan-inset selection states, and Nunito heading hierarchy.
  - Lighting timeline cue blocks tinted cyan with a cyan-500 selection ring; lane labels and
    toolbar promoted to the design tokens; tempo, ruler, and stage simulator canvases now
    branch on theme so they read clearly on both light and dark backgrounds.

- **Live-show telemetry & live-mode safety**: A series of UX-Findings improvements turning
  the redesign's chrome into something that actually behaves like a live tool.
  - **Lock now disables editing.** Save / delete / destructive buttons across PlaylistEditor,
    ConfigEditor, SongList, SongDetail, and LightingEditor become `disabled` while the
    player is locked (with a tooltip explaining why). A thin amber **LIVE — locked** stripe
    surfaces under the topnav, and unlocking from the topnav requires a confirm dialog
    ("Unlock during a live session?"). Locking is still one click.
  - **Real dirty tracking with an in-app navigation guard.** Save buttons render as ghost +
    disabled when clean, primary + enabled when dirty, with an "Unsaved" pill next to Save.
    A new `lib/dirtyGuard.ts` lets editors register their dirty state with the router; the
    hashchange listener prompts to discard unsaved changes when the user navigates to a
    different page-level scope. Tab nav within the same editor (e.g. Songs detail tab
    switches) intentionally does not prompt — same scope, same component, edits persist.
    `beforeunload` handlers stay as a backstop for tab close / refresh.
  - **Connection dot reflects subsystem health.** New `lib/ws/status.ts` polls `/api/status`
    every 5s while the WebSocket is up and exposes a derived health store (ok / warn / error
    / unknown). The topnav `.topnav__conn` becomes a link to `#/status` whose color reflects
    worst-case health: green when all required subsystems are connected, amber on
    initializing or controllers-in-error, red when audio (always required) or any configured
    MIDI / DMX subsystem is not connected.
  - **Topnav playhead progress bar.** A 2px pink fill at the bottom edge of the topnav
    reflects elapsed/total while playing, so users can tell where in the song they are
    without looking at the dashboard.
  - **ERROR / WARN log row tinting.** ERROR rows in the dashboard logs panel get a pink-
    tinted row background and a bold left edge stripe; WARN rows get the same treatment in
    amber. Impossible to miss while scanning during a show.
  - **Status page deep-links.** Each subsystem row that isn't currently connected gets a
    cyan **Configure →** or **Fix →** pill that deep-links to the active profile's section
    in the config editor (audio / midi / lighting / trigger; DMX routed to the lighting
    section).
  - **Currently-playing indicator on the Songs browser.** The row whose name matches the
    active song gets a pink left-edge stripe and a Playing or Loaded pill — mirrors the
    playlist-row treatment on the dashboard.

- **Web UI: a11y and phone polish**:
  - **NavDrawer is a real modal.** Tab / Shift-Tab cycle focus within the open drawer,
    `aria-modal` is set, and focus is restored to whatever opened the drawer (typically the
    hamburger button) on close. The role and aria-modal are only set while the drawer is
    actually open so global `[role="dialog"]` queries don't match the hidden drawer.
  - **Cyan / pink contrast on text.** Promote `color: var(--nc-cyan-500)` → cyan-600 (and
    pink-500 → pink-600) wherever those colors appear as text on the warm-paper background.
    Brand wordmark, drawer brand, `.mono--cyan` / `.mono--pink` utilities, unmapped-track
    label, back-link hover. Dark-mode overrides (cyan-300 / pink-300) unchanged.
  - **Phone tab scroll affordance.** Right-edge gradient mask on the song-detail tab bar at
    ≤720px so users can see there's more to scroll.
  - **Lock toggle on the mini-player.** Move the lock toggle from the drawer footer to the
    mini-player on phone — the mini-player is the live-show object and is already pinned
    to the bottom.
  - **MIDI exclude-channels presets.** Add **None / All / Drums only** preset chips above
    the 16-channel exclude grid in song detail. "Drums only" matches the most common
    live-show preset (mtrack runs the drum channel, everything else is played live).
  - **Phone read-only lighting summary.** New `LightingSummary` component shows tempo,
    show + cue counts, sequence + cue counts, and the distinct effect types used in the
    song. Both Songs detail's Lighting tab and the standalone `LightingEditor` page render
    this on phone-sized viewports instead of the unusable timeline editor.

- **User-facing light/dark theme toggle**: The redesign already supported `.nc--dark` on
  `<html>` but had no UI to flip it. The topnav now has a sun / moon / half-disc button that
  cycles **system → light → dark → system**, with the choice persisted to
  `localStorage["mtrack-theme"]`. A tiny inline IIFE in `index.html` applies the chosen
  theme before first paint to avoid a flash of the wrong palette.

- **Phone-only chrome**: 280px slide-in NavDrawer (with backdrop, focus trap, Esc to close)
  replaces the dropdown hamburger menu, and a sticky bottom MiniPlayer (transport + lock
  toggle + song title that jumps to the dashboard) is always visible on phone-sized
  viewports.

- **Web UI design system and accessibility overhaul**: Comprehensive design review and
  redesign pass across all pages, establishing a stronger design language and improving
  accessibility for assistive technologies.

  **Design system foundations:**
  - Added type scale tokens (`--text-xs` through `--text-xl`) replacing 7+ ad-hoc font sizes.
  - Added semantic color tokens (`--accent-subtle`, `--red-subtle`, `--yellow-subtle`,
    `--blue-subtle`, `--green-subtle`) — hardcoded `rgba()` values throughout components now
    reference design tokens.
  - Added `--bg-surface` token (was referenced but undefined).
  - Added `.sr-only` utility class, `.badge` global component, `.checkbox-row` form utility,
    and shared form layout classes (`.section-fields`, `.field`, `.field-row`, `.field-header`).
  - Added `prefers-reduced-motion` media query respecting user motion preferences.

  **Accessibility (WCAG compliance):**
  - Replaced `all: unset` on playlist buttons with explicit resets so focus indicators work.
  - Added `aria-expanded` to hamburger menu and sample collapsible headers.
  - Added `aria-pressed` to log level filter toggles, `role="log"` to log container.
  - Added `role="img"` and `aria-label` to canvas waveforms.
  - Added `role="tabpanel"` with `aria-labelledby` to all tab content panels.
  - Fixed song delete button from inaccessible `<span tabindex="-1">` to proper `<button>`.
  - Fixed song row from nested `<button>` (invalid HTML) to `<div role="link">`.
  - Fixed sample header from suppressed-a11y div to `role="button"` with keyboard support.
  - Added keyboard focus handlers to tooltips (`onfocus`/`onblur`).
  - Added WAI-ARIA arrow-key navigation to profile editor tab bar.
  - Added `aria-label` to status page subsystem dots.
  - Scoped SectionBar keyboard handler to focused container — prevents Delete key from
    destroying sections while typing in other inputs.

  **Visual polish:**
  - Replaced all emoji/Unicode icons in nav (play/pause, lock/unlock) with inline SVGs.
  - Thickened playback progress bar from 6px to 10px for better touch targets.
  - Improved loop badge sizing and error message treatment (8s timeout, dismiss button,
    colored background).
  - Added left-border accent to current playlist song for clearer visual indication.
  - Added music icon to dashboard empty state.
  - Added dirty indicator (`*` in yellow) to profile editor title when unsaved.
  - Improved cue block visibility in timeline (raised base opacity, stronger hover).
  - Widened cue color strip from 3px to 4px.
  - Added pulsing animation to disconnected status indicator.
  - Added tab overflow gradient fade on profile editor tab bar.

  **Layout optimization:**
  - Dashboard card-pair uses flexible height (`min-height`/`max-height`) instead of rigid 280px.
  - Effects card uses flexible width instead of fixed 280px.
  - Status page widened from 700px to 1000px with 2-column grid layout.
  - Timeline lane labels widened from 80px to 100px across all lane types.
  - Timeline bottom panel is now collapsible with toggle button.

  **UX improvements:**
  - Fixed playlist drag-and-drop with stable slot IDs (was using fragile `song + i` key).
  - Waveform canvas now applies DPR scaling for crisp rendering on HiDPI/Retina displays.
  - Transport uses CSS Grid layout with section controls spanning full width.
  - New sequence cue references auto-select the first available sequence definition.

- **Web UI UX overhaul**: Comprehensive usability pass across all pages, focused on
  reducing clicks, preventing data loss, and improving visual consistency.

  **Data loss prevention:**
  - Playlist editor warns before switching playlists or leaving the page with unsaved changes.
  - Sample deletion now requires confirmation.
  - "Remove section" confirmation in profile editor describes what will be lost (e.g.,
    "This will delete 5 track mappings and all audio settings.").
  - Ctrl+S / Cmd+S keyboard shortcut for saving in the config editor.

  **Live performance usability:**
  - Dashboard playlist songs are now clickable to jump directly to a song during playback.
  - Full-width disconnection banner when WebSocket connection drops.
  - Improved text contrast for dim/muted text (WCAG AA compliant).
  - Hardcoded English strings in playback card moved to i18n.

  **User flow improvements:**
  - Song detail tabs reduced from 7 to 5: MIDI merged into Tracks, Notifications merged
    into Config (both as collapsible sections).
  - File browser now starts in the song's directory instead of filesystem root.
  - "Import from Filesystem" is now the primary button in the song list; "New Song" is secondary.
  - Song list search query persists when navigating back from a song detail view.

  **Visual design consistency:**
  - Added missing CSS variables (`--bg-hover`, `--bg-danger`, `--text-danger`, z-index tokens).
  - Extracted shared `.error-banner`, `.panel`, `.panel-header`, `.btn-icon` classes from
    duplicated component styles into global app.css.
  - Standardized border-radius across all cards and panels.
  - Unified z-index layering with CSS variable tokens.

  **Polish:**
  - Status page auto-refreshes every 5 seconds with "Updated Xs ago" indicator; build info
    moved to the bottom; distinguishes "Not Configured" from "Not Connected."
  - Playlist editor shows position numbers, drag feedback, and filters out the `all_songs`
    system playlist.
  - Dashboard shows a consolidated empty state with action links when no playlist is loaded;
    hides empty cards (tracks, effects, stage view) to reduce noise.
  - Log card has level filter pills (TRACE/DEBUG/INFO/WARN/ERROR), defaulting to INFO+.
  - Loading spinners replace plain "Loading..." text across all pages.
  - Sample rename is now discoverable via a pencil icon (not just double-click).
  - Channel mapping inputs validate and show inline errors for non-numeric values.
  - Controller "Add" buttons have descriptive tooltips explaining each type.
  - Device refresh buttons show loading state during enumeration.
  - NotFound page has a "Back to Dashboard" button.
  - Lock button tooltip explains the consequence of locking/unlocking.
  - Stage view fixture drag positions persist to localStorage across page reloads.
  - Nav bar song name truncation relaxed (300px desktop, 150px mobile); mobile nav shows
    current page name next to the brand.
  - Tab hover states have subtle background highlight.
  - Aria-labels added to all icon-only buttons for screen reader accessibility.

### Fixed

- **Missing OSC path overrides**: Added section_ack, stop_section_loop, and loop_section
  to the OSC controller advanced path overrides panel.
- **Flaky save test**: Fixed race condition in song config save test by replacing a
  synchronous boolean flag with `waitForRequest`.
- **Config editor URL rewrite on refresh**: Navigating to a deep-linked profile tab URL
  (e.g. `#/config/profile-name/midi`) no longer rewrites to the bare profile URL on load,
  so refreshing the page preserves the active tab.

- **Song looping with crossfade**: Songs can now be configured to loop indefinitely by
  setting `loop_playback: true` in song.yaml. Audio crossfades seamlessly at loop boundaries
  (100ms linear fade), MIDI restarts from the beginning, and the lighting/DMX timeline resets
  cleanly. During a looping song, pressing Play or Next breaks out of the loop, advances the
  playlist, and auto-plays the next song. Stop cancels everything as usual.
- **Beat grid detection from click tracks**: Audio click tracks (tracks named "click") are
  analyzed offline to detect beat positions and measure boundaries. The result is a `BeatGrid`
  with absolute beat times and accented-beat indices, stored in a per-song disk cache
  (`.mtrack-cache.json`) alongside waveform peaks. Accent classification uses a pluggable
  `AccentClassifier` trait — the default `ZcrClassifier` separates click sounds by
  zero-crossing rate (timbral differences), with `AmplitudeClassifier` as an alternative.
  Beat grid data is exposed via gRPC proto and displayed in the web UI (measure/beat position
  during playback, beat/measure counts in song detail).
- **Song analysis disk cache**: Computed song data (waveform peaks, beat grids) is now persisted
  to `.mtrack-cache.json` in each song's directory. The cache uses file mtime+size for
  invalidation — if an audio file changes, its cached data is recomputed on next access.
  This eliminates redundant waveform computation on restarts.
- **Audio crossfade primitives**: New `CrossfadeCurve` enum (Linear, EqualPower) and
  `GainEnvelope` struct for applying time-varying gain to audio sources. The mixer's
  `ActiveSource` now supports an optional gain envelope, applied per-block during mixing.
  Sources with a completed fade-out envelope are automatically finished. These primitives
  support both song looping and future song-to-song crossfade transitions.
- **Morningstar SysEx integration**: mtrack can now automatically push the current song name
  to a Morningstar MIDI controller (MC3, MC6, MC8, MC6 Pro, MC8 Pro, MC4 Pro) via SysEx
  when songs change. Configured via an optional `morningstar` block on the MIDI controller,
  this eliminates the need for hand-maintained per-song program change mappings. Supports
  short/long preset names, configurable preset slots, save-to-flash, and custom model IDs.
- **Morningstar configuration in web UI**: The MIDI controller section in the hardware profile
  editor now includes a Morningstar preset naming panel with model selection, preset number,
  name type, and save-to-flash options.
- **Song change notifier system**: New `SongChangeNotifier` trait on the player enables
  pluggable reactions to song changes. The Morningstar integration is the first consumer;
  the trait is generic and supports multiple concurrent notifiers.
- **Section looping**: Named sections of a song (defined by measure ranges in song.yaml)
  can be activated during playback via gRPC `LoopSection`/`StopSectionLoop` RPCs. Audio
  crossfades at section boundaries (same 100ms linear fade as whole-song looping), MIDI
  restarts from section start with hard cut, and DMX/lighting timelines reset to the
  section's start time. Elapsed time reporting accounts for accumulated loop iterations
  via a `loop_time_consumed` accumulator. Section activation is rejected if playback has
  already passed the section end. A confirmation tone (1kHz, 50ms, -12dB sine with fade
  envelope) plays through the `mtrack:looping` track mapping when a section loop activates.
- **Visual section editor**: The Sections tab in the song detail view now shows a
  canvas-based timeline with all track waveforms, beat grid measure lines, and interactive
  section creation/editing. Sections can be created by dragging on empty space (snaps to
  measure boundaries), resized by dragging edges, moved by dragging the body, renamed by
  double-clicking, and deleted with the Delete key. Measure label density and snap
  granularity adapt to zoom level using power-of-2 stride thinning. Zoom controls include
  +/-, Fit, and Ctrl+scroll wheel with anchor-point zooming.
- **Section loop UI controls**: The PlaybackCard shows section buttons when playing a song
  with defined sections. Clicking a section button activates the loop; an active loop shows
  the section name and a "Stop Loop" button. Next/Prev navigation is allowed during looping.
- **Section config validation**: Song validation now checks section constraints (name not
  empty, start_measure >= 1, end_measure > start_measure).
- **Visual lighting timeline: duration-based blocks**: Effect blocks in the visual editor
  now display their actual duration as block width (previously all blocks were a fixed 500ms
  width). A right-edge drag handle allows resizing effects directly on the timeline, which
  updates the effect's `duration` parameter. New effects created via double-click default to
  `duration: 5s`.
- **Visual lighting timeline: per-layer lanes**: The single "effects" lane is replaced by
  three layer lanes — Foreground, Midground, Background — each showing only effects assigned
  to that layer. The show name appears in its own header row above the lanes. Layer lanes are
  derived from the `LAYERS` array for future configurability.
- **Visual lighting timeline: sequence expansion**: Sequence references are now expanded
  inline into the layer lanes, showing each iteration's effects at their correct timeline
  positions. Sequence-originated blocks are visually distinct with dashed borders and a pink
  tint. The sequences lane shows sequence references as blocks spanning their full expanded
  duration (all loop iterations), and dragging the right edge adjusts the loop count, snapping
  to whole iterations.
- **Tempo map detection from MIDI**: When a song has a MIDI file, the lighting
  tempo editor can extract an authoritative tempo map directly from MIDI
  `SetTempo` and `TimeSignature` meta events. Consecutive monotonic BPM changes
  (ritardandos/accelerandos) are automatically collapsed into single transitions.
  Falls back to beat grid estimation when no MIDI file is available. The beat
  grid's start offset (first audible beat) is used in both cases.
- **Tempo map estimation from beat grid**: Songs with a click track but no MIDI
  file can estimate a tempo map from the detected beat grid. Finds stable tempo
  sections, detects time signature changes from measure boundary spacing, and
  identifies discrete tempo changes. Results are snapped to measure boundaries.
  Displayed with an "estimated from beat grid" badge to indicate it's a guess.
- **Beat grid refinement**: Beat positions within stable tempo sections are
  snapped to an ideal grid after onset detection, removing ±5-15ms jitter from
  the onset detector. This improves tempo calculation accuracy at section
  boundaries.
- **Tempo editor in visual timeline**: The tempo map editor is now accessible
  by clicking the tempo lane in the visual timeline. Includes controls for BPM,
  time signature, start offset, and tempo changes. A "Detect from MIDI" or
  "Guess from beat grid" button populates the tempo map automatically.
- **Snap subdivisions**: The snap resolution in both the main timeline and the
  sequence editor now includes 1/2, 1/4, 1/8, and 1/16 beat subdivisions in
  addition to beat and measure snapping.
- **MIDI alignment quality warning**: After detecting a tempo map from MIDI,
  the lighting editor computes a beat-alignment RMSE between MIDI-predicted
  beat positions and click-track detections. If the error exceeds 15 ms, a
  warning badge is shown indicating the MIDI file may not match the recording.
  The `alignment_rms_ms` field is included in the `GuessedTempo` API response.
- **Compound meter beat stepping**: Tempo detection from MIDI now correctly
  handles 6/8, 9/8, and 12/8 time signatures by stepping by dotted-quarter
  note pulses (three eighth notes) rather than quarter notes, matching the
  natural click-track pulse for compound meters.
- **Lighting file management in song editor**: Light show files (`.light`) can
  now be added and removed directly from the song detail lighting tab. Each file
  is listed with a remove button; adding or removing files updates the song.yaml
  `lighting:` array. File creation and deletion are deferred until Save, so
  navigating away without saving leaves the disk untouched. Both operations
  respect the player lock.
- **Delete lighting file API**: New `DELETE /api/lighting/:name` endpoint for
  removing `.light` files from disk, with SafePath validation and `.light`
  extension enforcement.
- **Implicit lighting file on editor load**: Opening the lighting tab for a song
  with no `.light` files automatically creates an implicit file with a default
  "Main" show, so effect lanes are immediately visible. The file is only written
  to disk when the user saves.
- **Resize snap to grid**: Dragging an effect's resize handle now snaps the
  duration to the nearest beat or measure boundary (matching the timeline's snap
  resolution setting). Hold Ctrl/Cmd while releasing to bypass snap for
  free-form sizing.
- **Measure-based duration output**: Effect durations produced by resize and
  other UI operations now prefer measure/beat units (e.g. `1measure`, `2beats`)
  over time units when the duration aligns cleanly to the tempo grid. Falls back
  to `ms`/`s` for non-aligned values.
- **Double-click creates effect on layer lanes**: Double-clicking on a
  foreground/midground/background lane now creates a default static effect
  assigned to the correct layer, with a `1measure` duration when tempo is
  available. Previously, double-click only worked on the combined "effects" lane.

### Fixed

- **Effect block width uses max duration**: CueBlock width now reflects the
  maximum duration across all effects in the cue, rather than only the first
  effect's duration.
- **Effect resize was non-functional**: The `oneffectresize` callback was never
  wired from `TimelineEditor` to `ShowGroup`, so dragging the resize handle had
  no effect. Now connected with a handler that updates all effects in the cue.
- **CuePropertiesPanel not showing for layer lanes**: Clicking an effect on a
  layer lane (e.g. `effects:foreground`) didn't show the properties panel because
  the tab matching required an exact `"effects"` string. Now normalizes
  `"effects:*"` sub-lane types to `"effects"` for tab selection.
- **Tempo lost when adding light files**: Setting tempo on a song with no
  existing `.light` files, then adding a file, would lose the tempo because it
  was only stored in the merged state and never persisted to a file. Now
  auto-creates a backing file for tempo-only changes and inherits the current
  tempo when creating new files.
- **WebSocket connection banner**: The "Not connected to server" banner in the
  lighting editor used a manual store subscription pattern that could miss
  updates. Switched to the reactive `$wsConnected` store syntax.
- **song.yaml lighting key handling**: `buildYaml()` now explicitly manages the
  `lighting` key — non-empty arrays are preserved, empty arrays clean up the key
  entirely.
- **Flaky playlist save test**: The playlist mutations "save calls API" test
  checked a boolean synchronously after clicking Save, racing against the async
  fetch. Replaced with `page.waitForRequest()`.

### Changed

- **Lighting effects: explicit durations required (breaking change)**: The lighting engine no
  longer supports perpetual or permanent effects. Every effect must have an explicit `duration`
  or `hold_time` parameter. Effects that previously ran indefinitely until replaced (e.g.,
  `static color: "red"` with no duration) are no longer valid — the parser will reject them
  with a clear error message. This is a breaking change to the lighting show file format; old
  show files must be updated to include durations on all effects.

### Removed

- **Effect replacement semantics**: Effects no longer automatically kill conflicting effects on
  the same layer. Multiple effects can now coexist on the same layer simultaneously, with the
  blend mode determining how overlapping effects combine. This simplifies the mental model:
  effects are independent, finite blocks on a timeline.
- **Persistent fixture state**: The engine no longer preserves an effect's final state after it
  completes. When an effect's duration expires, its contribution to the output is gone. Dimmer
  effects no longer persist their final brightness level. This includes removal of the
  `fixture_states` store, channel locking, and the `is_permanent()` concept.

### Changed

- **Player method refactoring**: Converted several static `Player` methods (`emit_midi_event`,
  `prev_and_emit`, `next_and_emit`, `report_status`) to instance methods, reducing parameter
  passing and simplifying call sites. Playlist navigation now uses a `PlaylistDirection` enum
  instead of function pointers.
- **Consistent `parking_lot::Mutex` usage**: All `std::sync::Mutex` instances across the
  codebase have been converted to `parking_lot::Mutex` for consistency (no poisoning, simpler
  API). The only exception was already using `parking_lot::Condvar`.

### Fixed

- **WebSocket test isolation**: Playwright e2e tests now use namespace-based WebSocket routing
  (unique `wsId` per test) to prevent cross-test message contamination via the shared mock
  server.

## [0.11.2] - 2026-03-21

### Fixed

- **Trigger input stream recovery**: The trigger engine now automatically recovers
  from ALSA backend errors (e.g. POLLERR) by recreating the input stream, matching
  the existing recovery pattern used by the audio output stream. Previously, a single
  backend error would flood the logs with repeated error messages and leave the trigger
  engine non-functional.
- **Trigger input thread priority**: The trigger input callback thread is now promoted
  to real-time priority (SCHED_FIFO), matching the audio output and MIDI beat clock
  threads. This reduces scheduling jitter for trigger detection.

## [0.11.1] - 2026-03-20

### Fixed

- **Controller startup timing**: MIDI controllers (and any controller that depends on
  hardware devices) failed to start because controllers were initialized before async
  hardware discovery completed. Controllers are now started at the end of hardware
  initialization, after all devices are ready. This also affects hardware reloads —
  controllers are re-created with each reload cycle.
- **`Player::new()` returns `Arc<Player>`**: Since the player spawns async init tasks
  that require `Arc` access, `new()` now returns `Arc<Player>` directly instead of
  requiring callers to wrap it.

## [0.11.0] - 2026-03-20

### Added

- **Zero-config start**: `mtrack start mtrack.yaml` now works even when the config file doesn't
  exist. A default config is created automatically, the songs directory is created if missing,
  and the player starts idle with the web UI and gRPC available. No playlist file is required —
  the player falls back to an alphabetized all-songs playlist (which may be empty).
- **Empty profile fallback**: When no hardware profiles match the current hostname, the player
  starts with a synthetic empty profile (no audio/MIDI/DMX) instead of exiting with an error.
- **`config::Player` Default impl**: Produces a minimal config (`songs: songs`) suitable for
  bootstrapping a new installation.
- **Project directory mode**: `mtrack start` now accepts a project directory instead of a config
  file path. When given a directory, it looks for `mtrack.yaml` inside it. When given a file
  (or a path with a `.yaml`/`.yml` extension), it uses it directly for backwards compatibility.
  The default is `.` (current directory), so bare `mtrack start` works as a zero-config entry point.
- **Song upload API**: New REST endpoints for uploading track files to songs:
  - `PUT /api/songs/{name}/tracks/{filename}` — upload a single file (binary body)
  - `POST /api/songs/{name}/tracks` — upload multiple files via multipart form
  - Uploading to a new song name auto-creates the song directory and generates `song.yaml`
  - Subsequent uploads preserve existing `song.yaml` (track names, lighting config, etc.)
- **Song creation API**: `POST /api/songs/{name}` creates a new song with a user-provided
  config YAML. This allows setting track names, lighting shows, and MIDI config before
  uploading any audio files. Returns 409 Conflict if the song already exists.
- **Broader audio format support**: Song auto-discovery and track uploads now accept all
  audio formats supported by symphonia (FLAC, MP3, OGG, AAC, M4A, AIFF) in addition to WAV.
- **Lighting file uploads**: `.light` DSL files can be uploaded alongside audio and MIDI
  files. `Song::initialize()` now auto-discovers `.light` files and includes them in the
  generated `song.yaml`.
- **Hardware profile editor UI**: The web UI config page now includes a full hardware profile
  editor. Profiles can be created, edited, and deleted with dedicated sections for audio
  (device, sample rate, format, buffer size, track mappings), MIDI (device, beat clock),
  DMX (OLA host/port, universe mappings), and controllers (gRPC, OSC). Changes are saved
  with optimistic concurrency and trigger automatic hardware reinitialization.
- **Song browser UI**: A new song management page in the web UI provides:
  - Song list with create/delete
  - Song detail view with track editor (rename tracks, assign lighting shows)
  - Per-track waveform visualization
  - File upload (drag-and-drop or file picker) for audio, MIDI, and lighting files
  - Server-side file browser for importing songs from the local filesystem
  - Bulk song import from a directory
- **Non-blocking hardware initialization**: Audio, MIDI, and DMX devices are now discovered
  asynchronously in the background at startup. The player, web UI, and gRPC server become
  available immediately while hardware init retries perpetually until devices are found.
  This eliminates startup delays when hardware is slow to enumerate or temporarily
  unavailable (e.g. USB devices not yet plugged in).
- **Hardware hot-reload on profile save**: Saving a hardware profile through the config
  editor web UI now automatically reinitializes all hardware from the updated configuration.
  The old hardware is torn down and new devices are discovered asynchronously, just like at
  startup. Hardware reload is rejected during active playback (returns 409 Conflict).
- **Samples configuration UI**: The config editor now includes a Samples section for managing
  the `samples` map in the player configuration. Each sample can be configured with file path,
  output channels, output track, release behavior, retrigger mode, max voices, fade time, and
  velocity settings (ignore/scale/layers with per-layer configuration). Samples are saved with
  the same optimistic concurrency as hardware profiles.
- **Sample file upload and browse**: Sample audio files can be uploaded via drag-and-drop or
  file picker, or imported from the server filesystem using the file browser. Uploaded files
  are stored in a `samples/` directory alongside the config file. Supports WAV, FLAC, MP3,
  OGG, AAC, M4A, AIFF formats. New REST endpoints: `PUT /api/config/samples` for updating
  sample definitions, `PUT /api/samples/upload/{filename}` for uploading sample files.
- **Trigger configuration UI**: The profile editor now includes a Triggers tab for configuring
  audio and MIDI trigger inputs. Each input can be configured with device, channel, threshold,
  gain, scan/retrigger timing, velocity curve, sample assignment, and release groups. Audio
  inputs support calibration directly from the UI.
- **Lighting configuration UI**: Fixture types and venues can now be created, edited, renamed,
  and deleted directly from the web UI without a text editor. The profile editor's Lighting tab
  provides three sub-views:
  - **Fixture Types**: Visual editor for channel maps (name + DMX offset) and strobe settings
  - **Venues**: Visual editor for fixtures (type, universe, channel, tags) with fixture type
    dropdowns populated from loaded definitions
  - **Profile Settings**: Directory overrides, current venue selection, inline fixtures, and
    logical group configuration with constraint editors (AllOf, AnyOf, Prefer, MinCount,
    MaxCount, FallbackTo, AllowEmpty)
- **Lighting REST API**: Ten new endpoints for fixture type and venue CRUD:
  `GET/PUT/DELETE /api/lighting/fixture-types/{name}`,
  `GET /api/lighting/fixture-types`,
  `GET/PUT/DELETE /api/lighting/venues/{name}`,
  `GET /api/lighting/venues`. All endpoints accept an optional `?dir=` parameter for
  directory overrides. PUT endpoints accept structured JSON (converted to `.light` DSL) or
  raw DSL text, and validate by parsing before writing.
- **Tag input component**: A reusable chip-style tag editor used in venue fixture tags and
  lighting group constraints. Supports typing (Enter/comma to add), backspace to remove,
  paste with auto-split, and sanitizes input to `[a-z0-9_-]` to prevent syntax errors.
- **Profile editor tab layout**: The hardware profile editor now uses horizontal tabs
  (Audio, MIDI, DMX, Lighting, Triggers, Controllers) instead of stacked collapsible
  sections, reducing visual clutter. Each tab shows a green dot when that section is enabled.
- **Lighting timeline editor**: A DAW-style visual editor for lighting cue authoring,
  replacing the previous form-based editor. The editor is song-driven — the left panel lists
  songs, and selecting one loads its waveform and all associated `.light` files into a
  horizontal scrollable timeline. Features include:
  - Time ruler with absolute timestamps and measure/beat grid (when tempo is defined)
  - Song waveform reference track
  - Per-show cue lanes with color-coded draggable cue blocks
  - Click to select, double-click to add, drag to reposition with snap-to-grid
  - Compact single-line effect display that expands for full editing
  - Sequence editing in a dedicated modal with its own timeline
  - Legacy MIDI DMX file management (upload and import from server filesystem)
  - Zoom, fit-to-view, and beat/measure snap controls
- **Song file import API**: New `POST /api/songs/{name}/import` endpoint copies a file from
  the server filesystem into a song directory. Source paths are validated against the project
  root to prevent path traversal.
- **Song creation UI**: Songs can now be created from the web UI song browser with a name
  and optional configuration.
- **Multiple playlist support**: The player now supports multiple user-defined playlists
  stored as individual YAML files in a `playlists/` directory (default: `{config_dir}/playlists/`).
  Playlists are named after their filename stem. The `all_songs` playlist remains always
  present and auto-generated. Switching to `all_songs` is session-only (not persisted across
  restarts), acting as a temporary escape hatch. The persisted active playlist is stored in
  `mtrack.yaml` via the `active_playlist` field (defaults to `"playlist"` for backward
  compatibility). MIDI/OSC `Playlist` action returns to the persisted active playlist,
  regardless of its name.
- **Playlist REST API**: Five new endpoints for playlist CRUD:
  `GET /api/playlists` (list all with song count and active status),
  `GET /api/playlists/{name}` (songs + available songs),
  `PUT /api/playlists/{name}` (create or update),
  `DELETE /api/playlists/{name}` (delete, refuses `all_songs`),
  `POST /api/playlists/{name}/activate` (switch active playlist).
  Legacy `/api/playlist` GET/PUT endpoints remain as backward-compatible aliases.
- **Playlist editor UI**: The web UI playlist page is now a full editor with a left panel
  for browsing, creating, and deleting playlists, and a right panel for editing song order
  (reorder, add, remove) with a searchable available-songs list. Playlists can be activated
  directly from the editor.
- **Dashboard playlist selector**: The dashboard playlist card now shows a dropdown of all
  available playlists instead of a hardcoded Playlist/All Songs toggle. The available
  playlists and active playlist name are broadcast via WebSocket.
- **Timeline playback from editor**: The lighting timeline editor now supports full audio
  playback with synchronized lighting preview. Users can click the ruler to set a play
  position, then play from that point to hear audio and see lighting effects update in
  real time. Features include:
  - Full transport controls: skip to start, stop (reset), play/pause toggle, skip to end
  - Spacebar play/pause toggle, Home/End keyboard shortcuts for skip
  - Green playhead line across ruler and all show lanes during playback
  - Dashed green cursor marker showing where playback will start
  - Pause remembers playhead position for resume; Stop resets to beginning
  - Auto-save of dirty lighting files before playback starts
  - Client-side `requestAnimationFrame` interpolation for smooth playhead movement
  - Toolbar time display: green during playback, dimmed at play cursor position
- **Stage preview in timeline editor**: A compact stage visualization is displayed alongside
  the cue properties panel at the bottom of the timeline editor. Shows real-time fixture
  RGB output with glow and strobe animation, plus active effect names. Fixtures can be
  rearranged by dragging, same as the dashboard stage view.
- **`PlaySongFrom` gRPC endpoint**: New `PlaySongFrom` RPC accepts a song name and start
  time, switches to the `all_songs` playlist, navigates to the song, and begins playback.
  This enables the timeline editor to play any song from any position in a single call.
- **`Playlist::navigate_to(name)`**: New method sets the playlist position to the song
  matching the given name, returning the song if found.
- **Bulk song import**: New `POST /api/browse/bulk-import` endpoint recursively scans
  subdirectories of a given path and creates `song.yaml` in each one that contains
  audio files and doesn't already have a `song.yaml`. Nested structures (artist/album/song)
  are handled automatically. The song browser's import UI shows an "Import All
  Subdirectories" button with a results summary showing created, skipped, and failed imports.
- **Song deletion**: New `DELETE /api/songs/{name}` endpoint removes a song by deleting its
  `song.yaml`. Audio and other files are preserved. The song is automatically removed from
  any playlists that reference it. Cannot delete a song that is currently playing.
- **Nested song creation**: `POST /api/songs/{name}` now accepts paths with slashes
  (e.g. `Artist/Album/Song`), creating nested directory structures automatically.
- **Lock mode**: The player starts in locked mode by default, blocking all state-altering
  operations (song edits, playlist changes, config updates, file uploads) via a middleware
  layer. Playback controls always work. Toggle via `PUT /api/lock` or the lock icon in
  the web UI nav bar. Lock state is broadcast via WebSocket.
- **SafePath module**: Centralized path verification (`src/webui/safe_path.rs`) with
  `SafePath`, `VerifiedRoot`, and `SafePathError` types. All REST API handlers that touch
  the filesystem now use SafePath for canonicalize + starts_with containment verification,
  replacing bespoke per-handler implementations.

### Changed

- **Binary uses library crate**: `main.rs` now imports from `mtrack::` instead of
  re-declaring all modules. This eliminates double-compilation and ensures the binary
  runs the same code that tests verify.
- **Song path resolution via registry**: `put_song`, `upload_track_single`,
  `upload_tracks_multipart`, and `import_file_to_song` now look up the song's actual
  directory from the player registry before falling back to a flat `songs_path/name` join.
  This correctly handles songs in nested subdirectories.
- **Zero-config songs path**: Fresh `mtrack.yaml` files created during zero-config startup
  now default to `songs: .` (project root) instead of conditionally choosing between
  `songs` and `.`. This ensures bulk-imported songs are always discoverable.

- `Playlist::current()`, `next()`, and `prev()` now return `Option<Arc<Song>>` instead of
  `Arc<Song>`, returning `None` when the playlist is empty. All callers (player, controllers,
  web UI, TUI) handle the empty case gracefully — controllers return appropriate error statuses,
  fire-and-forget handlers skip silently, and the web UI sends minimal "no song" state.
- The `start` command no longer requires a playlist file to be specified. When absent, it falls
  back to an all-songs playlist.
- The `start` command's positional argument has been renamed from `player_path` to `path` and
  now defaults to `.` (current directory). Existing usage with a config file path continues to
  work unchanged.
- `PUT /api/songs/{name}` now locates songs by directory name rather than requiring audio files
  to be present. Songs created via `POST /api/songs/{name}` (config-only, no audio yet) can
  be updated immediately.
- The systemd service template now uses `$MTRACK_PATH` instead of `$MTRACK_CONFIG` to reflect
  the new directory-or-file semantics.
- The `Player` struct now uses a `HashMap<String, Arc<Playlist>>` internally instead of
  separate `playlist` / `all_songs` / `use_all_songs` fields. `switch_to_playlist()` accepts
  any playlist name (not just `"playlist"` or `"all_songs"`). The gRPC `SwitchToPlaylist` RPC
  accepts arbitrary playlist names — invalid names return `NOT_FOUND` instead of
  `UNIMPLEMENTED`.

- **Mutable configuration store**: A new `ConfigStore` wraps the player configuration in a
  `tokio::sync::RwLock`, enabling runtime config mutations with optimistic concurrency control
  via whole-config checksums. Mutations are persisted atomically to the YAML config file on
  every change. The store is accessible from the `Player` via `player.config_store()`.
- **Config gRPC RPCs**: Eight new RPCs on `PlayerService` for reading and mutating configuration
  at runtime: `GetConfig`, `UpdateAudio`, `UpdateMidi`, `UpdateDmx`, `UpdateControllers`,
  `AddProfile`, `UpdateProfile`, `RemoveProfile`. Stale checksums return `FAILED_PRECONDITION`.
- **Config REST endpoints**: New REST API endpoints for config mutations:
  `GET /api/config/store`, `PUT /api/config/{audio,midi,dmx,controllers}`,
  `POST /api/config/profiles`, `PUT /api/config/profiles/:index`,
  `DELETE /api/config/profiles/:index`. Stale checksums return 409 Conflict.
- **Config change notifications**: WebSocket clients receive `config_changed` messages when
  the configuration is mutated, enabling real-time UI updates without polling.
- **Config round-trip test**: A serialize/deserialize round-trip test validates that
  `config::Player` survives YAML serialization via `yaml-rust2` without data loss.
- Config store checksums use SHA-256 (via `sha2` crate) instead of hand-rolled FNV-1a for
  clarity and industry-standard collision resistance.
- `config::Player` and `config::TrackMappings` now derive `Clone`, enabling the config store
  to snapshot the full configuration.
- `config::Player` gained setter methods (`set_audio`, `set_midi`, `set_dmx`,
  `set_controllers`, `profiles_mut`) for structured config mutations.

### Fixed

- **Playback elapsed time accuracy**: `play_start_time` is now set inside `play_files`
  immediately after `clock.start()`, rather than in `play_from` before subsystem setup.
  Previously, the variable setup time (loading audio buffers, seeking, DMX timeline
  reconstruction) was included in the reported elapsed time, causing lighting and audio
  to drift apart when seeking to mid-song positions.
- **Timeline zoom stability**: Toolbar zoom (+/- buttons) now correctly anchors on the
  center of the content area, accounting for the 80px label column. Previously, each zoom
  step shifted the center by a fraction of 40px, causing compounding drift that could move
  the view by many measures when zooming deeply.
- **Timeline zoom during rapid scrolling**: Zoom operations now read `scrollLeft` directly
  from the DOM and suppress the RAF-debounced scroll handler during zoom, preventing stale
  values from corrupting the anchor point during rapid zoom-in/out.
- **Playback status reporting**: OSC broadcast and gRPC Status RPC now use
  `player.is_playing()` (join handle check) instead of `elapsed().is_some()` to determine
  playing state. This prevents a brief false "Stopped" report during the startup window
  between `play_from` returning and `clock.start()` firing.
- **Play rejected during initialization**: `play_from()` now returns an error if hardware
  hasn't finished initializing, preventing silent no-output playback.
- **PlaySongFrom playlist switch is session-only**: The editor's play-from-position switches
  to `all_songs` for the duration of playback (required for correct WebSocket state
  broadcasting) but the switch is not persisted — the user's real playlist is restored
  on restart.
- **Playhead interpolation drift cap**: Client-side playhead interpolation is capped at 2
  seconds of drift, preventing large backward jumps when the WebSocket reconnects after a
  long disconnect.
- **Deleting playing song blocked**: `DELETE /api/songs/{name}` returns 409 Conflict if the
  song is currently playing.
- **Playlist cleanup on song deletion**: When a song is deleted, all playlist YAML files are
  updated to remove the deleted song, preventing broken references on restart.
- **DSL serializer trailing commas**: The lighting DSL serializer no longer emits trailing
  commas in tempo change lists, which caused parse errors on re-read.
- **DSL serializer empty groups**: Effects with empty group names are skipped during
  serialization instead of producing invalid DSL like `": static"`.
- **DSL serializer dimmer separator**: All effect types now use comma-separated parameters.
  Previously, dimmer effects incorrectly used space separation.
- **Default effect group**: New effects created from the timeline editor default to group
  "all" instead of an empty string.
- **Upload error visibility**: MIDI upload error messages are now displayed on the MIDI tab
  (previously only shown on the Tracks tab).
- **Upload body size limit removed**: The axum default 2MB body limit is disabled for API
  routes, allowing upload of large audio files.
- **File replacement confirmation**: Uploading a file that already exists prompts for
  confirmation and shows "Replaced" instead of "Uploaded" in the success message.
- **WebSocket disconnect indicator**: The lighting editor shows a yellow warning banner when
  the WebSocket connection is lost.
- **Chase direction/pattern dropdowns**: Chase effect direction uses the correct spatial
  directions (not "forward"/"backward"), and pattern is now a dropdown instead of free text.
- **Effect group dropdown**: The effect group field is now a text input with a datalist
  populated from the venue's fixture groups, supporting both selection and free-text entry.
- **Sample upload path injection**: The sample file upload endpoint now canonicalizes the
  project root before constructing filesystem paths, preventing path traversal via crafted
  filenames.
- Web UI asset tests now discover embedded filenames dynamically instead of hardcoding
  hashed filenames that change with every Svelte build.

## [0.10.2] - 2026-03-14

### Fixed

- **Songs without MIDI freeze playback**: When a MIDI device was configured but a song had no
  MIDI file, the MIDI subsystem returned without signaling readiness, preventing the playback
  clock from starting. All subsystems (audio, DMX, MIDI) would spin indefinitely waiting for
  the clock, resulting in no audio or lighting output.

## [0.10.1] - 2026-03-11

### Fixed

- **`cargo publish` includes web UI assets**: The published crate now includes the pre-built
  Svelte frontend so that `cargo install mtrack` works without Node.js. The build script no
  longer creates files in the source tree during packaging.
- **Publish workflow builds frontend**: The GitHub Actions publish workflow now builds the
  Svelte frontend before `cargo publish`, using devbox for consistent tooling.
- **Remote client tests no longer flaky**: gRPC remote client tests now use OS-assigned
  ephemeral ports instead of the default gRPC port, so they pass even when a local mtrack
  server is running.

## [0.10.0] - 2026-03-11

### Added

- **Web UI**: A new web-based interface for controlling and monitoring mtrack from a browser.
  The web UI is always available when running `mtrack start`, served on `http://0.0.0.0:8080`
  by default. Use `--web-port` and `--web-address` to customize. Features include:
  - Real-time playback control (play/stop/next/prev) with progress bar
  - Playlist management with song selection
  - Per-track waveform visualization
  - Interactive stage view with fixture positions and real-time DMX state
  - Active effects display
  - Streaming log panel
  - REST API for config, playlist, song, and lighting file management
  - WebSocket streaming for real-time updates
  - The lighting simulator is now integrated into the web UI (replaces the previous
    `--simulator` / `--simulator-port` flags)
- **MIDI beat clock output**: mtrack can now send MIDI beat clock (24 ppqn) to synchronize
  external gear to song tempo. Enable with `beat_clock: true` in the MIDI configuration. When
  enabled, mtrack sends Start (0xFA), Timing Clock (0xF8), and Stop (0xFC) messages derived
  from the MIDI file's tempo map. Beat clock is only emitted for songs whose MIDI files contain
  explicit tempo change events — songs without a tempo map do not emit beat clock, leaving
  musicians free to control their own tempo. The beat clock runs on a dedicated real-time
  priority thread with `spin_sleep` precision and supports mid-song tempo changes and seeking
  (Continue 0xFB). Thread priority can be tuned with `MTRACK_THREAD_PRIORITY` (0–99, default
  70) or disabled with `MTRACK_DISABLE_RT_AUDIO=1`.
- **Unified playback clock**: A new `PlaybackClock` abstraction synchronizes MIDI and DMX
  timing to the audio interface's hardware sample counter, eliminating drift between subsystems
  over long songs. When no audio device is present, the clock falls back to `Instant::now()`
  (system monotonic clock) with no behavioral change. The clock is always passed through to
  MIDI and DMX regardless of audio presence.
- **Makefile**: A new Makefile provides convenient build targets for the full project
  (Rust + Svelte frontend), including `build`, `test`, `lint`, `fmt`, `check`, `dev-ui`,
  and `clean`.

### Changed

- **Replaced barrier synchronization with clock-based coordination**: Playback subsystems
  (audio, MIDI, DMX) now signal readiness via channels and wait for the `PlaybackClock` to
  start as the "go" signal, replacing the counted `Barrier` mechanism. This eliminates the
  fragile barrier count computation, removes dummy barrier threads from the DMX engine, and
  simplifies the overall synchronization model.
- **TUI is now opt-in**: The terminal UI is no longer launched automatically when stdin is a
  TTY. Use `--tui` to enable it. The `--no-tui` flag has been removed.
- **Waveform generation speedup**: Waveform peak data generation for the web UI is now
  significantly faster.

### Fixed

- **MacOS build fixes**: Resolved build issues on macOS.
- **MacOS SCHED_FIFO thread priority**: Added clamping of the thread priority to the valid
  macOS SCHED_FIFO range (15–47) so the default of 70 works on both platforms. SCHED_FIFO
  failures on macOS CoreAudio threads are now logged at debug level since these threads
  already use Mach real-time scheduling.

### Internal

- **Massive test expansion**: Comprehensive test coverage added across all modules including
  player, audio mixer, sample engine, DMX engine, MIDI, controllers (gRPC, OSC, MIDI), TUI,
  web UI, triggers, config parsing, and CLI.
- **Thread priority module**: Extracted `thread_priority` from `audio/` into a shared
  top-level module, reused by both the audio callback and MIDI beat clock threads.
- **Documentation**: Migrated README content into an mdBook documentation site for easier
  maintenance and hosting.
- **CI improvements**: cargo tarpaulin now uses a separate cache to avoid conflicts with
  regular builds.

## [0.9.2] - 2026-03-01

### Fixed

- **Buffered audio near-livelock**: Fixed a near-livelock in `BufferedSampleSource` that could
  cause audio playback to degrade to sparse blips (~3% real-time speed) while lighting continued
  normally. When the ring buffer underran, the audio callback would acquire the inner source mutex
  while holding the buffer state mutex, starving the background fill task and creating a
  self-reinforcing stall. The audio callback no longer acquires the inner source mutex; underruns
  produce brief silence while the fill task catches up. A new `is_exhausted()` trait method lets
  the mixer distinguish transient buffer underruns from true end-of-source.

## [0.9.1] - 2026-02-28

### Fixed

- **DMX universe deadlock**: Fixed an ABBA deadlock between the effects loop and universe
  threads caused by reversed lock ordering of the `target` and `rates` RwLocks in
  `approach_target()`. This could cause lighting to freeze mid-song, after which audio
  playback and lighting would no longer function until restart. The deadlock was timing-
  dependent and could occur on any song type (legacy MIDI or DSL).

- **Effects loop resilience**: The persistent effects loop is now wrapped in `catch_unwind`
  so that a panic in a single tick cannot kill the loop thread. Panics are logged and the
  loop continues on the next tick.

- **Effects loop heartbeat monitoring**: Barrier threads now monitor the effects loop via an
  atomic heartbeat counter instead of waiting indefinitely. If the heartbeat is stale for 10
  seconds, the timeline is force-finished and the song completes gracefully rather than
  hanging forever.

- **Lost condvar notifications**: `CancelHandle::notify()` now acquires the mutex before
  signaling, preventing a race where notifications could be lost between a waiter's predicate
  check and its condvar sleep.

- **Blocking mutexes in async code**: The state sampler and TUI tick now acquire
  `parking_lot::Mutex` locks via `spawn_blocking` instead of blocking the tokio runtime
  directly. The TUI log buffer was also migrated from `std::sync::Mutex` to
  `parking_lot::Mutex` for consistency with the rest of the codebase.

## [0.9.0] - 2026-02-26

### Added

- **Audio trigger input**: Piezoelectric drum triggers (or any transient audio signal) can now
  trigger sample playback via a standard audio interface input. Configure per-channel threshold,
  scan window, retrigger lockout, gain, and velocity curve (linear, logarithmic, or fixed).
  Trigger inputs can fire samples or release voice groups (e.g. cymbal choke). No MIDI hardware
  required — plug piezos directly into any cpal-supported audio interface. Advanced options
  include a high-pass filter (`highpass_freq`) to reject stage rumble and bass bleed, dynamic
  threshold decay (`dynamic_threshold_decay_ms`) that raises the threshold after a hit to reject
  ringing, and crosstalk suppression (`crosstalk_window_ms` / `crosstalk_threshold`) to prevent
  a single hit from firing multiple channels.

- **Unified trigger config with `kind` discriminator**: Audio and MIDI trigger inputs now coexist
  in a single `trigger.inputs` list using a `kind` field (`audio` or `midi`). MIDI triggers
  defined this way replace the top-level `sample_triggers` section. The `device` field is now
  optional (only required when audio inputs are present). Legacy `sample_triggers` are
  automatically converted to `kind: midi` trigger inputs at startup.

- **Trigger config in profiles**: The `trigger` section can now be placed inside a hardware
  profile, alongside `audio`, `midi`, and `dmx`. This allows different hosts to use different
  trigger configurations. Top-level `trigger` is still supported and automatically normalized
  into the profile.

- **`calibrate-triggers` CLI command**: A new `mtrack calibrate-triggers <device>` command
  measures the noise floor and hit characteristics of a connected audio input device, then
  generates a ready-to-paste YAML trigger configuration with calibrated thresholds, scan windows,
  retrigger lockout times, and optional high-pass filter settings.

- **`output_track` for samples**: Sample definitions now support an `output_track` field that
  references a track mapping name from the active hardware profile's `track_mappings`. This allows
  a single sample definition to work across different hardware profiles with different channel
  assignments. The existing `output_channels` field continues to work unchanged. If both are set,
  `output_track` takes precedence.

- **Lighting simulator**: A new web-based UI for visualizing lighting effects in real-time without
  physical DMX hardware. Start with `mtrack start --simulator` (optionally `--simulator-port`).
  The simulator shows per-fixture color/strobe state, processes layer commands, and supports
  hot-reload of `.light` DSL files during playback. When the OLA daemon is unavailable, the DMX
  engine falls back to a null client so the effects engine can still run.

- **Legacy MIDI-to-DMX integration with effect engine**: Legacy MIDI light shows now feed their
  interpolated DMX values into the DSL effect engine via a lockless atomic store
  (`LegacyDmxStore`). This allows MIDI-driven fixtures to appear in the lighting simulator and
  coexist with DSL effects on the same universes. DSL effects take priority over legacy values.

- **Fixture strobe frequency range**: Fixture type definitions now support `min_strobe_frequency`
  and `strobe_dmx_offset` fields, allowing accurate strobe DMX calculation for fixtures whose
  strobe channel starts above DMX value 0 (e.g. Astera PixelBrick: offset 7, range 0.4–25 Hz).

- **Configurable FFT resampling**: A new `resampler` option in the audio configuration allows
  choosing between `sinc` (default, high-quality sinc interpolation) and `fft` (FFT-based
  resampling, considerably faster for fixed-ratio resampling). The FFT mode can significantly
  reduce CPU usage on low-power hardware like the Raspberry Pi when source and output sample
  rates differ. Set `resampler: fft` in the audio config to enable it.

- **Terminal UI (TUI)**: When `mtrack start` is run from an interactive terminal, it now
  launches a full-screen terminal UI built with ratatui/crossterm. The TUI shows the playlist,
  now-playing status with a progress bar, real-time fixture colors from the lighting engine,
  active effects, and an inline log panel. Keyboard shortcuts provide play/stop, prev/next,
  playlist switching, and quit. When stdin is not a TTY (e.g. systemd, pipes), mtrack runs in
  headless mode as before. Use `--no-tui` to force headless mode from an interactive terminal.
  All configured controllers (gRPC, OSC, MIDI) continue to run alongside the TUI.

### Changed

- **Custom MIDI playback engine replaces nodi**: The `nodi` dependency has been removed and replaced
  with a bespoke MIDI playback engine built on `midly`. MIDI events are pre-computed into absolute-
  timestamped event streams in a single pass, with wall-clock timing via `spin_sleep` for precise
  hardware MIDI output. Legacy MIDI-to-DMX light shows are now driven from the effects loop using
  cursor-based playback rather than spawning separate threads with nodi players, reducing thread
  count and improving timing consistency.

- **Strobe DMX normalization uses period-linear interpolation**: Strobe frequency-to-DMX mapping
  now interpolates in period-space (1/frequency) rather than frequency-space, matching how most
  LED fixtures actually scale their strobe channel. This produces significantly higher DMX values
  for high strobe frequencies (e.g. 10 Hz on a PixelBrick now sends DMX 248 instead of 103).

- **Sequence tempo rescaling**: Sequences referenced from shows with different tempos now have
  their cue timing correctly rescaled from the sequence's internal BPM to the expansion-point
  tempo. Previously, sequences always played at their own BPM regardless of the calling context.

- **`note_off` renamed to `release_behavior`**: The sample configuration field `note_off` has been
  renamed to `release_behavior` to better reflect its source-agnostic purpose. The old `note_off`
  key is still accepted for backwards compatibility.

- **Legacy field warnings**: When `profiles` is present in the player config, any top-level
  `audio`, `midi`, `dmx`, `trigger`, `track_mappings`, or `sample_triggers` fields now produce
  a warning that they are being ignored, making misconfiguration easier to diagnose.

- **Shared state sampler**: Lighting fixture state and active effect information are now
  broadcast via a `watch` channel from a shared 20 Hz sampler (`state.rs`). Both the TUI and
  the lighting simulator subscribe to the same channel, replacing the simulator's previous
  dedicated polling. This reduces lock contention on the effect engine.

### Fixed

- **Looped sequence effects compounding**: Fixed a bug where effects in looped lighting sequences
  would accumulate across iterations (e.g. multiply chases compounding). Each loop iteration now
  stops the previous iteration's effects before starting its own.

- **Lighting simulator layer commands**: The lighting simulator now processes layer commands
  (clear, release, freeze, unfreeze, master) and sequence stop commands, matching the behavior of
  the player's DMX engine.

- **Seeking past layer clears**: When using play-from to seek into a song, layer `clear()`
  commands in the timeline history now correctly purge effects that were started before the clear.
  Previously, seeking would accumulate all perpetual effects from the entire history, ignoring
  intermediate clears.

- **OLA connection resilience**: The OLA client now supports automatic reconnection after
  connection failures, with backoff retry logic. A single failed DMX send no longer drops the
  entire connection. The DMX engine also avoids inadvertently starting the OLA daemon.

- **Stale lighting state between songs**: Fixed a bug where DSL songs without tempo blocks would
  inherit stale tempo maps from previous songs. Tempo maps, timelines, and legacy MIDI values are
  now properly cleared on song transitions.

- **DMX timeline completion race**: Fixed a race condition where the effects loop could mark the
  timeline as finished before the first song had set up its lighting state. The `timeline_finished`
  flag now initializes to `true` and is only reset when a song begins, preventing premature
  completion signals.

## [0.8.0] - 2026-02-20

### Added

MIDI-triggered sample playback has been added. Samples can be configured globally or per-song
with the following features:

- **Velocity handling**: Configurable velocity sensitivity with optional fixed velocity override
- **Note Off behavior**: Samples can play to completion, stop immediately, or fade out on Note Off
- **Retrigger behavior**: Polyphonic mode allows layering, cut mode stops previous instances
- **Voice limits**: Global and per-sample voice limits with oldest-voice stealing
- **Output routing**: Samples can be routed to specific output channels via track mappings
- **In-memory preloading**: Samples are decoded and cached in memory for low-latency playback

Sample triggering uses a fixed-latency scheduling system that ensures consistent trigger-to-audio
latency with zero jitter. At 256 sample buffer size (44.1kHz), latency is approximately 11.6ms
(~5.8ms scheduled delay + ~5.8ms output buffer). Cut transitions are sample-accurate - old
samples stop at exactly the same sample the new one starts, eliminating gaps.

The audio engine has been refactored for lower latency and stability:

Audio is now fully optional. mtrack can run as a pure MIDI or DMX player without any
audio device configured. This enables dedicated lighting-only or MIDI-only nodes.

A warning is displayed when playing songs that have tracks that are not configured to
be output in the current player configuration. This will not cause an error, but will be
logged so that it's easier to diagnose a misconfiguration.

Hardware profiles allow multiple complete host configurations in a single config file:

- **Unified profiles** (`profiles`): Define complete per-host configurations in a single list.
  Each profile specifies audio (optional), MIDI (optional), and DMX (optional) for one host.
  All three subsystems are optional — a profile can define any combination (e.g. MIDI-only,
  DMX-only, audio + MIDI, etc.). Subsystem presence in profile = required, absence = skipped.
- **Hostname filtering**: Each profile can optionally specify a `hostname` constraint so that
  different hosts sharing the same config file use different devices and channel mappings.
  Set the `MTRACK_HOSTNAME` environment variable to override the system hostname.
- **Per-host optionality**: All subsystems (audio, MIDI, DMX) can be required on some hosts
  (present in profile) and optional on others (absent from profile), enabling flexible
  multi-host setups such as dedicated lighting-only or MIDI-only nodes.
- **External profiles directory** (`profiles_dir`): Load profiles from individual YAML files in a
  directory instead of (or in addition to) defining them inline. Each file defines one profile.
  Files are sorted by filename for deterministic ordering. Directory profiles are prepended
  before inline profiles, making them useful for host-specific configs with inline fallbacks.
- **Backwards compatible**: Existing configs using `audio:`, `midi:`, `dmx:`, and `track_mappings:`
  are automatically normalized into a single profile at startup.

- **Direct callback mode**: The CPAL callback now calls the mixer directly, eliminating the
  intermediate ring buffer. This follows the pattern used by professional audio systems
  (ASIO, CoreAudio, JACK) for lowest possible latency.
- Lock-free voice cancellation using atomic flags
- Channel-based source addition to decouple sample engine from mixer locks
- Inline cleanup of finished sources during mixing (simpler, no separate cleanup pass)
- Bounded source channel (capacity 64) to prevent unbounded memory growth
- Precomputed channel mappings at sample load time (no allocations during trigger)
- Song playback is buffered to reduce buffer underrun.
- **Audio stress test** (`examples/audio_stress`): A standalone stress test binary for
  verifying real-time audio performance against real hardware. Sweeps buffer sizes, sample
  rates, and formats; ramps source counts; and churns source creation/destruction. Reports
  pass/fail based on callback budget headroom. Useful for validating hardware configurations
  before live use.

### Changed

- **cpal 0.15.3 to 0.17.1**: Updated for improved ALSA handling. (Breaking) Device names
  may have changed. Run `mtrack devices` to check.
- **Symphonia replaces hound**: Supports flac, ogg, vorbis, mp3, alac, aac, and anything
  else Symphonia supports, not just wav.
- **Security**: mtrack now supports running as a dedicated `mtrack` user instead of root
  via systemd, with updated service definitions and documentation.
- **Error handling**: Improved error reporting and panic aversion across the player, DMX
  engine, sample loader, and playlist handling.
- **Lighting cleanup**: A pass of cleanup on the lighting system, improving code quality
  across the effect engine, parser, timeline, and layering.

### Fixed

- **Stop during playback**: Fixed a bug where stopping too fast after playing could produce
  a hang. This is unlikely to have happened in a live scenario.
- **Clean device shutdown**: The CPAL output stream now shuts down promptly when the device
  is dropped, fixing a bug where the stream thread would block indefinitely on join.
- **Lighting bug fixes**: Fixed bugs in the lighting system discovered during cleanup.

## [0.7.0]

A major resampling bug discovered in 0.6.0 was fixed, apologies to everyone who encountered
it. 0.6.0 was pulled for this.

A new lighting engine has been added that mimics grandMA style lighting consoles. There are
multiple layers and multiple effects. It exists entirely differently from the MIDI to DMX
conversion that was written before, but it lives along side the previous functionality.
In general, I found the MIDI to DMX engine to be too cumbersome so I'm hoping this new
engine is easier to deal with. It has its own DSL as well. Feedback on all of this would be
appreciated.

The play-direct command was removed, as I think it's outlived its purpose, which was largely
for testing.

OSC commands now broadcast back to any connecting clients. Right now these clients are never
forgotten, so it's possible to DDoS mtrack, so be responsible with your network security!

## [0.6.0]

**Note**: You can now explicitly specify the sample rate, sample format, and bits per
sample for your audio device. This may be a breaking change depending on the audio files
you have been using. Please test before playing live!

Transcoding has been added to mtrack. This allows audio files and audio devices to have
mismatched sample rates and formats, making it easier to deal with files from multiple
sources. This also adds the ability to configure the target output format for an audio
device.

A new way of reading files has been added: SampleSources, which will hopefully allow us
to build different types of input sources in the future. This will make it easier to
introduce other input file types like FLAC, Ogg, MP3, etc. Along with this was a good
bit of performance tuning. The transcoding introduces increased performance requirements,
but this was reduced as much as possible.

Finally, audio is now played in a constant stream as opposed to opening up a new stream
per file. Combined with the transcoding work, this should make CPU usage very consistent.
In my testing, it seems that the biggest performance hit is from libasound's
speex_resampler_process. The rubato method is extremely efficient, so I recommend targeting
your audio device's native sample rate/format.

## [0.5.0]

Initialization of a songs directory is now easier, as mtrack can be given an `--init` flag
when using the `songs` subcommand. This will establish a baseline YAML file in each song
directory.

Live MIDI can be routed to the DMX engine. This will allow live controlling of lights through
mtrack.

The playlist can now be specified through the mtrack configuration YAML rather than specified
separately when using the start command.

Simple MIDI to DMX transformations are now supported. This allows for a simple MIDI event to
be expanded into multiple, which can then be fed into the DMX engine. This allows for things
like simple MIDI controllers to control multiple lights.

## [0.4.1]

Fix: Audio interfaces with spaces at the end can now be selected.

## [0.4.0] - Refactoring of config parsing, gRPC/OSC.

A gRPC server has been added to mtrack along with several utility subcommands that allow
for control of the player from the command line. This should be useful for creating
external player clients.

An OSC server has been added to mtrack. This will allow communication with mtrack over any
OSC protocol (UDP only at the moment). This is handy for using clients like TouchOSC to
control mtrack. This includes reporting, so that OSC clients can display information about
currently playing songs, track durations, etc.

The keyboard controller has been fixed -- it wasn't trimming off the newlines at the end
of keyboard input.

(Breaking Change) The `play` subcommand has been renamed `play-direct` so that the `play`
subcommand could be used to control the gRPC server.

(Breaking Change) mtrack no longer supports multiple song definitions in one file. This
is because mtrack has shed `serde_yaml`, which has been deprecated, and now uses `config-rs`
to parse config files, and config-rs does not support YAML documents in one file.
Other than lessening the maintenance burden, one advantage to doing this is that mtrack
can now support multiple file types. As of the time of writing, this includes:

- JSON
- TOML
- YAML
- INI
- RON
- JSON5

Note that I still personally test with YAML, so I haven't had an opportunity to exercise
all of the different file types.

## [0.3.0] - Configurable playback delays and refactoring.

Configurable playback delays have been added for audio, MIDI, and DMX playback.

DMX will now only use one OLA client instead of one per universe.

A fairly large refactor has been done to the config logic. The motivation is to
keep (most) of the instantiation of the various pieces of business logic out of
the config package while simultaneously trying to simplify the configuration of
the player and its various components.

Finally, the nodi dependency was updated. This is of interested as it has a corrected
timer, so mtrack has been updated to use it. Initial testing seems to indicate
that it works well.

## [0.2.1] - Repeatedly attempt to connect to OLA on startup.

Repeatedly attempt to connect to OLA, which should make connecting to DMX on startup
more reliable.

## [0.2.0] - Fix hard coded DMX universe.

The DMX universe was inadvertently hard coded to OLA universe 1. This
has been corrected.

## [0.1.9] - Better cancellation.

The expiration mechanism for cancellation had an unintended side effect
of preventing cancellation if one component of the song completed ahead
of time. In other words, if a MIDI file finished playing but there is
still audio to play, the song is no longer cancellable. Additionally, it
would be possible, in some circumstances, for the completion of one
aspect of a song to cancel others unexpectedly.

The "expiration" concept was introduced to allow cancellation while
still allowing a song to finish normally. This has been replaced with a
simple concept of an atomic bool that indicates whether a song component
(MIDI, DMX, or audio) has finished and, when used in combination with
the new "notify" function, will allow a cancel\_handle.wait() call to
return without an actual cancellation happening.

## [0.1.8] - Better MacOS support.

MacOS support is improved. It's not super thoroughly tested, but has been tested
against several audio interfaces.

`mtrack -V` will report the correct mtrack version.

## [0.1.7] - Fix dependencies.

Dependencies for mtrack have all been updated. This should hopefully resolve the issue
with `cargo install` not working properly.

## [0.1.6] - DMX engine with dimming support, MIDI channel exclusions.

DMX engine using OLA has been added. Contains a built in dimming engine.

Added the ability to exclude MIDI channels from MIDI playback.

## [0.1.5] - Initial DMX engine, fixed MIDI clock timing.

Initial DMX engine implemented. This is not quite ready for prime time.

Fixed the MIDI cancelable clock. Not sure what I was thinking when I implemented that.

## [0.1.4] - Track mapping update, status reporting, stopping fix.

(Breaking Change) Track mappings now support mapping to multiple channels.

Status reporting is now configurable.

Address stopping not working for songs with sparse MIDI files.

## [0.1.3] - MIDI tuning, accuracy.

MIDI playback is now more accurate and has been tuned to be more in time with audio
playback.

## [0.1.2] - Player level channel mapping, merging of channels.

Channel mappings have been removed from individual song files and will now be
maintained as part of the player configuration.

Channels can now be merged. That is, tracks can target the same output channel.

## [0.1.1] - Minor dependency update.

Removal of unneeded ringbuffer dependency.

## [0.1.0] - Initial release.

### Added

- Initial release.
