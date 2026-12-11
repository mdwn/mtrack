# mtrack phone app

A Flutter app (Android and iOS) that controls a running mtrack player over Bluetooth LE, or over
Wi-Fi when the player answers there (see [Wi-Fi](#wi-fi)). The protocol it speaks is documented in [`docs/src/interfaces/bluetooth.md`](../docs/src/interfaces/bluetooth.md)
and the design in [`design/bluetooth_remote_design.md`](../design/bluetooth_remote_design.md).

The app is not released: it is not in any store. It has five tabs: **Now** (the song, its time and
the transport, under the [Show strip](#the-show-strip)), **Library** (a **Playlist | Songs** switch at the top: the playlist, with a way to
switch playlist and an editor for the playlists: songs and their order, each song's fades, auto
play and ambient light, and the playlist's ambient light; or **Songs**, the song library, below),
**Sections** (tap a section
to jump to it, hold to loop it), **Levels** (a fader and a mute for each output track) and **Lights**
(below), with a connect screen for the first run and a small settings sheet. It follows the phone's
light or dark setting.

## Wi-Fi

The app prefers the network when the player answers on it, and falls back to Bluetooth when it
does not, without the person choosing. The seam is one level up from the radio:
`lib/src/protocol/player_channel.dart` (`PlayerChannel`) is "call this method with these request
bytes, get response bytes" and "open this server stream", plus the status and the state of the link.
`EnvelopeChannel` implements it over Bluetooth with the envelope (framing, chunking, request ids,
the two-stream limit and the cancel wait), and `GrpcChannel` implements it with real gRPC calls on
the player's gRPC port: plaintext HTTP/2, no generated stubs (a method is a path and its bytes), a
two second connect timeout, and a heartbeat (`GetNetworkInfo` every 8 s, 5 s to answer) because
a link that vanishes is not known to TCP for minutes, and the `grpc` package's own keepalive does
not end a connection that has a stream open. `PlayerClient` is the typed face: it knows
`PlayerService`'s methods and nothing of which carrier is under it, and errors reach the screens as
the same `PlayerException` with the same gRPC codes either way.

- Status over Wi-Fi is `WatchStatus` (`RemoteStatus`, the message Bluetooth pushes); nothing is polled.
- Where the player is: when connected by Bluetooth the app calls `GetNetworkInfo` and remembers the
  addresses, the gRPC port and the host name with the player (`RememberedPlayer`, in the
  preferences next to what Bluetooth needs); or **Enter an address** on the connect screen takes a
  host name or IP with an optional `:port` (`lib/src/app/wifi_address.dart`), and the player it
  makes is Wi-Fi only; or tap a player the connect screen found on the network (below), which is
  Wi-Fi only too.
- Connecting tries Wi-Fi first for two seconds (up to three addresses), then Bluetooth. On
  Bluetooth, with addresses known, it looks again every twenty seconds and moves over once the
  player answers and no call is in flight (it waits up to ten seconds for that, then leaves it to
  the next look). A Wi-Fi link that goes is reconnected like any other, Wi-Fi first.
- The wrong player: the host name the player reports on Wi-Fi is compared with the one remembered,
  and a different one is closed and ignored, falling back to Bluetooth (a Wi-Fi-only player keeps
  waiting for its own). A player from before `WatchStatus` / `GetNetworkInfo` answers
  `UNIMPLEMENTED` and simply stays on Bluetooth, with nothing said and no more tries.
- Over Wi-Fi the stage asks for the player's own frame rate, where Bluetooth asks for 10 a second.
- Every call over Wi-Fi carries `mtrack-where: phone` and, when the phone has a name and the call
  is not one made before the host is known to be the player chosen (`WatchStatus` on connecting,
  `GetNetworkInfo`, which a scan asks any host that answers), `mtrack-client-name` (`lib/src/platform/device_name.dart`: Android's device name from its
  settings, else the model; iOS gives an app only "iPhone"), as UTF-8 with control characters
  removed and cut to 64 characters, so the player records a change or a take as made "from
  Moose's Pixel". Bluetooth frames carry no headers: the player records those as from a phone,
  unnamed.
- The top bar shows a small Wi-Fi or Bluetooth mark beside the player's name, and the settings sheet
  says "Connected over Wi-Fi" or "Connected over Bluetooth".

Wi-Fi is open to whoever is on the player's network, as the web UI is; Bluetooth keeps its pairing.
See the [Bluetooth Control](../docs/src/interfaces/bluetooth.md#over-wi-fi) page and the design,
[`design/remote_phase3_design.md`](../design/remote_phase3_design.md) §4.

### Finding players on the network

While the connect screen is up the app browses for the DNS-SD service `_mtrack._tcp` that the player
advertises (instance name = the player's host name, TXT `v` and `web`; its SRV host label is
`<host name>-mtrack.local` and is never shown). `PlayerBrowser` (`lib/src/app/ports.dart`) is the
seam: one stream of the set of players found so far, each with its name, addresses and gRPC port,
which starts on listen and stops on cancel. `lib/src/platform/bonsoir_player_browser.dart` implements
it with the platform's own browser (`NsdManager`, Bonjour) through `bonsoir`, and is the only file
that imports the plugin.

- `Session` starts browsing with the Bluetooth scan (`startScan`) whether or not Bluetooth works,
  and stops it when a player is chosen, when the phase leaves `noPlayer`, and on dispose. The list is
  `Session.wifiFound`; `searching` is true while the scan runs and for the first six seconds of
  browsing (which goes on, so a late player still appears). A browse that fails sets `browseFailed`
  and the screen says "Could not search the network."; Bluetooth and the address field are
  unaffected. Having no Wi-Fi is not a failure: the list is just empty.
- Tapping a row is `connectToFound`: the addresses are tried IPv4 first, then IPv6, link-local last,
  at most three, with no pairing, and the player is remembered as Wi-Fi only under the id
  `mdns:<name>` with `RememberedPlayer.mdnsName` set.
- Staying found: when a player remembered with an `mdnsName` answers on none of its addresses, the
  connect browses for that name for four seconds and, when it is found at an address that was not
  tried, tries those and remembers them. A player that was just chosen from the list is not looked
  for again. One typed by address has no name, and relies on the list finding it again.
- The same player found over both radios is two rows; they are not merged.

### Scanning the network

For networks that drop multicast, **Scan this network** (beside "Enter an address") sweeps the
phone's own subnet. It is the one thing in the app that scans, and it is held to these limits, each
with a test (`test/app/network_scan_test.dart`, `test/ui/network_scan_test.dart`):

- Only on the button: `Session.scanNetwork`, called by nothing else. Opening the screen, "Look
  again", reconnecting and waiting never start it.
- Only the phone's Wi-Fi: `NetworkProbe.localAddresses` (`lib/src/app/ports.dart`, implemented over
  `NetworkInterface.list` in `lib/src/platform/io_network_probe.dart`) gives IPv4 addresses with
  their interface names, and `isWifiInterface` (`lib/src/app/network_scan.dart`) allows only
  `wlan<N>` (Android) and `en0` (iOS). An allowlist: mobile data, VPNs, loopback, hotspot and
  anything unknown are out.
- Only private addresses: `isScannableAddress` accepts 10/8, 172.16/12, 192.168/16 and 169.254/16.
  A public or carrier-grade NAT (100.64/10) address, no Wi-Fi interface, or an interface list that
  cannot be read gives "This phone is not on a network it can scan. Join the player's Wi-Fi, or
  enter an address." and no traffic.
- A /24: `sweepHosts` is `a.b.c.1` to `a.b.c.254` less the phone's own address (253), whatever the
  real netmask. Ports: 43234 and the remembered player's port if it differs (`sweepPorts`).
- Pace: `NetworkSweep` runs 32 workers, each trying one `host:port` at a time with
  `NetworkProbe.canConnect` (plain TCP connect, closed at once) and 400 ms to connect. 253 hosts on
  one port is 8 rounds, 3.2 s; on two ports 6.4 s. The sweep stops trying addresses at 8 s whatever
  is left, and the whole scan, confirmations included, ends at 12 s.
- Confirming: a host that accepts the connection is connected to as a player with
  `WifiLink.connect` (1.5 s) and asked `GetNetworkInfo` (1.5 s), four at a time and at most sixteen
  in all. Only a host that does both is listed, named by its host name (its address if the name is
  empty); the channel is closed either way. Anything that fails, a non-player, a player from before
  Wi-Fi, one that will not say its name, is dropped without a word.
- One list: scan results are Wi-Fi rows after the advert's (`Session.wifiEntries`). A scan result at
  an address and port the advert lists too is not shown twice; the advert row wins, and the scan row
  is back if the advert row goes. A scan row connects with `connectToScanned` and is remembered by
  its address and its name (`RememberedPlayer.byAddress`), with no service name.
- Stopping: the sweep is cancelled and its sockets closed when any player is chosen or typed, when
  the phase leaves `noPlayer` (a remembered player connecting), and on dispose. The button is
  disabled and reads "Scanning…" while it runs. A scan ends by itself, with "No players found on this
  network." when it found none; no dialog is ever shown.
- No new permission or plugin: `dart:io` sockets are not subject to `network_security_config.xml`
  (which covers the platform's HTTP stack), as a typed IP address already shows.

## The Show strip

A strip on the Now tab, under the player's name, says where the rig stands with its deliveries
(see the docs' [Delivering a Show to a Rig](../docs/src/deployment/delivering.md)): what has
arrived, is arriving, waits for a song to end or can't be taken, else the version it plays. A tap
opens the show sheet, with every line and the buttons under them. The sentences and the buttons'
labels are the rig's own (`deliver::words` in the player), sent with the delivery as `lines`, so
the phone says what the web page and the terminal say; the app adds none, and leaves out only
the set-aside copy's path on the rig's disk. `lib/src/app/arrivals.dart` (`Arrivals`, owned by
`Session`) holds it; `lib/src/ui/show_strip.dart` draws it.

- Where it comes from: over Wi-Fi, the app asks `GetDelivery` once on connecting (a new status
  stream's first statuses come before the player has read it), and then the `WatchStatus`
  statuses carry it; one without it changes nothing. Over Bluetooth the status characteristic has
  no room for it, so the app asks `GetDelivery` on connecting, every five seconds while the app is
  on screen, at once when a song starts or stops (a take that waits is made then), and after each
  button. A player from before deliveries (`PERMISSION_DENIED` or
  `UNIMPLEMENTED`) is asked once each time the app connects, and the settings sheet lists the
  show strip among what it is too old for; one with no project (`FAILED_PRECONDITION`) shows
  nothing.
- The buttons: **Take** (`Take`), **Cancel** (`CancelTake`), **Undo the take** (`Undo`), **Use
  v15's Hold On instead** and **Use the rig's Hold On again** (`UseSetAside`), one request at a
  time. **Not now** (`NotNow`, for the version that has arrived) puts that version's arrival
  lines away on the phone at once, until another version arrives, whatever the rig answers: the
  rig's lines go on offering it, since its Not now changes nothing it plays. The rig records it,
  calls off a take of that version that waits, and tells a hub it is paired with. A refusal
  ("v15 is not what has arrived, so Not now changes nothing.", the lock) keeps the sheet open to
  say why; a player from before `NotNow` says nothing, and with no link the rig is not told.
  The app never puts away a take that waits, which offers Cancel instead. Each answer shows the delivery
  it carries at once; the rig's words for it are shown under the lines unless a line already says
  them, and are forgotten when the sheet closes. A refusal says why, in the player's words ("Nothing
  has arrived whole, so there is nothing to take.", the lock).
- Over Wi-Fi, the player puts in the status the delivery it read up to three seconds before, and
  sends a status every second while a song plays, so for a moment after a Take the status can
  still say what had arrived. For four seconds after an answer, a status whose delivery is still
  the one from before the press is passed over.
- The rig is "this rig" in its sentences, as on its own surfaces: the phone is connected to one
  rig, named in the bar above.

## Songs

The **Songs** side of the Library tab's switch is the song library: every song on the player,
each row saying whether it loops, has lights, MIDI or samples, or failed to load. Songs are
grouped under their folders as the web UI's Songs page groups them: the songs at the top of the
songs directory first, then a heading for each folder, nested ones under their whole path
(`LIVE/2026 TOUR`), with how many songs it holds; tap a heading to close or open it, which the
app keeps until the player is forgotten. A search lists the songs that match, each with its
folder under its name. A player that does not say where its songs are shows one list. The
switch keeps the side last shown for the next launch, and each side keeps its place while the
other shows; it is not there while a playlist is being edited. It reads while the player is
locked. Tapping a song opens its page, which says the song's folder under its name: first what
it has that the phone does not change (tempo map, sections, metronome, pilot hints, MIDI, light
shows), then the settings it does, worded as the web UI's song editor words them:

- **Looping**: Loop Playback, the loop crossfade (a length, checked loosely here and properly by
  the player) and the tracks that switch at its midpoint.
- **Tracks**: each track's name, its file (picked from the audio files in the song's folder,
  with their channel counts) and the file's channel; add and remove.
- **Samples**: the song's own samples, their file, output track or channels, release and
  retrigger behaviour, voice limit and fade time. Velocity is shown and kept as the file has it;
  the triggers are listed and not changed here.

Changes are staged on the page and sent with **Save**, only the groups changed. A song changed
elsewhere meanwhile offers **Save anyway** or **Discard my changes**; a change the player
refuses is shown in its words. While the player is locked the page is read only. A change to
the song that is playing is saved at once and takes effect the next time it plays; turning
looping on or off changes at once whether Play and Next break out of it. A player too old for
the library says so, and the settings sheet lists it.

## The Lights tab

At the top is the ambient light's control (Auto, On, Off, and what the light is doing). Under it,
filling the rest of the tab, is the player's stage, live, as a plot or in 3D: the web UI's own stage
view, running in a web view from a copy of the page that ships inside the app, and fed the player's
stage stream (`WatchStage`) over Bluetooth. The app draws nothing of it and decodes nothing: it hands each
message of the stream to the page. The design is
[`design/bluetooth_light_view_design.md`](../design/bluetooth_light_view_design.md); its §8.1 is the
contract between the app and the page.

- The stream is open only while the Lights tab is the one showing, the app is on screen and the link
  is up. Leaving the tab, backgrounding the app or losing the link cancels it.
- The tab says "Waiting for the lights…" until the page is ready and has a layout; "Could not show
  the lights." with a **Try again** when the page cannot be loaded; and, against a player from
  before the stage stream, that the player is too old to show its lights. While the link is down the
  last picture stays, dimmed, under the "Reconnecting…" banner.
- Touches reach the page: its **Plot | 3D** switch, and the 3D view, which turns under a finger. The
  plot itself takes no touch. The view shown is remembered for the next launch.
- The 3D view draws each fixture from its model, which the app fetches from the player
  (`GetLightingAsset`, one file at a time, gzipped) the first time it is needed and keeps in its
  cache directory (`lib/src/app/asset_cache.dart`, at most 128 MiB, least recently used out first).
  A model's path holds its content's hash, so the cache serves every player and never goes stale.
  While models load the tab says so over the 3D view, with a bar; one that did not load is drawn as a
  box, and the tab says so with a **Try again**. Against a player that cannot send models it says
  the player is too old, and the models already in the cache still draw.
- The page is served to the web view by a small HTTP server inside the app, on the phone's loopback
  address (`lib/src/app/stage_server.dart`): a web view will not load module scripts or streaming
  WebAssembly from a file. It listens on 127.0.0.1 only, on a port the system picks, serves only the
  bundled page's files, puts them under a random path made at each start, and refuses a request
  whose `Host` is not its own; the 3D view's models are answered under the same random path. See
  [Network permission](#network-permission).

### The stage bundle

The page is built from the web UI (`src/webui/svelte`, `make build-stage-ui`) and is not committed.
`make app-stage-assets`, from the repository root, builds it with its 3D view
(`MTRACK_STAGE_3D=1`) and copies it to `assets/stage/`:

```sh
make app-stage-assets     # needs Node, Rust with the wasm32 target, wasm-pack, wasm-bindgen, wasm-opt
```

That is the web UI's toolchain. `./setup.sh` at the repository root installs it, except Node.js
on Linux, which it checks for and tells you to install. Run it before
`flutter build` or `flutter run`, and again when the web UI changes. `flutter analyze` and
`flutter test` do not need it: no test loads the real page. An app built without it works, and its
Lights tab says "Could not show the lights." The two `.gitignore` files under `assets/stage/` keep
the directories in a fresh checkout, so the asset entries in `pubspec.yaml` are true before the page
is built; Flutter leaves hidden files out of the bundle. The page adds about 0.86 MB to the APK, of
which 0.20 MB is the 3D view (three.js, mostly).

## The demo

**Try the demo**, a quiet button on every state of the connect screen, lets anyone use every tab
of the app with no player, no Bluetooth and no network: for a look around before owning a
player, and for checking a build of the app (an app-store reviewer has no player). It asks for no
permission, and the button is there with Bluetooth off, refused or missing.

- The player is simulated inside the app (`lib/src/demo/`). `DemoChannel` is a third
  `PlayerChannel`, beside Bluetooth and Wi-Fi: it decodes each call's method and request, has the
  `DemoPlayer` answer, and encodes the answer, so the rest of the app cannot tell it from a real
  player. Nothing leaves the phone, and nothing is written to its disk.
- It has eight invented songs with sections, three playlists (the player's own `all_songs`, a short
  set and a rehearsal list), a rig's output tracks with levels, the lock, the ambient light, and
  songs with samples and a loop. Play runs a clock, a song that ends moves the playlist on (and
  starts the entry whose auto play says so), and seeking, section loops, navigation, switching
  playlists, editing playlists and songs, gains, mutes, the ambient mode and the lock all work, with
  the real player's refusals (a song that plays does not give way to Next, a locked player refuses
  an edit) in its words and with its gRPC codes. The demo starts unlocked, so that editing can be
  tried. Everything is gone when the demo is left.
- The Lights tab draws a small invented rig (six pars on a front truss and four uplights at the
  back): the ambient look when stopped, following the ambient mode, and a slow colour chase while
  a song plays. It has no 3D models, so the 3D view has none to fetch and draws boxes, as for a
  player with none.
- While it is on, the player is called "Demo player", the bar shows a flask where the radio's icon
  would be, and a line across the top of the app, over every screen and sheet, says "Demo: nothing
  here is a real player" and offers **Leave**. The settings sheet offers **Leave the demo** where it
  would offer to forget the player.
- The demo is never remembered. A player remembered before it is left alone, and is connected to
  again when the demo is left; the app never starts in the demo; and while it is on nothing
  reconnects, retries, scans or uses Wi-Fi.
- What it cannot show: audio (there is none), 3D models, a show's deliveries (it answers as a
  player run without a project does, so the Now tab has no Show strip), and anything that depends
  on a real player's hardware. The simulation is the app's tests' friend too: `Session.startDemo` takes a
  channel factory, so a test gives the demo its own clock.

## Layout

- `lib/src/protocol/` is pure Dart with no Flutter or plugin imports: the chunk framing
  (`frame_codec.dart`, a port of `src/controller/ble/codec.rs`), the `PlayerClient` that numbers,
  frames and matches calls and carries server streams (`openStream`: messages on the `stream`
  characteristic, a cancel, an id kept until the player's last response), the playback clock, and
  `PlayerTransport`, the seam to the radio. `asset_download.dart` joins and unpacks a lighting
  asset as `GetLightingAsset` streams it.
- `lib/src/app/` is the application layer, also with no plugin imports, and where every decision is
  made:
  - `Session` (a `ChangeNotifier`) owns the connection and everything the screens show: it finds the
    player, runs the connect sequence (connect, pair at once if not paired, subscribe, read the
    status, fetch the song's sections and the playlist), remembers the player, reconnects with
    backoff (1 s, 2 s, 5 s, then every 5 s), follows the status, and sends the actions, one in flight
    per kind.
  - `PlayerLink` is the seam over the radio for what `PlayerTransport` does not cover: scanning,
    adapter and permission state, connecting, pairing. `PlayerStore` (the remembered player) and
    `ScreenWake` are the other two seams.
  - `sections.dart` turns a song's sections and beat grid into time ranges, the way the player does
    when it seeks to or loops a section.
  - `stage_watch.dart` keeps the player's stage stream (`WatchStage`) open while anything listens
    to `Session.watchStage()`: one stream for every listener, opened again after a reconnect, with a
    reset before each new stream. It hands on the serialized messages and decodes nothing. The
    Lights tab is its listener.
  - `stage_pusher.dart` hands that stream to the stage page, one JavaScript call at a time: nothing
    before the page is ready, resets and layouts in order and never dropped, the newest frame only,
    and the stream started over for a page that loads again.
  - `stage_server.dart` is the loopback server the page is loaded from. It reads the files, and
    the 3D view's lighting assets, through functions it is given, so its tests serve made-up files
    over real sockets.
  - `lighting_assets.dart` fetches the player's lighting assets for the 3D view, one at a time, and
    `asset_cache.dart` keeps them on the phone.
  - `arrivals.dart` is the Show strip's state: the rig's delivery and its lines, and its buttons.
- `lib/src/demo/` is the simulated player of the demo (see [The demo](#the-demo)): `demo_player.dart`
  is the player's state and behaviour on an injected clock, `demo_content.dart` its invented songs,
  playlists and tracks, `demo_stage.dart` the rig and look of the Lights tab, and `demo_channel.dart`
  the `PlayerChannel` that puts it behind the same seam as a real player.
- `lib/src/protocol/` is the protocol without a radio: `player_channel.dart` is the seam,
  `envelope_channel.dart` and `grpc_channel.dart` are its two carriers, `player_client.dart` the typed
  calls, and `frame_codec.dart`, `asset_download.dart` and `playback_clock.dart` what they share.
  `lib/src/platform/grpc_wifi_link.dart` opens `GrpcChannel`s for the session.
- `lib/src/ble/` (`ble_transport.dart`, `ble_link.dart`) is the only code that touches the Bluetooth
  plugin. `lib/src/platform/` holds the other plugin adapters: `shared_preferences`, `wakelock_plus`,
  `bonsoir` (`bonsoir_player_browser.dart`, browsing for players), `device_info_plus`
  (`device_name.dart`, the phone's name),
  and `webview_stage.dart`, the web view the Lights tab shows the stage page in (`webview_flutter`)
  with the reading of the bundled page from the app's assets. None of these can be tested without a
  phone, so each is kept to translating calls.
- `lib/src/ui/` is widgets only: the theme (`theme.dart`), the screens, the Show strip and its
  sheet (`show_strip.dart`), and the press-and-hold Stop button (`hold_to_stop.dart`). No protocol logic. `stage_surface.dart` is the seam the Lights tab
  (`lights_screen.dart`) sees the web view through: `StageSurface` (load, run JavaScript, the page's
  messages, errors, a widget) and `StageHost` (where the page is, and a new surface).
- `lib/main.dart` wires the real radio, store, wake lock and web view, and puts the lighting asset
  cache in the app's cache directory (`path_provider`).
- `lib/gen/` is the protobuf messages, generated and not committed.
- `assets/fonts/` holds Nunito, Inter and JetBrains Mono (variable fonts, SIL Open Font License; each
  `OFL.txt` is beside its font and shown on the app's licence page). They are bundled so the app needs
  no network.
- `assets/stage/` is where the stage page goes (see [The stage bundle](#the-stage-bundle)).
- `test/` holds the tests. `test/support/delivery.dart` is a rig's deliveries with the lines the
  player's `deliver::words` writes for each state, word for word. `test/support/fake_stage.dart` is the fake `StageHost` and `StageSurface`
  the widget tests run the Lights tab against. `test/support/fake_player.dart` is an in-memory player behind
  `PlayerTransport`; `fake_link.dart` is the fake `PlayerLink`; `rig.dart` is a player with songs and
  playlists that answers like the real one and sends the status. The frame tests read the golden vectors
  in `../src/proto/ble/v1/testdata/frames.json`, which the Rust codec's tests read too.

## Setup

You need the Flutter SDK (the version in `.github/workflows/app.yaml`, `FLUTTER_VERSION`) and
`protoc` 3.15 or newer on `PATH` (`scripts/install-protoc.sh` installs one).

```sh
make gen-app-proto        # from the repository root: generate lib/gen
cd app
dart format lib/main.dart lib/src test
flutter analyze
flutter test
```

`make gen-app-proto` has to run before `flutter analyze` or `flutter test`, and again whenever
`src/proto/` changes. The Dart plugin for protoc is the `protoc_plugin` dev dependency, so the
generator's version is pinned by `pubspec.lock`.

The tests cover the connect sequence, reconnecting (with fake time), every action and its failures,
the section arithmetic, the stage pusher, the loopback server (over real sockets), fetching and
caching the lighting assets (the cache on a real temporary directory), and each screen in
each state in both themes, at normal and 1.3x text, on a 360x640 phone, where a layout overflow fails
the test. There are no golden-image tests: font
rendering differs between machines.

## Building and installing

Building needs the Android SDK (platform and build tools, with its licences accepted) and a JDK 17
for an APK, or Xcode on a Mac for iOS. Neither is needed for the commands above.

```sh
make app-stage-assets          # from the repository root: the Lights tab's page
cd app
flutter build apk --debug      # app/build/app/outputs/flutter-apk/app-debug.apk
flutter run                    # on a connected phone
```

To put the APK on an Android phone, enable USB debugging and run
`adb install -r build/app/outputs/flutter-apk/app-debug.apk`. Or take it from CI: the "Build the
Android app" job of the app workflow uploads `mtrack-remote-debug-apk` (kept for 7 days); download it
from the run's page, copy it to the phone and open it (Android asks to allow installing from the
source). It is signed with the debug key, so it is for trying, not for a store.

The iOS project is built (`flutter build ios --no-codesign --debug`), with the stage page, when the
Android one is, and the app is checked for the page as the APK is. It is unsigned, so there is no
iOS artifact to install: running it on an iPhone needs Xcode and an Apple developer account for
signing.

Bluetooth does not work in the Android emulator or the iOS simulator, so the radio path needs a
real phone.

## What is not verified without a phone

Everything above `lib/src/ble/` and `lib/src/platform/` is tested against fakes. On an iPhone SE
(3rd generation, iOS 27.2), with a release build signed for development, the app has connected to a
player over Wi-Fi; found it over Bluetooth, paired with it at the system's prompt and connected; and
shown the stage in the Lights tab. The details below have not been checked on it, and what they
say has not run on a device:

- Scanning, filtering on the service, and the signal strength the scan reports.
- Connecting, the MTU request (517 on Android), service discovery and subscribing to notifications.
- Pairing: that `pair` makes the player and the phone bond, that a refused or closed pairing window
  comes back as a failure (which the app shows as "not accepting new phones"), and that a phone
  already paired reports so (`isPaired`). On iOS pairing is started by the system when an encrypted
  characteristic is used, so the app reads `status` to start it.
- The permission prompts, "Bluetooth off" detection, and what the adapter reports while the system
  is still starting.
- The `stream` characteristic: that discovery lists it on both platforms, that subscribing to it
  works, and that a player from before streams (which has none) still connects. A phone that
  bonded before the player had it may remember the service without it: on Android the app then
  discovers once more with the phone's cache dropped (`clearGattCache`, a hidden call), which has
  never run; iOS has no such call and relies on the player telling the phone its services changed.
- Stream messages and call answers interleaving on the air, and what the stage stream does to the
  latency of a tap.
- A dropped link being noticed, and reconnecting after it, including a phone that leaves and returns
  to range, and the player restarting.
- The remembered player surviving a launch, and the phone's per-app identifier for the player (a
  MAC address on Android, a per-phone UUID on iOS) staying the same.
- Wi-Fi, all of it (`lib/src/protocol/grpc_channel.dart` and the session logic around it are tested
  against an in-process gRPC server and a fake network, never a player): that gRPC to the Rust
  player's port works from the phone (HTTP/2 framing, `WatchStatus` and the streams against tonic);
  that `mtrack.local` resolves on Android (the system resolver does not always do mDNS, so a
  typed name may not work where an IP does); that the heartbeat finds a phone leaving range in
  about ten seconds and not falsely on a busy network; the Wi-Fi to Bluetooth fallback and the move
  back, on a real network; iOS asking for local network access and what it does when refused; and
  Android sending the app's sockets over mobile data when the Wi-Fi network has no internet
  (see [Network permission](#network-permission)).
- Browsing for players (`lib/src/platform/bonsoir_player_browser.dart`, all of it; only the session
  logic around it is tested, against a fake): that `NsdManager` on Android and Bonjour on iOS find a
  `_mtrack._tcp` service and resolve it to addresses, a port and the `v` record (`bonsoir` asks
  for the TXT record itself on Android, with a multicast query of its own); that the instance name
  and not the `<host name>-mtrack.local` host label is what comes out; which addresses come back (IPv4
  and IPv6 mixed, link-local ones with or without a zone); that a service lost on the network
  leaves the list; that it works with a VPN up (the Pixel runs Tailscale) and with Wi-Fi that has
  no internet; that it needs no permission on the Android versions in use, and what a newer Android
  that asks for local network access does; and, on iOS, the local network prompt coming at the
  first browse, and what the list does when it is refused (empty, or the "Could not search the network."
  line; which one depends on what the plugin reports, and the code treats only an error from it as a
  failure). Re-finding a remembered player by its name
  after its address changed has not run on a network either.
- Scanning the network (`lib/src/platform/io_network_probe.dart` and the session logic around it, tested
  against a fake): that `NetworkInterface.list` on the phone returns the Wi-Fi interface under the name
  the allowlist expects (`wlan0` on Android, `en0` on iOS), including on Android versions that restrict
  reading interfaces, and with a VPN up (the Pixel runs Tailscale: that the VPN's address is never
  taken and the sweep's sockets still reach the LAN); that 32 connects at a time and 400 ms are
  enough to find a player on a real access point without upsetting it, and the sweep ends in
  the time the numbers say; a guest network with client isolation (every address silent, "No players
  found on this network."); Wi-Fi off and mobile data only (the not-scannable line); a network that is
  a /16, where only the phone's /24 is seen; and, on iOS, that the sweep needs no prompt beyond
  the local network one already shown.
- The Show strip against a real player over Bluetooth (`lib/src/app/arrivals.dart` and the sheet
  are tested against a fake rig whose lines are written as the player's are): Take, Waiting and
  Taken; `GetDelivery` every five seconds alongside the status and a stream. Not now reaching
  the rig (`NotNow`, and through it a paired hub) from a phone has not run either. Over Wi-Fi it
  has run, on 2026-12-10, on a Pixel 10 Pro Fold (Android) against a Raspberry Pi 4 running
  `5dbb21a9`: Take while a song played showed the rig's Waiting line, then Taken when the song
  ended, the rig saying "Taken at 22:48, from Pixel 10 Pro Fold" (Android's `DEVICE_NAME`);
  Cancel while it waited left the rig as it was; and after a setlist edit from the phone, a take
  kept the rig's copy, with "Use v5's … instead" and "Use the rig's … again" swapping it each way.
- The phone's name (`lib/src/platform/device_name.dart`, `device_info_plus`): what Android's
  `DEVICE_NAME` holds on phones other than the Pixel above (on it, "Pixel 10 Pro Fold", which
  reached the rig), and that iOS gives "iPhone"; and that a name that is
  not ASCII reaches the player over Wi-Fi from the phone (the player's own test sends one over
  HTTP/2, and the app's test only an ASCII one, since its test server reads headers as ASCII).
- Keeping the screen on while connected (`wakelock_plus`), and releasing it in the background.
- Haptics on Play and Stop, and the feel of the 600 ms hold under a real finger.
- The bundled variable fonts' weights on a real device (the tests load the files but cannot show
  that the weight axis is applied), and how the screens look: they were checked in a rendered test
  at 360x640, not on a phone.
- TalkBack and VoiceOver reading the screens and the Stop button's long-press action.
- The Lights tab's web view, all of it (`lib/src/platform/webview_stage.dart` and everything it
  stands for in the tests): that the web view loads the page from the loopback server on Android
  (cleartext to 127.0.0.1, the `INTERNET` permission in a release build) and on iOS (the local
  networking exception); that the page's modules and WebAssembly load from it and the page says
  `ready`; that the plot draws from the stream, in both themes with no seam or flash around it; that
  a JavaScript call carrying a layout of tens of kilobytes goes through; that touches do not reach
  the page and the tab bar still works over it; that the server survives the app's time in the
  background, or is replaced when it does not; what the web view does when the system kills its
  renderer; and what a screen reader says for the stage.

## Identifiers

The application id is `com.nonchord.mtrack`, the same on Android and iOS. Flutter has no single
place for it; change it in all of these:

- `android/app/build.gradle.kts`: `namespace` and `applicationId`.
- `android/app/src/main/kotlin/.../MainActivity.kt`: the `package` line, and the directory it is in.
- `ios/Runner.xcodeproj/project.pbxproj`: every `PRODUCT_BUNDLE_IDENTIFIER` (`.RunnerTests` beside
  it for the tests; iOS cannot have an underscore).

The display name, "mtrack", is `android:label` in `AndroidManifest.xml` and `CFBundleDisplayName`
in `ios/Runner/Info.plist`.

## Dependencies

The app uses [`universal_ble`](https://pub.dev/packages/universal_ble) (BSD-3-Clause) for the radio;
its Linux desktop backend pulls in `bluez` and `dbus` (MPL-2.0), which the app does not use but which
ship in its licence notices. `PlayerLink` and `PlayerTransport` are all the rest of the app depends
on, so the plugin can be replaced by rewriting `lib/src/ble/`. The others are `shared_preferences`
(the remembered player), `grpc` (Wi-Fi; Apache-2.0, with `http2` and a few of Google's auth packages it
pulls in, BSD-3-Clause or Apache-2.0), `wakelock_plus` (keeping the screen on), `bonsoir` (finding players on the network by DNS-SD; MIT, with
its per-platform packages, `bonsoir_android`, `bonsoir_darwin`, `bonsoir_linux`, `bonsoir_windows` and
`bonsoir_platform_interface`; the app uses the first two, and `PlayerBrowser` is all the rest of the app
depends on, so it can be replaced by rewriting `lib/src/platform/bonsoir_player_browser.dart`), `package_info_plus` (the version
on the settings sheet, and already a dependency of `wakelock_plus`), `device_info_plus` (the phone's
name, sent over Wi-Fi; it reads `Settings.Global.DEVICE_NAME` on Android and `UIDevice.name` on
iOS, with no permission; its Windows backend brings `win32_registry`, which the app does not use) and `webview_flutter` (the Lights
tab's web view), all BSD-3-Clause. There is no
state-management package: `Session` is a plain `ChangeNotifier`.

## Network permission

The app talks to nothing but the player, over Bluetooth or, since [Wi-Fi](#wi-fi), gRPC on the
player's own port. The network declarations are:

- Android: `android.permission.INTERNET` in `AndroidManifest.xml`. Android gives an app no sockets
  at all without it, loopback included; Wi-Fi gRPC and the Lights tab's loopback server both need it.
  `res/xml/network_security_config.xml` allows cleartext HTTP to `127.0.0.1` and nowhere else; it
  governs the platform's HTTP stacks and the web view, not the Dart sockets the gRPC connection uses,
  so it does not block plaintext gRPC to a LAN address, and the web view stays limited to loopback.
- Android, from `bonsoir`'s own manifest, merged in at build time (nothing is added by hand):
  `CHANGE_WIFI_MULTICAST_STATE`, a normal permission with no prompt, which lets it hold a multicast
  lock while it browses. (It also declares `INTERNET`, which the app has already.) No location
  permission, and none for Bluetooth beyond what is below.
- iOS: `NSBonjourServices` with `_mtrack._tcp`, which is all iOS lets the app browse for.
- iOS: `NSAppTransportSecurity` with `NSAllowsLocalNetworking` in `Info.plist` for the stage
  page, and `NSLocalNetworkUsageDescription` ("mtrack uses your local network to control your
  mtrack player over Wi-Fi."), which makes iOS ask once before the app may reach a device on the
  network. Not run on a phone.

The stage page asks the network for nothing but its own files: no fonts, no API, no websocket.

On Android, when the Wi-Fi network has no internet (a player's own network) and the phone has
mobile data, the system keeps mobile data as the default network, the app's sockets leave that
way, and the app stays on Bluetooth. The answer is the phone's own: choosing **Stay connected**
when Android says the network has no internet makes that Wi-Fi the default network (or mobile
data can be turned off). The docs and the "Nothing answered" message say so. Binding the process
to Wi-Fi (`ConnectivityManager.bindProcessToNetwork`) was tried and dropped (Mike, 2026-11-12):
Android refused it on a Pixel with a VPN up, and staying connected covers the case without
platform code. That staying connected is enough has not been run on a network without internet.

## Bluetooth permissions

Android declares `BLUETOOTH_SCAN` (with `neverForLocation`) and `BLUETOOTH_CONNECT`, which Android
12 and newer ask for at run time, and the legacy Bluetooth and location permissions limited to
Android 11 and older (`maxSdkVersion="30"`). iOS declares `NSBluetoothAlwaysUsageDescription`.
`universal_ble` asks for the permissions itself when a scan starts, and the connect screen has a
button that asks again after a refusal.
