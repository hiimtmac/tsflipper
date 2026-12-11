# Package the app as a flipctl bundle, dist/tailscale-aarch64.fap.AppImage, in
# Docker. Run from this folder:
#
#   make package     build (native on aarch64, cross elsewhere), check and pack
#   make check       list the packed bundle and assert its shape
#   make licenses    regenerate THIRD-PARTY-LICENSES.md after dependency changes
#   make clean       remove dist/, the build caches and the image
#
# Install on the device by copying the bundle to /home/user/Apps/ (docs/apps.md).

IMAGE   ?= tsflipper-packager:local
ROOT    := $(abspath $(CURDIR)/../..)
USER_ID := $(shell id -u):$(shell id -g)
VERSION ?= $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)$(shell git -C $(ROOT) describe --always --dirty 2>/dev/null | sed 's/^/+/')
# Reproducible builds: the commit time when this is a git checkout, else Cargo.lock's.
SOURCE_DATE_EPOCH ?= $(shell git -C $(ROOT) log -1 --format=%ct 2>/dev/null || stat -c %Y $(ROOT)/Cargo.lock)
RUN     := docker run --rm --user $(USER_ID) \
             -v "$(ROOT):/src:ro" -v "$(CURDIR):/app" \
             -v tsflipper-package-cargo:/cache/cargo -v tsflipper-package-target:/cache/target \
             -e VERSION="$(VERSION)" -e SOURCE_DATE_EPOCH="$(SOURCE_DATE_EPOCH)" $(IMAGE)

.PHONY: package check licenses image clean
.DEFAULT_GOAL := package

package: image
	$(RUN) package

check: image
	$(RUN) check

licenses: image
	$(RUN) licenses

image:
	docker build --quiet --tag $(IMAGE) packaging >/dev/null

clean:
	rm -rf dist
	-docker volume rm tsflipper-package-cargo tsflipper-package-target
	-docker image rm $(IMAGE)
