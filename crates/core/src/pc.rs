//! Côté PC : attend un téléphone, vérifie le code, transmet les images reçues.

use crate::{
    PcMsg, PhoneMsg, StreamSettings, discovery,
    secure::{self, SecureReader, SecureWriter},
};
use std::{
    hash::{BuildHasher, Hasher, RandomState},
    io,
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

const MAX_WRONG_CODES: u32 = 5;
const MAX_PENDING: usize = 8;

pub enum Event {
    Connected { name: String },
    Video { width: u32, height: u32 },
    Frame { seq: u64, key: bool, data: Vec<u8>, received: Instant },
    Disconnected,
    /// Trop de mauvais codes : le code affiché vient de changer.
    CodeRenewed,
}

struct Active {
    stream: TcpStream,
    writer: Mutex<SecureWriter<TcpStream>>,
}

pub struct Server {
    code: Mutex<String>,
    new_code: Box<dyn Fn() -> String + Send + Sync>,
    wrong: AtomicU32,
    pending: AtomicUsize,
    settings: Mutex<StreamSettings>,
    active: Mutex<Option<Arc<Active>>>,
    on_event: Box<dyn Fn(Event) + Send + Sync>,
    epoch: Instant,
    pub rtt_ms: AtomicU32,
    pub bitrate_kbps: AtomicU32,
}

impl Server {
    pub fn start(
        port: u16,
        pc_name: String,
        settings: StreamSettings,
        new_code: impl Fn() -> String + Send + Sync + 'static,
        on_event: impl Fn(Event) + Send + Sync + 'static,
    ) -> io::Result<Arc<Self>> {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))?;
        let port = listener.local_addr()?.port();
        let udp = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port))?;
        let id = RandomState::new().build_hasher().finish() as u32;
        std::thread::spawn(move || discovery::answer(udp, port, &pc_name, id));
        let server = Arc::new(Self {
            code: Mutex::new(new_code()),
            new_code: Box::new(new_code),
            wrong: AtomicU32::new(0),
            pending: AtomicUsize::new(0),
            settings: Mutex::new(settings),
            active: Mutex::new(None),
            on_event: Box::new(on_event),
            epoch: Instant::now(),
            rtt_ms: AtomicU32::new(0),
            bitrate_kbps: AtomicU32::new(0),
        });
        let s = server.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                };
                if s.pending.fetch_add(1, Relaxed) >= MAX_PENDING {
                    s.pending.fetch_sub(1, Relaxed);
                    continue;
                }
                let s = s.clone();
                std::thread::spawn(move || s.handle(stream));
            }
        });
        let s = server.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(1));
                s.send(&PcMsg::Ping(s.epoch.elapsed().as_micros() as u64));
            }
        });
        Ok(server)
    }

    pub fn code(&self) -> String {
        self.code.lock().unwrap().clone()
    }

    pub fn renew_code(&self) {
        *self.code.lock().unwrap() = (self.new_code)();
        self.wrong.store(0, Relaxed);
    }

    pub fn set_settings(&self, s: StreamSettings) {
        *self.settings.lock().unwrap() = s.clone();
        self.send(&PcMsg::Settings(s));
    }

    pub fn ack(&self, seq: u64) {
        self.send(&PcMsg::Ack(seq));
    }

    pub fn request_keyframe(&self) {
        self.send(&PcMsg::KeyframeRequest);
    }

    pub fn disconnect(&self) {
        self.send(&PcMsg::Bye);
        if let Some(a) = self.active.lock().unwrap().as_ref() {
            let _ = a.stream.shutdown(Shutdown::Both);
        }
    }

    fn send(&self, msg: &PcMsg) {
        let active = self.active.lock().unwrap().clone();
        if let Some(a) = active
            && a.writer.lock().unwrap().send(msg).is_err()
        {
            let _ = a.stream.shutdown(Shutdown::Both);
        }
    }

    fn handle(&self, stream: TcpStream) {
        let accepted = self.accept(stream);
        self.pending.fetch_sub(1, Relaxed);
        if let Ok((reader, name)) = accepted {
            (self.on_event)(Event::Connected { name });
            let _ = self.read_loop(reader);
            if let Some(a) = self.active.lock().unwrap().take() {
                let _ = a.stream.shutdown(Shutdown::Both);
            }
            (self.on_event)(Event::Disconnected);
        }
    }

    fn accept(&self, stream: TcpStream) -> io::Result<(SecureReader<TcpStream>, String)> {
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        let code = self.code();
        let busy = self.active.lock().unwrap().is_some();
        let (mut reader, mut writer) = secure::handshake_pc(stream.try_clone()?, stream.try_clone()?, &code, busy)?;
        let name = match reader.recv() {
            Ok(PhoneMsg::Hello { name }) => name.chars().filter(|c| !c.is_control()).take(40).collect(),
            Ok(_) => return Err(io::ErrorKind::InvalidData.into()),
            Err(e) => {
                if e.kind() == io::ErrorKind::PermissionDenied
                    && self.wrong.fetch_add(1, Relaxed) + 1 >= MAX_WRONG_CODES
                {
                    self.renew_code();
                    (self.on_event)(Event::CodeRenewed);
                }
                return Err(e);
            }
        };
        self.wrong.store(0, Relaxed);
        reader.trust_peer();
        let mut active = self.active.lock().unwrap();
        if active.is_some() {
            return Err(io::ErrorKind::ConnectionRefused.into());
        }
        let settings = self.settings.lock().unwrap().clone();
        self.rtt_ms.store(0, Relaxed);
        self.bitrate_kbps.store(settings.bitrate_kbps, Relaxed);
        writer.send(&PcMsg::Welcome(settings))?;
        *active = Some(Arc::new(Active { stream, writer: Mutex::new(writer) }));
        Ok((reader, name))
    }

    fn read_loop(&self, mut reader: SecureReader<TcpStream>) -> io::Result<()> {
        loop {
            match reader.recv()? {
                PhoneMsg::Frame { seq, key, data } => {
                    (self.on_event)(Event::Frame { seq, key, data, received: Instant::now() })
                }
                PhoneMsg::Video { width, height } => (self.on_event)(Event::Video { width, height }),
                PhoneMsg::Pong(t) => {
                    let us = (self.epoch.elapsed().as_micros() as u64).saturating_sub(t);
                    self.rtt_ms.store((us / 1000) as u32, Relaxed);
                }
                PhoneMsg::Bitrate(b) => self.bitrate_kbps.store(b, Relaxed),
                PhoneMsg::Hello { .. } => {}
                PhoneMsg::Bye => return Ok(()),
            }
        }
    }
}
