# Publishing a Show for Rigs to Pull

A show can be published as plain files: a folder that any web server, file host, copy tool or USB
stick can hold. A rig pulls it with `mtrack pull --from`, and it arrives in the rig's arrivals
folder to be taken there, as anything else that arrives does ([Delivering a Show to a
Rig](delivering.md)). Nothing that plays changes until someone takes it.

The format is open and small on purpose. Serving it needs nothing of mtrack's, and this page
describes it in full, so a publisher or a reader can be written in any language. One is below, in
30 lines of Python.

## Publishing

```text
mtrack publish <project> <dir> [--json] [--version <n>] [--prune-keep <n>]
```

`mtrack publish` checks that the project loads with the player's own loader and writes it into
`<dir>` as the next version: one more than the version `<dir>` has, or 1. `--version` gives the
number instead. It writes, in this order, each of the project's files that `<dir>` does not have
yet, the version's manifest, and `project.json`, so whatever reads `<dir>` while it writes never
sees a version whose files are not all there. It removes nothing.

`--prune-keep <n>` then removes from `<dir>` every file that none of the newest `n` versions has,
and the manifests of the versions older than those. A rig still pulling a removed version stops
with "try again", and its next pull takes the newest.

It exits 0 when it published (or pruned), 3 when `<dir>` has the project already as its current
version and there is nothing to prune, and 4 when it would publish a version that rigs refuse: a number lower than `<dir>`'s current one, or
the same number with other files. Republish a changed show as a new version. It refuses (4) a
`<dir>` inside the project, too, which would be published with it.

### Serving it

Any web server that serves the folder's files over HTTPS will do: a static file host, object
storage with public or signed reads, a web server on the band's own machine. It is asked for three
kinds of file and nothing else (below), and never for a listing.

A folder works too, on a disk the rig can read (a USB stick, a network share): `mtrack pull --from
/media/usb/lanterns`.

To copy a published folder somewhere, copy **`project.json` last**. Otherwise a rig can read a
`project.json` whose files are not all there yet. It then stops with "try again" and carries on at
its next pull, so nothing breaks, but the version arrives later than it could. With rsync, with
`PUBLISHED` the folder `mtrack publish` wrote and `DEST` where it is served from (a folder, or
`host:path`):

<!-- tested: publish-copy-two-step -->
```sh
rsync -a --exclude project.json "$PUBLISHED/" "$DEST/"
rsync -a --checksum "$PUBLISHED/project.json" "$DEST/"
```

The first step sends the files and manifests, the second the version they make. rsync passes over
a file whose length and last write (to the second) match the one it would replace, and two
versions' `project.json` are often the same length, so the second step compares contents
(`--checksum`): the file is small, so that costs nothing. The first step needs no such care: a
blob's name is its hash. To remove at
`DEST` what `--prune-keep` removed, add `--delete` to the first step: it leaves `project.json`,
which it excludes, alone.

## Pulling

```text
mtrack pull --from <https-url|dir> [--json] [--allow-older] [<project>]
```

`mtrack pull` reads the source's `project.json`, then the manifest it names, then fetches each
file the rig does not have into the arrivals folder, checking each one's length and SHA-256 as it
comes. A file the project has already is not fetched: at the same path it is linked in, and at
another it is copied. When every file
is there the version has arrived, and the rig says so: "v15 has arrived. From files.example.org ·
sent Tue 17:20 by Alex". Take it from the web page, the phone app, or `mtrack take`.

A pull cut short (the connection drops, the source answers 503) keeps each file it finished, says
"v15 stopped arriving at 130 of 240 MB: the connection dropped at 17:52", and exits 75. Run the
same pull to carry on: it fetches only the rest, and a file it was part-way through from where it
stopped, from a source that answers a `Range` request (most do); from one that does not, that file
is fetched again whole.

The version the rig plays, with the same files, exits 3: "This rig already plays v15." Otherwise a
rig takes versions from one source forward. Pulled from the same address or folder the version it
plays came from:

- a lower version exits 4, unless `--allow-older` is given;
- the same version with other files exits 4: the publisher changed a version rather than
  publishing a new one.

A version from another source is not compared: version numbers are each source's own. The same
command run while a take waits for a song to end exits 75 and pulls nothing, so the version the
take was asked for is the one taken.

| Exit | When |
|---|---|
| 0 | The version has arrived (or had already). |
| 3 | The rig plays it already. |
| 4 | Refused: no `project.json` at the source ("There is no published show at …"), a format other than 1, a manifest that breaks a rule, a file with other bytes than its hash, an older version, or a refusal by the server (401, 403). Nothing that plays changed. |
| 75 | Try again: the source can't be reached, answers 5xx or 429, has not got the manifest or a file yet, or stopped part-way; or another pull or command held the project for 30 seconds. Nothing that plays changed. |
| 1 | Anything else. |

`--json` prints one JSON object: `result` (`arrived`), `version`, `source`, `fetched_files`,
`fetched_bytes`, `from_project` (the files linked in from the project) and `status`, the rig's
[`status --json`](delivering.md#status---json); or the `error` object every delivery command
prints.

### Access

A pull sends what the address allows and nothing of its own: there is no token scheme to set up.

- **HTTPS**, or a folder. Plain `http://` is refused except to this machine (`localhost`,
  `127.0.0.1`, `[::1]`), where nothing crosses a network.
- **Credentials in the address**, `https://band:secret@files.example.org/lanterns/`, are sent as
  HTTP basic authentication.
- **`~/.netrc`**: without credentials in the address, the login and password of the host's
  `machine` entry, else of its `default` entry, are sent the same way.
- **Headers**: every line `Name: value` of the environment variable `MTRACK_PULL_HEADERS` is sent
  as a header, and so are those of the source's entry in the project's `.mtrack/sources.json`,
  matched by address (an entry for `https://files.example.org/` matches every show under it):

  ```json
  { "https://files.example.org/lanterns/": { "headers": { "Authorization": "Bearer 6c2f…" } } }
  ```

Credentials and headers go only to the address's own origin (its scheme, host and port). A redirect
is followed, up to 10, but only to HTTPS (or this machine), and a redirect to another origin is
sent no credentials: a signed address of object storage needs none.

## The layout, format 1

```text
<root>/project.json
<root>/manifests/<n>.json
<root>/blobs/<sha256>
```

### `project.json`

The current version. Written last, by writing it under another name and renaming it.

```json
{
  "format": 1,
  "name": "The Lanterns",
  "version": 15,
  "manifest": "manifests/15.json",
  "published": "2026-12-08T17:20:00Z",
  "by": "Alex"
}
```

| Key | |
|---|---|
| `format` | Required. 1. A reader refuses any other, before it reads another key. |
| `version` | Required. A whole number from 1. Each version published is greater than the last. |
| `manifest` | Required. The version's manifest, as a path from the root by the rules for a file's path below. |
| `name` | Optional, for display. Not checked against the rig's project. |
| `published` | Optional: when (RFC 3339). Shown as "sent Tue 17:20". |
| `by` | Optional: who published it. Shown as "by Alex". `mtrack publish` gives the Unix user. |

A reader ignores keys it does not know, so a later format-1 writer may add some.

### `manifests/<n>.json`

```json
{
  "format": 1,
  "version": 15,
  "files": {
    "mtrack.yaml": { "sha256": "9f2c…e1", "size": 412 },
    "songs/Hold On/click.flac": { "sha256": "41aa…07", "size": 30211874 }
  }
}
```

`format` is 1 and `version` the same as `project.json`'s. `files` is every file of the version, by
its path from the project's directory, each with its `sha256` and `size` (its length in bytes).
`sha256` is always 64 lower-case hex digits; the `…` above only shortens them. Keys a reader does
not know are ignored, here and in each file's entry.

A file's path:

- is relative, its names joined by `/`;
- has no empty name, no `.` or `..`, no backslash, colon or control character;
- has no name starting with a dot (`.mtrack/` and the like are the rig's own);
- differs from every other path of the version by more than case;
- is not also a directory of another path.

A manifest that breaks any rule is refused whole. Only files are carried: no symbolic links, no
empty directories, and no mode bits.

### `blobs/<sha256>`

Each file's bytes, named by the lower-case hex SHA-256 of them, all in the one directory (no
fan-out). A blob is never rewritten: write it under another name and rename it. One blob serves
every path, in every version, that has its bytes.

### Writing it

Write in this order, so a reader never sees a version that is not whole:

1. each blob the root lacks;
2. `manifests/<n>.json`;
3. `project.json`.

Nothing need ever be removed. To make room, remove the blobs that no manifest you keep names
(`mtrack publish --prune-keep`).

### Reading it

A reader makes three kinds of request, each a `GET` from the root: `project.json`, the path its
`manifest` names, and `blobs/<sha256>`. That is all a host has to answer.

1. Read `project.json`. None there (a 404) means no show is published at that address.
2. Read the manifest it names. None there yet means the publisher is part-way: try again later.
3. Fetch each file's blob, and check its length and SHA-256 before using it. A blob not there yet
   means the same as a missing manifest. A blob of the right length with another hash is not the
   file: refuse it.

### Integrity and authenticity

The hashes make sure every file is the one the manifest names. Nothing in format 1 says who wrote
the manifest: there are no signatures. That a show is the band's comes from where it is pulled
from: an HTTPS address of theirs, or a disk they carried. Anyone who can write to the root can
publish a show to every rig that pulls from it.

## A publisher in 30 lines

This uses nothing of mtrack's, only Python's own library. Run it as `python3 publish.py <project>
<root> <version>`. mtrack's tests run it, then pull and take what it wrote, so it stays a working
description of the format.

<!-- tested: publish-with-python -->
```python
import hashlib, json, os, sys

project, root, version = sys.argv[1], sys.argv[2], int(sys.argv[3])

def write_whole(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path + ".partial", "wb") as out:
        out.write(data)
    os.replace(path + ".partial", path)

files = {}
for top, dirs, names in os.walk(project):
    dirs[:] = [d for d in dirs if not d.startswith(".")]
    for name in names:
        if name.startswith("."):
            continue
        with open(os.path.join(top, name), "rb") as f:
            data = f.read()
        sha256 = hashlib.sha256(data).hexdigest()
        path = os.path.relpath(os.path.join(top, name), project).replace(os.sep, "/")
        files[path] = {"sha256": sha256, "size": len(data)}
        if not os.path.exists(os.path.join(root, "blobs", sha256)):
            write_whole(os.path.join(root, "blobs", sha256), data)

manifest = "manifests/%d.json" % version
listed = {"format": 1, "version": version, "files": files}
write_whole(os.path.join(root, manifest), json.dumps(listed).encode())
current = {"format": 1, "version": version, "manifest": manifest}
write_whole(os.path.join(root, "project.json"), json.dumps(current).encode())
```
