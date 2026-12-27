//! Tout ce que le téléphone et le PC ont en commun : messages, découverte sur
//! le réseau local, chiffrement et contrôle du débit.

pub mod discovery;
pub mod h264;
pub mod pc;
pub mod phone;
pub mod rate;
pub mod secure;

use serde::{Deserialize, Serialize};

/// Port TCP (flux) et UDP (découverte) écouté par le PC.
pub const PORT: u16 = 47800;
/// À incrémenter dès qu'un message change de forme.
pub const PROTOCOL_VERSION: u8 = 1;
pub const CODE_LEN: usize = 6;

/// Réglages choisis sur le PC et appliqués par le téléphone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamSettings {
    /// Petit côté de l'image en pixels ; 0 = définition native du téléphone.
    pub short_side: u16,
    pub fps: u16,
    pub bitrate_kbps: u32,
    pub keyframe_secs: u8,
    /// Baisse automatiquement le débit quand le Wi-Fi ne suit plus.
    pub adaptive: bool,
}

impl Default for StreamSettings {
    fn default() -> Self {
        Self { short_side: 1080, fps: 60, bitrate_kbps: 12_000, keyframe_secs: 5, adaptive: true }
    }
}

impl StreamSettings {
    /// Le réseau peut transmettre n'importe quoi : on borne avant d'utiliser.
    pub fn sanitized(mut self) -> Self {
        if self.short_side != 0 {
            self.short_side = self.short_side.clamp(240, 2160);
        }
        self.fps = self.fps.clamp(5, 144);
        self.bitrate_kbps = self.bitrate_kbps.clamp(300, 100_000);
        self.keyframe_secs = self.keyframe_secs.clamp(1, 30);
        self
    }

    /// Taille d'encodage pour un écran `src_w` x `src_h`, en multiples de 16
    /// (exigence de nombreux encodeurs matériels), sans jamais agrandir.
    pub fn output_size(&self, src_w: u32, src_h: u32) -> (u32, u32) {
        let short = src_w.min(src_h).max(1);
        let wanted = if self.short_side == 0 { short } else { short.min(self.short_side as u32) };
        let align = |v: u32| (((v as u64 * wanted as u64 / short as u64) as u32 + 8) / 16 * 16).max(16);
        (align(src_w), align(src_h))
    }
}

/// Téléphone -> PC
#[derive(Debug, Serialize, Deserialize)]
pub enum PhoneMsg {
    Hello { name: String },
    /// Annonce la taille des images qui suivent.
    Video { width: u32, height: u32 },
    Frame {
        seq: u64,
        key: bool,
        #[serde(with = "serde_bytes")]
        data: Vec<u8>,
    },
    Pong(u64),
    /// Débit réellement demandé à l'encodeur (kbit/s).
    Bitrate(u32),
    Bye,
}

/// PC -> téléphone
#[derive(Debug, Serialize, Deserialize)]
pub enum PcMsg {
    Welcome(StreamSettings),
    Settings(StreamSettings),
    /// Image reçue et décodée.
    Ack(u64),
    KeyframeRequest,
    Ping(u64),
    Bye,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_size_scales_and_aligns() {
        let s = |short_side| StreamSettings { short_side, ..Default::default() };
        assert_eq!(s(720).output_size(1080, 2400), (720, 1600));
        assert_eq!(s(720).output_size(2400, 1080), (1600, 720));
        assert_eq!(s(0).output_size(1440, 3200), (1440, 3200));
        // jamais d'agrandissement
        assert_eq!(s(1440).output_size(720, 1600), (720, 1600));
        let (w, h) = s(1080).output_size(1080, 2340);
        assert_eq!((w % 16, h % 16), (0, 0));
    }

    #[test]
    fn settings_are_bounded() {
        let s = StreamSettings { short_side: 1, fps: 0, bitrate_kbps: u32::MAX, keyframe_secs: 0, adaptive: true }
            .sanitized();
        assert_eq!((s.short_side, s.fps, s.bitrate_kbps, s.keyframe_secs), (240, 5, 100_000, 1));
    }
}
