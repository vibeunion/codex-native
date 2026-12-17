use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Convert a multi-resolution Windows `.ico` file into a linkable Win32 COFF
/// `.res` resource file containing `RT_ICON` (type 3) entries and an
/// `RT_GROUP_ICON` (type 14, ID 1) directory, without requiring `rc.exe` or
/// external crates.
fn write_win32_icon_res(ico_path: &Path, res_path: &Path) {
    let ico = fs::read(ico_path)
        .unwrap_or_else(|err| panic!("Failed to read Windows icon {}: {err}", ico_path.display()));
    assert!(
        ico.len() >= 6
            && u16::from_le_bytes([ico[0], ico[1]]) == 0
            && u16::from_le_bytes([ico[2], ico[3]]) == 1,
        "Invalid ICO header in {}",
        ico_path.display()
    );
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    assert!(
        count > 0 && ico.len() >= 6 + count * 16,
        "Truncated ICO directory in {}",
        ico_path.display()
    );

    let mut out = Vec::with_capacity(32 + ico.len() + count * 64);
    // 32-byte null resource header required at start of 32-bit/64-bit Win32 .res files
    out.extend_from_slice(&0u32.to_le_bytes()); // DataSize = 0
    out.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize = 32
    out.extend_from_slice(&[0xFF, 0xFF, 0x00, 0x00]); // TYPE = 0
    out.extend_from_slice(&[0xFF, 0xFF, 0x00, 0x00]); // NAME = 0
    out.extend_from_slice(&[0u8; 16]);

    fn append_resource(buf: &mut Vec<u8>, res_type: u16, res_id: u16, data: &[u8]) {
        let header_size: u32 = 32;
        let data_size = data.len() as u32;
        buf.extend_from_slice(&data_size.to_le_bytes());
        buf.extend_from_slice(&header_size.to_le_bytes());
        buf.extend_from_slice(&0xFFFFu16.to_le_bytes());
        buf.extend_from_slice(&res_type.to_le_bytes());
        buf.extend_from_slice(&0xFFFFu16.to_le_bytes());
        buf.extend_from_slice(&res_id.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
        // MemoryFlags (MOVEABLE | PURE | DISCARDABLE)
        buf.extend_from_slice(&0x1030u16.to_le_bytes());
        buf.extend_from_slice(&0x0409u16.to_le_bytes()); // LanguageId (en-US neutral)
        buf.extend_from_slice(&0u32.to_le_bytes()); // Version
        buf.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
        buf.extend_from_slice(data);
        while !buf.len().is_multiple_of(4) {
            buf.push(0);
        }
    }

    let mut grp_dir = Vec::with_capacity(6 + count * 14);
    grp_dir.extend_from_slice(&0u16.to_le_bytes());
    grp_dir.extend_from_slice(&1u16.to_le_bytes());
    grp_dir.extend_from_slice(&(count as u16).to_le_bytes());

    for idx in 0..count {
        let entry = &ico[6 + idx * 16..6 + (idx + 1) * 16];
        let bytes_in_res = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let image_offset =
            u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        assert!(
            image_offset + bytes_in_res <= ico.len(),
            "ICO frame {idx} out of bounds in {}",
            ico_path.display()
        );
        let icon_id = (idx + 1) as u16;
        append_resource(
            &mut out,
            3, // RT_ICON
            icon_id,
            &ico[image_offset..image_offset + bytes_in_res],
        );
        // GRPICONDIRENTRY: first 12 bytes identical to ICONDIRENTRY, followed by u16 nID
        grp_dir.extend_from_slice(&entry[..12]);
        grp_dir.extend_from_slice(&icon_id.to_le_bytes());
    }

    append_resource(&mut out, 14, 1, &grp_dir); // RT_GROUP_ICON, ID 1 (MAINICON)
    fs::write(res_path, out).unwrap_or_else(|err| {
        panic!(
            "Failed to write Win32 resource {}: {err}",
            res_path.display()
        )
    });
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-check-cfg=cfg(has_oem_logo)");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let oem_logo_path = manifest_dir.join("assets").join("oem-logo.png");
    println!("cargo:rerun-if-changed={}", oem_logo_path.display());
    if oem_logo_path.is_file() {
        println!("cargo:rustc-cfg=has_oem_logo");
    }

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        let repo_root = manifest_dir.join("..").join("..");
        let manifest_path = repo_root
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

        let ico_path = repo_root
            .join("scripts")
            .join("windows")
            .join("AppIcon.ico");
        println!("cargo:rerun-if-changed={}", ico_path.display());
        if ico_path.is_file() {
            let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
            let res_path = out_dir.join("app_icon.res");
            write_win32_icon_res(&ico_path, &res_path);
            println!(
                "cargo:rustc-link-arg-bin=codex-native={}",
                res_path.display()
            );
        }
    }
}
