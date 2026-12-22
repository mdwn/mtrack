# Lighting Configuration

The lighting system uses a three-layer architecture:

1. **Configuration Layer**: Define logical groups with constraints in `mtrack.yaml`
2. **Venue Layer**: Tag physical fixtures with capabilities in DSL files
3. **Song Layer**: Reference `.light` DSL files in song YAML files, which use logical groups

This page is the reference for the files behind each layer. Everything on it can also be done
in the web UI's Lighting area; [First light](first-light.md) walks through it from a GDTF to a
show.

## Main Configuration (`mtrack.yaml`)

The lighting configuration lives in the hardware profile's `dmx` section, beside the universes
the machine drives. A profile is a file in `profiles_dir` (or an entry under `profiles:` in
`mtrack.yaml`); see [Hardware Profiles](../configuration/hardware-profiles.md). The
`current_venue` and `groups` are per profile, so one song repository can carry a venue per
machine. The web UI's **Lighting → Groups** page edits exactly this block.

```yaml
# profiles/01-house.yaml
kind: hardware_profile
hostname: house-pi

dmx:
  universes:
    - universe: 1
      name: light-show

  lighting:
    # Current venue selection - determines which physical fixtures to use
    current_venue: "main_stage"

    # Logical groups with role-based constraints
    groups:
      # Front wash lights - requires wash + front tags, needs 4-8 fixtures
      front_wash:
        name: "front_wash"
        constraints:
          - AllOf: ["wash", "front"]
          - MinCount: 4
          - MaxCount: 8

      # Moving head lights - accepts moving_head OR spot tags, prefers premium
      movers:
        name: "movers"
        constraints:
          - AnyOf: ["moving_head", "spot"]
          - Prefer: ["premium"]
          - MinCount: 2
          - MaxCount: 4

      # All lights - accepts any light type
      all_lights:
        name: "all_lights"
        constraints:
          - AnyOf: ["wash", "moving_head", "spot", "strobe", "beam"]
          - MinCount: 1

    # Where fixture types and venues are read from. Optional: these are
    # the defaults, so a new project needs no `directories` at all.
    directories:
      fixture_types: "lighting/fixture_types"
      venues: "lighting/venues"
```

A group's `name` is required, and shows target the map key (`front_wash:`), so give both the
same name. The constraint types are listed in the [overview](overview.md#constraint-types).

Fixtures are patched in venue files, never in the configuration. A profile that still carries
an inline `fixtures:` map under `lighting` (`emergency_light: "Emergency @ 1:500"`) is refused
at load with `dmx.lighting.fixtures is no longer supported: fixtures are patched in venue files
— run `mtrack migrate --apply` to move these into one`. That command writes them to
`lighting/venues/inline_migrated.venue` (`inline_migrated_2`, and so on, when taken) and removes
the map; make that venue current or copy its lines into your own (see the
[command-line reference](../reference/cli.md#mtrack-migrate)).

### Layers

Effects are drawn on layers, and a higher layer draws over a lower. The layers are the
profile's `dmx.lighting.layers`, a list of names from the bottom up:

```yaml
dmx:
  lighting:
    layers: [background, midground, foreground, accents, blinders]
```

Left out, it is `[background, midground, foreground]`, so a project that never mentions layers
behaves as it always has (and a save does not add the key). The names are identifiers (a letter or
`_`, then letters, digits, `_` or `-`), unique, between one and sixteen of them; a list that is
not one is refused when the config loads. An effect that names no layer runs on the bottom one.

A show names a layer with `layer: accents`, and `clear`, `freeze`, `unfreeze` and `master` take
the same names (`clear(layer: blinders)`). A show that names a layer the player does not have
fails to load, and the error says which layer, where in the file, and the layers the player has.
The same files on a player with other layers fail the same way, so a project shared between rigs
needs the layers its shows use on each.

A change to `layers` is taken up when the config is saved: the engine and the songs' shows are
loaded again against the new list. The web UI's Groups page edits the list (add, rename, reorder
and remove, top layer first). **A save that removes or renames a layer some show uses is
refused**, naming those shows, from every surface that saves the config: the web UI, gRPC and MCP,
and whether it edits the layer list, a profile's DMX section, or adds, removes or deletes a
profile. Each host the config names is checked, and any other host, since the shows are the same
on every one. Reordering and adding layers are always allowed; a reordered list changes which layer
draws over which. The timeline draws one lane for each layer, top layer on
top, labelled by name, and an effect's layer is a dropdown of the player's layers.

### The universe must exist in olad

olad drops streamed frames for a universe that has no port patched to it, silently: `ola_uni_info`
listing nothing means mtrack's frames are going nowhere, however healthy the connection looks.
Patch your output port to each universe the profile drives (`ola_patch -d <device> -p <port> -u
1`, or the olad web UI) before expecting light.

mtrack checks this for you: at startup and on every config reload it asks olad's web server
(port 9090 by default, `dmx.ola_http_port`) about each universe under `dmx.universes`, and warns
for any that has no output port patched. The check runs off the output path and never delays or
blocks DMX; if olad's web server is unreachable, it is skipped silently.

To check a single light end to end — address, mode, cable — use **Test this fixture** on the
fixture's page in the web UI ([Testing a fixture](web-ui.md#testing-a-fixture)): it
sends to the fixture through the running engine and lists the olad checks above first when nothing
lights.

![Test this fixture, live, with the line saying what mtrack is sending and the checks to make
when nothing lights](../images/lighting-fixture-test.png)

### Where the lighting files live

A project's fixture types are read from `lighting/fixture_types/` and its venues from
`lighting/venues/` (both relative to the directory holding `mtrack.yaml`), and every GDTF in
`lighting/library/` is a fixture type too. These are the defaults: a new project needs no
`directories` setting, and the web UI's Lighting area saves to the same places. `directories`
moves them — `fixture_types`, `venues`, or both; one you do not name stays at its default. A
default directory that does not exist is simply empty. The engine, the web UI, MCP and the
`import-gdtf`, `import-mvr` and `export-mvr` commands all read and write the same directories:
those of the profile this host runs. The commands take `--fixture-types-dir` (and, for the MVR
commands, `--venues-dir`) to work elsewhere.
Every file in those directories is loaded, so keep unrelated files out of them.

## Fixture Type Definitions (`lighting/fixture_types/`)

A fixture type says which channels a fixture has. It is one of three things: a manufacturer's
GDTF archive ([GDTF fixture types](#gdtf-fixture-types), the preferred source), a
**channel-map type** written by hand in a `.light` file, or a **rich type** written by hand in a
`.fixture` file ([Rich channel definitions](#rich-channel-definitions-fixture)). Channel-map
types look like this:

```light
# RGBW Par Can fixture type definition
fixture_type "RGBW_Par" {
  channel_map: {
    "dimmer": 1,
    "red": 2,
    "green": 3,
    "blue": 4
  }
}

# A plain strobe: one strobe channel at 0.4-25 Hz, variable from DMX 7 up
fixture_type "Strobe" {
  channel_map: {
    "strobe": 1,
    "dimmer": 2
  }
  max_strobe_frequency: 25.0
  min_strobe_frequency: 0.4
  strobe_dmx_offset: 7
}

# RGB + Strobe fixture written by hand (the Astera PixelBrick's 4-channel RGBS
# mode); with the manufacturer's GDTF, import that instead (below)
fixture_type "Astera-PixelBrick" {
  channel_map: {
    "red": 1,
    "green": 2,
    "blue": 3,
    "strobe": 4
  }
  max_strobe_frequency: 25.0
  min_strobe_frequency: 0.4
  strobe_dmx_offset: 7
}

# Moving Head fixture type definition
fixture_type "MovingHead" {
  channel_map: {
    "dimmer": 1,
    "pan": 2,
    "pan_fine": 3,
    "tilt": 4,
    "tilt_fine": 5,
    "color_wheel": 6,
    "gobo_wheel": 7,
    "gobo_rotation": 8,
    "focus": 9,
    "zoom": 10,
    "iris": 11,
    "frost": 12,
    "prism": 13,
    "effects": 14,
    "strobe": 15,
    "control": 16
  }
}
```

**What a fixture type's body may hold:**

| Statement | Where | What it says |
|---|---|---|
| `channel_map: { "red": 1, … }` | channel-map (`.light`) types | The channels, by name and 1-based offset |
| `max_strobe_frequency`, `min_strobe_frequency`, `strobe_dmx_offset` | channel-map (`.light`) types | The strobe range ([below](#strobe-curve-strobe_curve)) |
| `channel "…" @ N …`, `cell "…" { … }` | rich (`.fixture`) types | Channels in full, and pixel cells ([Rich channel definitions](#rich-channel-definitions-fixture)) |
| `movement { max_pan_speed: …deg/s max_tilt_speed: …deg/s }` | any type, and a GDTF fixture's record | How fast a mover may be driven |
| `strobe_curve: period \| linear \| declared` | any type, and a GDTF fixture's record | How a strobe rate becomes DMX ([Strobe curve](#strobe-curve-strobe_curve)) |
| `channels: N`, `special_cases: […]` | channel-map (`.light`) types | Accepted and ignored: the map decides the channels. The web UI writes `channels:` as the map's count when it saves a type. |

A fixture type has no `mode`: a hand-written type has one set of channels, and a GDTF fixture
has all of its archive's modes, one of which each venue fixture names.

### GDTF fixture types

Instead of hand-transcribing a channel map from a manual, use the
manufacturer's [GDTF](https://gdtf-share.com/) file — most manufacturers
publish them. A `.gdtf` in `lighting/library/` **is** a fixture type: nothing
else needs writing. It is named from the fixture name inside the archive
(characters a name cannot carry are dropped, so `PB15 <Pixel> Brick` becomes
`PB15 Pixel Brick`). Whichever DMX mode a venue fixture uses, mtrack reads that
mode's channels from the archive into the same model a hand-written type
produces, so a show drives both alike. There is no translation step: you never
write or see a channel map for a GDTF fixture.

The import command copies the file there and checks it has modes mtrack can
drive:

```sh
mtrack import-gdtf downloaded.gdtf --list-modes     # the modes and footprints; writes nothing
mtrack import-gdtf downloaded.gdtf                  # copy it into lighting/library/
mtrack import-gdtf downloaded.gdtf --name "House Brick"   # under a name of your own
```

Importing a file whose bytes are already in the library changes nothing and
says so. A different file under a file name the library already has is
refused — rename your copy and import it again. Copying a `.gdtf` into
`lighting/library/` by hand is an import too.

A GDTF type is the whole fixture: every mode of its archive. Each venue
fixture of it states its own mode, directly after the type:

```light
venue "house" {
  fixture "Brick1" "PB15 PixelBrick" mode "8: RGBS" @ 1:1
  fixture "Brick8" "PB15 PixelBrick" mode "9: RGBWS" @ 1:29
}
```

A mode is matched as the archive spells it; a spelling that differs only in
case, spaces or punctuation loads with a warning to correct it. Three things
stop a venue loading, each reported with the fixture, the type and the file:

- a fixture of a GDTF type with no `mode` (the error lists the archive's
  modes to choose from);
- a `mode` the archive does not have;
- a `mode` on a fixture of a hand-written (non-GDTF) type, which has no modes.

Because a fixture's footprint follows its mode, the loader also warns when
two fixtures are patched over part of each other's addresses, or a fixture
runs past address 512. Fixtures patched to exactly the same addresses are a
gang (two pars on one address, say) and are not warned about.

**The record.** What the GDTF does not say — a name other than its own, a
mover's measured speed limits, a strobe curve its unit does not follow
([Strobe curve](#strobe-curve-strobe_curve)) — is kept in a small `.fixture` file in the
fixture types directory, which mtrack writes the first time you set one
(`import-gdtf --name`, or the web UI's fixture page):

```light
# lighting/fixture_types/house_brick.fixture
fixture_type "House Brick"
  from gdtf("lighting/library/pb15.gdtf")
{
  movement { max_pan_speed: 240deg/s }
}
```

A record names its archive and nothing else from it: no mode, no channels.
An archive with a record is that one fixture type, under the record's name.
A record may point at an archive anywhere inside the project, not only the
library. A record that names a mode on its `from gdtf(...)` line is refused;
the error says to remove the mode there and put `mode "…"` on each venue
fixture that uses the type.

**Two archives with one fixture name.** When two library files carry the
same fixture name, the file whose name sorts first keeps it and the other
becomes `Name (file stem)`; the load warns and readiness lists it, so you
can rename either. An archive whose name a record or a hand-written type
already has takes `Name (file stem)` the same way. When the import itself
brings the second one, it writes a record pinning the newcomer's name, so
adding a file later never renames a fixture your venues already use. A
library file that is not a readable GDTF is reported by file name in the
fixture types list, readiness and the log, and stops nothing else.

The web UI's Lighting → Fixture types page imports a file in one step.
Deleting a GDTF fixture there removes its record and, when no other record
uses it, its archive.

Notes:

- The GDTF archive is part of your project (`lighting/library/`) — commit
  it. Expansions live in `lighting/.cache/`, which is rebuildable and should
  be gitignored. Beside them, `lighting/.cache/assets/` holds what the 3D
  stage view draws: the archive's meshes and thumbnail, and a rig model per
  mode (the fixture's yoke, head, beams and pixel cells with their
  transforms), written the first time a mode expands. `lighting/.cache/`
  also keeps an index of the library's fixture names, so a load does not
  open every archive.
- A GDTF fixture's channels come from the GDTF; a record carries only
  overrides. Anything mtrack cannot drive in a mode (wheels, some pixel/matrix
  modes) is skipped or refused with a clear message, and the fixture page
  lists such a mode greyed with the reason.
- `.fixture` and `.light` fixture files load side by side.
- How colour reaches a fixture depends on how it mixes. RGB(W) fixtures take
  a show's colours directly. A mover with CMY flags — `cyan`, `magenta` and
  `yellow`, which is how GDTF's `ColorSub_C/M/Y` import — takes the same
  colours as their complement: `color: "red"` opens cyan fully and closes
  magenta and yellow. Every colour is the same colour on both: each flag is
  the exact complement of the byte an RGB fixture is sent (pink, 255, 192,
  203, is cyan 0, magenta 63, yellow 52), and a primary a cue does not name
  is none of it, as on an RGB fixture, so `red: 100%` alone is red. A show
  that sets the flags itself (`cyan: 40%`) drives them as written. Its state (the stage views, MCP `evaluate_show` and
  `get_fixture_state`) shows those flags as the head is sent them, not the
  red, green and blue a show named. A fixture with both red, green and blue
  and cyan, magenta and yellow mixes additively: each is a colour of its own.
  A colour wheel is not driven by `color:`, a colour
  cycle or a rainbow: those leave a wheel-only fixture white, lint says so,
  and Stage 3D draws it white. Choose a wheel slot with a `static` naming
  the channel (`color1: 40%`), at a level inside the slot's DMX range from
  the fixture's manual.
- Patch by the footprint the mode listing gives. It counts every copy of a
  repeated section: the PB15's `16: Effect Mode RGB` repeats one pixel's three
  colour channels four times over, so it lists `21 channels, footprint 21`, and
  the next fixture goes at least 21 addresses on.
- When sections that differ repeat an attribute, the fixture's own `dimmer`
  and `strobe` are the ones nearest the root of its geometry — the master on
  the head, yoke or base — and the others keep a section-suffixed name. On a
  Robe Spiider, `dimmer` is the master and the background ring's is
  `dimmer:background`, so a show's `dimmer: 80%` lights the beam. Other
  attributes keep the first section's channel as the fixture's. Nothing
  drives a suffixed channel unless a `static` names it, quoted:

  ```light
  spiiders: static color: "blue", dimmer: 100%, "dimmer:background": 40%, duration: 30s
  ```

  The import report lists every suffixed name.
- When a GDTF's identical sections (a pixel bar's segments, a batten's
  cells) gang to one channel, mtrack also records them as cells —
  their own channels and a transform-derived offset — the same shape a
  hand-written `.fixture` cell block (below) produces. Any sections of one
  fixture that carry exactly the same attributes are treated as cells of one
  pixel array, wherever they sit in its geometry. A section a GDTF template
  instantiates through a `GeometryReference` takes the reference's name
  (`P3 Zone2`, or `Head2/P3` when references nest), which is also the name
  the 3D view gives its lens.
- On a hardened deployment (`mtrack systemd` with `ProtectSystem=strict`),
  `lighting/.cache/` must be writable — pass your project directory (or at
  least the cache path) to `mtrack systemd` so it lands in
  `ReadWritePaths=`. GDTF fixtures cannot load on a fully read-only
  filesystem, since the cache is rebuilt rather than committed.

**Strobe frequency range:**

A hand-written type with a dedicated strobe channel states its frequency range and where the
variable strobe starts:

| Field | Default | Description |
|-------|---------|-------------|
| `max_strobe_frequency` | 20.0 | Maximum strobe frequency in Hz |
| `min_strobe_frequency` | 0.0 | Minimum strobe frequency in Hz |
| `strobe_dmx_offset` | 0 | First DMX value where variable strobe begins (values below this are typically "off" or reserved) |

A rich `.fixture` type and a GDTF say the same with the strobe channel's `strobe` function
(`function "strobe" 7..255 0.4hz..25hz`).

#### Strobe curve (`strobe_curve`)

The range says which rates a fixture can strobe at; the **strobe curve** says how a rate in
between becomes a DMX value. Fixtures differ, and the file cannot always be trusted to say, so
it is a setting of the fixture type:

| `strobe_curve` | A rate becomes… | 10 Hz on 0.4–25 Hz over DMX 7–255 |
|---|---|---|
| `period` | linear in the flash *period* (1/Hz) across the range | 248 |
| `linear` | linear in Hz across the range | 104 |
| `declared` | what the GDTF's strobe function declares: its own table of steps (ChannelSets), linear inside each; linear in Hz when it has only its two endpoints | 104 here (two endpoints) |

`declared` reads a table the way GDTF writes it: each step runs from its `DMXFrom` to the next
step's `DMXFrom − 1` over its `PhysicalFrom`..`PhysicalTo` (a step with no `PhysicalTo` holds
its `PhysicalFrom`). A rate is sent in the first step, in DMX order, whose range holds it; a
rate in a gap between steps, or past either end, goes to the nearest end of a step. Robe's
files, for example, give their strobe a 10–12 step table that is far from linear.

**The default** follows the GDTF spec: a fixture from a GDTF is `declared` unless its record
says otherwise. A hand-written type declares no curve and stays `period`, as mtrack always
drove them.

**Choosing.** Most fixtures should be left alone. Two endpoints in a GDTF usually mean the
manufacturer did not measure the curve, only stated the range; if a fixture strobes at the wrong
rate, test it at 2 Hz (it should flash twice a second) and try the other curves. A fixture known
to run on a period curve needs it said: the **Astera PixelBrick** is period-linear — at 10 Hz it
must get 248, where its GDTF's linear declaration gives 104 — so set **Strobe curve** to
*Period* on its fixture page (under **Your settings for this fixture**; see
[Fixture types](web-ui.md#fixture-types)), which writes it into the record:

```light
fixture_type "PB15 PixelBrick"
  from gdtf("lighting/library/pb15.gdtf")
{
  strobe_curve: period
}
```

In a hand-written `.light` or `.fixture` type, the same statement goes in the body
(`strobe_curve: linear`). It changes nothing about which channels the fixture has, and it is
not written into a GDTF or MVR that mtrack exports.

### Rich channel definitions (`*.fixture`)

When a fixture has no GDTF — the manual is all you have — a `.fixture` file can describe
its channels in full: the fine byte of a 16-bit channel, the physical range a channel
covers, and the functions a channel is divided into. This is what a `move` resolves degrees
through, and what makes a slow sweep smooth on a 16-bit mover.

```light
# lighting/fixture_types/cheap_mover.fixture
fixture_type "Cheap Mover" {
  channel "pan"    @ 1 fine 2 range -270deg..270deg
  channel "tilt"   @ 3 fine 4 range -135deg..135deg
  channel "dimmer" @ 5
  channel "strobe" @ 6 {
    function "open"   0..15
    function "strobe" 16..255 0.5hz..20hz
  }
  channel "red"    @ 7
  channel "green"  @ 8
  channel "blue"   @ 9
  movement { max_pan_speed: 240deg/s }
}
```

One `channel` line per channel: the name, `@` the 1-based offset, then optionally `fine`
with the fine byte's offset, `range` with the physical span the whole channel covers, and a
block of `function` lines each naming a DMX sub-range and, where it maps to something
physical, that span. Units are part of the value: `deg` for angles, `hz` for strobe rates.
A rich type uses `channel` lines only: a `channel_map`, or the channel-map form's strobe
fields (`max_strobe_frequency`, `min_strobe_frequency`, `strobe_dmx_offset`), in the same
type is a parse error — the strobe function on the channel carries the same facts.

The rich form lives in `.fixture` files only. A `.light` file that uses `channel` lines is
refused by the loader with "rich channel syntax belongs in a .fixture file", and the web UI
refuses to save it into one. The web UI lists both kinds of file: a channel-map `.light` type
opens in the channel-map form, while a `.fixture` type — rich or a GDTF record — opens as the
text of its file, since neither fits a channel map. A new type is created as either, and
**Edit as text** on a `.light` type opens its file and offers to save it back as a `.fixture`
— the path from the channel-map form to the rich one. In text mode the type's name is the one
the definition declares, and the archive a record points at must exist inside the project, or
the save is refused where the text can still be fixed.

**Cells:** a pixel fixture — an LED batten with several individually-colored
segments, a pixel mover's ring — can describe each segment as a `cell`
block, with its own channels and where it sits in the fixture's frame
(meters, the same axes a venue's fixture transform uses):

```light
fixture_type "Pixel Bar" {
  channel "dimmer" @ 1
  cell "1" at (-0.3, 0, 0) {
    channel "red" @ 2
    channel "green" @ 3
    channel "blue" @ 4
  }
  cell "2" at (0, 0, 0) {
    channel "red" @ 5
    channel "green" @ 6
    channel "blue" @ 7
  }
  cell "3" at (0.3, 0, 0) {
    channel "red" @ 8
    channel "green" @ 9
    channel "blue" @ 10
  }
}
```

Every cell must carry the same channel names. The fixture-level channels a
show already understands (`red`, `green`, `blue` above) are derived, not
written separately: they are the first cell's, and every other cell's same
channel mirrors it, so a show that never mentions cells still sees one
color across the whole fixture. A show that wants to run something across
the cells instead says `per: cell` on the effect (`bars: chase pattern:
linear, per: cell, duration: 10s`); see [Effects: Common Effect
Parameters](effects.md#common-effect-parameters).

### From an Open Fixture Library definition

The [Open Fixture Library](https://open-fixture-library.org/) (OFL) describes thousands of
fixtures at the level a manual does — channels, what each does, a few physical facts — under
the MIT licence. It cannot produce a GDTF (GDTF is a format it imports, not one it exports),
so an OFL fixture comes into mtrack the way a manual does: as a hand-written `.fixture`.
The translation is mechanical, and an agent working through mtrack's MCP tools can do it
from OFL's JSON export, at `https://open-fixture-library.org/<manufacturer>/<fixture>.json`.
mtrack has no OFL importer of its own, and does not want one: the output is no richer than
the file you would write, and where a manufacturer GDTF exists it is the better source.

The mapping, from an OFL `mode` and its `availableChannels`:

| OFL capability                                              | mtrack channel                                    |
| ----------------------------------------------------------- | ------------------------------------------------- |
| `Intensity`                                                 | `dimmer`                                          |
| `ColorIntensity` with `color` Red / Green / Blue / White    | `red` / `green` / `blue` / `white`                |
| … Amber / UV / Warm White / Cold White                      | `amber` / `uv` / `warm_white` / `cool_white`      |
| `Pan`, `Tilt` (`angleStart`..`angleEnd`)                    | `pan`, `tilt` with `range <start>deg..<end>deg`   |
| `ShutterStrobe` capabilities over `dmxRange`s               | `strobe` with a `function` per range: `open`, `closed`, `strobe a..b <speed>hz..<speed>hz` |
| `ColorTemperature`                                          | `ct`                                              |
| `Zoom`, `Focus`, `Iris`, `Prism`, `Frost`, `Effect`         | `zoom`, `focus`, `iris`, `prism`, `frost`, `effects` |
| `WheelSlot` / `WheelRotation` on a gobo or colour wheel     | `gobo` (or a name of your own), one `function` per slot |
| `NoFunction`, `Maintenance`                                 | leave out, or a name of your own                  |
| a channel listed in `fineChannelAliases`                    | `fine <offset>` on its coarse channel             |
| `matrix` pixels with `templateChannels`                     | one `cell` block per pixel, its offset from `physical.dimensions` and the matrix layout |

Anything else keeps a name of your own. Offsets are the channel's 1-based position in the
mode's `channels` list. For example, OFL's Chauvet SlimPAR Pro H USB in its 6-channel mode
lists `Red, Green, Blue, Amber, White, UV`, each a `ColorIntensity`, so:

```light
# lighting/fixture_types/slimpar_pro_h.fixture
fixture_type "SlimPAR Pro H USB" {
  channel "red"   @ 1
  channel "green" @ 2
  channel "blue"  @ 3
  channel "amber" @ 4
  channel "white" @ 5
  channel "uv"    @ 6
}
```

OFL's `physical` block (dimensions, beam angle, lumens) has no home in a `.fixture`, which
carries only what a show needs; the 3D view draws such a type as a stand-in.

## Venue Definitions (`lighting/venues/`)

```light
# Main Stage venue definition
venue "main_stage" {
  # Front wash lights
  fixture "Wash1" RGBW_Par @ 1:1 tags ["wash", "front", "rgb", "premium"]
  fixture "Wash2" RGBW_Par @ 1:7 tags ["wash", "front", "rgb", "premium"]
  fixture "Wash3" RGBW_Par @ 1:13 tags ["wash", "front", "rgb"]
  fixture "Wash4" RGBW_Par @ 1:19 tags ["wash", "front", "rgb"]

  # Moving head lights
  fixture "Mover1" MovingHead @ 1:37 tags ["moving_head", "spot", "premium"]
  fixture "Mover2" MovingHead @ 1:53 tags ["moving_head", "spot", "premium"]
  fixture "Mover3" MovingHead @ 1:69 tags ["moving_head", "spot"]

  # Strobe lights
  fixture "Strobe1" Strobe @ 1:85 tags ["strobe", "front"]
  fixture "Strobe2" Strobe @ 1:87 tags ["strobe", "back"]
}

# Small Club venue definition (same logical groups work!)
venue "small_club" {
  # Limited front wash (only 2 fixtures)
  fixture "Wash1" RGBW_Par @ 1:1 tags ["wash", "front", "rgb"]
  fixture "Wash2" RGBW_Par @ 1:7 tags ["wash", "front", "rgb"]

  # Single moving head
  fixture "Mover1" MovingHead @ 1:13 tags ["moving_head", "spot", "premium"]

  # Single strobe
  fixture "Strobe1" Strobe @ 1:29 tags ["strobe", "front"]
}
```

**A fixture line**, in full:

```text
fixture "<name>" <type> [mode "<mode>"] @ <universe>:<address> [tags [...]] [position (x, y, z)] [rotation (x, y, z)] [beam_angle <degrees>]
```

- `<type>` is a fixture type's name, quoted when it has spaces (`"PB15 PixelBrick"`).
- `mode` is required for a fixture of a GDTF type and refused for a hand-written one; see
  [GDTF fixture types](#gdtf-fixture-types).
- `@ <universe>:<address>` is the fixture's first DMX address; the mode (or the hand-written
  type) decides how many follow.
- `tags`, `position`, `rotation` and `beam_angle` may come in any order. Tags are what shows
  reach the fixture by; the other three are described under
  [Venue files with positions](#venue-files-with-positions-venue).

**Multiple universes:**

Fixtures may be patched on any universe (`@ universe:address`), and a single
venue may span several. Shows never reference universes — they target logical
groups — so the same show drives a one-universe rig and a four-universe house
patch alike. Every universe a venue references must have an output configured
under `dmx.universes` in the active profile; fixtures patched on an
unconfigured universe are reported at venue registration (and again, once, if
a show drives them) and will not light.

```light
venue "warehouse" {
  fixture "Wash1" RGBW_Par @ 1:1 tags ["wash", "front"]
  fixture "Wash3" RGBW_Par @ 2:1 tags ["wash", "back"]
}
```

### When a venue does not load

A venue loads whole or not at all. If one fixture cannot be driven — its type
is missing or did not load, it names a mode its archive does not have, it
names a mode on a hand-written type, or it is of a GDTF type and names no
mode — the whole venue fails and **no fixture lights**, rather than a rig
with a hole in it. That is also what the next restart would give, so a venue
edit that breaks it takes the running rig dark at once instead of at the next
boot.

It is hard to miss: the log says it once at `error` level, the status the
web UI watches (the `hardware` event of the gRPC `Watch` stream)
reports `hardware.lighting_venue` as `failed` with the fixture and the reason,
the web UI shows a red banner on every page and turns the health dot red, the
Lighting Overview puts it first, and any save that leaves the current venue
failing (in the web UI or through MCP) says so with the reason. The rig stays
dark until the venue file is fixed; the save that fixes it brings the
fixtures back.

### Venue files with positions (`*.venue`)

A venue can also say where its fixtures hang and name the points on stage a
show may aim at. Files using this syntax take the `.venue` extension and load
beside `.light` venues as peers.

```light
# lighting/venues/kellys_basement.venue
venue "kellys-basement" {
  # Coordinates: meters, right-handed Z-up, origin downstage-center on the
  # deck, +x stage-left, +y upstage. Rotation: the mounting as GDTF models
  # it, degrees about X, Y, Z in order.
  fixture "Spot1" MovingHead @ 1:1 tags ["spot", "rear"]
    position (-2.0, 3.5, 4.2) rotation (0, 0, 180)   # hung, facing downstage
  fixture "Wash1" RGBW_Par @ 1:40 tags ["wash", "front"]
    position (1.5, 0.5, 3.0) rotation (30, 0, 0)     # tipped 30° upstage

  # Named stage points — the positional analog of tags.
  focus "drummer" (0.0, 2.8, 1.4)
  focus "center-stage" (0.0, 1.5, 1.7)
}
```

A venue fixture's `mode "…"` is read in either kind of venue file, but the
web UI saves a venue whose fixtures name a mode as a `.venue` file (moving a
`.light` venue there on the first such save), as it does for a position.

Position and rotation are optional per fixture, and a venue without them
still plays; it just cannot resolve positional effects or draw a meaningful
stage plot.

A fixture line may also state `beam_angle`, the beam angle in degrees that unit
really has on stage, for when a diffuser or filter fitted to it makes it wider
than its fixture type says:

```light
  fixture "Brick1" "PB15 PixelBrick" mode "9: RGBWS" @ 1:29 tags ["wash"] position (1, 0.5, 0.1) rotation (120, 0, 0) beam_angle 60
```

It is a plain number, greater than 0 and at most 180, and it follows `tags`,
`position` and `rotation` in any order. Without it the fixture is drawn with its
type's own angle. It only changes how the fixture is drawn in the web UI's 3D
view; it never changes the DMX, a show, a group or where a fixture points. An
MVR export does not carry it, because MVR has no place for it, and a
re-import keeps the value on every fixture that survives it, without asking you
to choose to keep it. Like a position, it makes a venue a `.venue` file.

#### Mounting and pose convention

`rotation` is the mounting exactly as [GDTF](https://gdtf.eu/) and MVR model it, which is
why an imported MVR's rotations come through unchanged. Three rules cover all of it:

- **Rest — `pan 0`, `tilt 0` — is the mounting frame's −Z: straight down.** That is where a
  fixture with no `rotation` points, static fixtures included — an unrotated PAR points at
  the deck, as its GDTF says.
- **Positive pan is a right-hand rotation about +Z:** counter-clockwise seen from above.
- **Positive tilt is a right-hand rotation about +X:** it swings the beam from −Z toward
  +Y, upstage.

![A hung moving head at rest, with the pan and tilt directions marked](../images/mounting-convention.svg)

The rotation is degrees about X, Y and Z applied in that order, and it applies outside the
pan and tilt joints, so a fixture's beam direction is `R · Rz(pan) · Rx(tilt) · (0, 0, −1)`.
Three mountings are worth memorizing:

- A mover hung from a truss facing downstage is `rotation (0, 0, 180)` — what an MVR
  import writes for a hung head, and what makes `move pan: 0deg, tilt: 90deg` throw at the
  audience.
- A mover standing on the deck is `rotation (180, 0, 0)`.
- A PAR on a downstage pipe tipped to throw 30° upstage is `rotation (30, 0, 0)`:
  `Rx(30°)` takes the rest beam `(0, 0, −1)` to `(0, sin 30°, −cos 30°)`, up off the deck
  and upstage.

**Aiming a fixed fixture at a point.** A fixture with no pan or tilt points only where its
mounting sends it, so aiming it is choosing a rotation. Turn the direction to the target into
a unit vector `d` (target minus position, divided by its length). Then

- tip about X by `a = acos(−d.z)`: 0° keeps the rest direction straight down, 90° is level,
  more than 90° points up off the deck;
- turn about Z by `b = atan2(−d.x, d.y)`;

and the mounting is `rotation (a, 0, b)`. For a brick on the deck at `(0.09, −0.1, 0)` aimed at
head height mid-stage, `(0.7, 1.9, 1.5)`: `d = (0.237, 0.778, 0.583)`, so `a = 125.7°` and
`b = −17.0°`.

```light
venue "house" {
  fixture "Brick4" "PB15 PixelBrick" mode "8: RGBS" @ 1:13 position (0.09, -0.1, 0) rotation (125.7, 0, -17)
  focus "center" (0.7, 1.9, 1.5)
}
```

The web UI's [Venues page](web-ui.md#venues) does this for you: select fixtures on
the plot and **Aim** writes the rotation, either facing a direction with a tilt up from the
floor (`(90 + tilt, 0, bearing)`, where bearing −90 faces +x, 0 faces +y, 90 faces −x and 180
faces −y) or at a focus point using the formulas above. Its **Arrange** tools align, space and
mirror the positions. The tools write exactly the numbers on this page, so the formulas remain
the way to check, or hand-write, what they produce.

Name the point as a focus point, as here: [`export-mvr`](#importing-a-venues-mvr) then links
each fixed fixture aimed at it, which pre-viz tools need to show it aimed. A GDTF fixture whose
manufacturer models the lens pitched off −Z will not point along this rotation; Stage 3D shows
where it actually points.

A fixture type imported from a GDTF is aimed through its own geometry: the rig's yoke and
head axes and the lens's rest angle, read from the file, so a fixture whose manufacturer
models the yoke yawed or the lens pitched (the Ayrton MagicDot SX yaws its yoke 90°) is
still aimed where the focus point is. The beam is aimed from the lens, which the geometry
puts a head's length from the mounting point and which moves with the pose, not from the
mounting point itself. The log says so at load
(`Aiming through the rig's geometry`), and says when a geometry cannot be followed and the
plain convention stands in.

The same degrees go on the wire. A `.fixture` file's pan and tilt `range` is in these
degrees too, so a hand-written mover carrying its datasheet's `tilt -135deg..135deg`
behaves like its GDTF would.

#### Importing a venue's MVR

Venues and pre-viz tools exchange rigs as [MVR](https://gdtf.eu/mvr/) files:
a patch list with the referenced GDTF archives embedded. `mtrack import-mvr`
seeds a `.venue` from one, copying every embedded GDTF into the library on
the way (each is a fixture type, as above):

```sh
mtrack import-mvr kellys.mvr                          # report only, nothing written
mtrack import-mvr kellys.mvr --origin 0,-3500,0 --write
```

An MVR's origin is wherever the console author put it, so `--origin` names
the MVR-space point, in millimeters, that becomes downstage-center. The bare
form prints every fixture's position so you can pick it; a wrong guess is
corrected by re-running the import with a better one.

The web UI does the same in a browser: **Import an MVR** on the Lighting area's Venues page
walks through the file, a plan where you click the front edge of the deck to set the origin, a
review of what will be written, and the import itself. See
[Import an MVR](web-ui.md#import-an-mvr).

Each GDTF in the file is one fixture type, however many modes the venue
patches it in, and every seeded fixture line carries its own `mode "…"`. An
archive whose bytes are already in the library is used as it is, under the
name it already has. No record is written unless a name collision needs one
pinned (see above).

The seeded file is yours: tags start empty (shows target tags, not fixture
names), the console's focus-point names are there to rename, and positions
can be corrected by hand. It records where it came from:

```light
venue "kellys" {
  imported from mvr("lighting/library/kellys.mvr") origin (0, -3.5, 0)
  fixture "Spot 1" "Robe Esprite" mode "Mode 1" @ 1:1 position (-2, 3.5, 4.2) rotation (0, 0, 180)  # layer "Front Truss"
  focus "FocusPoint 1" (0, 2.8, 1.4)
}
```

That line is provenance, not a reference — the player never opens the MVR.
When the venue sends a revised file, re-running the import **merges** it:
rig facts (types, patch, positions) come from the new MVR, your tags and
focus names stay, fixtures the venue removed are dropped and reported with
their tags, and fixtures you added by hand are kept. The merge patches the
venue file in place, so your header, comments and `# TODO` lines survive. A
hand-written venue of the same name is never overwritten. A patched fixture
whose GDTF is missing or whose mode cannot be matched is never silently
dropped either: it becomes a `# TODO` line in the venue file carrying
everything the MVR knew about it.

A merge does not overwrite your hand edits without saying so. Where the venue
file differs from the new MVR **and** from what the previous MVR said (so a
fixture the venue itself moved is not mistaken for one you moved), the report
lists the field as an overwrite: a fixture's position, rotation, patch,
type or mode, or a focus point's position. A changed mode is updated like an
address. Without a previous copy of the MVR to
compare against, any difference counts, and so does any difference in a
fixture's type. In the web UI's review step each one has a **Keep my edits**
checkbox: position, rotation and focus points start checked, while patch,
mode and type start unchecked because they are rig facts the MVR owns. `mtrack
import-mvr` without `--write` lists the overwrites (and writes nothing), and the
`inspect_mvr` MCP tool reports them per fixture. Only the web UI's import request carries a
`keep` list naming the fields to hold on to; the CLI and `import_mvr` take none, so they take
the MVR's values everywhere.

An imported venue carries no tags, so the next step is the web UI's
[Fit shows](web-ui.md#fit-shows) page: it suggests which fixtures should carry
the tags your groups need, places the focus points your shows aim at, and adds the missing
universe outputs to your profile.

Going the other way, `mtrack export-mvr <venue>` writes the venue as an `.mvr` a console or
pre-viz tool can open: every fixture with its position, rotation (the origin chosen at import
restored) and address, the focus points, and each fixture type's GDTF embedded from the
library. A fixture type with no GDTF — a `.light` or hand-written `.fixture` — gets a
generated one carrying its channels and cells with the spec's own attribute definitions, so a
console patches it and groups its encoders sensibly; it has no physical model, because mtrack
knows none — for one, import the manufacturer's GDTF. Exports always land in
`lighting/export/`, as `<venue>.mvr` — the venue name made file-name-safe, `kellys-basement`
becoming `kellys_basement.mvr` — unless `--output` names another file; `--layers-from-tags`
puts each fixture on a layer named after its first tag. Fixture IDs are the number a fixture's
name ends in, else the lowest free one. A fixture with no pan or tilt is linked to the focus
point its beam passes through, within a degree, because pre-viz tools such as Blender DMX aim
a fixed fixture at its linked focus point and, without one, at the origin; aim fixed fixtures
at a named focus point and they open in pre-viz as they are hung. A venue seeded from an MVR
round-trips: importing the export merges it with nothing changed.

The web UI's **Export an MVR** dialog on the Venues page downloads the archive to the browser
instead (a copy under `lighting/export/` only if you ask), shows how many fixed fixtures are
linked, and can add a focus point `<fixture> aim` for each unlinked one where its beam meets the
deck. See [Export an MVR](web-ui.md#export-an-mvr).

The same flow is available over MCP as `inspect_mvr`, `import_mvr` and `export_mvr`. Pixel bars and
multi-section fixtures import with their identical sections ganged to one color (the report
says so); a fixture with sections that differ keeps its master `dimmer` and `strobe` and its
first section's other channels as its own, and the rest under section-suffixed names (see the
notes under [GDTF fixture types](#gdtf-fixture-types)). gdtf.eu
publishes sample MVR files from several consoles,
which are a good way to see what an import of your own rig will look like.

## Stage 3D

The stage card on the Venues page has a **Plot | 3D** switch that shows the venue as a room in
place of the plot (the dashboard's stage card has the same switch, live only; see
[Plot and 3D](web-ui.md#plot-and-3d)): the deck with
the audience edge marked, every fixture at its venue position, movers turning as the show
drives them, beams in the colour and level the fixture is showing, and focus points as
markers. Drag to orbit, scroll to zoom, right-drag to pan; it opens from front of house, and
fixture names are labelled on a rig of up to 40 fixtures. A fixture the player has reported nothing for is drawn dark, so an
idle rig before the first song looks as dark as the real one. A pixel fixture — one with
cells — lights its lenses per cell when
a show says `per: cell`; the stage plot draws such a fixture as a bar of segments when its
cells lie along a line (a disc of wedges when they do not), each coloured from the cell's own
state.

![A per-cell rainbow on the stage plot: four pixel bars, each a bar of six coloured
segments](../images/stage-plot-cells.png)

![The same rainbow in 3D: each bar's six lenses and beams in their own colours, lighting the
deck](../images/stage-3d-cells.png)

![The Venues page's stage card in 3D: the current venue's bricks and pars at their positions,
their beams in the colours the show gives them](../images/stage-3d.png)

What a fixture looks like comes from its GDTF: the archive's meshes when it ships them, or
the GDTF's own primitives with their sizes. A mesh is drawn at the size the GDTF's model
declares (its Length, Width and Height), as the GDTF standard requires, whatever size the mesh
file itself was made at. Pan turns the geometry the GDTF's pan channel
names, tilt the one its tilt channel names, and a beam leaves each beam geometry with the
angle the GDTF states — a 5° spot looks like a spot, a 25° wash like a wash. A fixture type
written by hand has none of this and is drawn as a box with a 20° beam out of its rest
direction, the mounting frame's −Z. Fixtures the venue does not place sit on a tray in
front of the audience edge.

On the current venue, a **Preview** switch under the picture replaces the live state with a
song's show at a moment you scrub to, worked out offline (nothing is sent to the lights, and a
playing song keeps playing); see [Previewing a song](web-ui.md#previewing-a-song).

A venue seeded from an MVR also shows the MVR's scenery — decks, trusses, screens — where
the MVR carries it as glTF (`.glb`); scenery in other formats (`.3ds` is common in console
exports) is reported by the import and under the picture, and skipped. The room is always dark,
whatever the UI theme, and it is a sketch, not a render: no haze model, no shadows, no
photometrics. The models and rig data it draws live in the asset
store (`lighting/.cache/assets/`, rebuildable) and load only when 3D is shown.

## Song Lighting Definitions

Lighting shows are defined in separate `.light` files using the DSL format. Songs reference these files:

```yaml
# Example song.yaml file
kind: song
name: "My Song"
lighting:
  - file: "lighting/main_show.light"  # Path relative to song directory
  - file: "lighting/outro.light"      # Multiple shows can be referenced
tracks:
  - name: "backing-track"
    file: "backing-track.wav"
```

The `.light` files use the DSL format and reference the logical groups defined in the profile:

```light
show "Main Show" {
    # Front wash on - uses a logical group from the profile
    @00:05.000
    front_wash: static color: "red", dimmer: 80%, duration: 10s

    # Movers join with a color cycle over a static bed that sets their level
    @00:10.000
    movers: static dimmer: 100%, duration: 8s
    movers: cycle color: "red", color: "blue", color: "green", speed: 2.0, duration: 8s, layer: midground
}
```

> **Note:** Every effect runs for a finite time. An effect with neither `duration` nor
> `hold_time` is rejected by the parser, except `dimmer`, whose `duration` defaults to 1 s;
> a `move` needs `duration` itself, since `hold_time` cannot stand in for travel time. See the
> [Effects Reference](effects.md).

See [Light Show Verification](verification.md) for checking a `.light` file.

## Ambient light

Between songs the rig can play an ambient look -- house light, a slow wash for the walk-in --
instead of holding whatever the last song left lit. It is an ordinary `.light` file, named in
the profile's lighting configuration:

```yaml
# profiles/01-house.yaml
dmx:
  lighting:
    current_venue: "main_stage"
    ambient:
      show: lighting/ambient.light  # relative to the project
      delay: 3s                     # hold the song's last frame first (default 0s)
      fade_in: 4s                   # default 2s
      fade_out: 1s                  # into the next song's show (default 1s)
```

```light
# lighting/ambient.light
show "Ambient" {
    @00:00.000
    all_lights: static color: "#FFB46B", dimmer: 35%, duration: 30s
}
```

- **When it plays.** When the player starts, at once; when a song ends by itself or is
  stopped, once `delay` is up. A pause holds the song's lights, and a loop break goes straight
  into the next song, so neither brings it up.
- **With none.** With no ambient light configured (or `ambient: false` in the playlist), a song
  that ends by itself leaves its last frame lit. A stop, or a song that failed and stopped every
  output, fades the stage to dark over 1 s rather than holding the stopped song's look.
- **How it comes and goes.** It fades in from whatever is lit over `fade_in`, and when a song
  with lights of its own starts, fades out under that song's show over `fade_out`. A song with
  no lights at all leaves it playing.
- **How long it lasts.** Every effect has a finite duration, so the show starts again from the
  top once its last effect ends -- it loops for as long as nothing else plays. A
  `sequence ..., loop: loop` runs on rather than restarting.
- **Its clock.** It runs on the wall clock, from when it starts. A show with `@bar` cues needs a
  `tempo` block of its own, since there is no song for it to take one from.
- **Playlists.** A playlist can have its own: a top-level `ambient:` whose settings override
  the profile's one by one, or `ambient: false` for none (see
  [Playlists](../getting-started/playlists.md#ambient-light)).

The same settings are on the web UI's **Lighting › Groups** page, under **Ambient light**, for the
profile picked there; the dashboard's playback card shows an **Ambient light** badge while it
plays. The show is read each time the player goes idle, so an edit to it is picked up between songs.
A show that does not read or names a group the profile does not have plays nothing. It is
reported in the log, in `mtrack verify` (the `ambient` check, which loads the profile's, every
playlist's and every playlist entry's show as the player does, and exits 1 on one that does not
load), and on the Lighting Overview, as a finding under **Shows** that says why. The MCP `status`
tool reports what is playing as `ambient`.

### Ambient mode

The operator can take ambient light in hand while the player runs, with its **mode**:

| Mode | What it does |
|------|--------------|
| `auto` | The usual: ambient between songs, as above. |
| `on` | Ambient fades in now, over `fade_in`, with no `delay`, and holds until the mode is `auto` again -- over a song's own lights too. House light for a talk to the audience, mid-set. |
| `off` | No ambient. Ambient playing fades out over `fade_out`, to dark between songs. Songs light as ever. |

- **On over a song.** A song with lights that is playing, or starts, while the mode is `on`
  shows ambient, not its show. Its show runs on underneath, so going back to `auto` mid-song
  crosses back to the song where it has got to, over `fade_out`. A pause holds whichever is
  showing.
- **Off between songs.** The stage goes dark once ambient has faded out, and stays dark until a
  song plays or the mode changes. A song that ends or is stopped while the mode is `off` fades
  to dark over `fade_out` (1 s with no ambient light configured); a looping song ending over its
  playlist `fade_out` goes dark over that fade instead.
- **Back to auto.** Between songs, ambient fades in at once; during a song with lights, it
  waits for the song to end.
- **No show.** With no ambient light configured, or a show that does not load, `on` lights
  nothing; status says so (`unavailable`) rather than refusing.
- The mode is not saved: the player starts in `auto`.

The mode is set from the dashboard's playback card (**Auto / On / Off**, open while the player
is locked, like the transport), the gRPC `SetAmbientMode` RPC, the OSC addresses
`/mtrack/ambient/on`, `/mtrack/ambient/off` and `/mtrack/ambient/auto`, a MIDI controller's
`ambient_on`, `ambient_off` and `ambient_auto` events, or the MCP `set_ambient_mode` tool. See
[OSC](../interfaces/osc.md), [gRPC](../interfaces/grpc.md), [MCP](../interfaces/mcp.md) and
[Hardware Profiles](../configuration/hardware-profiles.md).

## Lint warnings

Syntax is only the first check. A show can be legal DSL and still do nothing on the rig, so
the lint reads it against the current venue and the song, and reports each finding under a
code. Two places run it: the Lighting **Overview** in the web UI, which lists every song's
findings ([Lighting in the web UI](web-ui.md)), and the `validate_lighting`
[MCP](../interfaces/mcp.md) tool. (The song editor's **Validate** button and `mtrack
verify-light-show` check syntax, and the latter with `--config` the group names, but not these.)

| Code | What it means |
|---|---|
| `unused-parameter` | A parameter the effect does not read (`dimmer` on a `cycle`, a misspelling), accepted and dropped |
| `empty-group` | A group that resolves to no fixtures in the current venue, so its cues do nothing |
| `capability-gap` | An effect needs a channel (color, strobe, pan/tilt) that none of the group's fixtures has. When only some lack it, those sit the cue out and the rest play it; a static plays on any fixture that has one of the channels it sets |
| `unconfigured-universe` | A venue fixture on a universe with no output under `dmx.universes` in the active profile |
| `unbound-focus-point` | A `move` aims at a focus point the current venue does not define |
| `move-without-positions` | A `move` at a focus point on movers the venue has not placed; they snap to pan 0 / tilt 0 |
| `move-imprecise` | Movers whose fixture type has no pan/tilt range, so degrees resolve over an assumed travel |
| `per-cell-no-effect` | `per: cell` on an effect that gives every target the same value, or on a `move` |
| `cells-absent` | `per: cell` on a group none of whose fixtures has cells in this venue |
| `spread-unused` | `spread` on an effect other than `rainbow` or `cycle` |
| `replace-overlap` | Two `replace` effects on one group and layer at the same time; the later one wins |
| `past-end-of-song` | An effect that runs past the end of the song and is cut short |
| `cue-past-end` | A measure-based cue that resolves to a bar past the song's last bar |
| `tempo-grid-mismatch` | A `tempo {}` block whose bars drift from where the click track puts them |
| `cue-off-beat` | A cue within 50 ms of a beat of the song's beat grid (and within a tenth of the beat) but more than 5 ms from it: meant for the beat, and missing it. Reported for every such cue, with the bar, beat and section; a cue at the song's start, and one between beats on purpose (an eighth, a sixteenth, a triplet), is not |
| `unlit-section` | A section of the song (its `sections:`) in which no effect runs at all, from a cue in it or one before it; a section lit for part of its length is not reported |
| `fast-strobe` | A strobe flashing more than three times a second where it starts, which can trigger seizures in people with photosensitive epilepsy; reported once per group, with its bar |

Beyond the lint, the Lighting area's **Overview** page reports whether the rig is ready at all
(fixture types that load, a current venue that loads, universes patched in olad, groups that
resolve), **Fit shows** suggests which fixtures should carry the tags your shows' groups need,
and over MCP `analyze_show` and `diff_shows` describe and compare shows. Those are described in
[Lighting in the web UI](web-ui.md) and [MCP](../interfaces/mcp.md).
