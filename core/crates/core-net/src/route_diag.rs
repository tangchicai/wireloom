use std::net::Ipv4Addr;

use crate::adapter::{AdapterInfo, AdapterKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoutePurpose {
    /// Underlay host /32 route for a WireGuard peer's outer Endpoint -> should use PhysicalLan.
    WgUnderlayEndpoint,
    /// Overlay subnet route (e.g. 10.240.0.0/24) -> should use WireGuardTun.
    WgOverlaySubnet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteDiagnosisStatus {
    Unknown,
    Healthy,
    HijackedByProxyTun,
    WrongInterface,
    Unreachable,
}

#[derive(Clone, Debug)]
pub struct RouteDiagnosisResult {
    pub target_label: String,
    pub target_ip: String,
    pub purpose: RoutePurpose,
    pub expected_kind: AdapterKind,
    pub actual_interface_index: u32,
    pub actual_interface_name: String,
    pub actual_kind: AdapterKind,
    pub next_hop: String,
    pub status: RouteDiagnosisStatus,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct BestRouteLookup {
    pub success: bool,
    pub interface_index: u32,
    pub interface_name: Option<String>,
    pub next_hop: Option<Ipv4Addr>,
    pub error: Option<String>,
}

/// Evaluates whether a target IP is routed over the expected adapter class or hijacked by a ProxyTun.
pub fn evaluate_target_route(
    target_label: impl Into<String>,
    target_ip: Ipv4Addr,
    purpose: RoutePurpose,
    adapters: &[AdapterInfo],
) -> RouteDiagnosisResult {
    let target_label = target_label.into();
    let expected_kind = match purpose {
        RoutePurpose::WgUnderlayEndpoint => AdapterKind::PhysicalLan,
        RoutePurpose::WgOverlaySubnet => AdapterKind::WireGuardTun,
    };

    let lookup = query_best_route(target_ip, adapters);
    if !lookup.success {
        return RouteDiagnosisResult {
            target_label,
            target_ip: target_ip.to_string(),
            purpose,
            expected_kind,
            actual_interface_index: 0,
            actual_interface_name: "-".into(),
            actual_kind: AdapterKind::Other,
            next_hop: "-".into(),
            status: RouteDiagnosisStatus::Unreachable,
            message: lookup
                .error
                .unwrap_or_else(|| "No reachable route in system routing table.".into()),
        };
    }

    let matched = adapters.iter().find(|a| {
        (lookup.interface_index > 0 && a.interface_index == lookup.interface_index)
            || lookup
                .interface_name
                .as_deref()
                .map(|n| a.name.eq_ignore_ascii_case(n))
                .unwrap_or(false)
    });
    let actual_kind = matched.map(|a| a.kind).unwrap_or(AdapterKind::Other);
    let actual_name = matched
        .map(|a| a.name.clone())
        .or(lookup.interface_name)
        .unwrap_or_else(|| format!("if#{}", lookup.interface_index));
    let next_hop = lookup
        .next_hop
        .map(|ip| ip.to_string())
        .unwrap_or_else(|| "0.0.0.0".into());

    let (status, message) = if actual_kind == AdapterKind::ProxyTun {
        (
            RouteDiagnosisStatus::HijackedByProxyTun,
            format!("Traffic hits proxy TUN '{actual_name}'. Add a bypass route or sing-box exclude rule."),
        )
    } else if actual_kind == expected_kind {
        let msg = match purpose {
            RoutePurpose::WgUnderlayEndpoint => {
                format!("Healthy: exits via physical NIC '{actual_name}' (GW {next_hop}).")
            }
            RoutePurpose::WgOverlaySubnet => {
                format!("Healthy: routed via WireGuard interface '{actual_name}'.")
            }
        };
        (RouteDiagnosisStatus::Healthy, msg)
    } else {
        (
            RouteDiagnosisStatus::WrongInterface,
            format!("Routed via '{actual_name}' ({actual_kind:?}); expected {expected_kind:?}."),
        )
    };

    RouteDiagnosisResult {
        target_label,
        target_ip: target_ip.to_string(),
        purpose,
        expected_kind,
        actual_interface_index: lookup.interface_index,
        actual_interface_name: actual_name,
        actual_kind,
        next_hop,
        status,
        message,
    }
}

/// Unprivileged OS best-route lookup (only called on explicit user action or adapter change — never polled).
#[cfg(target_os = "linux")]
pub fn query_best_route(destination: Ipv4Addr, known_adapters: &[AdapterInfo]) -> BestRouteLookup {
    let output = match std::process::Command::new("ip")
        .args(["route", "get", &destination.to_string()])
        .output()
    {
        Ok(o) => o,
        Err(e) => {
            return BestRouteLookup {
                success: false,
                interface_index: 0,
                interface_name: None,
                next_hop: None,
                error: Some(format!("failed to run ip route get: {e}")),
            };
        }
    };
    if !output.status.success() {
        return BestRouteLookup {
            success: false,
            interface_index: 0,
            interface_name: None,
            next_hop: None,
            error: Some(String::from_utf8_lossy(&output.stderr).trim().to_string()),
        };
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut tokens = text.split_whitespace();
    let mut dev = None;
    let mut via = None;
    while let Some(tok) = tokens.next() {
        if tok == "dev" {
            dev = tokens.next().map(|s| s.to_string());
        } else if tok == "via" {
            via = tokens.next().and_then(|s| s.parse::<Ipv4Addr>().ok());
        }
    }
    let if_index = dev
        .as_deref()
        .and_then(|d| known_adapters.iter().find(|a| a.name.eq_ignore_ascii_case(d)))
        .map(|a| a.interface_index)
        .unwrap_or(0);
    BestRouteLookup {
        success: true,
        interface_index: if_index,
        interface_name: dev,
        next_hop: via,
        error: None,
    }
}

#[cfg(windows)]
pub fn query_best_route(destination: Ipv4Addr, known_adapters: &[AdapterInfo]) -> BestRouteLookup {
    // Placeholder clean fallback when compiled without extra IpHelper bindings;
    // Windows GetBestRoute2 uses MIB_IPFORWARD_ROW2 directly when enabled.
    let _ = (destination, known_adapters);
    BestRouteLookup {
        success: false,
        interface_index: 0,
        interface_name: None,
        next_hop: None,
        error: Some("Route lookup unavailable in this build; use sing-box exclude rules.".into()),
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn query_best_route(_destination: Ipv4Addr, _known_adapters: &[AdapterInfo]) -> BestRouteLookup {
    BestRouteLookup {
        success: false,
        interface_index: 0,
        interface_name: None,
        next_hop: None,
        error: Some("Route diagnostics unsupported on this platform.".into()),
    }
}
