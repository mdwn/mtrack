# Raspberry Pi image

A flashable Raspberry Pi OS Lite image with mtrack installed and running on
boot, built as a [pi-gen](https://github.com/RPi-Distro/pi-gen) stage.

## What the image is

Raspberry Pi OS Lite (arm64), plus:

| Piece | Why |
| --- | --- |
| the mtrack `.deb` | The service account, the systemd unit and the project directory at `/var/lib/mtrack` — see `packaging/README.md`. |
| `avahi-daemon` | `http://mtrack.local:8080` on a machine with no monitor. |
| `ola` | The Open Lighting daemon mtrack talks to for DMX output. |
| hostname `mtrack` | What avahi answers to. |
| `mtrack-unblock-bluetooth.service` | Raspberry Pi OS blocks every radio until told otherwise; this unblocks Bluetooth, and only Bluetooth, once, the first time an adapter appears, for the Bluetooth controller. |

The image ships **no default username or password**. pi-gen leaves the account
locked and runs the setup wizard on first boot, so an image that leaks onto the
internet is not a device anyone can log into.

The headless path is Raspberry Pi Imager's customisation, which writes the
username, password, wifi credentials, wifi country and ssh keys onto the boot
partition as cloud-init files before the card is ever booted, and pi-gen's
cloud-init stage (`ENABLE_CLOUD_INIT`) applies them on first boot. **Flash it
with Imager and fill that in**, or the first boot will want a keyboard and a
monitor.

Imager 2 offers that customisation only for an image listed in a manifest whose
entry names the image's `init_format`; an image file picked with **Use custom**
gets none. So every release also carries
`mtrack-raspberrypi-arm64.rpi-imager-manifest`, written by
`imager-manifest.sh`: the image's URL, sizes and checksums, the 64-bit boards it
boots on, `init_format: cloudinit-rpi`, and `user_required` (Imager 2.1 then
insists on an account). It has the same name in every release, so
`https://github.com/mdwn/mtrack/releases/latest/download/mtrack-raspberrypi-arm64.rpi-imager-manifest`
is always the newest, from the moment the release's image job finishes.
Opened in Imager (double-clicked, or set as the content repository), it lists
mtrack with customisation on.

## Why the stage enables things the package does not

The package's `postinst` only enables the service when it is installed under a
booted systemd — it checks for `/run/systemd/system`, which is how it tells a
real machine from a chroot, a container or an image build. An image build is
exactly the case it skips, so a stage that only installed the package would
produce an image where mtrack is present and nothing is running. The stage
enables `mtrack.service` itself, and this is the reason.

`olad` is the opposite case and is deliberately left alone. The `ola` package
ships a SysV init script and no systemd unit, so `systemctl enable olad.service`
has nothing to act on at build time and would fail the build. Its `postinst`
has already run `update-rc.d`, and systemd's sysv generator synthesises the unit
at boot.

## Why Bluetooth needs a unit of its own

`raspberrypi-sys-mods` ships `/etc/modprobe.d/rfkill_default.conf` (`options rfkill
default_state=0`), which blocks every radio at boot so that wifi does not radiate before a
regulatory country is set. That is why the config here sets no `WPA_COUNTRY` and wifi stays
blocked until Imager's customisation sets one. Bluetooth is blocked by the same line, though it
has no country to wait for. pi-gen knows: its `stage2/02-net-tweaks/01-run.sh` seeds
`/var/lib/systemd/rfkill/platform-<address>:bluetooth` with `0` for five on-board adapter
addresses (`107d50c000.serial`, `3f215040.serial`, `20215040.serial`, `fe215040.serial` and
`soc`). An adapter at any other address (the Pi 4's and Pi 3's default is the PL011 UART, not
the mini UART) or a USB one comes up blocked, and systemd-rfkill then saves `1` for it, so it
stays blocked on every later boot. `bluetoothctl show` says `PowerState: off-blocked`, and the
Bluetooth controller fails with a message about the blocked radio.

The stage installs `mtrack-unblock-bluetooth.service`, enabled, which runs `rfkill unblock
bluetooth` once: the first time a Bluetooth adapter appears, which is what starts
`bluetooth.target`. systemd-rfkill saves the unblocked state and restores it on later boots. It
runs once (it leaves a stamp in `/var/lib/misc`) so that an owner who blocks Bluetooth afterwards
is not overruled at the next boot. It touches Bluetooth only: wifi stays blocked until a country
is set, exactly as on stock Raspberry Pi OS. An adapter added after that first run, a USB one
say, comes up blocked and needs `sudo rfkill unblock bluetooth` once. The unit is skipped where
there is no `/dev/rfkill`, as in a container.

## Building

CI builds this on every published release (`.github/workflows/pi-image.yaml`),
on a native arm64 runner so pi-gen's chroot needs no emulation.

It also builds on pull requests that touch `packaging/`, `src/cli.rs`,
`tests/pi-image/` or the workflow itself, and attaches the image as a run
artifact. `packaging/` and `src/cli.rs` are the ones that can break an image
without touching the stage: the stage leans on the package's `postinst`
behaviour, and `src/cli.rs` holds the unit template. The checks and the workflow
are there so that a change to either proves itself on a real image.

A pull request has no release to draw a package from, and taking the last
release's would test the previous version rather than the change in hand, so a
pull request builds the package it is about to install. Only a pull request
does: a run that uploads to a release refuses to proceed unless the package came
from that release, so an image on the downloads page always carries a binary you
can trace back to a published artifact. To build by
hand you want an arm64 machine for the same reason; on x86 you additionally need
`qemu-user-static` and binfmt registration, which pi-gen's README covers.

```
$ sudo apt install coreutils quilt parted qemu-user-binfmt debootstrap zerofree \
    zip dosfstools e2fsprogs libarchive-tools libcap2-bin grep rsync xz-utils \
    file git curl bc gpg pigz xxd arch-test bmap-tools kmod
$ git clone -b arm64 https://github.com/RPi-Distro/pi-gen
$ cd pi-gen
$ cp /path/to/mtrack/packaging/pi-gen/config ./config
$ touch ./stage3/SKIP ./stage4/SKIP ./stage5/SKIP
$ touch ./stage2/SKIP_IMAGES ./stage4/SKIP_IMAGES ./stage5/SKIP_IMAGES
$ export MTRACK_STAGE_DIR=/path/to/mtrack/packaging/pi-gen/stage-mtrack
$ export MTRACK_DEB=/path/to/mtrack_0.16.0-1_arm64.deb
$ sudo --preserve-env=MTRACK_DEB,MTRACK_STAGE_DIR ./build.sh
```

The image lands in `deploy/`. Expect tens of minutes and roughly 10 GB of
working space — pi-gen keeps a full rootfs per stage.

`MTRACK_DEB` is passed in rather than built here, so the image carries the exact
binary the release published. `STAGE_LIST` in the config points at
`MTRACK_STAGE_DIR` by absolute path; pi-gen supports stages outside its own
tree, so the stage lives in this repo and is never copied into a pi-gen
checkout.

### Why the `arm64` branch

Not a preference -- it is the only way to ask for a 64-bit image. pi-gen's
`master` runs `export ARCH=armhf` unconditionally, *after* it sources `config`,
so setting `ARCH` there is overwritten. The architecture is selected by branch,
and `arm64` is otherwise the same tree with the same `trixie` default.

Building `master` here would produce a 32-bit image that then refuses the arm64
package, which is why the stage checks the package's architecture up front
rather than letting it surface as a dpkg error inside the chroot.

### Targeting an older Raspberry Pi OS

`RELEASE` defaults to `trixie`. pi-gen's package sets differ per release, so
building an older one means checking out the matching branch too -- and it has
to stay an arm64 one:

```
$ git checkout bookworm-arm64      # in the pi-gen clone
$ RELEASE=bookworm sudo --preserve-env=... ./build.sh
```

The package installs on either. Its dependencies name
`libasound2t64 | libasound2` precisely so that the same `.deb` resolves on both
sides of the time_t rename — verified on both.

## Checking a built image

`tests/pi-image/test.sh` mounts an image's root filesystem and checks what the
stage should have left there — the binary and its architecture, the generated
unit and its sandbox, **the enable symlink**, the service account and its group,
the project directory's ownership, avahi, the hostname, olad's SysV link, and
cloud-init with Raspberry Pi OS's module (what the manifest's `cloudinit-rpi`
promises Imager). CI runs it on every image it builds; by hand:

```
$ make test-pi-image IMAGE=mtrack-0.16.0-raspberrypi-arm64.img.xz
```

`tests/pi-image/boot.sh` goes one step further and starts it: the image's root
filesystem boots under its own systemd in a container, and the check asks what
only a running system can answer — that `mtrack.service` came up inside its
sandbox and stayed up, that the web UI answers and can save a fixture type and
a venue into `/var/lib/mtrack`, that avahi is running, and that olad's SysV
script became a unit that runs. It works on a copy of the image, so the file
you hand it is unchanged. CI runs it on every image too. It needs an arm64 host
(a Pi will do; nothing is emulated), `systemd-container` and root, and takes
about four minutes, two of which are the image waiting for a network that a
container does not have:

```
$ make test-pi-image-boot IMAGE=mtrack-0.16.0-raspberrypi-arm64.img.xz
```

The container runs on the host's kernel. The image's own kernel, firmware, boot
partition and device tree, whether Imager's cloud-init files are applied, wifi,
Bluetooth, audio and DMX are not exercised by either check: those need a card in a Pi. For
Bluetooth the checks prove the unblock unit is installed, enabled, does not touch wifi, and
loads without failing (nothing starts it in a container, which has no adapter); they cannot
prove that a radio comes up unblocked.

`tests/pi-image/manifest.sh` checks a manifest against Imager's own JSON schema,
and that it turns customisation on, so a manifest Imager would refuse fails the
image's build rather than a user's flash. CI runs it on every manifest it
writes; it needs `jsonschema` for python3.

## An image of something unreleased

A release's image is built from that release's package, so before a release
there is no image of what is about to ship. The workflow can be run by hand to
build one from source instead:

```
$ gh workflow run pi-image.yaml -f from_source=true -f ref=main
```

It builds the package at that ref, builds and checks the image as above, and
attaches it to the run (`mtrack-src-<commit>-raspberrypi-arm64.img.xz`). It is
never uploaded to a release: a published image always carries a released binary.

To flash it with Imager's customisation, write a manifest that points at your
downloaded copy:

```
$ packaging/pi-gen/imager-manifest.sh mtrack-src-<commit>-raspberrypi-arm64.img.xz \
    "file://$PWD/mtrack-src-<commit>-raspberrypi-arm64.img.xz" src-<commit> \
    > mtrack.rpi-imager-manifest
```

and double-click `mtrack.rpi-imager-manifest`.

The enable symlink is the reason this exists. The package's `postinst` declines
to enable the service in a chroot, so the stage does it; if that step is ever
lost, the image still builds, still contains mtrack, and boots to nothing
listening. Nothing else in the pipeline would notice.

It proves nothing about booting. Whether the card comes up, whether audio
reaches an interface, whether a DMX dongle works — those need a Pi, and no
amount of inspection substitutes.

## What this does not do yet

- **32-bit (`armhf`)** is not covered; mtrack publishes arm64 and amd64 only.
- **The library lives on the SD card** at `/var/lib/mtrack`. Moving it to a USB
  drive means editing `/etc/default/mtrack` and regenerating the unit, which
  that file explains inline. Auto-mounting a USB library is not wired up.
- **No wifi hotspot fallback.** A venue with no network the Pi already knows
  means connecting by ethernet or reflashing with new Imager settings.
- **No apt archive.** Updates mean flashing a new image or installing a newer
  `.deb` by hand until the archive in `packaging/README.md` is live; once it is,
  this stage should also drop in the sources file and keyring so `apt upgrade`
  works on a running Pi.
