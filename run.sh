#!/usr/bin/env bash
# ---------------------------------------------------------------------------
#  KAVACH C2 ground station: build whatever changed, then run the backend.
#
#  The backend runs the camera encoders and WebRTC video, the telemetry and
#  command link, the web console (http://<laptop-ip>:8088) and the APK
#  download page for tablets and phones (http://<laptop-ip>:7600).
#
#    ./run.sh               build if needed, run in this terminal (Ctrl+C stops it)
#    ./run.sh other.toml    same, with another config (default: backend/config.toml)
#    ./run.sh --stop        stop a backend that is already running
#    ./run.sh --help
# ---------------------------------------------------------------------------
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BACKEND="$ROOT/backend"
BIN="$BACKEND/target/release/ugv_backend"
WEB="$ROOT/target/dx/ugv_c2/release/web/public"   # static_dir in backend/config.toml
APK="$ROOT/dist/kavach-c2.apk"                         # [portal] apk in backend/config.toml

if [ -t 1 ]; then G=$'\e[1;32m' Y=$'\e[1;33m' R=$'\e[1;31m' N=$'\e[0m'; else G='' Y='' R='' N=''; fi
say()  { printf '%s==>%s %s\n' "$G" "$N" "$*"; }
warn() { printf '%sWARNING:%s %s\n' "$Y" "$N" "$*" >&2; }
die()  { printf '%sERROR:%s %s\n' "$R" "$N" "$*" >&2; exit 1; }

usage() {
  cat <<'EOF'
Usage: ./run.sh [config.toml]   build what changed, then run the backend in this terminal
       ./run.sh --stop          stop a backend that is already running
       ./run.sh --help

The backend serves the console on http://<laptop-ip>:8088 and the Android APK on
http://<laptop-ip>:7600. Ctrl+C stops it; the camera encoders stop with it.
Default config: backend/config.toml (paths inside a config are relative to backend/).
More log output: RUST_LOG=debug ./run.sh
EOF
}

backend_pids() { pgrep -x -u "$(id -u)" ugv_backend || true; }

stop_backend() {
  local pids
  pids="$(backend_pids)"
  if [ -z "$pids" ]; then say "the backend is not running"; return 0; fi
  say "stopping the backend (pid ${pids//$'\n'/ })"
  kill -TERM $pids 2>/dev/null || true
  for _ in $(seq 50); do                          # 5 s for a clean shutdown
    if [ -z "$(backend_pids)" ]; then say "stopped (the camera encoders stop with it)"; return 0; fi
    sleep 0.1
  done
  warn "still running after 5 s - killing it"
  kill -KILL $pids 2>/dev/null || true
}

# true when the web console has never been built or a console source is newer than the build
web_stale() {
  [ -f "$WEB/index.html" ] || return 0
  [ -n "$(cd "$ROOT" && find src assets Cargo.toml Cargo.lock Dioxus.toml -newer "$WEB/index.html" -print -quit 2>/dev/null)" ]
}

case "${1:-}" in
  -h|--help) usage; exit 0 ;;
  --stop)    stop_backend; exit 0 ;;
  -*)        die "unknown option: $1 (see ./run.sh --help)" ;;
esac

CONFIG="${1:-$BACKEND/config.toml}"
[ -f "$CONFIG" ] || die "config file not found: $CONFIG"
CONFIG="$(cd "$(dirname "$CONFIG")" && pwd)/$(basename "$CONFIG")"   # the backend runs in backend/

pids="$(backend_pids)"
[ -z "$pids" ] || die "the backend is already running (pid ${pids//$'\n'/ }) - stop it first: ./run.sh --stop"

command -v cargo >/dev/null 2>&1 || die "cargo not found - install Rust from https://rustup.rs"
command -v ffmpeg >/dev/null 2>&1 || warn "ffmpeg not found - the cameras will show CAMERA ERROR (sudo apt install ffmpeg)"

# 1) web console (served on :8088), rebuilt only when its sources changed
if web_stale; then
  if command -v dx >/dev/null 2>&1; then
    say "building the web console"
    (cd "$ROOT" && dx build --platform web --release)
    touch "$WEB/index.html"                       # marks this build as up to date
  elif [ -f "$WEB/index.html" ]; then
    warn "console sources changed, but dx is not installed - serving the previous build"
  else
    warn "the web console is not built and dx is not installed - :8088 serves only the API"
    warn "  install dx: cargo install dioxus-cli --version '^0.7' --locked"
  fi
else
  say "web console is up to date"
fi

# 2) backend (cargo only rebuilds what changed)
say "building the backend"
(cd "$BACKEND" && cargo build --release)

[ -f "$APK" ] || warn "no APK in dist/ yet - the download page on :7600 has nothing to offer (build it: android/build_apk.sh)"
if grep -qs '^ENABLED=yes' /etc/ufw/ufw.conf; then
  say "note: UFW is enabled - tablets need 8088/tcp, 7600/tcp, 50000:50200/udp, 14560/udp open (README > Firewall)"
fi

# 3) run - exec, so Ctrl+C and ./run.sh --stop reach the backend directly
cd "$BACKEND"
say "starting the backend (${CONFIG#"$ROOT"/}) - Ctrl+C stops it"
exec "$BIN" "$CONFIG"
