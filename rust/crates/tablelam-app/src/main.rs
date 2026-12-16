mod app;
mod canvas;
mod examples;
mod jobs;
mod panels;
mod scenarios;
mod solved;
mod views;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default().with_inner_size([1500.0, 920.0]).with_title("Tablelam"),
        ..Default::default()
    };
    eframe::run_native("Tablelam", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
