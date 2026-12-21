// Release builds on Windows: no console window behind the app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod canvas;
mod examples;
mod icon;
mod jobs;
mod panels;
mod scenarios;
mod solved;
mod update;
mod view3d;
mod views;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default().with_inner_size([1500.0, 920.0]).with_title("Nestle").with_app_id("nestle").with_icon(std::sync::Arc::new(icon::data())),
        ..Default::default()
    };
    eframe::run_native("Nestle", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
