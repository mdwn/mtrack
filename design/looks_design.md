# Looks: lighting a section without programming DMX

*Design doc — 2026-12-03. The Nonchord hub lets a musician light a song's
sections by picking a look for each ("Chorus: Full, in the song's main
colour"), and lets the lighting designer edit the same show as cues. This doc
says how mtrack-core does its part: `edit::looks`.*

## 1. What a look is

A look is a named way of lighting a section: **Glow, Steady, Pulse, Lift,
Sweep, Full, Strobe, Fade out**. Each is a recipe of ordinary effects over the
parts of a rig, in a colour, lasting the section:

| Look | Front (the section's colour) | Back (the other colour) | Moving lights | Strobes |
|---|---|---|---|---|
| Glow | static, 40% | static, 25% | | |
| Steady | static, 80% | static, 50% | | |
| Pulse | static 100%, a pulse on every beat | static, 40% | | |
| Lift | static 100%, a ramp 20% to 100% over front and back | static, 70% | | |
| Sweep | a cycle of both colours, a bar a turn, spread | static, 40% | a cycle the other way, two bars a turn | |
| Full | static, 100% | static, 90% | static, 90% | |
| Strobe | static 100%, strobed at the chosen rate | static, 70% | | dimmer up, strobed |
| Fade out | static 80%, a ramp 100% to 0% over front and back | static, 40% | | |

Everything is timed in bars and beats (`8measures`, `1beat`, a strobe at
`0.5beats`), so a look follows the song's tempo, ramps and all.

The parts of a rig (`LookRig`: front, back, movers, strobes) are lists of the
groups a show targets. `LookRig::from_groups` reads them from a profile's
logical groups by the words of their names and tags; a caller that knows
better passes its own. A rig with no front cannot be lit; a part the rig
lacks is left out of the recipe.

## 2. A look is nothing but its cue

Nothing of a look is stored outside the `.light` file: no comment marker, no
side table. `apply_look` answers the ordinary light show operations
(`light_show.insert_cue`, `remove_cue`, `edit_palette`) that write one cue at
the section's start; `recognise` reads each section's look back from the cues.
So:

- a show written by hand that is a look reads as that look, on whatever groups;
- a look someone changes in the cue editor (a level, a fade, a layer, another
  line, a second cue in the section) reads as **hand-made**;
- the file plays on any mtrack, with or without the hub.

Recognition compares each line's effect and parameters as written, but not
its groups (so a look reads the same after the rig's groups change) and not
its `duration` (so it still reads after the section is resized; applying it
again fits it). The eight recipes are told apart by their lines alone, on
every combination of parts, in every colour: a test holds that.

**Hand-made work is never rewritten.** `apply_look` and `set_colour` refuse a
hand-made section. The hub offers "Open in cues" for it instead.

## 3. Colours

A look's colour is the song's **main** colour (the palette's `primary`), its
**second** (`accent`), or a colour of the section's own. The front carries the
section's colour; the back and the moving lights carry the other (the second,
or the main when the section is in the second). A song colour is written as a
palette reference, so a song or a setlist entry recolours it without the file
changing; a slot the file lacks is added with a colour to start from.

## 4. Why the bottom layer, multiplied

Layers are a profile's own names, and a project can have one. A look names
none: its lines run on the bottom layer, and what shapes a colour (the pulse,
the ramps, the strobe) is written `blend_mode: multiply`. That plays the same
on any layer set, leaves the upper layers to hand-made cues, and draws no
`replace-overlap` lint, since nothing replaces anything.

## 5. Strobes

A strobe is only ever chosen: nothing in mtrack-core adds one unasked. Its
rate is in beats (every two beats, every beat, every half or quarter beat).
The lint's `fast-strobe` reports any strobe faster than three flashes a
second (`MAX_SAFE_FLASH_RATE`), the threshold beyond which flashing can
trigger seizures in people with photosensitive epilepsy; `StrobeRate::hz`
says a rate's flashes at a tempo, against the same number.

## 6. A first pass

`first_pass` lights every unlit section of a song in one change (the hub's
"Suggest lights"), as the operations `apply_look` writes, applied in turn so
each is made against the file as the last left it. The hub applies them as
one undo group. A section with a look, or made by hand, is left as it is.

The look comes from what the section's name says it is, and how lively the
song is there (calm under 90 beats a minute, driving over 130):

| Section | Calm | Steady | Driving |
|---|---|---|---|
| intro, breakdown | Glow | Glow | Glow |
| verse | Glow | Steady | Pulse |
| pre-chorus, build, lift | Lift | Lift | Lift |
| chorus, refrain, hook, drop | Steady | Full | Full |
| bridge, middle 8, solo, instrumental (in the second colour) | Sweep | Sweep | Sweep |
| outro, ending, coda, tag | Fade out when last, else Glow | the same | the same |
| anything else | by its loudness (below) | the same | the same |

A section its name says nothing of is lit by how loud it is against the song's
loudest, from the tracks' waveform peaks (`section_energy`): Glow under 0.4,
Full from 0.75, else Steady, and Steady when it is not known.

It is **safe by default**: it never adds a strobe, never goes dark before the
end (a fade out only for a last section named as an ending), and lights only
the rig it is given, which the hub makes of the groups every rig has. The
lint's `unlit-section` reports a section of a song that nothing lights at all.

## 7. What this does not do

- Hits (a flash or blackout on one beat) are hand-made cues for now.
- A look is applied to one show of a file. Other shows of the same file still
  play over it.
- Cues that follow a section when it moves are the hub's to ask for later.
