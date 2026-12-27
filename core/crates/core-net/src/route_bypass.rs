use std::collections::HashSet;
use std::net::Ipv4Addr;

use crate::adapter::{AdapterInfo, AdapterSettings, select_primary_physical, select_primary_wireguard};
use crate::route_diag::RoutePurpose;

#[derive(Clone, Debug)]
pub struct WgPeerConfig {
    pub name: String,
    pub tunnel_ip: String,
    pub endpoint_host: String,
    pub endpoint_port: u16,
}

#[derive(Clone, Debug)]
pub struct DesiredRouteEntry {
    pub destination_ip: String,
    pub prefix_len: u8,
    pub next_hop: String,
    pub interface_index: u32,
    pub interface_name: String,
    pub metric: u32,
    pub purpose: RoutePurpose,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct RouteBypassPlan {
    pub desired_routes: Vec<DesiredRouteEntry>,
    pub warnings: Vec<String>,
    pub exclude_cidrs: Vec<String>,
    pub sing_box_exclude_json: String,
}

/// Returns true if `ip` is a usable underlay WireGuard peer endpoint (rejects FakeIP 198.18.0.0/15,
/// loopback, unspecified, multicast).
pub fn is_usable_underlay_ipv4(ip: Ipv4Addr) -> bool {
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() || ip.is_broadcast() {
        return false;
    }
    let octets = ip.octets();
    // Reject sing-box / Clash FakeIP range 198.18.0.0/15
    if octets[0] == 198 && (octets[1] == 18 || octets[1] == 19) {
        return false;
    }
    true
}

/// Parses standard WireGuard `.conf` `[Peer]` sections to extract peer endpoints and tunnel IPs.
pub fn parse_peers_from_wg_conf(conf_text: &str) -> Vec<WgPeerConfig> {
    let mut peers = Vec::new();
    let mut in_peer = false;
    let mut comment_name: Option<String> = None;
    let mut endpoint: Option<String> = None;
    let mut allowed_ips: Option<String> = None;

    let flush = |in_peer: bool,
                 comment: &mut Option<String>,
                 ep: &mut Option<String>,
                 allowed: &mut Option<String>,
                 out: &mut Vec<WgPeerConfig>| {
        if !in_peer {
            return;
        }
        if ep.is_some() || allowed.is_some() {
            let (host, port) = split_host_port(ep.as_deref().unwrap_or(""));
            let tunnel_ip = extract_first_tunnel_ip(allowed.as_deref().unwrap_or(""));
            let name = comment
                .take()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if !tunnel_ip.is_empty() {
                        format!("WG-{tunnel_ip}")
                    } else {
                        host.clone()
                    }
                });
            out.push(WgPeerConfig {
                name,
                tunnel_ip,
                endpoint_host: host,
                endpoint_port: port,
            });
        }
        *comment = None;
        *ep = None;
        *allowed = None;
    };

    for raw in conf_text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix('#') {
            let trimmed = rest.trim();
            if !trimmed.is_empty() && trimmed.chars().count() <= 40 {
                comment_name = Some(trimmed.to_string());
            }
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            flush(in_peer, &mut comment_name, &mut endpoint, &mut allowed_ips, &mut peers);
            in_peer = line.eq_ignore_ascii_case("[Peer]");
            continue;
        }
        if !in_peer {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if key.eq_ignore_ascii_case("Endpoint") {
                endpoint = Some(val.to_string());
            } else if key.eq_ignore_ascii_case("AllowedIPs") {
                allowed_ips = Some(val.to_string());
            }
        }
    }
    flush(in_peer, &mut comment_name, &mut endpoint, &mut allowed_ips, &mut peers);
    peers
}

/// Builds a `sing-box` `route_exclude_address` snippet + desired bypass routes for WireGuard & LAN.
pub fn build_route_bypass_plan(
    adapters: &[AdapterInfo],
    wg_cidrs: &[String],
    peer_endpoint_ips: &[(String, Ipv4Addr)],
) -> RouteBypassPlan {
    let mut warnings = Vec::new();
    let mut desired = Vec::new();
    let mut seen_dest = HashSet::new();
    let mut exclude_set = HashSet::new();
    let mut exclude_cidrs = Vec::new();

    let mut add_exclude = |cidr: String| {
        if exclude_set.insert(cidr.clone()) {
            exclude_cidrs.push(cidr);
        }
    };

    for cidr in wg_cidrs {
        if !cidr.trim().is_empty() {
            add_exclude(cidr.trim().to_string());
        }
    }
    add_exclude("192.168.0.0/16".into());

    let default_settings = AdapterSettings::default();
    let physical = select_primary_physical(adapters, &default_settings);
    let wg = select_primary_wireguard(adapters, &default_settings);

    if physical.is_none() {
        warnings.push("No online physical LAN adapter found for outer WireGuard bypass routes.".into());
    }

    for (label, ip) in peer_endpoint_ips {
        if !is_usable_underlay_ipv4(*ip) {
            warnings.push(format!("[{label}] Skipping invalid/FakeIP endpoint {ip}."));
            continue;
        }
        let cidr32 = format!("{ip}/32");
        add_exclude(cidr32.clone());
        if let Some(nic) = physical
            && let Some(gw) = nic.gateway
            && seen_dest.insert(cidr32)
        {
            desired.push(DesiredRouteEntry {
                destination_ip: ip.to_string(),
                prefix_len: 32,
                next_hop: gw.to_string(),
                interface_index: nic.interface_index,
                interface_name: nic.name.clone(),
                metric: 5,
                purpose: RoutePurpose::WgUnderlayEndpoint,
                label: format!("{label} (WG outer)"),
            });
        }
    }

    if let Some(wg_nic) = wg {
        for raw in wg_cidrs {
            let trimmed = raw.trim();
            if let Some((net, pfx_s)) = trimmed.split_once('/')
                && let Ok(pfx) = pfx_s.parse::<u8>()
                && seen_dest.insert(trimmed.to_string())
            {
                desired.push(DesiredRouteEntry {
                    destination_ip: net.to_string(),
                    prefix_len: pfx,
                    next_hop: "0.0.0.0".into(),
                    interface_index: wg_nic.interface_index,
                    interface_name: wg_nic.name.clone(),
                    metric: 5,
                    purpose: RoutePurpose::WgOverlaySubnet,
                    label: format!("WG subnet ({trimmed})"),
                });
            }
        }
    }

    let mut json_list = String::from("[");
    for (i, cidr) in exclude_cidrs.iter().enumerate() {
        if i > 0 {
            json_list.push_str(", ");
        }
        json_list.push('"');
        for ch in cidr.chars() {
            if ch == '"' || ch == '\\' {
                json_list.push('\\');
            }
            json_list.push(ch);
        }
        json_list.push('"');
    }
    json_list.push(']');
    let sing_box_exclude_json = format!(
        "// Put inside sing-box inbound with type=\"tun\":\n\"route_exclude_address\": {json_list}"
    );

    RouteBypassPlan {
        desired_routes: desired,
        warnings,
        exclude_cidrs,
        sing_box_exclude_json,
    }
}

fn split_host_port(raw: &str) -> (String, u16) {
    let trimmed = raw.trim();
    if let Some((h, p)) = trimmed.rsplit_once(':')
        && let Ok(port) = p.parse::<u16>()
        && !h.contains(':')
    {
        return (h.trim().to_string(), port);
    }
    (trimmed.to_string(), 51820)
}

fn extract_first_tunnel_ip(allowed_ips: &str) -> String {
    for part in allowed_ips.split(',') {
        let p = part.trim();
        if let Some((ip_s, pfx_s)) = p.split_once('/')
            && let Ok(pfx) = pfx_s.parse::<u8>()
            && (24..=32).contains(&pfx)
            && ip_s.parse::<Ipv4Addr>().is_ok()
        {
            return ip_s.to_string();
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wg_conf_and_rejects_fakeip() {
        let conf = r#"
# Home 7800X3D
[Peer]
PublicKey = abc=
AllowedIPs = 10.240.0.2/32
Endpoint = 203.0.113.10:51820
"#;
        let peers = parse_peers_from_wg_conf(conf);
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].name, "Home 7800X3D");
        assert_eq!(peers[0].tunnel_ip, "10.240.0.2");
        assert_eq!(peers[0].endpoint_host, "203.0.113.10");
        assert_eq!(peers[0].endpoint_port, 51820);

        assert!(!is_usable_underlay_ipv4(Ipv4Addr::new(198, 18, 0, 1)));
        assert!(is_usable_underlay_ipv4(Ipv4Addr::new(203, 0, 113, 10)));
    }
}
