fn main() {
    // Windows: the application manifest (Common Controls 6, same content as
    // Tauri's default) is embedded by the linker into every executable,
    // test programs included. Tauri's own copy goes into the app's resource
    // file, which Cargo links only into binaries: the unit-test program
    // then loads Common Controls 5 and stops at launch on
    // STATUS_ENTRYPOINT_NOT_FOUND (Engine workflow's test slice).
    // windows-app-manifest.xml is a copy of tauri-build's
    // src/windows-app-manifest.xml: resync it when tauri-build is upgraded.
    let windows = if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        embed_windows_manifest();
        tauri_build::WindowsAttributes::new_without_app_manifest()
    } else {
        tauri_build::WindowsAttributes::new()
    };
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows)).expect("failed to run tauri-build");
}

fn embed_windows_manifest() {
    let manifest = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("windows-app-manifest.xml");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());
}
