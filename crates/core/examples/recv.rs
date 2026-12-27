//! Récepteur sans interface pour les tests : enregistre le flux H.264 reçu,
//! un fichier par encodeur (préfixe-1.h264, préfixe-2.h264…).
//! usage : recv <code> <préfixe> [petit_côté] [ips] [kbit/s]
//! Sur l'entrée standard, une ligne « petit_côté ips kbit/s » change les réglages.

use mirotel_core::{PORT, StreamSettings, pc::{Event, Server}};
use std::{io::{BufRead, Write}, sync::mpsc::channel};

fn settings(v: &[u32]) -> StreamSettings {
    StreamSettings {
        short_side: v.first().map_or(720, |x| *x as u16),
        fps: v.get(1).map_or(30, |x| *x as u16),
        bitrate_kbps: v.get(2).copied().unwrap_or(4000),
        ..Default::default()
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let nums: Vec<u32> = args[3..].iter().map(|a| a.parse().unwrap()).collect();
    let (mut out, mut part) = (None, 0);
    let (tx, rx) = channel();
    let code = args[1].clone();
    let server =
        Server::start(PORT, "PC de test".into(), settings(&nums), move || code.clone(), move |e| drop(tx.send(e)))
            .unwrap();
    println!("ECOUTE");
    let s = server.clone();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let v: Vec<u32> = line.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            println!("REGLAGES {v:?}");
            s.set_settings(settings(&v));
        }
    });
    let mut n = 0u32;
    for e in rx {
        match e {
            Event::Connected { name } => println!("CONNECTE {name}"),
            Event::Video { width, height } => {
                part += 1;
                out = Some(std::fs::File::create(format!("{}-{part}.h264", args[2])).unwrap());
                println!("VIDEO {width}x{height}");
            }
            Event::Frame { seq, key, data, .. } => {
                out.as_mut().unwrap().write_all(&data).unwrap();
                server.ack(seq);
                n += 1;
                if n % 30 == 1 {
                    println!("IMAGES {n} cle={key} {} octets", data.len());
                }
            }
            Event::Disconnected => println!("DECONNECTE apres {n} images"),
            Event::CodeRenewed => println!("CODE RENOUVELE"),
        }
    }
}
