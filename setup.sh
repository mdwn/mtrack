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
# setup.sh — Install system dependencies for building mtrack.
#
# Usage:
#   ./setup.sh          Install build dependencies only
#   ./setup.sh --dev    Install build + development dependencies
#   ./setup.sh --yes    Skip confirmation prompts

set -euo pipefail

DEV=false
YES=false

for arg in "$@"; do
  case "$arg" in
    --dev) DEV=true ;;
    --yes|-y) YES=true ;;
    --help|-h)
      echo "Usage: $0 [--dev] [--yes]"
      echo ""
      echo "  --dev   Install development tools (cargo-tarpaulin, licensure, mdbook)"
      echo "  --yes   Skip confirmation prompts"
      exit 0
      ;;
    *)
      echo "Unknown option: $arg"
      echo "Run '$0 --help' for usage."
      exit 1
      ;;
  esac
done

confirm() {
  if [ "$YES" = true ]; then
    return 0
  fi
  echo ""
  echo "$1"
  read -rp "Continue? [y/N] " response
  case "$response" in
    [yY][eE][sS]|[yY]) return 0 ;;
    *) echo "Aborted."; exit 1 ;;
  esac
}

# Detect OS and package manager.
detect_os() {
  if [ -f /etc/os-release ]; then
    # shellcheck source=/dev/null
    . /etc/os-release
    case "$ID" in
      ubuntu|debian|pop|linuxmint|raspbian) echo "debian"; return ;;
      fedora|rhel|centos|rocky|alma) echo "fedora"; return ;;
      arch|manjaro|endeavouros) echo "arch"; return ;;
    esac
    # Fall back to ID_LIKE for derivative distros.
    case "${ID_LIKE-}" in
      *debian*|*ubuntu*) echo "debian"; return ;;
      *fedora*|*rhel*)   echo "fedora"; return ;;
      *arch*)            echo "arch"; return ;;
    esac
    echo "unknown"
  elif [ "$(uname)" = "Darwin" ]; then
    echo "macos"
  else
    echo "unknown"
  fi
}

OS=$(detect_os)

echo "Detected platform: $OS"

# --- Build dependencies ---

install_build_deps_debian() {
  local pkgs=(
    build-essential
    pkg-config
    libasound2-dev
    libdbus-1-dev
    protobuf-compiler
  )
  confirm "Will install (apt): ${pkgs[*]}"
  sudo apt-get update
  sudo apt-get install -y "${pkgs[@]}"
}

install_build_deps_fedora() {
  local pkgs=(
    gcc
    pkg-config
    alsa-lib-devel
    dbus-devel
    protobuf-compiler
  )
  confirm "Will install (dnf): ${pkgs[*]}"
  sudo dnf install -y "${pkgs[@]}"
}

install_build_deps_arch() {
  local pkgs=(
    base-devel
    pkg-config
    alsa-lib
    dbus
    protobuf
  )
  confirm "Will install (pacman): ${pkgs[*]}"
  sudo pacman -S --needed --noconfirm "${pkgs[@]}"
}

install_build_deps_macos() {
  if ! command -v brew &>/dev/null; then
    echo "Error: Homebrew is required on macOS. Install it from https://brew.sh"
    exit 1
  fi
  local pkgs=(
    pkg-config
    protobuf
    node
  )
  confirm "Will install (brew): ${pkgs[*]}"
  brew install "${pkgs[@]}"
}

# --- Dev dependencies ---

install_dev_deps() {
  echo ""
  echo "Installing development tools..."

  # Cargo tools
  local cargo_tools=()

  if ! command -v cargo-tarpaulin &>/dev/null; then
    cargo_tools+=(cargo-tarpaulin)
  else
    echo "cargo-tarpaulin found."
  fi

  if ! command -v licensure &>/dev/null; then
    cargo_tools+=(licensure)
  else
    echo "licensure found."
  fi

  if ! command -v mdbook &>/dev/null; then
    cargo_tools+=(mdbook)
  else
    echo "mdbook found."
  fi

  if [ ${#cargo_tools[@]} -gt 0 ]; then
    confirm "Will run: cargo install ${cargo_tools[*]}"
    cargo install "${cargo_tools[@]}"
  fi
}

# --- Rust toolchain ---

check_rust() {
  if ! command -v rustup &>/dev/null; then
    echo ""
    echo "Rust toolchain not found. Install via: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
    echo "Then re-run this script."
    exit 1
  fi

  echo "Rust toolchain found: $(rustc --version)"

  # Ensure clippy and rustfmt are installed.
  rustup component add clippy rustfmt 2>/dev/null || true

  # The web UI compiles the player's rules to WebAssembly (make gen-wasm):
  # wasm-pack, the wasm-bindgen CLI at the crate's pinned version, and
  # binaryen's wasm-opt -- all pinned, so a build never fetches a binary of
  # its own choosing.
  rustup target add wasm32-unknown-unknown
  (cd "$(dirname "$0")" && scripts/install-wasm-tools.sh)
  if ! command -v wasm-opt &>/dev/null; then
    "$(dirname "$0")/scripts/install-binaryen.sh"
  fi
}

# --- Node.js ---

# The web UI is built with npm (`make build` runs `npm ci`), so a build needs
# it whatever else is installed; macOS gets it from brew above.
check_node() {
  if ! command -v node &>/dev/null || ! command -v npm &>/dev/null; then
    echo ""
    echo "Node.js with npm not found. Install Node.js $(cat "$(dirname "$0")/.nvmrc")+ (https://nodejs.org or via your package manager)."
    echo "Then re-run this script."
    exit 1
  fi
  echo "Node.js $(node --version) found."
}

# --- Main ---

case "$OS" in
  debian)  install_build_deps_debian ;;
  fedora)  install_build_deps_fedora ;;
  arch)    install_build_deps_arch ;;
  macos)   install_build_deps_macos ;;
  *)
    echo "Unsupported platform. Please install the following dependencies manually:"
    echo "  - C compiler and linker"
    echo "  - pkg-config"
    echo "  - ALSA development headers (Linux only)"
    echo "  - D-Bus development headers (Linux only, for Bluetooth)"
    echo "  - protobuf compiler (protoc)"
    echo "  - Node.js $(cat "$(dirname "$0")/.nvmrc")+ with npm"
    exit 1
    ;;
esac

check_rust
check_node

if [ "$DEV" = true ]; then
  install_dev_deps
fi

echo ""
echo "Setup complete! Run 'make build' to build mtrack."
