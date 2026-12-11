#!/bin/sh
# Start a disposable tailscaled and share its LocalAPI socket with the app user.
#
#   TS_OPERATOR       user allowed to change prefs (default flipper)
#   TS_SOCKET_GROUP   group that may connect to the socket (default flipper)
#   TS_STATE          tailscaled --state (default mem: — nothing persists)
#   TS_AUTHKEY_FILE   if set, log in with this key file (never echoed)
#   TS_LOGIN_SERVER   control server for login (default: Tailscale's)
#   TS_HOSTNAME       node name for login
#   TS_CONTROL_URL    without an auth key: stay signed out, but use this control
#                     server when someone signs in (a sign-in test)
#   TS_READY_FILE     touched when ready (default /tmp/ready)
set -eu
dir=/run/tailscale
sock="$dir/tailscaled.sock"
operator="${TS_OPERATOR:-flipper}"
group="${TS_SOCKET_GROUP:-flipper}"
ready="${TS_READY_FILE:-/tmp/ready}"
rm -f "$ready"

# Only root and $group can reach the socket: the directory is 0750 and the socket
# 0660 (tailscaled itself creates it 0666 and relies on peer credentials).
mkdir -p "$dir"
chown "root:$group" "$dir"
chmod 0750 "$dir"
rm -f "$sock"

# Start tailscaled, wait for its LocalAPI, and narrow the socket it creates.
start_daemon() {
  tailscaled --tun=userspace-networking --state="${TS_STATE:-mem:}" --socket="$sock" \
    --no-logs-no-support ${TS_TAILSCALED_ARGS:-} &
  pid=$!
  i=0
  until tailscale --socket="$sock" debug prefs >/dev/null 2>&1; do
    i=$((i + 1))
    if [ "$i" -gt 300 ] || ! kill -0 "$pid" 2>/dev/null; then
      echo "tailscaled-entrypoint: LocalAPI not ready" >&2
      exit 1
    fi
    sleep 0.1
  done
  chown "root:$group" "$sock"
  chmod 0660 "$sock"
}
start_daemon
trap 'kill -TERM "$pid" 2>/dev/null; wait "$pid"; exit 0' TERM INT

# A signed-out node for a different control server, without starting a login:
# what `tailscale login --login-server` does first. tailscaled reads ControlURL
# when its control client starts, and POST /start with UpdatePrefs restarts it.
if [ -n "${TS_CONTROL_URL:-}" ] && [ -z "${TS_AUTHKEY_FILE:-}" ]; then
  api=http://local-tailscaled.sock/localapi/v0
  curl -fsS --unix-socket "$sock" "$api/prefs" \
    | jq --arg url "$TS_CONTROL_URL" '{UpdatePrefs: (. + {ControlURL: $url, WantRunning: false})}' \
    | curl -fsS --unix-socket "$sock" -X POST -H 'Content-Type: application/json' --data-binary @- "$api/start"
  echo "tailscaled-entrypoint: signed out; control server $TS_CONTROL_URL"
fi

# After /start: it replaces the prefs wholesale.
tailscale --socket="$sock" set --operator="$operator"
echo "tailscaled-entrypoint: socket $sock (root:$group 0660), operator $operator"

if [ -n "${TS_AUTHKEY_FILE:-}" ]; then
  i=0
  until [ -s "$TS_AUTHKEY_FILE" ]; do
    i=$((i + 1)); [ "$i" -le 600 ] || { echo "tailscaled-entrypoint: no auth key at $TS_AUTHKEY_FILE" >&2; exit 1; }
    sleep 0.1
  done
  set -- --auth-key="file:$TS_AUTHKEY_FILE" --operator="$operator" --timeout=60s
  [ -n "${TS_LOGIN_SERVER:-}" ] && set -- "$@" --login-server="$TS_LOGIN_SERVER"
  [ -n "${TS_HOSTNAME:-}" ] && set -- "$@" --hostname="$TS_HOSTNAME"
  tailscale --socket="$sock" up "$@"
  echo "tailscaled-entrypoint: logged in as $(tailscale --socket="$sock" ip -4)"
fi

touch "$ready"
wait "$pid"
