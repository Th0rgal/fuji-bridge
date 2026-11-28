#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
export XDG_RUNTIME_DIR="$RUNTIME_DIR"
export WAYLAND_DISPLAY="${WAYLAND_DISPLAY:-wayland-1}"
export FUJI_BRIDGE_SOCKET="${FUJI_BRIDGE_SOCKET:-$RUNTIME_DIR/fuji-bridged.sock}"

if [[ -z "${FUJI_BRIDGE_PHOTOS_DIR:-}" ]]; then
  if [[ -d "$HOME/Pictures/fuji" ]]; then
    export FUJI_BRIDGE_PHOTOS_DIR="$HOME/Pictures/fuji"
  else
    export FUJI_BRIDGE_PHOTOS_DIR="$HOME/Pictures/Fuji Bridge"
  fi
fi

DAEMON_BIN="${FUJI_BRIDGE_DAEMON:-$ROOT/target/release/fuji-bridged}"
CLI_BIN="${FUJI_BRIDGE_CLI:-$ROOT/target/release/fuji-bridge-cli}"
DESKTOP_BIN="${FUJI_BRIDGE_DESKTOP:-$ROOT/desktop/lean/.lake/build/bin/fuji-bridge-desktop}"

export FUJI_BRIDGE_CLI="$CLI_BIN"
export PATH="$(dirname "$CLI_BIN"):$PATH"

# Ensure Vulkan ICD & Wayland/FreeType/HarfBuzz libs are resolvable outside nix develop
export LD_LIBRARY_PATH="/run/opengl-driver/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"

# Start fuji-bridged if the UNIX socket is not yet active
if ! pgrep -x fuji-bridged >/dev/null 2>&1 || [[ ! -S "$FUJI_BRIDGE_SOCKET" ]]; then
  pkill -x fuji-bridged >/dev/null 2>&1 || true
  rm -f "$FUJI_BRIDGE_SOCKET"
  nohup "$DAEMON_BIN" --socket "$FUJI_BRIDGE_SOCKET" --photos-dir "$FUJI_BRIDGE_PHOTOS_DIR" \
    >"$RUNTIME_DIR/fuji-bridged.log" 2>&1 &
  for _ in $(seq 1 40); do
    if [[ -S "$FUJI_BRIDGE_SOCKET" ]]; then
      break
    fi
    sleep 0.05
  done
fi

exec "$DESKTOP_BIN" "$@"
