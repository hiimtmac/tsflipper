# One-shot enrollment against the disposable Headscale: the headscale CLI from
# the pinned image, plus a shell and jq (the headscale image is distroless).
ARG TAILSCALE_IMAGE=tailscale/tailscale:v1.104.7@sha256:72c1e19e0aedca96b8533bbb0b4368564410ff20b17e53b804eb6c1f04a31be4
ARG HEADSCALE_IMAGE=headscale/headscale:0.29.7@sha256:11f81665e842809db9fe3006a38c56a66e968baa5abd4bac498e86445572b970
FROM ${HEADSCALE_IMAGE} AS headscale
FROM ${TAILSCALE_IMAGE}
RUN apk add --no-cache jq=~1
COPY --from=headscale /ko-app/headscale /usr/local/bin/headscale
COPY enroll.sh /usr/local/bin/enroll
COPY phone.sh /usr/local/bin/phone
ENTRYPOINT ["/usr/local/bin/enroll"]
