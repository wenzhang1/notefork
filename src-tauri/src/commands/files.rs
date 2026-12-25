use std::path::{Path, PathBuf};

use crate::git;
use crate::models::LocalFileContent;

const MAX_LOCAL_IMAGE_BYTES: u64 = 10 * 1024 * 1024;

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub(crate) fn read_local_image_sync(raw_path: &str) -> Result<Option<String>, String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.starts_with("data:image/") {
        return Ok(Some(trimmed.to_string()));
    }
    let clean_path = trimmed
        .strip_prefix("file://")
        .unwrap_or(trimmed)
        .replace("%20", " ");
    let path = Path::new(&clean_path);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    let mime = match ext.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("svg") => "image/svg+xml",
        _ => return Err("Unsupported image file type.".to_string()),
    };

    let Ok(meta) = std::fs::metadata(path) else {
        return Ok(None);
    };
    if !meta.is_file() {
        return Ok(None);
    }
    if meta.len() > MAX_LOCAL_IMAGE_BYTES {
        return Err("Image exceeds 10 MiB limit.".to_string());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("Failed to read image: {e}"))?;
    let encoded = encode_base64(&bytes);
    Ok(Some(format!("data:{mime};base64,{encoded}")))
}

#[tauri::command(async, rename_all = "snake_case")]
pub async fn read_local_image(path: String) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || read_local_image_sync(&path))
        .await
        .map_err(|e| format!("read_local_image task failed: {e}"))?
}

const MAX_LOCAL_FILE_BYTES: u64 = 2 * 1024 * 1024;

fn percent_decode_path(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn detect_language_from_path(path: &Path) -> (&'static str, bool) {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("md" | "markdown" | "mdx") => ("markdown", true),
        Some("ts") => ("typescript", false),
        Some("tsx") => ("tsx", false),
        Some("js" | "mjs" | "cjs") => ("javascript", false),
        Some("jsx") => ("jsx", false),
        Some("rs") => ("rust", false),
        Some("py") => ("python", false),
        Some("go") => ("go", false),
        Some("json" | "jsonc") => ("json", false),
        Some("yaml" | "yml") => ("yaml", false),
        Some("toml") => ("toml", false),
        Some("css" | "scss" | "less") => ("css", false),
        Some("html" | "htm" | "xml" | "svg") => ("xml", false),
        Some("sh" | "bash" | "zsh") => ("bash", false),
        Some("sql") => ("sql", false),
        Some("java") => ("java", false),
        Some("kt" | "kts") => ("kotlin", false),
        Some("swift") => ("swift", false),
        Some("c" | "h") => ("c", false),
        Some("cc" | "cpp" | "cxx" | "hpp") => ("cpp", false),
        Some("rb") => ("ruby", false),
        Some("php") => ("php", false),
        _ => ("plaintext", false),
    }
}

pub(crate) fn read_local_file_sync(
    raw_path: &str,
    workspace_root: Option<&str>,
) -> Result<LocalFileContent, String> {
    let trimmed = raw_path.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return Err("File path is empty.".to_string());
    }
    // Strip optional `#L10-L20` fragment and `file://` scheme
    let without_fragment = trimmed.split('#').next().unwrap_or(trimmed);
    let without_scheme = without_fragment
        .strip_prefix("file://")
        .unwrap_or(without_fragment);
    let decoded = percent_decode_path(without_scheme);

    let candidate = PathBuf::from(&decoded);
    let resolved = if candidate.is_absolute() {
        candidate
    } else if let Some(root) = workspace_root.filter(|r| !r.trim().is_empty()) {
        Path::new(root).join(&candidate)
    } else {
        candidate
    };

    let meta = std::fs::metadata(&resolved)
        .map_err(|_| format!("File not found: {}", resolved.display()))?;
    if !meta.is_file() {
        return Err(format!("Path is not a file: {}", resolved.display()));
    }
    if meta.len() > MAX_LOCAL_FILE_BYTES {
        return Err("File exceeds 2 MiB preview limit.".to_string());
    }

    let bytes = std::fs::read(&resolved).map_err(|e| format!("Failed to read file: {e}"))?;
    if bytes.iter().take(8192).any(|&b| b == 0) {
        return Err("Binary files cannot be previewed in text editor.".to_string());
    }
    let content = String::from_utf8_lossy(&bytes).into_owned();
    let line_count = if content.is_empty() {
        0
    } else {
        content.lines().count()
    };

    let canonical_str = std::fs::canonicalize(&resolved)
        .unwrap_or(resolved.clone())
        .to_string_lossy()
        .into_owned();
    let cwd_str = workspace_root.unwrap_or("");
    let display_path = crate::adapters::make_display_path(&canonical_str, cwd_str);
    let file_name = resolved
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&display_path)
        .to_string();
    let (language, is_markdown) = detect_language_from_path(&resolved);

    // Best-effort git diff against HEAD for quick inline review
    let git_diff = resolved.parent().and_then(|parent| {
        let repo_root = git::detect_repo_root(parent)?;
        let out = std::process::Command::new("git")
            .args(["-C", &repo_root.to_string_lossy(), "diff", "HEAD", "--"])
            .arg(&resolved)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        if text.trim().is_empty() || text.len() > 512 * 1024 {
            None
        } else {
            Some(text)
        }
    });

    Ok(LocalFileContent {
        path: canonical_str,
        display_path,
        file_name,
        language: language.to_string(),
        is_markdown,
        content,
        line_count,
        git_diff,
    })
}

#[tauri::command(async, rename_all = "snake_case")]
pub async fn read_local_file_cmd(
    path: String,
    workspace_root: Option<String>,
) -> Result<LocalFileContent, String> {
    tauri::async_runtime::spawn_blocking(move || {
        read_local_file_sync(&path, workspace_root.as_deref())
    })
    .await
    .map_err(|e| format!("read_local_file task failed: {e}"))?
}

pub(crate) fn validate_external_http_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    let lc = trimmed.to_ascii_lowercase();
    if !(lc.starts_with("http://") || lc.starts_with("https://")) {
        return Err("Only http:// and https:// URLs can be opened in external browser.".to_string());
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("Invalid control character in URL.".to_string());
    }
    Ok(trimmed.to_string())
}

#[tauri::command(rename_all = "snake_case")]
pub fn open_external_url_cmd(url: String) -> Result<(), String> {
    let safe_url = validate_external_http_url(&url)?;
    let status = std::process::Command::new("open")
        .arg(&safe_url)
        .status()
        .map_err(|e| format!("Failed to open browser: {e}"))?;
    if !status.success() {
        return Err(format!("open exited with status {status}"));
    }
    Ok(())
}
