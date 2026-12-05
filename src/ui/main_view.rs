use super::{artwork, bytes, design, duration, notification_timeline, tr, tr_with};
use crate::{
    appearance::{self, ThemePreference},
    desktop::{Bridge, Message},
    kdeconnect::{
        daemon::{DeviceView, HostInfo, KdeConnectDaemon, PairState, TransferItem},
        packet::{current_millis, NetworkPacket},
    },
    services,
};
use gpui_kit::assets::IconName as AppIcon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::{
        button::*,
        input::{Input, InputEvent, InputState},
        scroll::ScrollableElement,
        select::{Select, SelectEvent, SelectItem, SelectState},
        slider::{Slider, SliderEvent, SliderState},
        switch::Switch,
        *,
    },
    *,
};
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

/// Messaging-style phone notifications carry the whole conversation; one card
/// shows only the newest lines so it stays a notification rather than a chat log.
const MAX_RENDERED_MESSAGES: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Pair,
    Device(String, bool),
    Settings,
    Commands(String),
}

#[derive(Clone)]
struct LanguageOption {
    tag: &'static str,
    label: SharedString,
}

impl SelectItem for LanguageOption {
    type Value = &'static str;
    fn title(&self) -> SharedString {
        self.label.clone()
    }
    fn value(&self) -> &Self::Value {
        &self.tag
    }
}

fn language_options() -> Vec<LanguageOption> {
    [
        ("system", tr("settings.language.system")),
        ("en", "English".into()),
        ("zh-Hans", "简体中文".into()),
        ("zh-Hant", "繁體中文".into()),
        ("ja", "日本語".into()),
        ("ko", "한국어".into()),
        ("ru", "Русский".into()),
    ]
    .into_iter()
    .map(|(tag, label)| LanguageOption {
        tag,
        label: label.into(),
    })
    .collect()
}

#[derive(Clone)]
struct ThemeOption(ThemePreference);

impl SelectItem for ThemeOption {
    type Value = ThemePreference;
    fn title(&self) -> SharedString {
        tr(match self.0 {
            ThemePreference::Dark => "settings.theme.dark",
            ThemePreference::Light => "settings.theme.light",
            ThemePreference::Auto => "settings.theme.auto",
        })
        .into()
    }
    fn value(&self) -> &Self::Value {
        &self.0
    }
}

fn theme_options() -> Vec<ThemeOption> {
    [
        ThemePreference::Dark,
        ThemePreference::Light,
        ThemePreference::Auto,
    ]
    .into_iter()
    .map(ThemeOption)
    .collect()
}

#[derive(Clone)]
enum Action {
    Navigate(Route),
    Scan,
    Probe,
    Pair(String),
    Accept(String),
    Reject(String),
    PickFiles,
    Share,
    ToggleShare,
    Ring,
    Remote,
    Browse,
    Unpair,
    Toggle(&'static str, bool),
    SaveFolder,
    OpenSaveFolder,
    AddCommand,
    RemoveCommand(String),
    Preset(&'static str, &'static str),
    Media(&'static str),
    Copy(String),
    Dismiss(String),
    Language(&'static str),
    Theme(ThemePreference),
    Autostart(bool),
    Update,
}

impl Action {
    fn icon(&self) -> AppIcon {
        match self {
            Self::Navigate(Route::Pair) | Self::Pair(_) => AppIcon::Plus,
            Self::Navigate(Route::Settings) => AppIcon::Settings,
            Self::Navigate(Route::Commands(_)) => AppIcon::Terminal,
            Self::Navigate(Route::Device(_, _)) => AppIcon::ArrowLeft,
            Self::Scan | Self::Update => AppIcon::RefreshCw,
            Self::Probe => AppIcon::Wifi,
            Self::Accept(_) => AppIcon::Check,
            Self::Reject(_) | Self::Remote => AppIcon::X,
            Self::PickFiles => AppIcon::Upload,
            Self::Share => AppIcon::Send,
            Self::ToggleShare => AppIcon::Link,
            Self::Ring => AppIcon::BellRing,
            Self::Browse | Self::OpenSaveFolder => AppIcon::FolderOpen,
            Self::SaveFolder => AppIcon::Folder,
            Self::Unpair => AppIcon::Unlink,
            Self::Toggle(_, _) => AppIcon::Settings,
            Self::AddCommand => AppIcon::Plus,
            Self::RemoveCommand(_) => AppIcon::Trash,
            Self::Preset("commands.presetLockScreen", _) => AppIcon::Lock,
            Self::Preset("commands.presetSleepMac", _) => AppIcon::Moon,
            Self::Preset("commands.presetMuteVolume", _) => AppIcon::VolumeX,
            Self::Preset(_, _) => AppIcon::Terminal,
            Self::Media(_) => AppIcon::Play,
            Self::Copy(_) => AppIcon::Copy,
            Self::Dismiss(_) => AppIcon::X,
            Self::Language(_) => AppIcon::Globe,
            Self::Theme(_) => AppIcon::Palette,
            Self::Autostart(_) => AppIcon::Power,
        }
    }
}

pub struct MainView {
    daemon: Arc<KdeConnectDaemon>,
    bridge: Bridge,
    pub route: Route,
    devices: Vec<DeviceView>,
    transfers: Vec<TransferItem>,
    /// Transfer ids whose failure the user has already been told about, so a
    /// toast is shown once per failed transfer instead of in every refresh.
    reported_failures: HashSet<String>,
    host: HostInfo,
    paired_ids: HashSet<String>,
    ip: Entity<InputState>,
    url: Entity<InputState>,
    command_name: Entity<InputState>,
    command: Entity<InputState>,
    seek: Entity<SliderState>,
    language: Entity<SelectState<Vec<LanguageOption>>>,
    theme: Entity<SelectState<Vec<ThemeOption>>>,
    window: AnyWindowHandle,
    remote_focus: FocusHandle,
    share_open: bool,
    remote_open: bool,
    busy: bool,
    autostart: bool,
    reset_inputs: bool,
    /// Cover the current page is showing, so the payload is only fetched when
    /// the content key actually changes.
    artwork_key: Option<String>,
    artwork: Option<artwork::MediaArtwork>,
    /// Decoded phone app icons for the notifications currently listed, keyed by
    /// `<device id>:<payload hash>`. Decoding is cached so redrawing the list
    /// never decodes the same PNG twice.
    notification_icons: HashMap<String, Arc<RenderImage>>,
    /// Icon keys the cache currently covers, so the per-frame check is a cheap
    /// vector comparison instead of a decode pass.
    notification_icon_keys: Vec<String>,
    _subscriptions: Vec<Subscription>,
}

/// The cover the current page should draw. Pages that never show artwork must
/// not resolve or decode one, and a device without a cover key has nothing to
/// fetch.
fn visible_artwork_key(route: &Route, selected: Option<&DeviceView>) -> Option<String> {
    if !matches!(route, Route::Device(..) | Route::Commands(..)) {
        return None;
    }
    selected
        .filter(|device| device.reachable)
        .and_then(|device| device.now_playing.as_ref())
        .and_then(|media| media.album_art_key.clone())
}

/// Mirror the React shell's selection rules without tying them to a renderer.
fn reconcile_route(route: &Route, old: &HashSet<String>, devices: &[DeviceView]) -> Route {
    let paired: Vec<_> = devices
        .iter()
        .filter(|d| d.pair_state == PairState::Paired)
        .collect();
    if *route == Route::Pair {
        if let Some(device) = paired.iter().find(|d| !old.contains(&d.device_id)) {
            return Route::Device(device.device_id.clone(), false);
        }
    }
    if let Route::Device(id, _) | Route::Commands(id) = route {
        if !paired.iter().any(|d| &d.device_id == id) {
            return paired
                .first()
                .map(|d| Route::Device(d.device_id.clone(), false))
                .unwrap_or(Route::Pair);
        }
    }
    route.clone()
}

fn valid_url(value: &str) -> bool {
    reqwest::Url::parse(value.trim())
        .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some())
}

impl MainView {
    pub fn new(
        daemon: Arc<KdeConnectDaemon>,
        bridge: Bridge,
        route: Option<Route>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        design::sync_window(window, cx);
        let devices = daemon.get_devices_list();
        let initial = route.unwrap_or_else(|| {
            devices
                .iter()
                .find(|d| d.pair_state == PairState::Paired)
                .map(|d| Route::Device(d.device_id.clone(), false))
                .unwrap_or(Route::Pair)
        });
        let ip = cx.new(|cx| InputState::new(window, cx).placeholder("192.168.1.100"));
        let url = cx.new(|cx| InputState::new(window, cx).placeholder("https://example.com"));
        let command_name =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("commands.namePlaceholder")));
        let command = cx.new(|cx| InputState::new(window, cx).placeholder("pmset displaysleepnow"));
        let seek = cx.new(|_| SliderState::new().min(0.).max(100.).step(0.1));
        let options = language_options();
        let selected = options
            .iter()
            .position(|option| option.tag == daemon.language_preference())
            .unwrap_or(0);
        let language =
            cx.new(|cx| SelectState::new(options, Some(IndexPath::new(selected)), window, cx));
        let options = theme_options();
        let selected = options
            .iter()
            .position(|option| option.0 == appearance::preference(cx))
            .unwrap_or(2);
        let theme =
            cx.new(|cx| SelectState::new(options, Some(IndexPath::new(selected)), window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&theme, window, |this, _, event, window, cx| {
                if let SelectEvent::Confirm(Some(preference)) = event {
                    this.act(Action::Theme(*preference), window, cx);
                }
            }),
            cx.subscribe_in(&language, window, |this, _, event, window, cx| {
                if let SelectEvent::Confirm(Some(tag)) = event {
                    this.act(Action::Language(tag), window, cx);
                }
            }),
            cx.on_release(|this, cx| {
                if let Some(image) = this.artwork.take() {
                    cx.drop_image(image.cover, None);
                    cx.drop_image(image.backdrop, None);
                }
                for (_, image) in this.notification_icons.drain() {
                    cx.drop_image(image, None);
                }
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                this.bridge.set_focused(window.is_window_active());
                cx.notify();
            }),
            cx.subscribe_in(&ip, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.act(Action::Probe, window, cx);
                }
            }),
            cx.subscribe_in(&url, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.act(Action::Share, window, cx);
                }
            }),
            cx.subscribe_in(&command, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.act(Action::AddCommand, window, cx);
                }
            }),
            cx.subscribe_in(&seek, window, |this, _, event, _, cx| {
                if let SliderEvent::Release(value) = event {
                    if let Some(device) = this.selected() {
                        if let Some(media) = &device.now_playing {
                            if device.reachable && media.can_seek {
                                let result = this.daemon.send_mpris_seek(
                                    &device.device_id,
                                    &media.player,
                                    (media.length_ms as f32 * value.start() / 100.) as i64,
                                );
                                this.finish(result.map(|_| ()), cx);
                            }
                        }
                    }
                }
            }),
        ];
        let paired_ids = devices
            .iter()
            .filter(|d| d.pair_state == PairState::Paired)
            .map(|d| d.device_id.clone())
            .collect();
        let host = daemon.get_host_info();
        let transfers = daemon.get_transfers_list();
        let this = Self {
            daemon,
            bridge,
            route: initial,
            devices,
            transfers,
            reported_failures: HashSet::new(),
            host,
            paired_ids,
            ip,
            url,
            command_name,
            command,
            seek,
            language,
            theme,
            window: window.window_handle(),
            remote_focus: cx.focus_handle(),
            share_open: false,
            remote_open: false,
            busy: false,
            autostart: services::autostart_enabled(),
            reset_inputs: false,
            artwork_key: None,
            artwork: None,
            notification_icons: HashMap::new(),
            notification_icon_keys: Vec::new(),
            _subscriptions: subscriptions,
        };
        // A weak task dies with the window; no hidden views or polling service survive it.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            if this
                .update(cx, |view, cx| {
                    if view
                        .selected()
                        .is_some_and(|d| d.now_playing.as_ref().is_some_and(|m| m.is_playing))
                    {
                        cx.notify();
                    }
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
        if this.route == Route::Pair {
            let daemon = this.daemon.clone();
            crate::runtime::spawn(async move {
                daemon.broadcast_udp_discovery().await;
            });
        }
        this
    }

    pub fn navigate(&mut self, route: Route, cx: &mut Context<Self>) {
        self.route = route;
        self.reset_inputs = true;
        self.share_open = false;
        self.remote_open = false;
        if self.route == Route::Pair {
            let daemon = self.daemon.clone();
            crate::runtime::spawn(async move {
                daemon.broadcast_udp_discovery().await;
            });
        }
        self.refresh(cx);
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.devices = self.daemon.get_devices_list();
        let route = reconcile_route(&self.route, &self.paired_ids, &self.devices);
        if route != self.route {
            self.reset_inputs = true;
            self.remote_open = false;
            self.share_open = false;
        }
        self.route = route;
        self.paired_ids = self
            .devices
            .iter()
            .filter(|d| d.pair_state == PairState::Paired)
            .map(|d| d.device_id.clone())
            .collect();
        self.transfers = self.daemon.get_transfers_list();
        let live: HashSet<String> = self
            .transfers
            .iter()
            .map(|transfer| transfer.id.clone())
            .collect();
        self.reported_failures.retain(|id| live.contains(id));
        let newly_failed: Vec<(String, String)> = self
            .transfers
            .iter()
            .filter(|transfer| {
                transfer.status == "Failed" && !self.reported_failures.contains(&transfer.id)
            })
            .map(|transfer| {
                (
                    transfer.id.clone(),
                    transfer
                        .error
                        .clone()
                        .unwrap_or_else(|| tr("transfer.failed")),
                )
            })
            .collect();
        for (transfer_id, message) in newly_failed {
            self.reported_failures.insert(transfer_id);
            design::report_error(message, self.window, cx);
        }
        self.host = self.daemon.get_host_info();
        if !self.selected().is_some_and(|d| d.reachable) {
            self.remote_open = false;
            self.share_open = false;
        }
        cx.notify();
    }

    fn selected(&self) -> Option<&DeviceView> {
        match &self.route {
            Route::Device(id, _) | Route::Commands(id) => self
                .devices
                .iter()
                .find(|d| &d.device_id == id && d.pair_state == PairState::Paired),
            _ => None,
        }
    }

    fn update_artwork(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next_key = visible_artwork_key(&self.route, self.selected());
        if next_key == self.artwork_key {
            return;
        }
        let next = next_key
            .as_deref()
            .and_then(|key| self.daemon.get_album_art(key))
            .and_then(|data| artwork::decode(&data));
        self.artwork_key = next_key;
        if let Some(previous) = self.artwork.take() {
            cx.drop_image(previous.cover, Some(window));
            cx.drop_image(previous.backdrop, Some(window));
        }
        self.artwork = next;
    }

    /// Keeps the decoded app icons in step with the notifications currently
    /// listed. Only the selected device's icons are kept, so switching devices
    /// releases the previous set instead of growing the cache.
    fn update_notification_icons(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(device) = self.selected() else {
            self.notification_icon_keys.clear();
            for (_, image) in self.notification_icons.drain() {
                cx.drop_image(image, Some(window));
            }
            return;
        };

        let device_id = device.device_id.clone();

        // Compare against the cached keys without allocating, because this runs
        // on every frame.
        let up_to_date = device
            .notifications
            .iter()
            .filter_map(|notification| notification.icon_key.as_deref())
            .count()
            == self.notification_icon_keys.len()
            && device
                .notifications
                .iter()
                .filter_map(|notification| notification.icon_key.as_deref())
                .zip(self.notification_icon_keys.iter())
                .all(|(hash, key)| {
                    key.strip_prefix(device_id.as_str())
                        .and_then(|rest| rest.strip_prefix(':'))
                        == Some(hash)
                });
        if up_to_date {
            return;
        }

        let needed: Vec<(String, String)> = device
            .notifications
            .iter()
            .filter_map(|notification| {
                notification
                    .icon_key
                    .as_ref()
                    .map(|hash| (format!("{device_id}:{hash}"), hash.clone()))
            })
            .collect();

        let stale: Vec<String> = self
            .notification_icons
            .keys()
            .filter(|key| !needed.iter().any(|(needed, _)| needed == *key))
            .cloned()
            .collect();
        for key in stale {
            if let Some(image) = self.notification_icons.remove(&key) {
                cx.drop_image(image, Some(window));
            }
        }

        for (key, hash) in &needed {
            if self.notification_icons.contains_key(key) {
                continue;
            }
            let Some(data) = self.daemon.get_notification_icon(&device_id, hash) else {
                continue;
            };
            if let Some(image) = artwork::decode_notification_icon(&data) {
                self.notification_icons.insert(key.clone(), image);
            }
        }
        self.notification_icon_keys = needed.into_iter().map(|(key, _)| key).collect();
    }

    fn finish(&mut self, result: anyhow::Result<()>, cx: &mut Context<Self>) {
        self.busy = false;
        if let Err(error) = result {
            design::report_error(format!("{error:#}"), self.window, cx);
        }
        self.refresh(cx);
    }

    fn run(
        &mut self,
        future: impl Future<Output = anyhow::Result<()>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        let task = crate::runtime::Task::new(future);
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update(cx, |this, cx| this.finish(result, cx));
        })
        .detach();
        cx.notify();
    }

    fn button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        action: Action,
        cx: &Context<Self>,
    ) -> Button {
        design::button(id, label, action.icon())
            .on_click(cx.listener(move |this, _, window, cx| this.act(action.clone(), window, cx)))
    }

    fn toolbar_action(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        action: Action,
        cx: &Context<Self>,
    ) -> Button {
        design::icon_button(id, action.icon(), label)
            .with_size(design::CONTROL_SIZE)
            .on_click(cx.listener(move |this, _, window, cx| this.act(action.clone(), window, cx)))
    }

    fn act(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let daemon = self.daemon.clone();
        let device = self.selected().cloned();
        let result = match action {
            Action::Navigate(route) => {
                self.navigate(route, cx);
                return;
            }
            Action::Scan => {
                if self.busy {
                    return;
                }
                self.run(
                    async move {
                        daemon.broadcast_udp_discovery().await;
                        Ok(())
                    },
                    cx,
                );
                return;
            }
            Action::Probe => {
                if self.busy {
                    return;
                }
                let ip = self.ip.read(cx).value().trim().to_string();
                if ip.parse::<std::net::Ipv4Addr>().is_err() {
                    self.finish(Err(anyhow::anyhow!(tr("pair.invalidIp"))), cx);
                    return;
                }
                self.run(async move { daemon.probe_ip(&ip).await }, cx);
                return;
            }
            Action::Pair(id) => daemon.request_pairing(&id),
            Action::Accept(id) => daemon.accept_pairing(&id),
            Action::Reject(id) => daemon.unpair_or_reject(&id),
            Action::Copy(value) => daemon.copy_text_to_clipboard(&value),
            Action::Update => {
                self.bridge.send(Message::Update(None));
                return;
            }
            Action::Language(preference) => {
                let result = daemon.set_language(preference);
                if result.is_ok() {
                    crate::i18n::set_current(daemon.resolved_locale());
                    self.bridge
                        .send(Message::Tray(daemon.get_trusted_devices_menu_list()));
                    let handle = crate::runtime::AppHandle::new(self.bridge.clone());
                    crate::macos_notify::refresh_notification_action_titles(&handle);
                }
                let options = language_options();
                let selected = options
                    .iter()
                    .position(|option| option.tag == daemon.language_preference())
                    .unwrap_or(0);
                self.language.update(cx, |select, cx| {
                    select.set_items(options, window, cx);
                    select.set_selected_index(Some(IndexPath::new(selected)), window, cx);
                });
                self.sync_theme_selector(window, cx);
                result
            }
            Action::Theme(preference) => {
                let result = appearance::set(preference, cx);
                self.sync_theme_selector(window, cx);
                result
            }
            Action::Autostart(enabled) => {
                let result = services::set_autostart(enabled);
                self.autostart = services::autostart_enabled();
                result
            }
            Action::Preset(key, command) => {
                self.command_name
                    .update(cx, |input, cx| input.set_value(tr(key), window, cx));
                self.command
                    .update(cx, |input, cx| input.set_value(command, window, cx));
                return;
            }
            action => {
                let Some(device) = device else {
                    return;
                };
                let id = device.device_id;
                match action {
                    Action::Toggle(key, enabled) => match key {
                        "clipboard" => daemon.set_device_clipboard_sync(&id, enabled),
                        "presenter" => daemon.set_device_presenter(&id, enabled),
                        "notifications" => daemon.set_device_notifications_sync(&id, enabled),
                        "otp" => daemon.set_device_auto_copy_otp(&id, enabled),
                        "calls" => daemon.set_device_pause_media_on_calls(&id, enabled),
                        "reconnect" => daemon.set_device_auto_reconnect(&id, enabled),
                        _ => Ok(()),
                    },
                    Action::SaveFolder => {
                        let receiver = cx.prompt_for_paths(PathPromptOptions {
                            files: false,
                            directories: true,
                            multiple: false,
                            prompt: Some(tr("deviceSettings.selectSaveLocation").into()),
                        });
                        cx.spawn(async move |this, cx| match receiver.await {
                            Ok(Ok(Some(paths))) => {
                                if let Some(path) = paths.first() {
                                    let result = daemon
                                        .set_device_save_location(&id, &path.to_string_lossy());
                                    let _ = this.update(cx, |this, cx| this.finish(result, cx));
                                }
                            }
                            Ok(Err(error)) => {
                                let _ = this.update(cx, |this, cx| this.finish(Err(error), cx));
                            }
                            _ => (),
                        })
                        .detach();
                        return;
                    }
                    Action::OpenSaveFolder => {
                        let path = PathBuf::from(&device.save_location);
                        if path.is_dir() {
                            open::that_detached(path).map_err(Into::into)
                        } else {
                            Err(anyhow::anyhow!(
                                "{}: {}",
                                tr("deviceSettings.saveLocationUnavailable"),
                                device.save_location
                            ))
                        }
                    }
                    Action::Unpair => daemon.unpair_or_reject(&id),
                    Action::AddCommand => {
                        let name = self.command_name.read(cx).value().trim().to_string();
                        let command = self.command.read(cx).value().trim().to_string();
                        if name.is_empty() || command.is_empty() {
                            Err(anyhow::anyhow!(tr("commands.required")))
                        } else {
                            let result = daemon.add_device_run_command(&id, &name, &command);
                            if result.is_ok() {
                                self.command_name
                                    .update(cx, |v, cx| v.set_value("", window, cx));
                                self.command.update(cx, |v, cx| v.set_value("", window, cx));
                            }
                            result
                        }
                    }
                    Action::RemoveCommand(key) => daemon.remove_device_run_command(&id, &key),
                    action => {
                        if !device.reachable {
                            return;
                        }
                        match action {
                            Action::Ring => daemon.ring_device(&id),
                            Action::Media(action) => device
                                .now_playing
                                .map(|m| daemon.send_mpris_action(&id, &m.player, action))
                                .unwrap_or(Ok(())),
                            Action::Browse => {
                                self.bridge.send(Message::Browse(id, device.device_name));
                                return;
                            }
                            Action::Dismiss(notification) => {
                                daemon.dismiss_device_notification(&id, &notification)
                            }
                            Action::ToggleShare => {
                                self.share_open = !self.share_open;
                                cx.notify();
                                return;
                            }
                            Action::Remote => {
                                self.remote_open = !self.remote_open;
                                if self.remote_open {
                                    window.focus(&self.remote_focus, cx);
                                }
                                cx.notify();
                                return;
                            }
                            Action::Share => {
                                let url = self.url.read(cx).value().trim().to_string();
                                if !valid_url(&url) {
                                    Err(anyhow::anyhow!(tr("quickActions.invalidLink")))
                                } else {
                                    let result = daemon.send_url_to_device(&id, &url).map(|_| ());
                                    if result.is_ok() {
                                        self.share_open = false;
                                        self.url.update(cx, |v, cx| v.set_value("", window, cx));
                                    }
                                    result
                                }
                            }
                            Action::PickFiles => {
                                if self.busy {
                                    return;
                                }
                                let receiver = cx.prompt_for_paths(PathPromptOptions {
                                    files: true,
                                    directories: false,
                                    multiple: true,
                                    prompt: Some(
                                        tr_with(
                                            "quickActions.sendFilesTitle",
                                            &[("device", &device.device_name)],
                                        )
                                        .into(),
                                    ),
                                });
                                cx.spawn(async move |this, cx| match receiver.await {
                                    Ok(Ok(Some(paths))) if !paths.is_empty() => {
                                        let task = crate::runtime::Task::new(async move {
                                            daemon
                                                .send_files_to_device(&id, paths)
                                                .await
                                                .map(|_| ())
                                        });
                                        let result = task.await.unwrap_or_else(|e| Err(e.into()));
                                        let _ = this.update(cx, |this, cx| this.finish(result, cx));
                                    }
                                    Ok(Err(error)) => {
                                        let _ =
                                            this.update(cx, |this, cx| this.finish(Err(error), cx));
                                    }
                                    _ => (),
                                })
                                .detach();
                                return;
                            }
                            _ => Ok(()),
                        }
                    }
                }
            }
        };
        self.finish(result, cx);
    }

    fn send_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(device) = self.selected().filter(|d| d.reachable) else {
            return;
        };
        let id = device.device_id.clone();
        let daemon = self.daemon.clone();
        if paths.is_empty() || self.busy {
            return;
        }
        self.run(
            async move { daemon.send_files_to_device(&id, paths).await.map(|_| ()) },
            cx,
        );
    }

    pub(crate) fn intercept_remote_keystroke(
        &mut self,
        stroke: &Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        self.send_remote_stroke(stroke, cx)
    }

    fn remote_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.send_remote_stroke(&event.keystroke, cx) {
            cx.stop_propagation();
        }
    }

    fn send_remote_stroke(&mut self, stroke: &Keystroke, cx: &mut Context<Self>) -> bool {
        if !self.remote_open {
            return false;
        }
        let Some(device) = self.selected().filter(|d| d.reachable) else {
            return false;
        };
        let id = device.device_id.clone();
        let modifiers = stroke.modifiers;
        let (key, special) = if (modifiers.platform || modifiers.control) && stroke.key == "v" {
            (
                cx.read_from_clipboard()
                    .and_then(|c| c.text())
                    .unwrap_or_default(),
                0,
            )
        } else {
            let special = special_key(&stroke.key);
            (
                if special > 0 {
                    String::new()
                } else {
                    stroke.key_char.clone().unwrap_or_default()
                },
                special,
            )
        };
        if special > 0 || !key.is_empty() {
            let paste = (modifiers.platform || modifiers.control) && stroke.key == "v";
            let result = self.daemon.send_packet_to_device(
                &id,
                &NetworkPacket::remote_keyboard_keypress(
                    &key,
                    special,
                    !paste
                        && modifiers.shift
                        && (special > 0
                            || modifiers.control
                            || modifiers.alt
                            || modifiers.platform),
                    !paste && modifiers.control,
                    !paste && modifiers.alt,
                    !paste && modifiers.platform,
                    false,
                ),
            );
            if let Err(error) = result {
                design::report_error(error.to_string(), self.window, cx);
            }
        }
        true
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let devices = v_flex().w_full().gap(design::space::TIGHT).children(self.devices.iter()
            .filter(|device| device.pair_state == PairState::Paired).map(|device| {
                let id = device.device_id.clone();
                let selected = matches!(&self.route, Route::Device(current, _) | Route::Commands(current) if current == &id);
                design::navigation_button(SharedString::from(format!("device-{id}")),
                    device.device_name.clone(), device_icon(&device.device_type), selected, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.navigate(Route::Device(id.clone(), false), cx)))
            }));
        let navigation = v_flex().w_full().gap(design::space::TIGHT).children([
            design::navigation_button(
                "nav-pair",
                tr("sidebar.pairNewDevice"),
                AppIcon::Plus,
                self.route == Route::Pair,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.navigate(Route::Pair, cx))),
            design::navigation_button(
                "nav-settings",
                tr("sidebar.settings"),
                AppIcon::Settings,
                self.route == Route::Settings,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.navigate(Route::Settings, cx))),
        ]);
        v_flex()
            .id("velquo-sidebar")
            .h_full()
            .flex_shrink_0()
            .min_h_0()
            .bg(transparent_black())
            .text_color(cx.theme().sidebar_foreground)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .text_left()
            .w_56()
            // Transparent macOS titlebars overlay the content's top edge.
            .child(div().h_8().flex_shrink_0())
            .child(
                h_flex()
                    .px_5()
                    .pt_3()
                    .pb_5()
                    .gap(design::space::GROUP)
                    .flex_shrink_0()
                    .child(
                        v_flex()
                            .min_w_0()
                            .gap(design::space::TIGHT)
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Velquo"),
                            )
                            .child(design::muted("KDE Connect", cx)),
                    ),
            )
            .child(
                v_flex()
                    .id("sidebar-devices")
                    .flex_1()
                    .min_h_0()
                    .px_3()
                    .gap(design::space::RELATED)
                    .child(
                        div()
                            .px_2()
                            .child(design::heading(tr("sidebar.devices"), cx)),
                    )
                    .child(devices)
                    .overflow_y_scrollbar(),
            )
            .child(v_flex().w_full().flex_shrink_0().p_3().child(navigation))
            .into_any_element()
    }

    fn pair_page(&self, cx: &Context<Self>) -> AnyElement {
        let mut content = design::page().child(design::header(
            tr("pair.availableDevices"),
            self.toolbar_action("scan", tr("common.refresh"), Action::Scan, cx)
                .icon(AppIcon::RefreshCw)
                .loading(self.busy),
            cx,
        ));
        let available: Vec<_> = self
            .devices
            .iter()
            .filter(|d| d.pair_state != PairState::Paired && d.reachable)
            .collect();
        if available.is_empty() {
            content = content.child(design::empty_with_icon(
                AppIcon::Wifi,
                tr("pair.searching"),
                tr("pair.searchingHint"),
            ));
        }
        let has_available = !available.is_empty();
        let mut device_rows = v_flex().w_full().gap(design::space::GROUP);
        for device in available {
            device_rows = device_rows.child(self.pair_device_card(device, cx));
        }
        if has_available {
            content = content.child(device_rows);
        }
        content
            .child(design::section(
                tr("pair.connectByIp"),
                h_flex()
                    .gap(design::space::RELATED)
                    .child(Input::new(&self.ip).flex_1().min_w_0())
                    .child(
                        self.button("probe", tr("pair.connect"), Action::Probe, cx)
                            .disabled(self.busy),
                    ),
                cx,
            ))
            .into_any_element()
    }

    /// One discovered device, whether it is waiting to be paired or waiting on a
    /// pairing decision, as the same card: identity on the left, the action that
    /// moves it forward on the right.
    fn pair_device_card(&self, device: &DeviceView, cx: &Context<Self>) -> AnyElement {
        let id = device.device_id.clone();
        let mut identity = v_flex()
            .flex_1()
            .min_w_0()
            .gap(design::space::TIGHT)
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(device.device_name.clone()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{} · {}", device.device_type, device.address)),
            );
        if let Some(key) = &device.verification_key {
            identity = identity.child(
                div()
                    .text_sm()
                    .font_family(cx.theme().mono_font_family.clone())
                    .child(key.clone()),
            );
        }
        let mut actions = h_flex()
            .flex_shrink_0()
            .items_center()
            .gap(design::space::RELATED);
        actions = match device.pair_state {
            PairState::Requested => {
                identity = identity.child(design::muted(tr("pair.confirmOnDevice"), cx));
                actions.child(self.button(
                    SharedString::from(format!("cancel-{id}")),
                    tr("common.cancel"),
                    Action::Reject(id.clone()),
                    cx,
                ))
            }
            PairState::RequestedByPeer => {
                identity = identity.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().primary)
                        .child(tr("pair.incomingRequest")),
                );
                actions
                    .child(
                        self.button(
                            SharedString::from(format!("accept-{id}")),
                            tr("pair.accept"),
                            Action::Accept(id.clone()),
                            cx,
                        )
                        .primary(),
                    )
                    .child(self.button(
                        SharedString::from(format!("reject-{id}")),
                        tr("pair.reject"),
                        Action::Reject(id.clone()),
                        cx,
                    ))
            }
            _ => actions.child(
                self.button(
                    SharedString::from(format!("pair-{id}")),
                    tr("pair.pair"),
                    Action::Pair(id.clone()),
                    cx,
                )
                .primary(),
            ),
        };
        design::panel(cx)
            .gap(design::space::RELATED)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap(design::space::SECTION)
                    .child(identity)
                    .child(actions),
            )
            .into_any_element()
    }

    fn device_header(&self, device: &DeviceView, settings: bool, cx: &Context<Self>) -> AnyElement {
        let status = device_status(
            device.reachable,
            device.last_seen_secs,
            crate::kdeconnect::packet::current_secs(),
        );
        v_flex()
            .w_full()
            .gap(design::space::GROUP)
            .child(design::header(
                device.device_name.clone(),
                self.toolbar_action(
                    "device-settings",
                    tr(if settings {
                        "device.backToDevice"
                    } else {
                        "device.settings"
                    }),
                    Action::Navigate(Route::Device(device.device_id.clone(), !settings)),
                    cx,
                )
                .icon(if settings {
                    AppIcon::ArrowLeft
                } else {
                    AppIcon::Settings
                }),
                cx,
            ))
            .child(
                h_flex()
                    .gap(design::space::RELATED)
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .when(device.reachable, |row| {
                        row.child(
                            div()
                                .size_1p5()
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(cx.theme().success),
                        )
                    })
                    .child(status),
            )
            .when(
                device.battery_charge.is_some() || !device.sim_signals.is_empty(),
                |header| {
                    header.child(
                        h_flex()
                            .gap(design::space::GROUP)
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .children(device.battery_charge.map(|charge| {
                                h_flex()
                                    .gap(design::space::TIGHT)
                                    .when(
                                        charge <= 20 && device.battery_charging != Some(true),
                                        |row| row.text_color(cx.theme().warning),
                                    )
                                    .child(
                                        Icon::new(if device.battery_charging == Some(true) {
                                            AppIcon::BatteryCharging
                                        } else {
                                            AppIcon::Battery
                                        })
                                        .xsmall(),
                                    )
                                    .child(format!("{charge}%"))
                            }))
                            .children(device.sim_signals.iter().map(|s| {
                                h_flex()
                                    .gap(design::space::TIGHT)
                                    .child(Icon::new(AppIcon::Signal).xsmall())
                                    .child(s.network_type.clone())
                            })),
                    )
                },
            )
            .into_any_element()
    }

    /// One transfer entry in the received-file timeline: name, state, and the
    /// button that reveals the saved file.
    fn transfer_card(&self, transfer: &TransferItem, cx: &Context<Self>) -> Div {
        let in_progress = transfer.status == "InProgress";
        let percent = if transfer.status == "Completed" {
            100
        } else {
            transfer
                .transferred_bytes
                .saturating_mul(100)
                .checked_div(transfer.total_bytes)
                .unwrap_or(0)
                .min(100)
        };
        let detail = if in_progress {
            format!(
                "{} · {} / {} · {}%",
                transfer_status_label(&transfer.status, &transfer.direction),
                bytes(transfer.transferred_bytes),
                bytes(transfer.total_bytes),
                percent
            )
        } else {
            format!(
                "{} · {}",
                transfer_status_label(&transfer.status, &transfer.direction),
                bytes(transfer.total_bytes)
            )
        };

        design::panel(cx)
            .gap(design::space::RELATED)
            .child(
                h_flex()
                    .min_w_0()
                    .gap(design::space::RELATED)
                    .justify_between()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(transfer.filename.clone()),
                    )
                    .children(transfer.saved_path.as_ref().map(|path| {
                        self.button(
                            SharedString::from(format!("reveal-{}", transfer.id)),
                            tr("transfer.openLocation"),
                            Action::Copy(path.clone()),
                            cx,
                        )
                        .icon(AppIcon::FolderOpen)
                        .on_click(cx.listener({
                            let path = PathBuf::from(path);
                            move |this, _, _, cx| this.open_saved_location(&path, cx)
                        }))
                    })),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(detail),
            )
            .when(in_progress, |card| {
                card.child(
                    div()
                        .h_1()
                        .w_full()
                        .rounded_full()
                        .bg(cx.theme().muted)
                        .child(
                            div()
                                .h_full()
                                .w(relative(percent as f32 / 100.))
                                .bg(cx.theme().primary),
                        ),
                )
            })
    }

    /// Reveals a saved file in Finder, or says why it cannot when the file was
    /// moved or deleted after the transfer finished. Errors belong in a toast,
    /// never in the timeline entry.
    fn open_saved_location(&mut self, path: &Path, cx: &mut Context<Self>) {
        if path.exists() {
            cx.reveal_path(path);
        } else {
            design::report_error(tr("transfer.openLocationFailed"), self.window, cx);
        }
    }

    fn control_page(&self, device: &DeviceView, cx: &Context<Self>) -> AnyElement {
        let mut content = design::page().child(design::status_section(
            self.device_header(device, false, cx),
            cx,
        ));
        let online = device.reachable;
        let quick_actions = h_flex()
            .w_full()
            .min_w_0()
            .gap(design::space::RELATED)
            .child(
                self.button(
                    "share-link",
                    tr("quickActions.shareLink"),
                    Action::ToggleShare,
                    cx,
                )
                .icon(AppIcon::Link)
                .border_color(design::surface_border(cx))
                .when(!self.share_open, |button| {
                    button.bg(design::surface_background(cx))
                })
                .selected(self.share_open)
                .flex_1()
                .min_w_0()
                .tooltip(tr("quickActions.shareLink"))
                .disabled(!online),
            )
            .child(
                self.button("ring", tr("quickActions.ringPhone"), Action::Ring, cx)
                    .icon(AppIcon::BellRing)
                    .border_color(design::surface_border(cx))
                    .bg(design::surface_background(cx))
                    .flex_1()
                    .min_w_0()
                    .tooltip(tr("quickActions.ringPhone"))
                    .disabled(!online),
            )
            .child(
                self.button("remote", tr("quickActions.remoteInput"), Action::Remote, cx)
                    .icon(AppIcon::Keyboard)
                    .border_color(design::surface_border(cx))
                    .when(!self.remote_open, |button| {
                        button.bg(design::surface_background(cx))
                    })
                    .selected(self.remote_open)
                    .flex_1()
                    .min_w_0()
                    .tooltip(tr("quickActions.remoteInput"))
                    .disabled(!online),
            )
            .child(
                self.button(
                    "browse-files",
                    tr("quickActions.browseFiles"),
                    Action::Browse,
                    cx,
                )
                .icon(AppIcon::FolderOpen)
                .bg(design::surface_background(cx))
                .border_color(design::surface_border(cx))
                .disabled(!online)
                .flex_1()
                .min_w_0()
                .tooltip(tr("quickActions.browseFiles")),
            );
        content = content.child(design::section(tr("quickActions.title"), quick_actions, cx));
        if self.share_open {
            content = content.child(
                design::panel(cx)
                    .child(design::heading(tr("quickActions.pasteLink"), cx))
                    .child(
                        h_flex()
                            .gap(design::space::RELATED)
                            .child(Input::new(&self.url).flex_1().min_w_0())
                            .child(
                                self.button(
                                    "send-link",
                                    tr("quickActions.sendLink"),
                                    Action::Share,
                                    cx,
                                )
                                .primary(),
                            ),
                    ),
            );
        }
        if self.remote_open {
            content = content.child(
                design::panel(cx)
                    .id("remote-capture")
                    .track_focus(&self.remote_focus)
                    .key_context("RemoteKeyboard")
                    .border_color(cx.theme().primary)
                    .on_key_down(cx.listener(Self::remote_key))
                    .on_action(
                        cx.listener(|this, _: &gpui_kit::base::input::Paste, _, cx| {
                            if let Some(text) =
                                cx.read_from_clipboard().and_then(|item| item.text())
                            {
                                if let Some(device) = this.selected().filter(|d| d.reachable) {
                                    let result = this.daemon.send_packet_to_device(
                                        &device.device_id,
                                        &NetworkPacket::remote_keyboard_keypress(
                                            &text, 0, false, false, false, false, false,
                                        ),
                                    );
                                    this.finish(result, cx);
                                }
                            }
                            cx.stop_propagation();
                        }),
                    )
                    .on_click(
                        cx.listener(|this, _, window, cx| window.focus(&this.remote_focus, cx)),
                    )
                    .child(tr_with(
                        "quickActions.capturingKeystrokesFor",
                        &[("device", &device.device_name)],
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr("quickActions.remoteKeyboardHint")),
                    )
                    .child(h_flex().justify_end().child(self.button(
                        "remote-close",
                        tr("common.close"),
                        Action::Remote,
                        cx,
                    ))),
            );
        }
        if let Some(media) = device
            .now_playing
            .as_ref()
            .filter(|m| device.reachable && !m.title.is_empty())
        {
            let position = (media.position_ms
                + if media.is_playing {
                    (current_millis() - media.position_updated_at_ms).max(0)
                } else {
                    0
                })
            .clamp(0, media.length_ms.max(0));
            content = content.child(
                design::panel(cx)
                    .child(
                        h_flex()
                            .min_w_0()
                            .justify_between()
                            .gap(design::space::RELATED)
                            .children(self.artwork.as_ref().map(|image| {
                                img(image.cover.clone())
                                    .size_12()
                                    .rounded(cx.theme().radius_tokens().lg)
                                    .object_fit(ObjectFit::Cover)
                            }))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(design::space::TIGHT)
                                    .child(
                                        div()
                                            .font_weight(FontWeight::MEDIUM)
                                            .truncate()
                                            .child(media.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .truncate()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(media_subtitle(
                                                &media.artist,
                                                &media.album,
                                                &media.player,
                                            )),
                                    ),
                            )
                            .child(
                                design::icon_button(
                                    "previous",
                                    AppIcon::SkipBack,
                                    tr("media.previousTrack"),
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.act(Action::Media("Previous"), window, cx)
                                }))
                                .disabled(!media.can_go_previous),
                            )
                            .child(
                                Button::new("play")
                                    .with_size(design::CONTROL_SIZE)
                                    .primary()
                                    .rounded_full()
                                    .accessibility_label(tr(if media.is_playing {
                                        "media.pause"
                                    } else {
                                        "media.play"
                                    }))
                                    .tooltip(tr(if media.is_playing {
                                        "media.pause"
                                    } else {
                                        "media.play"
                                    }))
                                    .icon(if media.is_playing {
                                        AppIcon::Pause
                                    } else {
                                        AppIcon::Play
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.act(Action::Media("PlayPause"), window, cx)
                                    }))
                                    .disabled(if media.is_playing {
                                        !media.can_pause
                                    } else {
                                        !media.can_play
                                    }),
                            )
                            .child(
                                design::icon_button(
                                    "next",
                                    AppIcon::SkipForward,
                                    tr("media.nextTrack"),
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.act(Action::Media("Next"), window, cx)
                                }))
                                .disabled(!media.can_go_next),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(design::space::RELATED)
                            .child(duration(position))
                            .child(Slider::new(&self.seek).disabled(!media.can_seek).flex_1())
                            .child(duration(media.length_ms)),
                    ),
            );
        }
        content = content.child(
            Button::new("file-drop")
                .with_size(design::CONTROL_SIZE)
                .w_full()
                .h_auto()
                .min_h(px(96.))
                .px_4()
                .py_4()
                .rounded(cx.theme().radius_tokens().lg)
                .border_1()
                .border_color(design::surface_border(cx))
                .border_dashed()
                .bg(design::surface_background(cx))
                .disabled(!online || self.busy)
                .accessibility_label(tr_with(
                    "drop.dropFilesToSend",
                    &[("device", &device.device_name)],
                ))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap(design::space::GROUP)
                        .child(
                            h_flex()
                                .size_10()
                                .flex_shrink_0()
                                .justify_center()
                                .rounded(cx.theme().radius_tokens().lg)
                                .bg(cx.theme().primary.opacity(0.08))
                                .child(
                                    Icon::new(AppIcon::Upload)
                                        .with_size(design::CONTROL_SIZE)
                                        .text_color(if online {
                                            cx.theme().primary
                                        } else {
                                            cx.theme().muted_foreground
                                        }),
                                ),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(design::space::TIGHT)
                                .text_left()
                                .child(div().truncate().font_weight(FontWeight::MEDIUM).child(
                                    tr_with(
                                        "drop.dropFilesToSend",
                                        &[("device", &device.device_name)],
                                    ),
                                ))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr("drop.orClickToBrowse")),
                                ),
                        ),
                )
                .when(online && !self.busy, |button| {
                    button.drag_over::<ExternalPaths>(|style, _, _, cx| {
                        style
                            .border_color(cx.theme().primary)
                            .bg(cx.theme().primary.opacity(0.08))
                    })
                })
                .on_click(
                    cx.listener(|this, _, window, cx| this.act(Action::PickFiles, window, cx)),
                )
                .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                    this.send_paths(paths.paths().to_vec(), cx)
                })),
        );
        let received: Vec<_> = self
            .transfers
            .iter()
            .filter(|transfer| transfer.device_id == device.device_id && transfer.kind == "File")
            .take(6)
            .collect();
        if !received.is_empty() {
            let today = chrono::Local::now().date_naive();
            let stamps: Vec<_> = received
                .iter()
                .map(|transfer| notification_timeline::stamp(transfer.timestamp_ms, today))
                .collect();
            let mut timeline = v_flex().w_full();
            for (index, transfer) in received.iter().enumerate() {
                let stamp = &stamps[index];
                let first = index == 0 || stamps[index - 1].date != stamp.date;
                let last = index + 1 == stamps.len() || stamps[index + 1].date != stamp.date;
                if first {
                    timeline = timeline.child(
                        div()
                            .pb(design::space::GROUP)
                            .when(index > 0, |header| header.pt(design::space::SECTION))
                            .child(design::heading(stamp.label.clone(), cx)),
                    );
                }
                timeline = timeline.child(notification_timeline::entry(
                    stamp.time.clone(),
                    self.transfer_card(transfer, cx),
                    first,
                    last,
                    cx,
                ));
            }
            content = content.child(design::section(tr("transfer.historyTitle"), timeline, cx));
        }
        let mut notifications = v_flex().w_full();
        if device.notifications.is_empty() {
            notifications = notifications.child(design::empty_with_icon(
                AppIcon::Bell,
                tr_with("notifications.empty", &[("device", &device.device_name)]),
                "",
            ));
        }
        let today = chrono::Local::now().date_naive();
        let mut ordered: Vec<_> = device.notifications.iter().collect();
        ordered.sort_by_key(|notification| {
            std::cmp::Reverse(
                if notification.timestamp_ms > 0
                    && chrono::DateTime::from_timestamp_millis(notification.timestamp_ms).is_some()
                {
                    notification.timestamp_ms
                } else {
                    i64::MIN
                },
            )
        });
        let stamps: Vec<_> = ordered
            .iter()
            .map(|notification| notification_timeline::stamp(notification.timestamp_ms, today))
            .collect();
        for (index, notification) in ordered.into_iter().enumerate() {
            let stamp = &stamps[index];
            let first = index == 0 || stamps[index - 1].date != stamp.date;
            let last = index + 1 == stamps.len() || stamps[index + 1].date != stamp.date;
            if first {
                notifications = notifications.child(
                    div()
                        .pb(design::space::GROUP)
                        .when(index > 0, |header| header.pt(design::space::SECTION))
                        .child(design::heading(stamp.label.clone(), cx)),
                );
            }
            // Conversation cards already list the newest messages, and the phone
            // repeats the last one in `text` for compatibility, so the body would
            // otherwise duplicate the final line.
            let body: &str = if !notification.conversation.is_empty() {
                ""
            } else if notification.text.is_empty() {
                &notification.ticker
            } else {
                &notification.text
            };
            let meta = match notification.group_name.as_deref() {
                Some(group) if !group.is_empty() => {
                    format!("{} · {}", notification.app_name, group)
                }
                _ => notification.app_name.clone(),
            };
            let app_icon = notification.icon_key.as_ref().and_then(|hash| {
                self.notification_icons
                    .get(&format!("{}:{}", device.device_id, hash))
                    .cloned()
            });
            let mut row = design::panel(cx)
                .gap(design::space::RELATED)
                .child(
                    h_flex()
                        .min_w_0()
                        .h_6()
                        .gap(design::space::RELATED)
                        .justify_between()
                        .children(app_icon.map(|icon| {
                            img(icon)
                                .size_4()
                                .flex_none()
                                .rounded(cx.theme().radius_tokens().sm)
                                .object_fit(ObjectFit::Contain)
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .child(meta.clone()),
                        )
                        .children(notification.is_clearable.then(|| {
                            design::icon_button(
                                SharedString::from(format!("dismiss-{}", notification.id)),
                                AppIcon::X,
                                tr("notifications.dismiss"),
                            )
                            .on_click(cx.listener({
                                let id = notification.id.clone();
                                move |this, _, window, cx| {
                                    this.act(Action::Dismiss(id.clone()), window, cx)
                                }
                            }))
                            .disabled(!online)
                        })),
                )
                .when(!notification.title.trim().is_empty(), |row| {
                    row.child(
                        div()
                            .min_w_0()
                            .font_weight(FontWeight::MEDIUM)
                            .child(notification.title.clone()),
                    )
                })
                .when(!body.trim().is_empty(), |row| {
                    row.child(div().min_w_0().text_sm().child(body.to_string()))
                })
                .when(!notification.conversation.is_empty(), |row| {
                    // The phone sends the full MessagingStyle history; showing
                    // the last few lines is what the phone's own notification
                    // does and avoids turning one card into a chat log.
                    let skip = notification
                        .conversation
                        .len()
                        .saturating_sub(MAX_RENDERED_MESSAGES);
                    row.children(notification.conversation.iter().skip(skip).map(|message| {
                        let line = if message.sender.trim().is_empty() {
                            message.content.clone()
                        } else {
                            format!("{}: {}", message.sender, message.content)
                        };
                        div()
                            .min_w_0()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(line)
                    }))
                });
            if let Some(code) = &notification.otp_code {
                row = row.child(
                    self.button(
                        SharedString::from(format!("otp-{}", notification.id)),
                        format!("{} · {}", code, tr("notifications.copyCode")),
                        Action::Copy(code.clone()),
                        cx,
                    )
                    .icon(AppIcon::Copy),
                );
            }
            notifications = notifications.child(notification_timeline::entry(
                stamp.time.clone(),
                row,
                first,
                last,
                cx,
            ));
        }
        content
            .child(design::section(
                tr("notifications.title"),
                notifications,
                cx,
            ))
            .into_any_element()
    }

    fn toggle(
        &self,
        id: &'static str,
        label: &str,
        checked: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        design::setting_row(
            tr(label),
            Switch::new(id)
                .checked(checked)
                .accessibility_label(tr(label))
                .on_change(cx.listener(move |this, checked: &bool, window, cx| {
                    this.act(Action::Toggle(id, *checked), window, cx)
                })),
        )
        .into_any_element()
    }

    fn device_settings(&self, device: &DeviceView, cx: &Context<Self>) -> AnyElement {
        let folder = v_flex()
            .min_w_0()
            .gap(design::space::RELATED)
            .py(design::space::GROUP)
            .child(design::heading(tr("deviceSettings.fileSaveLocation"), cx))
            .child(
                h_flex()
                    .gap(design::space::RELATED)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .font_family(cx.theme().mono_font_family.clone())
                            .truncate()
                            .child(device.save_location.clone()),
                    )
                    .child(self.button("save-folder", tr("common.change"), Action::SaveFolder, cx))
                    .child(self.button(
                        "open-save-folder",
                        tr("deviceSettings.openSaveLocation"),
                        Action::OpenSaveFolder,
                        cx,
                    )),
            );
        let mut rows = vec![
            folder.into_any_element(),
            self.toggle(
                "clipboard",
                "deviceSettings.syncClipboard",
                device.sync_clipboard,
                cx,
            ),
            self.toggle(
                "presenter",
                "deviceSettings.presentationRemote",
                device.allow_presenter,
                cx,
            ),
            self.toggle(
                "notifications",
                "deviceSettings.syncNotifications",
                device.sync_notifications,
                cx,
            ),
            self.toggle(
                "otp",
                "deviceSettings.autoCopyOtp",
                device.auto_copy_otp,
                cx,
            ),
            self.toggle(
                "calls",
                "deviceSettings.pauseMediaOnCalls",
                device.pause_media_on_calls,
                cx,
            ),
            self.toggle(
                "reconnect",
                "deviceSettings.autoReconnect",
                device.auto_reconnect,
                cx,
            ),
        ];
        rows.push(
            design::setting_row(
                tr("commands.configure"),
                self.button(
                    "commands",
                    device.run_commands.len().to_string(),
                    Action::Navigate(Route::Commands(device.device_id.clone())),
                    cx,
                )
                .icon(AppIcon::ChevronRight),
            )
            .into_any_element(),
        );
        design::settings_page()
            .child(design::status_section(
                self.device_header(device, true, cx),
                cx,
            ))
            .child(design::settings_group(rows, cx))
            .child(
                self.button("unpair", tr("deviceSettings.unpair"), Action::Unpair, cx)
                    .danger()
                    .icon(AppIcon::Unlink)
                    .w_full(),
            )
            .into_any_element()
    }

    fn commands_page(&self, device: &DeviceView, cx: &Context<Self>) -> AnyElement {
        let mut content = design::page().child(design::header(
            tr("commands.configure"),
            self.toolbar_action(
                "back-settings",
                tr("common.back"),
                Action::Navigate(Route::Device(device.device_id.clone(), true)),
                cx,
            )
            .icon(AppIcon::ArrowLeft),
            cx,
        ));
        if device.run_commands.is_empty() {
            content = content.child(design::empty(
                tr("commands.empty"),
                tr("commands.emptyHint"),
            ));
        }
        let mut commands = v_flex().w_full();
        for command in &device.run_commands {
            commands = commands.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .justify_between()
                    .gap(design::space::RELATED)
                    .py_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        v_flex()
                            .gap(design::space::TIGHT)
                            .flex_1()
                            .min_w_0()
                            .child(command.name.clone())
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .truncate()
                                    .child(command.command.clone()),
                            ),
                    )
                    .child(
                        self.button(
                            SharedString::from(format!("remove-{}", command.key)),
                            tr("commands.deleteCommand"),
                            Action::RemoveCommand(command.key.clone()),
                            cx,
                        )
                        .icon(AppIcon::Trash)
                        .danger(),
                    ),
            );
        }
        if !device.run_commands.is_empty() {
            content = content.child(commands);
        }
        content
            .child(design::section(
                tr("commands.addCommand"),
                v_flex()
                    .w_full()
                    .gap(design::space::SECTION)
                    .child(
                        v_flex()
                            .gap(design::space::RELATED)
                            .child(design::heading(tr("commands.name"), cx))
                            .child(Input::new(&self.command_name)),
                    )
                    .child(
                        v_flex()
                            .gap(design::space::RELATED)
                            .child(design::heading(tr("commands.shell"), cx))
                            .child(Input::new(&self.command)),
                    )
                    .child(
                        h_flex()
                            .gap(design::space::RELATED)
                            .flex_wrap()
                            .child(self.button(
                                "preset-lock",
                                tr("commands.presetLockScreen"),
                                Action::Preset(
                                    "commands.presetLockScreen",
                                    "pmset displaysleepnow",
                                ),
                                cx,
                            ))
                            .child(self.button(
                                "preset-sleep",
                                tr("commands.presetSleepMac"),
                                Action::Preset("commands.presetSleepMac", "pmset sleepnow"),
                                cx,
                            ))
                            .child(self.button(
                                "preset-mute",
                                tr("commands.presetMuteVolume"),
                                Action::Preset(
                                    "commands.presetMuteVolume",
                                    "osascript -e \"set volume output muted true\"",
                                ),
                                cx,
                            )),
                    )
                    .child(
                        self.button("add-command", tr("commands.save"), Action::AddCommand, cx)
                            .primary()
                            .icon(AppIcon::Plus),
                    ),
                cx,
            ))
            .into_any_element()
    }

    fn sync_theme_selector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = theme_options();
        let selected = options
            .iter()
            .position(|option| option.0 == appearance::preference(cx))
            .unwrap_or(2);
        self.theme.update(cx, |select, cx| {
            select.set_items(options, window, cx);
            select.set_selected_index(Some(IndexPath::new(selected)), window, cx);
        });
    }

    fn settings_page(&self, cx: &Context<Self>) -> AnyElement {
        let theme = Select::new(&self.theme)
            .with_size(design::CONTROL_SIZE)
            .w(rems(11.))
            .accessibility_label(tr("settings.theme.label"));
        let language = Select::new(&self.language)
            .with_size(design::CONTROL_SIZE)
            .w(rems(11.))
            .accessibility_label(tr("settings.language.label"));
        let startup = Switch::new("autostart")
            .checked(self.autostart)
            .accessibility_label(tr("settings.launchOnStartup"))
            .on_change(cx.listener(|this, value: &bool, window, cx| {
                this.act(Action::Autostart(*value), window, cx)
            }));
        let rows = vec![
            design::setting_row(tr("settings.theme.label"), theme).into_any_element(),
            design::setting_row(tr("settings.language.label"), language).into_any_element(),
            design::setting_row(tr("settings.launchOnStartup"), startup).into_any_element(),
            design::setting_row(
                tr("settings.checkForUpdates"),
                self.button("updates", tr("settings.checkNow"), Action::Update, cx)
                    .icon(AppIcon::RefreshCw),
            )
            .into_any_element(),
        ];
        design::settings_page()
            .child(design::header(tr("settings.title"), div(), cx))
            .child(design::settings_group(rows, cx))
            .child(design::section(
                tr("settings.about"),
                v_flex()
                    .w_full()
                    .gap(design::space::SECTION)
                    .child(
                        h_flex()
                            .gap(design::space::GROUP)
                            .child(design::brand_tile(cx))
                            .child(
                                v_flex()
                                    .gap(design::space::TIGHT)
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Velquo"),
                                    )
                                    .child(design::muted(
                                        tr_with(
                                            "settings.version",
                                            &[("version", env!("CARGO_PKG_VERSION"))],
                                        ),
                                        cx,
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr("settings.tagline")),
                    )
                    .child(
                        h_flex()
                            .gap(design::space::RELATED)
                            .child(
                                design::button("github", "GitHub", AppIcon::ExternalLink)
                                    .on_click(|_, _, cx| cx.open_url(env!("CARGO_PKG_REPOSITORY"))),
                            )
                            .child(
                                design::button("logs", tr("settings.openLogs"), AppIcon::FileText)
                                    .on_click({
                                        let path = PathBuf::from(&self.host.log_file_path);
                                        move |_, _, cx| cx.reveal_path(&path)
                                    }),
                            ),
                    ),
                cx,
            ))
            .into_any_element()
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_artwork(window, cx);
        self.update_notification_icons(window, cx);
        if self.reset_inputs {
            self.reset_inputs = false;
            for input in [&self.url, &self.command_name, &self.command] {
                input.update(cx, |input, cx| input.set_value("", window, cx));
            }
        }
        self.bridge.set_focused(window.is_window_active());
        crate::macos_notify::set_active_notification_device(
            if matches!(self.route, Route::Device(_, false)) {
                self.selected().map(|d| d.device_id.as_str())
            } else {
                None
            },
        );
        if let Some(media) = self.selected().and_then(|d| d.now_playing.as_ref()) {
            let position = media.position_ms
                + if media.is_playing {
                    (current_millis() - media.position_updated_at_ms).max(0)
                } else {
                    0
                };
            let pct = if media.length_ms > 0 {
                (position as f32 / media.length_ms as f32 * 100.).clamp(0., 100.)
            } else {
                0.
            };
            if (self.seek.read(cx).value().start() - pct).abs() > 0.5 {
                self.seek
                    .update(cx, |slider, cx| slider.set_value(pct, window, cx));
            }
        }
        let body = match &self.route {
            Route::Pair => self.pair_page(cx),
            Route::Settings => self.settings_page(cx),
            Route::Device(_, settings) => self
                .selected()
                .map(|d| {
                    if *settings {
                        self.device_settings(d, cx)
                    } else {
                        self.control_page(d, cx)
                    }
                })
                .unwrap_or_else(|| self.pair_page(cx)),
            Route::Commands(_) => self
                .selected()
                .map(|d| self.commands_page(d, cx))
                .unwrap_or_else(|| self.pair_page(cx)),
        };
        let backdrop = self
            .selected()
            .filter(|device| device.reachable)
            .and_then(|device| device.now_playing.as_ref())
            .filter(|media| !media.title.is_empty())
            .and(self.artwork.as_ref());
        h_flex()
            .size_full()
            .text_color(cx.theme().foreground)
            .text_sm()
            .child(self.sidebar(cx))
            .child(
                v_flex()
                    .id("device-content")
                    .bg(cx.theme().background)
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .h_full()
                    .relative()
                    .overflow_hidden()
                    .when_some(backdrop, |pane, artwork| {
                        // The section hairline is a bare 1px line under an
                        // arbitrary cover colour, so the wash is faded into
                        // `background` before it: the cover keeps its colour in
                        // the header and never reaches the divider.
                        let scrim_top = cx.theme().background.opacity(0.55);
                        let scrim_solid = cx.theme().background;
                        pane.child(
                            img(artwork.backdrop.clone())
                                .absolute()
                                .top_0()
                                .left_0()
                                .w_full()
                                .h(px(480.))
                                .object_fit(ObjectFit::Fill)
                                .opacity(if cx.theme().is_dark() { 0.35 } else { 0.42 }),
                        )
                        .child(
                            div().absolute().top_0().left_0().w_full().h(px(480.)).bg(
                                linear_gradient(
                                    180.,
                                    linear_color_stop(scrim_top, 0.),
                                    linear_color_stop(scrim_solid, 0.32),
                                ),
                            ),
                        )
                    })
                    .child(
                        div()
                            .id("main-content")
                            .relative()
                            .size_full()
                            .min_w_0()
                            .min_h_0()
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .p(design::space::PAGE)
                                    .child(body),
                            )
                            .overflow_y_scrollbar(),
                    ),
            )
    }
}

fn media_subtitle(artist: &str, album: &str, player: &str) -> String {
    [artist, album, player]
        .into_iter()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn transfer_status_label(status: &str, direction: &str) -> String {
    match status {
        "Failed" => tr("transfer.failed"),
        "Completed" if direction == "Incoming" => tr("transfer.received"),
        "Completed" => tr("transfer.sent"),
        "InProgress" if direction == "Incoming" => tr("transfer.receiving"),
        "InProgress" => tr("transfer.sending"),
        _ => status.to_string(),
    }
}

fn device_status(reachable: bool, last_seen_secs: i64, now_secs: i64) -> String {
    if reachable {
        return tr("device.connected");
    }
    // Restored paired devices have no observation yet: zero is unknown, not 1970.
    if last_seen_secs <= 0 {
        return tr("device.offline");
    }
    let minutes = now_secs.saturating_sub(last_seen_secs).max(0) / 60;
    if minutes == 0 {
        tr("device.offlineJustNow")
    } else if minutes < 60 {
        tr_with("device.offlineMinutes", &[("count", &minutes.to_string())])
    } else {
        tr_with(
            "device.offlineHours",
            &[("count", &(minutes / 60).to_string())],
        )
    }
}

fn special_key(key: &str) -> i32 {
    match key {
        "backspace" => 1,
        "tab" => 2,
        "left" => 4,
        "up" => 5,
        "right" => 6,
        "down" => 7,
        "pageup" => 8,
        "pagedown" => 9,
        "home" => 10,
        "end" => 11,
        "enter" => 12,
        "delete" => 13,
        "escape" => 14,
        _ => key
            .strip_prefix('f')
            .and_then(|n| n.parse::<i32>().ok())
            .filter(|n| (1..=12).contains(n))
            .map(|n| n + 20)
            .unwrap_or(0),
    }
}

fn device_icon(kind: &str) -> AppIcon {
    match kind.to_ascii_lowercase().as_str() {
        "phone" | "smartphone" => AppIcon::Smartphone,
        "tablet" => AppIcon::Tablet,
        "laptop" => AppIcon::Laptop,
        _ => AppIcon::Monitor,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        reconcile_route, special_key, valid_url, visible_artwork_key, DeviceView, HashSet,
        PairState, Route,
    };
    use crate::kdeconnect::daemon::NowPlayingInfo;

    #[test]
    fn media_subtitle_skips_missing_and_blank_fields() {
        assert_eq!(
            super::media_subtitle("Artist", "", "Player"),
            "Artist · Player"
        );
        assert_eq!(super::media_subtitle("  ", " Album ", ""), "Album");
        assert_eq!(super::media_subtitle("", "", ""), "");
    }

    #[test]
    fn transfer_statuses_are_localized() {
        use super::{tr, transfer_status_label};
        assert_eq!(
            transfer_status_label("InProgress", "Outgoing"),
            tr("transfer.sending")
        );
        assert_eq!(
            transfer_status_label("InProgress", "Incoming"),
            tr("transfer.receiving")
        );
        assert_eq!(
            transfer_status_label("Completed", "Outgoing"),
            tr("transfer.sent")
        );
        assert_eq!(
            transfer_status_label("Completed", "Incoming"),
            tr("transfer.received")
        );
        assert_eq!(
            transfer_status_label("Failed", "Outgoing"),
            tr("transfer.failed")
        );
    }

    #[test]
    fn unknown_last_seen_shows_offline_without_epoch_age() {
        assert_eq!(
            super::device_status(false, 0, 498_963 * 3600),
            super::tr("device.offline")
        );
    }

    #[test]
    fn device_status_handles_connection_and_time_boundaries() {
        use super::{device_status, tr, tr_with};
        let now = 1_800_000_000;
        assert_eq!(device_status(true, 0, now), tr("device.connected"));
        assert_eq!(device_status(false, -1, now), tr("device.offline"));
        for last_seen in [now, now - 59, now + 60, i64::MAX] {
            assert_eq!(
                device_status(false, last_seen, now),
                tr("device.offlineJustNow")
            );
        }
        for minutes in [1, 59] {
            assert_eq!(
                device_status(false, now - minutes * 60, now),
                tr_with("device.offlineMinutes", &[("count", &minutes.to_string())])
            );
        }
        for hours in [1, 24] {
            assert_eq!(
                device_status(false, now - hours * 3600, now),
                tr_with("device.offlineHours", &[("count", &hours.to_string())])
            );
        }
    }

    fn now_playing(art_key: Option<&str>) -> NowPlayingInfo {
        NowPlayingInfo {
            player: "player".into(),
            title: "title".into(),
            artist: "artist".into(),
            album: "album".into(),
            is_playing: true,
            position_ms: 0,
            position_updated_at_ms: 0,
            length_ms: 0,
            can_play: true,
            can_pause: true,
            can_go_next: true,
            can_go_previous: true,
            can_seek: true,
            album_art_url: art_key.map(|_| "cover-url".to_string()),
            album_art_key: art_key.map(ToString::to_string),
        }
    }

    #[test]
    fn artwork_is_only_resolved_on_device_pages() {
        let mut playing = device("phone", true);
        playing.now_playing = Some(now_playing(Some("cover-key")));

        assert_eq!(
            visible_artwork_key(&Route::Device("phone".into(), false), Some(&playing)),
            Some("cover-key".to_string())
        );
        assert_eq!(
            visible_artwork_key(&Route::Commands("phone".into()), Some(&playing)),
            Some("cover-key".to_string())
        );
        for route in [Route::Pair, Route::Settings] {
            assert_eq!(visible_artwork_key(&route, Some(&playing)), None);
        }

        let mut unreachable = playing.clone();
        unreachable.reachable = false;
        assert_eq!(
            visible_artwork_key(&Route::Device("phone".into(), false), Some(&unreachable)),
            None
        );

        let mut without_art = device("phone", true);
        without_art.now_playing = None;
        assert_eq!(
            visible_artwork_key(&Route::Device("phone".into(), false), Some(&without_art)),
            None
        );

        let mut pending_art = device("phone", true);
        pending_art.now_playing = Some(now_playing(None));
        assert_eq!(
            visible_artwork_key(&Route::Device("phone".into(), false), Some(&pending_art)),
            None
        );
    }

    fn device(id: &str, paired: bool) -> DeviceView {
        DeviceView {
            device_id: id.into(),
            device_name: id.into(),
            device_type: "phone".into(),
            protocol_version: 8,
            address: "192.168.1.2".into(),
            tcp_port: 1716,
            reachable: true,
            pair_state: if paired {
                PairState::Paired
            } else {
                PairState::NotPaired
            },
            verification_key: None,
            cert_fingerprint: None,
            incoming_capabilities: vec![],
            outgoing_capabilities: vec![],
            last_seen_secs: 0,
            battery_charge: None,
            battery_charging: None,
            cellular_network_type: None,
            cellular_signal_strength: None,
            sim_signals: vec![],
            now_playing: None,
            sync_clipboard: true,
            allow_presenter: true,
            sync_notifications: true,
            auto_copy_otp: true,
            pause_media_on_calls: true,
            auto_reconnect: false,
            save_location: "/Downloads".into(),
            notifications: vec![],
            run_commands: vec![],
        }
    }

    #[test]
    fn completed_pairing_opens_the_newly_paired_device() {
        let old = HashSet::from(["old".into()]);
        let devices = [device("old", true), device("new", true)];
        assert_eq!(
            reconcile_route(&Route::Pair, &old, &devices),
            Route::Device("new".into(), false)
        );
        assert_eq!(
            reconcile_route(&Route::Settings, &old, &devices),
            Route::Settings
        );
    }

    #[test]
    fn unpairing_selected_device_falls_back_to_another_or_pairing() {
        let selected = Route::Device("removed".into(), true);
        assert_eq!(
            reconcile_route(&selected, &HashSet::new(), &[device("next", true)]),
            Route::Device("next".into(), false)
        );
        assert_eq!(
            reconcile_route(&selected, &HashSet::new(), &[device("nearby", false)]),
            Route::Pair
        );
        let commands = Route::Commands("next".into());
        assert_eq!(
            reconcile_route(&commands, &HashSet::new(), &[device("next", true)]),
            commands
        );
    }
    #[test]
    fn links_require_http_and_a_host() {
        for value in ["https://example.com/a?q=1", " http://192.168.1.2 "] {
            assert!(valid_url(value));
        }
        for value in ["javascript:alert(1)", "file:///tmp/foo", "example.com", ""] {
            assert!(!valid_url(value));
        }
    }
    #[test]
    fn keyboard_codes_match_kde_connect() {
        assert_eq!(special_key("enter"), 12);
        assert_eq!(special_key("f12"), 32);
        assert_eq!(special_key("f13"), 0);
        assert_eq!(special_key("a"), 0);
    }
}
