# Comment audit, 2026-12

_Audit record, opened 2026-12-01 for #860. The defects it found were fixed in #861; the comment changes are the PR that adds this file._

## The rule

AGENTS.md, principle 1: a comment says what the code cannot (a reason, a contract the signature does not show, how a piece fits a whole the file does not show), and the history is git's. How the code got here goes in the commit message and the PR description. What only the story explained is kept, said in the present or as a condition: a hazard, an alternative whose danger the code does not show, a legacy form still accepted. A test's doc says what it holds, not the regression it followed.

## Method

Six areas were read in parallel, every comment beside its code: `mtrack-core` with the rules crate; lighting and DMX; the playback core (player, audio, MIDI, section loops, triggers, samples); the control surfaces (gRPC, MCP, OSC, BLE, the web server, hub, CLI, TUI, config, protos); the web UI with its e2e suite; and everything outside `src/` and `crates/` (the phone app, harness, tests, scripts, examples, fuzz, benches, packaging). Each comment was classed as needed, restating, overlong or history, and each one that says something the code does not do was checked against the code.

The fixes were made by one agent per area, comments only, each with the area's audit and a list of what must not be cut. The six branches were merged and checked, by comparing every changed file with its comments stripped, to change no code but one: an `if` in `songs.rs` whose comment had held its two conditions apart is now one condition, as clippy asks. One `--help` line changed, in an example binary (`lighting_simulator --show-states` prints the active effects, not fixture states).

## What it found

The areas' readings covered about 54,000 comment lines (11,000 of them licence headers); a count by comment-line pattern over every source type, `.proto`, `.pest`, shell and JavaScript included, finds about 65,000, 13,000 of them licence headers. Of those read, about 12,200 fell short of the rule:

| Area                         | Restates | Overlong | History | Wrong (confirmed) |
| ---------------------------- | -------- | -------- | ------- | ----------------- |
| `mtrack-core`, rules crate   | ~2,100   | ~500     | ~450    | 18                |
| Lighting, DMX                | ~1,580   | ~270     | ~680    | 27                |
| Playback                     | ~620     | ~250     | ~820    | 57                |
| Control surfaces             | ~990     | ~390     | ~370    | 30                |
| Web UI                       | ~710     | ~190     | ~240    | 31                |
| Outside `src/` and `crates/` | ~960     | ~535     | ~525    | 25                |

About half was in test code. The counts are estimates from reading.

**Wrong comments.** About 190 said something the code does not do, and the fixing agents found more. The commonest form is a doc comment on the wrong item: the item it describes has none, and the item it sits on is mis-described. Others:

- names that do not exist (a parameter, a type, a function since renamed);
- behaviour the code has moved past: "perpetual retry" where retry is bounded; a cpal channel clamp of 32 where it is 64; a per-type default fixture mode that is gone; web API routes and status codes after the move to gRPC;
- tests whose comment says the opposite of their assertion;
- test arithmetic that no longer matched the expected value.

**History.** Issue numbers (several hundred), "used to", "as before", "on main", named shows, people and dates, and regression stories in test docs. Where the story was the only explanation of a hazard, the hazard is kept, said in the present.

**Restating.** Docs repeating an item's name or signature ("Gets the X OSC address"), step labels in tests, comments narrating an assertion that has its own message, Go-style proto docs ("X is the message for…"), and about a hundred one-line Dart field docs.

## What stays

Every area needed the same protections, and they are the rule's edges:

- units, ranges and what `None` means on a one-line field doc;
- the arithmetic behind a test's expected value (re-derived where it was wrong);
- lock-order and threading contracts, `SAFETY:`, lint pragmas and their reasons;
- clap `///` docs, which are `--help`, and MCP argument docs, which are tool schemas;
- proto comments on status codes and compatibility ("from a server that predates the field");
- a legacy form still accepted;
- the licence headers.

## Defects found on the way

Behavioural, so fixed apart from the comments, in #861:

- the MCP token comparison timed the token's length;
- the MVR upload cap held MVRs to the GDTF limit;
- the lighting timeline's script used an 80 px label column where the CSS draws 100;
- `mtrack playlist --help` said it plays a song;
- lighting names reserved for web routes that are gone;
- a lighting load failure dropped without a log line;
- the harness probed devices through a list ALSA truncates;
- tests that asserted nothing, or too loosely to fail;
- tests that set environment variables other test threads read;
- dead code and duplicated constants in the web UI.

## Left

- The restate sweep was by pattern beyond each area's hotspot files, so a restating comment of an unusual form may remain in a file no agent read line by line.
- String literals that carry an issue number (a harness check's description, the systemd test's section titles), which are output rather than comments.
- Tests that print a debugging session's output, or carry a regression in their name, remain where the comment pass could not change them (`test_blend_mode_loss_debug`, `test_timeline_blend_mode_loss`, `a_mixed_tree_loads_as_on_main`, `test_esaweg_timeline_strobe_sequence`, the old-formula strobe corpus test).
- The e2e support and test files are not type-checked by svelte-check.
