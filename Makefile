# Convenience only: each step also runs on its own from its folder.
#   make          TypeSpec -> OpenAPI (contract/), then OpenAPI -> Rust (crates/tailscale-localapi/)
#   make check    fail if either generated file is stale

.PHONY: codegen check
codegen:
	$(MAKE) -C contract
	$(MAKE) -C crates/tailscale-localapi

check:
	$(MAKE) -C contract check
	$(MAKE) -C crates/tailscale-localapi check
