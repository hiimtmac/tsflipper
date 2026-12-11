# OpenAPI -> Rust with Progenitor. The build context is this folder only; the
# OpenAPI document and the crate are mounted at run time (see ../Makefile).
ARG RUST_IMAGE=rust:1.100.0-slim-trixie@sha256:3b199fd6db7d709274df56565b8f4003f9e30d7bfcff9d53148c86053b7855e2
FROM ${RUST_IMAGE}
# cargo-progenitor formats its output with unstable rustfmt options
# (wrap_comments, normalize_doc_attributes); a date-pinned nightly supplies only rustfmt.
RUN cargo install --locked cargo-progenitor --version 0.17.0 --root /opt/progenitor \
 && rustup toolchain install nightly-2026-11-20 --profile minimal --component rustfmt \
 && rm -rf /usr/local/cargo/registry /usr/local/cargo/git
ENV PATH=/opt/progenitor/bin:$PATH HOME=/tmp
COPY generate.sh /usr/local/bin/generate
ENTRYPOINT ["generate"]
CMD ["write"]
