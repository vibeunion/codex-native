use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

#[cfg(windows)]
mod windows;
pub mod windows_tools;

const WHISPER_MODEL_NAME: &str = "ggml-small-q5_1.bin";
pub const WHISPER_DIR_NAME: &str = "whisper";

/// Return `"AI Coding Assistant"` when `app_name` already contains `"Native"`,
/// preventing duplicated phrasing like `"Codex Native Native AI Coding Assistant"`.
pub fn app_tagline(app_name: &str) -> &'static str {
    if app_name.to_ascii_lowercase().contains("native") {
        "AI Coding Assistant"
    } else {
        "Native AI Coding Assistant"
    }
}

/// Format a non-duplicated product subtitle such as `"Codex Native AI Coding Assistant"`.
pub fn app_display_subtitle(app_name: &str) -> String {
    format!("{app_name} {}", app_tagline(app_name))
}

/// Information about the desktop application installation.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct InstallInfo {
    pub app_name: String,
    pub executable_name: String,
    pub install_dir: PathBuf,
    pub executable_path: PathBuf,
    pub desktop_shortcut: Option<PathBuf>,
    pub start_menu_shortcut: Option<PathBuf>,
}

/// Detected companion binary or model bundled beside the executable.
#[derive(Clone, Debug)]
struct CompanionFile {
    label: &'static str,
    relative_dest: PathBuf,
    source: PathBuf,
}

fn safe_install_app_name(brand_name: &str) -> String {
    let cleaned: String = brand_name
        .chars()
        .map(|ch| match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            ch if ch.is_control() => ' ',
            ch => ch,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        cnx_runtime::identity::DEFAULT_BRAND_NAME.to_string()
    } else {
        trimmed.to_string()
    }
}

fn platform_executable_name() -> String {
    let base = cnx_runtime::AppIdentity::executable_name();
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base
    }
}

impl InstallInfo {
    pub fn default_install_dir(app_name: &str) -> Result<PathBuf> {
        if cfg!(windows) {
            let local_app_data = std::env::var("LOCALAPPDATA")
                .or_else(|_| std::env::var("USERPROFILE").map(|p| format!("{p}\\AppData\\Local")))
                .context("无法定位用户安装目录")?;
            Ok(PathBuf::from(local_app_data)
                .join("Programs")
                .join(app_name))
        } else {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
            Ok(PathBuf::from(home).join(".local").join("bin"))
        }
    }

    pub fn with_install_dir(install_dir: PathBuf) -> Result<Self> {
        let identity = cnx_runtime::AppIdentity::from_environment();
        let app_name = safe_install_app_name(&identity.brand_name);
        Self::with_install_dir_and_name(app_name, install_dir)
    }

    fn with_install_dir_and_name(app_name: String, install_dir: PathBuf) -> Result<Self> {
        let executable_name = platform_executable_name();
        let executable_path = install_dir.join(&executable_name);

        let desktop_shortcut = if cfg!(windows) {
            std::env::var("USERPROFILE").ok().map(|p| {
                PathBuf::from(p)
                    .join("Desktop")
                    .join(format!("{app_name}.lnk"))
            })
        } else {
            None
        };

        let start_menu_shortcut = if cfg!(windows) {
            std::env::var("APPDATA").ok().map(|p| {
                PathBuf::from(p)
                    .join("Microsoft\\Windows\\Start Menu\\Programs")
                    .join(format!("{app_name}.lnk"))
            })
        } else {
            None
        };

        Ok(Self {
            app_name,
            executable_name,
            install_dir,
            executable_path,
            desktop_shortcut,
            start_menu_shortcut,
        })
    }

    pub fn new() -> Result<Self> {
        let identity = cnx_runtime::AppIdentity::from_environment();
        let app_name = safe_install_app_name(&identity.brand_name);

        #[cfg(windows)]
        if let Some(registered_dir) = windows::read_registered_install_dir(&app_name) {
            let candidate_exe = registered_dir.join(platform_executable_name());
            if candidate_exe.exists() {
                return Self::with_install_dir_and_name(app_name, registered_dir);
            }
        }

        let install_dir = Self::default_install_dir(&app_name)?;
        Self::with_install_dir_and_name(app_name, install_dir)
    }
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    if let (Ok(c1), Ok(c2)) = (a.canonicalize(), b.canonicalize()) {
        if c1 == c2 {
            return true;
        }
    }
    if cfg!(windows) {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    } else {
        false
    }
}

/// Check if the currently running executable is already installed in the target directory.
pub fn is_running_installed() -> bool {
    let Ok(current_exe) = std::env::current_exe() else {
        return false;
    };

    if let Ok(info) = InstallInfo::new() {
        if paths_equal(&current_exe, &info.executable_path) {
            return true;
        }
    }

    if let Ok(identity) = std::env::var("APP_BRAND_NAME")
        .or_else(|_| {
            Ok::<_, std::env::VarError>(cnx_runtime::AppIdentity::from_environment().brand_name)
        })
        .map(|b| safe_install_app_name(&b))
    {
        if let Ok(default_dir) = InstallInfo::default_install_dir(&identity) {
            if paths_equal(&current_exe, &default_dir.join(platform_executable_name())) {
                return true;
            }
        }
    }

    false
}

fn detect_companion_files(source_exe: &Path) -> Vec<CompanionFile> {
    let Some(parent) = source_exe.parent() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let office_name = if cfg!(windows) {
        "office-cli.exe"
    } else {
        "office-cli"
    };
    let calc_name = if cfg!(windows) {
        "calc-cli.exe"
    } else {
        "calc-cli"
    };

    for (label, name) in [("office-cli", office_name), ("calc-cli", calc_name)] {
        let candidate = parent.join(name);
        if candidate.is_file() {
            found.push(CompanionFile {
                label,
                relative_dest: PathBuf::from(name),
                source: candidate,
            });
        }
    }

    #[cfg(feature = "codex-harness")]
    {
        let harness_archive = parent.join(cnx_runtime::BUNDLED_HARNESS_ARCHIVE_NAME);
        if harness_archive.is_file() {
            found.push(CompanionFile {
                label: "codex-harness",
                relative_dest: PathBuf::from(cnx_runtime::BUNDLED_HARNESS_ARCHIVE_NAME),
                source: harness_archive,
            });
        }
    }

    let model_candidates = [
        parent.join("models").join(WHISPER_MODEL_NAME),
        parent.join(WHISPER_MODEL_NAME),
    ];
    if let Some(model_path) = model_candidates.into_iter().find(|p| p.is_file()) {
        found.push(CompanionFile {
            label: "Whisper",
            relative_dest: PathBuf::from("models").join(WHISPER_MODEL_NAME),
            source: model_path,
        });
    }

    let whisper_cli_name = if cfg!(windows) {
        "whisper-cli.exe"
    } else {
        "whisper-cli"
    };
    let whisper_cli_candidates = [
        parent.join(WHISPER_DIR_NAME).join(whisper_cli_name),
        parent.join(whisper_cli_name),
    ];
    if let Some(whisper_cli_path) = whisper_cli_candidates.into_iter().find(|p| p.is_file()) {
        found.push(CompanionFile {
            label: "Whisper CLI",
            relative_dest: PathBuf::from(WHISPER_DIR_NAME).join(whisper_cli_name),
            source: whisper_cli_path,
        });
    }

    let coreutils_candidates = [
        parent
            .join(windows_tools::COREUTILS_DIR_NAME)
            .join(windows_tools::COREUTILS_EXE_NAME),
        parent.join(windows_tools::COREUTILS_EXE_NAME),
    ];
    if let Some(coreutils_path) = coreutils_candidates.into_iter().find(|p| p.is_file()) {
        found.push(CompanionFile {
            label: "Coreutils",
            relative_dest: PathBuf::from(windows_tools::COREUTILS_DIR_NAME)
                .join(windows_tools::COREUTILS_EXE_NAME),
            source: coreutils_path,
        });
    }

    found
}

#[allow(dead_code)]
pub(crate) fn installed_size_kb(install_dir: &Path, executable_path: &Path) -> u64 {
    let mut total = executable_path.metadata().map(|m| m.len()).unwrap_or(0);
    for name in ["office-cli.exe", "calc-cli.exe", "office-cli", "calc-cli"] {
        let path = install_dir.join(name);
        if path.is_file() {
            total = total.saturating_add(path.metadata().map(|m| m.len()).unwrap_or(0));
        }
    }
    #[cfg(feature = "codex-harness")]
    {
        let harness = install_dir.join(cnx_runtime::BUNDLED_HARNESS_ARCHIVE_NAME);
        if harness.is_file() {
            total = total.saturating_add(harness.metadata().map(|m| m.len()).unwrap_or(0));
        }
    }
    let model = install_dir.join("models").join(WHISPER_MODEL_NAME);
    if model.is_file() {
        total = total.saturating_add(model.metadata().map(|m| m.len()).unwrap_or(0));
    }
    let coreutils_exe = install_dir
        .join(windows_tools::COREUTILS_DIR_NAME)
        .join(windows_tools::COREUTILS_EXE_NAME);
    if coreutils_exe.is_file() {
        total = total.saturating_add(coreutils_exe.metadata().map(|m| m.len()).unwrap_or(0));
    }
    total = total.saturating_add(directory_size_bytes(&install_dir.join(WHISPER_DIR_NAME)));
    total.div_ceil(1024)
}

fn directory_size_bytes(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| {
            let path = entry.path();
            if path.is_dir() {
                directory_size_bytes(&path)
            } else {
                path.metadata().map(|m| m.len()).unwrap_or(0)
            }
        })
        .sum()
}

#[cfg(windows)]
pub fn register_agentconfig_protocol() -> Result<()> {
    windows::register_windows_agentconfig_protocol(&std::env::current_exe()?)
}

fn attach_console_if_windows() {
    #[cfg(windows)]
    windows::attach_parent_console();
}

/// Handle explicit CLI flags (`--install`, `--uninstall`, `--portable`, `--install-status`, `--help`).
/// Returns `Ok(true)` if handled and the process should exit; `Ok(false)` to continue GUI launch.
pub fn handle_cli_args() -> Result<bool> {
    let args: Vec<String> = std::env::args().collect();
    handle_cli_args_with(&args)
}

fn handle_cli_args_with(args: &[String]) -> Result<bool> {
    if args.len() < 2 {
        return Ok(false);
    }

    match args[1].as_str() {
        "--install" | "-i" | "/install" => {
            attach_console_if_windows();
            let create_desktop = !args[2..].iter().any(|a| a == "--no-desktop");
            install(create_desktop)?;
            #[cfg(windows)]
            if args[2..].iter().any(|a| a == "--register-agentconfig") {
                windows::register_windows_agentconfig_protocol(
                    &InstallInfo::new()?.executable_path,
                )?;
            }
            Ok(true)
        }
        "--register-agentconfig" => {
            attach_console_if_windows();
            #[cfg(windows)]
            {
                register_agentconfig_protocol()?;
                Ok(true)
            }
            #[cfg(not(windows))]
            anyhow::bail!("Use the app's AgentConfig settings to register links on this platform")
        }
        "--uninstall" | "-u" | "/uninstall" => {
            attach_console_if_windows();
            uninstall()?;
            Ok(true)
        }
        "--portable" | "-p" => Ok(false),
        "--write-ide-context" => {
            attach_console_if_windows();
            cnx_runtime::write_ide_context_from_args(&args[2..])?;
            Ok(true)
        }
        "--run-due-automations" => {
            attach_console_if_windows();
            let dry_run = args[2..].iter().any(|a| a == "--dry-run");
            let count = crate::shared_desktop_runtime()
                .block_on(crate::desktop_state::run_due_scheduled_automations_headless(dry_run))?;
            println!("Executed {count} due background automation(s).");
            Ok(true)
        }
        #[cfg(target_os = "linux")]
        "--linux-tray-helper" => {
            crate::linux_tray::run_linux_tray_daemon()?;
            Ok(true)
        }
        #[cfg(target_os = "windows")]
        "--windows-tray-helper" => {
            crate::windows_tray::run_windows_tray_daemon()?;
            Ok(true)
        }
        "--install-status" => {
            attach_console_if_windows();
            print_status()?;
            Ok(true)
        }
        "--debug-info" | "--diagnostics" => {
            attach_console_if_windows();
            let workspace = std::env::current_dir().ok();
            let report = crate::diagnostics::collect_debug_info(
                workspace.as_deref(),
                "",
                None,
                None,
                crate::diagnostics::performance_hud_visible(false),
            );
            println!("{report}");
            Ok(true)
        }
        "--help" | "-h" | "/?" => {
            attach_console_if_windows();
            print_help();
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn print_help() {
    let app_name = InstallInfo::new()
        .map(|info| info.app_name)
        .unwrap_or_else(|_| cnx_runtime::identity::DEFAULT_BRAND_NAME.to_string());
    println!("{}", app_display_subtitle(&app_name));
    println!();
    println!("Usage:");
    println!("  codex-native [WORKSPACE_DIR] [OPTIONS]");
    println!();
    println!("Options:");
    println!("  --prompt, -m <TEXT>    Send prompt directly to the running/new window");
    println!(
        "  --install, -i          Perform Windows self-installation (copy exe, shortcuts, PATH)"
    );
    println!("  --no-desktop           When installing, do not create a Desktop shortcut");
    println!(
        "  --register-agentconfig Register this executable for AgentConfig links (Windows; opt-in)"
    );
    println!("  --uninstall, -u        Cleanly uninstall {app_name} from Windows");
    println!("  --portable, -p         Run in portable mode");
    println!("  --install-status       Show current installation status");
    println!("  --debug-info           Print redacted app, renderer, display, and log diagnostics");
    println!("  --help, -h             Show this help message");
}

fn print_status() -> Result<()> {
    let info = InstallInfo::new()?;
    println!("{} Installation Status:", info.app_name);
    println!("  Target Directory:  {}", info.install_dir.display());
    println!("  Executable Path:   {}", info.executable_path.display());
    println!(
        "  Installed:         {}",
        if info.executable_path.exists() {
            "YES"
        } else {
            "NO"
        }
    );
    println!(
        "  Running Installed: {}",
        if is_running_installed() { "YES" } else { "NO" }
    );
    if let Some(desktop) = &info.desktop_shortcut {
        println!(
            "  Desktop Shortcut:  {} ({})",
            desktop.display(),
            if desktop.exists() { "Found" } else { "None" }
        );
    }
    if let Some(start) = &info.start_menu_shortcut {
        println!(
            "  Start Menu:        {} ({})",
            start.display(),
            if start.exists() { "Found" } else { "None" }
        );
    }
    println!(
        "  Coreutils:         {}",
        windows_tools::detect_coreutils_status(&info.install_dir)
            .status_summary(crate::i18n::Language::English)
    );
    println!(
        "  Agent Shell:       {}",
        windows_tools::agent_shell_runtime_summary(crate::i18n::Language::English)
    );
    Ok(())
}

fn copy_file_with_lock_hint(source: &Path, destination: &Path) -> Result<()> {
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("创建目录失败: {}", parent.display()))?;
    }
    if let Err(err) = std::fs::copy(source, destination) {
        let locked_hint = if err.kind() == std::io::ErrorKind::PermissionDenied
            || err.raw_os_error() == Some(32)
        {
            "（目标文件可能正在被运行中的 Codex Native 占用，请关闭主程序窗口后重试）"
        } else {
            ""
        };
        return Err(err)
            .with_context(|| format!("复制文件到 {} 失败{locked_hint}", destination.display()));
    }
    Ok(())
}

/// Perform Windows Self-Installation (copies binaries, companions, shortcuts, PATH, uninstall entry).
pub fn install(create_desktop: bool) -> Result<()> {
    let current_exe = std::env::current_exe().context("Failed to get current executable path")?;
    let info = InstallInfo::new()?;

    println!("========================================================");
    println!("  {} - Windows Setup", app_display_subtitle(&info.app_name));
    println!("========================================================");
    println!("目标安装目录: {}", info.install_dir.display());

    let copied = install_from_exe_to_dir(&current_exe, &info.install_dir)?;

    #[cfg(windows)]
    {
        let shortcut_desc = app_display_subtitle(&info.app_name);
        if let Some(start_menu) = &info.start_menu_shortcut {
            if let Some(parent) = start_menu.parent() {
                std::fs::create_dir_all(parent).context("创建快捷方式目录失败")?;
            }
            println!("正在创建开始菜单快捷方式: {}", start_menu.display());
            windows::create_windows_shortcut(
                &info.executable_path,
                start_menu,
                &info.install_dir,
                &shortcut_desc,
            )?;
        }

        if create_desktop {
            if let Some(desktop) = &info.desktop_shortcut {
                println!("正在创建桌面快捷方式: {}", desktop.display());
                windows::create_windows_shortcut(
                    &info.executable_path,
                    desktop,
                    &info.install_dir,
                    &shortcut_desc,
                )?;
            }
        }

        println!("正在配置用户环境变量 PATH...");
        windows::add_to_windows_path(&info.install_dir)?;
        let bundled_coreutils_bin = info
            .install_dir
            .join(windows_tools::COREUTILS_DIR_NAME)
            .join(windows_tools::COREUTILS_BIN_DIR);
        // Bundled coreutils are injected into the Agent Shell process PATH at runtime;
        // do not persistently modify the user's HKCU\Environment\Path unless explicitly
        // requested. Remove any legacy entry left by older installers.
        let opt_in_coreutils_path = std::env::var("CNX_INSTALL_COREUTILS_USER_PATH")
            .map(|v| {
                let v = v.trim().to_ascii_lowercase();
                !v.is_empty() && v != "0" && v != "false"
            })
            .unwrap_or(false);
        if bundled_coreutils_bin.is_dir()
            && !windows_tools::is_system_coreutils_installed()
            && opt_in_coreutils_path
        {
            windows::add_to_windows_path(&bundled_coreutils_bin)?;
        } else {
            let _ = windows::remove_from_windows_path(&bundled_coreutils_bin);
        }

        println!("正在向 Windows 注册表注册卸载项...");
        windows::register_windows_uninstall(&info)?;
    }

    #[cfg(not(windows))]
    let _ = create_desktop;

    println!("========================================================");
    println!("✓ {} 安装成功完成！", info.app_name);
    if !copied.is_empty() {
        println!("· 配套组件: {}", copied.join(", "));
    }
    println!(
        "· 可通过桌面图标、开始菜单或在终端输入 `{}` 直接启动。",
        info.executable_name.trim_end_matches(".exe")
    );
    let coreutils_status = windows_tools::detect_coreutils_status(&info.install_dir);
    println!(
        "· Coreutils: {}",
        coreutils_status.status_summary(crate::i18n::Language::Chinese)
    );
    println!(
        "· Agent Shell: {}",
        windows_tools::agent_shell_runtime_summary(crate::i18n::Language::Chinese)
    );
    println!("========================================================");
    Ok(())
}

fn copy_install_payload_to_dir(
    source_exe: &Path,
    install_dir: &Path,
) -> Result<(InstallInfo, Vec<String>)> {
    let info = InstallInfo::with_install_dir(install_dir.to_path_buf())?;
    std::fs::create_dir_all(&info.install_dir)
        .with_context(|| format!("创建目标目录失败: {}", info.install_dir.display()))?;

    if !paths_equal(source_exe, &info.executable_path) {
        println!("正在复制主程序到安装目录...");
        copy_file_with_lock_hint(source_exe, &info.executable_path)?;
    }

    let mut copied_companions = Vec::new();
    for companion in detect_companion_files(source_exe) {
        let dest = info.install_dir.join(&companion.relative_dest);
        if !paths_equal(&companion.source, &dest) {
            copy_file_with_lock_hint(&companion.source, &dest)?;
        }
        if companion.label == "Coreutils" {
            if let (Some(src_dir), Some(dst_dir)) = (companion.source.parent(), dest.parent()) {
                for doc in ["LICENSE", "NOTICE.md"] {
                    let src_doc = src_dir.join(doc);
                    let dst_doc = dst_dir.join(doc);
                    if src_doc.is_file() && !paths_equal(&src_doc, &dst_doc) {
                        copy_file_with_lock_hint(&src_doc, &dst_doc)?;
                    }
                }
            }
        }
        if companion.label == "Whisper CLI" {
            if let (Some(src_dir), Some(dst_dir)) = (companion.source.parent(), dest.parent()) {
                if let Ok(entries) = std::fs::read_dir(src_dir) {
                    for entry in entries.flatten() {
                        let src_path = entry.path();
                        if !src_path.is_file() {
                            continue;
                        }
                        let file_name = entry.file_name();
                        let lower = file_name.to_string_lossy().to_ascii_lowercase();
                        if lower.ends_with(".dll")
                            || lower.starts_with("license")
                            || lower.starts_with("notice")
                        {
                            let dst_path = dst_dir.join(&file_name);
                            if !paths_equal(&src_path, &dst_path) {
                                copy_file_with_lock_hint(&src_path, &dst_path)?;
                            }
                        }
                    }
                }
            }
        }
        copied_companions.push(companion.label.to_string());
    }

    Ok((info, copied_companions))
}

fn install_from_exe_to_dir(source_exe: &Path, install_dir: &Path) -> Result<Vec<String>> {
    #[cfg_attr(not(windows), allow(unused_variables))]
    let (info, copied_companions) = copy_install_payload_to_dir(source_exe, install_dir)?;

    #[cfg(windows)]
    {
        if info
            .install_dir
            .join(windows_tools::COREUTILS_DIR_NAME)
            .join(windows_tools::COREUTILS_EXE_NAME)
            .is_file()
        {
            windows::setup_bundled_coreutils(&info.install_dir)?;
        }
        // Ensure the installation tree carries Medium Integrity (OI)(CI)M so upgrades into
        // previously polluted directories never cause Windows MIC to launch the app at Low IL.
        let _ = cnx_protocol::paths::ensure_windows_medium_integrity_tree(&info.install_dir);
    }

    Ok(copied_companions)
}

/// Removes the legacy persistent `coreutils\bin` entry from `HKCU\Environment\Path`.
/// Returns `true` when a Windows PATH mutation was attempted.
pub fn remove_bundled_coreutils_from_user_path() -> Result<bool> {
    #[cfg(windows)]
    {
        let info = InstallInfo::new()?;
        let bundled_coreutils_bin = info
            .install_dir
            .join(windows_tools::COREUTILS_DIR_NAME)
            .join(windows_tools::COREUTILS_BIN_DIR);
        windows::remove_from_windows_path(&bundled_coreutils_bin)?;
        Ok(true)
    }
    #[cfg(not(windows))]
    {
        Ok(false)
    }
}

/// Perform Clean Uninstallation.
pub fn uninstall() -> Result<()> {
    let info = InstallInfo::new()?;

    println!("========================================================");
    println!("  {} - Windows Clean Uninstall", info.app_name);
    println!("========================================================");

    #[cfg(windows)]
    {
        if let Some(desktop) = &info.desktop_shortcut {
            if desktop.exists() {
                println!("正在删除桌面快捷方式...");
                std::fs::remove_file(desktop).context("删除桌面快捷方式失败")?;
            }
        }

        if let Some(start_menu) = &info.start_menu_shortcut {
            if start_menu.exists() {
                println!("正在删除开始菜单快捷方式...");
                std::fs::remove_file(start_menu).context("删除开始菜单快捷方式失败")?;
            }
        }

        println!("正在从 PATH 移除 {} 路径...", info.app_name);
        windows::remove_from_windows_path(&info.install_dir)?;
        let bundled_coreutils_bin = info
            .install_dir
            .join(windows_tools::COREUTILS_DIR_NAME)
            .join(windows_tools::COREUTILS_BIN_DIR);
        windows::remove_from_windows_path(&bundled_coreutils_bin)?;

        println!("正在注销 Windows 卸载项...");
        windows::unregister_windows_uninstall(&info.app_name)?;
        windows::unregister_windows_agentconfig_protocol(&info.executable_path)?;

        println!("正在清理程序文件与目录...");
        windows::schedule_self_delete(&info.install_dir, &info.executable_name)?;
        println!("✓ 系统集成已移除；程序文件删除任务已启动，退出后完成。");
    }

    #[cfg(not(windows))]
    {
        if info.executable_path.exists() {
            std::fs::remove_file(&info.executable_path).context("删除安装文件失败")?;
        }
        println!("✓ {} 安装副本已移除。", info.app_name);
    }

    Ok(())
}

/// Cleans obsolete hidden artifact directories (`.dsh-acl-recovery`, `.ocr-pages`) from a workspace root.
pub fn clean_legacy_workspace_hidden_dirs(workspace_dir: &Path) -> Vec<String> {
    let mut cleaned = Vec::new();
    let mut roots = vec![workspace_dir.to_path_buf()];
    if let Some(parent) = workspace_dir.parent() {
        roots.push(parent.to_path_buf());
    }
    for root in roots {
        for legacy_name in [".dsh-acl-recovery", ".ocr-pages"] {
            let candidate = root.join(legacy_name);
            if candidate.is_dir() && std::fs::remove_dir_all(&candidate).is_ok() {
                cleaned.push(candidate.display().to_string());
            }
        }
    }
    cleaned
}

/// Repairs Start Menu and Desktop shortcuts pointing directly to `current_exe()`, removes dead
/// legacy `Anyong DSH.lnk` shortcuts, cleans orphaned Inno Setup `unins000.*` files in portable
/// directories without a matching Uninstall registry key, and updates HKCU Uninstall registration.
pub fn repair_shortcuts_for_current_exe(chinese: bool) -> Result<String> {
    let current_exe = std::env::current_exe().context("Failed to locate current executable")?;
    let exe_dir = current_exe
        .parent()
        .map(Path::to_path_buf)
        .context("Failed to locate executable parent directory")?;
    let info = InstallInfo::with_install_dir(exe_dir.clone())?;

    #[cfg(windows)]
    {
        let mut search_dirs = Vec::new();
        if let Some(ref sm) = info.start_menu_shortcut {
            if let Some(p) = sm.parent() {
                search_dirs.push(p.to_path_buf());
            }
        }
        if let Some(ref dt) = info.desktop_shortcut {
            if let Some(p) = dt.parent() {
                search_dirs.push(p.to_path_buf());
            }
        }
        let removed_dead =
            windows::cleanup_dead_legacy_brand_shortcuts(&search_dirs, &info.app_name);

        let desc = app_display_subtitle(&info.app_name);
        if let Some(ref sm) = info.start_menu_shortcut {
            windows::create_windows_shortcut(&current_exe, sm, &exe_dir, &desc)?;
        }
        if let Some(ref dt) = info.desktop_shortcut {
            windows::create_windows_shortcut(&current_exe, dt, &exe_dir, &desc)?;
        }

        // Remove orphaned Inno Setup unins000.* remnants when no HKCU Inno Uninstall entry points here.
        let registered = windows::read_registered_install_dir(&info.app_name);
        let mut cleaned_orphan_unins = false;
        let orphan_unins = exe_dir.join("unins000.exe");
        if orphan_unins.is_file() && registered.as_deref() != Some(exe_dir.as_path()) {
            for fname in ["unins000.exe", "unins000.dat", "unins000.msg"] {
                let p = exe_dir.join(fname);
                if p.is_file() {
                    let _ = std::fs::remove_file(&p);
                    cleaned_orphan_unins = true;
                }
            }
        }

        // Register/update HKCU Uninstall entry pointing to `"<current_exe>" --uninstall` so
        // Windows Settings -> Apps always has a consistent entry matching the active installation.
        let mut active_info = info.clone();
        active_info.executable_path = current_exe.clone();
        let _ = windows::register_windows_uninstall(&active_info);

        let summary = if chinese {
            let mut parts =
                vec!["已修复开始菜单与桌面快捷方式，并同步系统应用卸载入口".to_string()];
            if !removed_dead.is_empty() {
                parts.push(format!("已清理 {} 个失效旧快捷方式", removed_dead.len()));
            }
            if cleaned_orphan_unins {
                parts.push("已清理残留 unins000 安装器文件".to_string());
            }
            parts.join("；")
        } else {
            format!(
                "Verified Start Menu & Desktop shortcuts (removed {} dead shortcut(s), orphan_unins_cleaned={cleaned_orphan_unins}).",
                removed_dead.len()
            )
        };
        Ok(summary)
    }

    #[cfg(not(windows))]
    {
        let _ = info;
        Ok(if chinese {
            "当前平台快捷方式与入口正常。".to_string()
        } else {
            "Shortcuts verified for current platform.".to_string()
        })
    }
}

/// Runs a lightweight non-blocking background check on Windows startup to purge dead legacy
/// `Anyong DSH.lnk` shortcuts and backfill a valid Start Menu `.lnk` for `current_exe()`.
pub fn spawn_background_windows_shortcut_hygiene() {
    #[cfg(windows)]
    {
        std::thread::spawn(|| {
            let Ok(current_exe) = std::env::current_exe() else {
                return;
            };
            let Some(exe_dir) = current_exe.parent().map(Path::to_path_buf) else {
                return;
            };
            let Ok(info) = InstallInfo::with_install_dir(exe_dir.clone()) else {
                return;
            };
            let mut dirs = Vec::new();
            if let Some(ref sm) = info.start_menu_shortcut {
                if let Some(p) = sm.parent() {
                    dirs.push(p.to_path_buf());
                }
            }
            if let Some(ref dt) = info.desktop_shortcut {
                if let Some(p) = dt.parent() {
                    dirs.push(p.to_path_buf());
                }
            }
            let removed = windows::cleanup_dead_legacy_brand_shortcuts(&dirs, &info.app_name);
            if let Some(ref sm) = info.start_menu_shortcut {
                let needs_start_menu = !sm.is_file() || !removed.is_empty();
                if needs_start_menu {
                    let desc = app_display_subtitle(&info.app_name);
                    let _ = windows::create_windows_shortcut(&current_exe, sm, &exe_dir, &desc);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{
        app_display_subtitle, app_tagline, copy_install_payload_to_dir, handle_cli_args_with,
        install_from_exe_to_dir, safe_install_app_name, InstallInfo, WHISPER_DIR_NAME,
        WHISPER_MODEL_NAME,
    };

    #[test]
    fn install_info_uses_configured_executable_name() {
        let info = InstallInfo::new().unwrap();
        let base = cnx_runtime::AppIdentity::executable_name();
        let expected = if cfg!(windows) {
            format!("{base}.exe")
        } else {
            base
        };
        assert_eq!(info.executable_name, expected);
        assert!(info.executable_path.ends_with(&expected));
    }

    #[test]
    fn safe_install_app_name_sanitizes_path_separators() {
        assert_eq!(safe_install_app_name("Codex Native"), "Codex Native");
        assert_eq!(safe_install_app_name("Example/Labs:AI"), "Example-Labs-AI");
        assert_eq!(safe_install_app_name(" .. "), "Codex Native");
    }

    #[test]
    fn app_display_subtitle_avoids_duplicating_native() {
        assert_eq!(app_tagline("Codex Native"), "AI Coding Assistant");
        assert_eq!(
            app_display_subtitle("Codex Native"),
            "Codex Native AI Coding Assistant"
        );
        assert_eq!(app_tagline("Example App"), "Native AI Coding Assistant");
        assert_eq!(
            app_display_subtitle("Example App"),
            "Example App Native AI Coding Assistant"
        );
    }

    #[test]
    fn cli_args_bare_launch_does_not_auto_install() {
        let args = vec!["codex-native.exe".to_string()];
        assert!(!handle_cli_args_with(&args).unwrap());
        let portable = vec!["codex-native.exe".to_string(), "--portable".to_string()];
        assert!(!handle_cli_args_with(&portable).unwrap());
        let deep_link = vec![
            "codex-native.exe".to_string(),
            "agentconfig://import?v=1".to_string(),
        ];
        assert!(!handle_cli_args_with(&deep_link).unwrap());
    }

    #[test]
    fn install_from_exe_copies_main_binary_and_companions() {
        let temp = tempfile::tempdir().unwrap();
        let source_dir = temp.path().join("bundle");
        let target_dir = temp.path().join("installed");
        std::fs::create_dir_all(source_dir.join("models")).unwrap();

        let exe_name = if cfg!(windows) {
            "codex-native.exe"
        } else {
            "codex-native"
        };
        let office_name = if cfg!(windows) {
            "office-cli.exe"
        } else {
            "office-cli"
        };
        let calc_name = if cfg!(windows) {
            "calc-cli.exe"
        } else {
            "calc-cli"
        };

        let source_exe = source_dir.join(exe_name);
        std::fs::write(&source_exe, b"main-binary").unwrap();
        std::fs::write(source_dir.join(office_name), b"office-bin").unwrap();
        std::fs::write(source_dir.join(calc_name), b"calc-bin").unwrap();
        std::fs::write(
            source_dir.join("models").join(WHISPER_MODEL_NAME),
            b"whisper-model",
        )
        .unwrap();

        let copied = install_from_exe_to_dir(&source_exe, &target_dir).unwrap();
        let installed_name = super::platform_executable_name();

        assert_eq!(
            std::fs::read(target_dir.join(installed_name)).unwrap(),
            b"main-binary"
        );
        assert_eq!(
            std::fs::read(target_dir.join(office_name)).unwrap(),
            b"office-bin"
        );
        assert_eq!(
            std::fs::read(target_dir.join(calc_name)).unwrap(),
            b"calc-bin"
        );
        assert_eq!(
            std::fs::read(target_dir.join("models").join(WHISPER_MODEL_NAME)).unwrap(),
            b"whisper-model"
        );
        assert_eq!(copied, vec!["office-cli", "calc-cli", "Whisper"]);
    }

    #[cfg(feature = "codex-harness")]
    #[test]
    fn install_from_exe_copies_bundled_codex_harness_archive() {
        let temp = tempfile::tempdir().unwrap();
        let source_dir = temp.path().join("bundle");
        let target_dir = temp.path().join("installed");
        std::fs::create_dir_all(&source_dir).unwrap();
        let exe_name = if cfg!(windows) {
            "codex-native.exe"
        } else {
            "codex-native"
        };
        let source_exe = source_dir.join(exe_name);
        std::fs::write(&source_exe, b"main-binary").unwrap();
        std::fs::write(
            source_dir.join(cnx_runtime::BUNDLED_HARNESS_ARCHIVE_NAME),
            b"zstd-harness",
        )
        .unwrap();

        let (_, copied) = copy_install_payload_to_dir(&source_exe, &target_dir).unwrap();
        assert_eq!(copied, vec!["codex-harness"]);
        assert_eq!(
            std::fs::read(target_dir.join(cnx_runtime::BUNDLED_HARNESS_ARCHIVE_NAME)).unwrap(),
            b"zstd-harness"
        );
    }

    #[test]
    fn install_from_exe_detects_and_copies_bundled_whisper_cli_and_dlls() {
        let temp = tempfile::tempdir().unwrap();
        let source_dir = temp.path().join("bundle");
        let target_dir = temp.path().join("installed");
        let source_whisper = source_dir.join(WHISPER_DIR_NAME);
        std::fs::create_dir_all(&source_whisper).unwrap();

        let exe_name = if cfg!(windows) {
            "codex-native.exe"
        } else {
            "codex-native"
        };
        let whisper_cli_name = if cfg!(windows) {
            "whisper-cli.exe"
        } else {
            "whisper-cli"
        };
        let source_exe = source_dir.join(exe_name);
        std::fs::write(&source_exe, b"main-binary").unwrap();
        std::fs::write(source_whisper.join(whisper_cli_name), b"whisper-cli-bin").unwrap();
        std::fs::write(source_whisper.join("whisper.dll"), b"whisper-dll").unwrap();
        std::fs::write(source_whisper.join("ggml-cpu.dll"), b"ggml-cpu-dll").unwrap();
        std::fs::write(source_whisper.join("LICENSE"), b"whisper-license").unwrap();
        std::fs::write(source_whisper.join("NOTICE.md"), b"whisper-notice").unwrap();
        std::fs::write(source_whisper.join("unrelated.txt"), b"ignored").unwrap();

        let (_, copied) = copy_install_payload_to_dir(&source_exe, &target_dir).unwrap();
        assert!(copied.contains(&"Whisper CLI".to_string()));
        let installed_whisper = target_dir.join(WHISPER_DIR_NAME);
        assert_eq!(
            std::fs::read(installed_whisper.join(whisper_cli_name)).unwrap(),
            b"whisper-cli-bin"
        );
        assert_eq!(
            std::fs::read(installed_whisper.join("whisper.dll")).unwrap(),
            b"whisper-dll"
        );
        assert_eq!(
            std::fs::read(installed_whisper.join("ggml-cpu.dll")).unwrap(),
            b"ggml-cpu-dll"
        );
        assert_eq!(
            std::fs::read(installed_whisper.join("LICENSE")).unwrap(),
            b"whisper-license"
        );
        assert_eq!(
            std::fs::read(installed_whisper.join("NOTICE.md")).unwrap(),
            b"whisper-notice"
        );
        assert!(!installed_whisper.join("unrelated.txt").exists());
    }

    #[test]
    fn install_from_exe_detects_and_copies_bundled_coreutils_and_licenses() {
        let temp = tempfile::tempdir().unwrap();
        let source_dir = temp.path().join("bundle");
        let target_dir = temp.path().join("installed");
        let source_coreutils = source_dir.join("coreutils");
        std::fs::create_dir_all(&source_coreutils).unwrap();

        let exe_name = if cfg!(windows) {
            "codex-native.exe"
        } else {
            "codex-native"
        };
        let source_exe = source_dir.join(exe_name);
        std::fs::write(&source_exe, b"main-binary").unwrap();
        std::fs::write(source_coreutils.join("coreutils.exe"), b"coreutils-bin").unwrap();
        std::fs::write(source_coreutils.join("LICENSE"), b"mit-license").unwrap();
        std::fs::write(source_coreutils.join("NOTICE.md"), b"notice-text").unwrap();

        let (_, copied) = copy_install_payload_to_dir(&source_exe, &target_dir).unwrap();
        assert_eq!(copied, vec!["Coreutils"]);
        assert_eq!(
            std::fs::read(target_dir.join("coreutils/coreutils.exe")).unwrap(),
            b"coreutils-bin"
        );
        assert_eq!(
            std::fs::read(target_dir.join("coreutils/LICENSE")).unwrap(),
            b"mit-license"
        );
        assert_eq!(
            std::fs::read(target_dir.join("coreutils/NOTICE.md")).unwrap(),
            b"notice-text"
        );
    }
}
