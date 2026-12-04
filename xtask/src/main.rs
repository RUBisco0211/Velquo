//! Repository tasks, run through cargo:
//!
//! ```sh
//! cargo xtask package              # build, bundle, sign, zip, dmg, sha256
//! cargo xtask package --skip-build # package the existing release binary
//! cargo xtask package --build-number 42 --target aarch64-apple-darwin
//! ```
//!
//! The steps mirror what `.github/workflows/package.yml` publishes, so a local
//! run and a CI run produce the same layout under `target/<triple>/release/bundle`.

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const BUNDLE: &str = "Velquo";
const MINIMUM_MACOS: &str = "12.0";

fn main() -> ExitCode {
    let mut args = env::args().skip(1).collect::<Vec<_>>();
    let task = if args.first().is_some_and(|a| !a.starts_with('-')) {
        args.remove(0)
    } else {
        "package".to_string()
    };
    match task.as_str() {
        "package" => match Options::parse(&args) {
            Ok(options) => package(&options),
            Err(message) => usage_error(&message),
        },
        "help" | "--help" | "-h" => {
            println!("{HELP}");
            ExitCode::SUCCESS
        }
        other => usage_error(&format!("unknown task '{other}'")),
    }
}

const HELP: &str = "\
usage: cargo xtask package [options]

options:
    --skip-build              package the existing release binary
    --build-number <n>        CFBundleVersion (default: git commit count)
    --target <triple>         build and package for one target (default: host,
                              or CARGO_BUILD_TARGET when set)
    --keep-staging            leave the DMG staging directory on disk
";

fn usage_error(message: &str) -> ExitCode {
    eprintln!("xtask: {message}\n\n{HELP}");
    ExitCode::from(2)
}

struct Options {
    build: bool,
    build_number: Option<String>,
    target: Option<String>,
    keep_staging: bool,
}

impl Options {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut options = Options {
            build: true,
            build_number: None,
            target: env::var("CARGO_BUILD_TARGET")
                .ok()
                .filter(|t| !t.is_empty()),
            keep_staging: false,
        };
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--skip-build" => options.build = false,
                "--keep-staging" => options.keep_staging = true,
                "--build-number" => {
                    options.build_number =
                        Some(iter.next().ok_or("--build-number needs a value")?.clone());
                }
                "--target" => {
                    options.target = Some(iter.next().ok_or("--target needs a value")?.clone());
                }
                other => return Err(format!("unknown option '{other}'")),
            }
        }
        Ok(options)
    }
}

fn package(options: &Options) -> ExitCode {
    match package_inner(options) {
        Ok(summary) => {
            println!("\n== packaged ==");
            for line in summary {
                println!("{line}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("xtask: {error}");
            ExitCode::FAILURE
        }
    }
}

fn package_inner(options: &Options) -> Result<Vec<String>, String> {
    let root = workspace_root();
    let version = package_version(&root)?;
    if !is_release_version(&version) {
        return Err(format!(
            "package version '{version}' does not map to a numeric bundle version"
        ));
    }
    let build_number = match &options.build_number {
        Some(value) => value.clone(),
        None => command_output(&root, "git", &["rev-list", "--count", "HEAD"])?,
    };
    let artifact = artifact_dir(&root, options.target.as_deref());
    let arch = target_arch(options.target.as_deref());
    let bundle = artifact.join("bundle/macos").join(format!("{BUNDLE}.app"));

    if options.build {
        println!("== building {version} ==");
        let mut args = vec!["build", "--locked", "--release"];
        if let Some(target) = &options.target {
            args.extend(["--target", target.as_str()]);
        }
        run_streamed(&root, "cargo", &args)?;
    }

    println!("== assembling {BUNDLE}.app ==");
    if bundle.exists() {
        fs::remove_dir_all(&bundle).map_err(|e| format!("{}: {e}", bundle.display()))?;
    }
    let macos = bundle.join("Contents/MacOS");
    let resources = bundle.join("Contents/Resources");
    fs::create_dir_all(&macos).map_err(|e| format!("{}: {e}", macos.display()))?;
    fs::create_dir_all(&resources).map_err(|e| format!("{}: {e}", resources.display()))?;
    copy(&artifact.join(BUNDLE), &macos.join(BUNDLE))?;
    copy(
        &root.join("assets/icons/icon.icns"),
        &resources.join("icon.icns"),
    )?;
    copy(&root.join("LICENSE.md"), &resources.join("LICENSE.md"))?;
    let plist = bundle.join("Contents/Info.plist");
    copy(&root.join("packaging/macos/Info.plist"), &plist)?;

    for (key, value) in [
        ("CFBundleExecutable", BUNDLE.to_string()),
        ("CFBundleIconFile", "icon.icns".to_string()),
        ("CFBundleShortVersionString", version.clone()),
        ("CFBundleVersion", build_number.clone()),
        ("LSMinimumSystemVersion", MINIMUM_MACOS.to_string()),
    ] {
        run(
            &root,
            "/usr/libexec/PlistBuddy",
            &[
                "-c",
                &format!("Add :{key} string {value}"),
                path_str(&plist)?,
            ],
        )?;
    }

    println!("== signing (ad hoc) ==");
    run(
        &root,
        "codesign",
        &["--force", "--deep", "--sign", "-", path_str(&bundle)?],
    )?;
    run(
        &root,
        "codesign",
        &[
            "--verify",
            "--deep",
            "--strict",
            "--verbose=2",
            path_str(&bundle)?,
        ],
    )?;

    println!("== zip + dmg ==");
    let bundle_dir = artifact.join("bundle");
    let zip = bundle_dir.join(format!("{BUNDLE}.app.zip"));
    let dmg_dir = bundle_dir.join("dmg");
    fs::create_dir_all(&dmg_dir).map_err(|e| format!("{}: {e}", dmg_dir.display()))?;
    run(
        &root,
        "ditto",
        &[
            "-c",
            "-k",
            "--sequesterRsrc",
            "--keepParent",
            path_str(&bundle)?,
            path_str(&zip)?,
        ],
    )?;

    let staging = staging_dir();
    if staging.exists() {
        fs::remove_dir_all(&staging).map_err(|e| format!("{}: {e}", staging.display()))?;
    }
    fs::create_dir_all(&staging).map_err(|e| format!("{}: {e}", staging.display()))?;
    run(
        &root,
        "ditto",
        &[
            path_str(&bundle)?,
            path_str(&staging.join(format!("{BUNDLE}.app")))?,
        ],
    )?;
    let applications = staging.join("Applications");
    std::os::unix::fs::symlink("/Applications", &applications)
        .map_err(|e| format!("{}: {e}", applications.display()))?;

    let dmg = dmg_dir.join(format!("{BUNDLE}_{version}_{arch}.dmg"));
    run(
        &root,
        "hdiutil",
        &[
            "create",
            "-volname",
            BUNDLE,
            "-srcfolder",
            path_str(&staging)?,
            "-ov",
            "-format",
            "UDZO",
            path_str(&dmg)?,
        ],
    )?;
    if !options.keep_staging {
        let _ = fs::remove_dir_all(&staging);
    }

    let checksum_stdout = run(&root, "shasum", &["-a", "256", path_str(&dmg)?])?;
    let checksum = checksum_stdout
        .split_whitespace()
        .next()
        .ok_or("shasum produced no digest")?
        .to_string();
    let checksum_file = dmg.with_extension("dmg.sha256");
    fs::write(&checksum_file, format!("{checksum}  {}\n", file_name(&dmg)))
        .map_err(|e| format!("{}: {e}", checksum_file.display()))?;

    Ok(vec![
        format!("version {version} (build {build_number})"),
        path_str(&bundle)?.to_string(),
        path_str(&zip)?.to_string(),
        path_str(&dmg)?.to_string(),
        path_str(&checksum_file)?.to_string(),
    ])
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives one level below the repository root")
        .to_path_buf()
}

fn artifact_dir(root: &Path, target: Option<&str>) -> PathBuf {
    match target {
        Some(triple) => root.join("target").join(triple).join("release"),
        None => root.join("target/release"),
    }
}

/// The architecture segment of the artifact name: the target triple's prefix,
/// or the host architecture when no target is selected.
fn target_arch(target: Option<&str>) -> String {
    match target {
        Some(triple) => triple
            .split('-')
            .next()
            .filter(|arch| !arch.is_empty())
            .unwrap_or(env::consts::ARCH)
            .to_string(),
        None => env::consts::ARCH.to_string(),
    }
}

fn package_version(root: &Path) -> Result<String, String> {
    let manifest = fs::read_to_string(root.join("Cargo.toml"))
        .map_err(|e| format!("reading the package manifest: {e}"))?;
    let mut package = false;
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            package = trimmed == "[package]";
            continue;
        }
        if let Some(value) = package
            .then(|| trimmed.strip_prefix("version = \""))
            .flatten()
            .and_then(|rest| rest.strip_suffix('"'))
        {
            return Ok(value.to_string());
        }
    }
    Err("no [package] version in the root Cargo.toml".to_string())
}

fn is_release_version(version: &str) -> bool {
    let numeric = version.split(['-', '+']).next().unwrap_or_default();
    let parts = numeric.split('.').collect::<Vec<_>>();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
}

fn staging_dir() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    env::temp_dir().join(format!("velquo-dmg-{}-{stamp}", std::process::id()))
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    fs::copy(from, to)
        .map(|_| ())
        .map_err(|e| format!("{} -> {}: {e}", from.display(), to.display()))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .to_string()
}

fn path_str(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| format!("{} is not valid UTF-8", path.display()))
}

fn command_output(root: &Path, program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|e| format!("running {program}: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "{program} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn run(root: &Path, program: &str, args: &[&str]) -> Result<String, String> {
    command_output(root, program, args)
}

fn run_streamed(root: &Path, program: &str, args: &[&str]) -> Result<(), String> {
    let status = Command::new(program)
        .args(args)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|e| format!("running {program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} exited with {status}"))
    }
}
