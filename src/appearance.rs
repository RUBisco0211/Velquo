//! Native-only appearance preference, including AppKit window chrome/materials.
use anyhow::{Context as _, Result};
use gpui_kit::{
    component::{Theme, ThemeMode},
    App, Global, Window, WindowAppearance,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    Dark,
    Light,
    #[default]
    Auto,
}

impl ThemePreference {
    fn native_override(self) -> Option<WindowAppearance> {
        match self {
            Self::Dark => Some(WindowAppearance::Dark),
            Self::Light => Some(WindowAppearance::Light),
            Self::Auto => None,
        }
    }

    fn resolved(self, system: WindowAppearance) -> ThemeMode {
        self.native_override().unwrap_or(system).into()
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Settings {
    #[serde(default)]
    theme: ThemePreference,
}

struct Appearance {
    preference: ThemePreference,
    file: PathBuf,
}
impl Global for Appearance {}

fn read(file: &Path) -> Result<ThemePreference> {
    if !file.exists() {
        return Ok(ThemePreference::Auto);
    }
    let settings: Settings = serde_json::from_slice(&std::fs::read(file)?)?;
    Ok(settings.theme)
}

fn write(file: &Path, preference: ThemePreference) -> Result<()> {
    let temporary = file.with_extension("json.tmp");
    let result = (|| {
        std::fs::write(
            &temporary,
            serde_json::to_vec_pretty(&Settings { theme: preference })?,
        )?;
        std::fs::rename(&temporary, file)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

pub fn initialize(config_dir: &Path, cx: &mut App) {
    let file = config_dir.join("gpui-appearance.json");
    let preference = read(&file).unwrap_or_else(|error| {
        log::warn!("[appearance] Could not read theme preference: {error:#}");
        ThemePreference::Auto
    });
    cx.set_global(Appearance { preference, file });
    cx.set_window_appearance(preference.native_override());
    sync(cx);
}

pub fn preference(cx: &App) -> ThemePreference {
    cx.try_global::<Appearance>()
        .map(|state| state.preference)
        .unwrap_or_default()
}

pub fn set(preference: ThemePreference, cx: &mut App) -> Result<()> {
    let state = cx
        .try_global::<Appearance>()
        .context("Appearance is not initialized")?;
    // Persist first; a failed write must not silently change the active preference.
    write(&state.file, preference)?;
    cx.global_mut::<Appearance>().preference = preference;
    // GPUI applies this to NSApplication, so native titlebars and vibrancy change too.
    cx.set_window_appearance(preference.native_override());
    sync(cx);
    Ok(())
}

pub(crate) fn sync(cx: &mut App) {
    let mode = preference(cx).resolved(cx.window_appearance());
    Theme::change(mode, None, cx);
    crate::ui::design::apply_accent(cx);
    crate::ui::design::apply_shape(cx);
}

pub fn observe_window(window: &mut Window, cx: &mut App) {
    sync(cx);
    window.observe_window_appearance(|_, cx| sync(cx)).detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_themes_ignore_system_and_auto_resumes_following_it() {
        for system in [WindowAppearance::Light, WindowAppearance::Dark] {
            assert_eq!(ThemePreference::Dark.resolved(system), ThemeMode::Dark);
            assert_eq!(ThemePreference::Light.resolved(system), ThemeMode::Light);
            assert_eq!(
                ThemePreference::Auto.resolved(system),
                ThemeMode::from(system)
            );
        }
        assert!(ThemePreference::Auto.native_override().is_none());
    }

    #[test]
    fn preference_persists_without_touching_shared_app_settings() {
        let directory =
            std::env::temp_dir().join(format!("velquo-appearance-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let file = directory.join("gpui-appearance.json");
        assert_eq!(read(&file).unwrap(), ThemePreference::Auto);
        for preference in [
            ThemePreference::Dark,
            ThemePreference::Light,
            ThemePreference::Auto,
        ] {
            write(&file, preference).unwrap();
            assert_eq!(read(&file).unwrap(), preference);
        }
        assert!(!directory.join("app_settings.json").exists());
        assert!(!file.with_extension("json.tmp").exists());
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }
}
