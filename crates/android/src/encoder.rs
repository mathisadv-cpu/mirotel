use mirotel_core::{
    StreamSettings, h264,
    phone::{FrameSender, Link},
};
use ndk::{
    media::{
        media_codec::{DequeuedOutputBufferInfoResult::Buffer, MediaCodec, MediaCodecDirection},
        media_format::MediaFormat,
    },
    native_window::NativeWindow,
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

const CODEC_CONFIG: u32 = 2;
const COLOR_FORMAT_SURFACE: i32 = 0x7F00_0789;

/// `attach` relie (ou détache, avec None) l'écran virtuel à l'encodeur.
pub fn run(
    link: &Arc<Link>,
    screen: &Mutex<(u32, u32)>,
    mut attach: impl FnMut(Option<(&NativeWindow, u32, u32)>) -> Result<(), String>,
) -> Result<(), String> {
    let mut sender = FrameSender::new(link.clone());
    while !link.is_closed() {
        let (settings, size) = (link.settings(), *screen.lock().unwrap());
        let (codec, surface, w, h) = open(&settings, size, sender.bitrate())?;
        log::info!("encodeur : {w}x{h}, {} ips, {} kbit/s", settings.fps, sender.bitrate());
        // Une erreur d'envoi signifie que la liaison est finie, pas une panne.
        if sender.start_video(w, h).is_err() {
            return Ok(());
        }
        attach(Some((&surface, w, h)))?;
        let result = pump(&codec, link, screen, &settings, size, &mut sender);
        let detached = attach(None);
        let _ = codec.stop();
        result?;
        detached?;
    }
    Ok(())
}

/// Fait tourner un encodeur jusqu'à ce qu'il faille en changer.
fn pump(
    codec: &MediaCodec,
    link: &Link,
    screen: &Mutex<(u32, u32)>,
    settings: &StreamSettings,
    size: (u32, u32),
    sender: &mut FrameSender,
) -> Result<(), String> {
    let mut header = Vec::new();
    let mut bitrate = sender.bitrate();
    while !link.is_closed() {
        let now = link.settings();
        // Le débit se change à chaud ; tout le reste demande un nouvel encodeur.
        let same = StreamSettings { bitrate_kbps: 0, adaptive: true, ..now }
            == StreamSettings { bitrate_kbps: 0, adaptive: true, ..settings.clone() };
        if !same || *screen.lock().unwrap() != size {
            return Ok(());
        }
        if let Buffer(out) =
            codec.dequeue_output_buffer(Duration::from_millis(10)).map_err(|e| format!("encodeur : {e}"))?
        {
            let (offset, len, flags) =
                (out.info().offset() as usize, out.info().size() as usize, out.info().flags());
            let data = out.buffer().get(offset..offset + len).unwrap_or_default().to_vec();
            codec.release_output_buffer(out, false).map_err(|e| format!("encodeur : {e}"))?;
            if flags & CODEC_CONFIG != 0 {
                header = data;
            } else if !data.is_empty() {
                let key = h264::is_keyframe(&data);
                // Chaque image complète doit pouvoir démarrer un décodeur.
                let data = if key { [&header[..], &data].concat() } else { data };
                if sender.push(data, key).is_err() {
                    return Ok(());
                }
            }
        }
        let Ok(orders) = sender.orders() else { return Ok(()) };
        let mut params = MediaFormat::new();
        let wanted = sender.bitrate();
        if wanted != bitrate {
            bitrate = wanted;
            params.set_i32("video-bitrate", wanted as i32 * 1000);
        }
        if orders.keyframe {
            params.set_i32("request-sync", 0);
        }
        if orders.keyframe || orders.bitrate_kbps.is_some() || params.i32("video-bitrate").is_some() {
            let _ = codec.set_parameters(params);
        }
    }
    Ok(())
}

/// Essaie les réglages demandés, puis des variantes acceptées par davantage de téléphones.
fn open(
    settings: &StreamSettings,
    (sw, sh): (u32, u32),
    kbps: u32,
) -> Result<(MediaCodec, NativeWindow, u32, u32), String> {
    let mut error = "taille d'écran inconnue".to_owned();
    if sw == 0 || sh == 0 {
        return Err(error);
    }
    let mut s = settings.clone();
    loop {
        let (w, h) = s.output_size(sw, sh);
        for tuned in [true, false] {
            match try_open(&s, w, h, kbps, tuned) {
                Ok((codec, surface)) => return Ok((codec, surface, w, h)),
                Err(e) => {
                    log::warn!("encodeur refusé en {w}x{h} (optimisé : {tuned}) : {e}");
                    error = e;
                }
            }
        }
        let short = w.min(h);
        if short <= 360 {
            return Err(format!("aucun encodeur vidéo utilisable ({error})"));
        }
        s.short_side = (short * 3 / 4) as u16;
    }
}

fn try_open(
    s: &StreamSettings,
    w: u32,
    h: u32,
    kbps: u32,
    tuned: bool,
) -> Result<(MediaCodec, NativeWindow), String> {
    let codec = MediaCodec::from_encoder_type("video/avc").ok_or("pas d'encodeur H.264")?;
    let mut f = MediaFormat::new();
    f.set_str("mime", "video/avc");
    f.set_i32("width", w as i32);
    f.set_i32("height", h as i32);
    f.set_i32("color-format", COLOR_FORMAT_SURFACE);
    f.set_i32("bitrate", kbps as i32 * 1000);
    f.set_i32("frame-rate", s.fps as i32);
    f.set_i32("i-frame-interval", s.keyframe_secs as i32);
    f.set_f32("max-fps-to-encoder", s.fps as f32);
    // Un écran immobile ne produit rien : répéter l'image affine sa qualité.
    f.set_i64("repeat-previous-frame-after", 100_000);
    f.set_i32("color-standard", 1); // BT.709
    f.set_i32("color-range", 2); // limitée
    f.set_i32("color-transfer", 3); // SDR
    if tuned {
        f.set_i32("priority", 0); // temps réel
        f.set_i32("latency", 1);
        f.set_i32("max-bframes", 0);
        f.set_i32("bitrate-mode", 2); // débit constant
    }
    let e = |e| format!("{e}");
    codec.configure(&f, None, MediaCodecDirection::Encoder).map_err(e)?;
    let surface = codec.create_input_surface().map_err(e)?;
    codec.start().map_err(e)?;
    Ok((codec, surface))
}
