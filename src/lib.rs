pub mod i18n;
pub mod kdeconnect;
pub mod logger;
pub mod macos_notify;
pub mod runtime;

pub mod appearance;
pub mod desktop;
pub mod services;
pub mod ui;
pub mod window_effect;

pub fn run() {
    if std::env::args().any(|arg| arg == "--check-assets") {
        match ui::assets::validate() {
            Ok(count) => println!(
                "Validated {count} embedded SVG icons: every icon rasterizes to visible pixels."
            ),
            Err(error) => {
                eprintln!("Asset validation failed: {error:#}");
                std::process::exit(1);
            }
        }
        return;
    }
    desktop::run();
}
extern crate gpui_kit as gpui;
