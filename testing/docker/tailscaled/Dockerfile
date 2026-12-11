# tailscaled in userspace-networking mode: no /dev/net/tun, no privileges.
ARG TAILSCALE_IMAGE=tailscale/tailscale:v1.104.7@sha256:72c1e19e0aedca96b8533bbb0b4368564410ff20b17e53b804eb6c1f04a31be4
FROM ${TAILSCALE_IMAGE}
# The operator must exist here too: tailscaled maps the operator *name* to a uid
# with its own /etc/passwd, and compares it with the peer uid from SO_PEERCRED.
# curl, jq: the entrypoint points a signed-out node at a control server over the LocalAPI.
RUN apk add --no-cache curl jq
RUN addgroup -g 10001 flipper && adduser -D -H -u 10001 -G flipper -s /sbin/nologin flipper
COPY entrypoint.sh /usr/local/bin/tailscaled-entrypoint
ENTRYPOINT ["/usr/local/bin/tailscaled-entrypoint"]
