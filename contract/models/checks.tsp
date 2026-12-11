import "@typespec/http";

using Http;

namespace TailscaleLocal;

/** GET /check-ip-forwarding: why routing for others (an exit node) would not
 * work here, or empty when it would.
 */
model IpForwardingCheck {
  Warning?: string;
}
