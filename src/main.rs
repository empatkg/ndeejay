#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1366.0, 820.0])
            .with_min_inner_size([1024.0, 660.0])
            .with_title("ndeejay — Rekordbox Performance & Online B2B Studio"),
        ..Default::default()
    };

    ndeejay::run_app(options)
}