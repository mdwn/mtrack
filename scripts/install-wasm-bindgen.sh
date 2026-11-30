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
# install-wasm-bindgen.sh -- install the wasm-bindgen CLI the rules crate pins.
#
# `make gen-wasm` needs the wasm-bindgen CLI at exactly the version
# crates/mtrack-rules-wasm/Cargo.toml pins. This installs the release's
# statically linked (musl) build, which runs on any glibc: the glibc builds
# from 0.2.130 on need glibc 2.38, newer than the Pi image job's floor
# (ubuntu-22.04-arm, 2.35), and would not start there.
#
# Usage:
#   scripts/install-wasm-bindgen.sh
#
# Installs wasm-bindgen under $WASM_BINDGEN_PREFIX, default /usr/local.
# Run from the repository root.

set -euo pipefail

WASM_BINDGEN_PREFIX="${WASM_BINDGEN_PREFIX:-/usr/local}"

# The version is the rules crate's pin, read from it rather than restated.
version="$(sed -n 's/^wasm-bindgen = "=\([0-9.]*\)"$/\1/p' crates/mtrack-rules-wasm/Cargo.toml)"

# The release assets' SHA-256 digests for 0.2.130. A new pin means new
# digests here, and this fails until they are added.
pinned="0.2.130"
case "$(uname -s)-$(uname -m)" in
    Linux-x86_64)
        target="x86_64-unknown-linux-musl"
        asset_sha256="9687f3bb551b9f66f37ed32a40d7913a00f7962db653054e56857bc306c3227f" ;;
    Linux-aarch64)
        target="aarch64-unknown-linux-musl"
        asset_sha256="99ffc93ce80081b91632e2b539b782821a8f3439ab0fddc645287462b2f55d3d" ;;
    *)
        echo "install-wasm-bindgen: no static build for $(uname -s) $(uname -m); use cargo install wasm-bindgen-cli --version $version" >&2
        exit 1
        ;;
esac

if [ "$version" != "$pinned" ]; then
    echo "install-wasm-bindgen: the rules crate pins ${version:-nothing}, but this script has digests for $pinned; add them" >&2
    exit 1
fi

asset="wasm-bindgen-${version}-${target}"
url="https://github.com/wasm-bindgen/wasm-bindgen/releases/download/${version}/${asset}.tar.gz"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT INT TERM

echo "Fetching ${asset}.tar.gz"
curl -fsSL --retry 3 -o "$tmp/wasm-bindgen.tar.gz" "$url"
# Verified against the pinned digest before anything is unpacked.
echo "${asset_sha256}  $tmp/wasm-bindgen.tar.gz" | sha256sum -c - >/dev/null
tar -xzf "$tmp/wasm-bindgen.tar.gz" -C "$tmp"

SUDO=""
if [ ! -w "$WASM_BINDGEN_PREFIX" ] && [ "$(id -u)" -ne 0 ]; then
    SUDO="sudo"
fi

$SUDO mkdir -p "$WASM_BINDGEN_PREFIX/bin"
$SUDO install -m 0755 "$tmp/${asset}/wasm-bindgen" "$WASM_BINDGEN_PREFIX/bin/wasm-bindgen"

"$WASM_BINDGEN_PREFIX/bin/wasm-bindgen" --version
