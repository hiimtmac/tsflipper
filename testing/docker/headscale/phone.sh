#!/bin/sh
# Plays the people the app depends on, through files in /handoff:
#   url             the phone: approve the sign-in URL the test "scanned"
#   approve-routes  the tailnet admin: approve the named node's advertised routes
set -eu
hs() { headscale -c /etc/headscale/config.yaml "$@"; }
chmod 1777 /handoff
rm -f /handoff/url /handoff/approved /handoff/approve-routes /handoff/routes-approved
echo "phone: waiting for a sign-in URL"
while :; do
  if [ -s /handoff/url ]; then
    url="$(cat /handoff/url)"; rm -f /handoff/url
    id="${url##*/}"
    if hs auth register --auth-id "$id" --user tsflipper-smoke >/dev/null; then
      echo "phone: approved a sign-in"
      touch /handoff/approved
    else
      echo "phone: could not approve the sign-in" >&2
    fi
  fi
  if [ -s /handoff/approve-routes ]; then
    name="$(cat /handoff/approve-routes)"; rm -f /handoff/approve-routes
    id="$(hs nodes list -o json | jq -r --arg n "$name" '.[] | select(.given_name == $n or .name == $n) | .id' | head -1)"
    if [ -n "$id" ] && hs nodes approve-routes -i "$id" -r 0.0.0.0/0,::/0 >/dev/null; then
      echo "phone: approved exit routes for $name"
      touch /handoff/routes-approved
    else
      echo "phone: could not approve routes for $name" >&2
    fi
  fi
  sleep 0.5
done
