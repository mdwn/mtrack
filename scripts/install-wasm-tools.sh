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
# install-wasm-tools.sh -- install the pinned wasm-pack and wasm-bindgen CLI.
#
# `make gen-wasm` builds the web UI's rules module with wasm-pack, which needs
# the wasm-bindgen CLI at exactly the version crates/mtrack-rules-wasm pins.
# This is the one place both versions live: CI, setup.sh and the systemd test
# image all run it. wasm-pack's version is set below; wasm-bindgen's is read
# from the rules crate's pin, so bumping the crate is the whole upgrade (and
# this fails, naming what to add, until its digests are here).
#
# On Linux it installs the releases' statically linked (musl) builds, which
# run on any glibc: the glibc builds of wasm-bindgen from 0.2.130 on need
# glibc 2.38, newer than the Pi image job's floor (ubuntu-22.04, 2.35).
# Every asset is checked against a pinned digest before it is unpacked.
#
# Usage (from the repository root):
#   scripts/install-wasm-tools.sh
#
# Installs under $WASM_TOOLS_PREFIX, default /usr/local. A tool already
# installed at its version is left as it is.

set -euo pipefail

WASM_TOOLS_PREFIX="${WASM_TOOLS_PREFIX:-/usr/local}"
WASM_PACK_VERSION="0.15.1"
WASM_BINDGEN_VERSION="$(sed -n 's/^wasm-bindgen = "=\([0-9.]*\)"$/\1/p' crates/mtrack-rules-wasm/Cargo.toml)"

# The release assets' SHA-256 digests, per tool, version and platform.
case "$(uname -s)-$(uname -m)" in
    Linux-x86_64)
        linux_target="x86_64-unknown-linux-musl"; mac_target="" ;;
    Linux-aarch64)
        linux_target="aarch64-unknown-linux-musl"; mac_target="" ;;
    Darwin-x86_64)
        linux_target=""; mac_target="x86_64-apple-darwin" ;;
    Darwin-arm64)
        linux_target=""; mac_target="aarch64-apple-darwin" ;;
    *)
        echo "install-wasm-tools: no release for $(uname -s) $(uname -m); cargo install wasm-pack and wasm-bindgen-cli at these versions instead" >&2
        exit 1
        ;;
esac
target="${linux_target}${mac_target}"

digest() {
    case "$1-$2-$target" in
        wasm-pack-0.15.1-x86_64-unknown-linux-musl) echo 410101009739b9d01c7d5affaaad6e9c9a24b4cba6791a4805db8e89b9bf7af2 ;;
        wasm-pack-0.15.1-aarch64-unknown-linux-musl) echo 7004853c7925ae1984033b5f25866ec604bbc921ef956d5e6c5595bc5af6d30c ;;
        wasm-pack-0.15.1-x86_64-apple-darwin) echo 9387715ad345a1fe58751d60c80f49d9139957540728bafd0668d005a37cef62 ;;
        wasm-pack-0.15.1-aarch64-apple-darwin) echo bcaf2a418ae39c874b072ea122fec58e11970862cbd8fd4eca2f00a17f76c536 ;;
        wasm-bindgen-0.2.130-x86_64-unknown-linux-musl) echo 9687f3bb551b9f66f37ed32a40d7913a00f7962db653054e56857bc306c3227f ;;
        wasm-bindgen-0.2.130-aarch64-unknown-linux-musl) echo 99ffc93ce80081b91632e2b539b782821a8f3439ab0fddc645287462b2f55d3d ;;
        wasm-bindgen-0.2.130-x86_64-apple-darwin) echo eb209c115b7cb95832423c1aa3f4d06d6c53f63ef74fc4b6fb79ef0b2eea5f10 ;;
        wasm-bindgen-0.2.130-aarch64-apple-darwin) echo b90ddb9357f584b1af897d58ad77e4cce2b48fc17e2a967bc249a87f72809444 ;;
        *)
            echo "install-wasm-tools: no pinned digest for $1 $2 on $target; add it to this script" >&2
            exit 1
            ;;
    esac
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT INT TERM

SUDO=""
if [ ! -w "$WASM_TOOLS_PREFIX" ] && [ "$(id -u)" -ne 0 ]; then
    SUDO="sudo"
fi
$SUDO mkdir -p "$WASM_TOOLS_PREFIX/bin"

# install_tool <tool> <version> <url of the .tar.gz> <directory inside it>
install_tool() {
    local tool="$1" version="$2" url="$3" dir="$4" sha
    if grep -qF " $version" <<<"$("$WASM_TOOLS_PREFIX/bin/$tool" --version 2>/dev/null)"; then
        echo "$tool $version already installed"
        return
    fi
    sha="$(digest "$tool" "$version")"
    echo "Fetching ${url##*/}"
    curl -fsSL --retry 3 --retry-all-errors -o "$tmp/$tool.tar.gz" "$url"
    if command -v sha256sum >/dev/null; then
        echo "$sha  $tmp/$tool.tar.gz" | sha256sum -c - >/dev/null
    else
        echo "$sha  $tmp/$tool.tar.gz" | shasum -a 256 -c - >/dev/null
    fi
    tar -xzf "$tmp/$tool.tar.gz" -C "$tmp"
    $SUDO install -m 0755 "$tmp/$dir/$tool" "$WASM_TOOLS_PREFIX/bin/$tool"
    "$WASM_TOOLS_PREFIX/bin/$tool" --version
}

install_tool wasm-pack "$WASM_PACK_VERSION" \
    "https://github.com/wasm-bindgen/wasm-pack/releases/download/v${WASM_PACK_VERSION}/wasm-pack-v${WASM_PACK_VERSION}-${target}.tar.gz" \
    "wasm-pack-v${WASM_PACK_VERSION}-${target}"
install_tool wasm-bindgen "$WASM_BINDGEN_VERSION" \
    "https://github.com/wasm-bindgen/wasm-bindgen/releases/download/${WASM_BINDGEN_VERSION}/wasm-bindgen-${WASM_BINDGEN_VERSION}-${target}.tar.gz" \
    "wasm-bindgen-${WASM_BINDGEN_VERSION}-${target}"
