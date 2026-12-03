fn main() {
    // Compile the native MediaRemote bridge for the same architecture as the app.
    let source = std::path::Path::new("src/kdeconnect/velquo_mr_bridge.m");
    println!("cargo:rerun-if-changed={}", source.display());
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap())
        .join("libvelquo_mr_bridge.dylib");
    let status = std::process::Command::new("/usr/bin/clang")
        .arg("-target")
        .arg(std::env::var("TARGET").unwrap())
        .args([
            "-dynamiclib",
            "-O2",
            "-fobjc-arc",
            "-mmacosx-version-min=12.0",
            "-framework",
            "Foundation",
        ])
        .arg(source)
        .arg("-o")
        .arg(out)
        .status()
        .expect("Failed to invoke clang for MediaRemote bridge");
    assert!(status.success(), "Failed to compile MediaRemote bridge");
}
