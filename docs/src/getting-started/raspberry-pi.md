# Raspberry Pi Image

This page walks a Raspberry Pi from an empty card to a song playing, using the pre-built
image: Raspberry Pi OS Lite with mtrack installed and running on boot, reachable at
`http://mtrack.local:8080`. Nothing on this page needs a keyboard or a monitor on the Pi.

## What you need

- A **Raspberry Pi 4 or 5** with its power supply. Those are the boards mtrack is run and
  tested on. The image is 64-bit Raspberry Pi OS, so it boots on any 64-bit Pi, but a Pi 3 or
  Zero 2 W has not been measured with real shows and nothing here promises it keeps up.
- A microSD card, 8 GB or larger, and a way to write it from your computer.
- A network the Pi and your computer share: wifi, or an Ethernet cable to the same router.
- A USB audio interface. For lights, a USB DMX interface that `olad` supports.
- [Raspberry Pi Imager](https://www.raspberrypi.com/software/) 2.0 or later on your computer.

## 1. Flash the card

Imager sets the Pi's login and wifi only for an image it has a description of, so it is given
mtrack's instead of the image file. Each release carries one,
`mtrack-raspberrypi-arm64.rpi-imager-manifest`, and Imager downloads the image itself.

1. Open the manifest in Imager, either way:
   - download
     [`mtrack-raspberrypi-arm64.rpi-imager-manifest`](https://github.com/mdwn/mtrack/releases/latest/download/mtrack-raspberrypi-arm64.rpi-imager-manifest)
     and double-click it; or
   - in Imager, open **App Options**, then **Content Repository**, **Edit**, choose **Use custom
     URL**, paste
     `https://github.com/mdwn/mtrack/releases/latest/download/mtrack-raspberrypi-arm64.rpi-imager-manifest`,
     and click **Apply & Restart**.
2. Choose your Pi model, then **mtrack** as the operating system, then the card.
3. Imager now walks through customising the Pi. Don't skip it: the image ships **no default
   username or password**, and this is where the Pi gets them.
   - **Hostname**: `mtrack`. That name is what makes `mtrack.local` work; another name makes
     the address `http://<hostname>.local:8080`.
   - **Localisation**: your nearest capital city. This also sets the wifi country, without
     which the Pi's wifi stays off.
   - **Username and password**: your login over ssh, and nothing else on the Pi.
   - **Wi-Fi**: the network and its password, unless the Pi will be on Ethernet.
   - **SSH**: enable it, with the password or your public key.
4. Let Imager write and verify the card.

Choosing the downloaded `.img.xz` with **Use custom** also writes a working card, but Imager then
has no way to know how the image takes its settings and offers none. The first boot runs
Raspberry Pi OS's setup wizard on the Pi's own console and waits there, so the Pi is not
reachable until someone with a keyboard and a monitor finishes it.

To go back to Raspberry Pi's own list of operating systems afterwards, set **Content Repository**
back to **Raspberry Pi (default)**.

## 2. First boot

Put the card in, connect the audio interface and any DMX interface, connect Ethernet if you
are using it, and power the Pi. The first boot grows the filesystem to the card and applies
your settings; give it two or three minutes.

Then, from a computer on the same network, open **<http://mtrack.local:8080>**. You should see
mtrack's web UI, locked, with no profile and no songs.

If the name does not resolve: `mtrack.local` is found by multicast, which reaches the devices
on the same network segment as the Pi and no further. A Pi on wifi is found by other wifi
devices, and by wired ones only if your router passes multicast between the two. Find the
Pi's IP address instead — your router's list of connected devices usually shows it under the
name `mtrack` — and use `http://<ip>:8080`. The address always works, with or without the name.

If nothing answers on either, the Pi is probably not on the network: check the wifi password
and the capital city in Imager, or try an Ethernet cable.

Bluetooth is a separate matter from wifi. Raspberry Pi OS keeps every radio blocked until a wifi
country is set, but the image unblocks Bluetooth the first time it boots, so the
[Bluetooth controller](../interfaces/bluetooth.md) works on a Pi that is on Ethernet, or on no
network at all. Wifi is left as Raspberry Pi OS leaves it.

## 3. Set up the player

The Pi is now an ordinary mtrack install, and [Quick Start](quick-start.md) takes it from here:
unlock the web UI, add a hardware profile, pick the audio interface, import a song, map its
tracks to outputs, play. Two things are different on a Pi:

- **Songs are uploaded, not copied.** Your audio files are on your computer and the project is
  on the card. Click **New Song** and name it; on the song's **Tracks** tab, drop the audio
  files on **Drop audio files here or click to upload**, then **+ Add Track** for each part:
  a name (`click`, `backing-l`), the file from the list, and for a stereo file the **Channel**
  (one track for channel 1, another for channel 2). Save. There is no need to log in to the Pi
  to add songs. ([Importing Songs](importing-songs.md) has the details, including the role of a
  track named `click`.)
- **The project is `/var/lib/mtrack` on the card**: `mtrack.yaml`, the songs you upload, your
  profiles, playlists, and the `lighting/` directory with imported GDTFs, venues and fixture
  records. The web UI writes there, so everything you set up in the browser is on the card. To
  keep it on a USB drive instead, edit `/etc/default/mtrack` and regenerate the unit; that file
  explains how inline.

## 4. Lights

The image carries `olad`, the Open Lighting daemon, started on boot. It starts with **no
universe patched to any output**, and frames sent to an unpatched universe go nowhere. Open
`http://mtrack.local:9090`, patch your DMX interface's port to the universe number your profile
names, and the Lighting Overview's output check turns green. mtrack warns when a universe it
drives has no port patched. From there,
[First Light](../lighting/first-light.md) goes from a fixture's GDTF to a lit show.

## Logging in

You only need ssh for things the web UI does not do: moving the project to a USB drive,
reading logs, or installing an update.

```
ssh <username>@mtrack.local
sudo journalctl -u mtrack -f       # the player's log
sudo systemctl status mtrack       # is it running
```

mtrack runs as its own `mtrack` user inside a systemd sandbox that may write only to the
project directory; see [Service Hardening](../deployment/security.md). Files you copy into
`/var/lib/mtrack` by hand need to be readable by that user (`sudo chown -R mtrack:mtrack`).

## Updating

A newer mtrack is installed as a package, without reflashing. Download
`mtrack_<version>_arm64.deb` from the release and, on the Pi:

```
sudo apt install ./mtrack_<version>_arm64.deb
```

The service restarts on the new version and the project directory is untouched. See
[Upgrading](installation.md#upgrading) for what the package does and does not do.
