//! Liaison chiffrée établie à partir du code à 6 chiffres.
//!
//! SPAKE2 transforme un code court en clé forte : quelqu'un qui espionne le
//! Wi-Fi ne peut pas retrouver le code hors ligne, et chaque essai demande une
//! nouvelle connexion au PC (qui change le code après plusieurs erreurs).

use crate::PROTOCOL_VERSION;
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce, aead::AeadInPlace};
use hkdf::Hkdf;
use serde::{Serialize, de::DeserializeOwned};
use sha2::Sha256;
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::io::{self, Read, Write};

const MAGIC: &[u8; 4] = b"MTEL";
const SPAKE_LEN: usize = 33;
const TAG_LEN: usize = 16;
const MAX_RECORD: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Status {
    Ready = 0,
    Busy = 1,
    BadVersion = 2,
}

pub struct SecureWriter<W> {
    inner: W,
    cipher: ChaCha20Poly1305,
    counter: u64,
    buf: Vec<u8>,
}

pub struct SecureReader<R> {
    inner: R,
    cipher: ChaCha20Poly1305,
    counter: u64,
    buf: Vec<u8>,
    /// Petite limite tant que l'autre côté n'a pas prouvé qu'il a le code.
    pub max_record: usize,
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_owned())
}

fn nonce(counter: u64) -> Nonce {
    let mut n = [0u8; 12];
    n[4..].copy_from_slice(&counter.to_be_bytes());
    n.into()
}

impl<W: Write> SecureWriter<W> {
    pub fn send<T: Serialize>(&mut self, msg: &T) -> io::Result<()> {
        self.buf.clear();
        self.buf.extend_from_slice(&[0; 4]);
        let mut buf = postcard::to_extend(msg, std::mem::take(&mut self.buf)).map_err(io::Error::other)?;
        let tag = self
            .cipher
            .encrypt_in_place_detached(&nonce(self.counter), b"", &mut buf[4..])
            .map_err(|_| invalid("chiffrement impossible"))?;
        self.counter += 1;
        buf.extend_from_slice(&tag);
        let len = (buf.len() - 4) as u32;
        buf[..4].copy_from_slice(&len.to_be_bytes());
        let res = self.inner.write_all(&buf);
        self.buf = buf;
        res
    }
}

impl<R: Read> SecureReader<R> {
    pub fn recv<T: DeserializeOwned>(&mut self) -> io::Result<T> {
        let mut len = [0u8; 4];
        self.inner.read_exact(&mut len)?;
        let len = u32::from_be_bytes(len) as usize;
        if len < TAG_LEN || len > self.max_record {
            return Err(invalid("taille de message invalide"));
        }
        self.buf.resize(len, 0);
        self.inner.read_exact(&mut self.buf)?;
        let (body, tag) = self.buf.split_at_mut(len - TAG_LEN);
        self.cipher
            .decrypt_in_place_detached(&nonce(self.counter), b"", body, (&*tag).into())
            .map_err(|_| io::Error::new(io::ErrorKind::PermissionDenied, "message non authentique"))?;
        self.counter += 1;
        postcard::from_bytes(body).map_err(|_| invalid("message illisible"))
    }

    pub fn trust_peer(&mut self) {
        self.max_record = MAX_RECORD;
    }
}

fn ids() -> (Identity, Identity) {
    (Identity::new(b"mirotel-phone"), Identity::new(b"mirotel-pc"))
}

fn derive<R, W>(secret: &[u8], r: R, w: W, phone: bool) -> (SecureReader<R>, SecureWriter<W>) {
    let hk = Hkdf::<Sha256>::new(None, secret);
    let key = |info: &[u8]| {
        let mut k = [0u8; 32];
        hk.expand(info, &mut k).expect("longueur valide");
        ChaCha20Poly1305::new(&k.into())
    };
    let (up, down) = (key(b"mirotel phone->pc"), key(b"mirotel pc->phone"));
    let (rx, tx) = if phone { (down, up) } else { (up, down) };
    (
        SecureReader { inner: r, cipher: rx, counter: 0, buf: Vec::new(), max_record: 4096 },
        SecureWriter { inner: w, cipher: tx, counter: 0, buf: Vec::new() },
    )
}

/// Côté téléphone. L'erreur contient le statut quand le PC refuse poliment.
pub fn handshake_phone<R: Read, W: Write>(
    mut r: R,
    mut w: W,
    code: &str,
) -> io::Result<Result<(SecureReader<R>, SecureWriter<W>), Status>> {
    let (a, b) = ids();
    let (state, msg) = Spake2::<Ed25519Group>::start_a(&Password::new(code.as_bytes()), &a, &b);
    let mut hello = MAGIC.to_vec();
    hello.push(PROTOCOL_VERSION);
    hello.extend_from_slice(&msg);
    w.write_all(&hello)?;

    let mut status = [0u8; 1];
    r.read_exact(&mut status)?;
    match status[0] {
        0 => {}
        1 => return Ok(Err(Status::Busy)),
        _ => return Ok(Err(Status::BadVersion)),
    }
    let mut theirs = [0u8; SPAKE_LEN];
    r.read_exact(&mut theirs)?;
    let secret = state.finish(&theirs).map_err(|_| invalid("échange de clé invalide"))?;
    Ok(Ok(derive(&secret, r, w, true)))
}

/// Côté PC. Le code n'est pas encore vérifié au retour : il l'est quand le
/// premier message du téléphone se déchiffre.
pub fn handshake_pc<R: Read, W: Write>(
    mut r: R,
    mut w: W,
    code: &str,
    busy: bool,
) -> io::Result<(SecureReader<R>, SecureWriter<W>)> {
    let mut head = [0u8; 5];
    r.read_exact(&mut head)?;
    if &head[..4] != MAGIC {
        return Err(invalid("protocole inconnu"));
    }
    let refuse = if head[4] != PROTOCOL_VERSION {
        Some(Status::BadVersion)
    } else if busy {
        Some(Status::Busy)
    } else {
        None
    };
    let mut theirs = [0u8; SPAKE_LEN];
    r.read_exact(&mut theirs)?;
    if let Some(s) = refuse {
        w.write_all(&[s as u8])?;
        return Err(invalid("connexion refusée"));
    }
    let (a, b) = ids();
    let (state, msg) = Spake2::<Ed25519Group>::start_b(&Password::new(code.as_bytes()), &a, &b);
    let secret = state.finish(&theirs).map_err(|_| invalid("échange de clé invalide"))?;
    let mut reply = vec![Status::Ready as u8];
    reply.extend_from_slice(&msg);
    w.write_all(&reply)?;
    Ok(derive(&secret, r, w, false))
}
