#!/bin/bash
# Copyright (C) 2026 Michael Wilson <mike@mdwn.dev>
#
# This program is free software: you can redistribute it and/or modify it under
# the terms of the GNU General Public License as published by the Free Software
# Foundation, version 3.
#
# This program is distributed in the hope that it will be useful, but WITHOUT
# ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
# FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.
#
# You should have received a copy of the GNU General Public License along with
# this program. If not, see <https://www.gnu.org/licenses/>.
#
# Writes a Raspberry Pi Imager manifest (an OS list) for one mtrack image to
# stdout.
#
# Imager 2 offers its OS customisation (user, password, wifi, ssh, hostname)
# only for an image whose manifest entry says how the image takes it: a file
# picked with "Use custom" has no entry, so Imager greys the dialog out. The
# manifest is that entry. Opened in Imager (double-clicked, or set as the
# content repository), it lists this image with customisation on.
#
#   packaging/pi-gen/imager-manifest.sh IMAGE.img.xz URL VERSION
#
# URL is where Imager downloads the image from: the release asset, or a
# file:// URI to a copy on this machine. Imager checks what it writes against
# extract_sha256, so the manifest belongs to exactly this image file.
set -euo pipefail

if [ "$#" -ne 3 ]; then
    echo "usage: $0 IMAGE.img.xz URL VERSION" >&2
    exit 2
fi
image="$1"
url="$2"
version="$3"
# From main rather than the release's tag: releases are cut from release
# branches, which need not carry design/.
icon="https://raw.githubusercontent.com/mdwn/mtrack/main/design/brand/mtrack-icon-rounded.svg"

download_size="$(stat -c %s "$image")"
download_sha256="$(sha256sum "$image" | cut -d' ' -f1)"
# The written card is the decompressed image, and that is what Imager sizes the
# card against and verifies after writing.
read -r extract_sha256 extract_size < <(
    xz -dc "$image" | python3 -c '
import hashlib, sys
h = hashlib.sha256()
n = 0
while chunk := sys.stdin.buffer.read(1 << 20):
    h.update(chunk)
    n += len(chunk)
print(h.hexdigest(), n)
'
)

# init_format is what turns customisation on, and it has to name what the image
# really runs on first boot: pi-gen's ENABLE_CLOUD_INIT stage installs
# cloud-init with Raspberry Pi OS's own module, which Imager calls
# cloudinit-rpi. tests/pi-image/test.sh checks the image has both.
#
# user_required makes Imager insist on a username and password, because the
# image has no account to sign in with until one is made there. Imager 2.1 reads
# it; 2.0 ignores it and lets the step be skipped.
#
# The device tags are Imager's own, and Imager lists the boards from the
# manifest's imager.devices rather than its built-in list, so the boards the
# image boots on are named here too: the 64-bit ones.
jq -n \
    --arg name "mtrack ${version}" \
    --arg url "$url" \
    --arg icon "$icon" \
    --arg release_date "${RELEASE_DATE:-$(date -u +%F)}" \
    --argjson extract_size "$extract_size" \
    --arg extract_sha256 "$extract_sha256" \
    --argjson download_size "$download_size" \
    --arg download_sha256 "$download_sha256" \
    '{
      imager: {
        devices: [
          {name: "Raspberry Pi 5", description: "Raspberry Pi 5, 500 and Compute Module 5", tags: ["pi5-64bit"]},
          {name: "Raspberry Pi 4", description: "Raspberry Pi 4, 400 and Compute Module 4", tags: ["pi4-64bit"]},
          {name: "Raspberry Pi 3", description: "Raspberry Pi 3 and Compute Module 3", tags: ["pi3-64bit"]},
          {name: "Raspberry Pi Zero 2 W", description: "Raspberry Pi Zero 2 W", tags: ["pi3-64bit"]}
        ]
      },
      os_list: [{
        name: $name,
        description: "Raspberry Pi OS Lite (64-bit) with mtrack installed and running on boot, at http://mtrack.local:8080",
        icon: $icon,
        url: $url,
        website: "https://github.com/mdwn/mtrack",
        release_date: $release_date,
        extract_size: $extract_size,
        extract_sha256: $extract_sha256,
        image_download_size: $download_size,
        image_download_sha256: $download_sha256,
        devices: ["pi5-64bit", "pi4-64bit", "pi3-64bit"],
        init_format: "cloudinit-rpi",
        architecture: "armv8",
        capabilities: ["user_required"]
      }]
    }'
