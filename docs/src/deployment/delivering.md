# Delivering a Show to a Rig

A new version of a show reaches a rig without touching what plays. Whatever carries it (`rsync`,
a USB stick, a script, `mtrack pull` from a [published show](publishing.md), the mtrack hub) only
fills a landing folder beside the project, the **arrivals** folder. The rig says what has arrived, and nothing the player reads changes until
someone **takes** it, from the rig's web page, its terminal, or the phone app. A take waits for
the song playing to end, keeps any song that was changed on the rig (on a rig's
[first take](#taking-a-version), any that mtrack recorded as edited there), and can be undone with
no network.

## What the rig keeps

Everything is in `.mtrack/` in the project's directory. Its name starts with a dot, so it is
never one of the project's files.

| Path | Holds |
|---|---|
| `.mtrack/arrivals/next/` | One version waiting to be taken. The player never reads it. |
| `.mtrack/arrivals/next/.arrival.json` | Written last, by whatever filled the folder: which version it is, and that it is all there. |
| `.mtrack/arrivals/set-aside/v<n>/<path>` | A copy of a song that a take or a swap did not put in place. |
| `.mtrack/arrivals/not-now.json` | Not now, said at the rig of what has arrived, until a take or another version arriving. |
| `.mtrack/delivered.json` | The version last taken, file by file. |
| `.mtrack/changes.json` | Which song was changed on the rig, where, and when. |
| `.mtrack/previous/` | What the last take replaced, for its undo. |
| `.mtrack/sources.json` | Headers to send to the sources `mtrack pull` pulls from ([Access](publishing.md#access)). Written by hand. |
| `.mtrack/hub/` | The pairing with the mtrack hub, on a paired rig ([The hub](#the-hub)). |

## The arrivals folder

Fill `.mtrack/arrivals/next/` with the version's files, laid out as the project holds them, then
write `.arrival.json` in it **last**:

```json
{ "format": 1, "version": 15, "source": "files.example.org", "sent": "2026-12-08T17:20:00Z", "by": "Alex" }
```

- `format` (1) and `version` (a whole number) are required.
- `source`, `sent` (RFC 3339) and `by` are optional, and only said: "v15 has arrived. From
  files.example.org · sent Tue 17:20 by Alex". Each source numbers its own versions, so a rig
  that plays a v4 copied in by rsync can see the hub's v4 arrive. When two versions the rig names
  share a number and not a source, it names each by its source: "This rig plays v4 from
  .mtrack/arrivals/next." and "v4 from the hub has arrived".
- `source_id` is optional: the source's own name for the version (the hub's revision id). Once the
  version is taken, the rig tells it back to that source as what it plays.
- `files` is optional: the version's manifest, each path with its `sha256` (64 lower-case hex
  characters) and `size` in bytes, as `"songs/Hold On/click.flac": { "sha256": "41aa…07", "size":
  30211874 }`. With it, the arrival is whole once every file it names is in the folder at its size,
  and a take checks each file's hash; files the folder holds besides are not the version's.
  Without it, the version is every file in the folder.
- Any name starting with a dot is not one of the version's files, at any depth.

- `stopped` is optional: `{ "at": "<RFC 3339>", "cause": "the connection dropped at 17:52" }`,
  written by whatever fills the folder when it stops before every file is there. The rig then says
  "v15 stopped arriving at 130 of 240 MB: the connection dropped at 17:52. …" rather than that it
  is arriving. Write the marker again without it to carry on. When the source is `the hub`, the
  sentence ends "It carries on by itself when it can."; otherwise "Run the same pull to carry
  on."

Until `.arrival.json` is there, nothing has arrived. A marker with `files` may be written first,
before the files: the arrival is not whole until every file it names is there at its length, and
meanwhile the rig says how much is there ("v15 is arriving from files.example.org: 130 of 240
MB"). Each file must then be put in place whole (written beside it and renamed), since its length
is all that is looked at until the take checks its hash. `mtrack pull` fills the folder this way.

`mtrack arrivals open` readies the folder: it takes away `.arrival.json`, so what is there can't
be taken until it is written again, and links each of the project's files into the folder that it
does not hold already. A copy tool that compares files then sends only what differs. Where links
can't be made (a FAT or exFAT disk), it copies the files instead, says so, and says how much space
the copy took. Nothing in the project is changed, and nothing already in the folder is removed.

**Never copy into the folder with `rsync --inplace`**, or anything else that writes a file where
it is. After `arrivals open` a file in the folder is the project's own file, linked: written in
place, the live file changes with it, mid-song if one is playing. The rig sees it, and says the
song was changed "by hand", but the change is made. A plain `rsync -a` writes each file it
changes beside the old one and renames it into place, which leaves the project alone.

## Taking a version

A take applies the arrival when it is whole (every file there, at its hash and size), when the
project as it would be loads with the player's own loader, and when no song is playing. A song
playing, paused or fading out, or one waiting to start by itself, makes the take wait for the
player to be idle; Cancel stops the wait. Each file move is journaled, so a take cut short (the
power goes) is finished by the next mtrack command or by the player before it reads the project:
the journal is on the disk before the first move, and the moves before it says they were made.

The take works on **units**: a song's folder (a folder holding a `song.yaml` or `song.yml`) with
everything in it, and each other file on its own (`mtrack.yaml`, a playlist). For each unit it
compares the version last taken, what is on the rig, and what arrived:

| Unit is… | The take |
|---|---|
| unchanged here | takes the arrival's copy |
| changed here, and the arrival doesn't change it | keeps the rig's |
| changed here, and the arrival changes it too | keeps the rig's, and puts the arrival's copy in `set-aside/` |
| added here, and absent from the arrival | keeps it |
| deleted here, and changed in the arrival | stays deleted; the arrival's copy is set aside |
| on a first take: edited here through mtrack, and the arrival has it otherwise | keeps the rig's, and puts the arrival's copy in `set-aside/` |
| on a first take: removed here through mtrack, and the arrival has it | stays removed; the arrival's copy is set aside |
| on a first take: any other, and the arrival has it otherwise | takes the arrival's copy |

A **first take** is one on a rig that has never taken a version, or whose last version's files are
not known (a migrated rig, above). With no version to compare with, the rig can't tell from its
files which songs were changed on it, so it goes by `changes.json`: a song mtrack recorded as
edited on this rig (on the web page, from the phone, through the MCP or in a terminal) is kept,
and the arrival's copy set aside, and one mtrack recorded as removed stays removed; every other
song takes the arrival's copy. A change made by
hand before the first take is replaced, but it is in `previous/`, and one Undo brings it back.
A song the arrival does not have is kept. Every later take goes by the table's first five rows.

**Not now** puts the arrival's card away on the surface it was pressed on, and changes nothing
on the rig. Pressed on the web page or in the phone app, it is said to the rig (gRPC `NotNow`),
which keeps it in `not-now.json` until the version is taken or another arrives, so that a hub
the rig is paired with is told the rig stays where it is (below), and calls off a take of that
version that waits for a song. Cancelling a take that waits for a song counts as Not now for its
version, from any surface.

**Undo the take** puts back what the last take replaced, needs no network, and holds until the
next take; a song changed here since the take stays as it is. **Use v15's Hold On instead**
(`mtrack use-set-aside "Hold On"`) swaps a set-aside song in, setting the rig's copy aside in its
place, and **Use the rig's Hold On again** (`mtrack use-rigs "Hold On"`) swaps it back. Neither
swap is the take's undo, and neither touches it.

### From the phone

The phone app's **Now** tab has a strip under the player's name with the rig's line: what has
arrived (or is arriving, waits, or can't be taken), else the version it plays. Tapping it opens
the show: every line the web page's Arrivals card has, in the same words, with the same buttons
(**Take v15**, **Not now**, **Cancel**, **Undo the take**, **Use v15's Hold On instead** and
**Use the rig's Hold On again**). The phone says "Hold On is playing. A take waits until it
ends." before Take is pressed, and leaves out where a set-aside copy is on the rig's disk. It
works over Bluetooth and Wi-Fi alike, and the player's lock refuses its buttons as it refuses the
web page's: a Take is told what it would take ("Player is locked. Unlock it to take v15."). A
take the hub decides (below) is made on a locked player all the same: the lock keeps out what is
done at the rig, and the hub's target is the band's decision. Not now puts the arrival away on the phone even when the rig refuses it, and the
sheet stays open to say why ("v15 is not what has arrived, so Not now changes nothing.").

## Where a change was made

mtrack has no user accounts ([Service Hardening](security.md)), so the rig records **where** a
change to a song was made, and names a device or a Unix user only where there is one:

| `where` | Made | Said as |
|---|---|---|
| `web` | on the web page | "on the web page" |
| `phone` | from the phone app: over Wi-Fi with the phone's name, which the app sends; over Bluetooth with none | "from Moose's iPhone", "from a phone" |
| `mcp` | through mtrack's MCP | "through an assistant" |
| `terminal` | from the command line, with the Unix user | "in a terminal (pi)" |
| `by_hand` | a file changed any other way, seen by its hash; at its last write | "by hand" |
| `hub` | the hub carrying out a Take pressed there | "because it was taken in the hub" |

## Commands

```text
mtrack status        [--json] [-H host:port] [<project>]
mtrack take          [--json] [--cancel] [--wait] [<project>]
mtrack undo          [--json] [<project>]
mtrack arrivals      [--json] [open] [<project>]
mtrack use-set-aside <song> [--json] [<project>]
mtrack use-rigs      <song> [--json] [<project>]
mtrack pull          --from <https-url|dir> [--json] [--allow-older] [<project>]
```

`mtrack pull` fills the arrivals folder from a published show; [Publishing a Show for Rigs to
Pull](publishing.md) describes it, with `mtrack publish`, which writes one.

`<project>` is a project directory or its `mtrack.yaml`. Left out, it is the packaged player's
(`MTRACK_PATH`, from the environment or `/etc/default/mtrack`), else the current directory. With
a player running on the project, each command asks the player over its gRPC controller, so the
player makes the take and reloads; with none, the command works on the files itself. `pull` only
fills the arrivals folder, which the player does not read, so it does that itself either way.

`take` does not wait for a song: it answers at once, `"waits_for_song": true` when the take waits.
`--wait` blocks until the take is made or cancelled. Every command takes the project's lock, waits
up to 30 seconds for another to let it go, and then gives up with "Another mtrack command is
working on this project." The exit codes are the same for every command:

| Code | Meaning |
|---|---|
| 0 | Done. For `take`, also queued until the song ends, with `waits_for_song: true`. |
| 2 | Usage. |
| 3 | Nothing to do: nothing has arrived whole, nothing to undo, it already plays it, no take waits. |
| 4 | Refused: the arrival does not load, a file is not the one named, its `.arrival.json` is of another format; for `pull`, what [Pulling](publishing.md#pulling) lists. Nothing changed. |
| 75 | Try again: the lock was held for 30 seconds, or files were written while a take was checked; for `pull`, its source could not be reached or stopped part-way. Nothing that plays changed. |
| 1 | Anything else. |

With `--json`, a command prints one JSON object: what it did beside the status after it, or
`{"error": {"kind": "nothing" | "refused" | "again" | "failed", "message": "…"}}` on stdout with
the exit code above.

### `status --json`

```json
{
  "format": 1,
  "project_dir": "/var/lib/mtrack",
  "plays": 15,
  "changed_here": [{ "unit": "songs/Hold On", "where": "web", "device": null, "at": "2026-12-09T16:40:00Z" }],
  "arrived": null,
  "set_aside": [{ "unit": "songs/Hold On", "from_version": 15, "path": ".mtrack/arrivals/set-aside/v15/songs/Hold On", "copy": "arrival" }],
  "would_set_aside": [],
  "undo": { "back_to": 14 },
  "waits_for_song": false,
  "fetch_waits": null,
  "playing": null,
  "taken": { "at": "2026-12-09T18:05:00Z", "where": "phone", "device": "Moose's iPhone" },
  "refused": null,
  "names": { "songs/Hold On": "Hold On" }
}
```

| Key | Is |
|---|---|
| `format` | 1. |
| `project_dir` | The project's directory. Every other path is from it. |
| `plays` | The version last taken, or `null` before the first. |
| `changed_here` | Each unit changed on the rig since that version (before a first take, each one mtrack recorded as edited or removed here): `unit` (its path), `where` (above), `device` (the phone's name or the Unix user, else `null`) and `at` (RFC 3339: the edit's time, or for a change by hand its newest file's last write; `null` for a song removed by hand). |
| `arrived` | What is in the arrivals folder, or `null`: `version`, `source`, `whole`, `have_bytes`, `total_bytes`, `sent` and `by` (as `.arrival.json` says them, else `null`), `changes` (each unit it changes from the version taken), and `stopped` (`at` and `cause`, as `.arrival.json` says them, while it is not whole; else `null`). `null` too when what is there is the version the rig plays. |
| `set_aside` | Each unit of the version the rig plays with a copy set aside: `unit`, `from_version`, `path`, and `copy`, whose it is: `arrival` (the rig's is in place) or `rig` (the arrival's is). |
| `would_set_aside` | Each unit a take would keep now, setting the arrival's copy aside. |
| `undo` | What the last take's undo goes back to, `{ "back_to": 14 }` (`null` for the files from before the first take), or `null` when there is nothing to undo. |
| `waits_for_song` | Whether a take waits for the player to be idle. |
| `fetch_waits` | The hub's version a paired rig fetches nothing more of until the player is idle, or `null`. |
| `playing` | The song playing, paused or fading out, or `null`. |
| `taken` | When and where the version the rig plays was taken (`at`, `where`, `device`), or `null`. |
| `refused` | Why what has arrived can't be taken, or `null`. |
| `names` | How each unit named above is said: a song by its folder's name. |

The rig's web page, its terminal UI and the gRPC `GetDelivery` say the same, in the same words.

## The hub

A rig paired with the mtrack hub (`mtrack hub pair`) is one more source. While its player runs,
on start, within seconds of being paired, every five minutes, and whenever a take, an undo, a swap
or Not now moves it, the rig
(after a round that fails, such as one whose fetch was cut short or that could not reach the hub,
the next comes after 30 seconds, then a minute, two, four, and five minutes from then on):

1. tells the hub where it stands: the version it plays, what has arrived from the hub and how
   much of it, the songs it plays as changed here, its last take and from where, whether a take
   waits for a song and which song plays, and Not now;
2. asks the hub which version it is to be on (its **target**, which whoever decides for the rig
   moves in the hub) and which is newest;
3. fetches into the arrivals folder the target, when the rig does not play it, and otherwise the
   newest, from whatever of it is there already, a file cut part-way from where it stopped; a
   fetch cut short carries on by itself. It fetches only while no song plays, is paused, fades out
   or waits to start by itself: a fetch under way when a song starts stops there, and carries on
   from there once the player has been idle for five seconds, so that nothing is written to the
   disk a song plays from. The rig says "v15 waits at 130 of 240 MB until Hold On ends: nothing is
   fetched while a song plays." A rig that never stops playing fetches nothing;
4. takes the target once it has it whole, as any take is made: waiting for the song playing to
   end, keeping a song changed on the rig, and with one Undo. Its `where` is `hub`.

The newest is never taken for being newest: only a Take, at the rig or in the hub, takes it. A
Take, an Undo or Not now at the rig is the rig's own move, and the hub's target follows it; until
the hub names another target, the rig does not carry out the one it said Not now to, nor, after a
version from another source was taken at the rig (which the hub can't name), or after the
target was undone back to one, the target the hub named then. Nothing is
fetched or taken in a round whose report the hub did not take. The hub does not replace an
arrival that came from somewhere else: it waits until that one is taken or cleared.

`mtrack hub pull` fetches the target when it is run, a song playing or not, and takes it as
`mtrack take` does; `mtrack hub undo` is
`mtrack undo`. Run with no player on the project, each tells the hub where the rig stands
afterwards, as `mtrack take`, `mtrack undo`, `mtrack use-set-aside` and `mtrack use-rigs` do.

## Copying a version in with rsync

Set `PROJECT` to the project's directory on the rig, `SHOW` to the folder holding the new
version (a project laid out as the rig's is), and `VERSION` to its number. Run the commands as the
user that owns the project (on a packaged player, `sudo -u mtrack`).

On the rig, from a USB stick or any folder it can read:

<!-- tested: delivering-on-the-rig -->
```sh
mtrack arrivals open "$PROJECT"
rsync -a --delete "$SHOW/" "$PROJECT/.mtrack/arrivals/next/"
printf '{"format": 1, "version": %s}\n' "$VERSION" > "$PROJECT/.mtrack/arrivals/next/.arrival.json.new"
sync
mv "$PROJECT/.mtrack/arrivals/next/.arrival.json.new" "$PROJECT/.mtrack/arrivals/next/.arrival.json"
mtrack take "$PROJECT"
```

From another machine, with `RIG` the rig's ssh address (`pi@club-rig.local`). On a packaged
player the project belongs to the `mtrack` user, not the one you ssh in as: give rsync
`--rsync-path="sudo -u mtrack rsync"`, put `sudo -u mtrack` before the `mtrack` and `mv` commands
sent over ssh, and write the marker with `sudo -u mtrack tee '…/.arrival.json.new' > /dev/null`
in place of `cat >`, whose redirect the ssh user's own shell would make.

<!-- tested: delivering-from-another-machine -->
```sh
ssh "$RIG" mtrack arrivals open "$PROJECT"
rsync -a --delete "$SHOW/" "$RIG:$PROJECT/.mtrack/arrivals/next/"
printf '{"format": 1, "version": %s}\n' "$VERSION" | ssh "$RIG" "cat > '$PROJECT/.mtrack/arrivals/next/.arrival.json.new' && sync && mv '$PROJECT/.mtrack/arrivals/next/.arrival.json.new' '$PROJECT/.mtrack/arrivals/next/.arrival.json'"
ssh "$RIG" mtrack take "$PROJECT"
```

`--delete` takes out of the folder what the new version does not have, `.arrival.json` from a
version before included; the project itself is not touched by it. The marker is written beside
its name and renamed, so the rig never reads half of it, and `sync` puts the version and the
marker on the disk before the rename: without it, the power going within seconds of a delivery can
leave an empty marker, an arrival the rig refuses until the marker is written again. Leave out the
last command to take the version later, from the web page or the phone; until then the rig says
it has arrived, and plays what it played.

rsync passes over a file whose length and last write match the one already in the folder.
A file changed without either changing (rare: a fix of the same length, saved within the same
second) is then not sent; `--checksum` compares contents instead, at the cost of reading every
file at both ends.
