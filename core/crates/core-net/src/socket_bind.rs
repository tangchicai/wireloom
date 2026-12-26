use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};

use socket2::{Domain, Protocol, Socket, Type};

/// IPv4 TOS byte for DSCP EF (46 << 2 = 0xB8) — P0 real-time voice preemption.
pub const DSCP_EF_TOS: u8 = 0xB8;
/// IPv4 TOS byte for DSCP CS4 (32 << 2 = 0x80) — P1 media control (NACK/PLI/RTT).
pub const DSCP_CS4_TOS: u8 = 0x80;
/// IPv4 TOS byte for DSCP AF41 (34 << 2 = 0x88) — P2 paced video/FEC stream.
pub const DSCP_AF41_TOS: u8 = 0x88;

/// Creates a UDP socket explicitly bound to a local IPv4 address & OS interface index/name,
/// optionally enforcing DF=1 (Don't Fragment) to prevent silent IP fragmentation on WireGuard.
pub fn bind_udp_socket(
    local_ip: Ipv4Addr,
    port: u16,
    interface_index: Option<u32>,
    interface_name: Option<&str>,
    set_dont_fragment: bool,
) -> io::Result<UdpSocket> {
    bind_udp_socket_with_options(
        local_ip,
        port,
        interface_index,
        interface_name,
        set_dont_fragment,
        None,
        None,
        true,
    )
}

/// Creates a media-tuned UDP socket with explicit DF=1, DSCP TOS, and send/recv kernel buffer sizing.
#[allow(clippy::too_many_arguments)]
pub fn bind_udp_socket_with_options(
    local_ip: Ipv4Addr,
    port: u16,
    interface_index: Option<u32>,
    interface_name: Option<&str>,
    set_dont_fragment: bool,
    initial_tos: Option<u8>,
    buffer_bytes: Option<usize>,
    nonblocking: bool,
) -> io::Result<UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_reuse_address(true)?;

    if let Some(idx) = interface_index.filter(|&i| i > 0) {
        bind_socket_to_interface(&sock, idx, interface_name);
    }

    if set_dont_fragment {
        set_ipv4_dont_fragment(&sock);
    }

    if let Some(tos) = initial_tos {
        set_socket_ipv4_tos(&sock, tos);
    }

    if let Some(bytes) = buffer_bytes {
        let _ = sock.set_send_buffer_size(bytes);
        let _ = sock.set_recv_buffer_size(bytes);
    }

    let addr = SocketAddr::V4(SocketAddrV4::new(local_ip, port));
    sock.bind(&addr.into())?;
    sock.set_nonblocking(nonblocking)?;
    Ok(sock.into())
}

/// Updates the IPv4 DSCP/TOS field on an active `UdpSocket` (best-effort across OSes).
pub fn set_udp_dscp_tos(sock: &UdpSocket, tos: u8) {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let val: libc::c_int = tos as libc::c_int;
        unsafe {
            let _ = libc::setsockopt(
                sock.as_raw_fd(),
                libc::IPPROTO_IP,
                libc::IP_TOS,
                (&val as *const libc::c_int) as *const libc::c_void,
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        use windows_sys::Win32::Networking::WinSock::{IP_TOS, IPPROTO_IP, setsockopt};
        let val: u32 = tos as u32;
        unsafe {
            let _ = setsockopt(
                sock.as_raw_socket() as usize,
                IPPROTO_IP,
                IP_TOS,
                (&val as *const u32) as *const u8,
                std::mem::size_of::<u32>() as i32,
            );
        }
    }
}

fn set_socket_ipv4_tos(sock: &Socket, tos: u8) {
    let _ = sock.set_tos(tos as u32);
}

#[cfg(windows)]
fn bind_socket_to_interface(sock: &Socket, interface_index: u32, _interface_name: Option<&str>) {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{IP_UNICAST_IF, IPPROTO_IP, setsockopt};

    // WinSock expects IP_UNICAST_IF in network byte order (big-endian).
    let net_order_idx = interface_index.to_be();
    unsafe {
        let _ = setsockopt(
            sock.as_raw_socket() as usize,
            IPPROTO_IP,
            IP_UNICAST_IF,
            (&net_order_idx as *const u32) as *const u8,
            std::mem::size_of::<u32>() as i32,
        );
    }
}

#[cfg(unix)]
fn bind_socket_to_interface(sock: &Socket, _interface_index: u32, interface_name: Option<&str>) {
    #[cfg(target_os = "linux")]
    if let Some(name) = interface_name {
        // Best-effort SO_BINDTODEVICE (succeeds with CAP_NET_RAW or root; source-IP bind still applies).
        let _ = sock.bind_device(Some(name.as_bytes()));
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (sock, interface_name);
}

#[cfg(windows)]
fn set_ipv4_dont_fragment(sock: &Socket) {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{IP_DONTFRAGMENT, IPPROTO_IP, setsockopt};

    let val: u32 = 1;
    unsafe {
        let _ = setsockopt(
            sock.as_raw_socket() as usize,
            IPPROTO_IP,
            IP_DONTFRAGMENT,
            (&val as *const u32) as *const u8,
            std::mem::size_of::<u32>() as i32,
        );
    }
}

#[cfg(unix)]
fn set_ipv4_dont_fragment(sock: &Socket) {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::io::AsRawFd;
        let val: libc::c_int = libc::IP_PMTUDISC_DO;
        unsafe {
            let _ = libc::setsockopt(
                sock.as_raw_fd(),
                libc::IPPROTO_IP,
                libc::IP_MTU_DISCOVER,
                (&val as *const libc::c_int) as *const libc::c_void,
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = sock;
}
