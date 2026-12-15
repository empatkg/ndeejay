#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 780.0])
            .with_min_inner_size([1024.0, 640.0])
            .with_title("ndeejay — Rekordbox-Style Native B2B Studio"),
        ..Default::default()
    };

    ndeejay::run_app(options)
}