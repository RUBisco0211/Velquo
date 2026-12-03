//! Native desktop services and release discovery for this fork.
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const RELEASES_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases");

const LAUNCH_AGENT_LABEL: &str = "Velquo";
const LAUNCH_AGENT_FILE: &str = "Velquo.plist";
const PREVIOUS_LAUNCH_AGENT_FILE: &str = "dev.vsnth.velquo.gpui.plist";

fn launch_agent_paths() -> Result<[PathBuf; 2]> {
    let directory = dirs::home_dir()
        .context("Home directory is unavailable")?
        .join("Library/LaunchAgents");
    Ok([
        directory.join(LAUNCH_AGENT_FILE),
        directory.join(PREVIOUS_LAUNCH_AGENT_FILE),
    ])
}

fn migrate_launch_agent(paths: &[PathBuf; 2]) {
    if paths[0].is_file() && paths[1].exists() {
        let _ = std::fs::remove_file(&paths[1]);
    }
}

pub fn migrate_autostart() {
    if let Ok(paths) = launch_agent_paths() {
        migrate_launch_agent(&paths);
    }
}

pub fn autostart_enabled() -> bool {
    let Ok(paths) = launch_agent_paths() else {
        return false;
    };
    migrate_launch_agent(&paths);
    paths.iter().any(|path| path.is_file())
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn launch_agent_plist(executable: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>{LAUNCH_AGENT_LABEL}</string>
<key>ProgramArguments</key><array><string>{executable}</string></array>
<key>RunAtLoad</key><true/>
</dict></plist>"#
    )
}

pub fn set_autostart(enabled: bool) -> Result<()> {
    let paths = launch_agent_paths()?;
    if enabled {
        let executable = std::env::current_exe()?.canonicalize()?;
        if !executable
            .to_string_lossy()
            .contains(".app/Contents/MacOS/")
        {
            bail!(crate::i18n::tr_current("settings.autostartRequiresBundle"));
        }
        let path = &paths[0];
        std::fs::create_dir_all(path.parent().unwrap())?;
        let executable = xml_escape(&executable.to_string_lossy());
        std::fs::write(path, launch_agent_plist(&executable))?;
        // Older native builds used a separate label; remove it so login cannot
        // launch two processes with the same KDE Connect identity.
        for previous in &paths[1..] {
            if previous.exists() {
                std::fs::remove_file(previous)?;
            }
        }
    } else {
        for path in paths {
            if path.exists() {
                std::fs::remove_file(path)?;
            }
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct UpdateInfo {
    pub version: String,
    pub notes: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

fn update_from_release(release: Release, current: &str) -> Result<Option<UpdateInfo>> {
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let remote = semver::Version::parse(release.tag_name.trim_start_matches('v'))?;
    let current = semver::Version::parse(current)?;
    Ok((remote > current).then(|| UpdateInfo {
        version: release.tag_name.trim_start_matches('v').to_string(),
        notes: release.body.unwrap_or_default(),
    }))
}

pub async fn check_update() -> Result<Option<UpdateInfo>> {
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(8))
        .timeout(std::time::Duration::from_secs(20))
        .user_agent(concat!("Velquo/", env!("CARGO_PKG_VERSION")))
        .build()?;
    let repository = env!("CARGO_PKG_REPOSITORY")
        .strip_prefix("https://github.com/")
        .context("Release discovery requires a GitHub repository")?;
    let response = client
        .get(format!(
            "https://api.github.com/repos/{repository}/releases/latest"
        ))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None); // A fork with no published releases is already up to date.
    }
    let release = response.error_for_status()?.json::<Release>().await?;
    update_from_release(release, env!("CARGO_PKG_VERSION"))
}

pub fn skip_update(config_dir: &std::path::Path, version: &str) -> Result<()> {
    std::fs::write(config_dir.join("gpui-skipped-update"), version)?;
    Ok(())
}

pub fn is_update_skipped(config_dir: &std::path::Path, version: &str) -> bool {
    std::fs::read_to_string(config_dir.join("gpui-skipped-update"))
        .is_ok_and(|saved| saved.trim() == version)
}

#[cfg(test)]
mod tests {
    #[test]
    fn release_discovery_uses_fork_metadata_and_only_new_stable_versions() {
        use super::{update_from_release, Release};
        assert_eq!(
            super::RELEASES_URL,
            "https://github.com/RUBisco0211/Velquo/releases"
        );
        for (version, draft, prerelease, expected) in [
            ("v1.5.0", false, false, true),
            ("v1.4.1", false, false, false),
            ("v1.3.0", false, false, false),
            ("v2.0.0", true, false, false),
            ("v2.0.0-beta.1", false, true, false),
        ] {
            let update = update_from_release(
                Release {
                    tag_name: version.into(),
                    body: Some("Notes".into()),
                    draft,
                    prerelease,
                },
                "1.4.1",
            )
            .unwrap();
            assert_eq!(update.is_some(), expected);
            if let Some(update) = update {
                assert_eq!(update.version, "1.5.0");
                assert_eq!(update.notes, "Notes");
            }
        }
    }
    #[test]
    fn launch_agent_xml_escapes_executable_paths() {
        assert_eq!(
            super::xml_escape("/Applications/A&B<\"x\">"),
            "/Applications/A&amp;B&lt;&quot;x&quot;&gt;"
        );
    }

    #[test]
    fn launch_agent_uses_the_existing_velquo_path() {
        let paths = super::launch_agent_paths().unwrap();
        assert_eq!(paths[0].file_name().unwrap(), "Velquo.plist");
        assert_eq!(paths[1].file_name().unwrap(), "dev.vsnth.velquo.gpui.plist");
    }

    #[test]
    fn launch_agent_plist_keeps_the_legacy_label() {
        let plist = super::launch_agent_plist("/Applications/Velquo.app/Contents/MacOS/Velquo");
        assert!(plist.contains("<key>Label</key><string>Velquo</string>"));
        assert!(plist.contains("<string>/Applications/Velquo.app/Contents/MacOS/Velquo</string>"));
    }

    #[test]
    fn launch_agent_migration_removes_the_previous_file() {
        let directory = std::env::temp_dir().join(format!(
            "velquo-launch-agent-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let paths = [
            directory.join("Velquo.plist"),
            directory.join("dev.vsnth.velquo.gpui.plist"),
        ];
        std::fs::write(&paths[0], "legacy").unwrap();
        std::fs::write(&paths[1], "previous").unwrap();
        super::migrate_launch_agent(&paths);
        assert!(paths[0].is_file());
        assert!(!paths[1].exists());
        std::fs::remove_dir_all(directory).unwrap();
    }
}
