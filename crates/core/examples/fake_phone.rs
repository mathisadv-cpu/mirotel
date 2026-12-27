//! Faux téléphone : envoie en boucle un fichier H.264 au PC.
//! usage : fake_phone <code> <fichier.h264> <largeur> <hauteur> [ips] [secondes]

use mirotel_core::{
    PORT, discovery, h264,
    phone::{FrameSender, Link},
};
use std::time::{Duration, Instant};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let num = |i: usize, d: u32| a.get(i).map_or(d, |x| x.parse().unwrap());
    let file = std::fs::read(&a[2]).unwrap();
    let units = h264::access_units(&file);
    println!("PC trouvés : {:?}", discovery::search(Duration::from_millis(900)).unwrap());
    let link = Link::connect("127.0.0.1", PORT, &a[1], "Téléphone de test").expect("connexion");
    println!("réglages : {:?}", link.settings());
    let mut tx = FrameSender::new(link.clone());
    tx.start_video(num(3, 720), num(4, 1600)).unwrap();
    let gap = Duration::from_secs(1) / num(5, 60);
    let (start, end) = (Instant::now(), Duration::from_secs(num(6, 20) as u64));
    let mut settings = link.settings();
    for (i, u) in units.iter().cycle().enumerate() {
        if start.elapsed() > end || link.is_closed() {
            break;
        }
        let _ = tx.push(u.to_vec(), h264::is_keyframe(u));
        let _ = tx.orders();
        if link.settings() != settings {
            settings = link.settings();
            println!("nouveaux réglages : {settings:?}");
        }
        std::thread::sleep((start + gap * (i as u32 + 1)).saturating_duration_since(Instant::now()));
    }
    println!("fin, fermé par le PC : {}", link.is_closed());
    link.close();
}
