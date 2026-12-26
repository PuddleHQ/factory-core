#!/usr/bin/env bash
# A local live instance of the skeleton: Postgres from the bundled binaries,
# `factory-core` on the real GitHub in the dev credential mode (J105) and
# `factory-daemon` with the real `claude -p`. All state is in .local/live/.
#
#   tools/dev-live.sh build          build the binaries
#   tools/dev-live.sh postgres       start Postgres; write core.toml, the token of the driver and that of the user (user.token) once
#   tools/dev-live.sh core           start factory-core (needs `gh auth login`), and again whenever it ends: after 5 starts in 10 min it stays down
#   tools/dev-live.sh daemon         start factory-daemon (after `host add`)
#   tools/dev-live.sh cli <args>     run the `core` CLI against this instance, as the driver
#   tools/dev-live.sh user <args>    the same as the user, who alone sets a STOP
#   tools/dev-live.sh replay-check   check the log against the projection (--diff: with today's rules; --to <seq>: only up to there)
#   tools/dev-live.sh stop [core|daemon|postgres]
#
# Edit .local/live/core.toml and daemon.toml after they are written; they are
# not overwritten. The daemon's host token goes in .local/live/host.token.
# The daemon's state directory is outside the repo: inside it, the usage
# probe's `claude` would ask to trust the whole repository, and the probe
# trusts only its own folder.
#
# The core starts again by itself after an error, and then runs the binary that is
# in target/debug at that time. Stop it before you build something that it must
# not run.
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
  local name=$1 pid
  [[ -f $live/$name.pid ]] || return 0
  pid=$(cat "$live/$name.pid")
  # `keep` and the core that it started are one process group.
  if [[ $name == core ]]; then pid=-$pid; fi
  kill -- "$pid" 2>/dev/null || true
  rm -f "$live/$name.pid"
}

# Runs a command and starts it again whenever it ends, as the service of flow 8
# will: the core ends itself after a clock gap and a store error. The fifth start
# in 10 min is the last (F8-J4). A signal ends the command with it. It runs in the
# background because bash holds a trap until the command in front has ended.
keep() {
  local starts=() code now
  # `$!` and no name for it: a signal can come before the next line has run.
  trap 'kill "${!:-}" 2>/dev/null || true; wait "${!:-}" || true; exit 143' INT TERM HUP
  while true; do
    now=$(date +%s)
    starts+=("$now")
    code=0
    "$@" &
    wait "$!" || code=$?
    now=$(date +%s)
    if ((${#starts[@]} >= 5 && now - starts[-5] < 600)); then
      echo "keep: it ended with $code after 5 starts in 10 min, and stays down" >&2
      return "$code"
    fi
    echo "keep: it ended with $code, and starts again in 5 s" >&2
    sleep 5 &
    wait "$!"
  done
}

cli() {
  exec "$bin/core" --endpoint "https://127.0.0.1:$port" --ca "$live/tls/ca.pem" \
    --token-file "$live/$1" "${@:2}"
}

# The [[operator_tokens]] entry of the token in the file $2, for the actor $1.
token_entry() {
  printf '[[operator_tokens]]\nactor = "%s"\nhash = "%s"\n' "$1" "$("$bin/factory-core" token-hash <"$live/$2")"
}

# The [[tiers.$1]] entry. `complex` is the tier of the reviews, the drafters, the
# judges and the investigators, and `frontier` that of the research rows.
tier() {
  printf '[[tiers.%s]]\nruntime = "claude-cli"\nmodel = "opus"\npool = "subscription"\n' "$1"
}

# The line of core.toml that says where the bug of a surgery goes: the repository of
# this checkout.
factory_repo() {
  local url
  url=$(git -C "$root" remote get-url origin)
  url=${url%.git}
  url=${url/://}
  printf 'factory_repo = "%s/%s"\n' "$(basename "$(dirname "$url")")" "$(basename "$url")"
}

write_configs() {
  umask 077
  local name
  for name in operator.token user.token; do
    if [[ ! -f $live/$name ]]; then
      echo "fco_$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')" >"$live/$name"
    fi
  done
  if [[ ! -f $live/core.toml ]]; then
    cat >"$live/core.toml" <<EOF
listen = "127.0.0.1:$port"
database_url = "$(cat "$live/pg/url")"
tls_dir = "$live/tls"
poll_fast_ms = 20000
required_checks = ["checks"]
$(factory_repo)

[github]
backend = "http"

# The user's token, read from \`gh auth token\` when the core starts.
[credentials]
mode = "dev"

$(token_entry driver operator.token)

$(token_entry user user.token)

[[tiers.standard]]
runtime = "claude-cli"
model = "sonnet"
pool = "subscription"

$(tier complex)

$(tier frontier)
EOF
  elif ! grep -q '^actor = "user"' "$live/core.toml"; then
    echo "core.toml has no token of the user, so nobody can set a STOP. Add this and restart the core:"
    token_entry user user.token
  fi
  if ! grep -q '^factory_repo = ' "$live/core.toml"; then
    echo "core.toml does not say where the bug of a surgery goes, so no surgery can be opened. Add this above the first [section] and restart the core:"
    factory_repo
  fi
  for name in complex frontier; do
    if ! grep -q "^\[\[tiers\.$name\]\]" "$live/core.toml"; then
      echo "core.toml names no runtime for \`tiers.$name\`, so work of that tier waits. Add this and restart the core:"
      tier "$name"
    fi
  done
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
  start core "$root/tools/dev-live.sh" keep "$bin/factory-core" run --config "$live/core.toml"
  ;;
keep)
  keep "${@:2}"
  ;;
daemon)
  start daemon "$bin/factory-daemon" run --config "$live/daemon.toml"
  ;;
cli)
  cli operator.token "${@:2}"
  ;;
user)
  if [[ ! -f $live/user.token ]]; then
    echo "there is no token of the user. Run \`tools/dev-live.sh postgres\`, add the entry that it prints to" \
      "core.toml, and restart the core." >&2
    exit 1
  fi
  cli user.token "${@:2}"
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
  sed -n '2,16p' "$0" | sed 's/^# \{0,1\}//'
  exit 2
  ;;
esac
