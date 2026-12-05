use crate::kdeconnect::daemon::KdeConnectDaemon;
use crate::runtime::AppHandle;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AllocAnyThread, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSImage};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSData, NSDictionary, NSError, NSObject, NSSet, NSString, NSURL,
};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationAction,
    UNNotificationActionOptions, UNNotificationAttachment, UNNotificationCategory,
    UNNotificationCategoryOptions, UNNotificationDefaultActionIdentifier,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNNotificationSound, UNTextInputNotificationAction, UNTextInputNotificationResponse,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use uuid::Uuid;

const NOTIFICATION_CATEGORY: &str = "velquo-phone-notification";
const DISMISS_ACTION: &str = "dismiss";

/// Category for the "a file was received" notification. It carries a single
/// `Open` action instead of `Dismiss`.
const FILE_RECEIVED_CATEGORY: &str = "velquo-file-received";
const OPEN_ACTION: &str = "open";
/// Marks a notification as a file-transfer notification in `userInfo`, so the
/// click handler can tell it apart from a mirrored phone notification.
const FILE_RECEIVED_KIND: &str = "file-received";

struct NotificationContext {
    app: AppHandle,
    daemon: Arc<KdeConnectDaemon>,
}

static NOTIFY_CTX: OnceLock<NotificationContext> = OnceLock::new();
static ACTIVE_DEVICE_ID: OnceLock<Mutex<Option<String>>> = OnceLock::new();
static NOTIFICATIONS_AVAILABLE: AtomicBool = AtomicBool::new(false);
static NOTIFICATIONS_AUTHORIZED: AtomicBool = AtomicBool::new(false);

fn is_running_from_app_bundle() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.canonicalize().ok())
        .map(|path| path.to_string_lossy().contains(".app/Contents/MacOS/"))
        .unwrap_or(false)
}

fn active_device_store() -> &'static Mutex<Option<String>> {
    ACTIVE_DEVICE_ID.get_or_init(|| Mutex::new(None))
}

/// Tracks the device control page currently visible in the app. macOS notifications
/// for that same device are suppressed while the app is foreground because the user
/// can already see them in the in-app notification list.
pub fn set_active_notification_device(device_id: Option<&str>) {
    if let Ok(mut guard) = active_device_store().lock() {
        *guard = device_id.map(str::to_string);
    }
}

fn user_info_string(
    content: &objc2_user_notifications::UNNotificationContent,
    key: &str,
) -> Option<String> {
    let info = content.userInfo();
    let key = NSString::from_str(key);
    info.objectForKey(&key)
        .and_then(|value| value.downcast::<NSString>().ok())
        .map(|value| value.to_string())
        .filter(|value| !value.is_empty())
}

fn main_window_is_focused() -> bool {
    NOTIFY_CTX
        .get()
        .map(|ctx| ctx.app.main_window_focused())
        .unwrap_or(false)
}

fn should_suppress_notification(content: &objc2_user_notifications::UNNotificationContent) -> bool {
    let Some(device_id) = user_info_string(content, "deviceId") else {
        return false;
    };

    // File-transfer notifications are suppressed whenever the user is already
    // looking at that device's page; mirrored phone notifications are only
    // suppressed when they came from a real notification id.
    let is_file_received = user_info_string(content, "kind").as_deref() == Some(FILE_RECEIVED_KIND);
    if !is_file_received && user_info_string(content, "notificationId").is_none() {
        return false;
    }
    if !main_window_is_focused() {
        return false;
    }

    active_device_store()
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
        .as_deref()
        == Some(device_id.as_str())
}

/// Builds the title and body for a received-file notification. A single file
/// is named in the body; several files share one generic body, because listing
/// them all would not fit in a banner.
fn file_received_content(device_name: &str, paths: &[String]) -> (String, String) {
    if paths.len() == 1 {
        let title = crate::i18n::tr_current_with(
            "native.notification.fileReceived.title",
            &[("device", device_name)],
        );
        let body = Path::new(&paths[0])
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| paths[0].clone());
        (title, body)
    } else {
        let count = paths.len().to_string();
        let title = crate::i18n::tr_current_plural_with(
            "native.notification.filesReceived.title",
            paths.len(),
            &[("device", device_name), ("count", &count)],
        );
        let body = crate::i18n::tr_current("native.notification.filesReceived.body");
        (title, body)
    }
}

/// Opens a single received file with its default app, or reveals the folder
/// that holds it when the file is gone. Several files open their shared folder
/// in Finder.
fn open_received_files(paths: &[String]) {
    let Some(first) = paths.first() else {
        return;
    };
    let target = Path::new(first);

    if paths.len() == 1 && target.exists() {
        if let Err(error) = open::that(target) {
            log::warn!(
                "[macos-notify] Failed to open received file '{}': {}",
                target.display(),
                error
            );
        }
        return;
    }

    // Files from one share usually land in the same folder, but a save-location
    // change or a mixed batch can split them; open each folder once.
    let mut folders: Vec<PathBuf> = Vec::new();
    for path in paths {
        let path = Path::new(path);
        let folder = path.parent().unwrap_or(path);
        if !folders.iter().any(|existing| existing == folder) {
            folders.push(folder.to_path_buf());
        }
    }
    if folders.is_empty() {
        let folder = target.parent().unwrap_or(target);
        folders.push(folder.to_path_buf());
    }

    for folder in folders {
        if let Err(error) = open::that(&folder) {
            log::warn!(
                "[macos-notify] Failed to reveal received files in '{}': {}",
                folder.display(),
                error
            );
        }
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "VelquoNotificationDelegate"]
    #[thread_kind = MainThreadOnly]
    struct VelquoNotificationDelegate;

    unsafe impl NSObjectProtocol for VelquoNotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for VelquoNotificationDelegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            notification: &UNNotification,
            completion_handler: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            let content = notification.request().content();
            let options = if should_suppress_notification(&content) {
                UNNotificationPresentationOptions::empty()
            } else {
                UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::Sound
                    | UNNotificationPresentationOptions::List
            };
            completion_handler.call((options,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion_handler: &block2::DynBlock<dyn Fn()>,
        ) {
            let request = response.notification().request();
            let content = request.content();
            let device_id = user_info_string(&content, "deviceId");
            let notification_id = user_info_string(&content, "notificationId");
            let action_id = response.actionIdentifier().to_string();
            let is_file_received =
                user_info_string(&content, "kind").as_deref() == Some(FILE_RECEIVED_KIND);

            if is_file_received {
                if action_id == OPEN_ACTION {
                    let paths = user_info_string(&content, "paths")
                        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
                        .unwrap_or_default();
                    open_received_files(&paths);
                } else if action_id == unsafe { UNNotificationDefaultActionIdentifier.to_string() }
                {
                    if let Some(ctx) = NOTIFY_CTX.get() {
                        ctx.app.open_main();
                        if let Some(device_id) = device_id {
                            let _ = ctx.app.emit(
                                "velquo://tray-navigate",
                                serde_json::json!({
                                    "view": "device",
                                    "deviceId": device_id,
                                }),
                            );
                        }
                    }
                }

                let identifier = request.identifier();
                let identifiers = NSArray::from_slice(&[&*identifier]);
                center.removeDeliveredNotificationsWithIdentifiers(&identifiers);
                completion_handler.call(());
                return;
            }

            if action_id == DISMISS_ACTION {
                if let (Some(device_id), Some(notification_id), Some(ctx)) =
                    (device_id, notification_id, NOTIFY_CTX.get())
                {
                    let _ = ctx
                        .daemon
                        .dismiss_device_notification(&device_id, &notification_id);
                }
            } else if let Some(action) = action_id.strip_prefix(ACTION_IDENTIFIER_PREFIX) {
                if let (Some(device_id), Some(notification_id), Some(ctx)) =
                    (device_id, notification_id, NOTIFY_CTX.get())
                {
                    let _ =
                        ctx.daemon
                            .send_notification_action(&device_id, &notification_id, action);
                }
            } else if action_id == REPLY_ACTION {
                if let (Some(device_id), Some(ctx)) = (device_id, NOTIFY_CTX.get()) {
                    let reply_id = user_info_string(&content, "replyId");
                    let text = text_input_reply(response);
                    if let (Some(reply_id), Some(text)) = (reply_id, text) {
                        let _ = ctx
                            .daemon
                            .send_notification_reply(&device_id, &reply_id, &text);
                    }
                }
            } else if action_id == MUTE_CALL_ACTION {
                if let (Some(device_id), Some(ctx)) = (device_id, NOTIFY_CTX.get()) {
                    let _ = ctx.daemon.send_telephony_mute(&device_id);
                }
            } else if action_id == unsafe { UNNotificationDefaultActionIdentifier.to_string() } {
                if let Some(ctx) = NOTIFY_CTX.get() {
                    ctx.app.open_main();
                    if let Some(device_id) = device_id {
                        let _ = ctx.app.emit(
                            "velquo://focus-notification",
                            serde_json::json!({
                                "deviceId": device_id,
                                "notificationId": notification_id,
                            }),
                        );
                    }
                }
            }

            // A silented ringtone leaves the call notification in place: the call
            // is still ringing on the phone, only without sound.
            if action_id != MUTE_CALL_ACTION {
                let identifier = request.identifier();
                let identifiers = NSArray::from_slice(&[&*identifier]);
                center.removeDeliveredNotificationsWithIdentifiers(&identifiers);
            }
            completion_handler.call(());
        }
    }
);

impl VelquoNotificationDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc().set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

fn load_velquo_app_nsimage() -> Option<Retained<NSImage>> {
    let icon_bytes = include_bytes!("../assets/icons/icon.icns");
    let ns_data = NSData::with_bytes(icon_bytes);
    NSImage::initWithData(NSImage::alloc(), &ns_data).or_else(|| {
        let fallback_bytes = include_bytes!("../assets/icons/128x128@2x.png");
        let fallback_data = NSData::with_bytes(fallback_bytes);
        NSImage::initWithData(NSImage::alloc(), &fallback_data)
    })
}

pub fn apply_macos_dock_icon_on_main_thread() {
    unsafe {
        let mtm = MainThreadMarker::new_unchecked();
        if let Some(app_img) = load_velquo_app_nsimage() {
            let ns_app = NSApplication::sharedApplication(mtm);
            ns_app.setApplicationIconImage(Some(&app_img));
        }
    }
}

pub fn refresh_macos_dock_icon(app: &AppHandle) {
    let _ = app.run_on_main_thread(|| {
        apply_macos_dock_icon_on_main_thread();
    });
    // Also re-apply shortly after in case macOS finishes its asynchronous
    // Accessory -> Regular Dock tile transform on the next runloop tick.
    let app_clone = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(80));
        let _ = app_clone.run_on_main_thread(|| {
            apply_macos_dock_icon_on_main_thread();
        });
    });
}

pub fn init_macos_notifications(app: AppHandle, daemon: Arc<KdeConnectDaemon>) {
    let _ = NOTIFY_CTX.set(NotificationContext {
        app: app.clone(),
        daemon,
    });

    if !is_running_from_app_bundle() {
        log::warn!(
            "[macos-notify] UserNotifications require a bundled .app. Notifications are disabled for this unbundled dev binary. Launch a bundled debug/release build to test notifications."
        );
        return;
    }
    NOTIFICATIONS_AVAILABLE.store(true, Ordering::Release);

    let _ = app.run_on_main_thread(move || unsafe {
        let mtm = MainThreadMarker::new_unchecked();
        let center = UNUserNotificationCenter::currentNotificationCenter();

        register_notification_categories(&center);

        let delegate = VelquoNotificationDelegate::new(mtm);
        let proto: Retained<ProtocolObject<dyn UNUserNotificationCenterDelegate>> =
            ProtocolObject::from_retained(delegate);
        center.setDelegate(Some(&proto));
        // The notification center keeps a weak delegate reference.
        std::mem::forget(proto);

        let authorization = RcBlock::new(|granted: Bool, error: *mut NSError| {
            NOTIFICATIONS_AUTHORIZED.store(granted.as_bool(), Ordering::Release);
            if granted.as_bool() {
                log::info!("[macos-notify] Notification authorization granted");
            } else if !error.is_null() {
                let error = &*error;
                log::warn!(
                    "[macos-notify] Notification authorization failed: {}",
                    error.localizedDescription()
                );
            } else {
                log::warn!("[macos-notify] Notification authorization denied");
            }
        });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
            &authorization,
        );
    });
}

/// Registers the notification categories that carry action buttons. Called once
/// at startup and again whenever the UI language changes, so the action titles
/// follow the app language rather than staying English.
unsafe fn register_notification_categories(center: &UNUserNotificationCenter) {
    // Dynamic phone-action categories are dropped so the next notification
    // rebuilds them with the new reply and dismiss titles.
    registered_phone_categories()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clear();

    let categories = base_notification_categories();
    let category_refs: Vec<&UNNotificationCategory> =
        categories.iter().map(|category| &**category).collect();
    center.setNotificationCategories(&NSSet::from_slice(&category_refs));
}

/// Re-registers the notification category after a language change. macOS applies
/// the new action titles to already-delivered notifications as well.
pub fn refresh_notification_action_titles(app: &AppHandle) {
    if !NOTIFICATIONS_AVAILABLE.load(Ordering::Acquire) {
        return;
    }
    let _ = app.run_on_main_thread(|| unsafe {
        let center = UNUserNotificationCenter::currentNotificationCenter();
        register_notification_categories(&center);
    });
}

pub fn show_macos_notification(
    title: &str,
    subtitle: Option<&str>,
    body: &str,
    device_id: Option<&str>,
    notification_id: Option<&str>,
    dismissable: bool,
) {
    if !NOTIFICATIONS_AVAILABLE.load(Ordering::Acquire)
        || !NOTIFICATIONS_AUTHORIZED.load(Ordering::Acquire)
    {
        return;
    }

    let center = UNUserNotificationCenter::currentNotificationCenter();
    let content = UNMutableNotificationContent::new();

    content.setTitle(&NSString::from_str(title));
    if let Some(subtitle) = subtitle.filter(|value| !value.is_empty()) {
        content.setSubtitle(&NSString::from_str(subtitle));
    }
    content.setBody(&NSString::from_str(body));

    let sound = UNNotificationSound::soundNamed(&NSString::from_str("Glass"));
    content.setSound(Some(&sound));

    let raw_id = notification_id.map(str::to_string);
    let normalized_id = notification_id.map(KdeConnectDaemon::normalize_notif_id);

    if device_id.is_some() || raw_id.is_some() {
        let device_key = NSString::from_str("deviceId");
        let notification_key = NSString::from_str("notificationId");
        let device_value = NSString::from_str(device_id.unwrap_or(""));
        let notification_value = NSString::from_str(raw_id.as_deref().unwrap_or(""));
        let device_object: &AnyObject = &device_value;
        let notification_object: &AnyObject = &notification_value;
        let user_info = NSDictionary::from_slices(
            &[&*device_key, &*notification_key],
            &[device_object, notification_object],
        );
        // `setUserInfo` takes the erased `NSDictionary` type, while `from_slices`
        // returns a concretely-typed dictionary. The runtime object is identical.
        let user_info_untyped = unsafe {
            &*(&*user_info as *const NSDictionary<NSString, AnyObject> as *const NSDictionary)
        };
        unsafe {
            content.setUserInfo(user_info_untyped);
        }
    }

    if dismissable && raw_id.is_some() {
        content.setCategoryIdentifier(&NSString::from_str(NOTIFICATION_CATEGORY));
    }

    let identifier = match (device_id, normalized_id.as_deref()) {
        (Some(device_id), Some(normalized_id)) if !normalized_id.is_empty() => {
            format!("{}:{}", device_id, normalized_id)
        }
        _ => format!("velquo-{}", Uuid::new_v4()),
    };
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(&identifier),
        &content,
        None,
    );

    let completion = RcBlock::new(|error: *mut NSError| {
        if !error.is_null() {
            let error = unsafe { &*error };
            log::warn!(
                "[macos-notify] Failed to deliver notification: {}",
                error.localizedDescription()
            );
        }
    });
    center.addNotificationRequest_withCompletionHandler(&request, Some(&completion));
}

/// Shows a "files received" notification with an `Open` action.
///
/// One file names the file in the body; several files share a generic body and
/// the action reveals their folder in Finder. Clicking the notification body
/// itself focuses Velquo on the sending device.
pub fn show_file_received_notification(device_id: &str, device_name: &str, paths: &[String]) {
    if paths.is_empty()
        || !NOTIFICATIONS_AVAILABLE.load(Ordering::Acquire)
        || !NOTIFICATIONS_AUTHORIZED.load(Ordering::Acquire)
    {
        return;
    }

    let (title, body) = file_received_content(device_name, paths);
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(&title));
    content.setBody(&NSString::from_str(&body));
    content.setCategoryIdentifier(&NSString::from_str(FILE_RECEIVED_CATEGORY));

    let sound = UNNotificationSound::soundNamed(&NSString::from_str("Glass"));
    content.setSound(Some(&sound));

    let kind_key = NSString::from_str("kind");
    let device_key = NSString::from_str("deviceId");
    let paths_key = NSString::from_str("paths");
    let kind_value = NSString::from_str(FILE_RECEIVED_KIND);
    let device_value = NSString::from_str(device_id);
    let paths_value =
        NSString::from_str(&serde_json::to_string(paths).unwrap_or_else(|_| "[]".to_string()));
    let user_info = NSDictionary::from_slices(
        &[&*kind_key, &*device_key, &*paths_key],
        &[
            &kind_value as &AnyObject,
            &device_value as &AnyObject,
            &paths_value as &AnyObject,
        ],
    );
    // `setUserInfo` takes the erased `NSDictionary` type, while `from_slices`
    // returns a concretely-typed dictionary. The runtime object is identical.
    let user_info_untyped = unsafe {
        &*(&*user_info as *const NSDictionary<NSString, AnyObject> as *const NSDictionary)
    };
    unsafe {
        content.setUserInfo(user_info_untyped);
    }

    let identifier = format!("velquo-file-{}", Uuid::new_v4());
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(&identifier),
        &content,
        None,
    );

    let completion = RcBlock::new(|error: *mut NSError| {
        if !error.is_null() {
            let error = unsafe { &*error };
            log::warn!(
                "[macos-notify] Failed to deliver file notification: {}",
                error.localizedDescription()
            );
        }
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .addNotificationRequest_withCompletionHandler(&request, Some(&completion));
}

pub fn remove_macos_notifications(device_id: &str, notification_ids: &[String]) {
    if !NOTIFICATIONS_AVAILABLE.load(Ordering::Acquire) {
        return;
    }

    let targets: Vec<String> = notification_ids
        .iter()
        .map(|notification_id| KdeConnectDaemon::normalize_notif_id(notification_id))
        .filter(|notification_id| !notification_id.is_empty())
        .collect();
    if targets.is_empty() {
        return;
    }

    let identifiers: Vec<Retained<NSString>> = targets
        .iter()
        .map(|target| NSString::from_str(&format!("{}:{}", device_id, target)))
        .collect();
    let identifier_refs: Vec<&NSString> =
        identifiers.iter().map(|identifier| &**identifier).collect();
    let identifier_array = NSArray::from_slice(&identifier_refs);
    let center = UNUserNotificationCenter::currentNotificationCenter();
    center.removeDeliveredNotificationsWithIdentifiers(&identifier_array);
    center.removePendingNotificationRequestsWithIdentifiers(&identifier_array);
}

// ---------------------------------------------------------------------------
// Phone action buttons, inline reply and call notifications
// ---------------------------------------------------------------------------

/// Identifier prefix for one phone-provided action. The action title travels in
/// the identifier itself, so a response can be routed even after a restart that
/// lost every in-memory mapping (delivered notifications survive restarts).
const ACTION_IDENTIFIER_PREFIX: &str = "velquo-action:";
const REPLY_ACTION: &str = "velquo-reply";
const MUTE_CALL_ACTION: &str = "velquo-mute-call";
const INCOMING_CALL_CATEGORY: &str = "velquo-incoming-call";
const MISSED_CALL_CATEGORY: &str = "velquo-missed-call";

fn call_notification_identifier(device_id: &str) -> String {
    format!("velquo-call-{device_id}")
}

fn missed_call_notification_identifier(device_id: &str) -> String {
    format!("velquo-missed-call-{device_id}")
}

/// The actions one phone notification needs. macOS requires categories to be
/// registered up front, so a category is derived from, and cached by, this set.
#[derive(Clone, PartialEq, Eq)]
struct PhoneCategorySpec {
    actions: Vec<String>,
    has_reply: bool,
    has_dismiss: bool,
}

fn fnv1a(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

impl PhoneCategorySpec {
    fn new(actions: &[String], has_reply: bool, has_dismiss: bool) -> Self {
        Self {
            actions: actions
                .iter()
                .take(MAX_PHONE_ACTION_BUTTONS)
                .map(|action| action.trim().to_string())
                .filter(|action| !action.is_empty())
                .collect(),
            has_reply,
            has_dismiss,
        }
    }

    fn identifier(&self) -> String {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for action in &self.actions {
            fnv1a(&mut hash, action.as_bytes());
            fnv1a(&mut hash, b"\0");
        }
        fnv1a(&mut hash, if self.has_reply { b"reply" } else { b"-" });
        fnv1a(&mut hash, if self.has_dismiss { b"dismiss" } else { b"-" });
        format!("velquo-phone-{hash:016x}")
    }
}

/// macOS caps how many buttons a banner shows; the daemon caps further so the
/// order the phone sent is preserved.
const MAX_PHONE_ACTION_BUTTONS: usize = 3;

/// Specs of the dynamic categories handed to the notification center. Only the
/// plain data is kept, because Objective-C category objects are not `Send`; a
/// later registration rebuilds the complete set from these specs.
static REGISTERED_PHONE_CATEGORIES: OnceLock<Mutex<Vec<PhoneCategorySpec>>> = OnceLock::new();

fn registered_phone_categories() -> &'static Mutex<Vec<PhoneCategorySpec>> {
    REGISTERED_PHONE_CATEGORIES.get_or_init(|| Mutex::new(Vec::new()))
}

/// Registers a category for this exact action combination and returns the
/// identifier to put on the notification. Falls back to the plain dismiss-only
/// category when the combination cannot be built.
fn ensure_phone_category(spec: PhoneCategorySpec) -> String {
    let identifier = spec.identifier();
    let mut registered = registered_phone_categories()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if registered
        .iter()
        .any(|existing| existing.identifier() == identifier)
    {
        return identifier;
    }
    if let Err(error) = register_phone_category(&spec, &registered) {
        log::warn!("[macos-notify] Could not register actions {identifier}: {error}");
        return NOTIFICATION_CATEGORY.to_string();
    }
    registered.push(spec);
    identifier
}

fn phone_action(identifier: String, title: &str) -> Retained<UNNotificationAction> {
    UNNotificationAction::actionWithIdentifier_title_options(
        &NSString::from_str(&identifier),
        &NSString::from_str(title),
        UNNotificationActionOptions::empty(),
    )
}

fn reply_action() -> Retained<UNNotificationAction> {
    let reply = UNTextInputNotificationAction::actionWithIdentifier_title_options_textInputButtonTitle_textInputPlaceholder(
        &NSString::from_str(REPLY_ACTION),
        &NSString::from_str(&crate::i18n::tr_current("native.notification.reply")),
        UNNotificationActionOptions::empty(),
        &NSString::from_str(&crate::i18n::tr_current("native.notification.replySend")),
        &NSString::from_str(&crate::i18n::tr_current("native.notification.replyPlaceholder")),
    );
    reply.into_super()
}

fn register_phone_category(
    spec: &PhoneCategorySpec,
    already_registered: &[PhoneCategorySpec],
) -> Result<(), String> {
    // `setNotificationCategories` replaces this process's whole set, so every
    // category registered earlier has to be sent again alongside the new one.
    let mut categories = base_notification_categories();
    categories.push(build_phone_category(spec));
    for existing in already_registered {
        categories.push(build_phone_category(existing));
    }
    let category_refs: Vec<&UNNotificationCategory> =
        categories.iter().map(|category| &**category).collect();
    UNUserNotificationCenter::currentNotificationCenter()
        .setNotificationCategories(&NSSet::from_slice(&category_refs));
    Ok(())
}

fn build_phone_category(spec: &PhoneCategorySpec) -> Retained<UNNotificationCategory> {
    let mut actions: Vec<Retained<UNNotificationAction>> = Vec::new();
    for title in &spec.actions {
        actions.push(phone_action(
            format!("{ACTION_IDENTIFIER_PREFIX}{title}"),
            title,
        ));
    }
    if spec.has_reply {
        actions.push(reply_action());
    }
    if spec.has_dismiss {
        actions.push(phone_action(
            DISMISS_ACTION.to_string(),
            &crate::i18n::tr_current("native.notification.dismiss"),
        ));
    }
    let action_refs: Vec<&UNNotificationAction> = actions.iter().map(|action| &**action).collect();
    let action_array = NSArray::from_slice(&action_refs);
    let intent_identifiers = NSArray::<NSString>::from_slice(&[]);
    UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
        &NSString::from_str(&spec.identifier()),
        &action_array,
        &intent_identifiers,
        UNNotificationCategoryOptions::empty(),
    )
}

/// Every dynamic category handed to the notification center, rebuilt from specs
/// on each registration.
fn base_notification_categories() -> Vec<Retained<UNNotificationCategory>> {
    let dismiss_action = phone_action(
        DISMISS_ACTION.to_string(),
        &crate::i18n::tr_current("native.notification.dismiss"),
    );
    let open_action = phone_action(
        OPEN_ACTION.to_string(),
        &crate::i18n::tr_current("native.notification.open"),
    );
    let mute_action = phone_action(
        MUTE_CALL_ACTION.to_string(),
        &crate::i18n::tr_current("native.call.mute"),
    );
    let intent_identifiers = NSArray::<NSString>::from_slice(&[]);

    let mut categories = Vec::new();
    for (identifier, action) in [
        (NOTIFICATION_CATEGORY, &dismiss_action),
        (FILE_RECEIVED_CATEGORY, &open_action),
        (INCOMING_CALL_CATEGORY, &mute_action),
        (MISSED_CALL_CATEGORY, &dismiss_action),
    ] {
        let actions = NSArray::from_slice(&[&**action]);
        categories.push(
            UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
                &NSString::from_str(identifier),
                &actions,
                &intent_identifiers,
                UNNotificationCategoryOptions::empty(),
            ),
        );
    }
    categories
}

/// Writes a caller photo to a temp file because `UNNotificationAttachment` only
/// accepts a file URL, and returns the URL to attach.
fn caller_photo_attachment(data_url: &str) -> Option<Retained<UNNotificationAttachment>> {
    use base64::Engine as _;
    let (meta, payload) = data_url.split_once(',')?;
    let is_png = meta.contains("png");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload)
        .ok()?;
    if bytes.is_empty() {
        return None;
    }

    let dir = std::env::temp_dir().join("velquo-call-photos");
    std::fs::create_dir_all(&dir).ok()?;
    prune_call_photos(&dir);

    let key = {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(&bytes);
        digest
            .iter()
            .take(8)
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let path = dir.join(format!("{key}.{}", if is_png { "png" } else { "jpg" }));
    if !path.exists() {
        std::fs::write(&path, &bytes).ok()?;
    }

    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    unsafe {
        UNNotificationAttachment::attachmentWithIdentifier_URL_options_error(
            &NSString::from_str("caller-photo"),
            &url,
            None,
        )
        .ok()
    }
}

/// Drops caller photos older than a week; they are a few kilobytes each and are
/// re-downloaded from the phone on the next call.
fn prune_call_photos(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let cutoff =
        std::time::SystemTime::now().checked_sub(std::time::Duration::from_secs(7 * 24 * 60 * 60));
    for entry in entries.flatten() {
        let is_stale = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .is_some_and(|modified| cutoff.is_some_and(|cutoff| modified < cutoff));
        if is_stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn call_title(contact: Option<&str>, number: Option<&str>, fallback_key: &str) -> String {
    contact
        .map(str::to_string)
        .or_else(|| number.map(str::to_string))
        .unwrap_or_else(|| crate::i18n::tr_current(fallback_key))
}

fn deliver_call_notification(
    identifier: String,
    category: &str,
    title: &str,
    subtitle: &str,
    body: &str,
    device_id: &str,
    thumbnail: Option<&str>,
) {
    if !NOTIFICATIONS_AVAILABLE.load(Ordering::Acquire)
        || !NOTIFICATIONS_AUTHORIZED.load(Ordering::Acquire)
    {
        return;
    }

    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    if !subtitle.is_empty() {
        content.setSubtitle(&NSString::from_str(subtitle));
    }
    if !body.is_empty() {
        content.setBody(&NSString::from_str(body));
    }
    content.setCategoryIdentifier(&NSString::from_str(category));
    let sound = UNNotificationSound::soundNamed(&NSString::from_str("Glass"));
    content.setSound(Some(&sound));

    let device_key = NSString::from_str("deviceId");
    let device_value = NSString::from_str(device_id);
    let user_info = NSDictionary::from_slices(&[&*device_key], &[&device_value as &AnyObject]);
    // `setUserInfo` takes the erased `NSDictionary` type, while `from_slices`
    // returns a concretely-typed dictionary. The runtime object is identical.
    let user_info_untyped = unsafe {
        &*(&*user_info as *const NSDictionary<NSString, AnyObject> as *const NSDictionary)
    };
    unsafe {
        content.setUserInfo(user_info_untyped);
    }

    if let Some(attachment) = thumbnail.and_then(caller_photo_attachment) {
        let attachments = NSArray::from_slice(&[&*attachment]);
        content.setAttachments(&attachments);
    }

    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(&identifier),
        &content,
        None,
    );
    let completion = RcBlock::new(|error: *mut NSError| {
        if !error.is_null() {
            let error = unsafe { &*error };
            log::warn!(
                "[macos-notify] Failed to deliver call notification: {}",
                error.localizedDescription()
            );
        }
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .addNotificationRequest_withCompletionHandler(&request, Some(&completion));
}

pub fn show_incoming_call(
    device_id: &str,
    device_name: &str,
    contact: Option<&str>,
    number: Option<&str>,
    thumbnail: Option<&str>,
) {
    let title = call_title(contact, number, "native.call.incoming");
    // The number is redundant as a title when it already is the title.
    let body = if contact.is_some() {
        number.unwrap_or("")
    } else {
        ""
    };
    deliver_call_notification(
        call_notification_identifier(device_id),
        INCOMING_CALL_CATEGORY,
        &title,
        device_name,
        body,
        device_id,
        thumbnail,
    );
}

pub fn show_missed_call(
    device_id: &str,
    device_name: &str,
    contact: Option<&str>,
    number: Option<&str>,
    thumbnail: Option<&str>,
) {
    let title = call_title(contact, number, "native.call.missed");
    let body = if contact.is_some() {
        format!(
            "{} · {}",
            crate::i18n::tr_current("native.call.missed"),
            number.unwrap_or("")
        )
    } else {
        crate::i18n::tr_current("native.call.missed")
    };
    deliver_call_notification(
        missed_call_notification_identifier(device_id),
        MISSED_CALL_CATEGORY,
        &title,
        device_name,
        body.trim_end_matches(" · "),
        device_id,
        thumbnail,
    );
}

pub fn remove_incoming_call(device_id: &str) {
    if !NOTIFICATIONS_AVAILABLE.load(Ordering::Acquire) {
        return;
    }
    let identifier = NSString::from_str(&call_notification_identifier(device_id));
    let identifiers = NSArray::from_slice(&[&*identifier]);
    let center = UNUserNotificationCenter::currentNotificationCenter();
    center.removeDeliveredNotificationsWithIdentifiers(&identifiers);
    center.removePendingNotificationRequestsWithIdentifiers(&identifiers);
}

/// Mirrors a phone notification with the actions it offered and, for repliable
/// chat notifications, a text input field.
pub fn show_phone_notification(
    title: &str,
    body: &str,
    device_id: &str,
    notification_id: &str,
    actions: &[String],
    request_reply_id: Option<&str>,
) {
    if !NOTIFICATIONS_AVAILABLE.load(Ordering::Acquire)
        || !NOTIFICATIONS_AUTHORIZED.load(Ordering::Acquire)
    {
        return;
    }

    let normalized_id = KdeConnectDaemon::normalize_notif_id(notification_id);
    // Plain notifications keep the static dismiss-only category; a dynamic
    // category is only needed when the phone offers actions or a reply.
    let category = if actions.is_empty() && request_reply_id.is_none() {
        NOTIFICATION_CATEGORY.to_string()
    } else {
        ensure_phone_category(PhoneCategorySpec::new(
            actions,
            request_reply_id.is_some(),
            true,
        ))
    };

    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    content.setCategoryIdentifier(&NSString::from_str(&category));
    let sound = UNNotificationSound::soundNamed(&NSString::from_str("Glass"));
    content.setSound(Some(&sound));

    let device_key = NSString::from_str("deviceId");
    let notification_key = NSString::from_str("notificationId");
    let reply_key = NSString::from_str("replyId");
    let device_value = NSString::from_str(device_id);
    let notification_value = NSString::from_str(notification_id);
    let reply_value = NSString::from_str(request_reply_id.unwrap_or(""));
    let user_info = NSDictionary::from_slices(
        &[&*device_key, &*notification_key, &*reply_key],
        &[
            &device_value as &AnyObject,
            &notification_value as &AnyObject,
            &reply_value as &AnyObject,
        ],
    );
    // `setUserInfo` takes the erased `NSDictionary` type, while `from_slices`
    // returns a concretely-typed dictionary. The runtime object is identical.
    let user_info_untyped = unsafe {
        &*(&*user_info as *const NSDictionary<NSString, AnyObject> as *const NSDictionary)
    };
    unsafe {
        content.setUserInfo(user_info_untyped);
    }

    let identifier = format!("{device_id}:{normalized_id}");
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(&identifier),
        &content,
        None,
    );
    let completion = RcBlock::new(|error: *mut NSError| {
        if !error.is_null() {
            let error = unsafe { &*error };
            log::warn!(
                "[macos-notify] Failed to deliver notification: {}",
                error.localizedDescription()
            );
        }
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .addNotificationRequest_withCompletionHandler(&request, Some(&completion));
}

/// Reply text from a text-input action response, or `None` for any other kind.
fn text_input_reply(response: &UNNotificationResponse) -> Option<String> {
    let object: &AnyObject =
        unsafe { &*(response as *const UNNotificationResponse as *const AnyObject) };
    let retained = unsafe { Retained::retain(object as *const AnyObject as *mut AnyObject) }?;
    retained
        .downcast::<UNTextInputNotificationResponse>()
        .ok()
        .map(|response| response.userText().to_string())
}

#[cfg(test)]
mod tests {
    use super::file_received_content;

    #[test]
    fn single_file_names_the_file_in_the_body() {
        let paths = vec!["/Users/me/Downloads/photo.jpg".to_string()];
        let (title, body) = file_received_content("Pixel 8", &paths);

        assert_eq!(title, "File received from Pixel 8");
        assert_eq!(body, "photo.jpg", "only the name, never the full path");
    }

    #[test]
    fn multiple_files_use_a_count_and_generic_body() {
        let paths = vec![
            "/Users/me/Downloads/a.jpg".to_string(),
            "/Users/me/Downloads/b.jpg".to_string(),
            "/Users/me/Downloads/c.jpg".to_string(),
        ];
        let (title, body) = file_received_content("Pixel 8", &paths);

        assert_eq!(title, "Received 3 files from Pixel 8");
        assert_eq!(body, "Click open to locate them.");
    }
}

#[cfg(test)]
mod action_tests {
    use super::{call_title, PhoneCategorySpec, ACTION_IDENTIFIER_PREFIX};

    fn spec(actions: &[&str], has_reply: bool) -> PhoneCategorySpec {
        let actions: Vec<String> = actions.iter().map(|action| action.to_string()).collect();
        PhoneCategorySpec::new(&actions, has_reply, true)
    }

    #[test]
    fn identical_action_sets_share_one_category() {
        assert_eq!(
            spec(&["Mute", "Mark as read"], false).identifier(),
            spec(&["Mute", "Mark as read"], false).identifier()
        );
    }

    #[test]
    fn different_action_sets_get_different_categories() {
        let base = spec(&["Mute"], false).identifier();
        assert_ne!(base, spec(&["Mute", "Mark as read"], false).identifier());
        assert_ne!(base, spec(&["Mute"], true).identifier());
        assert_ne!(base, spec(&["Silence"], false).identifier());
    }

    #[test]
    fn category_spec_caps_buttons_and_drops_empty_titles() {
        let capped = spec(&["One", "Two", "Three", "Four", "Five"], false);
        assert_eq!(capped.actions.len(), 3);
        assert_eq!(
            spec(&["  ", "Keep"], false).actions,
            vec!["Keep".to_string()]
        );
    }

    #[test]
    fn action_titles_survive_a_round_trip_through_the_identifier() {
        // Delivered notifications outlive a restart, so the title has to travel in
        // the identifier rather than in an in-memory map.
        let identifier = format!("{ACTION_IDENTIFIER_PREFIX}Mark as read");
        assert_eq!(
            identifier.strip_prefix(ACTION_IDENTIFIER_PREFIX),
            Some("Mark as read")
        );
    }

    #[test]
    fn call_title_prefers_contact_then_number_then_fallback() {
        assert_eq!(
            call_title(Some("Ana"), Some("+1 555"), "native.call.incoming"),
            "Ana"
        );
        assert_eq!(
            call_title(None, Some("+1 555"), "native.call.incoming"),
            "+1 555"
        );
        assert_eq!(
            call_title(None, None, "native.call.incoming"),
            crate::i18n::tr_current("native.call.incoming")
        );
    }
}
