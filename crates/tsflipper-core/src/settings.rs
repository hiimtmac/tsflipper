//! The on/off preferences the app can change. Most are one bool in ipn.Prefs with
//! a matching `<Field>Set` flag in ipn.MaskedPrefs, so a change is always
//! `{"<Field>": value, "<Field>Set": true}` and nothing else.
//!
//! "Run as exit node" is the exception: it is the two default routes in
//! Prefs.AdvertiseRoutes, so a change rewrites that list with only those two
//! added or removed, keeping any subnet routes as they are.

use tailscale_localapi::types;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Setting {
    /// Prefs.WantRunning: connect to the tailnet.
    WantRunning,
    /// Prefs.CorpDNS: use the tailnet's DNS settings (`--accept-dns`).
    CorpDns,
    /// Prefs.RouteAll: accept advertised subnet routes (`--accept-routes`).
    RouteAll,
    /// Prefs.ExitNodeAllowLANAccess: keep the local network reachable while using
    /// an exit node (`--exit-node-allow-lan-access`).
    ExitNodeAllowLanAccess,
    /// 0.0.0.0/0 and ::/0 in Prefs.AdvertiseRoutes: offer this device as an exit
    /// node (`--advertise-exit-node`). Takes effect once the tailnet approves it.
    AdvertiseExitNode,
}

/// The routes that make a node an exit node.
pub const EXIT_ROUTES: [&str; 2] = ["0.0.0.0/0", "::/0"];

impl Setting {
    /// Every setting, in screen order.
    pub const ALL: [Setting; 5] = [
        Setting::WantRunning,
        Setting::CorpDns,
        Setting::RouteAll,
        Setting::ExitNodeAllowLanAccess,
        Setting::AdvertiseExitNode,
    ];

    /// The daemon's JSON field name.
    pub fn field(self) -> &'static str {
        match self {
            Setting::WantRunning => "WantRunning",
            Setting::CorpDns => "CorpDNS",
            Setting::RouteAll => "RouteAll",
            Setting::ExitNodeAllowLanAccess => "ExitNodeAllowLANAccess",
            Setting::AdvertiseExitNode => "AdvertiseRoutes",
        }
    }

    /// What the panel calls it.
    pub fn label(self) -> &'static str {
        match self {
            Setting::WantRunning => "Run Tailscale",
            Setting::CorpDns => "Tailscale DNS",
            Setting::RouteAll => "Tailnet subnets",
            Setting::ExitNodeAllowLanAccess => "Local network",
            Setting::AdvertiseExitNode => "Run as exit node",
        }
    }

    /// The MaskedPrefs that changes this setting and nothing else. `current` is
    /// what the daemon has now: an exit-node change keeps its other routes.
    pub fn mask(self, value: bool, current: &Values) -> types::MaskedPrefs {
        let mut m = types::MaskedPrefs::default();
        match self {
            Setting::WantRunning => (m.want_running, m.want_running_set) = (Some(value), Some(true)),
            Setting::CorpDns => (m.corp_dns, m.corp_dns_set) = (Some(value), Some(true)),
            Setting::RouteAll => (m.route_all, m.route_all_set) = (Some(value), Some(true)),
            Setting::ExitNodeAllowLanAccess => {
                (m.exit_node_allow_lan_access, m.exit_node_allow_lan_access_set) = (Some(value), Some(true))
            }
            Setting::AdvertiseExitNode => {
                let mut routes: Vec<String> =
                    current.routes.iter().filter(|r| !EXIT_ROUTES.contains(&r.as_str())).cloned().collect();
                if value {
                    routes.extend(EXIT_ROUTES.iter().map(|r| r.to_string()));
                }
                // An empty list is left out of the JSON; with the Set flag, tailscaled
                // reads that as "no routes".
                (m.advertise_routes, m.advertise_routes_set) = (routes, Some(true));
            }
        }
        m
    }
}

/// The values of every [`Setting`], as one prefs read reports them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Values {
    want_running: bool,
    corp_dns: bool,
    route_all: bool,
    lan_access: bool,
    /// Prefs.AdvertiseRoutes as the daemon has it.
    pub routes: Vec<String>,
}

impl Values {
    /// The first three settings; LAN access off; no advertised routes.
    pub fn new(want_running: bool, corp_dns: bool, route_all: bool) -> Self {
        Self { want_running, corp_dns, route_all, ..Self::default() }
    }

    pub fn get(&self, s: Setting) -> bool {
        match s {
            Setting::WantRunning => self.want_running,
            Setting::CorpDns => self.corp_dns,
            Setting::RouteAll => self.route_all,
            Setting::ExitNodeAllowLanAccess => self.lan_access,
            Setting::AdvertiseExitNode => self.advertises_exit_node(),
        }
    }

    pub fn set(&mut self, s: Setting, value: bool) {
        match s {
            Setting::WantRunning => self.want_running = value,
            Setting::CorpDns => self.corp_dns = value,
            Setting::RouteAll => self.route_all = value,
            Setting::ExitNodeAllowLanAccess => self.lan_access = value,
            Setting::AdvertiseExitNode => self.routes = Setting::AdvertiseExitNode.mask(value, self).advertise_routes,
        }
    }

    /// Both exit routes are advertised (ipn.Prefs.AdvertisesExitNode).
    pub fn advertises_exit_node(&self) -> bool {
        EXIT_ROUTES.iter().all(|e| self.routes.iter().any(|r| r == e))
    }

    pub fn with(mut self, s: Setting, value: bool) -> Self {
        self.set(s, value);
        self
    }

    /// From a prefs response. The daemon always encodes these bools, so a missing
    /// one is reported by name.
    pub fn from_prefs(p: &types::Prefs) -> Result<Self, &'static str> {
        Ok(Self {
            want_running: p.want_running.ok_or("WantRunning")?,
            corp_dns: p.corp_dns.ok_or("CorpDNS")?,
            route_all: p.route_all.ok_or("RouteAll")?,
            lan_access: p.exit_node_allow_lan_access.ok_or("ExitNodeAllowLANAccess")?,
            routes: p.advertise_routes.clone().unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_mask_carries_only_its_own_pair() {
        for s in Setting::ALL.into_iter().filter(|s| *s != Setting::AdvertiseExitNode) {
            for value in [true, false] {
                let json = serde_json::to_value(s.mask(value, &Values::default())).unwrap();
                let mut want = serde_json::Map::new();
                want.insert(s.field().into(), value.into());
                want.insert(format!("{}Set", s.field()), true.into());
                assert_eq!(json, serde_json::Value::Object(want), "{s:?}");
            }
        }
    }

    #[test]
    fn exit_node_mask_keeps_subnet_routes() {
        let subnet = Values { routes: vec!["192.168.1.0/24".into()], ..Values::default() };
        let on = serde_json::to_value(Setting::AdvertiseExitNode.mask(true, &subnet)).unwrap();
        assert_eq!(
            on,
            serde_json::json!({"AdvertiseRoutes": ["192.168.1.0/24", "0.0.0.0/0", "::/0"], "AdvertiseRoutesSet": true})
        );
        let both = Values { routes: vec!["::/0".into(), "192.168.1.0/24".into(), "0.0.0.0/0".into()], ..Values::default() };
        let off = serde_json::to_value(Setting::AdvertiseExitNode.mask(false, &both)).unwrap();
        assert_eq!(off, serde_json::json!({"AdvertiseRoutes": ["192.168.1.0/24"], "AdvertiseRoutesSet": true}));
        // Nothing left: the empty list is omitted, which tailscaled reads as none.
        let only = Values { routes: vec!["0.0.0.0/0".into(), "::/0".into()], ..Values::default() };
        let off = serde_json::to_value(Setting::AdvertiseExitNode.mask(false, &only)).unwrap();
        assert_eq!(off, serde_json::json!({"AdvertiseRoutesSet": true}));
        // Turning it on twice does not duplicate the routes.
        let again = Setting::AdvertiseExitNode.mask(true, &only);
        assert_eq!(again.advertise_routes, vec!["0.0.0.0/0", "::/0"]);
    }

    #[test]
    fn exit_node_needs_both_default_routes() {
        let prefs = |routes: Option<Vec<&str>>| types::Prefs {
            want_running: Some(true),
            corp_dns: Some(true),
            route_all: Some(false),
            exit_node_allow_lan_access: Some(false),
            advertise_routes: routes.map(|r| r.into_iter().map(String::from).collect()),
            operator_user: None,
        };
        let exit = |r| Values::from_prefs(&prefs(r)).unwrap().advertises_exit_node();
        assert!(!exit(None), "null: no routes");
        assert!(!exit(Some(vec!["0.0.0.0/0"])));
        assert!(!exit(Some(vec!["192.168.1.0/24"])));
        assert!(exit(Some(vec!["192.168.1.0/24", "::/0", "0.0.0.0/0"])));
    }

    #[test]
    fn values_round_trip() {
        let mut v = Values::new(true, false, true);
        assert!(v.get(Setting::WantRunning) && !v.get(Setting::CorpDns) && v.get(Setting::RouteAll));
        v.set(Setting::CorpDns, true);
        assert!(v.get(Setting::CorpDns));
    }
}
