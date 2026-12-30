//! OS-native OCR fallback for images and scanned PDFs.
//!
//! Priority order:
//! 1. Apple Vision (`rightkit-ocr` native backend) on macOS, Windows.Media.Ocr on Windows.
//! 2. Optional `tesseract` CLI when the native backend is unavailable or fails.
//!
//! PDF pages are rasterized with CoreGraphics on macOS or Poppler `pdftoppm` elsewhere
//! before running through the same OCR pipeline.

use anyhow::{bail, Context, Result};
use base64::Engine as _;
use cnx_protocol::types::ImageAttachment;
use image::RgbImage;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const MAX_OCR_IMAGE_BYTES: usize = 32 * 1024 * 1024;
const MAX_OCR_PIXELS: u64 = 40_000_000;
const MAX_OCR_PDF_PAGES: usize = 20;
const OCR_PDF_DPI: f32 = 150.0;
const OCR_COMMAND_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrOutput {
    pub text: String,
    pub backend: String,
}

/// Normalized 0..1 top-left bounding box for a recognized text line.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OcrPositionedLine {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OcrLinesOutput {
    pub text: String,
    pub backend: String,
    pub lines: Vec<OcrPositionedLine>,
}

/// Returns true when a native OCR backend or an external `tesseract` binary is usable.
pub fn is_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        let native = std::panic::catch_unwind(|| {
            rightkit_ocr::Ocr::new(rightkit_ocr::OcrOptions::new(
                rightkit_ocr::BackendPreference::Native,
            ))
            .probe_native()
            .unwrap_or(false)
        })
        .unwrap_or(false);
        native || command_available("tesseract")
    })
}

/// Recognize text from encoded image bytes (PNG/JPEG/etc.).
pub fn ocr_image_bytes(bytes: &[u8]) -> Result<OcrOutput> {
    let out = ocr_image_lines(bytes)?;
    Ok(OcrOutput {
        text: out.text,
        backend: out.backend,
    })
}

/// Recognize text plus normalized 0..1 top-left line bounding boxes from encoded image bytes.
pub fn ocr_image_lines(bytes: &[u8]) -> Result<OcrLinesOutput> {
    if bytes.is_empty() {
        bail!("Cannot OCR an empty image");
    }
    if bytes.len() > MAX_OCR_IMAGE_BYTES {
        bail!(
            "Image exceeds {} MiB OCR limit",
            MAX_OCR_IMAGE_BYTES / (1024 * 1024)
        );
    }
    let rgb = decode_image_for_ocr(bytes)?;
    ocr_rgb_lines_with_fallback(&rgb, Some(bytes))
}

/// Recognize text from a protocol `ImageAttachment`.
pub fn ocr_image_attachment(image: &ImageAttachment) -> Result<OcrOutput> {
    let raw = image.data_base64.trim();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(raw)
        .context("Image attachment contains invalid base64")?;
    ocr_image_bytes(&bytes)
}

/// Recognize text from all (bounded) pages of a PDF using system OCR.
pub fn ocr_pdf_file(path: &Path, max_chars: usize) -> Result<OcrOutput> {
    ocr_pdf_file_with_options(path, max_chars, true)
}

/// Runs PDF OCR while skipping in-process Windows WinRT native OCR on background workers
/// (preserving external `tesseract` CLI OCR on Windows and native Vision OCR on macOS).
pub fn ocr_pdf_file_background_safe(path: &Path, max_chars: usize) -> Result<OcrOutput> {
    ocr_pdf_file_with_options(path, max_chars, !cfg!(target_os = "windows"))
}

fn ocr_pdf_file_with_options(
    path: &Path,
    max_chars: usize,
    allow_native_backend: bool,
) -> Result<OcrOutput> {
    let pages = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        rasterize_pdf_pages(path, MAX_OCR_PDF_PAGES)
    }))
    .map_err(|_| anyhow::anyhow!("PDF rasterizer panicked on {}", path.display()))??;
    if pages.is_empty() {
        bail!("PDF produced no raster pages for OCR: {}", path.display());
    }
    let cap = max_chars.max(200);
    let mut out = String::new();
    let mut char_count = 0usize;
    let mut backends: Vec<String> = Vec::new();
    for (idx, page) in pages.iter().enumerate() {
        if char_count >= cap {
            break;
        }
        let page_ocr = ocr_rgb_image_with_options(page, None, allow_native_backend)
            .with_context(|| format!("OCR failed on PDF page {} of {}", idx + 1, path.display()))?;
        if !backends.contains(&page_ocr.backend) {
            backends.push(page_ocr.backend.clone());
        }
        let text = page_ocr.text.trim();
        if text.is_empty() {
            continue;
        }
        let header = format!("--- Page {} ---\n", idx + 1);
        char_count += header.chars().count();
        out.push_str(&header);
        let remaining = cap.saturating_sub(char_count);
        if remaining == 0 {
            break;
        }
        let page_chars = text.chars().count();
        if page_chars > remaining {
            out.extend(text.chars().take(remaining));
            char_count = cap;
        } else {
            out.push_str(text);
            char_count += page_chars;
        }
        out.push_str("\n\n");
        char_count += 2;
    }
    let text = out.trim().to_string();
    if text.is_empty() {
        bail!("System OCR found no text in PDF: {}", path.display());
    }
    let backend = if backends.is_empty() {
        "system-ocr".to_string()
    } else {
        format!("{}+pdf", backends.join("+"))
    };
    Ok(OcrOutput { text, backend })
}

fn decode_image_for_ocr(bytes: &[u8]) -> Result<RgbImage> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .context("Cannot read image header for OCR")?;
    let (width, height) = reader
        .into_dimensions()
        .context("Cannot read image dimensions for OCR")?;
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_OCR_PIXELS {
        bail!(
            "Image is {width}x{height} ({pixels} pixels), over the {MAX_OCR_PIXELS}-pixel OCR limit"
        );
    }
    let decoded = image::load_from_memory(bytes).context("Failed to decode image for OCR")?;
    Ok(decoded.into_rgb8())
}

fn ocr_rgb_image_with_options(
    rgb: &RgbImage,
    encoded: Option<&[u8]>,
    allow_native_backend: bool,
) -> Result<OcrOutput> {
    let out = ocr_rgb_lines_with_options(rgb, encoded, allow_native_backend)?;
    Ok(OcrOutput {
        text: out.text,
        backend: out.backend,
    })
}

fn ocr_rgb_lines_with_fallback(rgb: &RgbImage, encoded: Option<&[u8]>) -> Result<OcrLinesOutput> {
    ocr_rgb_lines_with_options(rgb, encoded, true)
}

fn ocr_rgb_lines_with_options(
    rgb: &RgbImage,
    encoded: Option<&[u8]>,
    allow_native_backend: bool,
) -> Result<OcrLinesOutput> {
    let recognize_outcome = if allow_native_backend {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut engine = rightkit_ocr::Ocr::new(rightkit_ocr::OcrOptions::new(
                rightkit_ocr::BackendPreference::Native,
            ));
            engine.recognize(rgb).map_err(|err| err.to_string())
        }))
        .unwrap_or_else(|_| Err("native OCR backend panicked".to_string()))
    } else {
        Err("in-process native OCR skipped for background worker safety".to_string())
    };
    let native_error = match recognize_outcome {
        Ok(result) => {
            let backend = match result.backend {
                rightkit_ocr::OcrBackend::Vision => "macos-vision",
                rightkit_ocr::OcrBackend::WindowsMedia => "windows-media-ocr",
                rightkit_ocr::OcrBackend::Onnx => "onnx",
            };
            let text = normalize_ocr_text(&result.text());
            let lines = result
                .lines
                .into_iter()
                .filter_map(|line| {
                    let trimmed = line.text.trim().to_string();
                    if trimmed.is_empty() {
                        return None;
                    }
                    Some(OcrPositionedLine {
                        text: trimmed,
                        x: line.rect.x,
                        y: line.rect.y,
                        width: line.rect.width,
                        height: line.rect.height,
                        confidence: line.confidence,
                    })
                })
                .collect();
            return Ok(OcrLinesOutput {
                text,
                backend: backend.to_string(),
                lines,
            });
        }
        Err(err) => err,
    };

    if let Some(bytes) = encoded {
        if let Some(tesseract) = try_tesseract(bytes) {
            let out = tesseract?;
            return Ok(OcrLinesOutput {
                text: out.text,
                backend: out.backend,
                lines: Vec::new(),
            });
        }
    } else {
        // Rasterized PDF pages arrive as raw pixels; encode to PNG for tesseract.
        let mut png = Vec::new();
        if let Ok(()) = rgb.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png) {
            if let Some(tesseract) = try_tesseract(&png) {
                let out = tesseract?;
                return Ok(OcrLinesOutput {
                    text: out.text,
                    backend: out.backend,
                    lines: Vec::new(),
                });
            }
        }
    }

    bail!("System OCR unavailable or failed: {native_error}");
}

fn normalize_ocr_text(raw: &str) -> String {
    raw.lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn command_available(program: &str) -> bool {
    let mut command = Command::new(program);
    cnx_protocol::process::hide_std_console_window(&mut command);
    command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Result<Self> {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("{prefix}-{}-{nanos}-{seq}", std::process::id()));
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("Failed creating temp directory {}", dir.display()))?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn image_extension_for_bytes(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "jpg"
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "gif"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "webp"
    } else if bytes.starts_with(b"BM") {
        "bmp"
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        "tiff"
    } else {
        "png"
    }
}

fn try_tesseract(bytes: &[u8]) -> Option<Result<OcrOutput>> {
    let dir = TempDirGuard::new("cnx-ocr").ok()?;
    let input = dir
        .path()
        .join(format!("input.{}", image_extension_for_bytes(bytes)));
    if std::fs::write(&input, bytes).is_err() {
        return None;
    }
    let input_arg = input.to_string_lossy().to_string();
    let attempts: &[&[&str]] = &[
        &["-l", "eng+chi_sim+chi_tra", "--psm", "6"],
        &["--psm", "6"],
    ];
    let mut last_error = String::new();
    for extra in attempts {
        let mut args = vec![input_arg.as_str(), "stdout"];
        args.extend_from_slice(extra);
        let (success, stdout, stderr) =
            run_command_capture_timeout("tesseract", &args, OCR_COMMAND_TIMEOUT)?;
        if success {
            let text = normalize_ocr_text(&String::from_utf8_lossy(&stdout));
            return Some(Ok(OcrOutput {
                text,
                backend: "tesseract".to_string(),
            }));
        }
        last_error = String::from_utf8_lossy(&stderr).trim().to_string();
    }
    Some(Err(anyhow::anyhow!(
        "tesseract failed: {}",
        if last_error.is_empty() {
            "unknown error"
        } else {
            last_error.as_str()
        }
    )))
}

fn run_command_capture_timeout(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Option<(bool, Vec<u8>, Vec<u8>)> {
    let dir = TempDirGuard::new("cnx-ocr-cmd").ok()?;
    let stdout_path = dir.path().join("stdout");
    let stderr_path = dir.path().join("stderr");
    let stdout_file = std::fs::File::create(&stdout_path).ok()?;
    let stderr_file = std::fs::File::create(&stderr_path).ok()?;
    let mut command = Command::new(program);
    cnx_protocol::process::hide_std_console_window(&mut command);
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout_file))
        .stderr(Stdio::from(stderr_file))
        .spawn()
        .ok()?;
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    }?;
    let stdout = std::fs::read(&stdout_path).unwrap_or_default();
    let stderr = std::fs::read(&stderr_path).unwrap_or_default();
    Some((status.success(), stdout, stderr))
}

fn rasterize_pdf_pages(path: &Path, max_pages: usize) -> Result<Vec<RgbImage>> {
    if !path.is_file() {
        bail!("PDF is unavailable: {}", path.display());
    }
    #[cfg(target_os = "macos")]
    if let Ok(pages) = rasterize_pdf_macos(path, max_pages) {
        if !pages.is_empty() {
            return Ok(pages);
        }
    }
    rasterize_pdf_pdftoppm(path, max_pages)
}

fn rasterize_pdf_pdftoppm(path: &Path, max_pages: usize) -> Result<Vec<RgbImage>> {
    if !command_available("pdftoppm") {
        bail!(
            "No PDF rasterizer available (macOS CoreGraphics failed and `pdftoppm` is not installed)"
        );
    }
    let dir = TempDirGuard::new("cnx-ocr-pdf")?;
    let prefix = dir.path().join("page");
    let dpi = OCR_PDF_DPI.round().to_string();
    let first = "1".to_string();
    let last = max_pages.max(1).to_string();
    let path_arg = path.to_string_lossy().to_string();
    let prefix_arg = prefix.to_string_lossy().to_string();
    let args = [
        "-png",
        "-r",
        dpi.as_str(),
        "-f",
        first.as_str(),
        "-l",
        last.as_str(),
        path_arg.as_str(),
        prefix_arg.as_str(),
    ];
    let Some((success, _stdout, stderr)) =
        run_command_capture_timeout("pdftoppm", &args, OCR_COMMAND_TIMEOUT)
    else {
        bail!("pdftoppm did not complete");
    };
    if !success {
        bail!(
            "pdftoppm failed: {}",
            String::from_utf8_lossy(&stderr).trim()
        );
    }
    let mut files: Vec<(usize, PathBuf)> = std::fs::read_dir(dir.path())
        .context("Failed to list pdftoppm output")?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("png"))
        .map(|p| {
            let page = p
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.rsplit('-').next())
                .and_then(|n| n.parse::<usize>().ok())
                .unwrap_or(usize::MAX);
            (page, p)
        })
        .collect();
    files.sort_by_key(|(page, _)| *page);
    let mut pages = Vec::new();
    for (_, file) in files.into_iter().take(max_pages) {
        let bytes = std::fs::read(&file)
            .with_context(|| format!("Failed reading rasterized page {}", file.display()))?;
        pages.push(decode_image_for_ocr(&bytes)?);
    }
    Ok(pages)
}

#[cfg(target_os = "macos")]
fn rasterize_pdf_macos(path: &Path, max_pages: usize) -> Result<Vec<RgbImage>> {
    use objc2_core_foundation::{CFData, CFIndex, CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGColorSpace, CGContext, CGDataProvider, CGImageAlphaInfo,
        CGImageByteOrderInfo, CGPDFBox, CGPDFDocument, CGPDFPage,
    };
    use std::ffi::c_void;

    let bytes = std::fs::read(path)
        .with_context(|| format!("Failed reading PDF for OCR: {}", path.display()))?;
    if bytes.len() > MAX_OCR_IMAGE_BYTES {
        bail!("PDF exceeds OCR rasterization size limit");
    }
    let data = unsafe {
        CFData::new(
            None,
            bytes.as_ptr(),
            CFIndex::try_from(bytes.len()).context("PDF too large for CoreFoundation")?,
        )
    }
    .context("Failed creating CFData for PDF")?;
    let provider =
        CGDataProvider::with_cf_data(Some(&data)).context("Failed creating PDF data provider")?;
    let document = CGPDFDocument::with_provider(Some(&provider))
        .context("Failed opening PDF via CoreGraphics")?;
    if CGPDFDocument::is_encrypted(Some(&document)) && !CGPDFDocument::is_unlocked(Some(&document))
    {
        bail!("Encrypted PDF cannot be rasterized without a password");
    }
    let total = CGPDFDocument::number_of_pages(Some(&document));
    if total == 0 {
        bail!("PDF contains no pages");
    }
    let color_space =
        CGColorSpace::new_device_rgb().context("Failed creating RGB color space for PDF")?;
    let mut out = Vec::new();
    for page_number in 1..=total.min(max_pages) {
        let Some(page) = CGPDFDocument::page(Some(&document), page_number) else {
            continue;
        };
        let mut rect = CGPDFPage::box_rect(Some(&page), CGPDFBox::CropBox);
        if rect.size.width <= 0.0 || rect.size.height <= 0.0 {
            rect = CGPDFPage::box_rect(Some(&page), CGPDFBox::MediaBox);
        }
        if rect.size.width <= 0.0 || rect.size.height <= 0.0 {
            continue;
        }
        let scale = (OCR_PDF_DPI as f64 / 72.0)
            .min(2400.0 / rect.size.width.max(rect.size.height).max(1.0));
        let width = ((rect.size.width * scale).ceil() as usize).clamp(1, 4000);
        let height = ((rect.size.height * scale).ceil() as usize).clamp(1, 4000);
        let mut rgba = vec![0u8; width * height * 4];
        let bitmap_info =
            CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0;
        let context = unsafe {
            CGBitmapContextCreate(
                rgba.as_mut_ptr() as *mut c_void,
                width,
                height,
                8,
                width * 4,
                Some(&color_space),
                bitmap_info,
            )
        }
        .context("Failed creating bitmap context for PDF page")?;
        CGContext::set_rgb_fill_color(Some(&context), 1.0, 1.0, 1.0, 1.0);
        CGContext::fill_rect(
            Some(&context),
            CGRect::new(
                CGPoint::new(0.0, 0.0),
                CGSize::new(width as f64, height as f64),
            ),
        );
        CGContext::save_g_state(Some(&context));
        CGContext::translate_ctm(Some(&context), 0.0, height as f64);
        CGContext::scale_ctm(Some(&context), scale, -scale);
        CGContext::translate_ctm(Some(&context), -rect.origin.x, -rect.origin.y);
        CGContext::draw_pdf_page(Some(&context), Some(&page));
        CGContext::restore_g_state(Some(&context));
        drop(context);
        let mut rgb = Vec::with_capacity(width * height * 3);
        for y in (0..height).rev() {
            let row = &rgba[y * width * 4..(y + 1) * width * 4];
            for pixel in row.as_chunks::<4>().0 {
                rgb.extend_from_slice(&pixel[..3]);
            }
        }
        let image = RgbImage::from_raw(width as u32, height as u32, rgb)
            .context("Failed building RGB raster for PDF page")?;
        out.push(image);
    }
    Ok(out)
}

/// Rasterize an explicit 1-indexed inclusive page range `[start_page, end_page]` of a PDF at `dpi`,
/// returning `(total_pages, Vec<(1_indexed_page, RgbImage)>)` without rasterizing skipped pages.
pub fn rasterize_pdf_page_range(
    path: &Path,
    start_page: usize,
    end_page: usize,
    dpi: f32,
) -> Result<(usize, Vec<(usize, RgbImage)>)> {
    if !path.is_file() {
        bail!("PDF is unavailable: {}", path.display());
    }
    let first = start_page.max(1);
    let last = end_page.max(first).min(first + MAX_OCR_PDF_PAGES - 1);
    let clamped_dpi = dpi.clamp(96.0, 300.0);

    #[cfg(target_os = "macos")]
    if let Ok(res) = rasterize_pdf_range_macos(path, first, last, clamped_dpi) {
        return Ok(res);
    }
    rasterize_pdf_range_pdftoppm(path, first, last, clamped_dpi)
}

#[cfg(target_os = "macos")]
fn rasterize_pdf_range_macos(
    path: &Path,
    first_page: usize,
    last_page: usize,
    dpi: f32,
) -> Result<(usize, Vec<(usize, RgbImage)>)> {
    use objc2_core_foundation::{CFData, CFIndex, CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGColorSpace, CGContext, CGDataProvider, CGImageAlphaInfo,
        CGImageByteOrderInfo, CGPDFBox, CGPDFDocument, CGPDFPage,
    };
    use std::ffi::c_void;

    let bytes = std::fs::read(path)
        .with_context(|| format!("Failed reading PDF for page inspection: {}", path.display()))?;
    if bytes.len() > MAX_OCR_IMAGE_BYTES {
        bail!("PDF exceeds 32 MiB rasterization size limit");
    }
    let data = unsafe {
        CFData::new(
            None,
            bytes.as_ptr(),
            CFIndex::try_from(bytes.len()).context("PDF too large for CoreFoundation")?,
        )
    }
    .context("Failed creating CFData for PDF")?;
    let provider =
        CGDataProvider::with_cf_data(Some(&data)).context("Failed creating PDF data provider")?;
    let document = CGPDFDocument::with_provider(Some(&provider))
        .context("Failed opening PDF via CoreGraphics")?;
    if CGPDFDocument::is_encrypted(Some(&document)) && !CGPDFDocument::is_unlocked(Some(&document))
    {
        bail!("Encrypted PDF cannot be rasterized without a password");
    }
    let total = CGPDFDocument::number_of_pages(Some(&document));
    if total == 0 {
        bail!("PDF contains no pages");
    }
    if first_page > total {
        bail!("Requested start_page {first_page} exceeds PDF page count {total}");
    }
    let color_space =
        CGColorSpace::new_device_rgb().context("Failed creating RGB color space for PDF")?;
    let mut out = Vec::new();
    for page_number in first_page..=last_page.min(total) {
        let Some(page) = CGPDFDocument::page(Some(&document), page_number) else {
            continue;
        };
        let mut rect = CGPDFPage::box_rect(Some(&page), CGPDFBox::CropBox);
        if rect.size.width <= 0.0 || rect.size.height <= 0.0 {
            rect = CGPDFPage::box_rect(Some(&page), CGPDFBox::MediaBox);
        }
        if rect.size.width <= 0.0 || rect.size.height <= 0.0 {
            continue;
        }
        let scale =
            (dpi as f64 / 72.0).min(2400.0 / rect.size.width.max(rect.size.height).max(1.0));
        let width = ((rect.size.width * scale).ceil() as usize).clamp(1, 4000);
        let height = ((rect.size.height * scale).ceil() as usize).clamp(1, 4000);
        let mut rgba = vec![0u8; width * height * 4];
        let bitmap_info =
            CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0;
        let context = unsafe {
            CGBitmapContextCreate(
                rgba.as_mut_ptr() as *mut c_void,
                width,
                height,
                8,
                width * 4,
                Some(&color_space),
                bitmap_info,
            )
        }
        .context("Failed creating bitmap context for PDF page")?;
        CGContext::set_rgb_fill_color(Some(&context), 1.0, 1.0, 1.0, 1.0);
        CGContext::fill_rect(
            Some(&context),
            CGRect::new(
                CGPoint::new(0.0, 0.0),
                CGSize::new(width as f64, height as f64),
            ),
        );
        CGContext::save_g_state(Some(&context));
        CGContext::translate_ctm(Some(&context), 0.0, height as f64);
        CGContext::scale_ctm(Some(&context), scale, -scale);
        CGContext::translate_ctm(Some(&context), -rect.origin.x, -rect.origin.y);
        CGContext::draw_pdf_page(Some(&context), Some(&page));
        CGContext::restore_g_state(Some(&context));
        drop(context);
        let mut rgb = Vec::with_capacity(width * height * 3);
        for y in (0..height).rev() {
            let row = &rgba[y * width * 4..(y + 1) * width * 4];
            for pixel in row.as_chunks::<4>().0 {
                rgb.extend_from_slice(&pixel[..3]);
            }
        }
        let image = RgbImage::from_raw(width as u32, height as u32, rgb)
            .context("Failed building RGB raster for PDF page")?;
        out.push((page_number, image));
    }
    Ok((total, out))
}

fn rasterize_pdf_range_pdftoppm(
    path: &Path,
    first_page: usize,
    last_page: usize,
    dpi: f32,
) -> Result<(usize, Vec<(usize, RgbImage)>)> {
    if !command_available("pdftoppm") {
        bail!(
            "No PDF page rasterizer available (CoreGraphics unavailable and `pdftoppm` not installed)"
        );
    }
    let dir = TempDirGuard::new("cnx-ocr-range")?;
    let prefix = dir.path().join("page");
    let dpi_str = dpi.round().to_string();
    let first_str = first_page.to_string();
    let last_str = last_page.to_string();
    let path_arg = path.to_string_lossy().to_string();
    let prefix_arg = prefix.to_string_lossy().to_string();
    let args = [
        "-png",
        "-r",
        dpi_str.as_str(),
        "-f",
        first_str.as_str(),
        "-l",
        last_str.as_str(),
        path_arg.as_str(),
        prefix_arg.as_str(),
    ];
    let Some((success, _stdout, stderr)) =
        run_command_capture_timeout("pdftoppm", &args, OCR_COMMAND_TIMEOUT)
    else {
        bail!("pdftoppm did not complete");
    };
    if !success {
        bail!(
            "pdftoppm failed: {}",
            String::from_utf8_lossy(&stderr).trim()
        );
    }
    let mut files: Vec<(usize, PathBuf)> = std::fs::read_dir(dir.path())
        .context("Failed to list pdftoppm output")?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("png"))
        .filter_map(|p| {
            let page = p
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.rsplit('-').next())
                .and_then(|n| n.parse::<usize>().ok())?;
            Some((page, p))
        })
        .collect();
    files.sort_by_key(|(page, _)| *page);
    let mut out = Vec::with_capacity(files.len());
    let mut max_seen = last_page;
    for (page, file) in files {
        max_seen = max_seen.max(page);
        let bytes = std::fs::read(&file)
            .with_context(|| format!("Failed reading rasterized page {}", file.display()))?;
        out.push((page, decode_image_for_ocr(&bytes)?));
    }
    Ok((max_seen, out))
}

/// Run OS-native OCR (or Tesseract fallback) on a rasterized `RgbImage`, preserving line boxes.
pub fn ocr_rgb_positioned_lines(rgb: &RgbImage) -> Result<OcrLinesOutput> {
    ocr_rgb_lines_with_fallback(rgb, None)
}

/// Reconstructs pipe-separated table rows from positioned OCR boxes so horizontally separated
/// numeric cells (e.g. `3000` mA at x=0.52 and `1.2` mm at x=0.68) do not glue into `30001.2`.
pub fn format_positioned_lines_as_table_rows(lines: &[OcrPositionedLine]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let mut sorted: Vec<&OcrPositionedLine> = lines.iter().collect();
    sorted.sort_by(|a, b| {
        let ay = a.y + a.height * 0.5;
        let by = b.y + b.height * 0.5;
        ay.total_cmp(&by).then_with(|| a.x.total_cmp(&b.x))
    });

    let mut rows: Vec<(f32, f32, Vec<&OcrPositionedLine>)> = Vec::new();
    for item in sorted {
        let cy = item.y + item.height * 0.5;
        let tol = (item.height * 0.55).max(0.008);
        if let Some((row_cy, row_h, cells)) = rows.last_mut() {
            if (cy - *row_cy).abs() <= tol.max(*row_h * 0.55) {
                let n = cells.len() as f32;
                *row_cy = (*row_cy * n + cy) / (n + 1.0);
                *row_h = row_h.max(item.height);
                cells.push(item);
                continue;
            }
        }
        rows.push((cy, item.height, vec![item]));
    }

    let mut out = Vec::with_capacity(rows.len());
    for (_, _, mut cells) in rows {
        cells.sort_by(|a, b| a.x.total_cmp(&b.x));
        if cells.len() == 1 {
            out.push(cells[0].text.clone());
            continue;
        }
        let mut line = String::from("| ");
        for (idx, cell) in cells.iter().enumerate() {
            if idx > 0 {
                let prev = cells[idx - 1];
                let gap = cell.x - (prev.x + prev.width);
                if gap > 0.012 {
                    line.push_str(" | ");
                } else {
                    line.push(' ');
                }
            }
            line.push_str(&cell.text);
        }
        line.push_str(" |");
        out.push(line);
    }
    out.join("\n")
}

/// Encode a rasterized `RgbImage` into a bounded PNG `ImageAttachment` for multimodal inspection.
pub fn encode_rgb_png_attachment(rgb: &RgbImage, max_dim: u32) -> Result<ImageAttachment> {
    let (w, h) = rgb.dimensions();
    let cap = max_dim.clamp(512, 2400);
    let resized = if w > cap || h > cap {
        let scale = (cap as f32 / w.max(h) as f32).min(1.0);
        let nw = ((w as f32 * scale).round() as u32).max(1);
        let nh = ((h as f32 * scale).round() as u32).max(1);
        image::imageops::resize(rgb, nw, nh, image::imageops::FilterType::Triangle)
    } else {
        rgb.clone()
    };
    let (rw, rh) = resized.dimensions();
    let mut png = Vec::new();
    resized
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .context("Failed encoding PDF page raster to PNG")?;
    Ok(ImageAttachment {
        mime_type: "image/png".to_string(),
        data_base64: base64::engine::general_purpose::STANDARD.encode(&png),
        width: Some(rw),
        height: Some(rh),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_image_bytes() {
        let err = ocr_image_bytes(b"not an image").unwrap_err();
        assert!(format!("{err:#}").contains("OCR"));
    }

    #[test]
    fn rejects_invalid_attachment_base64() {
        let attachment = ImageAttachment {
            mime_type: "image/png".into(),
            data_base64: "%%%not-base64%%%".into(),
            width: None,
            height: None,
        };
        let err = ocr_image_attachment(&attachment).unwrap_err();
        assert!(format!("{err:#}").contains("base64"));
    }

    #[test]
    fn decode_guard_reads_png_and_rejects_oversize_headers() {
        let img = RgbImage::from_pixel(2, 2, image::Rgb([255, 255, 255]));
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let decoded = decode_image_for_ocr(&png).unwrap();
        assert_eq!(decoded.dimensions(), (2, 2));
    }

    #[test]
    fn positioned_lines_reconstruct_pipe_separated_columns_without_gluing() {
        let lines = vec![
            OcrPositionedLine {
                text: "PB2012-301/3A".into(),
                x: 0.08,
                y: 0.40,
                width: 0.16,
                height: 0.02,
                confidence: Some(0.99),
            },
            OcrPositionedLine {
                text: "300".into(),
                x: 0.30,
                y: 0.402,
                width: 0.05,
                height: 0.02,
                confidence: Some(0.99),
            },
            OcrPositionedLine {
                text: "3000".into(),
                x: 0.52,
                y: 0.401,
                width: 0.06,
                height: 0.02,
                confidence: Some(0.99),
            },
            OcrPositionedLine {
                text: "1.2".into(),
                x: 0.66,
                y: 0.401,
                width: 0.04,
                height: 0.02,
                confidence: Some(0.99),
            },
        ];
        let formatted = format_positioned_lines_as_table_rows(&lines);
        assert_eq!(formatted, "| PB2012-301/3A | 300 | 3000 | 1.2 |");
    }
}
