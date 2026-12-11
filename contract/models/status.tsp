import "@typespec/http";

using Http;

namespace TailscaleLocal;

/** Subset of ipnstate.PeerStatus describing this node.
 * Go encodes nil slices and pointers as JSON null, so those fields are nullable.
 */
model PeerStatus {
  ID?: string;
  HostName?: string;
  DNSName?: string;
  TailscaleIPs?: string[] | null;
  Online?: boolean;

  /** This node can be used as an exit node: it advertises the exit routes and the
   * control server approved them. On Self, false while approval is pending.
   */
  ExitNodeOption?: boolean;
}

/** Subset of ipnstate.Status.
 * BackendState is a string from ipn.State: NoState, InUseOtherUser, NeedsLogin,
 * NeedsMachineAuth, Stopped, Starting, Running. It is deliberately not an enum so
 * that a newer daemon's new state still decodes.
 */
model Status {
  Version?: string;
  BackendState?: string;

  /** While signing in: the control server's URL to approve this device at. Empty
   * otherwise. Sensitive: whoever opens it first can attach the device to their
   * account, so show it (as a QR code) but never log it.
   */
  AuthURL?: string;

  TailscaleIPs?: string[] | null;
  Self?: PeerStatus | null;
  Health?: string[] | null;
}
