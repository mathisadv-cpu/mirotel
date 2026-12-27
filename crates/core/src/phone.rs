//! Côté téléphone : connexion au PC et envoi des images encodées.

use crate::{
    PcMsg, PhoneMsg, StreamSettings,
    rate::RateControl,
    secure::{self, SecureReader, SecureWriter, Status},
};
use std::{
    io,
    net::{Shutdown, TcpStream, ToSocketAddrs},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

const SILENCE: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectError {
    Unreachable,
    WrongCode,
    Busy,
    BadVersion,
}

pub struct Link {
    stream: TcpStream,
    writer: Mutex<SecureWriter<TcpStream>>,
    settings: Mutex<StreamSettings>,
    rate: Mutex<RateControl>,
    want_key: AtomicBool,
    closed: AtomicBool,
}

impl Link {
    pub fn connect(host: &str, port: u16, code: &str, phone_name: &str) -> Result<Arc<Self>, ConnectError> {
        let unreachable = |_| ConnectError::Unreachable;
        let addr = (host, port).to_socket_addrs().map_err(unreachable)?.next().ok_or(ConnectError::Unreachable)?;
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(4)).map_err(unreachable)?;
        let setup = || -> io::Result<_> {
            stream.set_nodelay(true)?;
            stream.set_read_timeout(Some(SILENCE))?;
            stream.set_write_timeout(Some(SILENCE))?;
            Ok((stream.try_clone()?, stream.try_clone()?))
        };
        let (r, w) = setup().map_err(unreachable)?;
        let (mut reader, mut writer) = match secure::handshake_phone(r, w, code).map_err(unreachable)? {
            Ok(ok) => ok,
            Err(Status::Busy) => return Err(ConnectError::Busy),
            Err(_) => return Err(ConnectError::BadVersion),
        };
        writer.send(&PhoneMsg::Hello { name: phone_name.into() }).map_err(unreachable)?;
        // Un PC qui n'a pas pu déchiffrer notre message ferme la connexion.
        let Ok(PcMsg::Welcome(settings)) = reader.recv() else { return Err(ConnectError::WrongCode) };
        reader.trust_peer();
        let settings = settings.sanitized();
        let link = Arc::new(Self {
            stream,
            writer: Mutex::new(writer),
            rate: Mutex::new(RateControl::new(settings.bitrate_kbps, settings.adaptive, Instant::now())),
            settings: Mutex::new(settings),
            want_key: AtomicBool::new(false),
            closed: AtomicBool::new(false),
        });
        let l = link.clone();
        std::thread::spawn(move || {
            let _ = l.read_loop(reader);
            l.close();
        });
        Ok(link)
    }

    fn read_loop(&self, mut reader: SecureReader<TcpStream>) -> io::Result<()> {
        loop {
            match reader.recv()? {
                PcMsg::Welcome(s) | PcMsg::Settings(s) => {
                    let s = s.sanitized();
                    self.rate.lock().unwrap().set_target(s.bitrate_kbps, s.adaptive, Instant::now());
                    *self.settings.lock().unwrap() = s;
                }
                PcMsg::Ack(seq) => self.rate.lock().unwrap().on_ack(seq),
                PcMsg::KeyframeRequest => self.want_key.store(true, Relaxed),
                PcMsg::Ping(t) => self.send(&PhoneMsg::Pong(t))?,
                PcMsg::Bye => return Ok(()),
            }
        }
    }

    pub fn send(&self, msg: &PhoneMsg) -> io::Result<()> {
        self.writer.lock().unwrap().send(msg)
    }

    pub fn settings(&self) -> StreamSettings {
        self.settings.lock().unwrap().clone()
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Relaxed)
    }

    pub fn close(&self) {
        if !self.closed.swap(true, Relaxed) {
            // Ne pas attendre un envoi bloqué : la fermeture le débloquera.
            if let Ok(mut w) = self.writer.try_lock() {
                let _ = self.stream.set_write_timeout(Some(Duration::from_millis(300)));
                let _ = w.send(&PhoneMsg::Bye);
            }
            let _ = self.stream.shutdown(Shutdown::Both);
        }
    }
}

/// Ce que l'encodeur doit faire après l'envoi d'une image.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct EncoderOrders {
    pub keyframe: bool,
    pub bitrate_kbps: Option<u32>,
}

/// Envoie les images dans l'ordre, et saute celles qui arriveraient trop tard.
pub struct FrameSender {
    link: Arc<Link>,
    seq: u64,
    skipping: bool,
    last_request: Option<Instant>,
    announced: u32,
}

impl FrameSender {
    pub fn new(link: Arc<Link>) -> Self {
        Self { link, seq: 0, skipping: true, last_request: None, announced: 0 }
    }

    pub fn start_video(&mut self, width: u32, height: u32) -> io::Result<()> {
        self.skipping = true;
        self.link.send(&PhoneMsg::Video { width, height })
    }

    pub fn bitrate(&self) -> u32 {
        self.link.rate.lock().unwrap().current()
    }

    pub fn push(&mut self, data: Vec<u8>, key: bool) -> io::Result<()> {
        let now = Instant::now();
        {
            let mut rate = self.link.rate.lock().unwrap();
            if rate.stalled(now) {
                self.skipping = true;
            }
            // Après un trou, seule une image complète est décodable.
            if self.skipping && !(key && !rate.stalled(now)) {
                return Ok(());
            }
            self.skipping = false;
            self.seq += 1;
            rate.on_sent(self.seq, now);
        }
        self.link.send(&PhoneMsg::Frame { seq: self.seq, key, data })
    }

    /// À appeler régulièrement, même sans nouvelle image.
    pub fn orders(&mut self) -> io::Result<EncoderOrders> {
        let now = Instant::now();
        let (bitrate_kbps, current, drained) = {
            let mut rate = self.link.rate.lock().unwrap();
            (rate.update(now), rate.current(), rate.drained())
        };
        if current != self.announced {
            self.announced = current;
            self.link.send(&PhoneMsg::Bitrate(current))?;
        }
        let asked = self.link.want_key.swap(false, Relaxed);
        let retry = self.last_request.is_none_or(|t| now - t > Duration::from_millis(500));
        let keyframe = asked || (self.skipping && drained && retry);
        if keyframe {
            self.last_request = Some(now);
        }
        Ok(EncoderOrders { keyframe, bitrate_kbps })
    }
}
