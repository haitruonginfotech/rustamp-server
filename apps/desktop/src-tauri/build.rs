fn main() {
    // Release builds on Windows ask for Administrator at launch (like Laragon), so the hosts file can be updated without
    // a prompt for every new site. Debug builds keep the default manifest so `cargo tauri dev` works from a normal terminal.
    let windows = std::env::var("CARGO_CFG_TARGET_OS").map(|o| o == "windows").unwrap_or(false);
    let release = std::env::var("PROFILE").map(|p| p == "release").unwrap_or(false);
    if windows && release {
        println!("cargo:rerun-if-changed=windows/app.manifest");
        let attrs = tauri_build::Attributes::new().windows_attributes(tauri_build::WindowsAttributes::new().app_manifest(include_str!("windows/app.manifest")));
        tauri_build::try_build(attrs).expect("failed to run tauri-build");
    } else {
        tauri_build::build()
    }
}
