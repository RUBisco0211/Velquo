//! Runs a native window without the daemon, tray or user configuration.
//! cargo run --locked --example sidebar-vibrancy-smoke -- /absolute/capture.png
use gpui_kit::{
    component::{
        button::Button, h_flex, v_flex, ActiveTheme as _, Selectable as _, Theme, ThemeMode,
    },
    *,
};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use velquo::{
    appearance::{self, ThemePreference},
    window_effect,
};

struct Fixture;
struct Pattern;
impl Render for Pattern {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        h_flex().size_full().children((0..8).map(|index| {
            div()
                .flex_1()
                .h_full()
                .bg(rgb(if index % 2 == 0 { 0xffe4a0 } else { 0x204080 }))
        }))
    }
}

impl Render for Fixture {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .size_full()
            .child(
                v_flex()
                    .w(px(192.))
                    .h_full()
                    .pt_12()
                    .px_4()
                    .child("Velquo sidebar")
                    .text_color(cx.theme().foreground)
                    .child(
                        Button::new("settings")
                            .label("Selected device")
                            .selected(true)
                            .bg(cx.theme().primary.opacity(0.22)),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .h_full()
                    .bg(cx.theme().background)
                    .p_6()
                    .gap_4()
                    .text_color(cx.theme().foreground)
                    .child("Native vibrancy rendering check")
                    .child(
                        div()
                            .w(px(180.))
                            .h(px(48.))
                            .bg(rgb(0x006be6))
                            .rounded_lg()
                            .text_color(rgb(0xffffff))
                            .child("Visible GPUI content"),
                    )
                    .child(
                        div()
                            .text_color(cx.theme().foreground)
                            .child("This pane must stay visible."),
                    ),
            )
    }
}

fn main() {
    let capture = std::env::args().nth(1).map(PathBuf::from);
    let passed = Arc::new(AtomicBool::new(false));
    let result = passed.clone();
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        let system = cx.window_appearance();
        let config =
            std::env::temp_dir().join(format!("velquo-native-smoke-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&config).expect("Create isolated appearance preferences");
        appearance::initialize(&config, cx);
        // Deterministic content behind the window: a flat desktop cannot show
        // whether native blur actually sampled anything.
        let _background = gpui_kit::open_window(WindowOptions {
            window_bounds: Some(WindowBounds::centered(None,size(px(800.),px(520.)),cx)),
            titlebar: Some(TitlebarOptions { appears_transparent: true, ..Default::default() }),
            ..Default::default()
        },cx,|_,cx| cx.new(|_| Pattern)).expect("Open patterned backdrop");
        let (handle, _) = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(640.), px(360.)), cx)),
                window_background: WindowBackgroundAppearance::Transparent,
                titlebar: Some(TitlebarOptions {
                    title: Some("Velquo native smoke check".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            cx,
            |window, cx| {
                appearance::observe_window(window, cx);
                cx.new(|_| Fixture)
            },
        )
        .expect("Open native fixture window");
        let check = handle
            .update(cx, |_, window, cx| {
                window_effect::install_sidebar_vibrancy(window, cx)?;
                window_effect::validate_sidebar_vibrancy(window)?;
                let bounds = window.bounds();
                let region = format!("{},{},{},{}",bounds.origin.x.as_f32().round(),bounds.origin.y.as_f32().round(),
                    bounds.size.width.as_f32().round(),bounds.size.height.as_f32().round());
                Ok::<_,anyhow::Error>((window_effect::native_window_number(window)?,region))
            })
            .expect("Update native fixture window");
        cx.activate(true);
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let check = async {
                let (_number, region) = check?;
                for (label, preference) in [
                    ("dark", ThemePreference::Dark),
                    ("light", ThemePreference::Light),
                    ("auto", ThemePreference::Auto),
                ] {
                    cx.update(|cx| appearance::set(preference, cx))?;
                    cx.background_executor()
                        .timer(Duration::from_millis(350))
                        .await;
                    cx.update(|cx| {
                        handle.update(cx, |_, window, cx| {
                            let expected = match preference {
                                ThemePreference::Dark => ThemeMode::Dark,
                                ThemePreference::Light => ThemeMode::Light,
                                ThemePreference::Auto => ThemeMode::from(system),
                            };
                            anyhow::ensure!(
                                Theme::global(cx).mode == expected,
                                "GPUI theme did not switch to {label}"
                            );
                            anyhow::ensure!(
                                ThemeMode::from(window.appearance()) == expected,
                                "Native appearance did not switch to {label}"
                            );
                            window_effect::validate_sidebar_vibrancy(window)?;
                            Ok::<_, anyhow::Error>(())
                        })
                    })??;
                    if let Some(path) = &capture {
                        let region = region.clone();
                        let path = if label == "auto" {
                            path.clone()
                        } else {
                            path.with_file_name(format!(
                                "{}-{label}.png",
                                path.file_stem().unwrap().to_string_lossy()
                            ))
                        };
                        cx.background_executor()
                            .spawn(async move {
                                let output = std::process::Command::new("/usr/sbin/screencapture")
                                    .args(["-x", "-R", &region])
                                    .arg(&path)
                                    .output()?;
                                anyhow::ensure!(
                                    output.status.success(),
                                    "Native capture failed: {}",
                                    String::from_utf8_lossy(&output.stderr)
                                );
                                let image = image::open(&path)?.into_rgba8();
                                let blue = image
                                    .pixels()
                                    .filter(|pixel| {
                                        pixel[2] > 150 && pixel[0] < 80 && pixel[1] < 150
                                    })
                                    .count();
                                anyhow::ensure!(
                                    blue > 500,
                                    "GPUI content is obscured: only {blue} blue pixels"
                                );
                                let y = image.height() * 4 / 5;
                                let start = image.width() / 32;
                                let end = image.width() * 27 / 100;
                                let sharpest = (start + 1..end).map(|x| {
                                    let a = image.get_pixel(x - 1,y);
                                    let b = image.get_pixel(x,y);
                                    (0..3).map(|channel| a[channel].abs_diff(b[channel])).max().unwrap()
                                }).max().unwrap();
                                anyhow::ensure!(sharpest < 20,
                                    "Sidebar shows sharp backdrop edges instead of blur: {sharpest}");
                                let low = (start..end).map(|x| image.get_pixel(x,y)[0]).min().unwrap();
                                let high = (start..end).map(|x| image.get_pixel(x,y)[0]).max().unwrap();
                                anyhow::ensure!(high - low > 8,
                                    "Sidebar does not sample the patterned backdrop: range {}",high - low);
                                println!(
                                    "Native capture passed: {blue} blue content pixels, maximum sidebar edge {sharpest}; {}",
                                    path.display()
                                );
                                Ok::<_, anyhow::Error>(())
                            })
                            .await?;
                    }
                    println!("Native theme switch passed: {label}");
                }
                std::fs::remove_file(config.join("gpui-appearance.json"))?;
                std::fs::remove_dir(config)?;
                Ok::<_, anyhow::Error>(())
            }
            .await;
            match check {
                Ok(()) => {
                    println!("Native vibrancy hierarchy passed");
                    result.store(true, Ordering::Relaxed);
                }
                Err(error) => {
                    eprintln!("Native vibrancy check failed: {error:#}");
                    std::process::exit(1);
                }
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    if !passed.load(Ordering::Relaxed) {
        std::process::exit(1);
    }
}
