# TypeSpec -> OpenAPI for this contract, entirely in Docker: the host needs no
# Node or npm. Run from this folder:
#
#   make          compile *.tsp to openapi/tailscale-localapi.openapi.yaml
#   make check    fail if the committed OpenAPI is stale
#   make lock     refresh package-lock.json after editing package.json
#   make clean    remove the image
#
# Files are written as your user. The compile step has no network.

IMAGE      ?= tsflipper-typespec:local
NODE_IMAGE := node:24.22.3-trixie-slim@sha256:4d00acb4bcc42c454c4eb801526f7ad7f772ea3bd4fd168c5cc2e384abcbb9d4
USER_ID    := $(shell id -u):$(shell id -g)
RUN        := docker run --rm --network none --user $(USER_ID) -v "$(CURDIR):/contract" $(IMAGE)

.PHONY: openapi check image lock clean
.DEFAULT_GOAL := openapi

openapi: image
	$(RUN) compile

check: image
	$(RUN) check

image:
	docker build --quiet --tag $(IMAGE) . >/dev/null

lock:
	docker run --rm --user $(USER_ID) -e HOME=/tmp -e npm_config_cache=/tmp/npm \
	  -v "$(CURDIR):/contract" -w /contract $(NODE_IMAGE) \
	  npm install --package-lock-only --no-audit --no-fund

clean:
	-docker image rm $(IMAGE)
