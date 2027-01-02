// Hides the black console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod art;
mod emotes;
mod friends_window;
mod pictures_screen;
mod privacy;
mod screens;
#[cfg_attr(not(windows), allow(dead_code))] // Only Windows has speakers hooked up.
mod sound;
mod splash;
mod table;

fn main() -> eframe::Result {
    identity_crisis::update::clean_up();
    sound::start();
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui_viewport(),
        ..Default::default()
    };
    eframe::run_native("Identity Crisis", options, Box::new(|cc| Ok(Box::new(app::Root::new(cc)))))
}

fn egui_viewport() -> eframe::egui::ViewportBuilder {
    let window = eframe::egui::ViewportBuilder::default()
        .with_title("Identity Crisis")
        .with_inner_size([1320.0, 820.0])
        .with_min_inner_size([1080.0, 660.0]);
    match art::window_icon() {
        Some(icon) => window.with_icon(icon),
        None => window,
    }
}
