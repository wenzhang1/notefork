#[cfg(target_os = "macos")]
use std::io::Write;
#[cfg(target_os = "macos")]
use std::process::{Command, Stdio};
#[cfg(target_os = "macos")]
use std::thread;

#[cfg(target_os = "macos")]
use super::ax::{
    self, focus_chat_input_macos, post_key_event, read_focused_window_hint_macos,
    AUTO_ENTER_DEBOUNCE, FOCUS_SETTLE_DELAY, K_CG_EVENT_FLAG_MASK_COMMAND, K_VK_ANSI_N,
    K_VK_ANSI_V, K_VK_RETURN, NEW_CHAT_SETTLE_DELAY,
};
#[cfg(target_os = "macos")]
use super::dispatch::is_gui_chat_host;
#[cfg(target_os = "macos")]
use super::terminal_detect::detect_ghostty_active_session_hint;
#[cfg(target_os = "macos")]
use super::terminal_spawn::{
    build_ghostty_args, run_checked, spawn_apple_terminal_via_applescript,
    spawn_ghostty_via_applescript, spawn_iterm2_via_applescript,
};
use super::{
    FrontmostApp, MacOsError, PlatformDriver, Result,
};
#[cfg(target_os = "macos")]
use super::{ActiveTerminalHint, TerminalApp, WindowFocusHint};

pub struct MacOsDriver;

#[cfg(target_os = "macos")]
impl PlatformDriver for MacOsDriver {
    fn frontmost_app(&self) -> Option<FrontmostApp> {
        let script = r#"
ObjC.import("AppKit");
const app = $.NSWorkspace.sharedWorkspace.frontmostApplication;
if (!app) {
  "";
} else {
  const bid = app.bundleIdentifier ? ObjC.unwrap(app.bundleIdentifier) : "";
  const pid = app.processIdentifier;
  const name = app.localizedName ? ObjC.unwrap(app.localizedName) : "";
  [bid, String(pid), name].join("\t");
}
"#;
        let out = Command::new("osascript")
            .args(["-l", "JavaScript", "-e", script])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let stdout = String::from_utf8(out.stdout).ok()?;
        parse_frontmost_output(&stdout)
    }

    fn is_accessibility_trusted(&self) -> bool {
        ax::is_ax_trusted()
    }

    fn set_clipboard(&self, text: &str) -> Result<()> {
        let mut child = Command::new("pbcopy")
            .env("LC_CTYPE", "UTF-8")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(text.as_bytes())?;
        }
        let out = child.wait_with_output()?;
        if !out.status.success() {
            return Err(MacOsError::CommandFailed {
                program: "pbcopy".to_string(),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
            });
        }
        Ok(())
    }

    fn activate_app(&self, bundle_id: &str) -> Result<()> {
        if bundle_id.trim().is_empty() {
            return Err(MacOsError::CommandFailed {
                program: "open".to_string(),
                stderr: "empty bundle identifier".to_string(),
            });
        }
        run_checked("open", &["-b", bundle_id])
    }

    fn send_paste(&self, auto_enter: bool) -> Result<()> {
        thread::sleep(FOCUS_SETTLE_DELAY);
        post_key_event(K_VK_ANSI_V, K_CG_EVENT_FLAG_MASK_COMMAND)?;
        if auto_enter {
            thread::sleep(AUTO_ENTER_DEBOUNCE);
            post_key_event(K_VK_RETURN, 0)?;
        }
        Ok(())
    }

    fn send_cmd_n(&self) -> Result<()> {
        thread::sleep(FOCUS_SETTLE_DELAY);
        post_key_event(K_VK_ANSI_N, K_CG_EVENT_FLAG_MASK_COMMAND)?;
        thread::sleep(NEW_CHAT_SETTLE_DELAY);
        Ok(())
    }

    fn list_running_cmdlines(&self) -> Result<Vec<String>> {
        let out = Command::new("ps")
            .args(["-axww", "-o", "args="])
            .output()?;
        if !out.status.success() {
            return Err(MacOsError::CommandFailed {
                program: "ps".to_string(),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
            });
        }
        let stdout = String::from_utf8(out.stdout)?;
        Ok(stdout
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect())
    }

    fn spawn_ghostty(&self, cwd: &str, command: &str) -> Result<()> {
        if spawn_ghostty_via_applescript(cwd, command).is_ok() {
            return Ok(());
        }
        let args = build_ghostty_args(cwd, command);
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        run_checked("open", &arg_refs)
    }

    fn spawn_terminal(&self, terminal: TerminalApp, cwd: &str, command: &str) -> Result<()> {
        match terminal {
            TerminalApp::Ghostty => self.spawn_ghostty(cwd, command),
            TerminalApp::ITerm2 => spawn_iterm2_via_applescript(cwd, command),
            TerminalApp::Terminal => spawn_apple_terminal_via_applescript(cwd, command),
        }
    }

    fn open_accessibility_settings(&self) -> Result<()> {
        let _ = ax::prompt_ax_trust();
        run_checked(
            "open",
            &["x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"],
        )
    }

    fn reveal_in_finder(&self, path: &str) -> Result<()> {
        run_checked("open", &["-R", path])
    }

    fn detect_active_terminal_hint(
        &self,
        pid: i32,
        codex_sessions_root: &std::path::Path,
        claude_projects_root: &std::path::Path,
        antigravity_cli_brain: &std::path::Path,
    ) -> ActiveTerminalHint {
        detect_ghostty_active_session_hint(
            pid,
            codex_sessions_root,
            claude_projects_root,
            antigravity_cli_brain,
        )
    }

    fn focused_window_hint(&self, pid: i32) -> WindowFocusHint {
        read_focused_window_hint_macos(pid)
    }

    fn focus_chat_input(&self, app: &FrontmostApp) -> bool {
        if !is_gui_chat_host(app) {
            return false;
        }
        thread::sleep(FOCUS_SETTLE_DELAY);
        let pid = if app.pid > 0 {
            app.pid
        } else {
            self.frontmost_app()
                .filter(|front| {
                    front.bundle_id.eq_ignore_ascii_case(&app.bundle_id)
                        || front.name.eq_ignore_ascii_case(&app.name)
                })
                .map(|front| front.pid)
                .unwrap_or(0)
        };
        if pid <= 0 {
            return false;
        }
        focus_chat_input_macos(pid)
    }
}

#[cfg(not(target_os = "macos"))]
impl PlatformDriver for MacOsDriver {
    fn frontmost_app(&self) -> Option<FrontmostApp> {
        None
    }

    fn is_accessibility_trusted(&self) -> bool {
        false
    }

    fn set_clipboard(&self, _text: &str) -> Result<()> {
        Err(MacOsError::CommandFailed {
            program: "pbcopy".to_string(),
            stderr: "macOS only".to_string(),
        })
    }

    fn activate_app(&self, _bundle_id: &str) -> Result<()> {
        Err(MacOsError::CommandFailed {
            program: "open".to_string(),
            stderr: "macOS only".to_string(),
        })
    }

    fn send_paste(&self, _auto_enter: bool) -> Result<()> {
        Err(MacOsError::CommandFailed {
            program: "CGEvent".to_string(),
            stderr: "macOS only".to_string(),
        })
    }

    fn send_cmd_n(&self) -> Result<()> {
        Err(MacOsError::CommandFailed {
            program: "CGEvent".to_string(),
            stderr: "macOS only".to_string(),
        })
    }

    fn list_running_cmdlines(&self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    fn spawn_ghostty(&self, _cwd: &str, _command: &str) -> Result<()> {
        Err(MacOsError::CommandFailed {
            program: "open".to_string(),
            stderr: "macOS only".to_string(),
        })
    }

    fn open_accessibility_settings(&self) -> Result<()> {
        Err(MacOsError::CommandFailed {
            program: "open".to_string(),
            stderr: "macOS only".to_string(),
        })
    }

    fn reveal_in_finder(&self, _path: &str) -> Result<()> {
        Err(MacOsError::CommandFailed {
            program: "open".to_string(),
            stderr: "macOS only".to_string(),
        })
    }
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn parse_frontmost_output(raw: &str) -> Option<FrontmostApp> {
    let trimmed = raw.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = trimmed.splitn(3, '\t');
    let bundle_id = parts.next()?.to_string();
    let pid = parts.next()?.trim().parse::<i32>().ok()?;
    let name = parts.next().unwrap_or_default().to_string();
    if bundle_id.is_empty() && name.is_empty() {
        return None;
    }
    Some(FrontmostApp {
        bundle_id,
        pid,
        name,
    })
}
