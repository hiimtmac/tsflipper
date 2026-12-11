import "@typespec/http";

using Http;

namespace TailscaleLocal;

/** Subset of ipn.Prefs: the on/off settings the app shows. The daemon always
 * encodes these bools (no omitempty).
 */
model Prefs {
  /** Connect to the tailnet (`tailscale up` / `down`). */
  WantRunning?: boolean;

  /** Use the tailnet's DNS settings (`tailscale set --accept-dns`). */
  CorpDNS?: boolean;

  /** Accept subnet routes other nodes advertise (`tailscale set --accept-routes`). */
  RouteAll?: boolean;

  /** While using an exit node, still reach the local network
   * (`tailscale set --exit-node-allow-lan-access`).
   */
  ExitNodeAllowLANAccess?: boolean;

  /** Routes this node advertises. It offers itself as an exit node when the list
   * holds both 0.0.0.0/0 and ::/0 (`--advertise-exit-node`). Go encodes an empty
   * list as null.
   */
  AdvertiseRoutes?: string[] | null;

  /** The local user allowed to change prefs without root (set with
   * `tailscale set --operator`). Read-only for the app; the setup step sets it.
   */
  OperatorUser?: string;
}

/** Subset of ipn.MaskedPrefs: an embedded Prefs plus one `<Field>Set` flag per
 * field. A PATCH changes only fields whose flag is true; every other preference is
 * left as it is. The app sends exactly one pair per PATCH, e.g.
 * {"CorpDNS": false, "CorpDNSSet": true}.
 */
model MaskedPrefs {
  WantRunning?: boolean;
  WantRunningSet?: boolean;
  CorpDNS?: boolean;
  CorpDNSSet?: boolean;
  RouteAll?: boolean;
  RouteAllSet?: boolean;
  ExitNodeAllowLANAccess?: boolean;
  ExitNodeAllowLANAccessSet?: boolean;

  /** Replaces the whole route list, so a change is read, edited and written back
   * (adding or removing only the two exit routes), as `tailscale set` does.
   */
  AdvertiseRoutes?: string[];
  AdvertiseRoutesSet?: boolean;
}
