use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;

use tokio::net::UdpSocket;

use crate::adapter::{AdapterInfo, is_fake_ip, is_usable_endpoint_ipv4};
use crate::socket_bind::bind_udp_socket;

#[derive(Clone, Debug)]
pub struct EndpointResolutionResult {
    pub resolved_ip: Option<Ipv4Addr>,
    pub used_direct_dns: bool,
    pub rejected_fake_ip: bool,
    pub warning: Option<String>,
}

/// Resolves an endpoint host while strictly rejecting sing-box / Clash FakeIP (198.18.0.0/15).
/// When given a physical/WG adapter, attempts direct RFC 1035 UDP DNS A queries bound to that NIC first.
pub async fn resolve_endpoint_safe(
    raw_host: &str,
    direct_adapter: Option<&AdapterInfo>,
    direct_dns_servers: &[Ipv4Addr],
) -> EndpointResolutionResult {
    let cleaned = strip_port(raw_host);
    if cleaned.is_empty() {
        return EndpointResolutionResult {
            resolved_ip: None,
            used_direct_dns: false,
            rejected_fake_ip: false,
            warning: Some("empty host".into()),
        };
    }

    if let Ok(ip) = cleaned.parse::<Ipv4Addr>() {
        if is_fake_ip(ip) {
            return EndpointResolutionResult {
                resolved_ip: None,
                used_direct_dns: false,
                rejected_fake_ip: true,
                warning: Some(format!("rejected FakeIP address {ip}")),
            };
        }
        return EndpointResolutionResult {
            resolved_ip: Some(ip),
            used_direct_dns: false,
            rejected_fake_ip: false,
            warning: None,
        };
    }

    // 1. Direct NIC-bound RFC 1035 UDP DNS query bypassing proxy TUN DNS hijack
    if let Some(adapter) = direct_adapter {
        let mut servers = Vec::new();
        if let Some(gw) = adapter.gateway {
            servers.push(gw);
        }
        servers.extend_from_slice(direct_dns_servers);
        for dns in servers {
            if let Ok(Some(ip)) = query_direct_dns_a(&cleaned, dns, adapter).await
                && is_usable_endpoint_ipv4(ip)
            {
                return EndpointResolutionResult {
                    resolved_ip: Some(ip),
                    used_direct_dns: true,
                    rejected_fake_ip: false,
                    warning: None,
                };
            }
        }
    }

    // 2. System DNS fallback strictly filtering out 198.18.0.0/15 FakeIP
    match tokio::net::lookup_host((cleaned.as_str(), 0)).await {
        Ok(addrs) => {
            let mut saw_fake_ip = false;
            for sa in addrs {
                if let IpAddr::V4(ip) = sa.ip() {
                    if is_fake_ip(ip) {
                        saw_fake_ip = true;
                        continue;
                    }
                    if is_usable_endpoint_ipv4(ip) || ip.is_loopback() {
                        return EndpointResolutionResult {
                            resolved_ip: Some(ip),
                            used_direct_dns: false,
                            rejected_fake_ip: saw_fake_ip,
                            warning: saw_fake_ip
                                .then(|| "filtered FakeIP returned by system DNS".into()),
                        };
                    }
                }
            }
            EndpointResolutionResult {
                resolved_ip: None,
                used_direct_dns: false,
                rejected_fake_ip: saw_fake_ip,
                warning: Some(if saw_fake_ip {
                    format!("host '{cleaned}' only resolved to FakeIP (198.18.0.0/15)")
                } else {
                    format!("host '{cleaned}' yielded no usable IPv4 address")
                }),
            }
        }
        Err(e) => EndpointResolutionResult {
            resolved_ip: None,
            used_direct_dns: false,
            rejected_fake_ip: false,
            warning: Some(format!("DNS lookup failed: {e}")),
        },
    }
}

pub fn strip_port(host_or_endpoint: &str) -> String {
    let trimmed = host_or_endpoint.trim();
    if let Some((h, p)) = trimmed.rsplit_once(':')
        && !h.contains(':')
        && p.parse::<u16>().is_ok()
    {
        return h.to_string();
    }
    trimmed.to_string()
}

pub fn build_dns_a_query(hostname: &str, tx_id: u16) -> Result<Vec<u8>, String> {
    let trimmed = hostname.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        return Err("empty hostname".into());
    }
    let labels: Vec<&str> = trimmed.split('.').filter(|l| !l.is_empty()).collect();
    let mut pkt = Vec::with_capacity(64);
    pkt.extend_from_slice(&tx_id.to_be_bytes());
    pkt.extend_from_slice(&0x0100u16.to_be_bytes()); // Standard query, RD=1
    pkt.extend_from_slice(&1u16.to_be_bytes()); // QDCOUNT=1
    pkt.extend_from_slice(&0u16.to_be_bytes());
    pkt.extend_from_slice(&0u16.to_be_bytes());
    pkt.extend_from_slice(&0u16.to_be_bytes());

    for label in labels {
        let bytes = label.as_bytes();
        if bytes.len() > 63 {
            return Err("DNS label exceeds 63 bytes".into());
        }
        pkt.push(bytes.len() as u8);
        pkt.extend_from_slice(bytes);
    }
    pkt.push(0); // root terminator
    pkt.extend_from_slice(&1u16.to_be_bytes()); // QTYPE = A
    pkt.extend_from_slice(&1u16.to_be_bytes()); // QCLASS = IN
    Ok(pkt)
}

pub fn parse_dns_a_response(response: &[u8], expected_tx_id: u16) -> Option<Vec<Ipv4Addr>> {
    if response.len() < 12 {
        return None;
    }
    let tx_id = u16::from_be_bytes([response[0], response[1]]);
    if tx_id != expected_tx_id {
        return None;
    }
    let flags = u16::from_be_bytes([response[2], response[3]]);
    let is_response = (flags & 0x8000) != 0;
    let rcode = flags & 0x000f;
    if !is_response || rcode != 0 {
        return None;
    }

    let qd_count = u16::from_be_bytes([response[4], response[5]]);
    let an_count = u16::from_be_bytes([response[6], response[7]]);

    let mut pos = 12usize;
    for _ in 0..qd_count {
        skip_dns_name(response, &mut pos)?;
        if pos + 4 > response.len() {
            return None;
        }
        pos += 4;
    }

    let mut addrs = Vec::new();
    for _ in 0..an_count {
        skip_dns_name(response, &mut pos)?;
        if pos + 10 > response.len() {
            return None;
        }
        let rr_type = u16::from_be_bytes([response[pos], response[pos + 1]]);
        let rr_class = u16::from_be_bytes([response[pos + 2], response[pos + 3]]);
        let rd_len = u16::from_be_bytes([response[pos + 8], response[pos + 9]]) as usize;
        pos += 10;
        if pos + rd_len > response.len() {
            return None;
        }
        if rr_type == 1 && rr_class == 1 && rd_len == 4 {
            addrs.push(Ipv4Addr::new(
                response[pos],
                response[pos + 1],
                response[pos + 2],
                response[pos + 3],
            ));
        }
        pos += rd_len;
    }

    (!addrs.is_empty()).then_some(addrs)
}

fn skip_dns_name(pkt: &[u8], pos: &mut usize) -> Option<()> {
    let mut jumps = 0u32;
    while *pos < pkt.len() {
        let len = pkt[*pos];
        if len == 0 {
            *pos += 1;
            return Some(());
        }
        if (len & 0xC0) == 0xC0 {
            if *pos + 2 > pkt.len() {
                return None;
            }
            *pos += 2;
            return Some(());
        }
        *pos += 1 + len as usize;
        jumps += 1;
        if jumps > 128 || *pos > pkt.len() {
            return None;
        }
    }
    None
}

async fn query_direct_dns_a(
    hostname: &str,
    dns_server: Ipv4Addr,
    adapter: &AdapterInfo,
) -> std::io::Result<Option<Ipv4Addr>> {
    let tx_id: u16 = rand::random::<u16>().max(1);
    let query = build_dns_a_query(hostname, tx_id)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;

    let std_sock = bind_udp_socket(
        adapter.ipv4_address,
        0,
        Some(adapter.interface_index),
        Some(&adapter.name),
        false,
    )?;
    let sock = UdpSocket::from_std(std_sock)?;
    let target = SocketAddr::V4(SocketAddrV4::new(dns_server, 53));

    tokio::time::timeout(Duration::from_millis(1500), async {
        sock.send_to(&query, target).await?;
        let mut buf = [0u8; 512];
        let (n, _) = sock.recv_from(&mut buf).await?;
        if let Some(ips) = parse_dns_a_response(&buf[..n], tx_id) {
            return Ok(ips.into_iter().find(|&ip| is_usable_endpoint_ipv4(ip)));
        }
        Ok(None)
    })
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "direct DNS timeout"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dns_a_query_and_compressed_response_roundtrip() {
        let tx = 0x1234;
        let query = build_dns_a_query("home.wg.internal", tx).unwrap();
        assert_eq!(&query[0..2], &[0x12, 0x34]);

        // Construct minimal DNS response with compression pointer 0xC00C -> 10.240.0.5
        let mut resp = query.clone();
        resp[2] = 0x81; // QR=1, RD=1
        resp[3] = 0x80; // RA=1, RCODE=0
        resp[6] = 0x00;
        resp[7] = 0x01; // ANCOUNT=1
        resp.extend_from_slice(&[0xC0, 0x0C]); // Name pointer to offset 12
        resp.extend_from_slice(&[0x00, 0x01]); // TYPE A
        resp.extend_from_slice(&[0x00, 0x01]); // CLASS IN
        resp.extend_from_slice(&[0x00, 0x00, 0x00, 0x3C]); // TTL 60
        resp.extend_from_slice(&[0x00, 0x04]); // RDLENGTH 4
        resp.extend_from_slice(&[10, 240, 0, 5]);

        let parsed = parse_dns_a_response(&resp, tx).unwrap();
        assert_eq!(parsed, vec![Ipv4Addr::new(10, 240, 0, 5)]);
    }

    #[tokio::test]
    async fn rejects_literal_fake_ip() {
        let res = resolve_endpoint_safe("198.18.0.42:41900", None, &[]).await;
        assert!(res.resolved_ip.is_none());
        assert!(res.rejected_fake_ip);
    }
}
