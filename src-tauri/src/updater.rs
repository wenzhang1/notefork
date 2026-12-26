use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const GITHUB_REPO: &str = "wenzhang1/notefork";
pub const LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/wenzhang1/notefork/releases/latest";
pub const RELEASE_DOWNLOAD_PREFIX: &str =
    "https://github.com/wenzhang1/notefork/releases/download/";
pub const REPO_HTML_PREFIX: &str = "https://github.com/wenzhang1/notefork";
pub const INSTALL_COMMAND: &str =
    "curl -fsSL https://raw.githubusercontent.com/wenzhang1/notefork/main/scripts/install.sh | bash";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_url: String,
    pub release_notes: String,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub checksums_url: Option<String>,
    pub can_auto_update: bool,
    pub install_path: Option<String>,
    pub install_command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UpdateDownloadResult {
    pub version: String,
    pub staged_app_path: String,
    pub target_app_path: String,
    pub verified_sha256: bool,
}

#[derive(Debug, Clone)]
pub struct StagedUpdate {
    pub version: String,
    pub staged_app_path: PathBuf,
    pub target_app_path: PathBuf,
    pub staging_dir: PathBuf,
}

pub fn current_app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn current_arch() -> &'static str {
    #[cfg(target_arch = "aarch64")]
    {
        "aarch64"
    }
    #[cfg(target_arch = "x86_64")]
    {
        "x86_64"
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        std::env::consts::ARCH
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedVersion {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Option<String>,
}

fn parse_version(raw: &str) -> Option<ParsedVersion> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        return None;
    }
    let without_build = trimmed.split('+').next().unwrap_or(trimmed);
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) => (c, Some(p.to_string())),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some(ParsedVersion {
        major,
        minor,
        patch,
        pre,
    })
}

pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let Some(va) = parse_version(a) else {
        return a.cmp(b);
    };
    let Some(vb) = parse_version(b) else {
        return a.cmp(b);
    };
    match (va.major, va.minor, va.patch).cmp(&(vb.major, vb.minor, vb.patch)) {
        Ordering::Equal => match (&va.pre, &vb.pre) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(pa), Some(pb)) => pa.cmp(pb),
        },
        other => other,
    }
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    compare_versions(latest, current) == Ordering::Greater
}

pub fn is_allowed_release_asset_url(url: &str) -> bool {
    url.starts_with(RELEASE_DOWNLOAD_PREFIX) && !url.contains("..")
}

pub fn is_allowed_external_url(url: &str) -> bool {
    url == REPO_HTML_PREFIX || url.starts_with(&format!("{REPO_HTML_PREFIX}/"))
}

pub fn resolve_bundle_from_exe(exe_path: &Path) -> Option<PathBuf> {
    // Expected macOS bundle layout: <dir>/NoteFork.app/Contents/MacOS/<binary>
    let macos_dir = exe_path.parent()?;
    if macos_dir.file_name().and_then(|s| s.to_str()) != Some("MacOS") {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name().and_then(|s| s.to_str()) != Some("Contents") {
        return None;
    }
    let app_bundle = contents_dir.parent()?;
    let ext = app_bundle.extension().and_then(|s| s.to_str())?;
    if !ext.eq_ignore_ascii_case("app") {
        return None;
    }
    let bundle_str = app_bundle.to_string_lossy();
    if bundle_str.contains("/AppTranslocation/")
        || bundle_str.contains("/target/debug/")
        || bundle_str.contains("/target/release/")
        || bundle_str.starts_with("/Volumes/")
    {
        return None;
    }
    Some(app_bundle.to_path_buf())
}

fn is_directory_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".notefork-update-probe-{}", std::process::id()));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

pub fn detect_writable_install_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let bundle = resolve_bundle_from_exe(&exe)?;
    let parent = bundle.parent()?;
    if !is_directory_writable(parent) {
        return None;
    }
    Some(bundle)
}

pub fn parse_release_json(
    json_str: &str,
    current_version: &str,
    arch: &str,
    writable_bundle: Option<&Path>,
) -> Result<UpdateCheckResult, String> {
    let payload: Value =
        serde_json::from_str(json_str).map_err(|e| format!("Invalid release JSON: {e}"))?;
    let raw_tag = payload
        .get("tag_name")
        .and_then(Value::as_str)
        .ok_or_else(|| "Release response missing tag_name".to_string())?;
    let latest_version = raw_tag.trim().trim_start_matches(['v', 'V']).to_string();
    let release_url = payload
        .get("html_url")
        .and_then(Value::as_str)
        .filter(|u| is_allowed_external_url(u))
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("{REPO_HTML_PREFIX}/releases/tag/{raw_tag}"));
    let release_notes = payload
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(1500)
        .collect::<String>();

    let suffix = format!("_{arch}.app.tar.gz");
    let mut asset_name: Option<String> = None;
    let mut asset_url: Option<String> = None;
    let mut checksums_url: Option<String> = None;

    if let Some(assets) = payload.get("assets").and_then(Value::as_array) {
        for asset in assets {
            let Some(name) = asset.get("name").and_then(Value::as_str) else {
                continue;
            };
            let Some(url) = asset.get("browser_download_url").and_then(Value::as_str) else {
                continue;
            };
            if !is_allowed_release_asset_url(url) {
                continue;
            }
            if name.ends_with(&suffix) && asset_url.is_none() {
                asset_name = Some(name.to_string());
                asset_url = Some(url.to_string());
            } else if name == "SHA256SUMS.txt" && checksums_url.is_none() {
                checksums_url = Some(url.to_string());
            }
        }
    }

    let has_update = is_newer_version(current_version, &latest_version);
    let can_auto_update = writable_bundle.is_some() && asset_url.is_some();

    Ok(UpdateCheckResult {
        current_version: current_version.trim_start_matches(['v', 'V']).to_string(),
        latest_version,
        has_update,
        release_url,
        release_notes,
        asset_name,
        asset_url,
        checksums_url,
        can_auto_update,
        install_path: writable_bundle.map(|p| p.to_string_lossy().into_owned()),
        install_command: INSTALL_COMMAND.to_string(),
    })
}

pub fn parse_sha256_for_asset(checksums_text: &str, asset_name: &str) -> Option<String> {
    for line in checksums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(name_raw) = parts.next() else {
            continue;
        };
        let normalized_name = name_raw.trim_start_matches('*');
        if normalized_name == asset_name
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn check_for_update() -> Result<UpdateCheckResult, String> {
    let current = current_app_version();
    let user_agent = format!("NoteFork/{current}");
    let output = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "10",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            &format!("User-Agent: {user_agent}"),
            LATEST_RELEASE_API,
        ])
        .output()
        .map_err(|e| format!("Failed to invoke curl for update check: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("Update check failed with status {}", output.status)
        } else {
            format!("Update check failed: {stderr}")
        });
    }

    let body = String::from_utf8_lossy(&output.stdout);
    let writable_bundle = detect_writable_install_bundle();
    parse_release_json(&body, current, current_arch(), writable_bundle.as_deref())
}

fn compute_sha256(file_path: &Path) -> Result<String, String> {
    let output = Command::new("shasum")
        .args(["-a", "256"])
        .arg(file_path)
        .output()
        .map_err(|e| format!("Failed to run shasum: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!("shasum failed: {stderr}"));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout
        .split_whitespace()
        .next()
        .map(|s| s.to_ascii_lowercase())
        .filter(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(|| "Unable to parse shasum output".to_string())
}

pub fn download_and_stage_update(
    version: &str,
    asset_name: &str,
    asset_url: &str,
    checksums_url: Option<&str>,
) -> Result<StagedUpdate, String> {
    if !is_allowed_release_asset_url(asset_url) || !asset_url.ends_with(".app.tar.gz") {
        return Err("Refusing to download update from untrusted URL.".to_string());
    }
    if let Some(cs_url) = checksums_url {
        if !is_allowed_release_asset_url(cs_url) || !cs_url.ends_with("/SHA256SUMS.txt") {
            return Err("Refusing to fetch checksums from untrusted URL.".to_string());
        }
    }

    let target_app_path = detect_writable_install_bundle().ok_or_else(|| {
        "In-place auto-update is only available for writable macOS .app installations.".to_string()
    })?;

    let safe_ver: String = version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-' || *c == '_')
        .collect();
    let staging_dir = std::env::temp_dir()
        .join("notefork-updates")
        .join(format!("v-{}-{}", safe_ver, std::process::id()));
    if staging_dir.exists() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    fs::create_dir_all(&staging_dir)
        .map_err(|e| format!("Failed to create update staging directory: {e}"))?;

    let archive_path = staging_dir.join(
        Path::new(asset_name)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("NoteFork.app.tar.gz"),
    );

    let dl_status = Command::new("curl")
        .args(["-fSL", "--max-time", "180", asset_url, "-o"])
        .arg(&archive_path)
        .status()
        .map_err(|e| format!("Failed to download update archive: {e}"))?;
    if !dl_status.success() {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(format!("Update download failed (exit {dl_status})."));
    }

    if let Some(cs_url) = checksums_url {
        let cs_out = Command::new("curl")
            .args(["-fsSL", "--max-time", "20", cs_url])
            .output()
            .map_err(|e| format!("Failed to fetch SHA256SUMS.txt: {e}"))?;
        if cs_out.status.success() {
            let cs_text = String::from_utf8_lossy(&cs_out.stdout);
            if let Some(expected) = parse_sha256_for_asset(&cs_text, asset_name) {
                let actual = compute_sha256(&archive_path)?;
                if actual != expected {
                    let _ = fs::remove_dir_all(&staging_dir);
                    return Err(format!(
                        "SHA256 checksum mismatch (expected {expected}, got {actual})."
                    ));
                }
            }
        }
    }

    let extract_status = Command::new("tar")
        .args(["-xzf"])
        .arg(&archive_path)
        .args(["-C"])
        .arg(&staging_dir)
        .status()
        .map_err(|e| format!("Failed to extract update archive: {e}"))?;
    if !extract_status.success() {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err("Failed to extract update archive.".to_string());
    }

    let staged_app_path = staging_dir.join("NoteFork.app");
    if !staged_app_path.join("Contents").join("Info.plist").is_file() {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err("Update archive did not contain a valid NoteFork.app bundle.".to_string());
    }

    let _ = fs::remove_file(&archive_path);

    Ok(StagedUpdate {
        version: version.trim_start_matches(['v', 'V']).to_string(),
        staged_app_path,
        target_app_path,
        staging_dir,
    })
}

const APPLY_HELPER_SCRIPT: &str = r#"
PID="$1"
STAGED_APP="$2"
TARGET_APP="$3"
STAGING_DIR="$4"
BACKUP_APP="${TARGET_APP}.backup.$$"

i=0
while kill -0 "$PID" 2>/dev/null && [ "$i" -lt 75 ]; do
  sleep 0.2
  i=$((i + 1))
done

if [ -d "$TARGET_APP" ]; then
  mv "$TARGET_APP" "$BACKUP_APP" || exit 1
fi

if mv "$STAGED_APP" "$TARGET_APP"; then
  rm -rf "$BACKUP_APP" "$STAGING_DIR"
  xattr -cr "$TARGET_APP" 2>/dev/null || true
  if ! codesign -dv "$TARGET_APP" 2>&1 | grep -q "Authority=Developer ID Application"; then
    tccutil reset Accessibility com.notefork.app >/dev/null 2>&1 || true
  fi
  open -n "$TARGET_APP"
else
  if [ -d "$BACKUP_APP" ]; then
    mv "$BACKUP_APP" "$TARGET_APP"
  fi
  exit 1
fi
"#;

pub fn spawn_apply_update_helper(staged: &StagedUpdate) -> Result<(), String> {
    if !staged.staged_app_path.is_dir() {
        return Err("Staged update bundle no longer exists. Please download again.".to_string());
    }
    let target_ext = staged
        .target_app_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if !target_ext.eq_ignore_ascii_case("app") {
        return Err("Target update path is not a macOS .app bundle.".to_string());
    }

    Command::new("/bin/sh")
        .arg("-c")
        .arg(APPLY_HELPER_SCRIPT)
        .arg("notefork-updater")
        .arg(std::process::id().to_string())
        .arg(&staged.staged_app_path)
        .arg(&staged.target_app_path)
        .arg(&staged.staging_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to launch update helper: {e}"))?;

    Ok(())
}

pub fn open_release_url(url: &str) -> Result<(), String> {
    if !is_allowed_external_url(url) {
        return Err("Refusing to open untrusted URL.".to_string());
    }
    let status = Command::new("open")
        .arg(url)
        .status()
        .map_err(|e| format!("Failed to open browser URL: {e}"))?;
    if !status.success() {
        return Err(format!("open exited with status {status}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_versions_and_prereleases_accurately() {
        assert!(is_newer_version("0.1.0", "0.2.0"));
        assert!(is_newer_version("v0.1.0", "v0.1.1"));
        assert!(is_newer_version("0.9.9", "1.0.0"));
        assert!(is_newer_version("0.2.0-beta.1", "0.2.0"));
        assert!(!is_newer_version("0.2.0", "0.2.0"));
        assert!(!is_newer_version("0.2.0", "0.1.9"));
        assert!(!is_newer_version("0.2.0", "0.2.0-rc.1"));
    }

    #[test]
    fn parses_github_release_json_for_matching_arch_and_checksums() {
        let json = r#"{
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/wenzhang1/notefork/releases/tag/v0.2.0",
            "body": "Highlights:\n- Auto-update\n- Bookmarks",
            "assets": [
                {
                    "name": "NoteFork_0.2.0_x86_64.app.tar.gz",
                    "browser_download_url": "https://github.com/wenzhang1/notefork/releases/download/v0.2.0/NoteFork_0.2.0_x86_64.app.tar.gz"
                },
                {
                    "name": "NoteFork_0.2.0_aarch64.app.tar.gz",
                    "browser_download_url": "https://github.com/wenzhang1/notefork/releases/download/v0.2.0/NoteFork_0.2.0_aarch64.app.tar.gz"
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": "https://github.com/wenzhang1/notefork/releases/download/v0.2.0/SHA256SUMS.txt"
                }
            ]
        }"#;

        let res = parse_release_json(
            json,
            "0.1.0",
            "aarch64",
            Some(Path::new("/Applications/NoteFork.app")),
        )
        .expect("release json should parse");

        assert!(res.has_update);
        assert_eq!(res.current_version, "0.1.0");
        assert_eq!(res.latest_version, "0.2.0");
        assert_eq!(
            res.asset_name.as_deref(),
            Some("NoteFork_0.2.0_aarch64.app.tar.gz")
        );
        assert!(res.checksums_url.is_some());
        assert!(res.can_auto_update);
        assert_eq!(res.install_path.as_deref(), Some("/Applications/NoteFork.app"));

        // When no writable .app bundle exists (e.g. dev mode), can_auto_update is false
        let dev_res = parse_release_json(json, "0.1.0", "aarch64", None).unwrap();
        assert!(dev_res.has_update);
        assert!(!dev_res.can_auto_update);
        assert_eq!(dev_res.install_command, INSTALL_COMMAND);
    }

    #[test]
    fn parses_sha256_sums_and_rejects_untrusted_urls() {
        let sums = "\
aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  NoteFork_0.2.0_x86_64.app.tar.gz
bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb  NoteFork_0.2.0_aarch64.app.tar.gz
";
        assert_eq!(
            parse_sha256_for_asset(sums, "NoteFork_0.2.0_aarch64.app.tar.gz").as_deref(),
            Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
        );
        assert_eq!(parse_sha256_for_asset(sums, "missing.tar.gz"), None);

        assert!(is_allowed_release_asset_url(
            "https://github.com/wenzhang1/notefork/releases/download/v0.2.0/NoteFork_0.2.0_aarch64.app.tar.gz"
        ));
        assert!(!is_allowed_release_asset_url(
            "https://evil.example.com/NoteFork.app.tar.gz"
        ));
        assert!(is_allowed_external_url(
            "https://github.com/wenzhang1/notefork/releases/tag/v0.2.0"
        ));
        assert!(!is_allowed_external_url("https://evil.example.com/phish"));
    }

    #[test]
    fn resolves_only_valid_non_dev_macos_app_bundles() {
        assert_eq!(
            resolve_bundle_from_exe(Path::new(
                "/Applications/NoteFork.app/Contents/MacOS/NoteFork"
            )),
            Some(PathBuf::from("/Applications/NoteFork.app"))
        );
        assert_eq!(
            resolve_bundle_from_exe(Path::new(
                "/Users/dev/notefork/src-tauri/target/debug/notefork"
            )),
            None
        );
        assert_eq!(
            resolve_bundle_from_exe(Path::new(
                "/Volumes/NoteFork/NoteFork.app/Contents/MacOS/NoteFork"
            )),
            None
        );
        assert_eq!(
            resolve_bundle_from_exe(Path::new(
                "/private/var/folders/xx/AppTranslocation/ABC/d/NoteFork.app/Contents/MacOS/NoteFork"
            )),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn apply_update_helper_resets_accessibility_tcc_only_for_unsigned_bundles() {
        use std::os::unix::fs::PermissionsExt;

        let run_case = |codesign_output: &str| -> (bool, String) {
            let dir = tempfile::tempdir().unwrap();
            let bin_dir = dir.path().join("bin");
            let staging_dir = dir.path().join("staging");
            let staged_app = staging_dir.join("NoteFork.app");
            let target_app = dir.path().join("NoteFork.app");
            let log_file = dir.path().join("calls.log");

            fs::create_dir_all(&bin_dir).unwrap();
            fs::create_dir_all(staged_app.join("Contents")).unwrap();
            fs::write(staged_app.join("Contents/version.txt"), "new").unwrap();
            fs::create_dir_all(target_app.join("Contents")).unwrap();
            fs::write(target_app.join("Contents/version.txt"), "old").unwrap();

            let write_stub = |name: &str, body: &str| {
                let p = bin_dir.join(name);
                fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
                fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
            };

            write_stub(
                "codesign",
                &format!("echo '{}' >&2\nexit 0", codesign_output),
            );
            write_stub(
                "tccutil",
                &format!("echo \"tccutil $*\" >> \"{}\"", log_file.display()),
            );
            write_stub(
                "xattr",
                &format!("echo \"xattr $*\" >> \"{}\"", log_file.display()),
            );
            write_stub(
                "open",
                &format!("echo \"open $*\" >> \"{}\"", log_file.display()),
            );

            let orig_path = std::env::var("PATH").unwrap_or_default();
            let test_path = format!("{}:{orig_path}", bin_dir.display());
            let status = Command::new("/bin/sh")
                .arg("-c")
                .arg(APPLY_HELPER_SCRIPT)
                .arg("notefork-updater-test")
                .arg("99999999") // non-existent pid so wait loop exits immediately
                .arg(&staged_app)
                .arg(&target_app)
                .arg(&staging_dir)
                .env("PATH", test_path)
                .status()
                .unwrap();

            assert!(status.success(), "helper script should succeed");
            assert_eq!(
                fs::read_to_string(target_app.join("Contents/version.txt")).unwrap(),
                "new"
            );
            let calls = fs::read_to_string(&log_file).unwrap_or_default();
            (
                calls.contains("tccutil reset Accessibility com.notefork.app"),
                calls,
            )
        };

        let (reset_unsigned, unsigned_log) =
            run_case("/Applications/NoteFork.app: code object is not signed at all");
        assert!(
            reset_unsigned,
            "unsigned update should reset stale Accessibility TCC entry, got:\n{unsigned_log}"
        );

        let (reset_signed, signed_log) =
            run_case("Authority=Developer ID Application: NoteFork (TEAM123456)");
        assert!(
            !reset_signed,
            "Developer ID signed update must preserve Accessibility TCC entry, got:\n{signed_log}"
        );
    }
}
