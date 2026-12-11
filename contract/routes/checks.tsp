import "@typespec/http";
import "../models/checks.tsp";

using Http;

namespace TailscaleLocal;

/** Whether IP forwarding is set up for this node to route for others (an exit
 * node). Read permission only.
 */
@get
@route("/check-ip-forwarding")
op checkIpForwarding(): IpForwardingCheck;
