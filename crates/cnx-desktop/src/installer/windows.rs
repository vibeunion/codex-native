use super::InstallInfo;
use anyhow::{Context, Result};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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
    const HKEY_CURRENT_USER: isize = (0x8000_0001_u32 as i32) as isize;
    const RRF_RT_REG_SZ: u32 = 0x0000_0002;
    const ERROR_SUCCESS: i32 = 0;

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
            std::ptr::null_mut(),
            std::ptr::null_mut(),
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
            std::ptr::null_mut(),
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

pub(super) fn create_windows_shortcut(
    target_exe: &Path,
    shortcut_path: &Path,
    working_dir: &Path,
    description: &str,
) -> Result<()> {
    let script = "\
        $WshShell = New-Object -ComObject WScript.Shell; \
        $Shortcut = $WshShell.CreateShortcut($env:CN_SHORTCUT_PATH); \
        $Shortcut.TargetPath = $env:CN_SHORTCUT_TARGET; \
        $Shortcut.WorkingDirectory = $env:CN_SHORTCUT_WORKDIR; \
        $Shortcut.Description = $env:CN_SHORTCUT_DESC; \
        $Shortcut.Save()";
    run_powershell_with_env(
        script,
        None,
        &[
            ("CN_SHORTCUT_PATH", shortcut_path.as_os_str()),
            ("CN_SHORTCUT_TARGET", target_exe.as_os_str()),
            ("CN_SHORTCUT_WORKDIR", working_dir.as_os_str()),
            ("CN_SHORTCUT_DESC", std::ffi::OsStr::new(description)),
        ],
    )
    .map(|_| ())
}

pub(super) fn add_to_windows_path(dir: &Path) -> Result<()> {
    update_path(
        dir,
        "if ($paths -notcontains $env:CODEX_NATIVE_INSTALL_DIR) { $paths += $env:CODEX_NATIVE_INSTALL_DIR }",
    )
}

pub(super) fn remove_from_windows_path(dir: &Path) -> Result<()> {
    update_path(
        dir,
        "$paths = @($paths | Where-Object { $_.Trim().TrimEnd('\\') -ine $env:CODEX_NATIVE_INSTALL_DIR.TrimEnd('\\') })",
    )
}

fn update_path(dir: &Path, transform: &str) -> Result<()> {
    let script = format!(
        r#"
$key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
try {{
    $old = $key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    $kind = if ($key.GetValueNames() -contains 'Path') {{ $key.GetValueKind('Path') }} else {{ [Microsoft.Win32.RegistryValueKind]::ExpandString }}
    $paths = @($old -split ';' | Where-Object {{ $_ -ne '' }})
    {transform}
    $new = $paths -join ';'
    if ($new -cne $old) {{ $key.SetValue('Path', $new, $kind) }}
}} finally {{ $key.Dispose() }}
Add-Type -Namespace CodexNative -Name EnvironmentBroadcast -MemberDefinition '[System.Runtime.InteropServices.DllImport("user32.dll", CharSet = System.Runtime.InteropServices.CharSet.Auto, SetLastError = true)] public static extern System.IntPtr SendMessageTimeout(System.IntPtr h, uint m, System.UIntPtr w, string l, uint f, uint t, out System.UIntPtr r);'
$result = [UIntPtr]::Zero
[CodexNative.EnvironmentBroadcast]::SendMessageTimeout([IntPtr]0xffff, 0x001A, [UIntPtr]::Zero, 'Environment', 2, 5000, [ref]$result) | Out-Null
"#
    );
    run_powershell(&script, Some(dir)).map(|_| ())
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
            anyhow::bail!(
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
    let script = r#"
$path = "Software\Microsoft\Windows\CurrentVersion\Uninstall\$env:CODEX_NATIVE_APP_NAME"
if ([Microsoft.Win32.Registry]::CurrentUser.GetSubKeyNames() -contains 'Software') {
    [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree($path, $false)
}
"#;
    let mut command = hidden_command("powershell");
    command
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!("$ErrorActionPreference = 'Stop'; {script}"))
        .env("CODEX_NATIVE_APP_NAME", app_name);
    let output = crate::file_browser::run_std_command_bounded(
        &mut command,
        "powershell uninstall",
        std::time::Duration::from_secs(30),
        64 * 1024,
    )?;
    if !output.status.success() {
        anyhow::bail!(
            "Uninstall registry removal failed ({}): {}",
            output.status,
            cnx_runtime::decode_process_output(&output.stderr)
        );
    }
    Ok(())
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
            anyhow::bail!(
                "AgentConfig protocol registration failed ({}): {}",
                output.status,
                cnx_runtime::decode_process_output(&output.stderr).trim()
            );
        }
    }
    Ok(())
}

pub(super) fn unregister_windows_agentconfig_protocol(executable: &Path) -> Result<()> {
    let script = r#"
$path = 'Software\Classes\agentconfig'
$key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("$path\shell\open\command")
if ($null -ne $key) {
    try { $command = $key.GetValue('') } finally { $key.Dispose() }
    if ($command -ceq ('"' + $env:CODEX_NATIVE_PROTOCOL_EXE + '" "%1"')) {
        [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree($path, $false)
    }
}
"#;
    let mut command = hidden_command("powershell");
    command
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!("$ErrorActionPreference = 'Stop'; {script}"))
        .env("CODEX_NATIVE_PROTOCOL_EXE", executable);
    let output = crate::file_browser::run_std_command_bounded(
        &mut command,
        "powershell remove protocol",
        std::time::Duration::from_secs(30),
        64 * 1024,
    )?;
    if !output.status.success() {
        anyhow::bail!("AgentConfig protocol removal failed ({})", output.status);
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
        anyhow::bail!(
            "Coreutils hardlink setup failed ({}): {} {}",
            output.status,
            cnx_runtime::decode_process_output(&output.stderr).trim(),
            cnx_runtime::decode_process_output(&output.stdout).trim()
        );
    }
    let bin_dir = coreutils_dir.join(super::windows_tools::COREUTILS_BIN_DIR);
    if !bin_dir.is_dir() {
        anyhow::bail!(
            "Coreutils bin directory was not created: {}",
            bin_dir.display()
        );
    }
    Ok(())
}

pub(super) fn schedule_self_delete(dir: &Path, executable_name: &str) -> Result<()> {
    // Wait for this process, then remove only our installed files. Preserve other files.
    let script = format!(
        r#"$ErrorActionPreference = 'Stop'; try {{
        Wait-Process -Id {} -ErrorAction SilentlyContinue
        foreach ($name in @($env:CODEX_NATIVE_EXE_NAME, 'office-cli.exe', 'calc-cli.exe')) {{
            $target = Join-Path $env:CODEX_NATIVE_INSTALL_DIR $name
            if (Test-Path -LiteralPath $target) {{ Remove-Item -LiteralPath $target -Force }}
        }}
        $modelsDir = Join-Path $env:CODEX_NATIVE_INSTALL_DIR 'models'
        $whisper = Join-Path $modelsDir 'ggml-base-q5_1.bin'
        if (Test-Path -LiteralPath $whisper) {{ Remove-Item -LiteralPath $whisper -Force }}
        if ((Test-Path -LiteralPath $modelsDir) -and @(Get-ChildItem -LiteralPath $modelsDir -Force).Count -eq 0) {{ Remove-Item -LiteralPath $modelsDir }}
        $coreutilsDir = Join-Path $env:CODEX_NATIVE_INSTALL_DIR 'coreutils'
        if (Test-Path -LiteralPath $coreutilsDir) {{ Remove-Item -LiteralPath $coreutilsDir -Recurse -Force }}
        if ((Test-Path -LiteralPath $env:CODEX_NATIVE_INSTALL_DIR) -and @(Get-ChildItem -LiteralPath $env:CODEX_NATIVE_INSTALL_DIR -Force).Count -eq 0) {{ Remove-Item -LiteralPath $env:CODEX_NATIVE_INSTALL_DIR }}
    }} catch {{ [Console]::Error.WriteLine($_.Exception.Message); exit 1 }}"#,
        std::process::id()
    );
    hidden_command("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .env("CODEX_NATIVE_INSTALL_DIR", dir)
        .env("CODEX_NATIVE_EXE_NAME", executable_name)
        .spawn()
        .context("启动自删除任务失败")?;
    Ok(())
}

fn run_powershell(script: &str, dir: Option<&Path>) -> Result<String> {
    run_powershell_with_env(script, dir, &[])
}

fn run_powershell_with_env(
    script: &str,
    dir: Option<&Path>,
    envs: &[(&str, &std::ffi::OsStr)],
) -> Result<String> {
    let guarded = format!(
        "$ErrorActionPreference = 'Stop'; try {{ {script} }} catch {{ [Console]::Error.WriteLine($_.Exception.Message); exit 1 }}"
    );
    let mut command = hidden_command("powershell");
    command.args(["-NoProfile", "-NonInteractive", "-Command", &guarded]);
    if let Some(dir) = dir {
        command.env("CODEX_NATIVE_INSTALL_DIR", dir);
    }
    for (k, v) in envs {
        command.env(k, v);
    }
    let output = crate::file_browser::run_std_command_bounded(
        &mut command,
        "powershell",
        std::time::Duration::from_secs(30),
        256 * 1024,
    )
    .context("无法启动 Windows 集成命令")?;
    if !output.status.success() {
        anyhow::bail!(
            "Windows integration failed ({}): {}",
            output.status,
            cnx_runtime::decode_process_output(&output.stderr)
        );
    }
    Ok(cnx_runtime::decode_process_output(&output.stdout))
}

#[cfg(test)]
mod tests {
    use super::run_powershell;

    #[test]
    fn terminating_and_nonterminating_errors_fail_installation() {
        for script in [
            "throw 'installer regression'",
            "Write-Error 'installer regression'",
            "exit 3",
        ] {
            assert!(run_powershell(script, None).is_err());
        }
        assert!(run_powershell("Write-Output 'success'", None)
            .unwrap()
            .contains("success"));
    }
}
