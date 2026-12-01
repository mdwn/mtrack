# Venue Exchange: GDTF/MVR Import, the Rich Fixture Model, and Physical-Unit Movement

*Design doc, draft 5 — 2026-08-19. Draft 5 revises the file-format story
after implementation review: the extension identifies the DSL generation (v1
`.light` files are not renamed or migrated), the intermediary model is
machine-only, the DSL is scoped to the datasheet-typable subset, and every
DSL construct ships in the same phase as its consumer.*

*Where the code is, 2026-12-01: the lighting files' rules and their editing
moved into `mtrack-core`. What this doc calls `lighting::venue_patch` and
`lighting::fixture_patch` are `mtrack_core::edit::venue` and
`mtrack_core::edit::fixture_type`, operations that each answer their inverse;
GDTF and MVR import and export are `mtrack_core::edit::exchange`; the files
rule, the importer, the exporter, the loader and the GDTF and MVR readers are
under `crates/mtrack-core/src/lighting/`. The player calls these, so the
Nonchord hub, which links mtrack-core, edits a project's lighting by the same
code.*

*Status, 2026-12-01: the code has moved past this draft. The `.fixture`/`.venue`
syntax it calls planned has shipped (P1c–P3 are marked shipped further down), so
the passages saying no v2 DSL exists are history. The command line shipped
differently too: `mtrack import-gdtf <file>` takes no `--mode` (a venue fixture
names its mode, `mode "..."`; `--list-modes` lists them), and there is no
`expand` command. `mtrack --help` and the user docs under `docs/src/lighting/`
say what is current.*

> **Terminology:** today there is exactly one fixture/venue definition
> syntax — the `.light` DSL. This document calls it "v1" only to contrast it
> with the **planned** extended syntax ("v2") that phases P1a–P1c will
> introduce under the `.fixture`/`.venue` extensions; until those phases
> ship, no v2 DSL exists. Show files are neither versioned nor touched by
> this design. Feature scope is named by phase (P0–P2), never by version
> number.

mtrack shows already target roles — tags and logical groups — rather than fixtures, and a
show plays across multiple venues today. What doesn't scale is everything underneath: every
fixture definition and venue patch is hand-transcribed, capabilities are inferred from
channel-name strings, and movement has no physical vocabulary. This design fills that in:
fixture definitions sourced from manufacturer GDTF files, venue patches imported from MVR,
movement authored in degrees and stage coordinates instead of raw DMX, and a pre-show lint
that answers "will my show work there?" before the van leaves.

## 1. Goals & non-goals

**Goals.**

- Import a manufacturer `.gdtf` file and get a correct, reviewable mtrack fixture_type
  without reading a manual. (Proven exact for the Astera PixelBrick: the distilled file
  matched the hand-written one byte-for-byte, including strobe DMX offset and Hz range.)
- Import a venue's `.mvr` file and get a playable venue: patch, positions, fixture types.
- Author movement in physical units (`pan: 130deg`, `focus: "drummer"`) so shows transfer
  between fixtures and venues.
- 16-bit channel support, required for smooth movement.
- A venue visualizer grounded in real positions; full 3D lighting simulation in phase 2.
- Lint that reports capability gaps, unresolvable groups/focus points, and infeasible moves
  per venue.

**Non-goals (initial scope).** GDTF/MVR *writing* (deferred; the model is designed to be exportable).
Wheels, gobos, matrix/pixel modes, RDM (skipped loudly on import). Full geometry-tree
kinematics (tier-3 fidelity visualizers need; simple spherical pointing math suffices — §8).
OFL import (possible later addition for hobbyist gear; not in scope here).

## 2. Settled decisions

| Decision | Choice | Why |
|---|---|---|
| GDTF parser | Own implementation (quick-xml) | Spec is public and well-specified (DIN SPEC 15800). gdtf-rs is read-only, single-maintainer, 1-star; we'd own it either way. We control subset, leniency, and error reporting. |
| MVR parser | Own implementation | No Rust crate exists. Simpler format; reuses our GDTF machinery for embedded fixtures. |
| Fixture sourcing | GDTF-sourced fixtures are *referential*: a thin `.fixture` file names the GDTF + mode (+ overrides); the expanded channel table is an ephemeral cache, never committed | Fixture data is a manufacturer fact — a fat distilled copy can only drift from its source. The cache pattern (hash-keyed, regenerated on change) is the waveform-cache model mtrack already has. |
| Venue sourcing | MVR import *seeds* an owned `.venue` file | Venues are authored, not derived: tags, focus points, and position tweaks are human judgment layered on the import. |
| File extensions | `.fixture`/`.venue` will identify the planned v2 DSL as P1a–P1c introduce its constructs; existing definitions stay in `.light` files, valid beside them | The extension *is* the version marker (versions mark breakages, not expansions). This design renames, migrates, and deprecates nothing, and there is no in-file version field. No v1 removal is scheduled — retiring v1 someday is a legitimate future decision, but it would be its own design, with its own migration story. |
| GDTF/MVR export | Deferred (phase 2+) | Nothing in the initial phases depends on it; model stays exportable. |
| Visualizer | 2D top-down in phase 1; real 3D simulation in phase 2 | Positions/orientations/beam data and glTF assets are retained from import day one so 3D is additive, not a re-import. |
| Position abstraction | Named focus points, bound per-venue | The positional analog of tags: shows say `focus "drummer"`; venues supply coordinates. |
| Legacy path | MIDI-to-DMX layer untouched | It's the working fallback while this lands. |
| Intermediary | The serde model and its cache are **machine-only** — never hand-edited, never a user-facing format | GDTF and the DSL are the two sources; both compile into the intermediary. Letting users hand-craft a compilation target forfeits its derived/rebuildable property. |
| DSL scope | The DSL models the **datasheet-typable** subset of what the engine consumes | Asset-class data — 3D meshes, geometry trees, gobo images, spectral/emitter data — is GDTF-only; no text format can carry it, and everything downstream degrades gracefully without it (generic body, cone from beam angle, sRGB-ish color). |
| Syntax delivery | Every DSL construct ships in the same phase as its engine consumer | Defined-but-inert syntax invites files that look configured but aren't, and freezes grammar shape before a consumer exists to pressure-test it. |

## 3. Architecture

The load-bearing structural claim: **untrusted zip/XML is parsed by one hardened path, once
per new or changed source file — never at show time.** MVR import seeds owned `.venue`
files. GDTF fixtures stay referential: a `.fixture` file pins the source archive and mode,
and the distiller expands it into a hash-keyed cache (the waveform-cache pattern — filled at
import or prewarm, invalidated when the GDTF or the distiller version changes). Show time
reads only native files and a warm cache; a cold cache at startup fills with a loud log
line, never silently at a cue.

```mermaid
flowchart TB
    A["venue .mvr · fixture .gdtf<br/>(zip + XML, untrusted)"]
    B["Importer / distiller<br/>parse · validate · warn loudly"]
    C["asset cache<br/>(glTF, thumbnails — kept for 3D, P2)"]
    D[".fixture refs · .venue files<br/>+ expansion cache (hash-keyed, ephemeral)"]
    E["Effect engine<br/>authored in deg · Hz · stage xyz"]
    F["DMX frames @ 44 Hz<br/>per-fixture function resolution · 16-bit fanout"]
    A -->|unzip · size caps · schema checks| B
    B -.->|kept for 3D| C
    B -->|seeds .venue · pins .fixture refs · fills cache| D
    D -->|loaded at startup| E
    E -->|interpolation · slew limits| F
```

Trust boundary: everything above the `.fixture`/`.venue` + cache line is **parse time**
(import / prewarm — the only place untrusted input is touched); everything below is **show
time** (native files + warm cache only).

## 4. Data model

### 4.1 Fixture types: `.fixture` files

Two forms, one runtime model. The common path is a **referential** fixture: the GDTF archive
is the source of truth, the file pins it and carries only human additions. The distiller's
expansion (full channel table, function ranges) lives in the hash-keyed cache, never on disk
as an editable file — so it cannot drift from its source, and a distiller improvement
reaches every fixture on next prewarm.

```
# spots/robe-esprite.fixture — referential (GDTF is the source of truth)
fixture_type "Robe-Esprite"
  from gdtf("library/Robe@Esprite@V1.1.gdtf", mode "Mode 1")
{
  # overrides and additions only — not in GDTF (§8)
  movement { max_pan_speed: 240deg/s  max_tilt_speed: 200deg/s }
}
```

The **native** form is the escape hatch for gear with no usable GDTF, and is what the
expanded model looks like — structured channels with fine bytes, physical ranges, and
DMX-range functions. Capability derivation moves from channel-name string matching to
declared data in both forms. Grammar decision: **hybrid** — a channel is a name-keyed
one-liner, taking a block only when it has structure, so simple fixtures stay as terse as v1.

```
# native (hand-authored) — also the shape of a cached expansion
fixture_type "House-Blinder" {
  channels: 4
  channel "dimmer" @ 1 fine 2
  channel "red"    @ 3
  channel "strobe" @ 4 {
    functions: { "off": 0..7, "strobe": 64..255 -> 0.3hz..25.0hz }
  }
}
```

Canonical channel names (`red`, `dimmer`, `pan`, `ct`, …) are produced by the distiller from
GDTF's standardized attributes (`ColorAdd_R`, `Dimmer`, `Pan`, `CTC`), making the distiller
the normalizer — multi-user configs stop diverging on spelling. Debuggability:
`mtrack lighting expand <fixture>` (and the webui detail view) dumps the resolved model,
since a referential fixture's runtime truth isn't otherwise a text file you can read.
Existing `.light` fixture files (`channel_map` + three strobe fields) stay valid,
unrenamed and unmigrated, and will load beside v2 files once those exist; internally
both normalize through one conversion point (`From<FixtureTypeV1>`). "Detach to
native" renders control data as DSL and is lossy w.r.t. GDTF asset data (which has no
textual form) — it says so loudly. **None of the syntax shown in this section exists
yet**: it is the v2 target, and each construct lands with its consumer (§13), never
ahead of it.

### 4.2 Venues: `.venue` files and focus points

Venues are authored, so MVR import *seeds* a `.venue` file you then own — tags, focus
points, and position corrections are yours, and re-importing a revised MVR diffs against
your file rather than replacing it.

```
# kellys-basement.venue
venue "kellys-basement" {
  # mtrack stage convention: meters, right-handed Z-up, origin at
  # downstage-center on the deck · +x stage-left · +y upstage · +z up
  fixture "Spot1" "Robe-Esprite" @ 1:1
    tags ["spot", "rear"]
    position (-2.0, 3.5, 4.2)  rotation (0, 0, 180)

  focus "drummer"      (0.0, 2.8, 1.4)
  focus "center-stage" (0.0, 1.5, 1.7)
}
```

Tags remain the role abstraction; **focus points are the positional equivalent**. Shows
reference focus names, venues bind coordinates. Position/rotation are optional — a venue
without them still plays; it just can't resolve positional effects or draw a meaningful
stage view, and lint says so.

**Seeded, not referential (settled in P1b).** "Isn't the MVR effectively the venue?" —
it is the venue's *rig facts*, not the venue: tags, focus names and the stage origin are
the band's, and every fixture line needs them, so a `from mvr(...)` reference would not be
thin the way `from gdtf(...)` is, and would buy runtime overlay semantics for nothing.
Provenance is therefore a body statement, `imported from mvr("lighting/library/x.mvr")
origin (x, y, z)`, that the loader ignores. The MVR is copied into the library so re-import
can tell three things apart: a fixture in both MVRs (rig facts updated, tags kept), one the
venue removed (dropped, reported with its tags), and one only the `.venue` has (a hand
addition, kept). Focus points merge by name, or by position when the band renamed the
console's name. Hand-written venues of the same name are never overwritten. MVR focus
point objects are read and seeded; the console's names are there to rename.

## 5. GDTF parser (owned)

quick-xml over the extracted `description.xml`, into a spec-shaped object model, then
distillation. We read the subset the distiller needs and skip the rest *loudly* — every skip
is a named warning in the import report, per the harness's assume-everything/skip-loudly
stance.

| Read | Skip (warn) |
|---|---|
| FixtureType metadata; AttributeDefinitions; DMXModes → DMXChannels → LogicalChannels → ChannelFunctions → ChannelSets (offsets, fine bytes, DMX ranges, physical from/to); Geometries (enough to resolve channel→geometry references and skip virtual channels); beam data (angles); Revisions (provenance) | Wheels & gobo resources; matrix/pixel template channels; FTPresets; Protocols; RDM; emitters/filters/CRI. Models (glTF) aren't parsed but are copied to the asset cache for phase 2. |

Known wrinkles, all hit in the PixelBrick experiment: **virtual channels** (no DMX offset —
excluded from footprint), **multi-function channels** (pick dominant per canonical name,
keep function table), **mode selection is human input** (importer lists modes with
footprints; `--mode` or UI picker required).

> **Security posture:** an MVR is a zip a stranger emails the band, parsed by the machine
> that runs the show. The extraction layer enforces: no path traversal (zip-slip), no
> symlinks, per-entry and total decompression caps, entry-count caps, XML depth/size limits,
> no DTD/entity expansion (quick-xml default — keep it that way). Both parsers are
> cargo-fuzz targets from day one.

**Pixel and section fixtures (settled 2026-09-19 against the gdtf.eu MVR corpus).** A third
of the fixtures in real festival and arena exports repeat an attribute across geometries:
pixel cells, identical LED-batten sections, or a master beside per-section controls. Refusing
those modes made real rigs import as TODO lists. The distiller now gangs identical sections
(the first section's channels are the fixture's, the rest mirror them — one color across the
fixture, `ChannelDef::mirrors`), and keeps differing sections' repeats under section-suffixed
names, driven by nothing unless a `static` names them. Both are reported. Per-cell control is
P2 work; ganging is the honest P1 answer, and it is what a band with a pixel bar and a
tag-based show expects to see.

## 6. MVR parser (owned)

Zip containing `GeneralSceneDescription.xml` plus embedded GDTF files. We read: layers →
fixtures (name, `GDTFSpec` reference, `GDTFMode`, address, universe, 3D transform), and hand
each embedded GDTF to the §5 pipeline. Output: a seeded `.venue` file with positions, plus
`.fixture` refs for every referenced fixture. Fixtures whose GDTF is missing or unparseable
become explicit `TODO` entries in the venue file — the import never silently drops a patched
fixture.

**Coordinates:** MVR is right-handed Z-up in millimeters with an *author-chosen* origin —
the spec fixes no stage origin. Import converts to mtrack's stage convention (meters, origin
downstage-center; §4.2) and includes a re-origin step: the user picks a reference point or
fixture, since every venue's file will be offset differently.

**Mode matching:** the spec requires `GDTFMode` to name a mode in the GDTF exactly, but real
console exports drift (truncation, re-punctuation). Fallback chain: exact match → normalized
match (case/whitespace/punctuation; warn) → unique DMX-footprint match (only one mode has
the patched channel count; warn) → hard error listing candidate modes.

## 7. Import pipeline & library management

- **Entry points:** `mtrack lighting import-gdtf <file> --mode <name>`,
  `mtrack lighting import-mvr <file>`, and webui upload with a mode picker. Both produce the
  same import report (what was read, what was skipped, what needs human input). Import =
  validate the archive, copy it into the library, write the `.fixture` ref (and seed the
  `.venue`), fill the cache.
- **Layout:** `.fixture`/`.venue` files where fixture_types/venues live today. GDTF archives
  under `lighting/library/` — *committed*, since they're now the source of truth a
  referential fixture resolves against. Expansions and extracted assets (glTF, thumbnails)
  under `lighting/.cache/` — gitignored, rebuildable.
- **Invalidation:** cache key = GDTF content hash + mode + distiller version + override
  hash. A changed archive or upgraded distiller regenerates on prewarm; the import report
  and lint both surface when a resolved fixture changed since last run, so an upgrade never
  silently reshapes a working rig on gig day.
- **Editing:** the webui shows referential fixtures as a read-only resolved view (provenance
  banner: archive, mode, revision) plus an editable overrides pane; native fixtures get the
  full editor (fine bytes, ranges, functions, movement speeds). "Detach to native" copies
  the expansion into an editable file for the rare full-tweak case.

## 8. Engine: the physical-value pipeline

Movement is what breaks the write-a-value-to-a-named-channel model. The engine gains one
layer:

1. **Effects emit physical intents** — pan/tilt in degrees (or a focus-point target), strobe
   in Hz, color as today. Color/dimmer effects keep their existing semantics; nothing about
   the explicit-durations effect model changes.
2. **Per-fixture resolution** maps intents through the resolved fixture model: degrees →
   channel-function DMX range interpolation; focus targets → pan/tilt via pointing math
   (below); one logical value → coarse+fine bytes (16-bit fanout) in `to_dmx_commands`.
   Color lives here too: shows keep `red`/`green`/`blue` parameters exactly as today,
   CCT/white channels are handled in this layer, and physical color params
   (`color_temp: 3200K`) are purely additive.
3. **Interpolation & slew:** movement interpolates in physical space at the 44 Hz tick
   (44 Hz is ample; 8-bit quantization was the real smoothness problem). Configured
   `max_pan_speed` clamps output; lint flags cues that demand more than the fixture can do.

Positions also give chase *direction* real meaning: `left_to_right` used to
order fixtures by their position in the resolved group list, which has no
spatial (or cross-universe) significance. Since P1b, when the venue places
every fixture in the group, chase ordering resolves from positions — seen
from the audience, so `left_to_right` is stage-right to stage-left,
`top_to_bottom` upstage to downstage, `clockwise` around the centroid from
upstage — with list order as the fallback for position-less (or partially
placed) groups.

**Pointing math (tier 2, not tier 3):** fixture position + mounting rotation + pan/tilt
ranges → spherical solve for "aim at (x,y,z)". No geometry-tree kinematics; a page of
trigonometry, property-tested (§12). Fixtures with unattainable targets (out of range) clamp
and warn.

**Effect language sketch:**

```
effect "verse-sweep" {
  target: group("spots")
  focus: "center-stage" -> "drummer"   # physical, venue-resolved
  duration: 2 bars
  easing: smooth
}
```

## 9. Visualization

**Phase 1 — positional 2D.** StageView stops faking layout from tags: top-down stage plot
from venue positions, orientation ticks, beam-direction cones for movers (from live pan/tilt
state + beam angle), live color/intensity overlay from the existing 20 Hz snapshots
(snapshots gain position + pointing data). Fixtures without positions fall back to today's
tag layout, visually marked. Focus points are draggable pins — this is also the focus-point
editing UI.

**Phase 2 — 3D simulation.** Real 3D pre-viz: venue space, fixture bodies from the cached
glTF models, beam rendering, "play the show against a venue you've never seen." Everything
phase 2 needs (transforms, beam data, models) is captured and stored in phase 1 — 3D is a
rendering project, not a data-model project.

## 10. Surfaces

- **webui API:** upload endpoints for `.gdtf`/`.mvr` (import report as the response), mode
  listing, focus-point CRUD, fixture-type editing CRUD.
- **MCP:** `list_fixture_types` gains capabilities/ranges/provenance; venue tools gain
  positions and focus points; `evaluate_show` gains the new lint classes. The import flow
  gets first-class tools — `list_gdtf_modes`, `import_gdtf`, `import_mvr`, import-report
  retrieval — so an AI agent can close the loop end-to-end: fetch the GDTF from the
  manufacturer's site, pick the mode against the patch sheet, import, and read back the
  warnings. "Get the file from the manufacturer" stops being a chore when an agent can do it.
- **Docs:** new import + touring-workflow guide (sourcing GDTFs from the manufacturer or
  GDTF-Share is the documented user path — mtrack never fetches them itself); regenerate
  screenshots (StageView changes substantially).

## 11. Lint & pre-show analysis

The tool a touring user runs when the venue's file arrives. New checks on top of the
existing group-resolution lint:

- Capability coverage: show uses strobe/movement/CT in a group whose venue fixtures can't do
  it (with the degradation the profile will apply, stated).
- Focus points referenced by the show but unbound in the venue.
- Movement feasibility: cue requires more than `max_*_speed`, or target outside pan/tilt
  range from a fixture's position.
- Positional effects against a venue without positions.
- Universe coverage: the venue patches fixtures on universes the active
  profile configures no output for (today this is reported loudly at venue
  registration and on first drop; lint makes it a pre-show answer).
- Import hygiene: fixture_types whose source GDTF has a newer revision in the library.

## 12. Testing

- **Golden corpus, two tiers:** (1) synthetic GDTF/MVR files we author — committed, full
  spec-feature coverage (virtual channels, 16-bit, multi-function channels, matrix modes
  that must skip loudly, sloppy MVR mode strings); this tier is the CI backbone. (2) Real
  manufacturer files as a *bring-your-own local corpus*: a gitignored `tests/gdtf-corpus/`
  directory a developer fills (e.g. the Astera library), run via a manual/`#[ignore]`d test
  target, with a checksummed manifest recording which file versions produced the committed
  snapshots. No CI fetches from manufacturer sites — those URLs rot and block non-browser
  clients, and a red build from a vendor's CDN is noise, not signal.
- **Fuzzing:** cargo-fuzz targets for the zip layer and both XML parsers; malformed-archive
  regression suite (zip-slip, bombs, truncations).
- **Property tests:** pointing math round-trips (aim → pan/tilt → direction), 16-bit fanout
  monotonicity (no coarse-byte jumps across fine rollover), physical-range interpolation
  against channel-function tables.
- **Equivalence:** parsing a v1-DSL definition into the internal model is lossless —
  identical channel maps and strobe parameters — and existing configs produce
  byte-identical DMX. A referential PixelBrick (`from gdtf(...)`) resolves identically
  to its native-form equivalent.
- **Cache correctness:** expansion regenerates on archive hash, mode, distiller-version, or
  override change — and only then; cold-cache startup fills loudly and deterministically.
- **Harness:** a DMX frame-capture sink joins the audio loopback — hardware e2e checks
  assert emitted frames: strobe function offsets, 16-bit continuity during a slow sweep,
  slew clamping, focus resolution on a venue with known geometry.
- **webui e2e:** import flow (upload → mode pick → report → files exist), focus-point
  editing, positional StageView.

## 13. Phasing

| Phase | Scope | Exit criterion | Size |
|---|---|---|---|
| P0 | Internal only: rich fixture model (the v1-DSL view derived, `From<FixtureTypeV1>` conversion) + expansion cache plumbing; no grammar, no new extensions, no user-facing surface | Existing configs produce byte-identical DMX; cache fill/hit/corruption covered | S |
| P1a | GDTF parser + distiller, CLI + webui import, corpus + fuzzing, security hardening. **Introduces** the `.fixture` extension and referential syntax (`from gdtf(...)`, `movement`) — born working | PixelBrick distills byte-identical; a 16-ch+ mover distills with only expected warnings | M |
| P1b | MVR import, positions, focus points, positional 2D StageView, lint expansion. **Introduces** the `.venue` extension and `position`/`rotation`/`focus` syntax | A real venue MVR imports to a playable venue; show lint runs against it | M |
| P1c | Physical-value pipeline, 16-bit fanout, movement effects, slew model, harness DMX sink. **Introduces** rich channel syntax (`fine`, `range:`, function tables) for hand-authored fixtures | A movement show authored on one venue plays correctly on a second imported venue | L |
| P2 | 3D simulation (glTF, beam rendering); GDTF/MVR export; optionally OFL import | Show playable against a 3D venue never visited | L–XL |
| P3 | Per-cell (pixel) control: cells in the fixture model, cell-expanded effects, `spread`, per-cell state on the plot and in 3D | A chase runs across the 19 cells of one Spiider, verified on the wire | M–L |

Each phase ships independently; P1a is already useful alone (import replaces hand
transcription). Grammar follows the same rule as everything else here: a DSL construct
is introduced by the phase whose engine work consumes it, never earlier — so at no
point does syntax exist that parses but does nothing. The legacy MIDI-to-DMX path
stays untouched throughout as the working fallback.

## 14. Resolved questions

Open in draft 2; all resolved by draft 4.

1. **Coordinate convention** — stage-relative: meters, right-handed Z-up, origin at
   downstage-center on the deck, +x stage-left, +y upstage. MVR (right-handed Z-up,
   *millimeters*, author-chosen origin) is converted at import with a re-origin step (§6).
2. **v2 DSL grammar (planned, not shipped)** — hybrid: name-keyed channel one-liners,
   optional block only where a channel has structure (§4.1); constructs ship with their
   consumers (P1a–P1c). Simple fixtures stay as terse as v1. The v1 grammar is frozen,
   not deprecated: `.light` fixture/venue files remain valid, and no removal is
   scheduled. Retiring v1 is out of scope here — if it ever happens, it arrives as its
   own design with its own migration story.
3. **Corpus licensing** — sidestepped via the two-tier corpus (§12): committed synthetic
   files we author are the CI backbone; real manufacturer files are a bring-your-own local
   corpus, never fetched by CI (vendor URLs rot and block non-browser clients — brittle by
   construction). Users source their own GDTFs from the manufacturer; the MCP import tools
   (§10) let an AI agent do that legwork.
4. **Slew defaults** — no public database exists (verified; datasheet travel times like
   "540° in 2.2s" are the only common source). So: one conservative shipped default (order
   100°/s), per-fixture override, lint-only consequences (a wrong value is a noisy warning,
   never wrong DMX). The fixture editor accepts datasheet notation directly
   (`540deg / 2.2s`). Calibration is a *guided webui flow* first, CLI second: pick fixture →
   it sweeps full travel → tap when it stops → value written to the override; no extra
   hardware.
5. **Color model scope** — CCT/white handling enters the initial engine work (P1c) in the resolution layer only; show
   DSL parameters unchanged (RGB-first as today), physical color params additive (§8).
   Spectral/calibrated cross-fixture matching deferred to P2.
6. **Mode identity in MVR** — fallback chain: exact → normalized (warn) → unique-footprint
   (warn) → error with candidates (§6).
7. **Cache scope** — per-project `lighting/.cache/`.
8. **Format versioning** — no in-file version field. The extension is the version marker,
   and versions mark breakages, not expansions: additive syntax never mints a new
   generation, and changing the meaning of existing syntax is forbidden (new meaning
   requires new syntax). A v3 would arrive as a new extension, if it ever exists.

## 15. P1c in detail: the physical pipeline (draft 1, 2026-09-18)

P1a and P1b built the sources (GDTF, MVR), the model (rich channels, positions, focus
points) and the picture (stage plot). P1c is where the engine starts to *use* the model:
values in degrees and hertz, resolved per fixture into the bytes that fixture wants, and a
`move` effect that aims at the focus points the venue binds. This section fixes what §8
sketched, and splits it into shippable slices under the same rule as before: syntax ships
with its consumer, and every slice leaves existing shows producing byte-identical DMX.

### 15.1 What exists to build on

- `FixtureType` already carries `ChannelDef { offset, fine, range, functions }` with
  `PhysicalRange { from, to, unit: Degrees | Hertz }` per function, and the GDTF distiller
  fills it (16-bit as `fine`, Pan/Tilt ranges, the variable-strobe function). The engine
  ignores all of it: `FixtureInfo.channels` is still the flat name→offset map, and
  `to_dmx_commands` writes `(value × 255) as u8` per named channel.
- Strobe already reaches DMX as a frequency, through the three legacy fields
  (`max_strobe_frequency`, `min_strobe_frequency`, `strobe_dmx_offset`) that P0 reconciles
  with the strobe function. The normalization lives in `apply_strobe`'s caller.
- Venues carry `position`/`rotation` per fixture and named focus points; `FixtureInfo`
  carries them since P1b. Fixture types carry `movement { max_pan_speed, max_tilt_speed }`
  since P1a, consumed by nothing yet.
- The effect engine is stateless per tick — every effect computes its contribution from
  `elapsed` — except `last_merged_states`, the previous tick's merged output.

### 15.2 The resolution layer

`FixtureState` keeps its per-channel normalized values (0..1, layered and blended exactly as
today) and gains a **physical intent** alongside them:

```
PhysicalState { pan: Option<Degrees>, tilt: Option<Degrees>, strobe: Option<Hertz> }
```

Layering and blending of physical intents is *replace-by-layer*: the highest active layer's
intent wins per parameter; there is no meaningful "add" of two pan angles. Color and dimmer
are untouched.

Resolution happens where DMX is produced, `to_dmx_commands`, which gains the fixture's
`ChannelDef`s (carried on `FixtureInfo` as `channel_defs`, beside the flat map that every
existing caller keeps using):

1. **Physical → DMX**: a degree or hertz value is mapped through the channel's range (a
   `range:` on the channel, or the function whose `physical` covers it; the variable-strobe
   function is the existing case) by linear interpolation into that function's DMX
   sub-range. Out-of-range values clamp, and the clamp is reported once per effect
   (§15.5). A fixture whose channel has no physical range (a hand-written `channel_map`
   mover, or a GDTF that omitted it) resolves degrees over the full DMX range as if the
   range were the type's declared `movement` travel or, failing that, 0..540 pan / 0..270
   tilt with a lint warning. Nothing is refused: a venue with a thin fixture definition
   still moves, just less precisely.
2. **16-bit fanout**: a channel with `fine` emits two bytes from one 16-bit value, coarse
   from the high byte and fine from the low. Normalized (0..1) values on 16-bit channels
   fan out too, so a `static pan: 50%` on a 16-bit mover no longer leaves the fine byte
   at whatever it was. Monotonic by construction; property-tested (§12).
3. **Strobe stays on its existing path.** It already reaches DMX as a frequency through
   the strobe function (P0 reconciles the three v1 fields with it, so `.light` and
   `.fixture` types are one path today), and the resulting channel value is a normalized
   channel that the layer master scales and blend modes combine like any other. Moving it
   into the physical intent would change those bytes for no gain. Physical intents are
   pan and tilt; strobe joins them only if a reason appears.

Existing shows never produce a physical intent, so their DMX is byte-identical: the flat
channel path is unchanged, and the fanout only differs for channels that have a `fine`
byte, which no v1 fixture declares. The equivalence suite (§12) pins this.

### 15.3 Pointing math

A focus point is a stage-space target `(x, y, z)`. For a fixture at position `p` with
mounting rotation `R = Rz·Ry·Rx` (the P1b convention, degrees about X, Y, Z in that order):

```
d_world = normalize(target − p)
d_local = Rᵀ · d_world                 # into the fixture's mounting frame
pan     = atan2(d_local.x, d_local.y)  # 0° faces the fixture's local +y
tilt    = atan2(d_local.z, hypot(d_local.x, d_local.y))   # 0° level, +90° straight up
```

The fixture's "home" (pan 0, tilt 0) is its local +y axis, level. That is the same
convention P1b's stage plot draws the orientation tick with, so a fixture drawn facing the
drummer really does have the drummer at pan 0. GDTF's own rest pose (beam down −Z) is not
assumed; the mounting rotation in the venue is the whole story, which is what a venue
author can actually check against the room. Pan has a second solution 360° away wherever
the range allows; the solver picks the one nearest the fixture's current pan (pose memory,
§15.4), which is what a desk does and what stops a mover flipping through 500° to reach a
point 10° away. Unattainable targets (outside the pan or tilt range) clamp to the nearest
edge and are reported once per effect.

Property tests: `aim → (pan, tilt) → direction` round-trips to the target direction for
random poses and targets within range; the nearest-solution rule never chooses a pan more
than 180° from the current one when a nearer one exists.

### 15.4 The `move` effect and pose memory

The show-side syntax, in the cue grammar every other effect uses:

```
@00:12.000
spots: move focus: "drummer", duration: 2s, easing: smooth
spots: move pan: 45deg, tilt: -20deg, duration: 1s
spots: move from: "center-stage", to: "drummer", duration: 2measures
```

- `focus: "name"` (or `to:`) aims at a venue focus point; `pan:`/`tilt:` in degrees aim
  explicitly; the two forms do not mix in one cue.
- `from:` names the starting focus point (or `from_pan:`/`from_tilt:`). Without it the move
  starts from the fixture's **current pose**, which is the point of pose memory: the engine
  keeps the last resolved `(pan, tilt)` per fixture as engine state (initialized from the
  first move's target, so a show's first cue is a snap, not a sweep from an unknown place).
- `duration` is the travel time and is required, as every duration is. **When the travel
  ends, the pose holds.** A mover that has arrived does not snap anywhere when its effect's
  duration expires; the engine goes on emitting the held pose from pose memory until another
  move (or a `clear`) changes it. This is the one place the explicit-durations model
  reads differently — the effect's *contribution* is bounded, the fixture's *state*
  persists, exactly as a real fixture's does — and it is the only sane behaviour: the
  alternative writes pan/tilt to nothing, and the fixture sits wherever OLA's last frame
  left it, which is the same thing with no model behind it.
- `easing: linear | smooth` (smooth = ease-in-out); default `smooth`.
- Movement interpolates in **physical space** (degrees) at the tick, then resolves — never
  in DMX space, which is what made 8-bit chases look stepped.
- **Slew**: when the fixture type declares `movement { max_pan_speed }`, the tick clamps
  the per-tick delta to it, so a cue that asks for more than the fixture can do arrives late
  rather than commanding a jump the hardware would smear anyway. Undeclared = unclamped (the
  fixture applies its own limit); lint still warns using the conservative default (§14.4).
  Built, this needed two memories, not one: where each mover *is* (the emitted pose, where
  the next `move` starts from) and where it was last *asked* to be (its goal), because a
  clamped mover whose effect has already expired must keep travelling toward the goal on
  frames nobody drives it. The engine's no-effects fast path yields while any mover is
  still short of its goal. A move that expires on a frame commits its destination as that
  frame's intent, so a travel shorter than a tick — or a zero-duration snap — still lands.

Chase, static and the color effects gain nothing; `static pan: 50%` keeps meaning a
normalized channel write, as today. Physical *intent* comes only from `move`, so no
existing cue changes meaning.

### 15.5 Lint

The P1b list (§11) items that waited for show-side syntax arrive with `move`:

- **Unbound focus point**: `focus: "x"` with no `focus "x"` in the current venue.
- **Positional effect against a venue without positions**: a `move focus:` on a group with
  a fixture that has no `position`.
- **Capability**: a `move` on a group with no pan/tilt channels (`capability-gap` grows a
  case).
- **Feasibility**: travel required ÷ duration exceeds the fixture's `max_*_speed` (or the
  default when undeclared — as a weaker "may arrive late" note); target outside range.
- **Precision**: a `move` on a fixture whose pan/tilt has no physical range (§15.2 fallback).

### 15.6 Rich channel syntax for hand-authored fixtures

The P0 grammar that was reverted returns, in `.fixture` files only, now that the resolver
consumes it. `.fixture` = the v2 DSL, whether referential (`from gdtf`) or native:

```
fixture_type "Cheap Mover" {
  channel "pan"  @ 1 fine 2 range -270deg..270deg
  channel "tilt" @ 3 fine 4 range -135deg..135deg
  channel "dimmer" @ 5
  channel "strobe" @ 6 {
    function "open"   0..15
    function "strobe" 16..255 0.5hz..20hz
  }
  channel "red" @ 7
  channel "green" @ 8
  channel "blue" @ 9
  movement { max_pan_speed: 240deg/s }
}
```

`channel_map` stays valid forever (§2 "coexist forever"). A `.fixture` may use either
form; a `.light` fixture file keeps the v1 grammar. `Display` renders whichever form the
file used, so the web UI's future fixture editor round-trips both.

### 15.7 Harness

The rig runs `olad`; the harness already probes it and gates DMX checks on it. The sink is
OLA itself: the harness reads universe state through OLA's client (`GetDmx`) at the tick
rate during a check and asserts on the frames. Checks: strobe function offsets on the
PixelBrick, 16-bit continuity through a slow sweep on a synthetic mover (no coarse-byte
jump across a fine rollover), slew clamp holding a sweep to the declared speed, and focus
resolution on a venue of known geometry (two fixtures, one focus point, expected pan/tilt
computed independently in the check). Playback stays on the loopback: DMX checks run beside
audio, not instead of it.

### 15.8 Slices

| Slice | Contents | Exit |
|---|---|---|
| P1c-1 (internal) | `channel_defs` + movement limits on `FixtureInfo`; `PhysicalState` (pan/tilt, replace-by-layer); resolution in `to_dmx_commands` (range interpolation, 16-bit fanout for physical and normalized values alike); equivalence tests | Existing shows byte-identical; a 16-bit synthetic mover fans out monotonically |
| P1c-2 (shipped) | Pointing math + pose memory + `move` grammar/parser/effect + easing + slew clamp; lint (§15.5, feasibility deferred: the start pose is not known statically); timeline editor `move` form | A movement show authored on one venue plays correctly on a second imported venue (the P1c exit criterion) |
| P1c-3 (shipped) | Rich channel syntax in `.fixture` + `Display` round-trip + docs; `.light` refuses it | Hand-written 16-bit mover moves smoothly |
| P1c-4 (shipped) | Harness DMX sink (olad's web server, `/get_dmx`) + four checks; stage view beams from live pan/tilt with the deck footprint | 41+4 blessed on the rig |

### 15.9 Decisions (settled 2026-09-18)

1. **Pose memory**: hold after arrival. A mover that has arrived keeps its pose until the
   next move or a `clear`.
2. **Home convention**: pan 0 / tilt 0 is the mounting frame's +y axis, level — the stage
   plot's orientation tick. GDTF's rest pose is not assumed; the venue's mounting rotation
   carries the difference.
3. **`move` spelling**: `focus:` / `to:` / `from:` and `pan:` / `tilt:` in `deg`. No arrow
   form.
4. **Undeclared slew**: never clamped by the engine — the fixture applies its own limit —
   and lint warns against the conservative default. A declared `movement { max_*_speed }`
   is clamped.
5. **Rich channel syntax** lands in `.fixture` only; `.light` stays on the frozen v1
   grammar.

## 16. P2 in detail: 3D simulation and export (draft 1, 2026-09-19)

P1 ended with a venue you can import, place, aim and verify on the wire. P2 is the picture
that lets a band play a show against a room they have never stood in, and the way back out:
a venue mtrack owns, handed to a console. The data was kept for this from P1a on (§3, §5):
every GDTF in the library carries its models and beam data; every venue carries transforms.
Nothing here changes the DSL, the engine, or what a show means.

### 16.1 What exists to build on

- **GDTF archives** hold `models/gltf/*.glb` per named model, and a geometry tree:
  `Geometry` nodes with a `Model` and a 4×4 `Position`, `Axis` nodes for pan and tilt (the
  DMX channel's `Geometry` attribute names which), `Beam` nodes with `BeamAngle`,
  `FieldAngle`, `BeamType`, `LuminousFlux`, `ColorTemperature`, and `GeometryReference`
  instances for pixel cells. The description parser reads only enough of this to resolve
  channels today; the archive layer copies nothing out.
- **MVR scenes** carry scenery as `SceneObject` nodes with a transform and a `Symdef`
  whose `Geometry3D` names a file in the archive. In all ten corpus files that file is
  `.3ds`, the 1990s Autodesk format; the MVR spec also allows glTF, which newer exporters
  write.
- **Venues** carry position and rotation per fixture and focus points; the engine carries
  live pose per mover (P1c-4) and the stage view already draws beam footprints from it.
- **The web UI** is Svelte and Vite with no 3D dependency; the built bundle is 1.1 MB.

### 16.2 The rig model

The bridge between GDTF's asset-class data and a renderer is a compact, machine-only
description per fixture type — the same intermediary discipline as the distill cache (§4):

```
RigModel {
  nodes: [ { name, parent, kind: Body | Pan | Tilt | Beam | Cell(index),
             transform: 4×4, model: Some(asset path) | Primitive { w, h, d } } ],
  beams:  [ { node, angle_deg, field_deg, kind: Spot | Wash | ..., flux_lm, cct_k } ],
  pan_node: Option<name>, tilt_node: Option<name>,
}
```

Distilled at import from the geometry tree and written to `lighting/.cache/assets/<archive
hash>/rig.json` beside the copied `.glb` files (and the thumbnail). The cache is rebuildable
and gitignored, as today. A `.fixture` written by hand, or a v1 `.light` type, has no
archive to address a store entry by, so it has no rig file: the metadata says so (`rig:
null`) and the viewer draws the generic one — a box body, a 20° beam — itself. Everything
degrades (§2, DSL scope rule). The rig carries its own warnings (a mode naming a root the
tree lacks, a reference to nothing), logged when it is written.

Pan and tilt: the DMX channel for `Pan` names its geometry — the yoke, on every mover in
the corpus — and `Tilt` names the head. Those become the two rotating nodes. The rotation
axis of an `Axis` node is its local Z in GDTF; the rest-pose convention P1c settled (pan 0,
tilt 0 = mounting +y, level) is applied as an offset at the fixture's root, so a GDTF whose
rest pose points down still aims where the engine says.

Pixel cells: `GeometryReference` instances become `Cell(i)` nodes so the viewer can draw
one lens per pixel; they all show the ganged color until per-cell control exists (§5), and
the picture is honest about that.

### 16.3 The viewer

A **Stage 3D** page (`#/stage`) and a button on the dashboard's stage card that opens it.
three.js, as an npm dependency bundled like everything else in the web UI; no runtime CDN.

- **Space**: the deck as a grid at z = 0 in stage coordinates, the audience edge marked,
  focus points as small markers with labels, an orbit camera with a couple of presets
  (front of house, top). Scenery from the MVR where its geometry is glTF; `.3ds` scenery
  is listed in the import report as not rendered.
- **Fixtures**: the rig model's nodes as glTF meshes (three's `GLTFLoader`, assets served
  from the cache through a path-contained endpoint with a size cap) or primitives, placed
  by the venue's transform, pan and tilt nodes driven by the engine's live pose from the
  existing WebSocket `poses` message.
- **Beams**: one translucent cone per beam node, aperture from the beam angle, colour from
  the fixture's live channels, brightness from dimmer and strobe, additive blending, length
  to the deck or a fixed throw when pointing up — the 3D form of what the stage plot draws.
  A wash with a 25° field looks like a wash; a 5° spot looks like a spot.
- **Feed**: the existing state stream at 20 Hz drives everything; the page subscribes to
  the same stores as the 2D view. Metadata gains the rig model reference per fixture type.
- **Not a lighting simulator**: no photometric rendering, no shadows, no haze model; a
  pre-viz sketch a band can read, not a render an LD would sign.

### 16.4 Export

**MVR export first.** `mtrack export-mvr <venue>` writes a `.mvr` from a venue mtrack owns:
fixtures with name, fixture ID, GDTF reference and mode, address, and transform (stage
meters back to MVR millimetres, the import's re-origin undone), focus points as
`FocusPoint` objects, layers from a tag if the user names one, and every referenced GDTF
embedded from the library. A venue that was imported round-trips to the same patch; a
venue written by hand exports the first time. Native `.fixture` types have no GDTF to embed:
they are written as a generated minimal GDTF (one mode, the channel definitions, no models)
so the console can at least patch them — which is also the seed of **GDTF export**, second.

### 16.5 Out of P2

Per-cell control (the engine has one colour per fixture; pixel effects are a show-DSL and
engine design of their own), OFL import, photometric rendering, and `.3ds` scenery
conversion unless it proves cheap.

### 16.6 Slices

| Slice | Contents | Exit |
|---|---|---|
| P2-1 (internal) | Geometry tree, models and beams in the GDTF parser; rig model distilled and written to the asset cache with the `.glb` files at import; `rig: null` for native types; asset endpoint | The Spiider's rig model names its yoke and head as the axes, its 20 cells (19 pixels and the flower) and their beams, and its meshes; assets served with containment |
| P2-2 (shipped) | Stage 3D page: deck, fixtures from rig models, live pan/tilt, beams from live state, focus markers, orbit camera; dashboard button. The room is always dark; beams are styled by GDTF beam type (spot throws, wash shorter, LED tiles a haze); labels toggle | A move to a focus point visibly lands there in 3D on the corpus's Demoshow venue — verified with screenshots at t=2s (spots on "singer") and t=8s (on "drummer") |
| P2-3 (shipped) | `export-mvr` / `export_mvr`: MVR export with embedded GDTFs and generated minimal GDTFs for native types; stable UUIDs; layers from tags on request; round-trip test on the corpus | Import → export → import gives the same plan — all ten corpus venues merge with nothing changed |
| P2-4 (shipped) | Scenery from glTF MVRs (scene objects, trusses, supports, screens; symbol definitions resolved; transforms with scale kept) into the asset store and the 3D view; `.3ds` reported by the import and the page; docs and screenshots | The docs show a real venue in 3D — Basic_Festival with its glTF scenery |

### 16.7 Decisions (settled 2026-09-18)

1. **three.js is a bundled npm dependency**, loaded only on the Stage 3D page.
2. **`.3ds` scenery is reported and skipped.** Corpus venues render fixtures over a bare
   deck; a reader can come later if the deck matters.
3. **3D is its own page**, reached from the dashboard's stage card.
4. **MVR export before GDTF export**, the generated minimal GDTF serving both.
5. **Per-cell control stays out** of P2.

### 16.8 As built: any venue in 3D, and true size (2026-10-01)

**Any venue.** (The page has since gone: 3D is a view on the venue's stage card,
`#/lighting/venues/<venue>?view=3d` — lighting UI design §13. The source rules below are
unchanged.) The page's venue was part of its address, `#/lighting/stage/<venue>`; a
venue's plot linked there. No venue named, or the engine's current venue, is drawn live as
before. Any other venue is drawn from its file through `GET
/api/lighting/venues/<name>/scene`, which answers in the shape of the websocket's metadata
(per fixture: type, mode, position, rotation, rig path; the venue's focus points and
scenery path), from the files alone, as `/patch` does: loading the system expands every
venue fixture's (archive, mode) and writes its rig to the store, so the paths it names
exist. A fixture whose type or mode does not load has no rig and is drawn generically.
The file view lights every fixture a neutral white at rest; Preview is off for it (it
evaluates against the engine's venue). An unknown name is a 404 and a message, never the
current venue.

**True size.** The world is meters throughout. GDTF (DIN SPEC 15800, "Model", table 32):
"The dimension XML attributes of model (see table 32) are always used, no matter the
scaling and ratio of the mesh file. The mesh is explicitly scaled to this dimension", with
"The length defines the dimension of the model on the X axis, the width on the Y axis and
the height on the Z axis", and a default of 0. Blender DMX (`gdtf.py`, `loadModel`) does
exactly that, per axis, for glb and 3ds alike: it joins the imported parts with their
transforms applied, then sets scale to declared ÷ the mesh's dimensions on each axis
(measured Z-up, after the glTF importer's turn). So the rig's `Model` shape carries the
Model's `size` (`RIG_VERSION` 3), and the scene fits the mesh's bounding box — in its own
frame, node transforms applied, after the Y-up→Z-up turn — to it per axis about the
mesh's origin (`lib/stage/fit.ts`). A Model with any dimension 0 states no size and its
mesh is drawn as the file has it (Blender DMX would flatten it; the corpus has none).
`tests/gdtf_model_size_corpus.rs` measures every glb against its declared size: of 51
(archive, model) pairs across 13 fixture types, 30 agree within 2%, 5 within 10%, and 16
differ by more — all of them pixel or lens models (Astera Hyperion's pixels share one 2 m
tube mesh, up to ×40 too long; Robe Tetra2/TetraX pixel plates ×5 too thick). Fixture
bodies were already true; cells were not.

Two things are conventions, not measurements: a beam's angle is the GDTF's, its length is
capped by beam type (spot 24 m, wash 8 m, others 0.9 m); and the deck is an extent around
the fixtures and focus points (at least 8 × 6 m, 1 m margin, widened by MVR scenery), not a
stored venue size.

## 17. P3 in detail: per-cell control (draft 1, 2026-09-19)

Every pixel fixture mtrack imports today is ganged: the first cell's channels are the
fixture's and the other cells mirror them, so a Spiider with nineteen lenses shows one colour
(§5). That was the honest P1 answer and it is still the right default — a tag-based show that
says `bars: static color: "red"` should light every cell red. P3 adds the other half: a show
that wants to run something *across* the cells can say so, and the engine, the wire, the stage
plot and the 3D view follow. Nothing changes for a show that does not ask.

### 17.1 What exists to build on

- **The distiller** already finds the cells: identical geometry sections repeating an
  attribute (§5). It knows each section's geometry name and byte offsets; it folds them into
  `ChannelDef::mirrors` and throws the per-section identity away.
- **The rig model** (§16.2) keeps the cells as `Cell(i)` nodes with their transforms, from the
  same `GeometryReference` names — so cell positions relative to the fixture are known, and the
  3D view already draws one lens per cell.
- **The engine** keys everything by fixture name: effects resolve a group to fixture names,
  compute one `FixtureState` per name, merge by layer, and write DMX per fixture. Chases order
  their targets spatially from the venue's positions (`spatial_order`). Everything a cell needs
  is what a fixture already has, minus pan and tilt.
- **The wire**: `resolve_normalized` fans one value out to the owner and its mirrors.

### 17.2 The model: cells on the fixture type

A fixture type gains `cells`, distilled at import beside the ganged channels:

```
Cell { name: String, channels: HashMap<String, ChannelDef>, offset: Vec3 }
```

`name` is the GDTF geometry name (`P3 Zone2`), the same name the rig model gives the lens;
`channels` are the cell's own byte offsets, without mirrors; `offset` is the cell's position
in the fixture's frame, meters, from the geometry tree (the same transform chain the rig
model carries). Cells are listed in document order, which is the manufacturer's numbering.
The ganged channels stay exactly as they are, mirrors and all: a fixture with cells still has
`red` at the fixture level, and it still fans out. `DISTILLER_VERSION` becomes 3 so caches
regenerate. A `.fixture` written by hand can declare cells with the rich syntax:

```light
fixture_type "Cheap Bar" {
  channel "dimmer" @ 1
  cell "1" at (-0.3, 0, 0) { channel "red" @ 2  channel "green" @ 3  channel "blue" @ 4 }
  cell "2" at (0, 0, 0)    { channel "red" @ 5  channel "green" @ 6  channel "blue" @ 7 }
  cell "3" at (0.3, 0, 0)  { channel "red" @ 8  channel "green" @ 9  channel "blue" @ 10 }
}
```

The fixture-level `red`/`green`/`blue` are derived: the first cell's, mirroring the rest — the
loader builds them, so a hand-written bar behaves like an imported one. `.light` refuses the
`cell` keyword, as it refuses every v2 form.

### 17.3 The engine: cells as sub-fixtures

A cell is addressed as a fixture named `<fixture>/<cell>` — `Robe Spiider 12/P3 Zone2` — with
the parent's universe and address, only the cell's channels, the parent's rotation, and a
position of parent position plus the rotated cell offset. It has no pan or tilt. Sub-fixtures
register with their fixture (a few hundred map entries on the largest corpus rig; nothing runs
for them until an effect targets them) and stay inside the engine: the state stream, the live
snapshot, the plot and the venue tools see fixtures only, with per-cell state arriving as the
fixture's `cells` (§17.4). A `move` never expands: cells have no pan or tilt, so `per: cell`
on a move leaves the targets as they are and the lint says so.

A show asks with one effect parameter, `per: cell` (default `per: fixture`):

```light
bars: static color: "blue", duration: 30s, layer: background
bars: chase pattern: linear, direction: left_to_right, per: cell, duration: 30s, layer: midground
bars: rainbow speed: 0.5, spread: 360deg, per: cell, duration: 30s
```

With `per: cell` the effect's targets are the group's fixtures expanded to their cells, in
spatial order — fixtures as `spatial_order` sorts them today, and within a fixture its cells
sorted along the same direction by their stage positions — so a left-to-right chase across
three four-cell bars runs through twelve cells in stage order, crossing from one bar into the
next. A fixture with no cells expands to itself, so a mixed group still works. Effects that
give every target the same value (`static`, `strobe`, `pulse`, `dimmer`) accept `per: cell` as
a no-op, and the lint says it does nothing.

`spread` is the parameter that makes cells worth having for colour effects: for `rainbow` and
`cycle` it offsets each target's phase by its share of `spread` across the ordered targets, so
`spread: 360deg` paints one full rainbow along the bars and `spread: 0deg` (the default) keeps
today's behaviour. It works `per: fixture` too, across the group.

**Merging.** A cell's state sits on top of its fixture's: at DMX time each cell channel is
resolved as the layered merge of the fixture-level channel state (the bed, today's path) and
the cell's own state, with the same layer and blend rules as everything else. So a blue bed
on the whole bar with a midground chase per cell gives a blue bar with a bright pulse running
along it. Pan and tilt never go per cell. `mirrors` stay for the fixture-level path; with
cells present, DMX generation walks cells rather than mirrors so each cell gets its own bytes.

### 17.4 Surfaces

- **State stream**: a fixture's state message gains `cells: { name: channels }` when any cell
  differs from the fixture; the stage plot draws such a fixture as a segmented disc (or a bar,
  when the cells lie along a line), and the 3D view drives each `Cell` node's lens by name.
- **Lint**: `per: cell` on a group with no cells (`cells-absent`); `per: cell` on an effect
  that cannot vary across targets (`per-cell-no-effect`); `spread` on an effect that does not
  take it.
- **Harness**: a `dmx-output` check with a three-cell synthetic bar: a per-cell chase produces
  three distinct byte patterns on the wire in the right order; the same chase `per: fixture`
  produces one.
- **Import report**: the ganging line gains "N cells; address them with `per: cell`".

### 17.5 Out of P3

Matrix (2D) patterns beyond spatial order — a chase across a tile wall still runs in stage
order, which is a row-major sweep; true 2D patterns (rings, wipes by axis) are their own
effect family. Per-cell `move` (nonsense). Colour macros and the GDTF `Pattern`/`Flower`
effects channels, which stay as plain channels a `static` can name. `spread` runs along the
stage from stage-right to stage-left (the chase's `left_to_right` order); a spread along a
vertical or upstage run of cells needs a direction of its own, later. Spatial order needs
every target placed: one unplaced pixel fixture in a group puts the whole group, cells
included, in list order, as it does for a chase today.

### 17.6 Slices

| Slice | Contents | Exit |
|---|---|---|
| P3-1 (internal) | `Cell` on the fixture type; distiller records cells with offsets; `cell` blocks in `.fixture`; cache v3; rig and distiller agree on names | The Spiider's 19 cells distill with positions matching its rig model's lenses |
| P3-2 (shipped) | Sub-fixture registry, `per: cell` and `spread` in grammar, parser, engine; cell-aware DMX merge; lint; harness check | The three-cell chase check passes on the rig; existing shows produce byte-identical DMX |
| P3-3 (shipped) | State stream cells, segmented plot, 3D lenses per cell, docs, screenshots | A per-cell rainbow reads along the Spiider's lenses in 3D |

### 17.7 Decisions (settled 2026-09-19)

1. **Cells are sub-fixtures named `fixture/cell`**, reusing every per-fixture path.
2. **`per: cell` is an effect parameter**, not a group property.
3. **`spread` ships in this phase** for `rainbow` and `cycle`, per fixture and per cell.
4. **Cell names are the GDTF geometry names**, in document order.
5. **Hand-written `cell` blocks in `.fixture` are in scope.**

## 18. Pointing convention: GDTF's, not ours (draft 1, 2026-09-19)

### 18.1 The finding

After #451 the pointing pipeline is verified from files to bytes against hand-worked
numbers — but every number, and the harness check, and the Stage 3D picture, assume the
convention §15.3 chose: pan 0, tilt 0 looks along the mounting frame's +y, level, and the
venue `rotation` absorbs whatever the fixture's own rest pose is. Nothing external had been
checked against that. With no movers on hand, the check was made against the two external
readings that exist:

- **The GDTF spec** (`gdtf-spec.md`, Models): "The device shall be drawn in a hanging
  position displaying the front view. That results in the pan axis is Z aligned, and the
  tilt axis is X aligned." Coordinates are right-handed, Z up, "0,0,0 – center base plate".
  Beam geometries: "The beam geometry emits its light into negative Z direction." The spec
  does not state the sign of a positive pan or tilt.
- **Blender DMX** (open-stage/blender-dmx, `fixture.py`), the community's reference GDTF
  renderer: a channel's physical value (linear over `PhysicalFrom..PhysicalTo`) is applied
  as-is — `rotation_euler[2] = pan` on the yoke, `rotation_euler[0] = tilt` on the head,
  and the head's target is `Euler((tilt, 0, pan), "XYZ")` applied to `(0, 0, −L)`. That
  is: rest is straight down along −Z, positive pan is a right-hand rotation about +Z
  (counter-clockwise seen from above), positive tilt a right-hand rotation about +X, and
  `R = Rz(pan)·Rx(tilt)`.
- **Real files** agree that tilt 0 is the middle of travel, not level: Robe Esprite tilt
  `131.8 → −131.8`, Spiider `110 → −110`, Martin MAC Viper AirFX `134 → −134`. Pan ranges
  carry the manufacturer's direction in their sign: Robe `−270 → 270`, Martin `270 → −270`.
  Those signs only mean something against an absolute convention, which is Blender's.

Our resolver hands `aim()`'s degrees straight to those ranges. So on a real fixture:

- **tilt is 90° off** — our "level" is GDTF's "straight down", and
- **pan is mirrored** — ours is positive toward local +x (clockwise from above), GDTF's is
  counter-clockwise.

The venue `rotation` cannot absorb this. A mounting rotation is a fixed frame applied
outside the joints; the tilt offset lives *between* the pan and tilt joints, and the pan
sign is a reflection. For the golden test's M1 (rear truss, aimed at the drummer at
`(0, 2.8, 1.4)`), the bytes we send would put a real head's beam on the deck at
`(3.2, 5.3, 0)`, 4.1 m from the target, the wrong side of the stage.

Stage 3D did not show this because its pose mapping (`panZ = −pan`, `tiltX = tilt + 90`)
was written to make the picture agree with our convention — it papers over exactly the two
discrepancies. The harness check `a_focus_point_resolves_through_the_venue` computes its
expectation from `aim()` and so could not see it either. The §15.3 claim that "GDTF's own
rest pose is not assumed" was true of the math and false of the bytes.

A second consequence, in our favour: the MVR importer passes a fixture's matrix through as
`rotation` unchanged. An MVR venue therefore already describes mountings in GDTF's terms —
a hung mover yawed to face downstage is `rotation (0, 0, 180)`, exactly what
`basic_festival.venue` holds — and the current pointing math misreads every one of them.
Under GDTF's convention the importer is correct as it stands.

### 18.2 The convention (proposed)

Pose degrees are GDTF physical degrees. For a fixture with mounting rotation
`R = Rz·Ry·Rx` (unchanged, degrees about X, Y, Z in that order):

```
direction(pan, tilt) = R · Rz(pan) · Rx(tilt) · (0, 0, −1)
                     = R · (−sin pan · sin tilt,  cos pan · sin tilt,  −cos tilt)
```

- Rest (`pan 0, tilt 0`) is the mounting frame's −Z: straight down for a hung fixture.
- Positive pan turns the head counter-clockwise seen from above (+Z, right-hand rule).
- Positive tilt swings the beam from −Z toward +Y (right-hand about +X).
- A `.fixture` file's `range` is in the same degrees, so a hand-written mover with the
  datasheet's `tilt −135deg..135deg` behaves like its GDTF.
- `rotation` in a `.venue` is the mounting as GDTF models it: a hung mover is `(0, 0, yaw)`,
  a floor-standing one is `(180, 0, yaw)`, and a PAR that points where it should is one
  whose −Z points there.

The inverse has two solutions, as every desk knows: `(pan, tilt)` and
`(pan + 180°, −tilt)`. With `d_local = Rᵀ · normalize(target − p)`:

```
tilt  = ±acos(−d_local.z)                       # magnitude; sign picks the solution
pan   = atan2(−d_local.x, d_local.y)             # for tilt ≥ 0; +180° for tilt < 0
```

The solver keeps both, drops any whose tilt is outside the fixture's range, applies
`nearest_pan` to each, and takes the one whose pan is nearest the remembered pan
(§15.4) — the head's current pose, not a fixed home. Ties go to the smaller tilt change.
A target on the pan axis (straight down or up) keeps the current pan.

### 18.3 What changes

- `effects/pointing.rs`: `aim`, `direction` and the round-trip property under the new
  convention; a `solutions()` returning both, and the selection rule above in
  `processing::target_pose`.
- `stage/rig.ts`: `poseRotations` becomes identity (`panZ = pan`, `tiltX = tilt`) and
  `rootTiltX` is 0 for every rig — a GDTF PAR at rest points down, as the file says. The
  plot's orientation tick (drawn from yaw, meaningful only under the old convention) is
  replaced by the beam footprint every placed fixture already gets from `PoseSnapshot`;
  a static fixture's footprint is `direction(0, 0)` through its mounting.
- MVR import: unchanged. MVR export: unchanged (it writes the same matrix back).
- Hand-authored venues under the old convention are re-authored, by hand, with the docs:
  `examples/lighting/venues/kellys_basement.venue`, the harness venue, the golden test's
  venue. There is no migration tool (a rotation cannot be translated without knowing what
  the author meant).
- Docs: the convention paragraph in `configuration.md` and `effects.md`; a diagram of a
  hung mover with pan and tilt arrows, since this is the paragraph a venue author will
  read with a fixture in one hand.

### 18.4 Verification, this time against something external

1. **Kinematic cross-check, in `cargo test`.** For every rig in the local corpus (583) and
   for a spread of placements, rotations and targets: run `aim()`, then push the degrees
   through the rig's joints exactly as Blender DMX would — yoke about its local Z by pan,
   head about its local X by tilt, beam along the lens geometry's −Z, every node transform
   from the GDTF — and assert the beam vector hits the target. The forward kinematics share
   nothing with `pointing.rs` but the spec's definitions.
2. **Golden numbers re-derived by hand** for §18.2, with the working; the M1 case above
   becomes the first one, and the 4.1 m miss becomes a test that the old bytes are *not*
   produced.
3. **The harness check keeps its shape** but its expectation is written down as bytes
   from the hand derivation, not from `aim()`.
4. **Blender DMX as an oracle**: `tools/blender-dmx-check.py` drives Blender DMX headless
   — a real GDTF, the venue's mounting, mtrack's bytes — and reads the beam emitter's
   world ray back from Blender's scene graph. Done 2026-09-20 for the Viper (hit, 0.1 mm at
   5.9 m) and the MagicDot SX (which found the matrix reading above).

### 18.5 Decisions (settled 2026-09-19)

1. **Adopt GDTF's convention for pose degrees** (rest −Z, pan +about +Z, tilt +about +X),
   for movers and static fixtures alike, in `.fixture` ranges as in GDTF.
2. **`rotation` is the GDTF mounting**; MVR import stays as it is; old hand-written
   venues are re-authored by hand, no migration tool.
3. **Both inverse solutions are kept and the nearest-pan one wins**, within tilt range,
   ties to the smaller tilt change.
4. **The plot's orientation tick goes**; every placed fixture shows its beam footprint.
5. **The kinematic cross-check against the corpus rigs is the gate** for this change, and
   stays as the permanent independent test of the convention.

### 18.6 Aiming through geometry (follow-up, 2026-09-19)

The corpus cross-check (§18.4.1) found one rig in 56 that the plain convention cannot
aim: the Ayrton MagicDot SX yaws its `Yoke` geometry 90° about Z in the file, so its tilt
plane is the base's X–Z, not Y–Z. That is the manufacturer describing the fixture, and the
right response is to follow it. Every rig's joints are now reduced to an **aim
calibration** when the fixture type loads:

```
direction = R · pre · Rz(pan + pan_offset) · Rx(tilt + tilt_offset) · (0, 0, −1)
```

`pre` is the product of the geometry rotations from the root down to and including the
pan node; `pan_offset` the yaw between the pan and tilt nodes; `tilt_offset` the lens's
rest angle in the head's Y–Z plane. The closed form still applies, in the calibrated
frame. A geometry that does not reduce — a tilt axis not perpendicular to the pan axis, a
lens outside the tilt plane — is logged and the plain convention stands in, so nothing is
worse than before. The identity calibration is the common case and the `.fixture` case.

Reading (corrected 2026-09-20): a GDTF `Position` matrix is four rows with the translation
in the fourth column, and **the first three values of each row are a node axis** — the
stored 3×3 is the transpose of the rotation that takes the node's frame into its parent's.
That is how Blender DMX reads it (`to_3x3().inverted()` after `Matrix(position.matrix)`),
how MVR's `{u}{v}{w}{o}` spelling is defined, and the only reading under which the
corpus's rotated `Beam` geometries (the lenses of ROXX's `CLUSTER B4-FC` and `CLUSTER
B2-FC` blinder bars, yawed 180°) send their light out of the fixture rather than back
through it — a survey over every beam under a rotated geometry in the local corpus found
those two fixtures deciding for this reading, three indifferent and none for the other. The first draft of this section read the rows as matrix rows
and had the MagicDot's yoke as `Rz(−90°)`; aimed in Blender DMX with mtrack's bytes it
missed the target by 3.4 m, while the Viper (identity rotations throughout) hit it to
0.1 mm. The yoke is `Rz(+90°)`. The parser now reads every 4×4 this way, so the rig, the
calibration, cell positions and the 3D view all follow; `RIG_VERSION` 2 and the distiller
version bump regenerate the caches. The corpus check aims through each rig's calibration
and requires every calibrated rig to agree to 0.01°, and `tools/blender-dmx-check.py`
drives Blender DMX headless for the manufacturer's-renderer check on any fixture.

Addendum (follow-ups, 2026-09-19): the calibration also carries the three translations of
the chain — mount to pan joint, pan joint to tilt joint, tilt joint to lens — so the beam is
aimed from the lens rather than the mounting point (`origin(pose)` in `AimCalibration`; the
solve is repeated from the lens's position at the previous solution until it settles, four
rounds being far more than a head's length over metres of throw needs). The plot's footprint
starts from the lens too. And a song with no audio now ends when its last effect has run
its course rather than when its last cue fires (`LightingTimeline::show_end`), bounded to
the audio's length when there is audio so those songs end exactly as before.

## 19. GDTF export: what MVR export needs, and no more (decided 2026-09-19)

### 19.1 The question

P2-3's MVR export embeds a generated GDTF for every native fixture type — a hand-written
`.light` or `.fixture` — so that a console can patch the venue. A phase of "GDTF export
proper" was drafted: a spec-valid generator with synthesised mover geometry, cells,
defaults, an `export-gdtf` command and MCP tool, and a strictness checker as the oracle.

### 19.2 The decision

**mtrack is not a fixture-modelling tool, and will not become one.** A standalone GDTF
export is a fixture-profile authoring surface; consoles have their own, and the right file
for any fixture is the manufacturer's, from GDTF-Share, imported. Synthesising geometry —
yoke offsets, beam angles, body sizes — would be mtrack inventing physical facts about a
fixture it knows nothing physical about. Neither is wanted.

What *is* wanted is that the GDTF embedded in an exported MVR is valid, so a strict console
does not reject the venue. Before this the generated file was patchable but not valid GDTF:
every attribute under one `Control` feature, two strobe attributes referenced but never
declared, every channel's `InitialFunction` a dangling link, DMX values in the wrong byte
notation, a mover homed at the end of its pan travel, a hand-written pixel bar's cells
dropped so the footprint was wrong, names unchecked against the spec's charset, no
revision. And mtrack's own parser, lenient by design (§5), could not tell.

So the scope is a **validity fix on the existing generator**, nothing more:

- Annex B attribute definitions for every channel mtrack canonicalises (feature groups,
  activation groups, physical units, CIE primaries, `Shutter1Strobe`/`StrobeRandom`
  declared with their main attribute); custom channels stay PascalCase under
  `Control.Control`.
- `InitialFunction` names the real first function; DMX values in byte-mirroring notation
  on the coarse byte; a gap between authored function ranges filled with a `NoFeature`
  function (and the distiller reads one as a gap, `DISTILLER_VERSION` 4); `Default` and
  `Highlight` with intent (dimmer and colour dark at home and full when highlighted, pan
  and tilt at the centre of travel, a shutter on `open`).
- Cells as a template geometry plus one `GeometryReference` per cell with its `Break`
  offset and the cell's authored position — the one physical fact the DSL states — so the
  footprint is the whole bar and the cells come back on import. Mirrors are never written
  directly.
- Names held to the spec's charset, a non-empty `ShortName`, a `Revisions` entry saying
  the file has no physical model and where to get one, the archive named `mtrack@<Name>`.
- **No geometry beyond a body**: no axes, no beam, no models, no sizes. A console patches
  and controls the fixture; it does not move a picture of it. The file says so.
- **No `export-gdtf` surface.** A referential type is embedded as its archive, as before.

### 19.3 Verification

The spec is the oracle. `gdtf::strict::check` reads a description by the spec's rules —
mandatory sections in order, every node link resolving, `Name` charset, DMX values well
formed, offsets unique per break — and gates every generated file in the unit tests.
Round trips through the distiller confirm channels, functions, ranges and cells survive.
Run over the 46 archives in the local corpus (ignored tier) it reports 25 clean; the rest
break rules the wild treats as advice (`.` and `[]` in mode names, empty `Offset` for
virtual channels, repeated `NoFeature` channel names — the last two the checker now
allows, having learned them there).

## 20. OFL import: not built (decided 2026-09-20)

The Open Fixture Library was the optional P2 item (§13). Looked at again after §19: OFL is
MIT-licensed and broad, but it cannot export GDTF — GDTF is an import format for it — so
an OFL fixture can only reach mtrack through OFL's own JSON, and that JSON sits at exactly
the level of the `.fixture` DSL (channels, capability types, a few physical facts, no
geometry). An importer would be a second import format to maintain for output no richer
than a hand-written file, for fixtures that increasingly have manufacturer GDTFs anyway.

**Decision:** no OFL importer. The translation is documented as a recipe
(`configuration.md`, "From an Open Fixture Library definition") with the capability-to-
channel mapping, and an agent working through mtrack's MCP tools can perform it from OFL's
JSON export. Manufacturer GDTF first, hand-written or agent-written `.fixture` second,
mtrack never modelling fixtures itself.

## 21. A fixture type is the fixture, not one of its modes (draft 1, 2026-09-30)

*Superseded in part by §22: there is no default mode, and the type line names none.*

### 21.1 The finding

A referential fixture type pins an archive **and a mode** (§4.1), so what mtrack calls a
fixture type is one DMX personality of a fixture. The Fixtures page shows it that way:
`Astera-PixelBrick` is `pb15.gdtf` at "8: RGBS", and nothing on the page says the brick
has other modes or what they would let a show do. To learn that, the archive has to be
uploaded again and the import picker read.

That is not how anyone thinks about a fixture, and it is not how MVR states a rig: there
the fixture type is the `GDTFSpec` and the mode is a property of each patched fixture
(`GDTFMode`, §6). mtrack folds the two together on import, which is why
`name_fixture_types` has to invent names like `Name (Mode)` when one file patches a
fixture in two modes, and why changing a rig's mode means importing a second type and
re-pointing every venue line at it.

The expectation, as stated: *a fixture type should be clear on what capabilities are
possible for that fixture.*

### 21.2 What changes

**The type is the archive.** The mode on the type line becomes the type's *default*, and a
venue fixture may choose its own:

```
# lighting/fixture_types/astera_pixelbrick.fixture — unchanged, and still valid
fixture_type "Astera-PixelBrick"
  from gdtf("lighting/library/pb15.gdtf", mode "8: RGBS")
{
}

# a venue: seven bricks in the type's default mode, one in another
fixture "Brick1" Astera-PixelBrick @ 1:1
fixture "Brick8" Astera-PixelBrick mode "9: RGBWS" @ 1:29
```

- `mode "<name>"` on a venue fixture line, after the type. Matched as MVR modes are
  (§6: exact, then normalized with a warning; never by footprint here, there is no
  patched count to match against). Absent, the fixture takes the type's default.
- The mode on the type line stays, and stays optional to *omit* only when every fixture
  of the type names its own — a type with no default and a fixture with no mode is a
  load error naming both.
- A native type has no modes. `mode` on a fixture of one is a load error, not ignored.
  mtrack does not grow multi-mode syntax for hand-written types (§19: not a
  fixture-modelling tool).
- The type's body — movement limits today — applies to every mode. Those are facts about
  the fixture, which is what the body was for.

Every existing `.fixture` and `.venue` means what it meant. Nothing is migrated.

### 21.3 Underneath

Less than it looks, because the engine already works per fixture:

- **Registry.** `LightingSystem::fixture_types` is keyed by type name and holds one
  expansion. It becomes type name → the modes in use, each expanded on demand.
  `FixtureInfo` already carries its own channels and cells, so the effect engine, the
  resolution layer and the DMX writer do not see the change.
- **Cache.** `DistillCache::key` already hashes the mode with the archive, the type's name
  and the overrides; `rig_path` already keys the rig by archive and mode. No format
  change, no version bump. Prewarm fills the modes the venue uses, not every mode.
- **Footprint.** The fit report reads a fixture's capabilities from its own mode instead
  of its type's. Nothing today checks a venue for two fixtures patched over each other;
  while the footprint was a fact of the type that was a typing mistake, and once a
  per-fixture choice changes it, it is one click away. A patch-overlap check (load warning
  and readiness line, naming both fixtures and the addresses) lands with slice 1.
- **Stage 3D.** The fixture metadata already names a rig per fixture.

### 21.4 Import and export

- **`import-gdtf`.** Writes the same file. `--mode` (and the UI picker) chooses the
  *default*; it stops being the only mode the type can ever be.
- **MVR import.** One `.fixture` per embedded GDTF, not per (GDTF, mode). The default is
  the mode most fixtures of that type use in the file; fixtures in any other mode get
  `mode "…"` on their venue line. The `Name (Mode)` disambiguation goes; the archive-stem
  one stays for two different archives with one fixture name. A merge (§4.2) that finds a
  fixture's mode changed updates the line's `mode`, as it updates an address.
- **MVR export.** `GDTFMode` is the fixture's mode. One embedded GDTF per type, as now.

### 21.5 Surfaces

- **Fixtures page.** A GDTF type's page is the fixture: 3D render, every mode with its
  footprint, cells, what a show can do in it and its channel map, the default marked, and
  which venue fixtures use which mode. The read-only half of this (render, mode list) is
  built ahead of this section and does not depend on it.
- **Venue inspector.** A mode select on a fixture of a GDTF type, listing the modes with
  footprints. Choosing one whose footprint runs over a neighbour's addresses is refused
  with the neighbour named (the slice 1 check, asked before the save).
- **Readiness / fit.** Unchanged in shape; per-fixture as they are.
- **MCP / CLI.** Whatever reports on a fixture type by name gains an optional mode;
  `import-gdtf --mode` keeps its spelling and now means the default.

### 21.6 Decisions (settled 2026-09-30)

1. **Adopted.** The type is the fixture; the mode is the venue fixture's. The alternative —
   leave the model alone and let the Fixtures page show the whole archive behind each pinned
   type — answers "what can this fixture do" and nothing else: a second mode is still a
   second type.
2. **The type line keeps a default mode.** Requiring a mode on every venue fixture is the
   purer model, and it would rewrite every referential `.fixture` and every venue line that
   uses one for a rig that is nearly always in one mode.
3. **MVR import's default is the most-used mode in the file**; fixtures in any other mode
   carry `mode "…"` on their line. A tie goes to the mode that sorts first, so an import is
   reproducible.
4. **Nothing folds an older two-types-for-two-modes project.** `.fixture` and `.venue` have
   not shipped in a release, so there is none to fold; such files keep loading as what
   they say.

### 21.7 Slices

1. Grammar, parser, `Fixture` gains an optional mode; registry keyed by (type, mode);
   load errors; fit per fixture; the patch-overlap check. No surface changes.
2. MVR import, merge and export carry the mode per fixture.
3. Venue inspector mode select; Fixtures page "used by" per mode; docs.

## 22. A GDTF in the library is a fixture; a venue fixture says its mode (decided 2026-10-01)

### 22.1 The finding

§21 made a fixture type the whole archive, and the surfaces did not follow. Importing a
GDTF in the web UI still asked for a mode and a name before anything existed; the
fixture's page showed "Saved as astera_pixelbrick.fixture" and offered the file as text;
type pickers marked a type "(no default mode)" as though something were unfinished. To a
user that is a second thing to make — a translation of the GDTF into mtrack's terms — when
the GDTF already says everything. Stated as the requirement:

- Import a GDTF, then go to a venue and add a fixture in **any** of its modes, having done
  nothing else.
- From the UI there is no distinction between the GDTF and a fixture made from it.
- The `.fixture` file of a GDTF type is an implementation detail and is shown nowhere.

### 22.2 The decision

**A GDTF in the library is a fixture.** mtrack's files are the source of truth everywhere
else — a directory with a song file is a song — and a `.gdtf` copied into
`lighting/library/` that was not a fixture until something "imported" it would be the one
place a file on disk needs a ceremony. So:

- **The archive alone is a type.** At load, every `.gdtf` in `lighting/library/` that no
  `.fixture` file points at is registered as a fixture type: named from the archive's own
  fixture name (the importer's rule), with no movement limits. Nothing is written beside
  it.
- **Import is a copy.** Choosing an archive in the web UI, or `mtrack import-gdtf <file>`,
  validates it and puts it in the library. No mode, no name, no second file. The same bytes
  again change nothing; a file of the same name with other bytes is refused, since venues
  may already depend on it.
- **The `.fixture` file is for what a GDTF does not say**, and only then: a different name,
  a mover's speed limits. Changing one of those on the fixture's page writes
  the file; a fixture nobody has changed has none. It is mtrack's record — never named,
  shown or offered as a file. An archive a record points at is the fixture the record
  names, not a second one.
- **Names.** Two archives that state the same fixture name, neither with a record: the one
  whose file name sorts first keeps the name, the other is registered as `Name (stem)`, and
  both are named in a load warning and in readiness. Renaming either from its page writes a
  record and pins both. The import surfaces see the collision coming and say what the
  newcomer will be called, and write a record pinning that name so a file added
  later cannot rename it under a venue.
- **Parsing stays at the boundary (§3).** A name is read from an archive once per content
  hash and kept in the cache; a new or changed archive is parsed at load, loudly, never at
  a cue. An archive that does not parse is not a fixture and is reported by file name; it
  does not stop the rest.
- **There is no default mode.** A venue fixture of a GDTF type always says its mode:
  `fixture "Brick1" Astera-PixelBrick mode "8: RGBS" @ 1:1`. This replaces §21's default on
  the type line (§21.6 decisions 2 and 3). A default was the last piece of translation — a
  thing set on mtrack's side of the GDTF before a venue line meant anything — and it made a
  line's meaning depend on a file elsewhere: changing it re-moded every fixture that leaned
  on it, which needed a confirm to be safe. Now a line means what it says. `from gdtf("…")`
  takes no mode; one that still has it is refused with a message saying where the mode goes;
  a GDTF-type fixture with no mode is a load error that lists the archive's modes.
- **Every mode is there in the venue.** The venue form and the inspector offer every mode
  with nothing to set up; a new row takes the previous row's mode when it is the same type,
  else the first mode mtrack can drive, so Add Fixture then Save is always a valid line.
- **MVR import writes the mode on every line** and, having no default to record, no
  `.fixture` at all — unless a name must be pinned (above).
- **Delete removes the archive** (and the record, if there is one), unless another record
  points at the same archive. If venues use the fixture the confirm says which and how
  many, and that they will stop loading.
- **CLI and MCP follow.** `import-gdtf <file>` copies into the library; `--name` writes a
  record with it; `--mode` is gone; listing modes without importing is an explicit flag.

### 22.3 Considered and not done

**Always writing the record at import.** The first cut of this section kept a `.fixture`
per archive, written at import and hidden. It changed no loader code, and it left a GDTF
copied into the library by hand as a file that is not a fixture — against how every other
mtrack file works. Rejected for that.

**No record at all.** The name venues use and a mover's speed limits have to live
somewhere the user can change them; a file beside the others is where mtrack keeps such
things. It exists only when there is something in it.

## 23. A fixture's own beam angle, and light on the deck (as built 2026-10-02)

### 23.1 The finding

PixelBricks on the floor, aimed up at the band, with a diffuser fitted. On the real stage
the floor in front of them takes their colour; in 3D each was a 13° cone into the air and
the deck stayed dark, with a caveat saying their beams "miss the deck". Two things were
wrong. The GDTF describes the bare lens, and nothing said a unit had a diffuser on it. And
the scene asked where a beam's *centre* lands, when a wide beam from floor height puts its
whole lower half on the floor without its centre ever meeting it.

### 23.2 `beam_angle` on the venue fixture

    fixture "Brick1" Astera-PixelBrick mode "9: RGBWS" @ 1:29 position (1, 0.5, 0.1) rotation (120, 0, 0) beam_angle 60

Degrees, greater than 0 and at most 180; absent is the type's own angle. It is on the venue
fixture, not the fixture type, because a diffuser is fitted to a unit: the same type can be
in a rig with and without one. It is a drawing hint and nothing else — the engine carries
it to the web UI (metadata, the venue's JSON, `/scene`) and reads it nowhere. Like position
and rotation it makes the venue a `.venue` file. MVR has no place for it: export does not
write it, and a re-import keeps it on every fixture that survives, without listing it among
the hand edits to choose (it cannot conflict with the file). The inspector on the Venues
page edits it.

The field angle follows: the type's own field-to-beam proportion when its GDTF states both
(trusted up to 2), else 1.6, capped at a half-space. A cone in the air is drawn no wider
than 120°.

### 23.3 Light on the deck

The cones stay: they are the beam in the air (haze), and they are how a mover's aim reads.
The deck gains what the same beams do to it (`lib/stage/decklight.ts`). At each point of
the deck, for each lit beam: full inside the beam angle, fading to nothing at the field
angle; outside that a 2% spill (lens scatter, the housing's glow), the same for any beam;
times the cosine of incidence, over distance squared (no nearer than 0.3 m). It is
part of the deck's own material — three's standard one, with a sum over up to 64 beams from
a float texture (the strongest are kept past that) added to its shader as the surface's
glow — real lighting for the one surface that matters, with no per-light cost anywhere
else. (As first built it was a second, additive surface on the deck's plane. Two surfaces
on one plane do not agree about which is in front from one camera position to the next, so
the light broke into stripes whenever the camera moved; one surface cannot.) The formula is also plain TypeScript, tested
as numbers.

Brightness is relative, not photometric. Every fixture is taken to put out the same light,
so the same fixture through a wider beam is thinner and a narrow beam is brighter (beams
under 8° count as 8°); a fixture's lenses share its light. GDTF's `LuminousFlux` is not
used: too many files leave it at the default. The sum is compressed on its brightest
channel (level ÷ (level + 0.3)), as an eye adapts, so a strong light saturates without
changing hue. The unit is a 25° fixture straight down from 4 m.

### 23.4 Not done

- **Bounce.** Light coming back off the band, the backline and a backdrop is not modelled.
  The spill term tints the whole deck faintly, which reads a little like it and is not it.
- **Scenery, truss and the band are not lit**, and nothing casts a shadow. Real spot lights
  would do both and cost per light per pixel on every surface; shadows a render pass each.
- **The "beams miss the deck" caveat is gone.** A beam aimed up is usually on purpose, and
  with the deck lit by the cone rather than the centre ray, "misses" no longer describes
  anything.

## 24. The strobe curve: how a rate in hertz becomes DMX (as built 2026-10-02)

mtrack used to put every strobe rate through one formula: linear in the flash *period* across
the strobe function's DMX range (10 Hz on the PixelBrick's 0.4–25 Hz over 7–255 → 248). That
was measured right on real PixelBricks, whose GDTF says otherwise (linear in Hz: 10 Hz → 104),
and it is wrong for a fixture that does what its file says. Robe's files go further and give
their strobe a 10–12 step table that is neither. The file cannot tell us which units lie, so
the curve is a setting of the fixture type.

- **Model.** `StrobeCurve { Period, Linear, Declared }` (`lighting::types`). `FixtureType`
  holds the stated curve as `Option` (none = automatic) and answers
  `effective_strobe_curve()`: stated, else `Declared` for a GDTF-sourced type (the GDTF
  spec's reading: the function's table, linear in Hz when it has only endpoints) and `Period`
  for a hand-written one (mtrack's behaviour before the setting; nothing declares a curve
  for it). The venue loader puts the effective curve on `FixtureInfo::strobe_curve`, beside
  the movement limits.
- **The table.** `ChannelFunction` gained `steps: Vec<FunctionStep>` (`dmx_from`, `dmx_to`,
  `from`, `to` in Hz). The GDTF parser keeps each ChannelFunction's ChannelSets; the
  distiller (`strobe_steps`) turns a `Shutter*Strobe` function's sets into steps — DMXFrom
  to the next set's DMXFrom − 1 (the last to the function's end), PhysicalFrom..PhysicalTo
  (a missing PhysicalTo holds PhysicalFrom); sets with no physical value bound their
  neighbours but are not steps. The cache format grew, so `DISTILLER_VERSION` is 8. The
  expansion's cache key is unchanged by the curve: it changes no channel, and is set on the
  expanded type after the cache read.
- **The one normalisation site** (`engine/processing.rs`, `apply_strobe`). `Declared` with a
  table: the first step in DMX order whose Hz range holds the rate, interpolated inside it;
  a rate in a gap or past either end goes to the nearest step end (`declared_dmx`); the byte
  is rounded and sent at the centre of its bin so truncation lands on it. `Linear`, and
  `Declared` with only endpoints: one step from the function's own endpoints and DMX range,
  so a descending function (Martin's 20→1 Hz) is followed in its direction:
  `DMX = from + (hz − hz_from)/(hz_to − hz_from) × (to − from)`, clamped. A v1 type with no
  function in hertz keeps the min/max/offset formula. `Period` is the old formula, unchanged.
- **DSL and record.** `strobe_curve: period | linear | declared` in any fixture type body
  (`.light`, `.fixture`, a GDTF record). `fixture_patch` adds, changes and removes it like
  the movement block; a record still exists only once something is set, and automatic is
  "no statement". MVR import never writes it, the generated GDTF ignores it.
- **Surfaces.** Settings `GET/POST …/settings` carry `strobe_curve` (null = automatic) and,
  read from the archive, `strobe: {steps, automatic}` (null when no mode has a strobe rate
  in Hz); the fixture page's settings show a **Strobe curve** select only then, with the
  table's own option only when there is a table. MCP's `list_fixture_types` gives each
  type's `strobe_curve` and `strobe_curve_in_use`.
- **Corpus** (54 GDTFs in the gdtf.eu MVR samples plus the PB15, 47 distinct;
  `tests/strobe_curve_corpus.rs`): 9 have a table (Robe 10–12 steps, Prolights 2, Roxx S2
  1), 13 only endpoints (Astera, Martin, Roxx B-FC, Robe Tetra2/TetraX, SGM), 25 no strobe
  rate. Under the default every tabled fixture follows its table and every endpoints-only
  one is linear in Hz — including the PixelBrick, whose record must say `period`.
