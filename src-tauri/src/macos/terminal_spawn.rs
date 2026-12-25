#[cfg(target_os = "macos")]
use std::process::Command;

use super::{HarnessKind, MacOsError, Result};

#[cfg(target_os = "macos")]
pub(crate) fn run_checked(program: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(program).args(args).output()?;
    if !out.status.success() {
        return Err(MacOsError::CommandFailed {
            program: program.to_string(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(())
}

pub fn posix_shell_quote(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 2);
    out.push('\'');
    for ch in input.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

pub fn build_shell_resume_command(harness: HarnessKind, session_id: &str) -> Result<String> {
    if session_id.is_empty() || session_id.chars().any(char::is_control) {
        return Err(MacOsError::InvalidSessionId(session_id.to_string()));
    }
    let quoted_id = posix_shell_quote(session_id);
    match harness {
        HarnessKind::Claude => Ok(format!("claude --resume {quoted_id}")),
        HarnessKind::Codex => Ok(format!("codex resume {quoted_id}")),
        HarnessKind::Antigravity | HarnessKind::Cursor => {
            Err(MacOsError::UnsupportedHarness(harness))
        }
    }
}

#[cfg(target_os = "macos")]
fn build_terminal_shell_line(cwd: &str, command: &str) -> String {
    let trimmed_cmd = command.trim();
    if cwd.is_empty() {
        trimmed_cmd.to_string()
    } else {
        let quoted_cwd = posix_shell_quote(cwd);
        if trimmed_cmd.is_empty() {
            format!("cd {quoted_cwd}")
        } else {
            format!("cd {quoted_cwd} && {trimmed_cmd}")
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn spawn_iterm2_via_applescript(cwd: &str, command: &str) -> Result<()> {
    const SCRIPT: &str = r#"on run argv
  set shellLine to item 1 of argv
  tell application id "com.googlecode.iterm2"
    activate
    set newWin to (create window with default profile)
    if shellLine is not "" then
      tell current session of newWin
        write text shellLine
      end tell
    end if
  end tell
end run"#;
    let shell_line = build_terminal_shell_line(cwd, command);
    let out = Command::new("osascript")
        .args(["-e", SCRIPT, "--", &shell_line])
        .output()?;
    if !out.status.success() {
        return Err(MacOsError::CommandFailed {
            program: "osascript".to_string(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn spawn_apple_terminal_via_applescript(cwd: &str, command: &str) -> Result<()> {
    const SCRIPT: &str = r#"on run argv
  set shellLine to item 1 of argv
  tell application id "com.apple.Terminal"
    activate
    do script shellLine
  end tell
end run"#;
    let shell_line = build_terminal_shell_line(cwd, command);
    let out = Command::new("osascript")
        .args(["-e", SCRIPT, "--", &shell_line])
        .output()?;
    if !out.status.success() {
        return Err(MacOsError::CommandFailed {
            program: "osascript".to_string(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn spawn_ghostty_via_applescript(cwd: &str, command: &str) -> Result<()> {
    const SCRIPT: &str = r#"on run argv
  set targetCwd to item 1 of argv
  set targetInput to item 2 of argv
  tell application id "com.mitchellh.ghostty"
    set cfg to new surface configuration
    if targetCwd is not "" then
      set initial working directory of cfg to targetCwd
    end if
    if targetInput is not "" then
      set initial input of cfg to targetInput & linefeed
    end if
    set win to new window with configuration cfg
    activate window win
    activate
  end tell
end run"#;
    let out = Command::new("osascript")
        .args(["-e", SCRIPT, "--", cwd, command.trim()])
        .output()?;
    if !out.status.success() {
        return Err(MacOsError::CommandFailed {
            program: "osascript".to_string(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(())
}

pub fn build_ghostty_args(cwd: &str, command: &str) -> Vec<String> {
    let trimmed_cmd = command.trim();
    let mut args = vec![
        "-na".to_string(),
        "Ghostty.app".to_string(),
        "--args".to_string(),
    ];

    if !cwd.is_empty() {
        args.push(format!("--working-directory={cwd}"));
    }

    if !trimmed_cmd.is_empty() {
        let shell_script = if cwd.is_empty() {
            format!("{trimmed_cmd}; exec /bin/zsh -il")
        } else {
            let quoted_cwd = posix_shell_quote(cwd);
            format!("cd {quoted_cwd} && {trimmed_cmd}; exec /bin/zsh -il")
        };
        let quoted_script = posix_shell_quote(&shell_script);
        // Pass as a single `--initial-command=` config flag rather than `-e /bin/zsh`
        // so macOS `open` / Ghostty never mistakes `/bin/zsh` for an executable file to open.
        args.push(format!("--initial-command=shell:/bin/zsh -ic {quoted_script}"));
    }

    args
}
