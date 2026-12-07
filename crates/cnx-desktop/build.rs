fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        let manifest_dir = std::path::PathBuf::from(
            std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"),
        );
        let manifest_path = manifest_dir
            .join("..")
            .join("..")
            .join("scripts")
            .join("windows")
            .join("codex-native.exe.manifest");
        assert!(
            manifest_path.is_file(),
            "Missing Windows application manifest: {}",
            manifest_path.display()
        );
        println!("cargo:rerun-if-changed={}", manifest_path.display());
        println!("cargo:rustc-link-arg-bin=codex-native=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=codex-native=/MANIFESTINPUT:{}",
            manifest_path.display()
        );
    }
}
