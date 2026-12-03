mod artwork;
mod files;
mod main_view;
mod notification_timeline;
mod update;
pub use files::FileBrowser;
pub use main_view::{MainView, Route};
pub use update::UpdateView;

pub fn tr(key: &str) -> String {
    crate::i18n::tr_current(key)
}
pub fn tr_with(key: &str, args: &[(&str, &str)]) -> String {
    crate::i18n::tr_current_with(key, args)
}

pub fn bytes(value: u64) -> String {
    if value >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", value as f64 / (1024. * 1024. * 1024.))
    } else if value >= 1024 * 1024 {
        format!("{:.1} MB", value as f64 / (1024. * 1024.))
    } else if value >= 1024 {
        format!("{:.1} KB", value as f64 / 1024.)
    } else {
        format!("{value} B")
    }
}

pub fn duration(ms: i64) -> String {
    let secs = ms.max(0) / 1000;
    format!("{}:{:02}", secs / 60, secs % 60)
}
pub(crate) mod assets;
pub(crate) mod design;
