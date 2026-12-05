use crate::ui::{FileBrowser, MainView, Route, UpdateView};
use crate::{i18n, kdeconnect::daemon::KdeConnectDaemon, logger::AppLogger, runtime, services};
use gpui_kit::*;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use tray_icon::{
    menu::{Menu as TrayMenu, MenuEvent, MenuItem as TrayMenuItem, PredefinedMenuItem},
    TrayIcon, TrayIconBuilder,
};

pub enum Message {
    Event(String, serde_json::Value),
    Dispatch(Box<dyn FnOnce() + Send>),
    Open(Option<Route>),
    Close(String),
    Tray(Vec<(String, String, String)>),
    Browse(String, String),
    Update(Option<services::UpdateInfo>),
    Closed(WindowId),
    Quit,
}

impl Message {
    /// Static label used when a message cannot be delivered.
    fn kind(&self) -> &str {
        match self {
            Message::Event(event, _) => event.as_str(),
            Message::Dispatch(_) => "dispatch",
            Message::Open(_) => "open",
            Message::Close(_) => "close",
            Message::Tray(_) => "tray",
            Message::Browse(..) => "browse",
            Message::Update(_) => "update",
            Message::Closed(_) => "closed",
            Message::Quit => "quit",
        }
    }
}

#[derive(Clone)]
pub struct Bridge {
    pub sender: async_channel::Sender<Message>,
    pending: Arc<AtomicBool>,
    focused: Arc<AtomicBool>,
}

impl Bridge {
    pub fn send(&self, message: Message) {
        if let Err(error) = self.sender.try_send(message) {
            // The UI pump is the only consumer. If it is gone the app cannot
            // recover, so record why the message was dropped instead of
            // failing silently.
            let reason = if error.is_closed() { "closed" } else { "full" };
            log::error!(
                "[bridge] UI event channel is {reason}; dropped '{}'",
                error.into_inner().kind()
            );
        }
    }
    pub fn set_focused(&self, focused: bool) {
        self.focused.store(focused, Ordering::Release);
    }
}

impl runtime::DesktopHost for Bridge {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        // Transfer progress may be frequent. Queue one invalidation, never snapshots.
        if event == "velquo://state-updated" && self.pending.swap(true, Ordering::AcqRel) {
            return;
        }
        self.send(Message::Event(event.to_string(), payload));
    }
    fn dispatch(&self, callback: Box<dyn FnOnce() + Send>) {
        self.send(Message::Dispatch(callback));
    }
    fn open_main(&self) {
        self.send(Message::Open(None));
    }
    fn close_window(&self, label: &str) {
        self.send(Message::Close(label.to_string()));
    }
    fn main_window_focused(&self) -> bool {
        self.focused.load(Ordering::Acquire)
    }
    fn refresh_tray(&self, devices: Vec<(String, String, String)>) {
        self.send(Message::Tray(devices));
    }
}

gpui_kit::actions!(velquo, [Quit, About, CheckUpdates, CloseWindow]);

struct Desktop {
    daemon: Arc<KdeConnectDaemon>,
    bridge: Bridge,
    tray: Option<TrayIcon>,
    main: Option<(AnyWindowHandle, WeakEntity<MainView>)>,
    files: HashMap<String, AnyWindowHandle>,
    updater: Option<(AnyWindowHandle, WeakEntity<UpdateView>)>,
    remote_interceptor: Option<Subscription>,
}

fn activation_policy(visible: bool) {
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
    if let Some(mtm) = objc2_foundation::MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(if visible {
            NSApplicationActivationPolicy::Regular
        } else {
            NSApplicationActivationPolicy::Accessory
        });
    }
}

fn menus(cx: &mut App) {
    cx.set_menus(vec![
        Menu {
            name: "Velquo".into(),
            disabled: false,
            items: vec![
                MenuItem::action(i18n::tr_current("native.menu.about"), About),
                MenuItem::action(
                    i18n::tr_current("native.menu.checkForUpdates"),
                    CheckUpdates,
                ),
                MenuItem::separator(),
                MenuItem::action(i18n::tr_current("native.tray.quit"), Quit),
            ],
        },
        Menu {
            name: i18n::tr_current("native.menu.file").into(),
            disabled: false,
            items: vec![MenuItem::action(
                i18n::tr_current("native.menu.closeWindow"),
                CloseWindow,
            )],
        },
        Menu {
            name: i18n::tr_current("native.menu.edit").into(),
            disabled: false,
            items: vec![
                MenuItem::os_action(
                    i18n::tr_current("native.menu.undo"),
                    gpui_kit::base::input::Undo,
                    OsAction::Undo,
                ),
                MenuItem::os_action(
                    i18n::tr_current("native.menu.redo"),
                    gpui_kit::base::input::Redo,
                    OsAction::Redo,
                ),
                MenuItem::separator(),
                MenuItem::os_action(
                    i18n::tr_current("native.menu.cut"),
                    gpui_kit::base::input::Cut,
                    OsAction::Cut,
                ),
                MenuItem::os_action(
                    i18n::tr_current("native.menu.copy"),
                    gpui_kit::base::input::Copy,
                    OsAction::Copy,
                ),
                MenuItem::os_action(
                    i18n::tr_current("native.menu.paste"),
                    gpui_kit::base::input::Paste,
                    OsAction::Paste,
                ),
                MenuItem::os_action(
                    i18n::tr_current("native.menu.selectAll"),
                    gpui_kit::base::input::SelectAll,
                    OsAction::SelectAll,
                ),
            ],
        },
    ]);
}

fn activate_existing_window(handle: &AnyWindowHandle, cx: &mut App) -> bool {
    handle
        .update(cx, |_, window, _| {
            if let Err(error) = crate::window_effect::restore_window(window) {
                log::warn!("[gpui] Could not restore window: {error:#}");
            }
            window.activate_window();
        })
        .is_ok()
}

impl Desktop {
    fn open_main(&mut self, route: Option<Route>, cx: &mut App) {
        activation_policy(true);
        if let Some((handle, view)) = &self.main {
            if activate_existing_window(handle, cx) {
                if let Some(route) = route {
                    let _ = view.update(cx, |v, cx| v.navigate(route, cx));
                }
                cx.activate(true);
                return;
            }
        }
        let daemon = self.daemon.clone();
        let bridge = self.bridge.clone();
        match gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(860.), px(560.)), cx)),
                window_min_size: Some(size(px(760.), px(500.))),
                window_background: WindowBackgroundAppearance::Transparent,
                titlebar: Some(TitlebarOptions {
                    title: Some("Velquo".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| MainView::new(daemon, bridge, route, window, cx)),
        ) {
            Ok((handle, view)) => {
                let _ = handle.update(cx, |_, window, cx| {
                    // Native sidebar material lives behind the Metal rendering view.
                    match crate::window_effect::install_sidebar_vibrancy(window, cx) {
                        Ok(()) => (),
                        Err(error) => log::warn!("[gpui] Sidebar vibrancy unavailable: {error}"),
                    }
                    match crate::window_effect::limit_window_max_size(
                        window,
                        size(px(1120.), px(760.)),
                    ) {
                        Ok(()) => (),
                        Err(error) => log::warn!("[gpui] Could not cap the window size: {error}"),
                    }
                });
                let weak = view.downgrade();
                let interceptor_weak = weak.clone();
                let main_handle = handle;
                self.remote_interceptor =
                    Some(cx.intercept_keystrokes(move |event, window, cx| {
                        if window.window_handle() != main_handle {
                            return;
                        }
                        let handled = interceptor_weak
                            .update(cx, |view, cx| {
                                view.intercept_remote_keystroke(&event.keystroke, cx)
                            })
                            .unwrap_or(false);
                        if handled {
                            cx.stop_propagation();
                        }
                    }));
                self.main = Some((handle, weak));
            }
            Err(error) => log::error!("[gpui] Could not open main window: {error:#}"),
        }
        crate::macos_notify::apply_macos_dock_icon_on_main_thread();
        cx.activate(true);
    }

    /// The event pump is the only path from daemon events to the UI. Once it
    /// stops, flag it on the tray instead of looking like a frozen app.
    fn event_loop_stopped(&mut self) {
        let tip = i18n::tr_current("native.tray.stoppedTooltip");
        match &self.tray {
            Some(tray) => {
                if let Err(error) = tray.set_tooltip(Some(tip)) {
                    log::error!("[tray] Failed to report a stopped event loop: {error}");
                }
            }
            None => log::error!("[tray] No tray icon available to report a stopped event loop"),
        }
    }

    fn rebuild_tray(&mut self, devices: Vec<(String, String, String)>) {
        let result = (|| -> anyhow::Result<TrayMenu> {
            let menu = TrayMenu::new();
            menu.append(&TrayMenuItem::with_id(
                "open",
                i18n::tr_current("native.tray.openWindow"),
                true,
                None,
            ))?;
            menu.append(&PredefinedMenuItem::separator())?;
            for (id, name, _) in devices {
                menu.append(&TrayMenuItem::with_id(
                    format!("device:{id}"),
                    name,
                    true,
                    None,
                ))?;
            }
            menu.append(&TrayMenuItem::with_id(
                "pair",
                i18n::tr_current("native.tray.pairNewDevice"),
                true,
                None,
            ))?;
            menu.append(&PredefinedMenuItem::separator())?;
            menu.append(&TrayMenuItem::with_id(
                "quit",
                i18n::tr_current("native.tray.quit"),
                true,
                None,
            ))?;
            Ok(menu)
        })();
        match result {
            Ok(menu) => {
                if let Some(tray) = &self.tray {
                    tray.set_menu(Some(Box::new(menu)));
                } else {
                    let icon = image::load_from_memory(include_bytes!("../assets/icons/tray.png"))
                        .expect("embedded tray icon")
                        .into_rgba8();
                    let (w, h) = icon.dimensions();
                    self.tray = TrayIconBuilder::new()
                        .with_tooltip("Velquo")
                        .with_icon(tray_icon::Icon::from_rgba(icon.into_raw(), w, h).unwrap())
                        .with_icon_as_template(true)
                        .with_menu(Box::new(menu))
                        .build()
                        .map_err(|error| log::error!("[tray] {error}"))
                        .ok();
                }
            }
            Err(error) => log::error!("[tray] {error:#}"),
        }
    }

    fn message(&mut self, message: Message, cx: &mut App) {
        match message {
            Message::Dispatch(callback) => callback(),
            Message::Open(route) => self.open_main(route, cx),
            Message::Quit => cx.quit(),
            Message::Tray(devices) => {
                self.rebuild_tray(devices);
                menus(cx);
            }
            Message::Closed(id) => {
                if self.main.as_ref().is_some_and(|(h, _)| h.window_id() == id) {
                    self.main = None;
                    self.remote_interceptor = None;
                    self.bridge.focused.store(false, Ordering::Release);
                    crate::macos_notify::set_active_notification_device(None);
                }
                self.files.retain(|_, h| h.window_id() != id);
                if self
                    .updater
                    .as_ref()
                    .is_some_and(|(handle, _)| handle.window_id() == id)
                {
                    self.updater = None;
                }
                if cx.windows().is_empty() {
                    activation_policy(false);
                }
            }
            Message::Close(label) => {
                if let Some(handle) = self.files.remove(&label) {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                }
            }
            Message::Browse(id, name) => {
                if !self.daemon.is_device_paired(&id) {
                    return;
                }
                let label = crate::kdeconnect::sftp::sftp_window_label(&id);
                if let Some(handle) = self.files.get(&label) {
                    if activate_existing_window(handle, cx) {
                        return;
                    }
                }
                activation_policy(true);
                let daemon = self.daemon.clone();
                let title = i18n::tr_current_with("native.windowTitle.files", &[("device", &name)]);
                if let Ok((handle, _)) = gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::centered(
                            None,
                            size(px(760.), px(520.)),
                            cx,
                        )),
                        window_min_size: Some(size(px(560.), px(360.))),
                        window_background: WindowBackgroundAppearance::Transparent,
                        titlebar: Some(TitlebarOptions {
                            title: Some(title.into()),
                            appears_transparent: true,
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                    cx,
                    |window, cx| cx.new(|cx| FileBrowser::new(daemon, id, name, window, cx)),
                ) {
                    let _ = handle.update(cx, |_, window, _| {
                        match crate::window_effect::limit_window_max_size(
                            window,
                            size(px(1120.), px(820.)),
                        ) {
                            Ok(()) => (),
                            Err(error) => {
                                log::warn!("[gpui] Could not cap the file window size: {error}")
                            }
                        }
                    });
                    self.files.insert(label, handle);
                }
                cx.activate(true);
            }
            Message::Update(update) => {
                if let Some((handle, view)) = &self.updater {
                    if activate_existing_window(handle, cx) {
                        let _ = view.update(cx, |view, cx| match update {
                            Some(update) => view.apply(update, cx),
                            None => view.check(cx),
                        });
                        return;
                    }
                }
                activation_policy(true);
                let daemon = self.daemon.clone();
                self.updater = gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::centered(
                            None,
                            size(px(480.), px(420.)),
                            cx,
                        )),
                        titlebar: Some(TitlebarOptions {
                            title: Some(i18n::tr_current("native.windowTitle.updater").into()),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                    cx,
                    |window, cx| cx.new(|cx| UpdateView::new(daemon, update, window, cx)),
                )
                .map(|(handle, view)| (handle, view.downgrade()))
                .ok();
                cx.activate(true);
            }
            Message::Event(event, payload) => {
                if event == "velquo://state-updated" {
                    self.bridge.pending.store(false, Ordering::Release);
                }
                let route = match event.as_str() {
                    "velquo://open-runcommand-setup" => payload["deviceId"]
                        .as_str()
                        .map(|id| Route::Commands(id.into())),
                    "velquo://focus-notification" => payload["deviceId"]
                        .as_str()
                        .map(|id| Route::Device(id.into(), false)),
                    "velquo://tray-navigate" => match payload["view"].as_str() {
                        Some("pair-device") => Some(Route::Pair),
                        Some("about") => Some(Route::Settings),
                        Some("device") => payload["deviceId"]
                            .as_str()
                            .map(|id| Route::Device(id.into(), false)),
                        _ => None,
                    },
                    _ => None,
                };
                if route.is_some() {
                    self.open_main(route, cx);
                }
                if let Some((_, view)) = &self.main {
                    let _ = view.update(cx, |view, cx| view.refresh(cx));
                }
                cx.refresh_windows();
            }
        }
    }
}

/// A failed daemon construction leaves nothing to run: no identity, no trust
/// store, no window. Report it where a LaunchAgent launch can still see it and
/// exit instead of aborting inside the panic handler.
fn report_startup_failure(error: &anyhow::Error, log_path: &Path) -> ! {
    log::error!("[startup] KDE Connect daemon initialization failed: {error:#}");
    // The stored language preference lives behind the daemon, so fall back to
    // the system language for this one message.
    i18n::set_current(i18n::resolve("system"));
    let detail = format!("{error:#}");
    let log_path = log_path.display().to_string();
    let body = i18n::tr_current_with(
        "native.startup.failedBody",
        &[("error", &detail), ("path", &log_path)],
    );
    let title = i18n::tr_current("native.startup.failedTitle");
    let button = i18n::tr_current("native.startup.quitButton");

    if let Some(mtm) = objc2_foundation::MainThreadMarker::new() {
        use objc2_app_kit::{NSAlert, NSAlertStyle};
        use objc2_foundation::NSString;
        let _app = objc2_app_kit::NSApplication::sharedApplication(mtm);
        let alert = NSAlert::new(mtm);
        alert.setAlertStyle(NSAlertStyle::Critical);
        alert.setMessageText(&NSString::from_str(&title));
        alert.setInformativeText(&NSString::from_str(&body));
        alert.addButtonWithTitle(&NSString::from_str(&button));
        alert.runModal();
    }
    std::process::exit(1);
}

pub fn run() {
    let log_path = AppLogger::init();
    let config_dir = dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("dev.vsnth.velquo");
    let downloads = dirs::download_dir().unwrap_or_else(|| config_dir.join("Downloads"));
    let daemon = match KdeConnectDaemon::new(config_dir, downloads, log_path.clone()) {
        Ok(daemon) => daemon,
        Err(error) => report_startup_failure(&error, &log_path),
    };
    i18n::set_current(daemon.resolved_locale());
    let (sender, receiver) = async_channel::unbounded();
    let bridge = Bridge {
        sender,
        pending: Arc::new(AtomicBool::new(false)),
        focused: Arc::new(AtomicBool::new(false)),
    };
    let app_handle = runtime::AppHandle::new(bridge.clone());
    daemon.set_app_handle(app_handle.clone());
    let menu_bridge = bridge.clone();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let id = event.id.as_ref();
        menu_bridge.send(match id {
            "open" => Message::Open(None),
            "pair" => Message::Open(Some(Route::Pair)),
            "quit" => Message::Quit,
            _ => {
                if let Some(id) = id.strip_prefix("device:") {
                    Message::Open(Some(Route::Device(id.into(), false)))
                } else {
                    return;
                }
            }
        });
    }));
    let reopen_bridge = bridge.clone();
    let app = gpui_kit::application()
        .with_assets(crate::ui::assets::source())
        .with_quit_mode(QuitMode::Explicit);
    app.on_reopen(move |_| reopen_bridge.send(Message::Open(None)));
    app.run(move |cx| {
        gpui_kit::init(cx);
        services::migrate_autostart();
        crate::appearance::initialize(&daemon.config_dir, cx);
        activation_policy(false);
        menus(cx);
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-w", CloseWindow, None),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &CloseWindow, cx| {
            if let Some(handle) = cx.active_window() {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
        });
        let about = bridge.clone();
        cx.on_action(move |_: &About, _| about.send(Message::Open(Some(Route::Settings))));
        let updates = bridge.clone();
        cx.on_action(move |_: &CheckUpdates, _| updates.send(Message::Update(None)));
        let closed = bridge.clone();
        cx.on_window_closed(move |_, id| closed.send(Message::Closed(id)))
            .detach();
        crate::macos_notify::init_macos_notifications(app_handle, daemon.clone());
        daemon.start();
        let desktop = cx.new(|_| Desktop {
            daemon: daemon.clone(),
            bridge: bridge.clone(),
            tray: None,
            main: None,
            files: HashMap::new(),
            updater: None,
            remote_interceptor: None,
        });
        desktop.update(cx, |desktop, _| {
            desktop.rebuild_tray(daemon.get_trusted_devices_menu_list())
        });
        // Development convenience; normal bundled launches remain tray-only.
        if std::env::args().any(|arg| arg == "--show") {
            desktop.update(cx, |desktop, cx| desktop.open_main(None, cx));
        }
        cx.spawn(async move |cx| {
            while let Ok(message) = receiver.recv().await {
                cx.update(|cx| desktop.update(cx, |desktop, cx| desktop.message(message, cx)));
            }
            // Nothing else drains the channel: from here on the UI is frozen.
            log::error!("[bridge] UI event loop stopped: every sender was dropped");
            cx.update(|cx| desktop.update(cx, |desktop, _| desktop.event_loop_stopped()));
        })
        .detach();
        runtime::Task::new(async move {
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            loop {
                if let Ok(Some(update)) = crate::services::check_update().await {
                    if !crate::services::is_update_skipped(&daemon.config_dir, &update.version) {
                        bridge.send(Message::Update(Some(update)));
                    }
                }
                tokio::time::sleep(std::time::Duration::from_secs(8 * 60 * 60)).await;
            }
        })
        // Must outlive every window: it only enqueues update prompts.
        .detach();
    });
}

#[cfg(test)]
mod tests {
    use super::{Arc, AtomicBool, Bridge, Message, Ordering};
    use crate::runtime::DesktopHost;

    #[test]
    fn state_events_coalesce_but_navigation_remains_ordered() {
        let (sender, receiver) = async_channel::unbounded();
        let bridge = Bridge {
            sender,
            pending: Arc::new(AtomicBool::new(false)),
            focused: Arc::new(AtomicBool::new(false)),
        };
        for _ in 0..1000 {
            bridge.emit("velquo://state-updated", serde_json::Value::Null);
        }
        bridge.open_main();
        bridge.emit(
            "velquo://tray-navigate",
            serde_json::json!({"view": "pair-device"}),
        );
        assert_eq!(receiver.len(), 3);
        assert!(
            matches!(receiver.try_recv(), Ok(Message::Event(event, _)) if event == "velquo://state-updated")
        );
        assert!(matches!(receiver.try_recv(), Ok(Message::Open(None))));
        assert!(
            matches!(receiver.try_recv(), Ok(Message::Event(event, _)) if event == "velquo://tray-navigate")
        );
        bridge.pending.store(false, Ordering::Release);
        bridge.emit("velquo://state-updated", serde_json::Value::Null);
        assert_eq!(receiver.len(), 1);
    }

    #[test]
    fn message_kinds_identify_what_was_dropped() {
        assert_eq!(Message::Quit.kind(), "quit");
        assert_eq!(Message::Open(None).kind(), "open");
        assert_eq!(Message::Tray(Vec::new()).kind(), "tray");
        assert_eq!(
            Message::Event("velquo://state-updated".into(), serde_json::Value::Null).kind(),
            "velquo://state-updated"
        );
    }

    #[test]
    fn a_closed_channel_drops_messages_without_panicking() {
        let (sender, receiver) = async_channel::unbounded();
        let bridge = Bridge {
            sender,
            pending: Arc::new(AtomicBool::new(false)),
            focused: Arc::new(AtomicBool::new(false)),
        };
        drop(receiver);
        bridge.send(Message::Quit);
        bridge.emit("velquo://state-updated", serde_json::Value::Null);
    }
}
