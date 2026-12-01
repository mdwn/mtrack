# Codebase audit, 2026-11

_Audit record, opened 2026-11-30. Each finding below is open until the PR that fixes it is merged; that PR updates its row. The failure, fix and verification of each finding are written out in its theme's issue, not here._

## Method

Six areas were audited in parallel against the lenses in `AGENTS.md` (Reviewing), each by one agent reading its area: the playback core, lighting, the control surfaces and servers, `mtrack-core` with the rules crate, the web UI, and build/packaging/CI/harness/docs. The phone app was left out of this round. Every finding had to name a concrete failure and was then checked by a second agent told to refute it. Of 68 findings, 66 were confirmed and 2 left uncertain; none was refuted, and one duplicate across areas was dropped, leaving 67. That nothing was refuted is itself a reason for care: each fix PR reproduces its findings before fixing them, and says so when one does not hold.

## Decisions

Answers given when the audit was presented, which the fixes are held to.

- **The lights on a stop (#840).** When the outputs stop together, after a failure or otherwise, the lights fall back to the ambient look if one is configured, and to nothing (dark) if not. AGENTS.md's On stage lens says the same.
- **Secrets in GetConfig (#842).** The MCP bearer token is taken out of what GetConfig returns, though that changes what the gRPC protocol carries.
- **Legacy configs on write (#843).** The first save to a legacy `mtrack.yaml` (top-level `audio`, `midi`, `track_mappings` and the rest, no `profiles:`) folds those keys, `status_events` included, into one inline profile and removes them, after backing the file up to `mtrack.yaml.bak`; the log says so, and so does the reply to a save from the web UI's config editor, gRPC or MCP (its own `migrated` field). Nothing else moves: `profiles_dir`, playlists and lighting are still `mtrack migrate`'s, on request. Chosen over running all of `mtrack migrate` on a save (a playlist switch would move files), keeping the legacy layout (every editor would know both), and refusing saves until migrated (the web UI's editors would stop working).

## Themes, in the order they are to be fixed

Foundation first (current dependencies, tests that test, a reproducible build), because refactoring is only cheap on top of them; then the crashes and on-stage failures; then structure.

| #   | Theme                                                                         | Issue | Findings | High | Decision needed |
| --- | ----------------------------------------------------------------------------- | ----- | -------- | ---- | --------------- |
| 1   | Dependencies and the Rust edition are current                                 | #836  | 2        | 0    |                 |
| 2   | Tests that cannot fail, or run nothing, are made to test                      | #837  | 5        | 0    |                 |
| 3   | The build is reproducible, CI compiles what ships, and pins live in one place | #838  | 11       | 0    |                 |
| 4   | Untrusted lighting files and archives cannot crash or exhaust the player      | #839  | 8        | 2    |                 |
| 5   | On stage, the outputs stay together or stop together                          | #840  | 7        | 2    | answered        |
| 6   | The audio and trigger callbacks do not allocate, block or free                | #841  | 3        | 0    |                 |
| 7   | The network surfaces are hardened                                             | #842  | 3        | 0    | answered        |
| 8   | Config edits keep what they do not change, and legacy configs migrate cleanly | #843  | 7        | 1    | answered        |
| 9   | The control surfaces share one rule per thing                                 | #844  | 4        | 0    |                 |
| 10  | The web UI takes its rules from the player and its saves cannot lose edits    | #845  | 9        | 0    |                 |
| 11  | Docs and comments say what the code does                                      | #846  | 8        | 0    |                 |

## Findings

Severity is the verifier's. `C` marks a finding whose fix changes a user contract (AGENTS.md, The contracts).

### Dependencies and the Rust edition are current (#836)

| Finding                                                                                                                                                                     | Severity | Lens         | Status                                                                           |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------- | ------------ | -------------------------------------------------------------------------------- |
| `build-edition-2021`: Every crate is still on edition 2021 although edition 2024 has been stable since Rust 1.85, against AGENTS.md's 'take the Rust edition along'         | low      | dependencies | fixed                                                                            |
| `build-deps-majors-behind`: About a dozen Rust dependencies and two npm dependencies are a major (or 0.x minor) version behind, and one leaves a duplicate sha2 in the tree | low      | dependencies | fixed (TypeScript 7 held: svelte-check and typescript-eslint do not take it yet) |

### Tests that cannot fail, or run nothing, are made to test (#837)

| Finding                                                                                                                                                                                                                    | Severity | Lens   | Status |
| -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------- | ------ | ------ |
| `build-env-tests-pass-without-running`: Nine mtrack-core midi_tempo tests read files from the developer's $HOME and report ok having run nothing anywhere else, and the eval ones assert nothing even when the files exist | medium   | tests  | fixed  |
| `playback-beat-clock-start-test-claim`: A test comment says the note-before-Start ordering 'cannot flake', but the wait it relies on gives up after 20 ms                                                                  | low      | claims | fixed  |
| `playback-section-loop-tests-wall-clock`: The section-loop MIDI tests still assert exact note sequences on the wall clock, with 120-220 ms of margin                                                                       | low      | tests  | fixed  |
| `webui-smoke-suite-never-runs`: e2e/smoke holds nine specs no Playwright config runs, written against selectors the app no longer has                                                                                      | low      | tests  | fixed  |
| `webui-vacuous-negative-assertions`: Several e2e tests check that nothing happened before the async work they guard could have happened, so they cannot fail                                                               | low      | tests  | fixed  |

### The build is reproducible, CI compiles what ships, and pins live in one place (#838)

| Finding                                                                                                                                                                                                                               | Severity | Lens         | Status                                                                                                                      |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------- | ------------ | --------------------------------------------------------------------------------------------------------------------------- |
| `build-frontend-stamp-misses-inputs`: make build-ui's FRONTEND_HASH leaves out package-lock.json, package.json, vite/svelte/ts configs, index.html, public/ and buf.gen.yaml, so a build skips when they change and embeds a stale UI | medium   | quality      | fixed                                                                                                                       |
| `build-buf-unpinned-remote-plugin`: gen-proto runs an unpinned buf against an unpinned remote buf.build plugin, so the TypeScript bindings depend on a third-party host and on whatever version is latest                             | medium   | dependencies | fixed                                                                                                                       |
| `build-no-platform-build-before-publish`: The player is compiled for macOS, aarch64 Linux and ubuntu-22.04 only by the tag-triggered publish workflow, after `cargo publish` and the GitHub release already exist                     | medium   | tests        | fixed                                                                                                                       |
| `build-no-ble-path-never-compiled`: The documented build without Bluetooth (`--no-default-features`, or ble off on Linux) is never compiled in CI, and its two tests never run anywhere                                               | medium   | tests        | fixed                                                                                                                       |
| `build-buildrs-rerun-missing-git`: build.rs's rerun-if-changed on .git/HEAD and .git/refs makes every cargo invocation re-run the build script and recompile the whole mtrack crate wherever .git is not a directory                  | low      | performance  | fixed                                                                                                                       |
| `build-fuzz-targets-never-built`: The fuzz crate is excluded from the workspace, has no lockfile, and no CI job builds it, so the fuzz targets AGENTS.md requires can rot unseen                                                      | low      | tests        | fixed                                                                                                                       |
| `build-tool-versions-duplicated`: The wasm-bindgen/wasm-pack pins (in 15 places) and the Node version (in about 14) are copied across workflows, setup.sh and the systemd Dockerfile, and nothing ties them together                  | low      | duplication  | fixed                                                                                                                       |
| `build-harness-deps-mirrored-by-hand`: harness/Cargo.toml copies the player's hardware crate versions by hand ('These mirror mtrack's own versions') with no workspace dependency or check enforcing it                               | low      | duplication  | fixed                                                                                                                       |
| `build-protoc-download-unverified`: install-protoc.sh installs a downloaded protoc binary into /usr/local with sudo and runs it in release builds, without checking a digest (install-binaryen.sh pins one)                           | low      | security     | fixed                                                                                                                       |
| `build-dead-code-under-allow`: #[allow(dead_code)] hides code with no production caller (LoopingSampleSource, harness by_host, Voice::mixer_source_id, ConfigStore::read), plus a crate-wide allow over the whole harness             | low      | quality      | fixed (LoopingSampleSource kept: examples/audio_stress.rs uses it)                                                          |
| `build-app-push-filter-duplicates-ci-changes`: app.yaml's push `paths:` filter restates what the app is built from and disagrees with scripts/ci-changes.sh, missing the player sources the wasm rules crate compiles (uncertain)     | low      | duplication  | kept: the push filter keeps the macOS build off every push to main, as app.yaml says; the proposed fix would run it on each |

### Untrusted lighting files and archives cannot crash or exhaust the player (#839)

| Finding                                                                                                                                                                                                                                       | Severity | Lens        | Status |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------- | ----------- | ------ |
| `lighting-rig-reference-explosion`: A few-KB GDTF whose geometries reference each other in a fan aborts the player with an out-of-memory error: distill_rig expands GeometryReferences with a depth cap (8) but no cap on the number of nodes | high     | security    | fixed  |
| `lighting-pest-stack-overflow`: Deeply nested `steps` in a .light file overflows the stack inside the pest parser and aborts the whole player                                                                                                 | high     | security    | fixed  |
| `lighting-mvr-embedded-gdtf-unbounded-memory`: MVR inspect/import keeps every embedded GDTF's decompressed bytes (up to 256 MB each) in memory with no total budget, even for ones that fail to parse                                         | medium   | security    | fixed  |
| `lighting-scene-view-redecompresses-meshes`: MVR inspect re-opens the archive and re-inflates a mesh for every reference to it, so a venue with many repeated scenery objects costs (references x mesh size) of decompression                 | medium   | performance | fixed  |
| `lighting-mesh-entry-resolution-duplicated`: How an MVR mesh file name resolves to an archive entry is written three times, and the three already disagree                                                                                    | medium   | quality     | fixed  |
| `lighting-fuzz-coverage-gaps`: Several parsers of untrusted input have no fuzz target: the .light/.fixture/.venue grammar, the GDTF distiller and rig walk, the glb reader, and MVR import planning                                           | medium   | tests       | fixed  |
| `core-tempo-start-overflow-panics-song-load`: A song's `tempo.start` too large for a Duration panics `TempoConfig::to_tempo_map`, which takes down the whole song library load and any save that checks the song                              | medium   | on-stage    | fixed  |
| `lighting-archive-caps-duplicated`: The capped zip read, the entry-name listing, BOM stripping and the GDTF whole-archive cap are each written in several places that can drift                                                               | low      | quality     | fixed  |

### On stage, the outputs stay together or stop together (#840)

| Finding                                                                                                                                                                                                                                 | Severity | Lens     | Status |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------- | -------- | ------ |
| `playback-audio-failure-leaves-midi-and-lights-running`: When the audio subsystem fails or panics at song start, MIDI and lights play the whole song without it, and a panic is reported as success                                     | high     | on-stage | fixed  |
| `lighting-overrun-panics-effects-loop`: A fixture patched past address 512 makes every effects-loop frame panic at Universe::update_effect_commands, although the venue loads and the docs say its extra channels are simply never sent | high     | on-stage | fixed  |
| `playback-stem-dropped-midsong`: A decode error or decoder panic mid-song silently removes one stem while the other stems, MIDI and lights play on, and the operator is not told                                                        | medium   | on-stage | fixed  |
| `playback-midi-send-failure-invisible`: A MIDI output that disappears mid-song fails every send silently at debug level while audio and lights continue                                                                                 | medium   | on-stage | fixed  |
| `lighting-ola-no-resend-after-reconnect`: After olad restarts, a held look is never re-sent, and reconnection is only attempted when a channel changes                                                                                  | medium   | on-stage | fixed  |
| `lighting-universe-size-duplicated`: The DMX universe size is defined separately in three places, and the place that computes channels has none                                                                                         | low      | quality  | fixed  |
| `lighting-engine-drop-self-join`: If the effects-loop thread holds the last Arc<Engine> when a reload drops the old engine, Engine::drop runs on that thread and joins itself, which panics                                             | low      | on-stage | fixed  |

### The audio and trigger callbacks do not allocate, block or free (#841)

| Finding                                                                                                                                                                           | Severity | Lens        | Status |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------- | ----------- | ------ |
| `playback-callback-allocates-via-rayon-spawn`: The audio callback allocates, can take a std Mutex, and can drop the last reference to a decoder (freeing it and closing its file) | medium   | performance | fixed  |
| `playback-mixer-blocking-locks-in-callback`: The audio callback takes blocking locks that normal-priority threads hold while iterating every source                               | medium   | performance | fixed  |
| `playback-trigger-input-callback-allocates-per-frame`: The trigger input callback allocates a Vec for every audio frame and logs synchronously when its channel is full           | medium   | performance | fixed  |

### The network surfaces are hardened (#842)

| Finding                                                                                                                                                                                                                                                                               | Severity | Lens     | Status |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------- | -------- | ------ |
| `surfaces-osc-unbounded-client-set`: OSC adds every UDP sender, even one whose datagram does not decode, to a client set that is never pruned, and sends the full status broadcast to all of them every 500 ms. This contradicts the docs, which say nothing is broadcast by default. | medium   | security | fixed  |
| `surfaces-webui-no-host-check`: The web server's gRPC-Web and upload routes do not check Host (or Origin), so a DNS-rebinding page in any browser on the show network can unlock the player and rewrite its config. MCP guards against exactly this.                                  | medium   | security | fixed  |
| `surfaces-config-reads-leak-mcp-token`: GetConfig serves the full config, MCP `bearer_token` included, on the unauthenticated gRPC port and the web UI's gRPC-Web route. It does so even while the player is locked, so the token protects nothing from anyone on the network.        | low      | security | fixed  |

### Config edits keep what they do not change, and legacy configs migrate cleanly (#843)

| Finding                                                                                                                                                                                                                                                                                                  | Severity | Lens        | Status |
| -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------- | ----------- | ------ |
| `core-yaml-set-part-panics-across-indented-comment`: `edit::yaml::set_part` panics (byte range start > end) when it takes out the file's last part and the part above it ends in an indented comment line, and otherwise takes that comment with the part it removes                                     | high     | on-stage    | fixed  |
| `core-inline-profiles-rewritten-whole` C: Any change to one field of an inline profile rewrites the whole `profiles:` block of mtrack.yaml: every comment in it is lost, `~` is written for every unset field, and `kind: hardware_profile` is injected                                                  | medium   | contracts   | fixed  |
| `core-typed-write-half-migrates-legacy-config` C: On a legacy config (top-level audio/midi/track_mappings, no `profiles:`), any typed store write such as a playlist switch writes a `profiles:` block into mtrack.yaml, keeps the legacy keys (which are now dead), and drops top-level `status_events` | medium   | contracts   | fixed  |
| `core-legacy-field-list-restated-status-events-dropped` C: The list of legacy top-level fields is written out four times, and two copies omit `status_events`, so `mtrack migrate` never moves a top-level `status_events` into a profile even though the loader's warning tells the operator to         | low      | duplication | fixed  |
| `core-part-enums-restate-struct-fields`: `ConfigPart`, `ProfilePart` and `SongPart` each restate their struct's serialized field list in three places (the enum, `ALL`, `key()`), and no test ties them to the struct, so a new config field makes every save that changes it fail with NotAsMeant       | low      | duplication | fixed  |
| `core-two-yaml-writers-diverge`: How mtrack writes YAML from a value lives in two diverging copies, `util::to_yaml_string`/`json_to_yaml` and `edit::yaml::yaml`/`ordered` with a hand-kept `ORDER` key list, and the module's claim that keys come out 'in the order its type declares them' is false   | low      | duplication | fixed  |
| `core-list-rewrite-written-thrice`: 'A list part written anew' is implemented three times: `rewrite_sections`, `rewrite_list` (song) and `rewrite` (playlist)                                                                                                                                            | low      | duplication | fixed  |

### The control surfaces share one rule per thing (#844)

| Finding                                                                                                                                                                                                                                                                                                                                                                  | Severity | Lens        | Status |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | -------- | ----------- | ------ |
| `surfaces-update-dmx-bypasses-layer-loss`: The layer-loss guard is restated in three save paths and missing from the fourth. UpdateDmx (gRPC) and update_dmx (MCP) can remove a lighting layer that loaded shows use, and those songs then fail to load.                                                                                                                 | medium   | duplication | fixed  |
| `surfaces-project-root-resolved-two-ways`: Five places restate how to find 'the project directory' from the config path. The gRPC LightingService and the web state canonicalise the config file first, while the player, its DMX engine and MCP do not, so with a symlinked mtrack.yaml the lighting editor writes to a different directory from the one the rig loads. | low      | duplication | fixed  |
| `surfaces-mcp-status-omits-lock-and-loop`: MCP `status` and the `mtrack://status` resource omit whether the player is locked and the section-loop state, yet the subscription fires on exactly those changes. An agent is woken with a payload identical to the last one and has no read for either.                                                                     | low      | quality     | fixed  |
| `surfaces-webconfig-default-contradicts-cli`: The web UI's default address is stated twice, and the two disagree. WebConfig::default and its test say 127.0.0.1, while the CLI that actually starts the server defaults to 0.0.0.0.                                                                                                                                      | low      | duplication | fixed  |

### The web UI takes its rules from the player and its saves cannot lose edits (#845)

| Finding                                                                                                                                                                                                                   | Severity | Lens        | Status |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------- | ----------- | ------ |
| `webui-save-snapshot-after-await`: Editors take their clean snapshot after the save's await, so edits made while a save is in flight are marked saved without being sent                                                  | medium   | quality     | fixed  |
| `webui-config-beforeunload-drift`: ConfigEditor's browser leave-prompt omits metronome edits: its dirty predicate is written twice and the copies drifted                                                                 | medium   | duplication | fixed  |
| `webui-pagehide-kills-streams`: The Watch and stage streams abort permanently on pagehide and nothing reopens them on a bfcache restore, while the UI keeps showing 'connected'                                           | medium   | on-stage    | fixed  |
| `webui-stage-file-mover-rule`: StageView's file view re-derives 'is a mover' in TypeScript as pan AND tilt in hand-written channels, so every GDTF moving head (and a pan-only fixture) is treated as fixed               | medium   | duplication | fixed  |
| `webui-empty-dir-means-two-things`: An empty lighting directory means 'the defaults' in the profile editor but 'this host's directories' to the server, and the Lighting page re-derives the host's profile in TypeScript | low      | duplication | fixed  |
| `webui-tempo-bounds-restated`: Light-show TempoEditor hard-codes time-signature bounds 1..32 that disagree with the player's light-show rule, and songs.ts restates the 4/4 default                                       | low      | duplication | fixed  |
| `webui-palette-layering-restated`: The playlist strip re-implements the player's palette layering and unknown-slot rule in TypeScript                                                                                     | low      | duplication | fixed  |
| `webui-file-view-stale-reread`: Venue file views guard stale responses by name only, so an older read can land after a newer one for the same venue                                                                       | low      | quality     | fixed  |
| `webui-songlist-waveform-fanout`: Opening the song list requests a waveform for every song at once, decoding the whole library on a cold cache (uncertain)                                                                | low      | performance | fixed  |

### Docs and comments say what the code does (#846)

| Finding                                                                                                                                                                                                                   | Severity | Lens    | Status |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------- | ------- | ------ |
| `playback-lookahead-duplicated`: The 30 ms jump-commit lookahead is set in two places, and the MIDI poll interval depends on it only through a comment                                                                    | low      | quality | open   |
| `playback-stale-doc-on-lookahead`: A doc comment for a removed type (`SectionLoopMonitor`) is now attached to PUBLISH_LOOKAHEAD                                                                                           | low      | quality | open   |
| `lighting-dropped-universe-log-whitespace`: The 'Dropping DMX for universe' error message has about 22 spaces embedded in the middle, from a string literal continued without a backslash                                 | low      | quality | open   |
| `surfaces-stale-lock-middleware-claims`: Two doc comments say the web UI has its own 'lock middleware'. It has none: lock_policy.rs says everything goes through the gRPC LockGuard.                                      | low      | claims  | open   |
| `build-stale-udev-openssl-requirement`: libudev and OpenSSL are still required in build.rs, setup.sh, CI, the docs and the .deb Depends, but nothing in the dependency graph links either                                 | low      | claims  | open   |
| `build-design-docs-moved-past`: Three design docs that the code has moved past carry no note at the top: one says the shipped .fixture/.venue DSL does not exist, and two specify /api routes a test now asserts are gone | low      | claims  | open   |
| `build-findings-md-self-contradiction`: harness/FINDINGS.md says every entry has a failing check and is deleted once it passes, but all three entries are FIXED or WITHDRAWN                                              | low      | claims  | open   |
| `build-setup-no-node-check`: `./setup.sh` without --dev neither installs nor checks Node/npm on Linux, yet README tells users to run it and then `make build`, which needs npm                                            | low      | claims  | open   |

## Not covered

What the auditors said they did not reach or could not check. A later round starts here.

**playback**

- src/player/hardware.rs, lock_policy.rs, navigation.rs, seek.rs, status.rs, layers.rs: only skimmed. Device re-init and reload races were not reviewed.
- src/playsync.rs beyond ReadyGuard and cancel_due_to_failure; CancelHandle and SectionJumpLog concurrency were not audited.
- src/section_loop.rs beyond publish_jumps and its constants.
- src/samples/ (engine, voice, loader), src/notification/audio.rs, src/midi/morningstar.rs, src/midi/midir/beat_clock.rs: only grepped for send-failure handling. Voice stealing and sample loading on the trigger path were not reviewed.
- src/audio/cpal/manager.rs stream-rebuild loop and src/audio/health.rs liveness windows: read only as far as the error handler; the backoff and rebuild timing were not verified.
- src/audio/cpal/device/loop_scheduler.rs and src/audio/song_loop.rs crossfade/break-carry arithmetic.
- src/songs.rs and src/clock.rs past the first 200 lines.
- DMX behaviour on a failure stop (src/dmx is outside this area). What the lights do on a stop is undecided per AGENTS.md, so I did not judge it.
- No tests or benches were run. All findings come from reading the code, plus the rayon-core 1.13.0 source in the cargo registry for the spawn and wake path. The flake findings are margin arithmetic, not observed failures.

**lighting**

- gdtf::distill / instances_of (distiller.rs): I did not measure whether template references with fan-out are exponential in call count before MAX_INSTANCES truncates the output. It looks similar to the rig finding, but I have not run it.
- MIDI DMX playback (src/dmx/engine/midi_playback.rs), ambient (ambient.rs, 2.9k lines), the loop pass and crossfade code (pass.rs) and the show-rebuild timeline (dmx/engine/timeline.rs): only skimmed, not reviewed lens by lens.
- src/dmx/watcher.rs (show file watcher), patch_check.rs (olad probe), ola_client.rs: not reviewed beyond the reconnect path.
- src/lighting/ export.rs (MVR/GDTF export), fit/, brightness_changes/, evaluate.rs, files.rs, writes.rs, library.rs, asset_store.rs, venue_patch.rs, fixture_test.rs: not reviewed. In particular I did not check path handling for library/asset writes from uploaded file names beyond distill's mesh_file_name and rig stems, which look safe.
- crates/mtrack-core/src/lighting: lint.rs, names.rs, effects/composite.rs, parser/document.rs and writer.rs (round-trip editing): not reviewed. I did not check whether the editor/writer paths reach the same recursive grammar from the web UI's WASM rules crate (a stack overflow in WASM would only break the browser tab).
- Benchmarks in benches/ were not run, so the per-frame performance comments are from reading, not measurement.
- Hardware behaviour (real olad restart, a real Pi's memory limit) was not exercised. The OLA reconnect, overrun-panic and engine-drop findings are reasoned from code. The pest overflow and rig node explosion were reproduced in scratch binaries (under /tmp/claude-0/-home-user/be7401b0-176f-54e3-a321-f2b38275f407/scratchpad/deep and /tmp/claude-0/-home-user/be7401b0-176f-54e3-a321-f2b38275f407/scratchpad/rig).

**surfaces**

- The TUI (src/tui*) and src/state*: not read.
- BLE beyond dispatch.rs and the pairing.rs header (gatt, session, stream, codec, notify): not reviewed for frame-size or parsing faults. I did not check fuzz-target coverage for BLE frames.
- The gRPC submodules songs.rs, playlists.rs, config_service.rs, config_uploads.rs, stage.rs, watch.rs, advert.rs and lighting_convert.rs: only spot-checked. I did not check every handler's validation or error mapping.
- Most of src/webui/api (songs_api, lighting_writes, fixture_settings, fixture_test, mvr_api, devices, playlists): only SafePath usage was grepped, and each write path was not traced.
- controller.rs restart and reload logic, and the MIDI controller: not reviewed beyond the TransportBindings sharing.
- Hub: client URL and token handling and manifest validation were checked. sync.rs pull/push and standin.rs were not reviewed in depth. src/cli/hub.rs, cli/migrate.rs and most of cli/local.rs were not reviewed.
- Proto compatibility: the git history is shallow (54 commits, oldest 2026-11-14, no tags). I could only diff from the oldest commit, which shows additive changes (Pause, is_paused = 30). I could not compare against the 0.18.x release protos.
- No tests or builds were run. All findings rest on reading the code paths; the symlink finding (surfaces-project-root-resolved-two-ways) and the DNS-rebinding finding were reasoned through, not reproduced.
- gRPC and gRPC-Web request size and stream concurrency limits: I relied on tonic's default 4 MiB decode limit and did not check the number of concurrent Watch or WatchStage streams one client can open.

**core**

- crates/mtrack-core/src/audio/\* (beat_grid, midi_tempo, click_analysis, metronome, crossfade, peaks, sample_source): only grepped for from_secs_f64 panics; their logic was not reviewed.
- crates/mtrack-core/src/midi/\*, dmx/midi_dmx_store.rs, song_cache.rs, section_loop.rs, playlist.rs (the runtime playlist, 1.3k lines): not reviewed.
- crates/mtrack-core/src/config/\* other than player.rs, tempo.rs, song.rs fields, section/track/playlist field order and the legacy handling: controller.rs, trigger.rs, samples.rs, midi.rs, profile.rs and the rest were not checked for parse edge cases or valid-value lists duplicated elsewhere.
- edit/light_show.rs (2.6k) is under lighting edits and was left to the lighting area. edit/profile.rs was read only as far as its part list and without_inline_fixtures.
- util.rs: only the YAML writer and position parsing were read. The staged-write, restore and ownership code (about 1.5k lines) was not reviewed.
- crates/mtrack-rules-wasm: read lib.rs's boundary and bounds, config.rs and lighting.rs includes, and the Makefile's WASM_SOURCES derivation. The export-by-export behaviour and the tests in tests/\*.rs were not reviewed, and I did not compare against the TypeScript side for rules restated there.
- src/config/store.rs: read mutate/persist/write paths only. The profile update/remove paths and the checksum and concurrency logic were not reviewed.
- project.rs: read the manifest validation; the walk and the rest were not reviewed.
- No workspace build or test run (shared target dir). All findings were verified with a separate scratch binary (own target dir) depending on mtrack-core by path, at /tmp/claude-0/-home-user/be7401b0-176f-54e3-a321-f2b38275f407/scratchpad/probe.

**webui**

- Did not read SongDetail, ConfigEditor or StageView end to end; only their save/load paths and structure. SongLightingEditor, TimelineEditor, MvrImportWizard, FixtureTypesPanel, FixtureTest and SectionTimelineEditor not reviewed for races.
- e2e/mock-server not reviewed for rules it restates from the server (tests could be passing against the mock's own copy).
- e2e/journeys only partly reviewed (palette, song-light-files, stage3d, lighting excerpts); harness.ts restart/wait logic not examined.
- lib/stage (scene3d, layout, decklight, rig) not checked for geometry rules restated from Rust.
- No tests or builds were run; every finding is from reading the code paths cited. The pagehide/bfcache finding was reasoned from the code, not reproduced in a browser.
- Accessibility and i18n completeness not reviewed.

**build**

- Did not run the full workspace, the Playwright suites, make gen-proto/gen-wasm, mdbook (not installed here) or any Nix/Docker/pi-gen build; only the targeted mtrack-core midi_tempo test and `playwright test --list`.
- Could not check whether the stage-3d/stage-maximize Playwright tests, which call test.skip when there is no WebGL, actually skip in CI's headless chromium: no Playwright browsers are installed here.
- Did not verify that tests/systemd/Dockerfile builds when it copies only harness/Cargo.toml (no harness/src) for the workspace member; it runs only on pushes to main.
- docs/src: checked every relative link, every repo path cited in backticks, and the CLI subcommands and flags in reference/cli.md against `mtrack --help`. Did not read the rest of the prose against behaviour (configuration, lighting, interfaces pages) beyond what src/docs_tests.rs already enforces.
- Flutter app dependencies (app/pubspec) and how far behind they are were not checked.
- src/webui/api/ still exists although design/webui_grpc_design.md says nothing is served under /api. Whether that module is now only helpers for the gRPC services, or partly dead, is outside this area and was not traced.
- tests/packaging/test.sh, tests/pi-image/{test,boot}.sh, scripts/build-apt-repo.sh and scripts/fit-release-notes.sh were only skimmed, for silent skips.
- The CHANGELOG, and whether the verify-changelog action validates the [Unreleased] section's format (it appears to extract only the latest release), were not verified.
- The harness's runtime behaviour on hardware (scripts/hardware-test.sh) was not run; there is no hardware here.

- **The phone app** (`app/`) was not audited.

## Preferences

Not findings: nothing shown to fail. Kept so they are not proposed again as new.

- (playback) src/player.rs is 7.2k lines, but only about 1.7k are production code; the rest is its test module. The production part is mostly the Player transport. SongSources::prepare/resolve and load_playlists (player.rs:1534-1708) resolve directories and playlists from config, need no hardware, and are used by webui, cli and grpc. They could move to mtrack-core or a module of their own. Not filed as a finding because I could not show the two drifting.
- (playback) The audio monitor loop in cpal Device::play_from (device.rs:1796-2231) is a 430-line function covering source build, crossfade envelopes, liveness, loop scheduling and break-fade carry. Splitting it would make the failure paths above easier to audit.
- (playback) benches/mixer.rs builds a fresh mixer per iteration with iter_batched, so every sample includes the first-callback growth of the thread-local scratch Vecs, and it never uses BufferedSampleSource. A steady-state scenario with buffered sources would measure the callback as it runs on stage.
- (playback) BufferFillPool::new is called on every play_from (device.rs:1856), which spawns and tears down a rayon pool per song. One pool per device would avoid thread churn on a Pi between songs.
- (lighting) src/dmx/engine.rs is about 1030 lines of code followed by about 6400 lines of tests in the same file. The code itself already splits into submodules (ambient, playback, pass, timeline...), so the size is not two jobs. Moving the test module out to engine/tests.rs, as wire_tests.rs already does, would make the file navigable.
- (lighting) update_effects_at allocates every frame (commands.to_vec(), a fresh HashMap<u16, Vec<..>>, a Vec per universe), and EffectEngine::update clones effect-id Strings into a BTreeMap and sorts them every frame. At 44 Hz with tens of effects this is not a measured problem, but it is the loop a Pi runs continuously. A reused buffer would match how the mixer is written.
- (lighting) The release profile has no overflow-checks, so a cue time like @<very large minutes>:00.000 wraps silently in parse*time_string (minutes * 60 \_ 1000) rather than erroring. The values involved are absurd, so this is not reported as a finding.
- (surfaces) lock_policy::OPEN_WHILE_LOCKED lists each playback control twice, once by MCP tool name and once by gRPC RPC name. A table keyed by operation, with a name per surface, would make adding an open control on one surface and forgetting the other impossible. I found no drift today, so this is only a preference.
- (surfaces) MCP has no `pause` or `set_track_gain` tool although gRPC, OSC and the web UI have both. This is a feature gap, not a defect.
- (surfaces) mcp/service.rs mixes 66 tool handlers with roughly 1,300 lines of helpers: path resolution, lighting registration, playlist resolution, status and lighting snapshots. Splitting the helpers into submodules (status, lighting files, playlists) would make the file easier to navigate. Everything in it changes for the same reason (the MCP surface), so this is not a two-jobs finding.
- (surfaces) grpc.rs is about 1,400 lines of code and 2,300 lines of tests; the size is mostly tests, not mixed jobs.
- (surfaces) gRPC `Stop` with nothing playing is FAILED_PRECONDITION, while MCP `stop` answers `stopped: null`. Next and Previous differ in the same way. Each is reasonable for its own surface.
- (core) songs.rs mixes the runtime Song model (Song::new_in, tracks, MIDI, light shows) with song-directory discovery and naming of new songs (song_dirs, new_songs, name_new_songs, song_config_to_write, check_song_name_free, ~600 lines). These change for different reasons (playback model vs. project layout policy), and the second could live in songs/dirs.rs. Not reported as a finding because I could not point to a concrete failure the mix causes.
- (core) tempo.rs (3.2k lines) is about 1.3k lines of one job (the tempo map and its ramps) plus about 1.9k lines of tests. Splitting it is not warranted.
- (core) edit.rs builds OPERATIONS with five hand-indexed while loops. A small const fn concat helper would remove the offset arithmetic that has to be updated whenever an area is added.
- (core) SongOp/PlaylistOp `set_was` is a no-op for SetTempo/SetPart/SetAmbient, so when the inverse round-trip check in `apply` fails for those ops, nothing records it. Every non-restoring case I could construct was the set_part panic or comment theft reported above, so I left this as a preference: give those ops a whole-file fallback, or have apply return an error when its inverse does not give back the text.
- (webui) ConfigEditor Ctrl+S saves only the profile; with only samples or metronome dirty it is swallowed (preventDefault) and nothing happens. Saving whatever section is dirty would match the in-app guard.
- (webui) StageView.svelte (2.1k lines) mixes 2D plot drawing, plot editing/persistence (read-modify-write with version retry, 1017-1260) and card chrome (view/mode/maximize); the venue read-modify-write body mapping is also repeated in FitPage.svelte:211-224. Extracting a shared 'save venue edit' helper would keep the three in step.
- (webui) Many e2e tests use fixed waitForTimeout before negative assertions (venue-form-sync, lighting-venue-arrange, fixture-types, config-save-reload); they are weak rather than wrong, and slow.
- (webui) SongDetail's fallback 'Save failed' (SongDetail.svelte:705) is an untranslated literal.
- (build) About 45 #[allow(clippy::result_large_err)] on functions returning tonic::Status or axum::Response are justified (both are large external types), but clippy.toml's `large-error-threshold` could state that once instead of at each site.
- (build) About 20 #[allow(clippy::too_many_arguments)]: each is a candidate for a parameter struct, not a defect.
- (build) The 32 TODO/FIXME hits lead dissolved: every one is the MVR importer's `# TODO fixture` output format or a test of it. There is no deferred work hidden in a code TODO.
- (build) package.json pins an override `"minimatch": "11.0.3"` (npm has 11.0.9), and the reason is not recoverable from the shallow history. Pinning a transitive dependency to an exact patch blocks patch updates; record why or relax it to ^11.
- (build) The Playwright mock suite runs with `retries: 2` in CI, so an intermittent failure goes green as 'flaky'. Consider retries 0 (as the journeys config has) or failing on flaky.
- (build) The same ~8-step toolchain setup block (rust-toolchain, wasm tools, wasm-opt, setup-node, node_modules cache, build-ui) is repeated in about 9 jobs. A composite action would collapse it.
- (build) Makefile WASM_SOURCES and ci-changes.sh's wasm_sources() parse the rules crate's #[path] includes with two different regexes. One shared script would remove the risk that they drift.
- (build) @types/three and esbuild are in `dependencies` rather than `devDependencies` in package.json.
- (build) Nothing declares `rust-version` (MSRV). A source install with an old distro rustc (32-bit Pi users are told to build from source) fails with dependency compile errors instead of a clear version message.
