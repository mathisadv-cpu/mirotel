#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod decoder;
mod update;
mod video;

fn main() {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).expect("icône valide");
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size(app::HOME_SIZE)
            .with_min_inner_size([360.0, 420.0])
            .with_icon(icon),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    if let Err(e) = eframe::run_native("MiroTel", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)?)))) {
        // Sans console, une erreur au démarrage serait invisible.
        use windows::{
            Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW},
            core::{HSTRING, w},
        };
        let text = format!("MiroTel n'a pas pu démarrer. Mettez à jour le pilote de la carte graphique.\n\n{e}");
        unsafe { MessageBoxW(None, &HSTRING::from(text), w!("MiroTel"), MB_ICONERROR) };
        std::process::exit(1);
    }
}
