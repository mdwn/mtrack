# Terminal UI (TUI)

`mtrack start` can optionally launch a terminal-based user interface built with
[ratatui](https://ratatui.rs/) using the `--tui` flag. The TUI provides a complete view of the
player state without requiring any external clients:

- **Playlist panel**: Shows the current playlist with the selected song highlighted.
- **Now Playing panel**: Displays the current song name, a progress bar with elapsed/total
  (a song with no audio is as long as its lighting show)
  time, and the track listing.
- **Fixtures panel**: Shows real-time fixture colors from the lighting engine (when DMX is
  configured).
- **Active Effects panel**: Lists currently running lighting effects.
- **Log panel**: Displays tracing output (INFO/WARN/ERROR) inline, color-coded by severity,
  each line with the details its event logged (`err=...`, `show=...`) after the message.
- **Delivery line**: Above the key hints, while there is something to say: what has arrived
  in the project's arrivals folder, or a take waiting for the song to end, else the version the
  rig plays ([Delivering a Show to a Rig](../deployment/delivering.md)). Take it from the web
  page, the phone or `mtrack take`.
- **Key hints bar**: Shows available keyboard shortcuts.

## Keyboard controls

| Key | Action |
|-----|--------|
| `Space` / `Enter` | Play / Stop |
| `←` / `→` or `p` / `n` | Previous / Next song |
| `a` | Switch to all songs |
| `l` | Switch to playlist |
| `q` / `Esc` | Quit |

## Enabling the TUI

Enable the TUI with the `--tui` flag:

```
$ mtrack start /path/to/project --tui
$ mtrack start /path/to/mtrack.yaml --tui
```

The path is a project directory (mtrack looks for `mtrack.yaml` inside it) or the config file
itself, and defaults to the current directory.

Without `--tui`, `mtrack` runs in headless mode with log output to stderr. The TUI runs
alongside all configured controllers (gRPC, OSC, MIDI) and the web UI, so you can use
the keyboard, browser, and remote control simultaneously.
