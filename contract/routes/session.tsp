import "@typespec/http";

using Http;

namespace TailscaleLocal;

/** Start an interactive login. tailscaled asks the control server for a URL and
 * reports it as Status.AuthURL; the device is signed in once someone approves it
 * there. Needs LocalAPI write permission (403 otherwise).
 */
@post
@route("/login-interactive")
op loginInteractive(): NoContentResponse;

/** Sign this device out of the tailnet. Needs LocalAPI write permission. */
@post
@route("/logout")
op logout(): NoContentResponse;
