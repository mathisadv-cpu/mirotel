//! Le téléphone diffuse une question sur le réseau local, les PC répondent.
//! La réponse ne contient jamais le code.

use crate::{PORT, PROTOCOL_VERSION};
use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    time::{Duration, Instant},
};

const ASK: &[u8] = b"MIROTEL?";
const ANSWER: &[u8] = b"MIROTEL!";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundPc {
    pub name: String,
    /// Tiré au hasard au démarrage : un PC à plusieurs cartes réseau répond plusieurs fois.
    pub id: u32,
    pub addr: SocketAddr,
}

/// Répond aux téléphones jusqu'à la fin du programme.
pub fn answer(socket: UdpSocket, tcp_port: u16, pc_name: &str, id: u32) {
    let mut reply = ANSWER.to_vec();
    reply.push(PROTOCOL_VERSION);
    reply.extend_from_slice(&tcp_port.to_be_bytes());
    reply.extend_from_slice(&id.to_be_bytes());
    reply.extend(pc_name.chars().take(40).collect::<String>().bytes());
    let mut buf = [0u8; 64];
    loop {
        match socket.recv_from(&mut buf) {
            Ok((n, from)) if &buf[..n] == ASK => drop(socket.send_to(&reply, from)),
            Ok(_) => {}
            // Windows signale ici les « port unreachable » d'envois précédents.
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

/// Adresses IPv4 locales utilisables (Wi-Fi, Ethernet, partage de connexion).
pub fn local_ips() -> Vec<Ipv4Addr> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.ip() {
            IpAddr::V4(ip) if ip.is_private() => Some(ip),
            _ => None,
        })
        .collect()
}

pub fn search(wait: Duration) -> io::Result<Vec<FoundPc>> {
    let mut sockets = Vec::new();
    for iface in if_addrs::get_if_addrs()? {
        let if_addrs::IfAddr::V4(v4) = iface.addr else { continue };
        if v4.ip.is_loopback() {
            continue;
        }
        // Un socket par interface, sinon la question part toujours par la même.
        let Ok(s) = UdpSocket::bind((v4.ip, 0)) else { continue };
        s.set_broadcast(true)?;
        s.set_nonblocking(true)?;
        sockets.push((s, v4.broadcast));
    }
    let end = Instant::now() + wait;
    let mut next_ask = Instant::now();
    let mut found: Vec<FoundPc> = Vec::new();
    let mut buf = [0u8; 512];
    while Instant::now() < end {
        if Instant::now() >= next_ask {
            for (s, broadcast) in &sockets {
                let _ = s.send_to(ASK, (Ipv4Addr::BROADCAST, PORT));
                if let Some(b) = broadcast {
                    let _ = s.send_to(ASK, (*b, PORT));
                }
            }
            next_ask += Duration::from_millis(400);
        }
        for (s, _) in &sockets {
            while let Ok((n, from)) = s.recv_from(&mut buf) {
                if let Some(pc) = parse_answer(&buf[..n], from.ip())
                    && !found.iter().any(|f| f.id == pc.id)
                {
                    found.push(pc);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(found)
}

fn parse_answer(msg: &[u8], ip: IpAddr) -> Option<FoundPc> {
    let rest = msg.strip_prefix(ANSWER)?;
    let (head, name) = rest.split_at_checked(7)?;
    let name: String = String::from_utf8_lossy(name).chars().filter(|c| !c.is_control()).collect();
    let id = u32::from_be_bytes(head[3..7].try_into().ok()?);
    Some(FoundPc { name, id, addr: SocketAddr::new(ip, u16::from_be_bytes([head[1], head[2]])) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answer_is_parsed_and_cleaned() {
        let ip: IpAddr = [192, 168, 1, 2].into();
        let mut m = ANSWER.to_vec();
        m.extend_from_slice(&[1, 0xBA, 0xB8, 0, 0, 0, 7]);
        m.extend_from_slice("Bureau\n|é".as_bytes());
        let pc = parse_answer(&m, ip).unwrap();
        assert_eq!((pc.name.as_str(), pc.addr.port(), pc.id), ("Bureau|é", 47800, 7));
        assert!(parse_answer(b"MIROTEL!", ip).is_none());
        assert!(parse_answer(b"autre", ip).is_none());
    }
}
