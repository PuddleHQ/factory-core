#!/usr/bin/env bash
# A local live instance of the skeleton: Postgres from the bundled binaries,
# `factory-core` on the real GitHub in the dev credential mode (J105) and
# `factory-daemon` with the real `claude -p`. All state is in .local/live/.
#
#   tools/dev-live.sh build          build the binaries
#   tools/dev-live.sh postgres       start Postgres and write core.toml once
#   tools/dev-live.sh core           start factory-core (needs `gh auth login`)
#   tools/dev-live.sh daemon         start factory-daemon (after `host add`)
#   tools/dev-live.sh cli <args>     run the `core` CLI against this instance
#   tools/dev-live.sh replay-check   check the log against the projection (--diff: with today's rules; --to <seq>: only up to there)
#   tools/dev-live.sh stop [core|daemon|postgres]
#
# Edit .local/live/core.toml and daemon.toml after they are written; they are
# not overwritten. The daemon's host token goes in .local/live/host.token.
# The daemon's state directory is outside the repo: inside it, the usage
# probe's `claude` would ask to trust the whole repository, and the probe
# trusts only its own folder.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
live=$root/.local/live
bin=$root/target/debug
port=${FC_PORT:-7443}
pg_port=${FC_PG_PORT:-54329}
daemon_state=${XDG_STATE_HOME:-$HOME/.local/state}/factory-core-live/daemon

# Both services start with the environment a service manager would give
# them, so nothing of the calling shell reaches a job or the usage probe.
clean_env=(env -i "HOME=$HOME" "USER=${USER:-$(id -un)}" "PATH=$PATH"
  "LANG=${LANG:-C.UTF-8}" "TERM=xterm-256color" "SHELL=/bin/bash")

start() {
  local name=$1
  shift
  if [[ -f $live/$name.pid ]] && kill -0 "$(cat "$live/$name.pid")" 2>/dev/null; then
    echo "$name already runs as $(cat "$live/$name.pid")"
    return
  fi
  setsid "${clean_env[@]}" "$@" >>"$live/$name.log" 2>&1 </dev/null &
  echo $! >"$live/$name.pid"
  echo "$name started as $!; log in $live/$name.log"
}

stop() {
  local name=$1
  [[ -f $live/$name.pid ]] || return 0
  kill "$(cat "$live/$name.pid")" 2>/dev/null || true
  rm -f "$live/$name.pid"
}

write_configs() {
  umask 077
  if [[ ! -f $live/operator.token ]]; then
    echo "fco_$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')" >"$live/operator.token"
  fi
  if [[ ! -f $live/core.toml ]]; then
    cat >"$live/core.toml" <<EOF
listen = "127.0.0.1:$port"
database_url = "$(cat "$live/pg/url")"
tls_dir = "$live/tls"
poll_fast_ms = 20000
required_checks = ["checks"]

[github]
backend = "http"

# The user's token, read from \`gh auth token\` when the core starts.
[credentials]
mode = "dev"

[[operator_tokens]]
actor = "driver"
hash = "$("$bin/factory-core" token-hash <"$live/operator.token")"

[[tiers.standard]]
runtime = "claude-cli"
model = "sonnet"
pool = "subscription"
EOF
  fi
  if [[ ! -f $live/daemon.toml ]]; then
    cat >"$live/daemon.toml" <<EOF
core_url = "https://127.0.0.1:$port"
ca_cert = "$live/tls/ca.pem"
host_id = "work-1"
host_token_file = "$live/host.token"
tags = ["linux"]
state_dir = "$daemon_state"
work_root = "$live/daemon/work"
mirror_root = "$live/daemon/mirrors"

[runtimes.claude-cli]
slots = 1

[probe]
interval_s = 120
EOF
  fi
}

case ${1:-} in
build)
  cargo build --manifest-path "$root/Cargo.toml" -p fc-core -p fc-daemon -p fc-cli -p fc-testkit --bins
  ;;
postgres)
  mkdir -p "$live"
  "$bin/fc-dev" postgres start --dir "$live/pg" --port "$pg_port"
  write_configs
  ;;
core)
  start core "$bin/factory-core" run --config "$live/core.toml"
  ;;
daemon)
  start daemon "$bin/factory-daemon" run --config "$live/daemon.toml"
  ;;
cli)
  shift
  exec "$bin/core" --endpoint "https://127.0.0.1:$port" --ca "$live/tls/ca.pem" \
    --token-file "$live/operator.token" "$@"
  ;;
replay-check)
  exec "$bin/fc-dev" replay-check --url-file "$live/pg/url" "${@:2}"
  ;;
stop)
  case ${2:-all} in
  core | daemon) stop "$2" ;;
  postgres) "$bin/fc-dev" postgres stop --dir "$live/pg" ;;
  all)
    stop daemon
    stop core
    "$bin/fc-dev" postgres stop --dir "$live/pg"
    ;;
  esac
  ;;
*)
  sed -n '2,15p' "$0" | sed 's/^# \{0,1\}//'
  exit 2
  ;;
esac
