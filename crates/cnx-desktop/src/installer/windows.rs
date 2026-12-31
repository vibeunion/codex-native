//! Pure-Rust Win32 OS integration for Windows self-install & clean uninstall.
//!
//! Uses direct Win32 Registry APIs (`advapi32`), COM `IShellLinkW` / `IPersistFile`
//! (`ole32`), `WM_SETTINGCHANGE` environment broadcast (`user32`), and a hidden
//! `cmd.exe` deferred file-cleanup loop—zero `powershell.exe` or `pwsh.exe` dependency.

use super::windows_tools::{add_entry_to_win_path_list, remove_entry_from_win_path_list};
use super::InstallInfo;
use anyhow::{bail, Context, Result};
use core::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const HKEY_CURRENT_USER: isize = (0x8000_0001_u32 as i32) as isize;
const ERROR_SUCCESS: i32 = 0;
const ERROR_FILE_NOT_FOUND: i32 = 2;

const KEY_QUERY_VALUE: u32 = 0x0001;
const KEY_SET_VALUE: u32 = 0x0002;
const REG_SZ: u32 = 1;
const REG_EXPAND_SZ: u32 = 2;

const HWND_BROADCAST: isize = 0xFFFF;
const WM_SETTINGCHANGE: u32 = 0x001A;
const SMTO_ABORTIFHUNG: u32 = 0x0002;

const COINIT_APARTMENTTHREADED: u32 = 0x2;
const CLSCTX_INPROC_SERVER: u32 = 0x1;

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const CLSID_SHELL_LINK: Guid = Guid {
    data1: 0x0002_1401,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

const IID_ISHELL_LINK_W: Guid = Guid {
    data1: 0x0002_14F9,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

const IID_IPERSIST_FILE: Guid = Guid {
    data1: 0x0000_010B,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

#[repr(C)]
struct IShellLinkW {
    lp_vtbl: *const IShellLinkWVtbl,
}

#[repr(C)]
#[allow(dead_code)]
struct IShellLinkWVtbl {
    query_interface:
        unsafe extern "system" fn(*mut IShellLinkW, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut IShellLinkW) -> u32,
    release: unsafe extern "system" fn(*mut IShellLinkW) -> u32,
    get_path: unsafe extern "system" fn(*mut IShellLinkW, *mut u16, i32, *mut c_void, u32) -> i32,
    get_id_list: usize,
    set_id_list: usize,
    get_description: usize,
    set_description: unsafe extern "system" fn(*mut IShellLinkW, *const u16) -> i32,
    get_working_directory: usize,
    set_working_directory: unsafe extern "system" fn(*mut IShellLinkW, *const u16) -> i32,
    get_arguments: usize,
    set_arguments: usize,
    get_hotkey: usize,
    set_hotkey: usize,
    get_show_cmd: usize,
    set_show_cmd: usize,
    get_icon_location: usize,
    set_icon_location: usize,
    set_relative_path: usize,
    resolve: usize,
    set_path: unsafe extern "system" fn(*mut IShellLinkW, *const u16) -> i32,
}

#[repr(C)]
struct IPersistFile {
    lp_vtbl: *const IPersistFileVtbl,
}

#[repr(C)]
#[allow(dead_code)]
struct IPersistFileVtbl {
    query_interface:
        unsafe extern "system" fn(*mut IPersistFile, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut IPersistFile) -> u32,
    release: unsafe extern "system" fn(*mut IPersistFile) -> u32,
    get_class_id: usize,
    is_dirty: usize,
    load: unsafe extern "system" fn(*mut IPersistFile, *const u16, u32) -> i32,
    save: unsafe extern "system" fn(*mut IPersistFile, *const u16, i32) -> i32,
    save_completed: usize,
    get_cur_file: usize,
}

#[link(name = "kernel32")]
extern "system" {
    fn AttachConsole(dw_process_id: u32) -> i32;
    fn SetConsoleOutputCP(w_code_page_id: u32) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(
        hkey: isize,
        lp_sub_key: *const u16,
        lp_value: *const u16,
        dw_flags: u32,
        pdw_type: *mut u32,
        pv_data: *mut u16,
        pcb_data: *mut u32,
    ) -> i32;
    fn RegCreateKeyExW(
        hkey: isize,
        lp_sub_key: *const u16,
        reserved: u32,
        lp_class: *const u16,
        dw_options: u32,
        sam_desired: u32,
        lp_security_attributes: *const c_void,
        phk_result: *mut isize,
        lpdw_disposition: *mut u32,
    ) -> i32;
    fn RegQueryValueExW(
        hkey: isize,
        lp_value_name: *const u16,
        lp_reserved: *const u32,
        lp_type: *mut u32,
        lp_data: *mut u8,
        lpcb_data: *mut u32,
    ) -> i32;
    fn RegSetValueExW(
        hkey: isize,
        lp_value_name: *const u16,
        reserved: u32,
        dw_type: u32,
        lp_data: *const u8,
        cb_data: u32,
    ) -> i32;
    fn RegDeleteTreeW(hkey: isize, lp_sub_key: *const u16) -> i32;
    fn RegCloseKey(hkey: isize) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn SendMessageTimeoutW(
        h_wnd: isize,
        msg: u32,
        w_param: usize,
        l_param: isize,
        fu_flags: u32,
        u_timeout: u32,
        lpdw_result: *mut usize,
    ) -> isize;
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(pv_reserved: *const c_void, dw_co_init: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        rclsid: *const Guid,
        p_unk_outer: *mut c_void,
        dw_cls_context: u32,
        riid: *const Guid,
        ppv: *mut *mut c_void,
    ) -> i32;
}

struct RegKeyGuard(isize);
impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

struct ComInitGuard {
    should_uninit: bool,
}
impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

pub(super) fn attach_parent_console() {
    const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
    const CP_UTF8: u32 = 65001;
    // SAFETY: Standard Win32 calls with constant flags; failure simply means
    // the process was not launched from a parent console.
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
            SetConsoleOutputCP(CP_UTF8);
        }
    }
}

fn hidden_command(program: &str) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

fn to_wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn query_hkcu_reg_sz(subkey_path: &str, value_name: &str) -> Option<String> {
    const RRF_RT_REG_SZ: u32 = 0x0000_0002;

    let subkey = to_wide_null(subkey_path);
    let value_name = to_wide_null(value_name);
    let mut byte_len: u32 = 0;

    // SAFETY: `subkey` and `value_name` are NUL-terminated UTF-16 buffers and
    // `pv_data` is NULL for the size query.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value_name.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            null_mut(),
            &mut byte_len,
        )
    };
    if status != ERROR_SUCCESS || byte_len < 2 {
        return None;
    }

    let mut buffer = vec![0u16; (byte_len as usize).div_ceil(2)];
    // SAFETY: `buffer` is sized to hold `byte_len` bytes of UTF-16 output.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value_name.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buffer.as_mut_ptr(),
            &mut byte_len,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }

    let utf16_len = buffer
        .iter()
        .position(|&ch| ch == 0)
        .unwrap_or(buffer.len());
    let value = String::from_utf16_lossy(&buffer[..utf16_len])
        .trim()
        .to_string();
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

pub(super) fn read_registered_install_dir(app_name: &str) -> Option<PathBuf> {
    const INNO_APP_KEY: &str =
        "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{9F7C3B2A-6E1D-4A84-B3D9-7C5E8A2F1D04}_is1";
    let custom_key = format!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{app_name}");

    query_hkcu_reg_sz(INNO_APP_KEY, "InstallLocation")
        .or_else(|| query_hkcu_reg_sz(&custom_key, "InstallLocation"))
        .map(PathBuf::from)
}

/// Reads the target executable path stored inside an existing Windows `.lnk` file via COM.
pub(super) fn read_windows_shortcut_target(shortcut_path: &Path) -> Option<PathBuf> {
    const RPC_E_CHANGED_MODE: i32 = 0x8001_0106_u32 as i32;
    const STGM_READ: u32 = 0x0000_0000;
    const SLGP_RAWPATH: u32 = 0x0000_0004;
    if !shortcut_path.is_file() {
        return None;
    }
    let lnk_w = to_wide_null(&shortcut_path.to_string_lossy());
    unsafe {
        let hr_init = CoInitializeEx(null(), COINIT_APARTMENTTHREADED);
        if hr_init < 0 && hr_init != RPC_E_CHANGED_MODE {
            return None;
        }
        let _com_guard = ComInitGuard {
            should_uninit: hr_init == 0 || hr_init == 1,
        };
        let mut raw_link: *mut c_void = null_mut();
        let hr = CoCreateInstance(
            &CLSID_SHELL_LINK,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_ISHELL_LINK_W,
            &mut raw_link,
        );
        if hr < 0 || raw_link.is_null() {
            return None;
        }
        let shell_link = raw_link.cast::<IShellLinkW>();
        let out = (|| -> Option<PathBuf> {
            let vtbl = &*(*shell_link).lp_vtbl;
            let mut raw_persist: *mut c_void = null_mut();
            let hr_qi = (vtbl.query_interface)(shell_link, &IID_IPERSIST_FILE, &mut raw_persist);
            if hr_qi < 0 || raw_persist.is_null() {
                return None;
            }
            let persist = raw_persist.cast::<IPersistFile>();
            let p_vtbl = &*(*persist).lp_vtbl;
            let hr_load = (p_vtbl.load)(persist, lnk_w.as_ptr(), STGM_READ);
            let _ = (p_vtbl.release)(persist);
            if hr_load < 0 {
                return None;
            }
            let mut buf = [0u16; 1024];
            let hr_get = (vtbl.get_path)(
                shell_link,
                buf.as_mut_ptr(),
                buf.len() as i32,
                null_mut(),
                SLGP_RAWPATH,
            );
            if hr_get < 0 {
                return None;
            }
            let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            let decoded = String::from_utf16_lossy(&buf[..nul]).trim().to_string();
            (!decoded.is_empty()).then(|| PathBuf::from(decoded))
        })();
        let _ = ((*(*shell_link).lp_vtbl).release)(shell_link);
        out
    }
}

/// Removes dead legacy brand `.lnk` files (e.g. `Anyong DSH.lnk`) whose target binary no longer exists.
pub(super) fn cleanup_dead_legacy_brand_shortcuts(
    dirs: &[PathBuf],
    current_app_name: &str,
) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    let candidate_stems = [
        "Anyong DSH",
        "Anyong",
        "西谷智灯暗涌平台",
        "Codex Native",
        current_app_name,
    ];
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        for stem in candidate_stems {
            let lnk = dir.join(format!("{stem}.lnk"));
            if !lnk.is_file() {
                continue;
            }
            if let Some(target) = read_windows_shortcut_target(&lnk) {
                if !target.exists() && std::fs::remove_file(&lnk).is_ok() {
                    removed.push(lnk);
                }
            }
        }
    }
    removed
}

/// Creates a `.lnk` Windows Shell shortcut via pure Win32 COM (`IShellLinkW` + `IPersistFile`).
pub(super) fn create_windows_shortcut(
    target_exe: &Path,
    shortcut_path: &Path,
    working_dir: &Path,
    description: &str,
) -> Result<()> {
    const RPC_E_CHANGED_MODE: i32 = 0x8001_0106_u32 as i32;

    if let Some(parent) = shortcut_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("创建快捷方式目录失败: {}", parent.display()))?;
    }

    let target_w = to_wide_null(&target_exe.to_string_lossy());
    let workdir_w = to_wide_null(&working_dir.to_string_lossy());
    let desc_w = to_wide_null(description);
    let lnk_w = to_wide_null(&shortcut_path.to_string_lossy());

    // SAFETY: Standard Win32 COM `IShellLinkW` + `IPersistFile` lifecycle with RAII uninit & release.
    unsafe {
        let hr_init = CoInitializeEx(null(), COINIT_APARTMENTTHREADED);
        if hr_init < 0 && hr_init != RPC_E_CHANGED_MODE {
            bail!("CoInitializeEx failed creating shortcut (HRESULT 0x{hr_init:08X})");
        }
        let _com_guard = ComInitGuard {
            should_uninit: hr_init == 0 || hr_init == 1,
        };

        let mut raw_link: *mut c_void = null_mut();
        let hr = CoCreateInstance(
            &CLSID_SHELL_LINK,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_ISHELL_LINK_W,
            &mut raw_link,
        );
        if hr < 0 || raw_link.is_null() {
            bail!("CoCreateInstance(CLSID_ShellLink) failed (HRESULT 0x{hr:08X})");
        }
        let shell_link = raw_link.cast::<IShellLinkW>();

        let set_res = (|| -> Result<()> {
            let vtbl = &*(*shell_link).lp_vtbl;
            let hr_path = (vtbl.set_path)(shell_link, target_w.as_ptr());
            if hr_path < 0 {
                bail!("IShellLinkW::SetPath failed (HRESULT 0x{hr_path:08X})");
            }
            let hr_dir = (vtbl.set_working_directory)(shell_link, workdir_w.as_ptr());
            if hr_dir < 0 {
                bail!("IShellLinkW::SetWorkingDirectory failed (HRESULT 0x{hr_dir:08X})");
            }
            let hr_desc = (vtbl.set_description)(shell_link, desc_w.as_ptr());
            if hr_desc < 0 {
                bail!("IShellLinkW::SetDescription failed (HRESULT 0x{hr_desc:08X})");
            }

            let mut raw_persist: *mut c_void = null_mut();
            let hr_qi = (vtbl.query_interface)(shell_link, &IID_IPERSIST_FILE, &mut raw_persist);
            if hr_qi < 0 || raw_persist.is_null() {
                bail!("IShellLinkW::QueryInterface(IPersistFile) failed (HRESULT 0x{hr_qi:08X})");
            }
            let persist_file = raw_persist.cast::<IPersistFile>();
            let persist_vtbl = &*(*persist_file).lp_vtbl;
            let hr_save = (persist_vtbl.save)(persist_file, lnk_w.as_ptr(), 1);
            let _ = (persist_vtbl.release)(persist_file);
            if hr_save < 0 {
                bail!(
                    "IPersistFile::Save({}) failed (HRESULT 0x{hr_save:08X})",
                    shortcut_path.display()
                );
            }
            Ok(())
        })();

        let _ = ((*(*shell_link).lp_vtbl).release)(shell_link);
        set_res
    }
}

pub(super) fn add_to_windows_path(dir: &Path) -> Result<()> {
    let dir_str = dir.to_string_lossy();
    mutate_hkcu_user_path(|existing| add_entry_to_win_path_list(existing, &dir_str))
}

pub(super) fn remove_from_windows_path(dir: &Path) -> Result<()> {
    let dir_str = dir.to_string_lossy();
    mutate_hkcu_user_path(|existing| remove_entry_from_win_path_list(existing, &dir_str))
}

fn mutate_hkcu_user_path(transform: impl FnOnce(&str) -> Option<String>) -> Result<()> {
    let env_subkey = to_wide_null("Environment");
    let path_name = to_wide_null("Path");

    // SAFETY: Win32 Registry read-modify-write on `HKCU\Environment\Path` preserving unexpanded
    // `REG_EXPAND_SZ` / `REG_SZ` type, followed by `WM_SETTINGCHANGE` broadcast.
    unsafe {
        let mut hkey: isize = 0;
        let rc_open = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            env_subkey.as_ptr(),
            0,
            null(),
            0,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            null(),
            &mut hkey,
            null_mut(),
        );
        if rc_open != ERROR_SUCCESS {
            bail!("RegCreateKeyExW(HKCU\\Environment) failed (Win32 error {rc_open})");
        }
        let _guard = RegKeyGuard(hkey);

        let mut val_type: u32 = REG_EXPAND_SZ;
        let mut byte_len: u32 = 0;
        let rc_size = RegQueryValueExW(
            hkey,
            path_name.as_ptr(),
            null(),
            &mut val_type,
            null_mut(),
            &mut byte_len,
        );

        let (existing_path, write_type) = if rc_size == ERROR_FILE_NOT_FOUND || byte_len == 0 {
            (String::new(), REG_EXPAND_SZ)
        } else if rc_size != ERROR_SUCCESS {
            bail!("RegQueryValueExW(HKCU\\Environment\\Path) size query failed ({rc_size})");
        } else {
            let mut u16_buf = vec![0u16; (byte_len as usize).div_ceil(2) + 1];
            let mut actual_bytes = (u16_buf.len() * 2) as u32;
            let rc_read = RegQueryValueExW(
                hkey,
                path_name.as_ptr(),
                null(),
                &mut val_type,
                u16_buf.as_mut_ptr().cast::<u8>(),
                &mut actual_bytes,
            );
            if rc_read != ERROR_SUCCESS {
                bail!("RegQueryValueExW(HKCU\\Environment\\Path) read failed ({rc_read})");
            }
            let u16_count = (actual_bytes as usize / 2).min(u16_buf.len());
            let nul_pos = u16_buf[..u16_count]
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(u16_count);
            let decoded = String::from_utf16_lossy(&u16_buf[..nul_pos]);
            let preserved_type = if val_type == REG_SZ || val_type == REG_EXPAND_SZ {
                val_type
            } else {
                REG_EXPAND_SZ
            };
            (decoded, preserved_type)
        };

        let Some(updated_path) = transform(&existing_path) else {
            return Ok(());
        };
        if updated_path == existing_path {
            return Ok(());
        }

        let encoded = to_wide_null(&updated_path);
        let cb_data = (encoded.len() * std::mem::size_of::<u16>()) as u32;
        let rc_set = RegSetValueExW(
            hkey,
            path_name.as_ptr(),
            0,
            write_type,
            encoded.as_ptr().cast::<u8>(),
            cb_data,
        );
        if rc_set != ERROR_SUCCESS {
            bail!("RegSetValueExW(HKCU\\Environment\\Path) failed ({rc_set})");
        }

        let mut broadcast_res: usize = 0;
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            env_subkey.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            5000,
            &mut broadcast_res,
        );
    }
    Ok(())
}

fn delete_hkcu_reg_tree_if_exists(subkey_path: &str) -> Result<()> {
    let subkey_w = to_wide_null(subkey_path);
    // SAFETY: `subkey_w` is NUL-terminated UTF-16; `ERROR_FILE_NOT_FOUND` is idempotent success.
    let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, subkey_w.as_ptr()) };
    if status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        bail!("RegDeleteTreeW(HKCU\\{subkey_path}) failed (Win32 error {status})");
    }
}

pub(super) fn register_windows_uninstall(info: &InstallInfo) -> Result<()> {
    let key = format!(
        "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{}",
        info.app_name
    );
    let exe_str = info.executable_path.to_string_lossy();
    let dir_str = info.install_dir.to_string_lossy();
    let icon_str = format!("{},0", exe_str);
    let uninstall_str = format!("\"{}\" --uninstall", exe_str);
    let display_name = format!("{} ({})", info.app_name, super::app_tagline(&info.app_name));
    let publisher = format!("{} Team", info.app_name);
    let estimated_size_kb = super::installed_size_kb(&info.install_dir, &info.executable_path)
        .max(1)
        .to_string();

    let entries = [
        ("DisplayName", "REG_SZ", display_name.as_str()),
        ("DisplayVersion", "REG_SZ", env!("CARGO_PKG_VERSION")),
        ("Publisher", "REG_SZ", publisher.as_str()),
        ("DisplayIcon", "REG_SZ", &icon_str),
        ("InstallLocation", "REG_SZ", &dir_str),
        ("UninstallString", "REG_SZ", &uninstall_str),
        ("EstimatedSize", "REG_DWORD", &estimated_size_kb),
        ("NoModify", "REG_DWORD", "1"),
        ("NoRepair", "REG_DWORD", "1"),
    ];

    for (name, reg_type, value) in entries {
        let mut command = hidden_command("reg");
        command.args(["add", &key, "/v", name, "/t", reg_type, "/d", value, "/f"]);
        let output = crate::file_browser::run_std_command_bounded(
            &mut command,
            "reg add",
            std::time::Duration::from_secs(30),
            64 * 1024,
        )
        .with_context(|| format!("写入卸载注册表值失败: {}", name))?;
        if !output.status.success() {
            let err = cnx_runtime::decode_process_output(&output.stderr);
            let out = cnx_runtime::decode_process_output(&output.stdout);
            bail!(
                "写入卸载注册表值失败: {} ({}): {} {}",
                name,
                output.status,
                err.trim(),
                out.trim()
            );
        }
    }

    Ok(())
}

pub(super) fn unregister_windows_uninstall(app_name: &str) -> Result<()> {
    let subkey = format!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{app_name}");
    delete_hkcu_reg_tree_if_exists(&subkey)
}

pub(super) fn register_windows_agentconfig_protocol(executable: &Path) -> Result<()> {
    let key = "HKCU\\Software\\Classes\\agentconfig";
    let command_key = format!("{key}\\shell\\open\\command");
    let open_command = format!("\"{}\" \"%1\"", executable.display());
    for (path, name, value) in [
        (key, "", "URL:AgentConfig Bundle"),
        (key, "URL Protocol", ""),
        (command_key.as_str(), "", open_command.as_str()),
    ] {
        let mut command = hidden_command("reg");
        command.args(["add", path]);
        if name.is_empty() {
            command.arg("/ve");
        } else {
            command.args(["/v", name]);
        }
        command.args(["/t", "REG_SZ", "/d", value, "/f"]);
        let output = crate::file_browser::run_std_command_bounded(
            &mut command,
            "reg add protocol",
            std::time::Duration::from_secs(30),
            64 * 1024,
        )?;
        if !output.status.success() {
            bail!(
                "AgentConfig protocol registration failed ({}): {}",
                output.status,
                cnx_runtime::decode_process_output(&output.stderr).trim()
            );
        }
    }
    Ok(())
}

pub(super) fn unregister_windows_agentconfig_protocol(executable: &Path) -> Result<()> {
    let expected = format!("\"{}\" \"%1\"", executable.display());
    if query_hkcu_reg_sz("Software\\Classes\\agentconfig\\shell\\open\\command", "").as_deref()
        == Some(expected.as_str())
    {
        delete_hkcu_reg_tree_if_exists("Software\\Classes\\agentconfig")?;
    }
    Ok(())
}

pub(super) fn setup_bundled_coreutils(install_dir: &Path) -> Result<()> {
    let coreutils_dir = install_dir.join(super::windows_tools::COREUTILS_DIR_NAME);
    let coreutils_exe = coreutils_dir.join(super::windows_tools::COREUTILS_EXE_NAME);
    if !coreutils_exe.is_file() {
        return Ok(());
    }
    let program = coreutils_exe.to_string_lossy().into_owned();
    let mut command = hidden_command(&program);
    command
        .args(["coreutils-manager", "refresh"])
        .current_dir(&coreutils_dir);
    let output = crate::file_browser::run_std_command_bounded(
        &mut command,
        "coreutils-manager refresh",
        std::time::Duration::from_secs(30),
        64 * 1024,
    )
    .with_context(|| format!("无法初始化 Coreutils: {}", coreutils_exe.display()))?;
    if !output.status.success() {
        bail!(
            "Coreutils hardlink setup failed ({}): {} {}",
            output.status,
            cnx_runtime::decode_process_output(&output.stderr).trim(),
            cnx_runtime::decode_process_output(&output.stdout).trim()
        );
    }
    let bin_dir = coreutils_dir.join(super::windows_tools::COREUTILS_BIN_DIR);
    if !bin_dir.is_dir() {
        bail!(
            "Coreutils bin directory was not created: {}",
            bin_dir.display()
        );
    }
    Ok(())
}

pub(super) fn schedule_self_delete(dir: &Path, executable_name: &str) -> Result<()> {
    // Hidden `cmd.exe /D` cleanup loop: passes paths exclusively via environment variables
    // (`CNX_UNINSTALL_DIR`, `CNX_UNINSTALL_EXE`) to avoid batch quoting/injection hazards,
    // retries unlocking the exiting executable up to 25 times, and deletes only installed
    // files while leaving any user-added files intact (`rd` without `/s` on parent dirs).
    let cleanup_cmd = concat!(
        r#"for /L %i in (1,1,25) do @(if exist "%CNX_UNINSTALL_DIR%\%CNX_UNINSTALL_EXE%" del /f /q "%CNX_UNINSTALL_DIR%\%CNX_UNINSTALL_EXE%" >NUL 2>&1 & if exist "%CNX_UNINSTALL_DIR%\%CNX_UNINSTALL_EXE%" ping -n 2 127.0.0.1 >NUL 2>&1) & "#,
        r#"del /f /q "%CNX_UNINSTALL_DIR%\office-cli.exe" "%CNX_UNINSTALL_DIR%\calc-cli.exe" "#,
        r#""%CNX_UNINSTALL_DIR%\codex-harness.zst" "%CNX_UNINSTALL_DIR%\models\ggml-small-q5_1.bin" >NUL 2>&1 & "#,
        r#"rd "%CNX_UNINSTALL_DIR%\models" >NUL 2>&1 & "#,
        r#"(if exist "%CNX_UNINSTALL_DIR%\coreutils" rd /s /q "%CNX_UNINSTALL_DIR%\coreutils" >NUL 2>&1) & "#,
        r#"rd "%CNX_UNINSTALL_DIR%" >NUL 2>&1"#
    );

    hidden_command("cmd.exe")
        .stdin(std::process::Stdio::null())
        .env("CNX_UNINSTALL_DIR", dir)
        .env("CNX_UNINSTALL_EXE", executable_name)
        .raw_arg(format!("/D /S /C \"{cleanup_cmd}\""))
        .spawn()
        .context("启动自删除任务失败")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win32_com_shortcut_and_reg_delete_tree_work_without_powershell() {
        let tmp = tempfile::tempdir().unwrap();
        let target_exe = tmp.path().join("codex-native.exe");
        std::fs::write(&target_exe, b"MZ").unwrap();
        let lnk_path = tmp.path().join("Shortcuts").join("Codex Native.lnk");

        create_windows_shortcut(
            &target_exe,
            &lnk_path,
            tmp.path(),
            "Codex Native AI Coding Assistant",
        )
        .unwrap();
        let meta = std::fs::metadata(&lnk_path).unwrap();
        assert!(meta.is_file() && meta.len() > 0);

        // Idempotent when registry key does not exist
        delete_hkcu_reg_tree_if_exists("Software\\CodexNativeTestNonExistent_9F7C3B2A_6E1D_4A84")
            .unwrap();
    }
}
