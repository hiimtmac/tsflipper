# TypeSpec compiler for this contract, so the host needs no Node or npm.
# The build context is this folder only. Node is pinned by digest, the TypeSpec
# packages by package-lock.json.
ARG NODE_IMAGE=node:24.22.3-trixie-slim@sha256:4d00acb4bcc42c454c4eb801526f7ad7f772ea3bd4fd168c5cc2e384abcbb9d4
FROM ${NODE_IMAGE}
WORKDIR /opt/typespec
COPY package.json package-lock.json ./
RUN npm ci --no-audit --no-fund && npm cache clean --force
COPY scripts/typespec.sh /usr/local/bin/typespec
WORKDIR /contract
ENTRYPOINT ["typespec"]
CMD ["compile"]
