//! Un vrai téléphone (simulé) et un vrai PC qui se parlent en local.

use mirotel_core::{
    StreamSettings,
    pc::{Event, Server},
    phone::{ConnectError, FrameSender, Link},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering::SeqCst},
        mpsc::{Receiver, channel},
    },
    time::Duration,
};

const WAIT: Duration = Duration::from_secs(5);

fn server() -> (Arc<Server>, Receiver<Event>, u16) {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (tx, rx) = channel();
    let n = AtomicU32::new(123_455);
    let s = Server::start(
        port,
        "PC de test".into(),
        StreamSettings::default(),
        move || (n.fetch_add(1, SeqCst) + 1).to_string(),
        move |e| drop(tx.send(e)),
    )
    .unwrap();
    (s, rx, port)
}

#[test]
fn streams_frames_and_applies_settings() {
    let (server, rx, port) = server();
    let link = Link::connect("127.0.0.1", port, "123456", "Pixel").unwrap();
    assert!(matches!(rx.recv_timeout(WAIT).unwrap(), Event::Connected { name } if name == "Pixel"));

    let mut tx = FrameSender::new(link.clone());
    tx.start_video(720, 1600).unwrap();
    assert!(matches!(rx.recv_timeout(WAIT).unwrap(), Event::Video { width: 720, height: 1600 }));
    // Une image partielle avant la première image complète est inutile.
    tx.push(vec![9; 10], false).unwrap();
    assert!(tx.orders().unwrap().keyframe);
    let big: Vec<u8> = (0..2_000_000u32).map(|i| i as u8).collect();
    tx.push(big.clone(), true).unwrap();
    match rx.recv_timeout(WAIT).unwrap() {
        Event::Frame { seq, key, data, .. } => {
            assert!(key && data == big);
            server.ack(seq);
        }
        _ => panic!("image attendue"),
    }

    let wanted = StreamSettings { fps: 30, bitrate_kbps: 4000, ..Default::default() };
    server.set_settings(wanted.clone());
    let start = std::time::Instant::now();
    while link.settings() != wanted {
        assert!(start.elapsed() < WAIT);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(tx.bitrate(), 4000);

    assert_eq!(Link::connect("127.0.0.1", port, "123456", "B").err(), Some(ConnectError::Busy));
    link.close();
    assert!(matches!(rx.recv_timeout(WAIT).unwrap(), Event::Disconnected));
}

#[test]
fn wrong_codes_are_refused_then_code_changes() {
    let (server, rx, port) = server();
    for _ in 0..5 {
        assert_eq!(Link::connect("127.0.0.1", port, "000000", "X").err(), Some(ConnectError::WrongCode));
    }
    assert!(matches!(rx.recv_timeout(WAIT).unwrap(), Event::CodeRenewed));
    assert_eq!(server.code(), "123457");
    assert_eq!(Link::connect("127.0.0.1", port, "123456", "X").err(), Some(ConnectError::WrongCode));
    assert!(Link::connect("127.0.0.1", port, "123457", "X").is_ok());
}

#[test]
fn pc_can_disconnect_and_accept_again() {
    let (server, rx, port) = server();
    let link = Link::connect("127.0.0.1", port, "123456", "A").unwrap();
    rx.recv_timeout(WAIT).unwrap();
    server.disconnect();
    assert!(matches!(rx.recv_timeout(WAIT).unwrap(), Event::Disconnected));
    let start = std::time::Instant::now();
    while !link.is_closed() {
        assert!(start.elapsed() < WAIT);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(Link::connect("127.0.0.1", port, "123456", "A").is_ok());
}

/// Un PC figé (aucun accusé de réception) ne doit pas accumuler de retard.
#[test]
fn stalled_pc_skips_frames_until_keyframe() {
    let (server, rx, port) = server();
    let link = Link::connect("127.0.0.1", port, "123456", "A").unwrap();
    let mut tx = FrameSender::new(link);
    tx.push(vec![1], true).unwrap();
    std::thread::sleep(Duration::from_millis(600));
    tx.push(vec![2], false).unwrap();
    server.ack(1);
    std::thread::sleep(Duration::from_millis(100));
    assert!(tx.orders().unwrap().keyframe);
    tx.push(vec![3], false).unwrap();
    tx.push(vec![4], true).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let got: Vec<u8> =
        rx.try_iter().filter_map(|e| if let Event::Frame { data, .. } = e { Some(data[0]) } else { None }).collect();
    assert_eq!(got, [1, 4]);
}
