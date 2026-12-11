import "@typespec/http";
import "@typespec/openapi3";
import "./routes/status.tsp";
import "./routes/prefs.tsp";
import "./routes/session.tsp";
import "./routes/checks.tsp";

using Http;

// Layout: models/ holds the data shapes, routes/ the operations. Every file
// declares this same namespace, so OpenAPI schema names carry no prefix (and the
// generated Rust type names stay stable).

/** App-owned, unofficial subset of the tailscaled LocalAPI used by the Flipper One
 * Tailscale app: backend status and the WantRunning preference only.
 *
 * Checked against tailscale v1.104.7 (ipn/localapi/localapi.go, ipn/prefs.go,
 * ipn/ipnstate/ipnstate.go). Response models only list fields the app reads; the
 * daemon sends many more and clients must ignore unknown fields.
 *
 * Transport: HTTP/1.1 over the tailscaled Unix-domain socket. The server URL's host
 * is a placeholder sent in the Host header and never resolved or dialled over TCP.
 */
@service(#{ title: "Flipper Tailscale LocalAPI subset" })
@server("http://local-tailscaled.sock", "HTTP over the local tailscaled Unix socket; never contact this hostname over TCP")
@route("/localapi/v0")
namespace TailscaleLocal;
