use std::net::{Ipv4Addr, UdpSocket};
use tracing::{info, warn};

/// Lightweight pure-Rust UDP mDNS responder advertising `prismos.local` -> device IPv4.
/// Non-fatal if port 5353 is unavailable (e.g., running alongside Avahi on a desktop).
pub fn spawn_mdns_responder(hostname: String, port: u16) {
    std::thread::spawn(move || {
        let Ok(sock) = UdpSocket::bind(("0.0.0.0", 5353)) else {
            warn!("mDNS port 5353 busy; skipping built-in responder");
            return;
        };
        let mcast = Ipv4Addr::new(224, 0, 0, 251);
        if sock.join_multicast_v4(&mcast, &Ipv4Addr::UNSPECIFIED).is_err() {
            return;
        }
        info!(host = %format!("{hostname}.local"), port, "mDNS responder active");

        let needle = hostname.to_ascii_lowercase();
        let mut buf = [0u8; 512];
        loop {
            let Ok((len, src)) = sock.recv_from(&mut buf) else {
                break;
            };
            if len < 12 {
                continue;
            }
            // Only respond to standard queries (QR bit == 0).
            if (buf[2] & 0x80) != 0 {
                continue;
            }
            let text = String::from_utf8_lossy(&buf[12..len]).to_ascii_lowercase();
            if text.contains(&needle) || text.contains("_prismos") {
                if let Some(ip) = detect_local_ipv4() {
                    let pkt = build_a_response(&buf[0..2], &hostname, ip);
                    let _ = sock.send_to(&pkt, (mcast, 5353));
                    let _ = sock.send_to(&pkt, src);
                }
            }
        }
    });
}

fn detect_local_ipv4() -> Option<Ipv4Addr> {
    let sock = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    sock.connect(("172.16.42.2", 80)).ok()?;
    match sock.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(v4) => Some(v4),
        _ => None,
    }
}

fn build_a_response(txid: &[u8], hostname: &str, ip: Ipv4Addr) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(txid);
    out.extend_from_slice(&[0x84, 0x00]); // Flags: authoritative response
    out.extend_from_slice(&[0x00, 0x00]); // QDCOUNT
    out.extend_from_slice(&[0x00, 0x01]); // ANCOUNT
    out.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]); // NSCOUNT, ARCOUNT
    out.push(hostname.len() as u8);
    out.extend_from_slice(hostname.as_bytes());
    out.push(5);
    out.extend_from_slice(b"local");
    out.push(0);
    out.extend_from_slice(&[0x00, 0x01]); // TYPE A
    out.extend_from_slice(&[0x80, 0x01]); // CLASS IN (cache flush)
    out.extend_from_slice(&120u32.to_be_bytes()); // TTL 120s
    out.extend_from_slice(&4u16.to_be_bytes()); // RDLENGTH
    out.extend_from_slice(&ip.octets());
    out
}
