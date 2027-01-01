//! Finds a HEOS device via SSDP.
use socket2::{Domain, Protocol, Socket, Type};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    thread,
    time::{Duration, Instant},
};

const TARGET: &str = "urn:schemas-denon-com:device:ACT-Denon:1";
const GROUP: (Ipv4Addr, u16) = (Ipv4Addr::new(239, 255, 255, 250), 1900);

/// Searches on every network adapter (VPN, Hyper-V, ...) for up to 4 seconds.
pub fn discover() -> Option<IpAddr> {
    let sockets: Vec<UdpSocket> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .iter()
        .filter(|adapter| !adapter.is_loopback())
        .filter_map(|adapter| match adapter.ip() {
            IpAddr::V4(ip) => open(ip).ok(),
            IpAddr::V6(_) => None,
        })
        .collect();
    let request = format!(
        "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: {TARGET}\r\n\r\n"
    );
    let mut buffer = [0; 4096];
    for _ in 0..2 {
        for socket in &sockets {
            let _ = socket.send_to(request.as_bytes(), GROUP);
        }
        let end = Instant::now() + Duration::from_secs(2);
        while Instant::now() < end {
            for socket in &sockets {
                // Other devices (e.g. Hue bridges) answer too, so check the type.
                if let Ok((length, from)) = socket.recv_from(&mut buffer)
                    && String::from_utf8_lossy(&buffer[..length]).contains(TARGET)
                {
                    return Some(from.ip());
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
    None
}

fn open(ip: Ipv4Addr) -> std::io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.bind(&SocketAddr::from((ip, 0)).into())?;
    socket.set_multicast_if_v4(&ip)?;
    socket.set_nonblocking(true)?;
    Ok(socket.into())
}
