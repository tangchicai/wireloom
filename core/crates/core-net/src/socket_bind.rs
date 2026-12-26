use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};

use socket2::{Domain, Protocol, Socket, Type};

/// Creates a UDP socket explicitly bound to a local IPv4 address & OS interface index/name,
/// optionally enforcing DF=1 (Don't Fragment) to prevent silent IP fragmentation on WireGuard.
pub fn bind_udp_socket(
    local_ip: Ipv4Addr,
    port: u16,
    interface_index: Option<u32>,
    interface_name: Option<&str>,
    set_dont_fragment: bool,
) -> io::Result<UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_reuse_address(true)?;

    if let Some(idx) = interface_index.filter(|&i| i > 0) {
        bind_socket_to_interface(&sock, idx, interface_name);
    }

    if set_dont_fragment {
        set_ipv4_dont_fragment(&sock);
    }

    let addr = SocketAddr::V4(SocketAddrV4::new(local_ip, port));
    sock.bind(&addr.into())?;
    sock.set_nonblocking(true)?;
    Ok(sock.into())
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
