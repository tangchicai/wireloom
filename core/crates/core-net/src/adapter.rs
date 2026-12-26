use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;
use std::sync::OnceLock;

use ipnet::Ipv4Net;
use regex::Regex;
use wireloom_proto::ipc::v1 as ipc;

/// Overhead for WireLoom media packets: 12B media header + 16B ChaCha20-Poly1305 AEAD tag.
pub const MEDIA_FRAME_OVERHEAD_BYTES: u32 = 28;
pub const DEFAULT_WIREGUARD_MTU: u32 = 1408;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AdapterKind {
    ProxyTun,
    WireGuardTun,
    PhysicalLan,
    VirtualBridge,
    Loopback,
    Other,
}

impl AdapterKind {
    pub fn to_proto(self) -> ipc::AdapterKind {
        match self {
            Self::ProxyTun => ipc::AdapterKind::ProxyTun,
            Self::WireGuardTun => ipc::AdapterKind::WireguardTun,
            Self::PhysicalLan => ipc::AdapterKind::PhysicalLan,
            Self::VirtualBridge => ipc::AdapterKind::VirtualBridge,
            Self::Loopback => ipc::AdapterKind::Loopback,
            Self::Other => ipc::AdapterKind::Other,
        }
    }

    pub fn from_proto_i32(v: i32) -> Option<Self> {
        match ipc::AdapterKind::try_from(v).ok()? {
            ipc::AdapterKind::ProxyTun => Some(Self::ProxyTun),
            ipc::AdapterKind::WireguardTun => Some(Self::WireGuardTun),
            ipc::AdapterKind::PhysicalLan => Some(Self::PhysicalLan),
            ipc::AdapterKind::VirtualBridge => Some(Self::VirtualBridge),
            ipc::AdapterKind::Loopback => Some(Self::Loopback),
            ipc::AdapterKind::Other => Some(Self::Other),
            ipc::AdapterKind::Unspecified => None,
        }
    }

    fn sort_order(self) -> u8 {
        match self {
            Self::WireGuardTun => 0,
            Self::PhysicalLan => 1,
            Self::ProxyTun => 2,
            Self::Loopback => 3,
            Self::VirtualBridge => 4,
            Self::Other => 5,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawInterfaceType {
    Loopback,
    Ethernet,
    Wireless,
    Tunnel,
    Unknown,
}

/// Platform-agnostic raw interface snapshot for deterministic classification & testing.
#[derive(Clone, Debug)]
pub struct RawAdapterSnapshot {
    pub id: String,
    pub name: String,
    pub description: String,
    pub interface_type: RawInterfaceType,
    pub is_up: bool,
    pub interface_index: u32,
    pub ipv4_address: Ipv4Addr,
    pub prefix_len: u8,
    pub gateway: Option<Ipv4Addr>,
    pub mtu: u32,
}

#[derive(Clone, Debug)]
pub struct AdapterInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub kind: AdapterKind,
    pub is_role_overridden: bool,
    pub is_up: bool,
    pub interface_index: u32,
    pub ipv4_address: Ipv4Addr,
    pub prefix_len: u8,
    pub gateway: Option<Ipv4Addr>,
    pub mtu: u32,
    pub raw_interface_type: RawInterfaceType,
}

impl AdapterInfo {
    pub fn effective_mtu(&self, override_mtu: Option<u32>) -> u32 {
        if let Some(m) = override_mtu.filter(|&v| (576..=65535).contains(&v)) {
            return m;
        }
        if self.kind == AdapterKind::Loopback {
            return if (576..=65535).contains(&self.mtu) {
                self.mtu
            } else {
                65535
            };
        }
        if (576..=65535).contains(&self.mtu) {
            self.mtu
        } else if self.kind == AdapterKind::WireGuardTun {
            DEFAULT_WIREGUARD_MTU
        } else {
            1500
        }
    }

    pub fn derived_media_payload_bytes(&self, override_mtu: Option<u32>) -> u32 {
        derive_media_payload_bytes(self.effective_mtu(override_mtu), false)
    }

    pub fn to_proto(
        &self,
        is_selected_bind: bool,
        override_mtu: Option<u32>,
    ) -> ipc::NetworkAdapterInfo {
        let eff_mtu = self.effective_mtu(override_mtu);
        ipc::NetworkAdapterInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            kind: self.kind.to_proto() as i32,
            is_role_overridden: self.is_role_overridden,
            is_up: self.is_up,
            interface_index: self.interface_index,
            ipv4_address: self.ipv4_address.to_string(),
            prefix_len: self.prefix_len as u32,
            gateway: self.gateway.map(|g| g.to_string()).unwrap_or_default(),
            mtu: eff_mtu,
            derived_media_payload_bytes: derive_media_payload_bytes(eff_mtu, false),
            is_selected_bind,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct AdapterSettings {
    pub wg_cidrs: Vec<String>,
    pub proxy_cidrs: Vec<String>,
    pub adapter_overrides: HashMap<String, AdapterKind>,
    pub preferred_wg_adapter: Option<String>,
    pub preferred_physical_adapter: Option<String>,
    pub selected_bind_ips: Vec<String>,
    pub mtu_override: Option<u32>,
}

/// Computes maximum non-fragmented UDP payload bytes for a given interface MTU.
/// For WireGuard MTU = 1408 over IPv4: 1408 - 20 (IPv4) - 8 (UDP) = 1380 bytes.
pub fn derive_udp_payload_bytes(interface_mtu: u32, is_ipv6: bool) -> u32 {
    let ip_udp_overhead = if is_ipv6 { 48 } else { 28 };
    interface_mtu.saturating_sub(ip_udp_overhead)
}

/// Computes maximum pure video/FEC payload after subtracting IP/UDP and WireLoom header+AEAD overhead.
/// For WireGuard MTU = 1408 over IPv4: 1408 - 28 - 28 = 1352 bytes.
pub fn derive_media_payload_bytes(interface_mtu: u32, is_ipv6: bool) -> u32 {
    derive_udp_payload_bytes(interface_mtu, is_ipv6).saturating_sub(MEDIA_FRAME_OVERHEAD_BYTES)
}

/// Returns true for RFC 2544 benchmark range 198.18.0.0/15 used by sing-box/Clash FakeIP.
pub fn is_fake_ip(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 198 && (b == 18 || b == 19)
}

pub fn is_link_local(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 169 && b == 254
}

pub fn is_usable_endpoint_ipv4(ip: Ipv4Addr) -> bool {
    !ip.is_unspecified()
        && !ip.is_broadcast()
        && !ip.is_multicast()
        && !is_fake_ip(ip)
        && !is_link_local(ip)
}

fn proxy_tun_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(sing[-_ ]?box|sing[-_ ]?tun|tun[-_ ]?sb|mihomo|clash|meta\b|nekobox|flclash|v2ray|xray|shadowrocket|hiddify|surge|loon|quantumult|utun[-_ ]?proxy)")
            .expect("valid proxy tun regex")
    })
}

fn wireguard_name_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(wireguard|\bwg\d*\b|amneziawg|wgcf)").expect("valid wg regex")
    })
}

fn generic_tun_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(wintun|\btun\d*\b|\butun\d*\b|\btap\b|tunnel)")
            .expect("valid generic tun regex")
    })
}

fn virtual_bridge_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(vethernet|hyper-v|wsl|vmware|vmnet|virtualbox|vbox|docker|\bveth|\bbr-|virbr|podman|radmin|hamachi|zerotier|npcap|loopback adapter)")
            .expect("valid virtual bridge regex")
    })
}

fn physical_name_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^(wlan|swlan|wifi|wlp|eth|enp|eno|ens|enx|rmnet|ccmni|usb)\w*$")
            .expect("valid physical name regex")
    })
}

pub fn classify_adapters(
    snapshots: &[RawAdapterSnapshot],
    settings: &AdapterSettings,
) -> Vec<AdapterInfo> {
    let wg_cidrs = parse_cidrs(&settings.wg_cidrs);
    let proxy_cidrs = parse_cidrs(&settings.proxy_cidrs);

    let mut result: Vec<AdapterInfo> = snapshots
        .iter()
        .map(|raw| {
            let (kind, overridden) =
                classify_single(raw, &settings.adapter_overrides, &wg_cidrs, &proxy_cidrs);
            AdapterInfo {
                id: raw.id.clone(),
                name: raw.name.clone(),
                description: raw.description.clone(),
                kind,
                is_role_overridden: overridden,
                is_up: raw.is_up,
                interface_index: raw.interface_index,
                ipv4_address: raw.ipv4_address,
                prefix_len: raw.prefix_len,
                gateway: raw.gateway,
                mtu: raw.mtu,
                raw_interface_type: raw.interface_type,
            }
        })
        .collect();

    result.sort_by(|a, b| {
        a.kind
            .sort_order()
            .cmp(&b.kind.sort_order())
            .then_with(|| b.is_up.cmp(&a.is_up))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    result
}

pub fn classify_single(
    raw: &RawAdapterSnapshot,
    overrides: &HashMap<String, AdapterKind>,
    wg_cidrs: &[Ipv4Net],
    proxy_cidrs: &[Ipv4Net],
) -> (AdapterKind, bool) {
    if raw.interface_type == RawInterfaceType::Loopback || raw.ipv4_address.is_loopback() {
        return (AdapterKind::Loopback, false);
    }

    if let Some(&manual) = overrides.get(&raw.id).or_else(|| overrides.get(&raw.name)) {
        return (manual, true);
    }

    let combined = format!("{} {}", raw.name, raw.description);
    let is_tunnel_type = raw.interface_type == RawInterfaceType::Tunnel;

    // 1. Proxy TUN detection has highest priority (sing-box / Clash / FakeIP / configured proxy CIDR)
    if proxy_tun_regex().is_match(&combined)
        || matches_any_cidr(raw.ipv4_address, proxy_cidrs)
        || is_fake_ip(raw.ipv4_address)
    {
        return (AdapterKind::ProxyTun, false);
    }

    // 2. WireGuard TUN detection (interface name or configured WG subnet)
    if wireguard_name_regex().is_match(&combined) || matches_any_cidr(raw.ipv4_address, wg_cidrs) {
        return (AdapterKind::WireGuardTun, false);
    }

    // 3. Virtual bridges (WSL / Hyper-V / Docker / VMware)
    if virtual_bridge_regex().is_match(&combined) {
        return (AdapterKind::VirtualBridge, false);
    }

    // 4. Generic TUN/Wintun: point-to-point /30 or /32 on 172.x without WG name strongly indicates proxy TUN
    if is_tunnel_type || generic_tun_regex().is_match(&combined) {
        let octets = raw.ipv4_address.octets();
        if raw.prefix_len >= 30 && octets[0] == 172 {
            return (AdapterKind::ProxyTun, false);
        }
        return (AdapterKind::WireGuardTun, false);
    }

    // 5. Real physical Ethernet / Wi-Fi / Android wireless adapters
    if matches!(
        raw.interface_type,
        RawInterfaceType::Ethernet | RawInterfaceType::Wireless
    ) || (raw.interface_type == RawInterfaceType::Unknown
        && physical_name_regex().is_match(&raw.name))
    {
        if is_link_local(raw.ipv4_address) {
            return (AdapterKind::Other, false);
        }
        return (AdapterKind::PhysicalLan, false);
    }

    (AdapterKind::Other, false)
}

pub fn select_primary_wireguard<'a>(
    adapters: &'a [AdapterInfo],
    settings: &AdapterSettings,
) -> Option<&'a AdapterInfo> {
    if let Some(pref) = settings.preferred_wg_adapter.as_deref()
        && let Some(found) = adapters.iter().find(|a| {
            a.is_up
                && a.kind == AdapterKind::WireGuardTun
                && (a.id.eq_ignore_ascii_case(pref) || a.name.eq_ignore_ascii_case(pref))
        })
    {
        return Some(found);
    }
    adapters
        .iter()
        .find(|a| a.is_up && a.kind == AdapterKind::WireGuardTun)
}

pub fn select_primary_physical<'a>(
    adapters: &'a [AdapterInfo],
    settings: &AdapterSettings,
) -> Option<&'a AdapterInfo> {
    if let Some(pref) = settings.preferred_physical_adapter.as_deref()
        && let Some(found) = adapters.iter().find(|a| {
            a.is_up
                && a.kind == AdapterKind::PhysicalLan
                && (a.id.eq_ignore_ascii_case(pref) || a.name.eq_ignore_ascii_case(pref))
        })
    {
        return Some(found);
    }

    let mut best_with_gw: Option<&AdapterInfo> = None;
    let mut best_without_gw: Option<&AdapterInfo> = None;
    for a in adapters {
        if !a.is_up || a.kind != AdapterKind::PhysicalLan {
            continue;
        }
        if a.gateway.is_some() {
            match best_with_gw {
                None => best_with_gw = Some(a),
                Some(prev)
                    if prev.raw_interface_type == RawInterfaceType::Wireless
                        && a.raw_interface_type != RawInterfaceType::Wireless =>
                {
                    best_with_gw = Some(a);
                }
                _ => {}
            }
        } else if best_without_gw.is_none() {
            best_without_gw = Some(a);
        }
    }
    best_with_gw.or(best_without_gw)
}

/// Resolves safe bind targets, strictly excluding `ProxyTun` and `VirtualBridge`.
pub fn resolve_bind_targets(
    adapters: &[AdapterInfo],
    settings: &AdapterSettings,
    include_loopback: bool,
) -> Vec<AdapterInfo> {
    let manual_set: Option<HashSet<String>> = if settings.selected_bind_ips.is_empty() {
        None
    } else {
        Some(
            settings
                .selected_bind_ips
                .iter()
                .map(|s| s.trim().to_string())
                .collect(),
        )
    };

    let mut out = Vec::new();
    for a in adapters {
        if !a.is_up || a.kind == AdapterKind::ProxyTun {
            continue;
        }
        if a.kind == AdapterKind::Loopback {
            if include_loopback
                || manual_set
                    .as_ref()
                    .is_some_and(|m| m.contains(&a.ipv4_address.to_string()))
            {
                out.push(a.clone());
            }
            continue;
        }
        if let Some(m) = &manual_set {
            if m.contains(&a.ipv4_address.to_string()) {
                out.push(a.clone());
            }
        } else if matches!(a.kind, AdapterKind::WireGuardTun | AdapterKind::PhysicalLan) {
            out.push(a.clone());
        }
    }
    out
}

fn parse_cidrs(raw: &[String]) -> Vec<Ipv4Net> {
    raw.iter().filter_map(|s| s.trim().parse().ok()).collect()
}

fn matches_any_cidr(ip: Ipv4Addr, cidrs: &[Ipv4Net]) -> bool {
    cidrs.iter().any(|c| c.contains(&ip))
}

pub fn enumerate_system_adapters(settings: &AdapterSettings) -> Vec<AdapterInfo> {
    let raw = enumerate_raw_snapshots();
    classify_adapters(&raw, settings)
}

#[cfg(windows)]
fn enumerate_raw_snapshots() -> Vec<RawAdapterSnapshot> {
    use std::ffi::CStr;
    use std::ptr;
    use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_INCLUDE_PREFIX, GetAdaptersAddresses,
        IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211, IF_TYPE_PPP, IF_TYPE_PROP_VIRTUAL,
        IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

    let mut out = Vec::new();
    let flags = GAA_FLAG_INCLUDE_PREFIX | GAA_FLAG_INCLUDE_GATEWAYS;
    let mut buf_len: u32 = 16 * 1024;
    let mut buf = vec![0u8; buf_len as usize];

    for _ in 0..4 {
        // SAFETY: buffer is properly sized for `buf_len` bytes and aligned via Vec<u8> allocation.
        let ret = unsafe {
            GetAdaptersAddresses(
                AF_INET as u32,
                flags,
                ptr::null_mut(),
                buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
                &mut buf_len,
            )
        };
        if ret == ERROR_BUFFER_OVERFLOW {
            buf.resize(buf_len as usize, 0);
            continue;
        }
        if ret != NO_ERROR {
            return out;
        }

        // SAFETY: `GetAdaptersAddresses` succeeded and populated linked list inside `buf`.
        let mut curr = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !curr.is_null() {
            let adapter = unsafe { &*curr };
            let id = if adapter.AdapterName.is_null() {
                String::new()
            } else {
                unsafe { CStr::from_ptr(adapter.AdapterName as *const i8) }
                    .to_string_lossy()
                    .into_owned()
            };
            let name = unsafe { wide_ptr_to_string(adapter.FriendlyName) };
            let description = unsafe { wide_ptr_to_string(adapter.Description) };
            let is_up = adapter.OperStatus == IfOperStatusUp;
            let if_index = unsafe { adapter.Anonymous1.Anonymous.IfIndex };
            let mtu = adapter.Mtu;

            let interface_type = match adapter.IfType {
                IF_TYPE_SOFTWARE_LOOPBACK => RawInterfaceType::Loopback,
                IF_TYPE_ETHERNET_CSMACD => RawInterfaceType::Ethernet,
                IF_TYPE_IEEE80211 => RawInterfaceType::Wireless,
                IF_TYPE_TUNNEL | IF_TYPE_PPP | IF_TYPE_PROP_VIRTUAL => RawInterfaceType::Tunnel,
                _ => RawInterfaceType::Unknown,
            };

            let mut gateway = None;
            let mut gw_ptr = adapter.FirstGatewayAddress;
            while !gw_ptr.is_null() {
                let gw = unsafe { &*gw_ptr };
                if !gw.Address.lpSockaddr.is_null() {
                    let sa = unsafe { &*gw.Address.lpSockaddr };
                    if sa.sa_family == AF_INET {
                        let sin = unsafe { &*(gw.Address.lpSockaddr as *const SOCKADDR_IN) };
                        let ip = Ipv4Addr::from(u32::from_be(unsafe { sin.sin_addr.S_un.S_addr }));
                        if !ip.is_unspecified() {
                            gateway = Some(ip);
                            break;
                        }
                    }
                }
                gw_ptr = gw.Next;
            }

            let mut uni_ptr = adapter.FirstUnicastAddress;
            while !uni_ptr.is_null() {
                let uni = unsafe { &*uni_ptr };
                if !uni.Address.lpSockaddr.is_null() {
                    let sa = unsafe { &*uni.Address.lpSockaddr };
                    if sa.sa_family == AF_INET {
                        let sin = unsafe { &*(uni.Address.lpSockaddr as *const SOCKADDR_IN) };
                        let ip = Ipv4Addr::from(u32::from_be(unsafe { sin.sin_addr.S_un.S_addr }));
                        out.push(RawAdapterSnapshot {
                            id: id.clone(),
                            name: name.clone(),
                            description: description.clone(),
                            interface_type,
                            is_up,
                            interface_index: if_index,
                            ipv4_address: ip,
                            prefix_len: uni.OnLinkPrefixLength,
                            gateway,
                            mtu,
                        });
                    }
                }
                uni_ptr = uni.Next;
            }

            curr = adapter.Next;
        }
        break;
    }

    out
}

#[cfg(windows)]
unsafe fn wide_ptr_to_string(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while unsafe { *ptr.add(len) } != 0 {
        len += 1;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    String::from_utf16_lossy(slice)
}

#[cfg(unix)]
fn enumerate_raw_snapshots() -> Vec<RawAdapterSnapshot> {
    use std::ffi::CStr;
    use std::fs;
    use std::ptr;

    let mut out = Vec::new();
    let mut ifap: *mut libc::ifaddrs = ptr::null_mut();
    // SAFETY: standard POSIX getifaddrs call.
    if unsafe { libc::getifaddrs(&mut ifap) } != 0 {
        return out;
    }

    let mut curr = ifap;
    while !curr.is_null() {
        let ifa = unsafe { &*curr };
        if !ifa.ifa_addr.is_null() && !ifa.ifa_name.is_null() {
            let sa_family = unsafe { (*ifa.ifa_addr).sa_family } as i32;
            if sa_family == libc::AF_INET {
                let name = unsafe { CStr::from_ptr(ifa.ifa_name) }
                    .to_string_lossy()
                    .into_owned();
                let sin = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
                let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                let prefix_len = if !ifa.ifa_netmask.is_null() {
                    let nm = unsafe { &*(ifa.ifa_netmask as *const libc::sockaddr_in) };
                    u32::from_be(nm.sin_addr.s_addr).count_ones() as u8
                } else {
                    32
                };

                let flags = ifa.ifa_flags as i32;
                let is_loopback = (flags & libc::IFF_LOOPBACK) != 0;
                let is_p2p = (flags & libc::IFF_POINTOPOINT) != 0;
                let oper_up = (flags & libc::IFF_UP) != 0;

                // Read sysfs metadata on Linux (with Android 11+ unknown operstate fallback)
                let sys_base = format!("/sys/class/net/{name}");
                let mtu = fs::read_to_string(format!("{sys_base}/mtu"))
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok())
                    .unwrap_or(1500);
                let operstate = fs::read_to_string(format!("{sys_base}/operstate"))
                    .ok()
                    .map(|s| s.trim().to_ascii_lowercase())
                    .unwrap_or_else(|| "unknown".into());
                let is_up = oper_up
                    && (operstate == "up" || (operstate == "unknown" && !is_link_local(ip)));

                let if_type_sys = fs::read_to_string(format!("{sys_base}/type"))
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok());
                let is_wireless = fs::metadata(format!("{sys_base}/wireless")).is_ok();

                let interface_type = if is_loopback {
                    RawInterfaceType::Loopback
                } else if is_p2p || if_type_sys == Some(65534) {
                    RawInterfaceType::Tunnel
                } else if is_wireless {
                    RawInterfaceType::Wireless
                } else if if_type_sys == Some(1) {
                    RawInterfaceType::Ethernet
                } else {
                    RawInterfaceType::Unknown
                };

                let if_index = unsafe { libc::if_nametoindex(ifa.ifa_name) };
                out.push(RawAdapterSnapshot {
                    id: name.clone(),
                    name: name.clone(),
                    description: name,
                    interface_type,
                    is_up,
                    interface_index: if_index,
                    ipv4_address: ip,
                    prefix_len,
                    gateway: None,
                    mtu,
                });
            }
        }
        curr = ifa.ifa_next;
    }

    unsafe { libc::freeifaddrs(ifap) };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(
        name: &str,
        desc: &str,
        ty: RawInterfaceType,
        ip: [u8; 4],
        prefix: u8,
        mtu: u32,
    ) -> RawAdapterSnapshot {
        RawAdapterSnapshot {
            id: name.to_string(),
            name: name.to_string(),
            description: desc.to_string(),
            interface_type: ty,
            is_up: true,
            interface_index: 1,
            ipv4_address: Ipv4Addr::from(ip),
            prefix_len: prefix,
            gateway: None,
            mtu,
        }
    }

    #[test]
    fn classifies_wireguard_and_excludes_singbox_clash_and_fakeip() {
        let raw = vec![
            snap(
                "singbox_tun",
                "sing-box Tunnel",
                RawInterfaceType::Tunnel,
                [172, 19, 0, 1],
                30,
                9000,
            ),
            snap(
                "Meta",
                "Clash Meta Wintun",
                RawInterfaceType::Tunnel,
                [198, 18, 0, 1],
                15,
                9000,
            ),
            snap(
                "wg0",
                "WireGuard Tunnel",
                RawInterfaceType::Tunnel,
                [10, 240, 0, 2],
                24,
                1408,
            ),
            snap(
                "enp5s0",
                "Intel I225-V",
                RawInterfaceType::Ethernet,
                [192, 168, 1, 20],
                24,
                1500,
            ),
            snap(
                "vEthernet (WSL)",
                "Hyper-V Virtual Ethernet Adapter",
                RawInterfaceType::Ethernet,
                [172, 24, 160, 1],
                20,
                1500,
            ),
            snap(
                "lo",
                "Loopback",
                RawInterfaceType::Loopback,
                [127, 0, 0, 1],
                8,
                65536,
            ),
        ];

        let settings = AdapterSettings::default();
        let classified = classify_adapters(&raw, &settings);

        let by_name = |n: &str| classified.iter().find(|a| a.name == n).unwrap();
        assert_eq!(by_name("wg0").kind, AdapterKind::WireGuardTun);
        assert_eq!(by_name("wg0").mtu, 1408);
        assert_eq!(by_name("wg0").derived_media_payload_bytes(None), 1352);

        assert_eq!(by_name("singbox_tun").kind, AdapterKind::ProxyTun);
        assert_eq!(by_name("Meta").kind, AdapterKind::ProxyTun);
        assert_eq!(by_name("enp5s0").kind, AdapterKind::PhysicalLan);
        assert_eq!(by_name("vEthernet (WSL)").kind, AdapterKind::VirtualBridge);
        assert_eq!(by_name("lo").kind, AdapterKind::Loopback);

        // Bind targets must include WG + PhysicalLan and NEVER ProxyTun or VirtualBridge
        let targets = resolve_bind_targets(&classified, &settings, false);
        let names: Vec<&str> = targets.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, vec!["wg0", "enp5s0"]);
    }

    #[test]
    fn mtu_1408_payload_math_matches_spec() {
        assert_eq!(derive_udp_payload_bytes(1408, false), 1380);
        assert_eq!(derive_media_payload_bytes(1408, false), 1352);
        assert_eq!(derive_udp_payload_bytes(1408, true), 1360);
        assert_eq!(derive_media_payload_bytes(1408, true), 1332);

        // Windows Software Loopback reports Mtu = u32::MAX (0xFFFFFFFF)
        let lo = classify_adapters(
            &[snap(
                "Loopback Pseudo-Interface 1",
                "Software Loopback",
                RawInterfaceType::Loopback,
                [127, 0, 0, 1],
                8,
                u32::MAX,
            )],
            &AdapterSettings::default(),
        );
        assert_eq!(lo[0].effective_mtu(None), 65535);
    }
}
