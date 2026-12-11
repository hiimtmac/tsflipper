# OpenAPI -> Rust for this crate, entirely in Docker. Input is the contract's
# committed OpenAPI document; only src/lib.rs is generated. Run from this folder:
#
#   make          regenerate src/lib.rs
#   make check    fail if src/lib.rs is stale
#   make clean    remove the image
#
# Regenerate the OpenAPI first if the TypeSpec changed: make -C ../../contract

IMAGE   ?= tsflipper-progenitor:local
OPENAPI ?= $(abspath $(CURDIR)/../../contract/openapi)
USER_ID := $(shell id -u):$(shell id -g)
RUN     := docker run --rm --network none --user $(USER_ID) \
             -v "$(OPENAPI):/openapi:ro" -v "$(CURDIR):/crate" $(IMAGE)

.PHONY: generate check image clean
.DEFAULT_GOAL := generate

generate: image
	$(RUN) write

check: image
	$(RUN) check

image:
	docker build --quiet --tag $(IMAGE) codegen >/dev/null

clean:
	-docker image rm $(IMAGE)
