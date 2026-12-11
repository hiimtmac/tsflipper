import "@typespec/http";
import "../models/prefs.tsp";
import "../models/errors.tsp";

using Http;

namespace TailscaleLocal;

@get
@route("/prefs")
op getPrefs(): Prefs;

/** Requires LocalAPI write permission (root, the daemon's own uid, or the
 * configured operator). Without it tailscaled answers 403 with a text/plain body,
 * which clients see as an unexpected response.
 */
@patch
@route("/prefs")
op editPrefs(@body changes: MaskedPrefs): Prefs | ApiError;
