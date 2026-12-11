#!/bin/sh
# Runs inside the contract image, with this folder mounted at /contract.
#   compile   *.tsp -> openapi/tailscale-localapi.openapi.yaml
#   check     fail if openapi/ does not match the TypeSpec
set -eu
mode="${1:-compile}"
out=openapi/tailscale-localapi.openapi.yaml

# Compile a copy of the sources beside the image's pinned node_modules, so the
# mounted folder only supplies sources and receives the one output file.
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
tar -C /contract --exclude=./node_modules --exclude=./openapi --exclude=./tsp-output -cf - . | tar -C "$work" -xf -
ln -s /opt/typespec/node_modules "$work/node_modules"
(cd "$work" && /opt/typespec/node_modules/.bin/tsp compile . --warn-as-error --output-dir "$work/tsp-output")
built="$work/tsp-output/tailscale-localapi.openapi.yaml"

case "$mode" in
  compile)
    mkdir -p "/contract/$(dirname "$out")"
    cp "$built" "/contract/$out"
    echo "typespec: wrote $out"
    ;;
  check)
    if diff -u "/contract/$out" "$built"; then
      echo "typespec: $out is up to date"
    else
      echo "typespec: $out is stale; run: make" >&2
      exit 1
    fi
    ;;
  *) echo "usage: typespec compile|check" >&2; exit 2 ;;
esac
