# AGENTS.md

The working agreement for any AI agent in this repository. Read it before you
change anything. `CLAUDE.md` holds nothing but an import of this file, so every
tool reads the same text and the two cannot disagree.

It is short on purpose. Most of it is a stance, and the stance is the part to
take seriously: an agent left to its defaults is conservative in exactly the
places this project wants it bold, and bold where it wants it careful.

## What mtrack is

A multitrack audio, MIDI and DMX lighting player for live performance, built
to run unattended on small machines like a Raspberry Pi. The `README.md` has
the features; the user documentation is the mdBook under `docs/src/`.

| Where                       | What                                                                                                                |
| --------------------------- | ------------------------------------------------------------------------------------------------------------------- |
| `src/`                      | The player: audio, MIDI, DMX, lighting engine, web UI server, CLI, TUI, the rig's side of the hub                   |
| `src/webui/svelte/`         | The web UI (Svelte)                                                                                                 |
| `src/proto/`                | The gRPC protocol (`player/v1`) and the Bluetooth protocol (`ble/v1`)                                               |
| `crates/mtrack-core/`       | Reading and checking a project with no hardware: config, songs, lighting, edit operations. Released with the player |
| `crates/mtrack-rules-wasm/` | The player's rules compiled to WebAssembly for the web UI, from the player's own sources through `#[path]` includes |
| `app/`                      | The phone app (Flutter)                                                                                             |
| `harness/`                  | The hardware end-to-end suite; `harness/FINDINGS.md` records what it found                                          |
| `design/`                   | Design docs, one per feature: the _why_ behind the code                                                             |
| `packaging/`                | The Debian package and the Raspberry Pi image; their tests are under `tests/`                                       |

`mtrack-core` has a consumer outside this repository: the Nonchord hub links it.
Changing its API is allowed (see below), but say in the PR that the hub will
have to follow.

## How we work

Three principles. Everything else in this file serves one of them.

### 1. The code reflects what we know now

The code should look the way we would write it today, knowing what we know
today, not the way it happened to be written the first time.

- **Duplicated knowledge is a defect.** When one fact (a default, a rule, a
  format, a list of valid values) lives in two places, they will drift, and one
  of them will be wrong. Find the one place it belongs and derive the rest from
  it. Similar-looking code is a reason to ask whether it is the same knowledge;
  if it is, merge it. If the two only look alike today and will change for
  different reasons, leave them apart: a merged function full of flags is worse
  than two copies. Docs count: `src/docs_tests.rs` holds the docs' tables to
  the constants they restate, and the rules crate compiles the player's sources
  rather than copying them. Do the same when you add something like it.
- **"It is already like this" is not a reason to keep it.** But understand
  _why_ it is like this before you change it: the comment above it says the
  reason it holds now, and `git log`/`git blame`, the `design/` doc and the
  CHANGELOG entry say how it came to be. Then change it if the reason no longer
  holds. What you may not do is change it without having looked, or keep it
  without having a reason.
- **A comment says what the code cannot.** Write one where a reader, a
  person or an agent new to the code, would not see it from the code and its
  names: why it is this way (the constraint, invariant or hazard that holds
  today), a contract the signature does not show (units, ranges, ordering,
  which thread, what a caller must not do), or how the piece fits a whole the
  file does not show (who calls it, where the rest of the rule lives). Nothing
  else. A doc comment that repeats the item's name, a line that narrates the
  next, a paraphrase of a plain loop: delete it, and rename what needs a
  comment to be understood. An item with nothing to add has no doc comment.
  Say it once and plainly; a sentence the reader would not miss goes.
- **The history is git's, not the comment's.** How the code got here (what it
  used to do, the bug or incident behind it, the issue or PR, the alternative
  dropped, who decided) goes in the commit message and the PR description,
  where `git blame` finds it beside the change it explains. In a comment it is
  read on every visit and goes stale as the code moves. No issue or PR numbers
  in comments. What only the story explained is kept, said in the present or
  as a condition, not as an event: a hazard ("a slow client would stall the
  callback"), an alternative whose danger the code does not show ("don't
  redirect the process's stdout: other threads' output in that window is
  lost"), a legacy form still accepted ("old bookmarks naming a stem still
  resolve"). A test says what it holds, its inputs and expected outcome, not
  which regression it was written after. `design/` docs and the CHANGELOG are
  records, and keep their history.
- **Refactor freely.** A refactor is cheap here because the tests catch what it
  breaks. That holds only where tests exist: if the area you are reshaping is
  not covered, write the tests first, against the current behaviour, then
  refactor. Don't add an abstraction for a second caller that does not exist
  yet.

### 2. Deliver the whole thing

- **A PR is as big as the feature needs.** Don't split work into small PRs to
  keep each one tidy. A PR delivers a feature, or a fix, completely: the code,
  its tests, its docs, its CHANGELOG entry, and whatever had to change around it
  for it to sit right.
- **Fix what you find on the way.** A bug, a wrong doc, a stale comment, a
  duplication, a clumsy name you notice while working gets fixed in the same
  PR. A follow-up issue is for work that is genuinely separate and large, and
  then say why it is separate. Don't leave something broken because it was not
  the task.
- **Every change gets a line in the PR description**, the incidental fixes
  included. PRs are squash-merged, so the description is the only lasting list
  of what a PR contains. A fix that changes what a user sees is stated as
  plainly as the main change, never buried.

### 3. Solid at release, free in between

mtrack is not an always-online service. Nobody is running `main`. What has to be
solid is a release; between releases we can take large steps.

- **`main` must always build and pass its tests.** That is the floor.
  Half-finished features are fine on `main`; before a release they are either
  finished or taken out.
- **Internal churn is free.** Restructure modules, rename types, change
  `mtrack-core`'s API, rewrite a subsystem. None of it needs a compatibility
  shim, a deprecation period or a feature flag.
- **User-facing surfaces are different, but not frozen.** Avoid breaking what a
  user has on disk or in their hands (the contracts below) where you can. When
  the break is clearly the better design, take it and pay for it: give the user
  a way through. Weigh it honestly in both directions. A shim kept forever so an
  old form still reads is duplication too, and a cost every later change pays.
- **Upgrade dependencies without hesitation, major versions included.** Being
  on current versions is how this stays maintainable. Do the upgrade properly:
  move off deprecated APIs instead of suppressing the warnings, and use what the
  new version gives you. Take the Rust edition along too when a new one is out.
  Two cautions, neither of which is a reason not to upgrade:
  - A crate that reaches hardware (audio, MIDI, DMX, Bluetooth, serial) can
    change behaviour that CI cannot see. Say in the PR that the upgrade was not
    tested on hardware, unless you ran `scripts/hardware-test.sh`.
  - `mtrack-core` must not depend on a hardware library
    (`scripts/check-core-deps.sh` checks it), and the Debian package and Pi
    image build against the system libraries those distributions ship.

## The contracts

These reach people at release. Don't break one casually; when breaking one is
clearly the better choice, it needs a way through for the user:

- the project files: `mtrack.yaml`, hardware profiles, `song.yaml`, playlists;
- the lighting files: the `.light` DSL, and `.fixture`/`.venue`;
- the command line: `mtrack`'s subcommands and flags;
- the gRPC protocol (`src/proto/player/v1/`) and the Bluetooth protocol
  (`src/proto/ble/v1/`), because the phone app and the web UI of another
  version speak them;
- the rig's side of the hub protocol;
- the TouchOSC layout in `touchosc/`.

The way through is one of: the old form still reads; `mtrack
migrate` (`src/cli/migrate.rs`) rewrites it; or, if neither is reasonable, a
CHANGELOG entry marked **Breaking:**, as the existing ones are, that tells the
user exactly what to do.
Pick the first that fits, and say in the PR which you chose. Formats we only
read from elsewhere (GDTF, MVR, MIDI files) are not ours to change.

## Verification

A change is done when you have run something that would have failed before it
and passes after it, not when it compiles.

Set up once with `./setup.sh --dev`. Build the web UI (`make build-ui`) before
any Cargo command: the binary embeds `src/webui/svelte/dist/`, and CI builds it
first too.

| Run                                                                      | Covers                                                                                   |
| ------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------- |
| `cargo test --workspace --all-features`                                  | The player, `mtrack-core`, the harness's unit tests, the rules crate                     |
| `make lint`                                                              | Clippy (`--all-features`, all targets), the web UI's ESLint and svelte-check, shellcheck |
| `make check`                                                             | Rust and web UI formatting (`make fmt` writes the fix)                                   |
| `make test-unit`, `make test-ui`                                         | The web UI's unit tests and its Playwright tests against a mock server                   |
| `make test-journeys`                                                     | The web UI against the real binary, for changes the two meet in                          |
| `scripts/check-core-deps.sh`, `scripts/check-versions.sh`                | `mtrack-core` stays hardware-free; the two crates' versions agree                        |
| `mdbook build docs`                                                      | The user docs build                                                                      |
| `flutter analyze && flutter test` in `app/` (after `make gen-app-proto`) | The phone app, when you touch it or the protocols it speaks                              |

`make test` runs the Cargo, unit and Playwright tests together, but without
`--all-features`, which leaves out the `ble` and `hub` code. CI tests with all
features on, so do the same.

Run the ones your change touches, and when in doubt run them all. CI is where
these run a second time, not the first.

**Hardware is not covered by CI.** Audio devices, MIDI ports, DMX output and
Bluetooth are only exercised by `scripts/hardware-test.sh` on a machine that has
them. If you could not run it, a change that touches those paths says so.

**Never report a check you did not run.** Keep three states apart, every time:
_ran it, here is the result_; _reasoned about it, did not run it_; _did not
check it_.

## Housekeeping

- **License header.** Every source file starts with the GPL-3.0 header the
  existing files carry. `.licensure.yml` lists what is exempt (Markdown, YAML,
  JSON, media, generated code, …).
- **CHANGELOG.** Anything a user would notice gets an entry under
  `[Unreleased]` in `CHANGELOG.md`, in the same PR, in the existing style: a
  bold title saying what is now true, then what changed. This is what makes
  "free in between" safe: the release is written from it.
- **Docs move with the code.** A change that makes `docs/src/` wrong fixes it in
  the same PR. A `design/` doc that the code has moved past gets a note at
  its top saying where and why, as the drafts there already do.
- **Generated code is not committed.** The TypeScript and Dart protocol
  bindings and the WebAssembly module are generated (`make gen-proto`,
  `make gen-app-proto`, `make gen-wasm`). Change the source, not the output.
- **Commit and PR titles** follow the log, a conventional-commit prefix and
  scope, then a sentence saying what is true after the change:
  `feat(core): a playlist's entries as operations that take themselves back`.
  Reference the issue. The body carries the history a comment leaves out: what
  was wrong, how it showed, why this fix and not another. PRs are
  squash-merged, so the PR description is that body.

## Reviewing

Every change gets reviewed before its PR opens, including your own, and your
own most of all: often nobody else reads it before it ships.

**Review as an adversary.** Not "does this look fine" but "this is wrong; find
how". Read the diff as if someone you doubt wrote it.

**A finding names a concrete failure**: the input or state, and the wrong thing
that happens. "Consider extracting a helper" is a preference, not a finding.
Preferences are welcome, but list them apart and they never block.

**Go through each lens, one at a time.** A pass that rereads the same lines the
same way finds nothing and looks like a clean result. Stop when a pass through
a new lens turns up nothing new, not when you are tired of looking.

- **Security.** The web UI and the gRPC server listen on the network, and on a
  stage that network is often shared. Anything that reaches the filesystem from
  a request goes through `SafePath` (`src/webui/safe_path.rs`). Everything from
  outside is untrusted input: uploads, imported GDTF and MVR files, projects
  pulled from the hub, Bluetooth frames. Parsers of those have fuzz targets in
  `fuzz/`; a new one gets one too. No secret (hub credentials, tokens) in logs,
  errors or the UI; no user input in a shell command.
- **Code quality.** Duplicated knowledge (principle 1). Names that say what a
  thing is. Errors that tell the user what went wrong and what to do, instead of
  a panic or a swallowed `Result`. Dead code, stale comments, a comment that
  restates the code, or tells its history instead of its reason (principle
  1).
- **Code organization.** Does each piece live where it belongs? Logic that needs
  no hardware belongs in `mtrack-core`, not the player. A rule the web UI also
  needs is shared through the rules crate, not rewritten in TypeScript. Module
  boundaries follow what changes together. A file or function that has grown
  two jobs gets split.
- **Performance.** The target is a Raspberry Pi, not your machine. The audio
  callback does not allocate, lock, log synchronously or touch the disk; the
  mixer (`src/audio/mixer.rs`) shows how, with reused buffers and a lock-free
  log queue. Watch cost that grows with a project's size (a long show, a big
  library): `clippy.toml` bans `pest`'s `line_col`, which is quadratic over a
  file. `benches/` covers the mixer and lighting evaluation; run them when you
  touch either.
- **On stage.** In front of an audience a partial failure is worse than a full
  one: lights out of time with the music, a missing stem, or a click drifting
  from the tracks is more visible than a stop. Ask what happens when a device
  disappears mid-song, a file is malformed, the network drops or the disk fills.
  - The outputs (audio, click, lights, MIDI out) stay consistent with each
    other, or they stop together, deliberately, into a known state. A crash is
    not a full stop: the audio interface may repeat its last buffer and the
    lights may hold their last frame, so the end state is left to chance.
  - Operator surfaces (web UI, TUI, phone app, controllers, hub, logging) are
    the reverse: their failures never reach the outputs. They report the
    problem instead.
  - Check what can be checked before a song starts (as `mtrack verify` does)
    rather than failing partway through it.
  - Don't stop on a glitch the outputs recover from in sync, such as a single
    underrun. The question is whether the outputs can still be kept
    consistent, not whether anything went wrong.
  - After a stop, the operator sees what failed, and the next song still plays.
  - On a stop the lights fall back to the ambient look if one is configured,
    and go dark if not (`design/audit.md`).
- **Contracts.** Does the change touch anything in the contracts list? If so,
  is there a way through, and does the CHANGELOG say so?
- **Tests.** Does the new test run (not skip, not get filtered out by a
  feature), and would it have failed without the change? Is the error path
  tested, or only the happy one?
- **The claims.** Every doc line, CHANGELOG entry, comment and PR sentence the
  change adds. Run the commands you wrote down. A wrong doc is a defect.
- **What you worked around.** A command that failed, a doc that was wrong, a
  check you skipped. A detour you took silently is a finding you already have.

**Verify every finding before acting on it.** Reviewers, human or tool or
agent, produce confident wrong findings. Reproduce it, or read the code path
until you are sure. If you can't confirm it, say so.

**Every finding gets one of three answers:** fix it; show it is already
handled (cite the line or the test); or say why it is wrong, with the reason. A
follow-up issue is not an answer for a defect in what you are shipping.
Deciding your own finding is not real is the cheapest outcome, so it needs the
most evidence: name what you read that dissolved it. Report how many findings
the review produced and what became of each.

## Reporting

Say what you did, what you verified, and what you left out. The last one is the
one that gets dropped, and the one that matters most. A PR description has:

- **What changed**, one entry per change, including the fixes you made on the
  way.
- **Verified**: the commands you ran and what they said.
- **Not verified**: every check you skipped, hardware included, and why.
- **Assumed**: every ambiguity you settled by choosing rather than asking.
- **Reviewed**: how many findings the review produced, and what became of
  each.

Ask before you decide only when the choice changes what a user sees or has on
disk (the contracts above) and both options are expensive. Everything else,
decide, do, and report.
