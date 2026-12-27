use crate::{
    config::Config,
    decoder::Decoder,
    update::{self, State, Updater},
    video::{Mailbox, VideoView},
};
use eframe::egui::{
    self, Align, Align2, Button, CentralPanel, Color32, ComboBox, CornerRadius, FontId, Frame, Key, Layout, Margin,
    Panel, Rect, RichText, ScrollArea, Slider, Stroke, Ui, Vec2, ViewportCommand, vec2,
};
use mirotel_core::{
    PORT, StreamSettings, discovery,
    pc::{Event, Server},
};
use std::{
    sync::{
        Arc, Mutex, OnceLock,
        atomic::Ordering::Relaxed,
        mpsc::{Receiver, channel},
    },
    time::{Duration, Instant},
};

pub const HOME_SIZE: [f32; 2] = [940.0, 660.0];
const PANEL_WIDTH: f32 = 320.0;
const BG: Color32 = Color32::from_rgb(0x10, 0x17, 0x29);
const CARD: Color32 = Color32::from_rgb(0x1A, 0x24, 0x3D);
const FIELD: Color32 = Color32::from_rgb(0x2A, 0x37, 0x57);
const ACCENT: Color32 = Color32::from_rgb(0xFF, 0xB7, 0x03);
const TEXT: Color32 = Color32::from_rgb(0xE8, 0xEC, 0xF5);
const MUTED: Color32 = Color32::from_rgb(0xA3, 0xAF, 0xC9);

const RESOLUTIONS: [(u16, &str); 6] = [
    (480, "480p"),
    (720, "720p (HD)"),
    (1080, "1080p (Full HD)"),
    (1440, "1440p (2K)"),
    (2160, "2160p (4K)"),
    (0, "Native du téléphone"),
];
const FPS: [u16; 8] = [15, 24, 30, 45, 60, 90, 120, 144];
const PRESETS: [(&str, &str, u16, u16, u32); 4] = [
    ("Wi-Fi faible", "480p, 30 images/s, 2 Mbit/s", 480, 30, 2_000),
    ("Fluide", "720p, 60 images/s, 6 Mbit/s", 720, 60, 6_000),
    ("Équilibré", "1080p, 60 images/s, 12 Mbit/s", 1080, 60, 12_000),
    ("Qualité", "Définition native, 60 images/s, 30 Mbit/s", 0, 60, 30_000),
];

/// Ce que le réseau et le décodeur font savoir à la fenêtre.
#[derive(Default)]
struct Live {
    phone: Option<String>,
    video_size: Option<(u32, u32)>,
    got_picture: bool,
    code_renewed: bool,
    lost: bool,
    decoder_error: Option<String>,
    stats: Stats,
}

#[derive(Clone, Copy, Default)]
struct Stats {
    fps: f32,
    mbps: f32,
    decode_ms: f32,
}

pub struct App {
    config: Config,
    sent: StreamSettings,
    edited: Option<Instant>,
    server: Result<Arc<Server>, String>,
    live: Arc<Mutex<Live>>,
    view: VideoView,
    updater: Updater,
    last_check: Instant,
    install_error: Option<String>,
    panel_open: bool,
    fullscreen: bool,
    was_streaming: bool,
    fitted: Option<(u32, u32, i32)>,
    last_mouse: Instant,
    ips: Vec<std::net::Ipv4Addr>,
    ips_at: Instant,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, String> {
        style(&cc.egui_ctx);
        let config = Config::load();
        let gl = cc.gl.as_ref().ok_or("OpenGL est indisponible sur ce PC")?;
        let mailbox = Mailbox::default();
        let view = VideoView::new(gl, mailbox.clone())?;
        let live = Arc::new(Mutex::new(Live::default()));

        let (tx, rx) = channel();
        let pc_name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into());
        let new_code = || match std::env::var("MIROTEL_CODE") {
            // Code imposé pour les essais, jamais dans la version distribuée.
            Ok(code) if cfg!(debug_assertions) => code,
            _ => format!("{:06}", rand::random_range(0..1_000_000)),
        };
        let server = Server::start(PORT, pc_name, config.stream.clone(), new_code, move |e| drop(tx.send(e)))
            .map_err(|e| format!("Le port {PORT} est déjà utilisé. MiroTel est peut-être déjà ouvert. ({e})"));
        if let Ok(server) = &server {
            let (server, live, ctx) = (server.clone(), live.clone(), cc.egui_ctx.clone());
            std::thread::spawn(move || receive(rx, &server, &live, &mailbox, &ctx));
        }

        let ctx = cc.egui_ctx.clone();
        let updater = Updater::new(move || ctx.request_repaint());
        if config.auto_update {
            updater.check(true);
        }
        let now = Instant::now();
        Ok(Self {
            sent: config.stream.clone(),
            config,
            edited: None,
            server,
            live,
            view,
            updater,
            last_check: now,
            install_error: None,
            panel_open: true,
            fullscreen: false,
            was_streaming: false,
            fitted: None,
            last_mouse: now,
            ips: discovery::local_ips(),
            ips_at: now,
        })
    }

    fn housekeeping(&mut self, ctx: &egui::Context, streaming: bool) {
        // Envoyer les réglages une fois que la souris a fini de bouger.
        if self.config.stream != self.sent {
            let since = *self.edited.get_or_insert_with(Instant::now);
            if since.elapsed() > Duration::from_millis(250) && !ctx.input(|i| i.pointer.any_down()) {
                self.sent = self.config.stream.clone();
                self.edited = None;
                if let Ok(s) = &self.server {
                    s.set_settings(self.sent.clone());
                }
                self.config.save();
            }
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.config.auto_update && self.last_check.elapsed() > Duration::from_secs(6 * 3600) {
            self.last_check = Instant::now();
            self.updater.check(true);
        }
        if self.ips_at.elapsed() > Duration::from_secs(5) {
            (self.ips, self.ips_at) = (discovery::local_ips(), Instant::now());
        }
        if streaming != self.was_streaming {
            self.was_streaming = streaming;
            keep_display_on(streaming);
            self.fitted = None;
            self.panel_open = !streaming;
            self.view.clear();
            if !streaming {
                self.set_fullscreen(ctx, false);
                if self.config.fit_window {
                    ctx.send_viewport_cmd(ViewportCommand::InnerSize(HOME_SIZE.into()));
                }
            }
        }
        if streaming {
            if ctx.input(|i| i.key_pressed(Key::F11) || i.pointer.button_double_clicked(egui::PointerButton::Primary)) {
                self.set_fullscreen(ctx, !self.fullscreen);
            }
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.set_fullscreen(ctx, false);
            }
            if ctx.input(|i| i.pointer.delta() != Vec2::ZERO || i.pointer.any_down()) {
                self.last_mouse = Instant::now();
            }
        }
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        if self.fullscreen != on {
            self.fullscreen = on;
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(on));
        }
    }

    /// Donne à la fenêtre les proportions du téléphone, une fois par orientation.
    fn fit_window(&mut self, ctx: &egui::Context, size: (u32, u32)) {
        let shape = (size.0, size.1, self.config.quarter_turns);
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if !self.config.fit_window || self.fullscreen || maximized || self.fitted == Some(shape) {
            return;
        }
        self.fitted = Some(shape);
        let monitor = ctx.input(|i| i.viewport().monitor_size).unwrap_or(vec2(1280.0, 720.0));
        let size = turned(size, self.config.quarter_turns);
        let scale = (monitor.y * 0.82 / size.y).min(monitor.x * 0.6 / size.x);
        let panel = if self.panel_open { PANEL_WIDTH } else { 0.0 };
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(size * scale + vec2(panel, 0.0)));
    }

    fn home(&mut self, ui: &mut Ui) {
        let (renewed, lost) = {
            let l = self.live.lock().unwrap();
            (l.code_renewed, l.lost)
        };
        ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(12.0);
            ui.heading("Affichez votre téléphone ici");
            ui.add_space(4.0);
            ui.colored_label(MUTED, "Le téléphone et ce PC doivent être sur le même réseau Wi-Fi.");
            ui.add_space(20.0);
            let server = match &self.server {
                Ok(s) => s.clone(),
                Err(e) => {
                    ui.colored_label(ACCENT, e);
                    return;
                }
            };
            if lost {
                note(ui, "Le téléphone s'est déconnecté.");
            }
            if renewed {
                note(ui, "Trop de mauvais codes : un nouveau code a été créé.");
            }
            card(ui, |ui| {
                ui.colored_label(MUTED, "Code à saisir sur le téléphone");
                let code = server.code();
                ui.label(
                    RichText::new(format!("{} {}", &code[..3], &code[3..]))
                        .font(FontId::monospace(60.0))
                        .color(ACCENT),
                );
                if ui.button("Changer le code").clicked() {
                    server.renew_code();
                    self.live.lock().unwrap().code_renewed = false;
                }
            });
            ui.add_space(16.0);
            for (i, step) in [
                "Ouvrez MiroTel sur le téléphone.",
                "Choisissez ce PC dans la liste et saisissez le code.",
                "Acceptez le partage de l'écran.",
            ]
            .iter()
            .enumerate()
            {
                ui.horizontal(|ui| {
                    ui.colored_label(ACCENT, format!("{}.", i + 1));
                    ui.label(*step);
                });
                ui.add_space(4.0);
            }
            ui.add_space(12.0);
            let ips: Vec<String> = self.ips.iter().map(|i| i.to_string()).collect();
            let text = if ips.is_empty() {
                "Ce PC n'est connecté à aucun réseau local.".to_owned()
            } else {
                format!("PC absent de la liste ? Saisissez son adresse : {}", ips.join(" ou "))
            };
            ui.colored_label(MUTED, text);
        });
    }

    fn video(&mut self, ui: &mut Ui, name: &str, size: Option<(u32, u32)>, got_picture: bool) {
        let area = ui.max_rect();
        ui.painter().rect_filled(area, 0.0, Color32::BLACK);
        let Some(size) = size.filter(|_| got_picture) else {
            ui.painter().text(
                area.center(),
                Align2::CENTER_CENTER,
                format!("{name} est connecté.\nAcceptez le partage d'écran sur le téléphone."),
                FontId::proportional(18.0),
                TEXT,
            );
            self.toolbar(ui, area, true);
            return;
        };
        self.fit_window(ui.ctx(), size);
        let turns = self.config.quarter_turns;
        let shape = turned(size, turns);
        let scale = (area.width() / shape.x).min(area.height() / shape.y);
        self.view.paint(ui, Rect::from_center_size(area.center(), shape * scale), turns);

        let active = self.last_mouse.elapsed() < Duration::from_secs(2);
        self.toolbar(ui, area, active);
        if !active && self.fullscreen {
            ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        }
        if self.config.show_stats
            && let Ok(server) = &self.server
        {
            let s = self.live.lock().unwrap().stats;
            let text = format!(
                "{}x{}   {:.0} images/s\n{:.1} Mbit/s (limite {:.1})\nréseau {} ms   décodage {:.1} ms",
                size.0,
                size.1,
                s.fps,
                s.mbps,
                server.bitrate_kbps.load(Relaxed) as f32 / 1000.0,
                server.rtt_ms.load(Relaxed),
                s.decode_ms
            );
            let galley = ui.painter().layout_no_wrap(text, FontId::monospace(12.0), TEXT);
            let at = area.left_bottom() + vec2(10.0, -10.0 - galley.size().y);
            let back = Rect::from_min_size(at, galley.size()).expand(6.0);
            ui.painter().rect_filled(back, 6.0, Color32::from_black_alpha(190));
            ui.painter().galley(at, galley, TEXT);
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, area: Rect, visible: bool) {
        if !visible {
            return;
        }
        let bar = Rect::from_min_size(area.min, vec2(area.width(), 48.0));
        ui.painter().rect_filled(bar, 0.0, Color32::from_black_alpha(200));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink2(vec2(10.0, 8.0))));
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if ui.button("Réglages").clicked() {
                self.panel_open = !self.panel_open;
            }
            if ui.button("Pivoter").clicked() {
                self.config.quarter_turns = (self.config.quarter_turns + 1) % 4;
                self.config.save();
            }
            let label = if self.fullscreen { "Réduire" } else { "Plein écran" };
            if ui.button(label).on_hover_text("F11 ou double-clic").clicked() {
                self.set_fullscreen(ui.ctx(), !self.fullscreen);
            }
            if ui.button("Arrêter").clicked()
                && let Ok(s) = &self.server
            {
                s.disconnect();
            }
        });
    }

    fn settings(&mut self, ui: &mut Ui) {
        ScrollArea::vertical().show(ui, |ui| {
            section(ui, "Profils");
            ui.columns(2, |cols| {
                for (i, (name, detail, short_side, fps, bitrate_kbps)) in PRESETS.into_iter().enumerate() {
                    let s = &mut self.config.stream;
                    let on = (s.short_side, s.fps, s.bitrate_kbps) == (short_side, fps, bitrate_kbps);
                    let ui = &mut cols[i % 2];
                    let text = RichText::new(name).color(if on { BG } else { TEXT });
                    let button = Button::new(text).fill(if on { ACCENT } else { FIELD });
                    if ui.add_sized([ui.available_width(), 32.0], button).on_hover_text(detail).clicked() {
                        (s.short_side, s.fps, s.bitrate_kbps) = (short_side, fps, bitrate_kbps);
                    }
                }
            });

            section(ui, "Image");
            let s = &mut self.config.stream;
            row(ui, "Résolution", |ui| {
                let current = RESOLUTIONS.iter().find(|r| r.0 == s.short_side).map_or("Personnalisée", |r| r.1);
                ComboBox::from_id_salt("resolution").selected_text(current).width(160.0).show_ui(ui, |ui| {
                    for (v, name) in RESOLUTIONS {
                        ui.selectable_value(&mut s.short_side, v, name);
                    }
                });
            });
            row(ui, "Images par seconde", |ui| {
                ComboBox::from_id_salt("fps").selected_text(s.fps.to_string()).width(80.0).show_ui(ui, |ui| {
                    for v in FPS {
                        ui.selectable_value(&mut s.fps, v, v.to_string());
                    }
                });
            });
            if s.fps > 60 {
                hint(ui, "Au-delà de 60, il faut un téléphone dont l'écran est assez rapide.");
            }

            section(ui, "Wi-Fi");
            ui.label("Débit maximal");
            let mut mbps = s.bitrate_kbps as f32 / 1000.0;
            ui.spacing_mut().slider_width = ui.available_width() - 110.0;
            if ui.add(Slider::new(&mut mbps, 0.5..=80.0).logarithmic(true).suffix(" Mbit/s").max_decimals(1)).changed() {
                s.bitrate_kbps = (mbps * 1000.0).round() as u32;
            }
            ui.checkbox(&mut s.adaptive, "Baisser le débit si le Wi-Fi ralentit");
            row(ui, "Image complète toutes les", |ui| {
                ui.add(egui::DragValue::new(&mut s.keyframe_secs).range(1..=30).suffix(" s"));
            });

            section(ui, "Fenêtre");
            let before = self.config.clone();
            ui.checkbox(&mut self.config.fit_window, "Adapter la fenêtre au téléphone");
            if ui.checkbox(&mut self.config.always_on_top, "Toujours au premier plan").changed() {
                self.apply_level(ui.ctx());
            }
            ui.checkbox(&mut self.config.show_stats, "Afficher les mesures");

            section(ui, "Mises à jour");
            let auto = ui.checkbox(&mut self.config.auto_update, "Installer les mises à jour automatiquement");
            if auto.changed() && self.config.auto_update {
                self.updater.check(true);
            }
            if self.config != before {
                self.config.save();
            }
            self.update_status(ui);
        });
    }

    fn update_status(&mut self, ui: &mut Ui) {
        hint(ui, &format!("Version installée : {}", update::VERSION));
        match self.updater.state() {
            State::Checking => hint(ui, "Recherche en cours…"),
            State::Downloading { version, percent } => {
                hint(ui, &format!("Téléchargement de la version {version} : {percent} %"))
            }
            State::Available(r) => {
                ui.label(format!("La version {} est disponible.", r.version));
                if ui.button("Télécharger").clicked() {
                    self.updater.download(r);
                }
            }
            State::Ready { version, installer, sha256 } => {
                ui.label(format!("La version {version} est prête."));
                if self.config.auto_update {
                    hint(ui, "Elle s'installera quand vous fermerez MiroTel.");
                }
                if ui.button("Installer et redémarrer").clicked() {
                    match update::install(&installer, &sha256, true) {
                        Ok(()) => std::process::exit(0),
                        Err(e) => self.install_error = Some(e),
                    }
                }
                if let Some(e) = &self.install_error {
                    ui.colored_label(ACCENT, e);
                }
            }
            state => {
                match state {
                    State::UpToDate => hint(ui, "MiroTel est à jour."),
                    State::Failed(e) => drop(ui.colored_label(ACCENT, format!("Échec : {e}"))),
                    _ => {}
                }
                if ui.button("Rechercher une mise à jour").clicked() {
                    self.updater.check(self.config.auto_update);
                }
            }
        }
    }

    fn apply_level(&self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if self.config.always_on_top {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        }));
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        static LEVEL: OnceLock<()> = OnceLock::new();
        LEVEL.get_or_init(|| self.apply_level(&ctx));

        let (phone, size, got_picture, error) = {
            let l = self.live.lock().unwrap();
            (l.phone.clone(), l.video_size, l.got_picture, l.decoder_error.clone())
        };
        self.housekeeping(&ctx, phone.is_some());
        if self.panel_open {
            Panel::right("reglages")
                .resizable(false)
                .exact_size(PANEL_WIDTH)
                .frame(Frame::NONE.fill(CARD).inner_margin(Margin::same(16)))
                .show(ui, |ui| self.settings(ui));
        }
        match phone {
            Some(name) if error.is_none() => {
                CentralPanel::default().frame(Frame::NONE).show(ui, |ui| self.video(ui, &name, size, got_picture));
            }
            _ => {
                CentralPanel::default().frame(Frame::NONE.fill(BG).inner_margin(Margin::symmetric(28, 16))).show(
                    ui,
                    |ui| {
                        if let Some(e) = error {
                            note(ui, &e);
                        }
                        self.home(ui)
                    },
                );
            }
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.config.save();
        if let Ok(s) = &self.server {
            s.disconnect();
        }
        if let State::Ready { installer, sha256, .. } = self.updater.state()
            && self.config.auto_update
        {
            let _ = update::install(&installer, &sha256, false);
        }
    }
}

/// Reçoit les événements du réseau et décode les images, sur son propre thread.
fn receive(rx: Receiver<Event>, server: &Server, live: &Mutex<Live>, mailbox: &Mailbox, ctx: &egui::Context) {
    let (mut decoder, mut hardware) = (None, true);
    let mut asked = Instant::now();
    let (mut since, mut frames, mut bytes, mut busy) = (Instant::now(), 0u32, 0usize, Duration::ZERO);
    for event in rx {
        match event {
            Event::Connected { name } => {
                let mut l = live.lock().unwrap();
                *l = Live { phone: Some(name), ..Default::default() };
                (since, frames, bytes, busy) = (Instant::now(), 0, 0, Duration::ZERO);
            }
            Event::Disconnected => {
                decoder = None;
                let mut l = live.lock().unwrap();
                (l.phone, l.video_size, l.got_picture, l.lost) = (None, None, false, true);
            }
            Event::CodeRenewed => live.lock().unwrap().code_renewed = true,
            Event::Video { width, height } => {
                live.lock().unwrap().video_size = Some((width, height));
                let created = Decoder::new(hardware).or_else(|_| {
                    hardware = false;
                    Decoder::new(false)
                });
                match created {
                    Ok(d) => decoder = Some(d),
                    Err(e) => {
                        live.lock().unwrap().decoder_error = Some(format!(
                            "Windows ne peut pas décoder la vidéo. Sur une édition « N », installez le \
                             « Media Feature Pack » depuis les fonctionnalités facultatives. ({e})"
                        ));
                        server.disconnect();
                    }
                }
            }
            Event::Frame { seq, data, .. } => {
                let start = Instant::now();
                let mut shown = 0;
                let result = decoder.as_mut().map(|d| {
                    d.decode(&data, |p| {
                        *mailbox.lock().unwrap() = Some(p);
                        shown += 1;
                    })
                });
                server.ack(seq);
                if matches!(result, Some(Err(_))) && asked.elapsed() > Duration::from_millis(500) {
                    asked = Instant::now();
                    // Une carte graphique récalcitrante : on continue au processeur.
                    if hardware {
                        hardware = false;
                        decoder = Decoder::new(false).ok();
                    }
                    server.request_keyframe();
                }
                busy += start.elapsed();
                bytes += data.len();
                frames += shown;
                let mut l = live.lock().unwrap();
                l.got_picture |= shown > 0;
                let t = since.elapsed().as_secs_f32();
                if t >= 1.0 {
                    l.stats = Stats {
                        fps: frames as f32 / t,
                        mbps: bytes as f32 * 8.0 / t / 1e6,
                        decode_ms: busy.as_secs_f32() * 1000.0 / frames.max(1) as f32,
                    };
                    (since, frames, bytes, busy) = (Instant::now(), 0, 0, Duration::ZERO);
                }
            }
        }
        ctx.request_repaint();
    }
}

fn turned((w, h): (u32, u32), quarter_turns: i32) -> Vec2 {
    if quarter_turns % 2 == 0 { vec2(w as f32, h as f32) } else { vec2(h as f32, w as f32) }
}

fn keep_display_on(on: bool) {
    use windows::Win32::System::Power::*;
    let flags = if on { ES_CONTINUOUS | ES_DISPLAY_REQUIRED } else { ES_CONTINUOUS };
    unsafe { SetThreadExecutionState(flags) };
}

fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::NONE.fill(CARD).corner_radius(CornerRadius::same(12)).inner_margin(Margin::same(20)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 10.0;
        add(ui);
    });
}

fn note(ui: &mut Ui, text: &str) {
    ui.colored_label(ACCENT, text);
    ui.add_space(12.0);
}

fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(13.0).color(MUTED));
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(14.0);
    ui.label(RichText::new(title).size(17.0).strong());
    ui.add_space(4.0);
}

fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.with_layout(Layout::right_to_left(Align::Center), add);
    });
}

fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        for (kind, font) in s.text_styles.iter_mut() {
            font.size = match kind {
                egui::TextStyle::Heading => 26.0,
                egui::TextStyle::Small => 13.0,
                _ => 15.0,
            };
        }
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size.y = 28.0;
        let v = &mut s.visuals;
        v.panel_fill = BG;
        v.window_fill = CARD;
        v.extreme_bg_color = FIELD;
        v.selection.bg_fill = ACCENT;
        v.selection.stroke = Stroke::new(1.0, BG);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = CornerRadius::same(7);
            w.weak_bg_fill = FIELD;
            w.bg_fill = FIELD;
            w.fg_stroke = Stroke::new(1.0, TEXT);
        }
        v.widgets.inactive.bg_stroke = Stroke::NONE;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
        v.widgets.active.bg_stroke = Stroke::new(1.5, ACCENT);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    });
}
