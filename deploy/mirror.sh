#!/usr/bin/env bash
# mirror.sh — start/stop/restart the Magic Mirror server locally.
#
# Usage:
#   bash deploy/mirror.sh start     # start in the background (log: data/mirror.log)
#   bash deploy/mirror.sh stop      # stop the server
#   bash deploy/mirror.sh restart   # stop + start
#   bash deploy/mirror.sh status    # show running state and health
#
# Binary: target/release/magic-mirror if present, else target/debug/magic-mirror.
# Build one first:  cargo build   (or: cargo build --release)
#
# Secrets come from a `.env` file (gitignored; one KEY=VALUE per line, no
# `export`, no quotes — see .env.example for the format). The script loads,
# in order: deploy/mirror.local.env, then .env. A later file wins on a
# conflicting key, so put your real secrets in .env. A missing env file is
# fine: the server runs with whatever secrets are already in the environment.
#
# Cross-platform: works on macOS (the dev host) and Linux (the target).

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

PID_FILE="data/mirror.pid"
LOG_FILE="data/mirror.log"
# Env files loaded in order; a later file wins on a conflicting key.
ENV_FILES=( "deploy/mirror.local.env" ".env" )
CONFIG_FILE="config/mirror.toml"

# --- Helpers ----------------------------------------------------------------

# Port the server listens on: MIRROR_BIND > config bind line > 3000.
resolve_port() {
  if [[ -n "${MIRROR_BIND:-}" ]]; then
    printf '%s' "${MIRROR_BIND##*:}"
    return
  fi
  if [[ -f "$CONFIG_FILE" ]]; then
    local port
    port="$(sed -n 's/^[[:space:]]*bind[[:space:]]*=[[:space:]]*"[^:]*:\([0-9][0-9]*\)".*/\1/p' "$CONFIG_FILE" | head -n1)"
    if [[ -n "$port" ]]; then
      printf '%s' "$port"
      return
    fi
  fi
  printf '3000'
}

PORT="$(resolve_port)"

# Binary to run: release if present, else debug.
resolve_binary() {
  local bin
  for bin in target/release/magic-mirror target/debug/magic-mirror; do
    if [[ -x "$bin" ]]; then
      printf '%s' "$bin"
      return
    fi
  done
  echo "error: no magic-mirror binary found (looked for target/release/magic-mirror and target/debug/magic-mirror)" >&2
  echo "hint:  cargo build   (or: cargo build --release)" >&2
  exit 1
}

# PID of a process listening on the port (empty if none).
pid_on_port() {
  local port="$1"
  if command -v lsof >/dev/null 2>&1; then
    lsof -nP -iTCP:"$port" -sTCP:LISTEN -t 2>/dev/null | head -n1
  elif command -v ss >/dev/null 2>&1; then
    ss -ltnp 2>/dev/null | awk -v p=":${port}" 'index($4, p) { for (i = 1; i <= NF; i++) if ($i ~ /pid=/) { print substr($i, 5); exit } }'
  fi
  return 0
}

# PID of the running server, if any: pid file first, then the port.
# Prints the PID and returns 0, or returns 1 when nothing is running.
running_pid() {
  local pid=""
  if [[ -f "$PID_FILE" ]]; then
    pid="$(cat "$PID_FILE" 2>/dev/null || true)"
    if [[ -n "$pid" ]] && kill -0 "$pid" 2>/dev/null; then
      printf '%s' "$pid"
      return 0
    fi
  fi
  pid="$(pid_on_port "$PORT")"
  if [[ -n "$pid" ]]; then
    printf '%s' "$pid"
    return 0
  fi
  return 1
}

# Load secrets from the env files (in order; later files win). A missing file
# is fine. Values are exported so the child server inherits them.
load_env() {
  local f
  for f in "${ENV_FILES[@]}"; do
    if [[ -f "$f" ]]; then
      set -a
      # shellcheck disable=SC1091
      source "$f"
      set +a
    fi
  done
}

# Wait until the server answers /api/v1/health (up to ~10 s).
wait_ready() {
  local i
  for i in $(seq 1 50); do
    if curl -fsS "http://127.0.0.1:${PORT}/api/v1/health" >/dev/null 2>&1; then
      return 0
    fi
    sleep 0.2
  done
  return 1
}

# --- Commands ---------------------------------------------------------------

cmd_start() {
  local bin pid
  bin="$(resolve_binary)"

  if pid="$(running_pid)"; then
    echo "already running (pid ${pid})"
    return 0
  fi

  # Secrets: load the env files (deploy/mirror.local.env, then .env).
  load_env

  mkdir -p data
  MIRROR_CONFIG="$CONFIG_FILE" \
    nohup "$bin" >>"$LOG_FILE" 2>&1 &
  pid=$!
  echo "$pid" >"$PID_FILE"

  if wait_ready; then
    echo "started (pid ${pid}, http://127.0.0.1:${PORT}, log ${LOG_FILE})"
  else
    echo "error: server did not become ready; see ${LOG_FILE}" >&2
    if ! kill -0 "$pid" 2>/dev/null; then
      rm -f "$PID_FILE"
    fi
    exit 1
  fi
}

cmd_stop() {
  local pid
  if ! pid="$(running_pid)" || [[ -z "$pid" ]]; then
    echo "not running"
    rm -f "$PID_FILE"
    return 0
  fi

  echo "stopping (pid ${pid})"
  kill "$pid" 2>/dev/null || true
  local i
  for i in $(seq 1 50); do
    if ! kill -0 "$pid" 2>/dev/null; then
      break
    fi
    sleep 0.2
  done
  if kill -0 "$pid" 2>/dev/null; then
    echo "still running after 10 s; sending SIGKILL" >&2
    kill -9 "$pid" 2>/dev/null || true
  fi
  rm -f "$PID_FILE"
  echo "stopped"
}

cmd_status() {
  local pid
  if pid="$(running_pid)" && [[ -n "$pid" ]]; then
    echo "running (pid ${pid}, http://127.0.0.1:${PORT})"
    if curl -fsS "http://127.0.0.1:${PORT}/api/v1/health" >/dev/null 2>&1; then
      echo "health: ok"
    else
      echo "health: not answering (still starting?)"
    fi
  else
    echo "not running"
  fi
}

usage() {
  echo "usage: bash deploy/mirror.sh {start|stop|restart|status}" >&2
  exit 1
}

# --- Main -------------------------------------------------------------------

case "${1:-}" in
  start)   cmd_start ;;
  stop)    cmd_stop ;;
  restart) cmd_stop; cmd_start ;;
  status)  cmd_status ;;
  *)       usage ;;
esac
