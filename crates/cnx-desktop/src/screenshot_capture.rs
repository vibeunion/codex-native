//! Cross-platform region & foreground window capture (macOS, Windows, Linux)
//! paired with active window metadata and bounded Accessibility UI text extraction.

use anyhow::{Context, Result};
use base64::Engine as _;
use cnx_runtime::tools::image_utils::{
    process_encoded_image, DEFAULT_JPEG_QUALITY, DEFAULT_MAX_IMAGE_EDGE,
};
use cnx_runtime::ImageAttachment;

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const MAX_ACCESSIBLE_WINDOW_TEXT_BYTES: usize = 8 * 1024;

/// Captured application window screenshot paired with active app/window metadata
/// and bounded visible/accessibility text extracted from the target window.
#[derive(Clone, Debug)]
pub struct WindowAppshot {
    pub image: ImageAttachment,
    pub app_name: Option<String>,
    pub window_title: Option<String>,
    pub accessible_text: Option<String>,
}

impl WindowAppshot {
    pub fn context_badge(&self) -> Option<String> {
        let app = self
            .app_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let title = self
            .window_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match (app, title) {
            (Some(a), Some(t)) if a != t => Some(format!("[Appshot: {a} — {t}]")),
            (Some(a), _) => Some(format!("[Appshot: {a}]")),
            (None, Some(t)) => Some(format!("[Appshot: {t}]")),
            (None, None) => None,
        }
    }
}

/// Normalizes, deduplicates consecutive lines, and bounds extracted window accessibility text to 8 KiB.
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub fn sanitize_accessible_window_text(raw: &str) -> Option<String> {
    let mut lines: Vec<&str> = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if lines.last().copied() != Some(trimmed) {
            lines.push(trimmed);
        }
    }
    if lines.is_empty() {
        return None;
    }
    let joined = lines.join("\n");
    if joined.len() <= MAX_ACCESSIBLE_WINDOW_TEXT_BYTES {
        return Some(joined);
    }
    let mut cut = MAX_ACCESSIBLE_WINDOW_TEXT_BYTES;
    while cut > 0 && !joined.is_char_boundary(cut) {
        cut -= 1;
    }
    Some(joined[..cut].trim_end().to_string())
}

/// Encodes raw PNG/JPEG screenshot bytes into a bounded, model-ready `ImageAttachment`.
pub fn encode_screenshot_bytes(raw: &[u8]) -> Result<ImageAttachment> {
    let processed =
        process_encoded_image(raw, "jpeg", DEFAULT_MAX_IMAGE_EDGE, DEFAULT_JPEG_QUALITY)
            .context("Failed to process captured screenshot")?;
    Ok(ImageAttachment {
        mime_type: processed.mime_type,
        data_base64: base64::engine::general_purpose::STANDARD.encode(&processed.bytes),
        width: Some(processed.width),
        height: Some(processed.height),
    })
}

struct SnipDirGuard(std::path::PathBuf);

impl Drop for SnipDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn read_capture_bytes_bounded(path: &std::path::Path, max_bytes: usize) -> Result<Vec<u8>> {
    use std::io::Read as _;
    let file =
        std::fs::File::open(path).with_context(|| format!("Failed to open {}", path.display()))?;
    let mut buf = Vec::new();
    file.take((max_bytes.saturating_add(1)) as u64)
        .read_to_end(&mut buf)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    anyhow::ensure!(
        buf.len() <= max_bytes,
        "Captured image exceeds maximum size ({max_bytes} bytes)"
    );
    Ok(buf)
}

#[cfg(target_os = "macos")]
fn probe_frontmost_macos_window_meta_and_text() -> (Option<String>, Option<String>, Option<String>)
{
    let script = concat!(
        "tell application \"System Events\"\n",
        "  set frontProc to first application process whose frontmost is true\n",
        "  set appName to name of frontProc\n",
        "  set winTitle to \"\"\n",
        "  set axDump to \"\"\n",
        "  try\n",
        "    set frontWin to front window of frontProc\n",
        "    set winTitle to name of frontWin\n",
        "    set staticList to value of every static text of frontWin\n",
        "    repeat with itemVal in staticList\n",
        "      if itemVal is not missing value then\n",
        "        set axDump to axDump & (itemVal as text) & \"\\n\"\n",
        "      end if\n",
        "    end repeat\n",
        "  end try\n",
        "  return appName & \"\\n\" & winTitle & \"\\n---AX---\\n\" & axDump\n",
        "end tell"
    );
    let mut cmd = std::process::Command::new("osascript");
    cmd.arg("-e").arg(script);
    let Ok(out) = crate::file_browser::run_std_command_bounded(
        &mut cmd,
        "osascript",
        std::time::Duration::from_secs(2),
        24 * 1024,
    ) else {
        return (None, None, None);
    };
    if !out.status.success() {
        return (None, None, None);
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let (head, ax_raw) = text.split_once("\n---AX---\n").unwrap_or((&text, ""));
    let mut lines = head.lines();
    let app = lines
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("screencaptureui"))
        .map(str::to_string);
    let win = lines
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let accessible_text = sanitize_accessible_window_text(ax_raw);
    (app, win, accessible_text)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn parse_windows_appshot_stdout(bytes: &[u8]) -> (Option<String>, Option<String>, Option<String>) {
    let stdout = cnx_runtime::decode_process_output(bytes);
    let (head, ax_raw) = stdout
        .split_once("---AX---")
        .unwrap_or((stdout.as_str(), ""));
    let mut lines = head.lines();
    let app = lines
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let win = lines
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let accessible_text = sanitize_accessible_window_text(ax_raw);
    (app, win, accessible_text)
}

#[cfg(target_os = "windows")]
fn capture_windows_foreground_window_to_file(
    dst_png: &std::path::Path,
) -> Result<(Option<String>, Option<String>, Option<String>)> {
    capture_windows_window_to_file_inner(dst_png, false)
}

#[cfg(target_os = "windows")]
fn capture_windows_window_to_file_inner(
    dst_png: &std::path::Path,
    wait_for_click: bool,
) -> Result<(Option<String>, Option<String>, Option<String>)> {
    let dst_escaped = dst_png.to_string_lossy().replace('\'', "''");
    let wait_flag = if wait_for_click { "$true" } else { "$false" };
    let ps_script = format!(
        r#"
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$OutputEncoding = [System.Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
try {{ Add-Type -AssemblyName UIAutomationClient -ErrorAction SilentlyContinue }} catch {{}}
Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public class WinCapNative {{
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT {{ public int Left; public int Top; public int Right; public int Bottom; }}
    [StructLayout(LayoutKind.Sequential)]
    public struct POINT {{ public int X; public int Y; }}
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT pt);
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT pt);
    [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr hWnd, uint gaFlags);
    [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int vKey);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr hWnd, StringBuilder text, int count);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);
}}
"@
$hwnd = [IntPtr]::Zero
if ({wait_flag}) {{
    for ($r = 0; $r -lt 60; $r++) {{
        if (([WinCapNative]::GetAsyncKeyState(0x01) -band 0x8000) -eq 0) {{ break }}
        Start-Sleep -Milliseconds 25
    }}
    $clicked = $false
    for ($t = 0; $t -lt 1200; $t++) {{
        if (([WinCapNative]::GetAsyncKeyState(0x1B) -band 0x8000) -ne 0) {{ exit 2 }}
        if (([WinCapNative]::GetAsyncKeyState(0x01) -band 0x8000) -ne 0) {{
            $pt = New-Object WinCapNative+POINT
            if ([WinCapNative]::GetCursorPos([ref]$pt)) {{
                $hit = [WinCapNative]::WindowFromPoint($pt)
                if ($hit -ne [IntPtr]::Zero) {{
                    $rootWin = [WinCapNative]::GetAncestor($hit, 2)
                    if ($rootWin -ne [IntPtr]::Zero) {{ $hwnd = $rootWin }} else {{ $hwnd = $hit }}
                }}
            }}
            $clicked = $true
            break
        }}
        Start-Sleep -Milliseconds 25
    }}
    if (-not $clicked) {{ exit 2 }}
}}
if ($hwnd -eq [IntPtr]::Zero) {{ $hwnd = [WinCapNative]::GetForegroundWindow() }}
$rect = New-Object WinCapNative+RECT
if ($hwnd -ne [IntPtr]::Zero -and [WinCapNative]::GetWindowRect($hwnd, [ref]$rect)) {{
    $w = [Math]::Max(1, $rect.Right - $rect.Left)
    $h = [Math]::Max(1, $rect.Bottom - $rect.Top)
    $bmp = New-Object System.Drawing.Bitmap($w, $h)
    $gfx = [System.Drawing.Graphics]::FromImage($bmp)
    $gfx.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bmp.Size)
    $bmp.Save('{dst_escaped}', [System.Drawing.Imaging.ImageFormat]::Png)
    $gfx.Dispose()
    $bmp.Dispose()
}} else {{
    $bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap($bounds.Width, $bounds.Height)
    $gfx = [System.Drawing.Graphics]::FromImage($bmp)
    $gfx.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
    $bmp.Save('{dst_escaped}', [System.Drawing.Imaging.ImageFormat]::Png)
    $gfx.Dispose()
    $bmp.Dispose()
}}
$sb = New-Object System.Text.StringBuilder 512
[void][WinCapNative]::GetWindowText($hwnd, $sb, $sb.Capacity)
$title = $sb.ToString()
$pidOut = [uint32]0
[void][WinCapNative]::GetWindowThreadProcessId($hwnd, [ref]$pidOut)
$procName = ""
try {{ $procName = (Get-Process -Id $pidOut -ErrorAction SilentlyContinue).ProcessName }} catch {{}}
$axLines = New-Object System.Collections.Generic.List[string]
try {{
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($hwnd)
    if ($null -ne $root) {{
        $nodes = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
        $limit = [Math]::Min($nodes.Count, 120)
        for ($i = 0; $i -lt $limit; $i++) {{
            $n = $nodes.Item($i).Current.Name
            if (-not [string]::IsNullOrWhiteSpace($n)) {{ $axLines.Add($n.Trim()) }}
        }}
    }}
}} catch {{}}
Write-Output "$procName"
Write-Output "$title"
Write-Output "---AX---"
$axLines | ForEach-Object {{ Write-Output $_ }}
"#
    );
    let mut cmd = std::process::Command::new("powershell.exe");
    cnx_protocol::process::hide_std_console_window(&mut cmd);
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", &ps_script]);
    let timeout_secs = if wait_for_click { 45 } else { 15 };
    let out = crate::file_browser::run_std_command_bounded(
        &mut cmd,
        "powershell window capture",
        std::time::Duration::from_secs(timeout_secs),
        32 * 1024,
    )?;
    if !out.status.success() {
        return Ok((None, None, None));
    }
    Ok(parse_windows_appshot_stdout(&out.stdout))
}

/// Captures a single application window across macOS, Windows, and Linux,
/// returning `Ok(None)` if the user cancelled with Escape.
pub fn capture_window_appshot() -> Result<Option<WindowAppshot>> {
    const MAX_SCREENSHOT_BYTES: usize = 32 * 1024 * 1024;
    let snip_dir = crate::desktop_state::state_root()
        .join("snips")
        .join(format!("appshot-{}", crate::desktop_state::new_id()));
    std::fs::create_dir_all(&snip_dir).context("Failed to create private appshot directory")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&snip_dir, std::fs::Permissions::from_mode(0o700))
            .context("Failed to restrict permissions on appshot directory")?;
    }
    let _cleanup_guard = SnipDirGuard(snip_dir.clone());
    let tmp_path = snip_dir.join("appshot.png");

    #[cfg(target_os = "macos")]
    {
        let mut cmd = std::process::Command::new("screencapture");
        cmd.args(["-i", "-W", "-x"]).arg(&tmp_path);
        let out = crate::file_browser::run_std_command_bounded(
            &mut cmd,
            "screencapture",
            std::time::Duration::from_secs(120),
            64 * 1024,
        )
        .context("Failed to run macOS window screencapture")?;
        if std::fs::symlink_metadata(&tmp_path)
            .map(|m| m.file_type().is_symlink() || !m.is_file())
            .unwrap_or(true)
        {
            return Ok(None);
        }
        let bytes = read_capture_bytes_bounded(&tmp_path, MAX_SCREENSHOT_BYTES)
            .context("Failed to read captured window appshot")?;
        if !out.status.success() || bytes.is_empty() {
            return Ok(None);
        }
        let (app_name, window_title, accessible_text) =
            probe_frontmost_macos_window_meta_and_text();
        let image = encode_screenshot_bytes(&bytes)?;
        Ok(Some(WindowAppshot {
            image,
            app_name,
            window_title,
            accessible_text,
        }))
    }

    #[cfg(target_os = "windows")]
    {
        let (app_name, window_title, accessible_text) =
            capture_windows_window_to_file_inner(&tmp_path, true)?;
        if std::fs::symlink_metadata(&tmp_path)
            .map(|m| m.file_type().is_symlink() || !m.is_file())
            .unwrap_or(true)
        {
            return Ok(None);
        }
        let bytes = read_capture_bytes_bounded(&tmp_path, MAX_SCREENSHOT_BYTES)?;
        if bytes.is_empty() {
            return Ok(None);
        }
        let image = encode_screenshot_bytes(&bytes)?;
        Ok(Some(WindowAppshot {
            image,
            app_name,
            window_title,
            accessible_text,
        }))
    }

    #[cfg(target_os = "linux")]
    {
        let mut cmd = std::process::Command::new("gnome-screenshot");
        cmd.arg("-w").arg("-f").arg(&tmp_path);
        let out = match crate::file_browser::run_std_command_bounded(
            &mut cmd,
            "gnome-screenshot",
            std::time::Duration::from_secs(120),
            64 * 1024,
        ) {
            Ok(o) => o,
            Err(_) => {
                return capture_region_screenshot().map(|opt| {
                    opt.map(|image| WindowAppshot {
                        image,
                        app_name: None,
                        window_title: None,
                        accessible_text: None,
                    })
                })
            }
        };
        if std::fs::symlink_metadata(&tmp_path)
            .map(|m| m.file_type().is_symlink() || !m.is_file())
            .unwrap_or(true)
        {
            return Ok(None);
        }
        let bytes = read_capture_bytes_bounded(&tmp_path, MAX_SCREENSHOT_BYTES)?;
        if !out.status.success() || bytes.is_empty() {
            return Ok(None);
        }
        let image = encode_screenshot_bytes(&bytes)?;
        Ok(Some(WindowAppshot {
            image,
            app_name: None,
            window_title: None,
            accessible_text: None,
        }))
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = (MAX_SCREENSHOT_BYTES, tmp_path);
        anyhow::bail!("Window capture is not supported on this platform.");
    }
}

/// Captures an interactive desktop region screenshot and returns `Ok(None)` if the user cancelled.
pub fn capture_region_screenshot() -> Result<Option<ImageAttachment>> {
    const MAX_SCREENSHOT_BYTES: usize = 32 * 1024 * 1024;
    let snip_dir = crate::desktop_state::state_root()
        .join("snips")
        .join(format!("snip-{}", crate::desktop_state::new_id()));
    std::fs::create_dir_all(&snip_dir).context("Failed to create private screenshot directory")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&snip_dir, std::fs::Permissions::from_mode(0o700))
            .context("Failed to restrict permissions on screenshot directory")?;
    }
    let _cleanup_guard = SnipDirGuard(snip_dir.clone());
    let tmp_path = snip_dir.join("capture.png");

    #[cfg(target_os = "macos")]
    {
        let mut cmd = std::process::Command::new("screencapture");
        cmd.args(["-i", "-x"]).arg(&tmp_path);
        let out = crate::file_browser::run_std_command_bounded(
            &mut cmd,
            "screencapture",
            std::time::Duration::from_secs(120),
            64 * 1024,
        )
        .context("Failed to run macOS screencapture")?;
        if std::fs::symlink_metadata(&tmp_path)
            .map(|m| m.file_type().is_symlink() || !m.is_file())
            .unwrap_or(true)
        {
            return Ok(None);
        }
        let bytes = read_capture_bytes_bounded(&tmp_path, MAX_SCREENSHOT_BYTES)
            .context("Failed to read captured screenshot")?;
        if !out.status.success() || bytes.is_empty() {
            return Ok(None);
        }
        Ok(Some(encode_screenshot_bytes(&bytes)?))
    }

    #[cfg(target_os = "windows")]
    {
        let _ = capture_windows_foreground_window_to_file(&tmp_path)?;
        if std::fs::symlink_metadata(&tmp_path)
            .map(|m| m.file_type().is_symlink() || !m.is_file())
            .unwrap_or(true)
        {
            return Ok(None);
        }
        let bytes = read_capture_bytes_bounded(&tmp_path, MAX_SCREENSHOT_BYTES)?;
        if bytes.is_empty() {
            return Ok(None);
        }
        Ok(Some(encode_screenshot_bytes(&bytes)?))
    }

    #[cfg(target_os = "linux")]
    {
        let mut cmd = std::process::Command::new("gnome-screenshot");
        cmd.arg("-a").arg("-f").arg(&tmp_path);
        let out = match crate::file_browser::run_std_command_bounded(
            &mut cmd,
            "gnome-screenshot",
            std::time::Duration::from_secs(120),
            64 * 1024,
        ) {
            Ok(o) => o,
            Err(_) => {
                let mut import_cmd = std::process::Command::new("import");
                import_cmd.arg(&tmp_path);
                crate::file_browser::run_std_command_bounded(
                    &mut import_cmd,
                    "import",
                    std::time::Duration::from_secs(120),
                    64 * 1024,
                )
                .context("Neither `gnome-screenshot` nor ImageMagick `import` was found")?
            }
        };
        if std::fs::symlink_metadata(&tmp_path)
            .map(|m| m.file_type().is_symlink() || !m.is_file())
            .unwrap_or(true)
        {
            return Ok(None);
        }
        let bytes = read_capture_bytes_bounded(&tmp_path, MAX_SCREENSHOT_BYTES)
            .context("Failed to read captured screenshot")?;
        if !out.status.success() || bytes.is_empty() {
            return Ok(None);
        }
        Ok(Some(encode_screenshot_bytes(&bytes)?))
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = (MAX_SCREENSHOT_BYTES, tmp_path);
        anyhow::bail!("Region screenshot is not supported on this platform.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_png_screenshot_into_jpeg_attachment_and_sanitizes_accessible_text() {
        let mut img = image::RgbaImage::new(64, 48);
        for pixel in img.pixels_mut() {
            *pixel = image::Rgba([40, 120, 220, 255]);
        }
        let mut png_bytes = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(
                &mut std::io::Cursor::new(&mut png_bytes),
                image::ImageFormat::Png,
            )
            .expect("encode test png");

        let attachment = encode_screenshot_bytes(&png_bytes).expect("encode screenshot");
        assert_eq!(attachment.mime_type, "image/jpeg");
        assert_eq!(attachment.width, Some(64));
        assert_eq!(attachment.height, Some(48));
        assert!(!attachment.data_base64.is_empty());

        let sanitized = sanitize_accessible_window_text(
            "  Build Failed  \nBuild Failed\n\n  error[E0308]: mismatched types \n",
        )
        .expect("non-empty accessible text");
        assert_eq!(sanitized, "Build Failed\nerror[E0308]: mismatched types");

        let huge = " line of ui text \n".repeat(1200);
        let capped = sanitize_accessible_window_text(&huge).unwrap();
        assert!(capped.len() <= MAX_ACCESSIBLE_WINDOW_TEXT_BYTES);
    }

    #[test]
    fn parses_windows_appshot_stdout_utf8_and_gbk_without_mojibake() {
        let utf8_raw = "WeChat\r\n微信 - 项目讨论\r\n---AX---\r\n发送消息\r\n设置\r\n";
        let (app, win, ax) = parse_windows_appshot_stdout(utf8_raw.as_bytes());
        assert_eq!(app.as_deref(), Some("WeChat"));
        assert_eq!(win.as_deref(), Some("微信 - 项目讨论"));
        assert_eq!(ax.as_deref(), Some("发送消息\n设置"));

        // CP936/GBK encoded foreground window output from Chinese Windows PowerShell 5.1.
        let gbk_raw: &[u8] =
            b"wechat\r\n\xce\xa2\xd0\xc5 - \xb2\xe2\xca\xd4\r\n---AX---\r\n\xb7\xa2\xcb\xcd\r\n";
        let (app_gbk, win_gbk, ax_gbk) = parse_windows_appshot_stdout(gbk_raw);
        assert_eq!(app_gbk.as_deref(), Some("wechat"));
        assert_eq!(win_gbk.as_deref(), Some("微信 - 测试"));
        assert_eq!(ax_gbk.as_deref(), Some("发送"));
    }
}
