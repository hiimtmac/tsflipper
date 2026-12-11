#!/bin/sh
# Create a test user and one single-use, short-lived pre-auth key per node, in
# /enroll/<node>.key (0600). Keys are never printed.
set -eu
umask 077
hs() { headscale -c /etc/headscale/config.yaml "$@"; }
user=tsflipper-smoke
i=0
until hs health >/dev/null 2>&1; do
  i=$((i + 1)); [ "$i" -le 100 ] || { echo "enroll: headscale not healthy" >&2; exit 1; }
  sleep 0.2
done
hs users list -o json | jq -e --arg u "$user" '(. // [])[] | select(.name == $u)' >/dev/null \
  || hs users create "$user" >/dev/null
id="$(hs users list -o json | jq -r --arg u "$user" '.[] | select(.name == $u) | .id')"
for node in "$@"; do
  hs preauthkeys create --user "$id" --expiration 15m -o json | jq -r .key > "/enroll/$node.key.tmp"
  [ -s "/enroll/$node.key.tmp" ] || { echo "enroll: empty key for $node" >&2; exit 1; }
  mv "/enroll/$node.key.tmp" "/enroll/$node.key"
  echo "enroll: wrote a pre-auth key for $node"
done
