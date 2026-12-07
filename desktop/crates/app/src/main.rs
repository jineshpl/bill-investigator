//! Bill Investigator Desktop: find questions worth asking about a medical bill,
//! using a model that runs on this computer.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod samples;
mod settings;
mod state;

fn main() -> eframe::Result {
    let startup = match app::Startup::from_args(std::env::args().skip(1)) {
        Ok(s) => s,
        Err(msg) => {
            eprintln!("{msg}");
            std::process::exit(2);
        }
    };
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Bill Investigator")
            .with_inner_size([1100.0, 720.0])
            .with_min_inner_size([720.0, 480.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "Bill Investigator",
        options,
        Box::new(move |cc| Ok(Box::new(app::BillApp::new(cc, startup)))),
    )
}
