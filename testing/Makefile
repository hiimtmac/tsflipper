# Tests, previews and the pseudo device, all in Docker. Run from this folder.
#
#   make test               fake-socket tests (cargo test with in-process fake daemons)
#   make itest              real tailscaled, never logged in: reads, writes, permissions
#   make smoke              signed-in smoke test against a disposable Headscale
#   make smoke-tailnet      the same against a real tailnet (needs TS_AUTHKEY_FILE; unverified)
#   make setup-test         the app's one-time setup on a fresh Debian (installs from pkgs.tailscale.com)
#   make all                test + itest + smoke + setup-test
#
#   make preview-fake       app + fake daemon in the browser: http://localhost:6080
#   make preview-fake SCENARIO=deny-writes     pick a fake scenario (make scenarios)
#   make preview-real       app + disposable real tailscaled:   http://localhost:6081
#   make preview-signed-in  app + Headscale-enrolled node:      http://localhost:6082
#   make preview-package    the packaged .fap.AppImage + fake:  http://localhost:6083
#   make screenshot [PREVIEW=fake|real|signed-in|package]   PNG of a running preview
#
#   make build              build every image
#   make cargo ARGS="update -w"   cargo with the source writable (as your user)
#   make down               stop everything
#   make clean              stop everything and delete all state (sockets, keys, caches)

COMPOSE  := docker compose
SCENARIO ?= running
PREVIEW  ?= fake
PORT_fake := 6080
PORT_real := 6081
PORT_signed-in := 6082
PORT_package := 6083
URL = http://localhost:$(PORT_$(1))/vnc.html?autoconnect=1&resize=scale

.PHONY: test itest smoke smoke-tailnet setup-test all build scenarios cargo down clean screenshot \
        preview-fake preview-real preview-signed-in preview-package
.DEFAULT_GOAL := test

test:
	$(COMPOSE) run --rm test

itest:
	$(COMPOSE) run --rm itest

# A fresh control plane and nodes every run: Headscale keeps its nodes in memory
# for as long as it runs, and a recreated node with an old name would collide.
SMOKE_STACK := headscale headscale-enroll ts-node ts-peer ts-login login-phone

smoke:
	$(COMPOSE) --profile smoke rm -sf $(SMOKE_STACK) >/dev/null 2>&1 || true
	$(COMPOSE) run --rm smoke

smoke-tailnet:
	@test -n "$(TS_AUTHKEY_FILE)" || { echo "set TS_AUTHKEY_FILE to a 0600 file holding a test-node auth key"; exit 2; }
	$(COMPOSE) --profile smoke rm -sf $(SMOKE_STACK) >/dev/null 2>&1 || true
	$(COMPOSE) -f compose.yaml -f compose.tailnet.yaml run --rm smoke

setup-test:
	$(COMPOSE) run --rm setup-test

all: test itest smoke setup-test

build:
	$(COMPOSE) --profile '*' build

scenarios:
	@$(COMPOSE) run --rm --no-deps fake --list

preview-fake:
	FAKE_SCENARIO=$(SCENARIO) $(COMPOSE) --profile preview-fake up -d --wait --force-recreate fake preview-fake
	@echo "open $(call URL,fake)   (scenario: $(SCENARIO))"

preview-real:
	$(COMPOSE) --profile preview-real up -d --wait
	@echo "open $(call URL,real)"

preview-signed-in:
	$(COMPOSE) --profile preview-signed-in up -d --wait
	@echo "open $(call URL,signed-in)"

preview-package:
	@test -n "$$(ls ../crates/tsflipper-app/dist/*.fap.AppImage 2>/dev/null)" \
	  || { echo "no package yet: run make -C ../crates/tsflipper-app package"; exit 2; }
	FAKE_SCENARIO=$(SCENARIO) $(COMPOSE) --profile preview-package up -d --wait --force-recreate fake preview-package
	@echo "open $(call URL,package)   (the packaged AppImage, scenario: $(SCENARIO))"

screenshot:
	$(COMPOSE) --profile preview-$(PREVIEW) exec -T preview-$(PREVIEW) grim - > preview-$(PREVIEW).png
	@echo "wrote preview-$(PREVIEW).png"

cargo:
	$(COMPOSE) run --rm cargo $(ARGS)

down:
	$(COMPOSE) --profile '*' down

clean:
	$(COMPOSE) --profile '*' down -v
