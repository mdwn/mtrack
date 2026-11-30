#!/usr/bin/env bash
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
# install-protoc.sh -- install a pinned protoc from the upstream release.
#
# ubuntu-22.04 ships protoc 3.12, which refuses the proto3 optional fields in
# src/proto/player/v1/player.proto ("--experimental_allow_proto3_optional was
# not set") -- the failure that broke the v0.16.0 Linux binaries. The runner is
# 22.04 deliberately, since it sets the glibc floor the released binaries are
# built against, so protoc has to come from somewhere newer than its archive.
#
# arduino/setup-protoc used to bridge that gap. It is unmaintained and
# permanently on the deprecated node20 runtime, so this does the same job with
# no third-party action in the path. See the repository issue about it.
#
# Usage:
#   scripts/install-protoc.sh [version]
#
# The version may also come from $PROTOC_VERSION; the argument wins. Installs
# under $PROTOC_PREFIX, default /usr/local.

set -euo pipefail

# Pinned rather than floating. The action this replaces asked for "29.x", so
# the protoc that compiled a release was whichever 29 was newest that day.
PROTOC_VERSION="${1:-${PROTOC_VERSION:-29.6}}"
PROTOC_PREFIX="${PROTOC_PREFIX:-/usr/local}"

# The release assets do not name architectures the way uname does: aarch64 is
# published as "aarch_64".
# The release assets' SHA-256 digests for 29.6. A new version means new
# digests here, and this fails until they are added.
case "$(uname -s)-$(uname -m)" in
    Linux-x86_64)
        asset_platform="linux-x86_64"
        asset_sha256="48785a926e73ffa3f68e2f22b14e7b849620c7a1d36809ac9249a5495e280323" ;;
    Linux-aarch64)
        asset_platform="linux-aarch_64"
        asset_sha256="2594ff4fcae8cb57310d394d0961b236190ad9c5efbfdf1f597ea471d424fe79" ;;
    Darwin-arm64)
        asset_platform="osx-aarch_64"
        asset_sha256="b9576b5fa1a1ef3fe13a8c91d9d8204b46545759bea5ae155cd6ba2ea4cdaeed" ;;
    Darwin-x86_64)
        asset_platform="osx-x86_64"
        asset_sha256="312f04713946921cc0187ef34df80241ddca1bab6f564c636885fd2cc90d3f88" ;;
    *)
        echo "install-protoc: no protoc release for $(uname -s) $(uname -m)" >&2
        exit 1
        ;;
esac

if [ "$PROTOC_VERSION" != "29.6" ]; then
    echo "install-protoc: no pinned digest for ${PROTOC_VERSION}; add it to this script" >&2
    exit 1
fi

asset="protoc-${PROTOC_VERSION}-${asset_platform}.zip"
url="https://github.com/protocolbuffers/protobuf/releases/download/v${PROTOC_VERSION}/${asset}"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT INT TERM

echo "Fetching ${asset}"
# -f so an HTTP error becomes a failure here rather than a saved error page that
# fails later as a confusing unzip error.
curl -fsSL --retry 3 --retry-all-errors -o "$tmp/protoc.zip" "$url"
# Verified against the pinned digest before anything is unpacked, so a
# changed or substituted asset fails here rather than installing.
if command -v sha256sum >/dev/null; then
    echo "${asset_sha256}  $tmp/protoc.zip" | sha256sum -c - >/dev/null
else
    echo "${asset_sha256}  $tmp/protoc.zip" | shasum -a 256 -c - >/dev/null
fi

SUDO=""
[ "$(id -u)" -eq 0 ] || SUDO="sudo"

# include/ carries the well-known types. player.proto imports
# google/protobuf/duration.proto, so without them protoc cannot resolve the
# import and the build fails on something that reads like a missing file
# rather than a missing install step.
$SUDO unzip -q -o "$tmp/protoc.zip" -d "$PROTOC_PREFIX" 'bin/protoc' 'include/*'
$SUDO chmod 0755 "$PROTOC_PREFIX/bin/protoc"

"$PROTOC_PREFIX/bin/protoc" --version
