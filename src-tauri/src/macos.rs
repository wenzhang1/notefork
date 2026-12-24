use std::io::Write;
use std::process::{Command, Stdio};
#[cfg(target_os = "macos")]
use std::thread;
#[cfg(target_os = "macos")]
use std::time::Duration;

use thiserror::Error;

pub use crate::models::{DispatchResult, DispatchStatus, FrontmostApp, HarnessKind};

pub const GHOSTTY_BUNDLE_ID: &str = "com.mitchellh.ghostty";
pub const ITERM2_BUNDLE_ID: &str = "com.googlecode.iterm2";
pub const TERMINAL_BUNDLE_ID: &str = "com.apple.Terminal";
pub const ANTIGRAVITY_BUNDLE_ID: &str = "com.google.antigravity";
pub const CURSOR_BUNDLE_ID: &str = "com.todesktop.230313mzl4w4u92";
pub const CODEX_DESKTOP_BUNDLE_ID: &str = "com.openai.codex";
pub const CLAUDE_DESKTOP_BUNDLE_ID: &str = "com.anthropic.claudefordesktop";
pub const NOTEFORK_BUNDLE_ID: &str = "com.notefork.app";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalApp {
    Ghostty,
    ITerm2,
    Terminal,
}

impl TerminalApp {
    pub fn from_pref(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "iterm2" | "iterm" => TerminalApp::ITerm2,
            "terminal" | "terminal.app" | "apple_terminal" => TerminalApp::Terminal,
            _ => TerminalApp::Ghostty,
        }
    }

    pub fn bundle_id(self) -> &'static str {
        match self {
            TerminalApp::Ghostty => GHOSTTY_BUNDLE_ID,
            TerminalApp::ITerm2 => ITERM2_BUNDLE_ID,
            TerminalApp::Terminal => TERMINAL_BUNDLE_ID,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            TerminalApp::Ghostty => "Ghostty",
            TerminalApp::ITerm2 => "iTerm2",
            TerminalApp::Terminal => "Terminal",
        }
    }

    pub fn as_frontmost_app(self) -> FrontmostApp {
        FrontmostApp {
            bundle_id: self.bundle_id().to_string(),
            pid: 0,
            name: self.display_name().to_string(),
        }
    }
}

#[cfg(target_os = "macos")]
const FOCUS_SETTLE_DELAY: Duration = Duration::from_millis(80);
#[cfg(target_os = "macos")]
const AUTO_ENTER_DEBOUNCE: Duration = Duration::from_millis(120);
#[cfg(target_os = "macos")]
const NEW_CHAT_SETTLE_DELAY: Duration = Duration::from_millis(220);

#[cfg(target_os = "macos")]
const K_CG_EVENT_FLAG_MASK_COMMAND: u64 = 0x0010_0000;
#[cfg(target_os = "macos")]
const K_CG_HID_EVENT_TAP: u32 = 0;
#[cfg(target_os = "macos")]
const K_VK_ANSI_V: u16 = 9;
#[cfg(target_os = "macos")]
const K_VK_ANSI_N: u16 = 45;
#[cfg(target_os = "macos")]
const K_VK_RETURN: u16 = 36;

#[derive(Debug, Error)]
pub enum MacOsError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid session id: {0}")]
    InvalidSessionId(String),
    #[error("unsupported harness for shell resume: {0}")]
    UnsupportedHarness(HarnessKind),
    #[error("command failed ({program}): {stderr}")]
    CommandFailed { program: String, stderr: String },
    #[error("utf8 error: {0}")]
    Utf8(#[from] std::string::FromUtf8Error),
}

pub type Result<T> = std::result::Result<T, MacOsError>;

#[derive(Debug, Clone)]
pub struct DispatchRequest {
    pub viewed_session_id: String,
    pub summoned_session_id: Option<String>,
    pub summoned_app: Option<FrontmostApp>,
    pub formatted_text: String,
    pub auto_enter: bool,
    pub force_paste: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActiveTerminalHint {
    pub harness: Option<HarnessKind>,
    pub session_id: Option<String>,
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowFocusHint {
    pub window_title: Option<String>,
    /// High-signal active-session texts (selected sidebar items, focused controls,
    /// active chat header bar in the main pane, headings outside the left sidebar).
    pub primary_texts: Vec<String>,
    /// General visible texts collected as a lower-priority fallback.
    pub visible_texts: Vec<String>,
}

pub trait PlatformDriver: Send + Sync {
    fn frontmost_app(&self) -> Option<FrontmostApp>;
    fn is_accessibility_trusted(&self) -> bool;
    fn set_clipboard(&self, text: &str) -> Result<()>;
    fn activate_app(&self, bundle_id: &str) -> Result<()>;
    fn send_paste(&self, auto_enter: bool) -> Result<()>;
    fn send_cmd_n(&self) -> Result<()>;
    fn list_running_cmdlines(&self) -> Result<Vec<String>>;
    fn spawn_ghostty(&self, cwd: &str, command: &str) -> Result<()>;
    fn spawn_terminal(&self, _terminal: TerminalApp, cwd: &str, command: &str) -> Result<()> {
        self.spawn_ghostty(cwd, command)
    }
    fn open_accessibility_settings(&self) -> Result<()>;
    fn reveal_in_finder(&self, path: &str) -> Result<()>;
    fn detect_active_terminal_hint(
        &self,
        _pid: i32,
        _codex_sessions_root: &std::path::Path,
        _claude_projects_root: &std::path::Path,
        _antigravity_cli_brain: &std::path::Path,
    ) -> ActiveTerminalHint {
        ActiveTerminalHint::default()
    }
    fn focused_window_hint(&self, _pid: i32) -> WindowFocusHint {
        WindowFocusHint::default()
    }
    /// Best-effort: for GUI chat apps (Antigravity / Cursor / Claude Desktop / Codex Desktop),
    /// locate and focus the chat composer input box when keyboard focus was lost (e.g. after
    /// clicking a sidebar, file tree, or menu) so Cmd+V pastes cleanly into the dialog.
    fn focus_chat_input(&self, _app: &FrontmostApp) -> bool {
        false
    }
}

pub struct MacOsDriver;

#[cfg(target_os = "macos")]
#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXUIElementCreateApplication(pid: i32) -> *const std::ffi::c_void;
    fn AXUIElementCopyAttributeValue(
        element: *const std::ffi::c_void,
        attribute: *const std::ffi::c_void,
        value: *mut *const std::ffi::c_void,
    ) -> i32;
    fn AXUIElementCopyParameterizedAttributeValue(
        element: *const std::ffi::c_void,
        parameterized_attribute: *const std::ffi::c_void,
        parameter: *const std::ffi::c_void,
        result: *mut *const std::ffi::c_void,
    ) -> i32;
    fn AXUIElementSetAttributeValue(
        element: *const std::ffi::c_void,
        attribute: *const std::ffi::c_void,
        value: *const std::ffi::c_void,
    ) -> i32;
    fn AXUIElementPerformAction(
        element: *const std::ffi::c_void,
        action: *const std::ffi::c_void,
    ) -> i32;
    fn AXValueGetValue(
        value: *const std::ffi::c_void,
        the_type: i32,
        value_ptr: *mut std::ffi::c_void,
    ) -> u8;
}

#[cfg(target_os = "macos")]
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventCreate(source: *const std::ffi::c_void) -> *mut std::ffi::c_void;
    fn CGEventGetLocation(event: *const std::ffi::c_void) -> AxPoint;
    fn CGEventCreateMouseEvent(
        source: *const std::ffi::c_void,
        mouse_type: u32,
        mouse_cursor_position: AxPoint,
        mouse_button: u32,
    ) -> *mut std::ffi::c_void;
    fn CGWarpMouseCursorPosition(new_cursor_position: AxPoint) -> i32;
    fn CGEventCreateKeyboardEvent(
        source: *const std::ffi::c_void,
        virtual_key: u16,
        key_down: bool,
    ) -> *mut std::ffi::c_void;
    fn CGEventSetFlags(event: *mut std::ffi::c_void, flags: u64);
    fn CGEventPost(tap: u32, event: *mut std::ffi::c_void);
}

#[cfg(target_os = "macos")]
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFBooleanTrue: *const std::ffi::c_void;
    static kCFBooleanFalse: *const std::ffi::c_void;
    static kCFTypeDictionaryKeyCallBacks: std::ffi::c_void;
    static kCFTypeDictionaryValueCallBacks: std::ffi::c_void;
    fn CFRelease(cf: *const std::ffi::c_void);
    fn CFRetain(cf: *const std::ffi::c_void) -> *const std::ffi::c_void;
    fn CFGetTypeID(cf: *const std::ffi::c_void) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFArrayGetTypeID() -> usize;
    fn CFBooleanGetTypeID() -> usize;
    fn CFBooleanGetValue(boolean: *const std::ffi::c_void) -> u8;
    fn CFStringCreateWithBytes(
        alloc: *const std::ffi::c_void,
        bytes: *const u8,
        num_bytes: isize,
        encoding: u32,
        is_external_representation: u8,
    ) -> *const std::ffi::c_void;
    fn CFStringGetLength(the_string: *const std::ffi::c_void) -> isize;
    fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
    fn CFStringGetCString(
        the_string: *const std::ffi::c_void,
        buffer: *mut u8,
        buffer_size: isize,
        encoding: u32,
    ) -> u8;
    fn CFArrayGetCount(the_array: *const std::ffi::c_void) -> isize;
    fn CFArrayGetValueAtIndex(
        the_array: *const std::ffi::c_void,
        idx: isize,
    ) -> *const std::ffi::c_void;
    fn CFNumberCreate(
        allocator: *const std::ffi::c_void,
        the_type: i32,
        value_ptr: *const std::ffi::c_void,
    ) -> *const std::ffi::c_void;
    fn CFDictionaryCreate(
        allocator: *const std::ffi::c_void,
        keys: *const *const std::ffi::c_void,
        values: *const *const std::ffi::c_void,
        num_values: isize,
        key_callbacks: *const std::ffi::c_void,
        value_callbacks: *const std::ffi::c_void,
    ) -> *const std::ffi::c_void;
}

#[cfg(target_os = "macos")]
const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
#[cfg(target_os = "macos")]
const K_CF_NUMBER_SINT32_TYPE: i32 = 3;
#[cfg(target_os = "macos")]
const K_AX_VALUE_CGPOINT_TYPE: i32 = 1;
#[cfg(target_os = "macos")]
const K_AX_VALUE_CGSIZE_TYPE: i32 = 2;

#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct AxPoint {
    x: f64,
    y: f64,
}

#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct AxSize {
    width: f64,
    height: f64,
}

#[cfg(target_os = "macos")]
struct CfRef(*const std::ffi::c_void);

#[cfg(target_os = "macos")]
impl CfRef {
    fn from_owned(ptr: *const std::ffi::c_void) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            Some(Self(ptr))
        }
    }

    fn from_borrowed(ptr: *const std::ffi::c_void) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            unsafe { Some(Self(CFRetain(ptr))) }
        }
    }

    fn from_str(s: &str) -> Option<Self> {
        let ptr = unsafe {
            CFStringCreateWithBytes(
                std::ptr::null(),
                s.as_ptr(),
                s.len() as isize,
                K_CF_STRING_ENCODING_UTF8,
                0,
            )
        };
        Self::from_owned(ptr)
    }

    fn as_rust_string(&self) -> Option<String> {
        unsafe {
            if CFGetTypeID(self.0) != CFStringGetTypeID() {
                return None;
            }
            let len = CFStringGetLength(self.0);
            if len <= 0 {
                return Some(String::new());
            }
            let max_size = CFStringGetMaximumSizeForEncoding(len, K_CF_STRING_ENCODING_UTF8) + 1;
            if max_size <= 0 || max_size > 64 * 1024 {
                return None;
            }
            let mut buf = vec![0u8; max_size as usize];
            if CFStringGetCString(
                self.0,
                buf.as_mut_ptr(),
                max_size,
                K_CF_STRING_ENCODING_UTF8,
            ) == 0
            {
                return None;
            }
            let nul = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            String::from_utf8(buf[..nul].to_vec()).ok()
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for CfRef {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

#[cfg(target_os = "macos")]
fn ax_copy_attr(elem: &CfRef, attr: &CfRef) -> Option<CfRef> {
    let mut out: *const std::ffi::c_void = std::ptr::null();
    let err = unsafe { AXUIElementCopyAttributeValue(elem.0, attr.0, &mut out) };
    if err == 0 {
        CfRef::from_owned(out)
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn ax_copy_bool(elem: &CfRef, attr: &CfRef) -> bool {
    let Some(val) = ax_copy_attr(elem, attr) else {
        return false;
    };
    unsafe { CFGetTypeID(val.0) == CFBooleanGetTypeID() && CFBooleanGetValue(val.0) != 0 }
}

#[cfg(target_os = "macos")]
fn ax_copy_point(elem: &CfRef, attr: &CfRef) -> Option<AxPoint> {
    let val = ax_copy_attr(elem, attr)?;
    let mut pt = AxPoint::default();
    let ok = unsafe {
        AXValueGetValue(
            val.0,
            K_AX_VALUE_CGPOINT_TYPE,
            (&mut pt as *mut AxPoint).cast(),
        ) != 0
    };
    ok.then_some(pt)
}

#[cfg(target_os = "macos")]
fn ax_copy_size(elem: &CfRef, attr: &CfRef) -> Option<AxSize> {
    let val = ax_copy_attr(elem, attr)?;
    let mut sz = AxSize::default();
    let ok = unsafe {
        AXValueGetValue(
            val.0,
            K_AX_VALUE_CGSIZE_TYPE,
            (&mut sz as *mut AxSize).cast(),
        ) != 0
    };
    ok.then_some(sz)
}

#[cfg(target_os = "macos")]
/// Chromium / Electron apps (Antigravity, Cursor, Claude Desktop, Codex Desktop) do not expose
/// their internal `AXWebArea` DOM tree until `AXEnhancedUserInterface` or `AXManualAccessibility`
/// is set on the `AXApplication` element. Returns `true` if we just enabled accessibility on this
/// call (meaning Chromium may need a short moment to populate `AXWebArea`).
fn ensure_electron_accessibility(app_elem: &CfRef) -> bool {
    let Some(k_enhanced) = CfRef::from_str("AXEnhancedUserInterface") else {
        return false;
    };
    let Some(k_manual) = CfRef::from_str("AXManualAccessibility") else {
        return false;
    };
    let already_enabled = ax_copy_bool(app_elem, &k_enhanced) || ax_copy_bool(app_elem, &k_manual);
    if !already_enabled {
        unsafe {
            let _ = AXUIElementSetAttributeValue(app_elem.0, k_manual.0, kCFBooleanTrue);
            let _ = AXUIElementSetAttributeValue(app_elem.0, k_enhanced.0, kCFBooleanTrue);
        }
        return true;
    }
    false
}

#[cfg(target_os = "macos")]
fn read_focused_window_hint_macos(pid: i32) -> WindowFocusHint {
    use std::collections::{HashSet, VecDeque};

    if pid <= 0 || !unsafe { AXIsProcessTrusted() } {
        return WindowFocusHint::default();
    }
    let Some(app_elem) = CfRef::from_owned(unsafe { AXUIElementCreateApplication(pid) }) else {
        return WindowFocusHint::default();
    };
    let _ = ensure_electron_accessibility(&app_elem);
    let Some(k_focused_win) = CfRef::from_str("AXFocusedWindow") else {
        return WindowFocusHint::default();
    };
    let Some(k_main_win) = CfRef::from_str("AXMainWindow") else {
        return WindowFocusHint::default();
    };
    let Some(k_title) = CfRef::from_str("AXTitle") else {
        return WindowFocusHint::default();
    };
    let Some(k_value) = CfRef::from_str("AXValue") else {
        return WindowFocusHint::default();
    };
    let Some(k_desc) = CfRef::from_str("AXDescription") else {
        return WindowFocusHint::default();
    };
    let Some(k_role) = CfRef::from_str("AXRole") else {
        return WindowFocusHint::default();
    };
    let Some(k_selected) = CfRef::from_str("AXSelected") else {
        return WindowFocusHint::default();
    };
    let Some(k_focused) = CfRef::from_str("AXFocused") else {
        return WindowFocusHint::default();
    };
    let Some(k_position) = CfRef::from_str("AXPosition") else {
        return WindowFocusHint::default();
    };
    let Some(k_size) = CfRef::from_str("AXSize") else {
        return WindowFocusHint::default();
    };
    let Some(k_children) = CfRef::from_str("AXChildren") else {
        return WindowFocusHint::default();
    };

    let Some(win_elem) =
        ax_copy_attr(&app_elem, &k_focused_win).or_else(|| ax_copy_attr(&app_elem, &k_main_win))
    else {
        return WindowFocusHint::default();
    };

    let window_title = ax_copy_attr(&win_elem, &k_title)
        .and_then(|v| v.as_rust_string())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let win_pos = ax_copy_point(&win_elem, &k_position).unwrap_or_default();
    let win_size = ax_copy_size(&win_elem, &k_size).unwrap_or(AxSize {
        width: 1200.0,
        height: 800.0,
    });
    let main_pane_min_x = win_pos.x + (win_size.width * 0.20).clamp(180.0, 260.0);
    let header_max_y = win_pos.y + 170.0;

    let mut primary_texts = Vec::new();
    let mut visible_texts = Vec::new();
    let mut seen_primary = HashSet::new();
    let mut seen_visible = HashSet::new();
    let mut queue: VecDeque<(CfRef, u8, bool)> = VecDeque::new();
    queue.push_back((win_elem, 0, false));

    const MAX_NODES: usize = 1200;
    const MAX_DEPTH: u8 = 14;
    const MAX_PRIMARY: usize = 80;
    const MAX_VISIBLE: usize = 160;
    let mut visited = 0usize;

    while let Some((node, depth, ancestor_selected)) = queue.pop_front() {
        if visited >= MAX_NODES {
            break;
        }
        visited += 1;

        let is_selected = ancestor_selected
            || (depth > 0 && (ax_copy_bool(&node, &k_selected) || ax_copy_bool(&node, &k_focused)));

        if depth > 0 {
            let role = ax_copy_attr(&node, &k_role)
                .and_then(|v| v.as_rust_string())
                .unwrap_or_default();
            let pos = ax_copy_point(&node, &k_position);
            let in_main_pane = pos.is_some_and(|p| p.x >= main_pane_min_x);
            let in_header_band = pos.is_some_and(|p| p.y <= header_max_y);
            let is_primary = is_selected
                || (in_main_pane && in_header_band)
                || (in_main_pane && role == "AXHeading");

            for attr in [&k_title, &k_value, &k_desc] {
                if let Some(val) = ax_copy_attr(&node, attr).and_then(|v| v.as_rust_string()) {
                    let trimmed = val.trim();
                    let char_len = trimmed.chars().count();
                    if !(2..=200).contains(&char_len) {
                        continue;
                    }
                    if is_primary {
                        if primary_texts.len() < MAX_PRIMARY
                            && seen_primary.insert(trimmed.to_string())
                        {
                            primary_texts.push(trimmed.to_string());
                        }
                    } else if visible_texts.len() < MAX_VISIBLE
                        && seen_visible.insert(trimmed.to_string())
                    {
                        visible_texts.push(trimmed.to_string());
                    }
                }
            }
        }

        if depth >= MAX_DEPTH {
            continue;
        }
        if let Some(children) = ax_copy_attr(&node, &k_children) {
            unsafe {
                if CFGetTypeID(children.0) == CFArrayGetTypeID() {
                    let count = CFArrayGetCount(children.0).min(80);
                    for i in 0..count {
                        if let Some(child) =
                            CfRef::from_borrowed(CFArrayGetValueAtIndex(children.0, i))
                        {
                            queue.push_back((child, depth + 1, is_selected));
                        }
                    }
                }
            }
        }
    }

    WindowFocusHint {
        window_title,
        primary_texts,
        visible_texts,
    }
}

#[cfg(target_os = "macos")]
const K_CG_EVENT_LEFT_MOUSE_DOWN: u32 = 1;
#[cfg(target_os = "macos")]
const K_CG_EVENT_LEFT_MOUSE_UP: u32 = 2;
#[cfg(target_os = "macos")]
const K_CG_MOUSE_BUTTON_LEFT: u32 = 0;

#[derive(Debug, Clone)]
pub(crate) struct ChatInputCandidate {
    pub role: String,
    pub subrole: String,
    pub label: String,
    pub enabled: bool,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub win_x: f64,
    pub win_y: f64,
    pub win_w: f64,
    pub win_h: f64,
}

fn is_disallowed_input_label(label_lc: &str, subrole_lc: &str) -> bool {
    if subrole_lc == "axsearchfield" {
        return true;
    }
    const DISALLOWED: &[&str] = &[
        "search",
        "filter",
        "find",
        "editor content",
        "code editor",
        "terminal",
        "搜索",
        "筛选",
        "查找",
        "终端",
    ];
    DISALLOWED.iter().any(|kw| label_lc.contains(kw))
}

pub(crate) fn compute_composer_click_point(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    win_x: f64,
    win_y: f64,
    win_w: f64,
    win_h: f64,
) -> Option<(f64, f64)> {
    if !x.is_finite()
        || !y.is_finite()
        || !width.is_finite()
        || !height.is_finite()
        || width < 24.0
        || height < 12.0
    {
        return None;
    }
    let pad_x = (width * 0.1).clamp(4.0, 16.0);
    let pad_y = (height * 0.2).clamp(4.0, 10.0);
    // Click the horizontal/vertical center of the text input so we avoid any left/right
    // inline action buttons inside Chromium/Electron composer boxes.
    let rel_x = if width > pad_x * 2.0 {
        (width * 0.5).clamp(pad_x, width - pad_x)
    } else {
        width * 0.5
    };
    let rel_y = if height > pad_y * 2.0 {
        (height * 0.5).clamp(pad_y, height - pad_y)
    } else {
        height * 0.5
    };
    let cx = x + rel_x;
    let cy = y + rel_y;
    if win_w > 0.0 && win_h > 0.0 {
        if cx < win_x || cx > win_x + win_w || cy < win_y || cy > win_y + win_h {
            return None;
        }
    }
    Some((cx, cy))
}

pub(crate) fn is_chat_composer_focused_meta(
    role: &str,
    subrole: &str,
    label: &str,
    enabled: bool,
) -> bool {
    if !enabled {
        return false;
    }
    let role_lc = role.to_ascii_lowercase();
    if role_lc != "axtextarea" && role_lc != "axtextfield" {
        return false;
    }
    let subrole_lc = subrole.to_ascii_lowercase();
    let label_lc = label.to_ascii_lowercase();
    !is_disallowed_input_label(&label_lc, &subrole_lc)
}

pub(crate) fn score_chat_input_candidate(c: &ChatInputCandidate) -> Option<i32> {
    if !c.enabled || c.width < 100.0 || c.height < 18.0 {
        return None;
    }
    let role_lc = c.role.to_ascii_lowercase();
    let mut score: i32 = match role_lc.as_str() {
        "axtextarea" => 100,
        "axtextfield" => 25,
        _ => return None,
    };
    let subrole_lc = c.subrole.to_ascii_lowercase();
    let label_lc = c.label.to_ascii_lowercase();
    if is_disallowed_input_label(&label_lc, &subrole_lc) {
        return None;
    }

    const COMPOSER_CUES: &[&str] = &[
        "ask",
        "message",
        "follow",
        "chat",
        "prompt",
        "plan",
        "type",
        "send",
        "agent",
        "reply",
        "anything",
        "输入",
        "发送",
        "对话",
        "提问",
        "指令",
        "回复",
    ];
    if COMPOSER_CUES.iter().any(|kw| label_lc.contains(kw)) {
        score += 70;
    }

    let win_h = c.win_h.max(200.0);
    let win_w = c.win_w.max(300.0);
    let center_y = c.y + c.height * 0.5;
    let y_ratio = ((center_y - c.win_y) / win_h).clamp(0.0, 1.0);
    let x_ratio = ((c.x - c.win_x) / win_w).clamp(0.0, 1.0);

    // Chat composers live in the lower region of Antigravity / Cursor / Claude / Codex Desktop.
    if y_ratio >= 0.45 {
        score += 50 + (y_ratio * 40.0) as i32;
    } else if y_ratio < 0.22 {
        score -= 70;
    }

    // Penalize narrow inputs tucked inside the far-left sidebar.
    if x_ratio < 0.16 && c.width < 260.0 {
        score -= 55;
    }

    // Prefer wider composer boxes over tiny inline inputs.
    score += (c.width / 25.0).min(25.0) as i32;

    if score <= 0 {
        None
    } else {
        Some(score)
    }
}

#[cfg(target_os = "macos")]
fn read_element_input_meta(
    elem: &CfRef,
    k_role: &CfRef,
    k_subrole: &CfRef,
    k_placeholder: &CfRef,
    k_desc: &CfRef,
    k_title: &CfRef,
    k_help: &CfRef,
    k_enabled: &CfRef,
) -> (String, String, String, bool) {
    let role = ax_copy_attr(elem, k_role)
        .and_then(|v| v.as_rust_string())
        .unwrap_or_default();
    let subrole = ax_copy_attr(elem, k_subrole)
        .and_then(|v| v.as_rust_string())
        .unwrap_or_default();
    let mut parts = Vec::new();
    for attr in [k_placeholder, k_desc, k_title, k_help] {
        if let Some(text) = ax_copy_attr(elem, attr).and_then(|v| v.as_rust_string()) {
            let t = text.trim();
            if !t.is_empty() {
                parts.push(t.to_string());
            }
        }
    }
    let enabled = ax_copy_attr(elem, k_enabled)
        .map(|val| unsafe { CFGetTypeID(val.0) != CFBooleanGetTypeID() || CFBooleanGetValue(val.0) != 0 })
        .unwrap_or(true);
    (role, subrole, parts.join(" "), enabled)
}

#[cfg(target_os = "macos")]
fn post_synthetic_click_restoring_cursor(pt: AxPoint) {
    unsafe {
        let probe = CGEventCreate(std::ptr::null());
        let saved = if !probe.is_null() {
            let loc = CGEventGetLocation(probe);
            CFRelease(probe);
            Some(loc)
        } else {
            None
        };

        let down = CGEventCreateMouseEvent(
            std::ptr::null(),
            K_CG_EVENT_LEFT_MOUSE_DOWN,
            pt,
            K_CG_MOUSE_BUTTON_LEFT,
        );
        if !down.is_null() {
            CGEventPost(K_CG_HID_EVENT_TAP, down);
            CFRelease(down);
        }
        thread::sleep(Duration::from_millis(12));
        let up = CGEventCreateMouseEvent(
            std::ptr::null(),
            K_CG_EVENT_LEFT_MOUSE_UP,
            pt,
            K_CG_MOUSE_BUTTON_LEFT,
        );
        if !up.is_null() {
            CGEventPost(K_CG_HID_EVENT_TAP, up);
            CFRelease(up);
        }

        if let Some(orig) = saved {
            thread::sleep(Duration::from_millis(12));
            let _ = CGWarpMouseCursorPosition(orig);
        }
    }
}

#[cfg(target_os = "macos")]
fn ax_first_window(app_elem: &CfRef, k_focused_win: &CfRef, k_main_win: &CfRef) -> Option<CfRef> {
    if let Some(w) =
        ax_copy_attr(app_elem, k_focused_win).or_else(|| ax_copy_attr(app_elem, k_main_win))
    {
        return Some(w);
    }
    let k_windows = CfRef::from_str("AXWindows")?;
    let wins = ax_copy_attr(app_elem, &k_windows)?;
    unsafe {
        if CFGetTypeID(wins.0) == CFArrayGetTypeID() && CFArrayGetCount(wins.0) > 0 {
            return CfRef::from_borrowed(CFArrayGetValueAtIndex(wins.0, 0));
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn search_web_area_text_inputs(web_area: &CfRef) -> Vec<CfRef> {
    let (
        Some(k_param_attr),
        Some(k_dir),
        Some(v_dir_next),
        Some(k_imm),
        Some(k_limit),
        Some(k_search_key),
        Some(v_text_field_key),
    ) = (
        CfRef::from_str("AXUIElementsForSearchPredicate"),
        CfRef::from_str("AXDirection"),
        CfRef::from_str("AXDirectionNext"),
        CfRef::from_str("AXImmediateDescendantsOnly"),
        CfRef::from_str("AXResultsLimit"),
        CfRef::from_str("AXSearchKey"),
        CfRef::from_str("AXTextFieldSearchKey"),
    )
    else {
        return Vec::new();
    };

    let limit_i32: i32 = 40;
    let Some(v_limit) = CfRef::from_owned(unsafe {
        CFNumberCreate(
            std::ptr::null(),
            K_CF_NUMBER_SINT32_TYPE,
            (&limit_i32 as *const i32).cast(),
        )
    }) else {
        return Vec::new();
    };

    let keys: [*const std::ffi::c_void; 4] = [k_dir.0, k_imm.0, k_limit.0, k_search_key.0];
    let values: [*const std::ffi::c_void; 4] = [
        v_dir_next.0,
        unsafe { kCFBooleanFalse },
        v_limit.0,
        v_text_field_key.0,
    ];
    let Some(predicate) = CfRef::from_owned(unsafe {
        CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            4,
            &kCFTypeDictionaryKeyCallBacks as *const std::ffi::c_void,
            &kCFTypeDictionaryValueCallBacks as *const std::ffi::c_void,
        )
    }) else {
        return Vec::new();
    };

    let mut raw: *const std::ffi::c_void = std::ptr::null();
    let err = unsafe {
        AXUIElementCopyParameterizedAttributeValue(
            web_area.0,
            k_param_attr.0,
            predicate.0,
            &mut raw,
        )
    };
    if err != 0 || raw.is_null() {
        return Vec::new();
    }
    let Some(arr) = CfRef::from_owned(raw) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    unsafe {
        if CFGetTypeID(arr.0) == CFArrayGetTypeID() {
            let count = CFArrayGetCount(arr.0).min(40);
            for idx in 0..count {
                if let Some(el) = CfRef::from_borrowed(CFArrayGetValueAtIndex(arr.0, idx)) {
                    out.push(el);
                }
            }
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn collect_web_areas_and_native_inputs(
    win_elem: &CfRef,
    k_role: &CfRef,
    k_children: &CfRef,
) -> (Vec<CfRef>, Vec<CfRef>) {
    use std::collections::VecDeque;

    let mut web_areas = Vec::new();
    let mut native_inputs = Vec::new();
    let Some(root) = CfRef::from_borrowed(win_elem.0) else {
        return (web_areas, native_inputs);
    };
    let mut queue: VecDeque<(CfRef, usize)> = VecDeque::new();
    queue.push_back((root, 0));
    let mut visited = 0usize;
    const SHALLOW_MAX_NODES: usize = 250;
    const SHALLOW_MAX_DEPTH: usize = 16;

    while let Some((elem, depth)) = queue.pop_front() {
        if visited >= SHALLOW_MAX_NODES {
            break;
        }
        visited += 1;

        let role = ax_copy_attr(&elem, k_role)
            .and_then(|v| v.as_rust_string())
            .unwrap_or_default();
        if role == "AXWebArea" {
            web_areas.push(elem);
            continue;
        }
        if role == "AXTextArea" || role == "AXTextField" {
            if let Some(retained) = CfRef::from_borrowed(elem.0) {
                native_inputs.push(retained);
            }
        }

        if depth < SHALLOW_MAX_DEPTH {
            if let Some(children) = ax_copy_attr(&elem, k_children) {
                unsafe {
                    if CFGetTypeID(children.0) == CFArrayGetTypeID() {
                        let count = CFArrayGetCount(children.0).min(80);
                        for idx in 0..count {
                            if let Some(child_ref) =
                                CfRef::from_borrowed(CFArrayGetValueAtIndex(children.0, idx))
                            {
                                queue.push_back((child_ref, depth + 1));
                            }
                        }
                    }
                }
            }
        }
    }
    (web_areas, native_inputs)
}

#[cfg(target_os = "macos")]
fn find_best_chat_input_macos(
    app_elem: &CfRef,
    just_enabled_ax: bool,
    k_focused_win: &CfRef,
    k_main_win: &CfRef,
    k_role: &CfRef,
    k_subrole: &CfRef,
    k_placeholder: &CfRef,
    k_desc: &CfRef,
    k_title: &CfRef,
    k_help: &CfRef,
    k_enabled: &CfRef,
    k_position: &CfRef,
    k_size: &CfRef,
    k_children: &CfRef,
) -> Option<(i32, CfRef, AxPoint, AxSize, AxPoint, AxSize)> {
    use std::collections::VecDeque;

    let win_elem = ax_first_window(app_elem, k_focused_win, k_main_win)?;
    let win_pos = ax_copy_point(&win_elem, k_position).unwrap_or_default();
    let win_size = ax_copy_size(&win_elem, k_size).unwrap_or(AxSize {
        width: 1200.0,
        height: 800.0,
    });

    let mut best: Option<(i32, CfRef, AxPoint, AxSize)> = None;
    let consider = |best_slot: &mut Option<(i32, CfRef, AxPoint, AxSize)>, elem: &CfRef| {
        let (role, subrole, label, enabled) = read_element_input_meta(
            elem,
            k_role,
            k_subrole,
            k_placeholder,
            k_desc,
            k_title,
            k_help,
            k_enabled,
        );
        if role != "AXTextArea" && role != "AXTextField" {
            return;
        }
        if let (Some(pos), Some(sz)) = (
            ax_copy_point(elem, k_position),
            ax_copy_size(elem, k_size),
        ) {
            let candidate = ChatInputCandidate {
                role,
                subrole,
                label,
                enabled,
                x: pos.x,
                y: pos.y,
                width: sz.width,
                height: sz.height,
                win_x: win_pos.x,
                win_y: win_pos.y,
                win_w: win_size.width,
                win_h: win_size.height,
            };
            if let Some(score) = score_chat_input_candidate(&candidate) {
                if best_slot
                    .as_ref()
                    .is_none_or(|(prev, _, _, _)| score > *prev)
                {
                    if let Some(retained) = CfRef::from_borrowed(elem.0) {
                        *best_slot = Some((score, retained, pos, sz));
                    }
                }
            }
        }
    };

    // Fast path: find all AXWebArea containers (depth <= 16) and query Chromium/WebKit's
    // native AXUIElementsForSearchPredicate(AXTextFieldSearchKey). This jumps straight past
    // 30+ layers of React wrappers and thousands of transcript nodes in ~10ms.
    let max_attempts = if just_enabled_ax { 9 } else { 1 };
    let mut web_areas = Vec::new();
    let mut native_inputs = Vec::new();
    for attempt in 0..max_attempts {
        if attempt > 0 {
            thread::sleep(Duration::from_millis(45));
        }
        let (wa, native) = collect_web_areas_and_native_inputs(&win_elem, k_role, k_children);
        web_areas = wa;
        native_inputs = native;
        if !web_areas.is_empty() || !native_inputs.is_empty() {
            break;
        }
    }

    for elem in &native_inputs {
        consider(&mut best, elem);
    }
    for wa in &web_areas {
        for elem in search_web_area_text_inputs(wa) {
            consider(&mut best, &elem);
        }
    }

    // Deep BFS fallback for apps whose webviews or native containers don't answer SearchPredicate.
    if best.is_none() {
        let mut queue: VecDeque<(CfRef, usize)> = VecDeque::new();
        queue.push_back((win_elem, 0));
        let mut visited = 0usize;
        const MAX_NODES: usize = 3000;
        const MAX_DEPTH: usize = 48;

        while let Some((elem, depth)) = queue.pop_front() {
            if visited >= MAX_NODES {
                break;
            }
            visited += 1;
            consider(&mut best, &elem);

            if depth < MAX_DEPTH {
                if let Some(children) = ax_copy_attr(&elem, k_children) {
                    unsafe {
                        if CFGetTypeID(children.0) == CFArrayGetTypeID() {
                            let count = CFArrayGetCount(children.0).min(80);
                            for idx in 0..count {
                                if let Some(child_ref) =
                                    CfRef::from_borrowed(CFArrayGetValueAtIndex(children.0, idx))
                                {
                                    queue.push_back((child_ref, depth + 1));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    best.map(|(score, target, pos, sz)| (score, target, pos, sz, win_pos, win_size))
}

#[cfg(target_os = "macos")]
fn focus_chat_input_macos(pid: i32) -> bool {
    if pid <= 0 || !unsafe { AXIsProcessTrusted() } {
        return false;
    }
    let Some(app_elem) = CfRef::from_owned(unsafe { AXUIElementCreateApplication(pid) }) else {
        return false;
    };
    let (
        Some(k_frontmost),
        Some(k_focused_ui),
        Some(k_focused_win),
        Some(k_main_win),
        Some(k_role),
        Some(k_subrole),
        Some(k_placeholder),
        Some(k_desc),
        Some(k_title),
        Some(k_help),
        Some(k_enabled),
        Some(k_position),
        Some(k_size),
        Some(k_children),
        Some(k_focused),
        Some(k_press),
        Some(k_scroll_to_visible),
    ) = (
        CfRef::from_str("AXFrontmost"),
        CfRef::from_str("AXFocusedUIElement"),
        CfRef::from_str("AXFocusedWindow"),
        CfRef::from_str("AXMainWindow"),
        CfRef::from_str("AXRole"),
        CfRef::from_str("AXSubrole"),
        CfRef::from_str("AXPlaceholderValue"),
        CfRef::from_str("AXDescription"),
        CfRef::from_str("AXTitle"),
        CfRef::from_str("AXHelp"),
        CfRef::from_str("AXEnabled"),
        CfRef::from_str("AXPosition"),
        CfRef::from_str("AXSize"),
        CfRef::from_str("AXChildren"),
        CfRef::from_str("AXFocused"),
        CfRef::from_str("AXPress"),
        CfRef::from_str("AXScrollToVisible"),
    )
    else {
        return false;
    };

    // Wait briefly until the activated GUI app is actually frontmost so clicks never land on NoteFork.
    for _ in 0..12 {
        if ax_copy_bool(&app_elem, &k_frontmost) {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }

    // Ensure Electron / Chromium exposes its internal AXWebArea DOM tree.
    let just_enabled_ax = ensure_electron_accessibility(&app_elem);

    // 1. If a valid chat composer text input is already focused, keep it untouched.
    if let Some(focused) = ax_copy_attr(&app_elem, &k_focused_ui) {
        let (role, subrole, label, enabled) = read_element_input_meta(
            &focused,
            &k_role,
            &k_subrole,
            &k_placeholder,
            &k_desc,
            &k_title,
            &k_help,
            &k_enabled,
        );
        if is_chat_composer_focused_meta(&role, &subrole, &label, enabled) {
            return true;
        }
    }

    // 2. Discover the highest-scoring chat composer box.
    let Some((_, target_elem, pos, sz, win_pos, win_size)) = find_best_chat_input_macos(
        &app_elem,
        just_enabled_ax,
        &k_focused_win,
        &k_main_win,
        &k_role,
        &k_subrole,
        &k_placeholder,
        &k_desc,
        &k_title,
        &k_help,
        &k_enabled,
        &k_position,
        &k_size,
        &k_children,
    ) else {
        return false;
    };

    // 3. Focus via native AX first, then also dispatch a cursor-restoring click inside the
    //    composer rect when valid so Chromium rich-text editors (Lexical / ProseMirror)
    //    always initialize their DOM Selection/caret after focus was lost to a sidebar/menu.
    unsafe {
        let _ = AXUIElementPerformAction(target_elem.0, k_scroll_to_visible.0);
        let _ = AXUIElementSetAttributeValue(target_elem.0, k_focused.0, kCFBooleanTrue);
        let _ = AXUIElementPerformAction(target_elem.0, k_press.0);
    }
    thread::sleep(Duration::from_millis(25));

    if let Some((cx, cy)) = compute_composer_click_point(
        pos.x,
        pos.y,
        sz.width,
        sz.height,
        win_pos.x,
        win_pos.y,
        win_size.width,
        win_size.height,
    ) {
        post_synthetic_click_restoring_cursor(AxPoint { x: cx, y: cy });
        thread::sleep(Duration::from_millis(55));
    } else {
        thread::sleep(Duration::from_millis(30));
    }

    true
}

#[cfg(target_os = "macos")]
fn post_key_event(virtual_key: u16, flags: u64) -> Result<()> {
    for key_down in [true, false] {
        unsafe {
            let event = CGEventCreateKeyboardEvent(std::ptr::null(), virtual_key, key_down);
            if event.is_null() {
                return Err(MacOsError::CommandFailed {
                    program: "CGEventCreateKeyboardEvent".to_string(),
                    stderr: format!(
                        "failed to allocate keyboard event for key code {virtual_key}"
                    ),
                });
            }
            CGEventSetFlags(event, flags);
            CGEventPost(K_CG_HID_EVENT_TAP, event);
            CFRelease(event);
        }
    }
    Ok(())
}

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
        unsafe { AXIsProcessTrusted() }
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

fn is_uuid_like(token: &str) -> bool {
    let bytes = token.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (idx, &b) in bytes.iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

/// Collect every harness CLI process (Codex / Claude) running under `root_pid`.
/// Callers pick among them using live activity signals (a Ghostty window can host both).
pub(crate) fn extract_terminal_hint_candidates_from_ps_rows(
    root_pid: i32,
    rows: &[(i32, i32, String)],
) -> Vec<(i32, ActiveTerminalHint)> {
    use std::collections::{HashMap, VecDeque};

    let mut children_by_ppid: HashMap<i32, Vec<(i32, &str)>> = HashMap::new();
    for (pid, ppid, args) in rows {
        children_by_ppid
            .entry(*ppid)
            .or_default()
            .push((*pid, args.as_str()));
    }

    let mut queue = VecDeque::new();
    queue.push_back(root_pid);
    let mut candidates: Vec<(i32, ActiveTerminalHint)> = Vec::new();

    while let Some(curr) = queue.pop_front() {
        let Some(children) = children_by_ppid.get(&curr) else {
            continue;
        };
        for &(pid, args) in children {
            queue.push_back(pid);
            let tokens: Vec<&str> = args.split_whitespace().collect();
            let Some(first) = tokens.first() else {
                continue;
            };
            let bin = std::path::Path::new(first)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(first)
                .to_ascii_lowercase();

            if bin == "codex" {
                let is_daemon = tokens
                    .iter()
                    .any(|t| matches!(*t, "app-server" | "daemon" | "pid-update-loop"));
                if is_daemon {
                    continue;
                }
                let session_id = tokens
                    .iter()
                    .find(|t| is_uuid_like(t))
                    .map(|s| (*s).to_string());
                candidates.push((
                    pid,
                    ActiveTerminalHint {
                        harness: Some(HarnessKind::Codex),
                        session_id,
                        cwd: None,
                    },
                ));
            } else if bin == "claude" {
                let mut session_id = None;
                for i in 0..tokens.len() {
                    if matches!(tokens[i], "--resume" | "-r") {
                        if let Some(next) = tokens.get(i + 1) {
                            if !next.starts_with('-') {
                                session_id = Some((*next).to_string());
                                break;
                            }
                        }
                    } else if let Some(rest) = tokens[i].strip_prefix("--resume=") {
                        if !rest.is_empty() {
                            session_id = Some(rest.to_string());
                            break;
                        }
                    }
                }
                candidates.push((
                    pid,
                    ActiveTerminalHint {
                        harness: Some(HarnessKind::Claude),
                        session_id,
                        cwd: None,
                    },
                ));
            } else if bin == "agy" {
                let mut session_id = None;
                for i in 1..tokens.len() {
                    if matches!(tokens[i], "--conversation" | "-r" | "--resume") {
                        if let Some(next) = tokens.get(i + 1) {
                            if !next.is_empty() && !next.starts_with('-') {
                                session_id = Some((*next).to_string());
                                break;
                            }
                        }
                    } else if let Some(rest) = tokens[i]
                        .strip_prefix("--conversation=")
                        .or_else(|| tokens[i].strip_prefix("--resume="))
                    {
                        if !rest.is_empty() {
                            session_id = Some(rest.to_string());
                            break;
                        }
                    }
                }
                candidates.push((
                    pid,
                    ActiveTerminalHint {
                        harness: Some(HarnessKind::Antigravity),
                        session_id,
                        cwd: None,
                    },
                ));
            }
        }
    }

    candidates
}

#[cfg(test)]
pub(crate) fn extract_terminal_hint_from_ps_rows(
    root_pid: i32,
    rows: &[(i32, i32, String)],
) -> Option<(i32, ActiveTerminalHint)> {
    let candidates = extract_terminal_hint_candidates_from_ps_rows(root_pid, rows);
    candidates
        .iter()
        .find(|(_, hint)| hint.session_id.is_some())
        .cloned()
        .or_else(|| candidates.into_iter().next())
}

#[cfg(any(target_os = "macos", test))]
fn detect_process_cwd(pid: i32) -> Option<String> {
    let output = Command::new("lsof")
        .args(["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .find_map(|line| line.strip_prefix('n'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

#[cfg(any(target_os = "macos", test))]
fn is_session_id_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[cfg(any(target_os = "macos", test))]
struct ClaudeSessionRegistry {
    session_id: String,
    cwd: Option<String>,
    activity: Option<std::time::SystemTime>,
}

#[cfg(any(target_os = "macos", test))]
fn epoch_ms_to_system_time(ms: u64) -> Option<std::time::SystemTime> {
    if ms == 0 {
        return None;
    }
    std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_millis(ms))
}

#[cfg(any(target_os = "macos", test))]
fn take_latest(
    current: Option<std::time::SystemTime>,
    candidate: Option<std::time::SystemTime>,
) -> Option<std::time::SystemTime> {
    match (current, candidate) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

fn file_mtime(path: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// Reads the `agy` CLI's last-opened conversation for a working directory from
/// `~/.gemini/antigravity-cli/cache/last_conversations.json` (`{ cwd: conversation_id }`).
#[cfg(any(target_os = "macos", test))]
fn read_agy_cli_last_conversation(
    antigravity_cli_brain: &std::path::Path,
    cwd: &str,
) -> Option<String> {
    let cli_home = antigravity_cli_brain.parent()?;
    let path = cli_home.join("cache").join("last_conversations.json");
    let raw = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let map = value.as_object()?;
    let id = [cwd, cwd.trim_end_matches('/')]
        .into_iter()
        .find_map(|key| map.get(key).and_then(serde_json::Value::as_str))
        .map(str::trim)
        .filter(|s| is_session_id_token(s))?;
    Some(id.to_string())
}

/// Activity timestamps for an `agy` CLI conversation: presence lock, per-conversation
/// SQLite db, and transcript file mtimes under `~/.gemini/antigravity-cli/`.
#[cfg(any(target_os = "macos", test))]
fn agy_cli_session_activity_mtime(
    antigravity_cli_brain: &std::path::Path,
    session_id: &str,
) -> Option<std::time::SystemTime> {
    if !is_session_id_token(session_id) {
        return None;
    }
    let mut activity = file_mtime(
        &antigravity_cli_brain
            .join(session_id)
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl"),
    );
    if let Some(cli_home) = antigravity_cli_brain.parent() {
        activity = take_latest(
            activity,
            file_mtime(&cli_home.join("presence").join(format!("{session_id}.lock"))),
        );
        activity = take_latest(
            activity,
            file_mtime(&cli_home.join("conversations").join(format!("{session_id}.db"))),
        );
    }
    activity
}

/// Latest transcript mtime for a Claude session (`~/.claude/projects/<project>/<id>.jsonl`).
#[cfg(any(target_os = "macos", test))]
fn claude_transcript_mtime(
    claude_projects_root: &std::path::Path,
    session_id: &str,
) -> Option<std::time::SystemTime> {
    if !is_session_id_token(session_id) {
        return None;
    }
    let file_name = format!("{session_id}.jsonl");
    let entries = std::fs::read_dir(claude_projects_root).ok()?;
    entries
        .flatten()
        .filter_map(|entry| {
            std::fs::metadata(entry.path().join(&file_name))
                .ok()?
                .modified()
                .ok()
        })
        .max()
}

/// Claude Code maintains a live per-process registry at `~/.claude/sessions/<pid>.json`
/// containing the process's current `sessionId`, `cwd`, and activity timestamps. It is
/// updated when the TUI switches conversations (e.g. `/resume`), so it is fresher than
/// the launch-time argv.
#[cfg(any(target_os = "macos", test))]
fn read_claude_session_registry(
    claude_projects_root: &std::path::Path,
    child_pid: i32,
) -> Option<ClaudeSessionRegistry> {
    let claude_home = claude_projects_root.parent()?;
    let registry_path = claude_home
        .join("sessions")
        .join(format!("{child_pid}.json"));
    let file_mtime = std::fs::metadata(&registry_path)
        .ok()
        .and_then(|m| m.modified().ok());
    let raw = std::fs::read_to_string(&registry_path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    if let Some(pid) = value.get("pid").and_then(serde_json::Value::as_i64) {
        if pid != i64::from(child_pid) {
            return None;
        }
    }
    let session_id = value
        .get("sessionId")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| is_session_id_token(s))?
        .to_string();
    let cwd = value
        .get("cwd")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let mut activity = file_mtime;
    for key in ["updatedAt", "statusUpdatedAt", "promptedAt"] {
        let ts = value
            .get(key)
            .and_then(serde_json::Value::as_u64)
            .and_then(epoch_ms_to_system_time);
        activity = take_latest(activity, ts);
    }
    activity = take_latest(
        activity,
        claude_transcript_mtime(claude_projects_root, &session_id),
    );
    Some(ClaudeSessionRegistry {
        session_id,
        cwd,
        activity,
    })
}

#[cfg(any(target_os = "macos", test))]
fn codex_writer_lock_mtime(
    codex_sessions_root: &std::path::Path,
    session_id: &str,
) -> Option<std::time::SystemTime> {
    if !is_uuid_like(session_id) {
        return None;
    }
    let locks_dir = codex_sessions_root.parent()?.join("thread-writer-locks");
    std::fs::metadata(locks_dir.join(format!("{session_id}.lock")))
        .ok()?
        .modified()
        .ok()
}

/// Latest shell snapshot mtime for a Codex session (`~/.codex/shell_snapshots/<id>.<ns>.sh`).
/// Codex writes a snapshot whenever a thread becomes active (launch, resume, or in-TUI switch).
#[cfg(any(target_os = "macos", test))]
fn codex_shell_snapshot_mtime(
    codex_sessions_root: &std::path::Path,
    session_id: &str,
) -> Option<std::time::SystemTime> {
    if !is_uuid_like(session_id) {
        return None;
    }
    let snapshots_dir = codex_sessions_root.parent()?.join("shell_snapshots");
    let prefix = format!("{session_id}.");
    let entries = std::fs::read_dir(snapshots_dir).ok()?;
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            if name.starts_with(&prefix) && name.ends_with(".sh") {
                entry.metadata().ok()?.modified().ok()
            } else {
                None
            }
        })
        .max()
}

/// Latest rollout transcript mtime per Codex session id
/// (`~/.codex/sessions/YYYY/MM/DD/rollout-<ts>-<uuid>.jsonl`).
#[cfg(any(target_os = "macos", test))]
fn codex_rollout_activity(
    codex_sessions_root: &std::path::Path,
) -> std::collections::HashMap<String, std::time::SystemTime> {
    let mut activity = std::collections::HashMap::new();
    let mut stack = vec![codex_sessions_root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                stack.push(entry.path());
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Some(stem) = name.strip_suffix(".jsonl") else {
                continue;
            };
            if !stem.starts_with("rollout-") || stem.len() < 36 {
                continue;
            }
            let id = &stem[stem.len() - 36..];
            if !is_uuid_like(id) {
                continue;
            }
            let Some(mtime) = entry.metadata().ok().and_then(|m| m.modified().ok()) else {
                continue;
            };
            let slot = activity.entry(id.to_string()).or_insert(mtime);
            if mtime > *slot {
                *slot = mtime;
            }
        }
    }
    activity
}

#[cfg(any(target_os = "macos", test))]
fn codex_session_activity_mtime(
    codex_sessions_root: &std::path::Path,
    session_id: &str,
    rollouts: &std::collections::HashMap<String, std::time::SystemTime>,
) -> Option<std::time::SystemTime> {
    let lock = codex_writer_lock_mtime(codex_sessions_root, session_id);
    let snapshot = codex_shell_snapshot_mtime(codex_sessions_root, session_id);
    let rollout = rollouts.get(session_id).copied();
    take_latest(take_latest(lock, snapshot), rollout)
}

#[cfg(any(target_os = "macos", test))]
fn newest_codex_active_session(
    codex_sessions_root: &std::path::Path,
    rollouts: &std::collections::HashMap<String, std::time::SystemTime>,
) -> Option<(std::time::SystemTime, String)> {
    let Some(codex_home) = codex_sessions_root.parent() else {
        return None;
    };
    let mut best: Option<(std::time::SystemTime, String)> = None;
    let mut consider = |mtime: std::time::SystemTime, id: &str| {
        if best.as_ref().is_none_or(|(prev, _)| mtime > *prev) {
            best = Some((mtime, id.to_string()));
        }
    };

    if let Ok(entries) = std::fs::read_dir(codex_home.join("thread-writer-locks")) {
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Some(stem) = name.strip_suffix(".lock") else {
                continue;
            };
            if !is_uuid_like(stem) {
                continue;
            }
            let mtime = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            consider(mtime, stem);
        }
    }

    if let Ok(entries) = std::fs::read_dir(codex_home.join("shell_snapshots")) {
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Some((stem, _)) = name.split_once('.') else {
                continue;
            };
            if !name.ends_with(".sh") || !is_uuid_like(stem) {
                continue;
            }
            let mtime = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            consider(mtime, stem);
        }
    }

    for (id, mtime) in rollouts {
        consider(*mtime, id);
    }

    best
}

/// Refine a raw ps-derived hint using live per-process state that reflects in-TUI session
/// switches (Claude `~/.claude/sessions/<pid>.json`, Codex writer locks & shell snapshots),
/// and return the candidate's most recent activity timestamp.
#[cfg(any(target_os = "macos", test))]
fn enrich_terminal_hint_activity(
    hint: &mut ActiveTerminalHint,
    child_pid: i32,
    codex_sessions_root: &std::path::Path,
    claude_projects_root: &std::path::Path,
    antigravity_cli_brain: &std::path::Path,
    rollouts: &std::collections::HashMap<String, std::time::SystemTime>,
) -> Option<std::time::SystemTime> {
    match hint.harness {
        Some(HarnessKind::Claude) => {
            let mut activity = None;
            if let Some(registry) =
                read_claude_session_registry(claude_projects_root, child_pid)
            {
                hint.session_id = Some(registry.session_id);
                if registry.cwd.is_some() {
                    hint.cwd = registry.cwd;
                }
                activity = registry.activity;
            }
            if activity.is_none() {
                if let Some(session_id) = hint.session_id.as_deref() {
                    activity = claude_transcript_mtime(claude_projects_root, session_id);
                }
            }
            if hint.cwd.is_none() {
                hint.cwd = detect_process_cwd(child_pid);
            }
            activity
        }
        Some(HarnessKind::Codex) => {
            let newest_active = newest_codex_active_session(codex_sessions_root, rollouts);
            match hint.session_id.clone() {
                Some(cmdline_id) => {
                    let cmdline_mtime = codex_session_activity_mtime(
                        codex_sessions_root,
                        &cmdline_id,
                        rollouts,
                    );
                    if let (Some(cmdline_mtime), Some((newest_mtime, newest_id))) =
                        (cmdline_mtime, newest_active)
                    {
                        if newest_id != cmdline_id && newest_mtime > cmdline_mtime {
                            // Another Codex thread became active after the process started
                            // (in-TUI `/resume` switch) — trust the newer activity.
                            hint.session_id = Some(newest_id.clone());
                            if hint.cwd.is_none() {
                                hint.cwd = detect_process_cwd(child_pid);
                            }
                            return Some(newest_mtime);
                        }
                    }
                    cmdline_mtime
                }
                None => {
                    if hint.cwd.is_none() {
                        hint.cwd = detect_process_cwd(child_pid);
                    }
                    if let Some((mtime, newest_id)) = newest_active {
                        hint.session_id = Some(newest_id);
                        Some(mtime)
                    } else {
                        None
                    }
                }
            }
        }
        Some(HarnessKind::Antigravity) => {
            if hint.cwd.is_none() {
                hint.cwd = detect_process_cwd(child_pid);
            }
            let mut used_mapping = false;
            if let Some(cwd) = hint.cwd.as_deref() {
                if let Some(active_id) =
                    read_agy_cli_last_conversation(antigravity_cli_brain, cwd)
                {
                    hint.session_id = Some(active_id);
                    used_mapping = true;
                }
            }
            let mut activity = hint
                .session_id
                .as_deref()
                .and_then(|sid| agy_cli_session_activity_mtime(antigravity_cli_brain, sid));
            if used_mapping {
                if let Some(cli_home) = antigravity_cli_brain.parent() {
                    activity = take_latest(
                        activity,
                        file_mtime(&cli_home.join("cache").join("last_conversations.json")),
                    );
                }
            }
            activity
        }
        _ => {
            if hint.session_id.is_none() && hint.cwd.is_none() {
                hint.cwd = detect_process_cwd(child_pid);
            }
            None
        }
    }
}

#[cfg(test)]
fn enrich_terminal_hint(
    hint: &mut ActiveTerminalHint,
    child_pid: i32,
    codex_sessions_root: &std::path::Path,
    claude_projects_root: &std::path::Path,
    antigravity_cli_brain: &std::path::Path,
) {
    let rollouts = codex_rollout_activity(codex_sessions_root);
    let _ = enrich_terminal_hint_activity(
        hint,
        child_pid,
        codex_sessions_root,
        claude_projects_root,
        antigravity_cli_brain,
        &rollouts,
    );
}

/// Enrich every candidate under the terminal and keep the one with the newest activity,
/// so a Ghostty window running several harnesses selects the conversation in use.
#[cfg(any(target_os = "macos", test))]
fn pick_active_terminal_hint(
    candidates: Vec<(i32, ActiveTerminalHint)>,
    codex_sessions_root: &std::path::Path,
    claude_projects_root: &std::path::Path,
    antigravity_cli_brain: &std::path::Path,
) -> Option<(i32, ActiveTerminalHint)> {
    if candidates.len() <= 1 {
        let (pid, mut hint) = candidates.into_iter().next()?;
        let rollouts = codex_rollout_activity(codex_sessions_root);
        let _ = enrich_terminal_hint_activity(
            &mut hint,
            pid,
            codex_sessions_root,
            claude_projects_root,
            antigravity_cli_brain,
            &rollouts,
        );
        return Some((pid, hint));
    }
    let rollouts = codex_rollout_activity(codex_sessions_root);
    let mut best: Option<(i32, ActiveTerminalHint, Option<std::time::SystemTime>)> = None;
    for (pid, mut hint) in candidates {
        let activity = enrich_terminal_hint_activity(
            &mut hint,
            pid,
            codex_sessions_root,
            claude_projects_root,
            antigravity_cli_brain,
            &rollouts,
        );
        let is_newer = match (&best, activity) {
            (None, _) => true,
            (Some((_, _, None)), Some(_)) => true,
            (Some((_, _, Some(prev))), Some(cur)) => cur > *prev,
            _ => false,
        };
        if is_newer {
            best = Some((pid, hint, activity));
        }
    }
    best.map(|(pid, hint, _)| (pid, hint))
}

pub(crate) fn parse_ps_rows(stdout: &str) -> Vec<(i32, i32, String)> {
    let mut rows = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim_start();
        let Some(first_ws) = trimmed.find(char::is_whitespace) else {
            continue;
        };
        let pid_str = &trimmed[..first_ws];
        let after_pid = trimmed[first_ws..].trim_start();
        let (ppid_str, args) = match after_pid.find(char::is_whitespace) {
            Some(ws) => (&after_pid[..ws], after_pid[ws..].trim()),
            None => (after_pid, ""),
        };
        if let (Ok(pid), Ok(ppid)) = (pid_str.parse::<i32>(), ppid_str.parse::<i32>()) {
            rows.push((pid, ppid, args.to_string()));
        }
    }
    rows
}

#[cfg(target_os = "macos")]
pub fn detect_ghostty_active_session_hint(
    terminal_pid: i32,
    codex_sessions_root: &std::path::Path,
    claude_projects_root: &std::path::Path,
    antigravity_cli_brain: &std::path::Path,
) -> ActiveTerminalHint {
    let Ok(output) = Command::new("ps")
        .args(["-axww", "-o", "pid=,ppid=,args="])
        .output()
    else {
        return ActiveTerminalHint::default();
    };
    if !output.status.success() {
        return ActiveTerminalHint::default();
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let rows = parse_ps_rows(&stdout);

    // Search descendants of the focused terminal PID first; for iTerm2 (whose shells live under
    // detached `iTermServer` daemons with ppid=1), also check `iTermServer` roots when needed.
    let mut candidates = extract_terminal_hint_candidates_from_ps_rows(terminal_pid, &rows);
    if candidates.is_empty() {
        let is_iterm = rows
            .iter()
            .find(|(pid, _, _)| *pid == terminal_pid)
            .is_some_and(|(_, _, args)| args.to_ascii_lowercase().contains("iterm"));
        if is_iterm {
            for (srv_pid, _, _) in rows
                .iter()
                .filter(|(_, _, args)| args.contains("iTermServer"))
            {
                candidates.extend(extract_terminal_hint_candidates_from_ps_rows(
                    *srv_pid, &rows,
                ));
            }
        }
    }

    match pick_active_terminal_hint(
        candidates,
        codex_sessions_root,
        claude_projects_root,
        antigravity_cli_brain,
    ) {
        Some((_, hint)) => hint,
        None => ActiveTerminalHint::default(),
    }
}

#[cfg(not(target_os = "macos"))]
pub fn detect_ghostty_active_session_hint(
    _ghostty_pid: i32,
    _codex_sessions_root: &std::path::Path,
    _claude_projects_root: &std::path::Path,
    _antigravity_cli_brain: &std::path::Path,
) -> ActiveTerminalHint {
    ActiveTerminalHint::default()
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

#[cfg(target_os = "macos")]
fn run_checked(program: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(program).args(args).output()?;
    if !out.status.success() {
        return Err(MacOsError::CommandFailed {
            program: program.to_string(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
fn parse_frontmost_output(raw: &str) -> Option<FrontmostApp> {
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
fn spawn_iterm2_via_applescript(cwd: &str, command: &str) -> Result<()> {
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
fn spawn_apple_terminal_via_applescript(cwd: &str, command: &str) -> Result<()> {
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
fn spawn_ghostty_via_applescript(cwd: &str, command: &str) -> Result<()> {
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

pub fn is_session_running(
    cmdlines: &[String],
    harness: HarnessKind,
    session_id: &str,
) -> bool {
    if session_id.is_empty() || matches!(harness, HarnessKind::Cursor) {
        return false;
    }

    cmdlines
        .iter()
        .any(|line| cmdline_matches_session(line, harness, session_id))
}

fn cmdline_matches_session(line: &str, harness: HarnessKind, session_id: &str) -> bool {
    let tokens = tokenize_cmdline(line);
    let Some(first) = tokens.first() else {
        return false;
    };
    let bin = basename(first);

    match harness {
        HarnessKind::Claude => {
            let is_claude_bin = bin == "claude"
                || (matches!(bin, "node" | "bun")
                    && tokens
                        .get(1)
                        .is_some_and(|arg| arg.contains("claude-code") || basename(arg) == "claude" || basename(arg) == "claude.js"));
            if !is_claude_bin {
                return false;
            }
            let resume_eq = format!("--resume={session_id}");
            let session_eq = format!("--session-id={session_id}");
            tokens[1..]
                .windows(2)
                .any(|w| matches!(w[0].as_str(), "--resume" | "-r" | "--session-id") && w[1] == session_id)
                || tokens[1..].iter().any(|tok| tok == &resume_eq || tok == &session_eq)
        }
        HarnessKind::Codex => {
            let is_codex_bin = bin == "codex"
                || (matches!(bin, "node" | "bun")
                    && tokens.get(1).is_some_and(|arg| arg.contains("codex")));
            if !is_codex_bin {
                return false;
            }
            let resume_eq = format!("--resume={session_id}");
            tokens[1..]
                .windows(2)
                .any(|w| matches!(w[0].as_str(), "resume" | "--resume") && w[1] == session_id)
                || tokens[1..].iter().any(|tok| tok == &resume_eq)
        }
        HarnessKind::Antigravity => {
            if bin != "agy" {
                return false;
            }
            let conv_eq = format!("--conversation={session_id}");
            let resume_eq = format!("--resume={session_id}");
            tokens[1..]
                .windows(2)
                .any(|w| {
                    matches!(w[0].as_str(), "--conversation" | "-r" | "--resume")
                        && w[1] == session_id
                })
                || tokens[1..]
                    .iter()
                    .any(|tok| tok == &conv_eq || tok == &resume_eq)
        }
        HarnessKind::Cursor => false,
    }
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn tokenize_cmdline(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    let mut in_single = false;
    let mut in_double = false;
    let mut has_token = false;

    while let Some(ch) = chars.next() {
        match ch {
            '\\' if !in_single => {
                if let Some(next) = chars.next() {
                    cur.push(next);
                    has_token = true;
                }
            }
            '\'' if !in_double => {
                in_single = !in_single;
                has_token = true;
            }
            '"' if !in_single => {
                in_double = !in_double;
                has_token = true;
            }
            c if c.is_whitespace() && !in_single && !in_double => {
                if has_token {
                    tokens.push(std::mem::take(&mut cur));
                    has_token = false;
                }
            }
            c => {
                cur.push(c);
                has_token = true;
            }
        }
    }

    if has_token {
        tokens.push(cur);
    }
    tokens
}

pub fn is_terminal_app(app: &FrontmostApp) -> bool {
    let bid = app.bundle_id.to_ascii_lowercase();
    let name = app.name.to_ascii_lowercase();
    bid.contains("ghostty")
        || name.contains("ghostty")
        || bid == "com.googlecode.iterm2"
        || bid.contains("iterm")
        || name.contains("iterm")
        || bid == "com.apple.terminal"
        || name == "terminal"
        || bid.contains("dev.warp")
        || name == "warp"
        || bid.contains("wezterm")
        || name.contains("wezterm")
        || bid.contains("kovidgoyal.kitty")
        || name == "kitty"
        || bid.contains("alacritty")
        || name.contains("alacritty")
        || bid.contains("microsoft.vscode")
        || name.contains("visual studio code")
        || name == "code"
}

pub fn is_codex_desktop_app(app: &FrontmostApp) -> bool {
    let bid = app.bundle_id.to_ascii_lowercase();
    let name = app.name.to_ascii_lowercase();
    bid == CODEX_DESKTOP_BUNDLE_ID
        || bid.contains("openai.codex")
        || name == "codex"
        || name.contains("codex desktop")
}

pub fn is_claude_desktop_app(app: &FrontmostApp) -> bool {
    let bid = app.bundle_id.to_ascii_lowercase();
    let name = app.name.to_ascii_lowercase();
    bid == CLAUDE_DESKTOP_BUNDLE_ID
        || bid.contains("anthropic.claude")
        || name == "claude"
        || name.contains("claude desktop")
}

pub fn is_gui_chat_host(app: &FrontmostApp) -> bool {
    let bid = app.bundle_id.to_ascii_lowercase();
    let name = app.name.to_ascii_lowercase();
    bid.contains("antigravity")
        || name.contains("antigravity")
        || bid == CURSOR_BUNDLE_ID
        || bid.contains("cursor")
        || name.contains("cursor")
        || name.contains("grok build")
        || is_codex_desktop_app(app)
        || is_claude_desktop_app(app)
}

pub fn app_matches_harness(app: &FrontmostApp, harness: HarnessKind) -> bool {
    let bid = app.bundle_id.to_ascii_lowercase();
    let name = app.name.to_ascii_lowercase();
    match harness {
        HarnessKind::Antigravity => {
            bid.contains("antigravity")
                || name.contains("antigravity")
                || is_terminal_app(app)
        }
        HarnessKind::Cursor => {
            bid == CURSOR_BUNDLE_ID
                || bid.contains("cursor")
                || name.contains("cursor")
                || name.contains("grok build")
        }
        HarnessKind::Claude => is_terminal_app(app) || is_claude_desktop_app(app),
        HarnessKind::Codex => is_terminal_app(app) || is_codex_desktop_app(app),
    }
}

pub fn default_app_for_harness_with_terminal(
    harness: HarnessKind,
    terminal: TerminalApp,
) -> FrontmostApp {
    match harness {
        HarnessKind::Antigravity => FrontmostApp {
            bundle_id: ANTIGRAVITY_BUNDLE_ID.to_string(),
            pid: 0,
            name: "Antigravity".to_string(),
        },
        HarnessKind::Cursor => FrontmostApp {
            bundle_id: CURSOR_BUNDLE_ID.to_string(),
            pid: 0,
            name: "Cursor".to_string(),
        },
        HarnessKind::Claude | HarnessKind::Codex => terminal.as_frontmost_app(),
    }
}

pub fn default_app_for_harness(harness: HarnessKind) -> FrontmostApp {
    default_app_for_harness_with_terminal(harness, TerminalApp::Ghostty)
}

/// Resolve the effective target application & matched session id for feedback dispatch.
///
/// - When NoteFork was summoned from a host app compatible with the viewed session's harness
///   (any supported terminal or Codex/Claude Desktop for Claude/Codex, Antigravity for Antigravity,
///   Cursor/Grok Build for Cursor), keep the captured `summoned_app` so feedback pastes right back
///   into the app the user summoned from.
/// - When NoteFork was summoned from an unrelated app (e.g., Chrome, Finder, Slack), from a
///   different harness, or without a captured app, route feedback to the viewed session's
///   canonical host harness app (or configured default terminal for Claude/Codex).
pub fn resolve_dispatch_target_with_terminal(
    viewed_harness: Option<HarnessKind>,
    summoned_app: Option<FrontmostApp>,
    summoned_session_id: Option<String>,
    viewed_session_id: &str,
    default_terminal: TerminalApp,
) -> (Option<FrontmostApp>, Option<String>) {
    let Some(harness) = viewed_harness else {
        return (summoned_app, summoned_session_id);
    };
    if let Some(app) = summoned_app.as_ref() {
        if app_matches_harness(app, harness) {
            // For GUI chat apps (Antigravity / Cursor / Codex Desktop / Claude Desktop)
            // and `agy` CLI sessions hosted in a terminal, only enforce the mismatch guard
            // when we positively identified the exact open chat.
            if summoned_session_id.is_none()
                && (is_gui_chat_host(app)
                    || (harness == HarnessKind::Antigravity && is_terminal_app(app)))
            {
                return (summoned_app, Some(viewed_session_id.to_string()));
            }
            return (summoned_app, summoned_session_id);
        }
    }
    (
        Some(default_app_for_harness_with_terminal(
            harness,
            default_terminal,
        )),
        Some(viewed_session_id.to_string()),
    )
}

pub fn resolve_dispatch_target(
    viewed_harness: Option<HarnessKind>,
    summoned_app: Option<FrontmostApp>,
    summoned_session_id: Option<String>,
    viewed_session_id: &str,
) -> (Option<FrontmostApp>, Option<String>) {
    resolve_dispatch_target_with_terminal(
        viewed_harness,
        summoned_app,
        summoned_session_id,
        viewed_session_id,
        TerminalApp::Ghostty,
    )
}

pub fn is_session_mismatch(
    viewed_session_id: &str,
    summoned_session_id: Option<&str>,
    summoned_app: Option<&FrontmostApp>,
    force_paste: bool,
) -> bool {
    if force_paste {
        return false;
    }
    match summoned_session_id {
        Some(summoned) => summoned != viewed_session_id,
        None => summoned_app.is_some(),
    }
}

pub fn dispatch_feedback(driver: &dyn PlatformDriver, req: DispatchRequest) -> DispatchResult {
    dispatch_feedback_with_hook(driver, req, || {})
}

pub fn dispatch_feedback_with_hook(
    driver: &dyn PlatformDriver,
    req: DispatchRequest,
    on_before_switch: impl FnOnce(),
) -> DispatchResult {
    if is_session_mismatch(
        &req.viewed_session_id,
        req.summoned_session_id.as_deref(),
        req.summoned_app.as_ref(),
        req.force_paste,
    ) {
        let target_app = req.summoned_app.map(|a| a.name);
        return DispatchResult {
            status: DispatchStatus::SessionMismatch,
            message: "Viewing a different session than the one active when NoteFork was summoned."
                .to_string(),
            target_app,
            copied_to_clipboard: false,
            batch_id: None,
        };
    }

    if !driver.is_accessibility_trusted() {
        let target_app = req.summoned_app.as_ref().map(|a| a.name.clone());
        let (copied, message) = match driver.set_clipboard(&req.formatted_text) {
            Ok(()) => (
                true,
                "macOS Accessibility permission is required for auto-paste. Feedback was copied to clipboard."
                    .to_string(),
            ),
            Err(err) => (
                false,
                format!(
                    "macOS Accessibility permission is required for auto-paste, and failed to copy feedback to clipboard: {err}"
                ),
            ),
        };
        return DispatchResult {
            status: DispatchStatus::AccessibilityMissing,
            message,
            target_app,
            copied_to_clipboard: copied,
            batch_id: None,
        };
    }

    if let Err(err) = driver.set_clipboard(&req.formatted_text) {
        return DispatchResult {
            status: DispatchStatus::CopiedOnly,
            message: format!("Failed to copy feedback to clipboard: {err}"),
            target_app: req.summoned_app.map(|a| a.name),
            copied_to_clipboard: false,
            batch_id: None,
        };
    }

    let Some(app) = req.summoned_app else {
        return DispatchResult {
            status: DispatchStatus::CopiedOnly,
            message: "Feedback copied to clipboard (no target app captured).".to_string(),
            target_app: None,
            copied_to_clipboard: true,
            batch_id: None,
        };
    };

    on_before_switch();

    if let Err(err) = driver.activate_app(&app.bundle_id) {
        return DispatchResult {
            status: DispatchStatus::CopiedOnly,
            message: format!(
                "Feedback copied to clipboard, but failed to activate {}: {err}",
                app.name
            ),
            target_app: Some(app.name),
            copied_to_clipboard: true,
            batch_id: None,
        };
    }

    if is_gui_chat_host(&app) {
        let _ = driver.focus_chat_input(&app);
    }

    if let Err(err) = driver.send_paste(req.auto_enter) {
        return DispatchResult {
            status: DispatchStatus::CopiedOnly,
            message: format!(
                "Feedback copied to clipboard, but failed to paste into {}: {err}",
                app.name
            ),
            target_app: Some(app.name),
            copied_to_clipboard: true,
            batch_id: None,
        };
    }

    DispatchResult {
        status: DispatchStatus::Sent,
        message: if req.auto_enter {
            format!("Sent feedback to {} and pressed Enter.", app.name)
        } else {
            format!("Pasted feedback into {}.", app.name)
        },
        target_app: Some(app.name),
        copied_to_clipboard: true,
        batch_id: None,
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    struct MockState {
        frontmost: Option<FrontmostApp>,
        trusted: bool,
        clipboard_writes: Vec<String>,
        activated_apps: Vec<String>,
        focused_chat_apps: Vec<String>,
        paste_calls: Vec<bool>,
        cmd_n_calls: usize,
        running_cmdlines: Vec<String>,
        spawned_ghostty: Vec<(String, String)>,
        opened_accessibility_settings: usize,
        revealed_paths: Vec<String>,
    }

    struct MockDriver {
        state: Mutex<MockState>,
    }

    impl MockDriver {
        fn new(trusted: bool) -> Self {
            Self {
                state: Mutex::new(MockState {
                    trusted,
                    ..MockState::default()
                }),
            }
        }
    }

    impl PlatformDriver for MockDriver {
        fn frontmost_app(&self) -> Option<FrontmostApp> {
            self.state.lock().unwrap().frontmost.clone()
        }

        fn is_accessibility_trusted(&self) -> bool {
            self.state.lock().unwrap().trusted
        }

        fn set_clipboard(&self, text: &str) -> Result<()> {
            self.state
                .lock()
                .unwrap()
                .clipboard_writes
                .push(text.to_string());
            Ok(())
        }

        fn activate_app(&self, bundle_id: &str) -> Result<()> {
            self.state
                .lock()
                .unwrap()
                .activated_apps
                .push(bundle_id.to_string());
            Ok(())
        }

        fn focus_chat_input(&self, app: &FrontmostApp) -> bool {
            self.state
                .lock()
                .unwrap()
                .focused_chat_apps
                .push(app.bundle_id.clone());
            true
        }

        fn send_paste(&self, auto_enter: bool) -> Result<()> {
            self.state.lock().unwrap().paste_calls.push(auto_enter);
            Ok(())
        }

        fn send_cmd_n(&self) -> Result<()> {
            self.state.lock().unwrap().cmd_n_calls += 1;
            Ok(())
        }

        fn list_running_cmdlines(&self) -> Result<Vec<String>> {
            Ok(self.state.lock().unwrap().running_cmdlines.clone())
        }

        fn spawn_ghostty(&self, cwd: &str, command: &str) -> Result<()> {
            self.state
                .lock()
                .unwrap()
                .spawned_ghostty
                .push((cwd.to_string(), command.to_string()));
            Ok(())
        }

        fn open_accessibility_settings(&self) -> Result<()> {
            self.state.lock().unwrap().opened_accessibility_settings += 1;
            Ok(())
        }

        fn reveal_in_finder(&self, path: &str) -> Result<()> {
            self.state
                .lock()
                .unwrap()
                .revealed_paths
                .push(path.to_string());
            Ok(())
        }
    }

    fn ghostty_app() -> FrontmostApp {
        FrontmostApp {
            bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
            pid: 4242,
            name: "Ghostty".to_string(),
        }
    }

    #[test]
    fn shell_quoting_handles_spaces_quotes_and_unicode() {
        let evil_id = "abc'def ghi; $(touch /tmp/pwn) 笔记";
        let claude_cmd = build_shell_resume_command(HarnessKind::Claude, evil_id).unwrap();
        assert_eq!(
            claude_cmd,
            "claude --resume 'abc'\\''def ghi; $(touch /tmp/pwn) 笔记'"
        );

        let codex_cmd = build_shell_resume_command(HarnessKind::Codex, "sess-123").unwrap();
        assert_eq!(codex_cmd, "codex resume 'sess-123'");

        assert!(build_shell_resume_command(HarnessKind::Antigravity, "conv-1").is_err());
        assert!(build_shell_resume_command(HarnessKind::Claude, "").is_err());
        assert!(build_shell_resume_command(HarnessKind::Claude, "bad\nid").is_err());

        let args = build_ghostty_args("/Users/a b/c'd/笔记", "claude --resume abc");
        assert_eq!(args[0], "-na");
        assert_eq!(args[1], "Ghostty.app");
        assert_eq!(args[2], "--args");
        assert_eq!(args[3], "--working-directory=/Users/a b/c'd/笔记");
        assert!(
            !args.iter().any(|a| a == "-e" || a == "/bin/zsh"),
            "must never pass bare `-e /bin/zsh` args that trigger macOS file-open prompts"
        );
        let initial_cmd = args[4]
            .strip_prefix("--initial-command=shell:")
            .expect("uses --initial-command=shell:");
        assert!(initial_cmd.starts_with("/bin/zsh -ic "));

        let syntax = Command::new("/bin/sh")
            .args(["-n", "-c", initial_cmd])
            .output()
            .expect("run sh -n");
        assert!(
            syntax.status.success(),
            "shell syntax failed: {}",
            String::from_utf8_lossy(&syntax.stderr)
        );
        let resume_syntax = Command::new("/bin/sh")
            .args(["-n", "-c", &claude_cmd])
            .output()
            .expect("run sh -n on resume cmd");
        assert!(
            resume_syntax.status.success(),
            "resume shell syntax failed: {}",
            String::from_utf8_lossy(&resume_syntax.stderr)
        );

        let bare_args = build_ghostty_args("/Users/a b/c'd/笔记", "");
        assert_eq!(
            bare_args,
            vec![
                "-na",
                "Ghostty.app",
                "--args",
                "--working-directory=/Users/a b/c'd/笔记"
            ]
        );
    }

    #[test]
    fn dispatch_feedback_returns_accessibility_missing_and_copies_clipboard() {
        let driver = MockDriver::new(false);
        let res = dispatch_feedback(
            &driver,
            DispatchRequest {
                viewed_session_id: "s-1".to_string(),
                summoned_session_id: Some("s-1".to_string()),
                summoned_app: Some(ghostty_app()),
                formatted_text: "Review feedback: fix bug".to_string(),
                auto_enter: false,
                force_paste: false,
            },
        );

        assert_eq!(res.status, DispatchStatus::AccessibilityMissing);
        assert!(res.copied_to_clipboard);
        assert_eq!(res.target_app.as_deref(), Some("Ghostty"));
        assert!(res.batch_id.is_none());

        let state = driver.state.lock().unwrap();
        assert_eq!(state.clipboard_writes, vec!["Review feedback: fix bug"]);
        assert!(
            state.activated_apps.is_empty(),
            "overlay must stay visible (do not switch apps) when Accessibility is missing"
        );
        assert!(
            state.paste_calls.is_empty(),
            "send_paste must NOT be called when Accessibility is missing"
        );
    }

    #[test]
    fn dispatch_feedback_guards_session_mismatch_unless_forced() {
        let driver = MockDriver::new(true);
        let blocked = dispatch_feedback(
            &driver,
            DispatchRequest {
                viewed_session_id: "s-browsed".to_string(),
                summoned_session_id: Some("s-summoned".to_string()),
                summoned_app: Some(ghostty_app()),
                formatted_text: "Wrong target?".to_string(),
                auto_enter: false,
                force_paste: false,
            },
        );
        assert_eq!(blocked.status, DispatchStatus::SessionMismatch);
        assert!(!blocked.copied_to_clipboard);
        {
            let state = driver.state.lock().unwrap();
            assert!(state.clipboard_writes.is_empty());
            assert!(state.activated_apps.is_empty());
            assert!(state.paste_calls.is_empty());
        }

        let forced = dispatch_feedback(
            &driver,
            DispatchRequest {
                viewed_session_id: "s-browsed".to_string(),
                summoned_session_id: Some("s-summoned".to_string()),
                summoned_app: Some(ghostty_app()),
                formatted_text: "Paste anyway".to_string(),
                auto_enter: false,
                force_paste: true,
            },
        );
        assert_eq!(forced.status, DispatchStatus::Sent);
        assert!(forced.copied_to_clipboard);
        let state = driver.state.lock().unwrap();
        assert_eq!(state.clipboard_writes, vec!["Paste anyway"]);
        assert_eq!(state.activated_apps, vec![GHOSTTY_BUNDLE_ID]);
        assert_eq!(state.paste_calls, vec![false]);
    }

    #[test]
    fn dispatch_feedback_guards_unmatched_summoned_app_when_session_id_is_none() {
        let driver = MockDriver::new(true);
        let finder = FrontmostApp {
            bundle_id: "com.apple.finder".to_string(),
            pid: 99,
            name: "Finder".to_string(),
        };
        let blocked = dispatch_feedback(
            &driver,
            DispatchRequest {
                viewed_session_id: "s-viewed".to_string(),
                summoned_session_id: None,
                summoned_app: Some(finder),
                formatted_text: "Do not paste into Finder".to_string(),
                auto_enter: false,
                force_paste: false,
            },
        );
        assert_eq!(blocked.status, DispatchStatus::SessionMismatch);
        assert!(!blocked.copied_to_clipboard);
        assert!(driver.state.lock().unwrap().activated_apps.is_empty());
        assert!(driver.state.lock().unwrap().paste_calls.is_empty());

        let no_app = dispatch_feedback(
            &driver,
            DispatchRequest {
                viewed_session_id: "s-viewed".to_string(),
                summoned_session_id: None,
                summoned_app: None,
                formatted_text: "Copy only".to_string(),
                auto_enter: false,
                force_paste: false,
            },
        );
        assert_eq!(no_app.status, DispatchStatus::CopiedOnly);
        assert!(no_app.copied_to_clipboard);
    }

    #[test]
    fn dispatch_feedback_respects_auto_enter_flag() {
        let driver_no_enter = MockDriver::new(true);
        let r1 = dispatch_feedback(
            &driver_no_enter,
            DispatchRequest {
                viewed_session_id: "s-1".to_string(),
                summoned_session_id: Some("s-1".to_string()),
                summoned_app: Some(ghostty_app()),
                formatted_text: "draft 1".to_string(),
                auto_enter: false,
                force_paste: false,
            },
        );
        assert_eq!(r1.status, DispatchStatus::Sent);
        assert_eq!(driver_no_enter.state.lock().unwrap().paste_calls, vec![false]);

        let driver_enter = MockDriver::new(true);
        let r2 = dispatch_feedback(
            &driver_enter,
            DispatchRequest {
                viewed_session_id: "s-1".to_string(),
                summoned_session_id: Some("s-1".to_string()),
                summoned_app: Some(ghostty_app()),
                formatted_text: "draft 2".to_string(),
                auto_enter: true,
                force_paste: false,
            },
        );
        assert_eq!(r2.status, DispatchStatus::Sent);
        assert_eq!(driver_enter.state.lock().unwrap().paste_calls, vec![true]);
    }

    #[test]
    fn duplicate_writer_guard_detects_active_claude_and_codex_sessions() {
        let cmdlines = vec![
            "/opt/homebrew/bin/claude --resume claude-123 --model sonnet".to_string(),
            "node /usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js --resume=claude-node".to_string(),
            "claude --resume 'claude-quoted'".to_string(),
            "/opt/homebrew/bin/codex resume codex-789".to_string(),
            "node /opt/codex/bin/codex.js --profile dev resume codex-node".to_string(),
            "/Users/u/.local/bin/agy --conversation=conv-123".to_string(),
            "grep claude --resume fake-grep".to_string(),
            "vim /Users/u/.claude/projects/p/claude-vim.jsonl".to_string(),
            "claude --resume claude-1234".to_string(),
            "codex resume codex-7890".to_string(),
        ];

        assert!(is_session_running(&cmdlines, HarnessKind::Claude, "claude-123"));
        assert!(is_session_running(&cmdlines, HarnessKind::Claude, "claude-node"));
        assert!(is_session_running(&cmdlines, HarnessKind::Claude, "claude-quoted"));
        assert!(is_session_running(&cmdlines, HarnessKind::Codex, "codex-789"));
        assert!(is_session_running(&cmdlines, HarnessKind::Codex, "codex-node"));
        assert!(is_session_running(&cmdlines, HarnessKind::Antigravity, "conv-123"));

        // Exact-token match must reject prefix collisions, wrong harnesses, and non-harness processes.
        assert!(!is_session_running(&cmdlines, HarnessKind::Claude, "claude-12"));
        assert!(!is_session_running(&cmdlines, HarnessKind::Codex, "codex-78"));
        assert!(!is_session_running(&cmdlines, HarnessKind::Codex, "claude-123"));
        assert!(!is_session_running(&cmdlines, HarnessKind::Claude, "codex-789"));
        assert!(!is_session_running(&cmdlines, HarnessKind::Claude, "fake-grep"));
        assert!(!is_session_running(&cmdlines, HarnessKind::Claude, "claude-vim"));
        assert!(!is_session_running(&cmdlines, HarnessKind::Antigravity, "claude-123"));
        assert!(!is_session_running(&cmdlines, HarnessKind::Antigravity, "conv-12"));
        assert!(!is_session_running(&cmdlines, HarnessKind::Claude, ""));
    }

    #[test]
    fn parses_frontmost_app_output_safely() {
        let parsed = parse_frontmost_output("com.mitchellh.ghostty\t1234\tGhostty\n").unwrap();
        assert_eq!(parsed.bundle_id, "com.mitchellh.ghostty");
        assert_eq!(parsed.pid, 1234);
        assert_eq!(parsed.name, "Ghostty");
        assert!(parse_frontmost_output("").is_none());
        assert!(parse_frontmost_output("\tnot-a-pid\tApp").is_none());
    }

    #[test]
    fn extracts_ghostty_codex_and_claude_hints_from_process_tree() {
        let rows = vec![
            (100, 1, "/Applications/Ghostty.app/Contents/MacOS/ghostty".to_string()),
            (101, 100, "-zsh".to_string()),
            (
                102,
                101,
                "codex resume 01a278eb-95d3-7ee2-af0a-805ac2ad95b1 --dangerously-bypass".to_string(),
            ),
            (
                200,
                1,
                "/Users/u/.codex/bin/codex app-server --remote-control".to_string(),
            ),
        ];
        let (pid, hint) = extract_terminal_hint_from_ps_rows(100, &rows).unwrap();
        assert_eq!(pid, 102);
        assert_eq!(hint.harness, Some(HarnessKind::Codex));
        assert_eq!(
            hint.session_id.as_deref(),
            Some("01a278eb-95d3-7ee2-af0a-805ac2ad95b1")
        );

        let claude_rows = vec![
            (300, 1, "/Applications/Ghostty.app/Contents/MacOS/ghostty".to_string()),
            (301, 300, "-zsh".to_string()),
            (302, 301, "/opt/homebrew/bin/claude --resume claude-abc-123".to_string()),
        ];
        let (cpid, chint) = extract_terminal_hint_from_ps_rows(300, &claude_rows).unwrap();
        assert_eq!(cpid, 302);
        assert_eq!(chint.harness, Some(HarnessKind::Claude));
        assert_eq!(chint.session_id.as_deref(), Some("claude-abc-123"));
    }

    #[test]
    fn claude_session_registry_overrides_stale_cmdline_resume_uuid() {
        let dir = tempfile::tempdir().unwrap();
        let claude_projects_root = dir.path().join(".claude").join("projects");
        let sessions_dir = dir.path().join(".claude").join("sessions");
        std::fs::create_dir_all(&claude_projects_root).unwrap();
        std::fs::create_dir_all(&sessions_dir).unwrap();
        let codex_sessions_root = dir.path().join(".codex").join("sessions");

        let live_id = "0b33478a-fdfd-49ef-ace1-810fa2cdcb6d";
        let stale_id = "11111111-2222-7333-8444-555555555555";
        std::fs::write(
            sessions_dir.join("4242.json"),
            serde_json::json!({
                "pid": 4242,
                "sessionId": live_id,
                "cwd": "/Users/dev/notefork"
            })
            .to_string(),
        )
        .unwrap();

        // argv still names the originally resumed session; the live registry has the
        // session the TUI switched to via `/resume`.
        let mut hint = ActiveTerminalHint {
            harness: Some(HarnessKind::Claude),
            session_id: Some(stale_id.to_string()),
            cwd: None,
        };
        enrich_terminal_hint(
            &mut hint,
            4242,
            &codex_sessions_root,
            &claude_projects_root,
            std::path::Path::new(""),
        );
        assert_eq!(hint.session_id.as_deref(), Some(live_id));
        assert_eq!(hint.cwd.as_deref(), Some("/Users/dev/notefork"));

        // Registry entry belonging to another pid is ignored.
        std::fs::write(
            sessions_dir.join("4242.json"),
            serde_json::json!({ "pid": 9999, "sessionId": live_id }).to_string(),
        )
        .unwrap();
        let mut stale_hint = ActiveTerminalHint {
            harness: Some(HarnessKind::Claude),
            session_id: Some(stale_id.to_string()),
            cwd: None,
        };
        enrich_terminal_hint(
            &mut stale_hint,
            4242,
            &codex_sessions_root,
            &claude_projects_root,
            std::path::Path::new(""),
        );
        assert_eq!(stale_hint.session_id.as_deref(), Some(stale_id));

        // Missing registry (older Claude Code builds) keeps the argv-derived hint.
        std::fs::remove_file(sessions_dir.join("4242.json")).unwrap();
        let mut legacy_hint = ActiveTerminalHint {
            harness: Some(HarnessKind::Claude),
            session_id: Some(stale_id.to_string()),
            cwd: None,
        };
        enrich_terminal_hint(
            &mut legacy_hint,
            4242,
            &codex_sessions_root,
            &claude_projects_root,
            std::path::Path::new(""),
        );
        assert_eq!(legacy_hint.session_id.as_deref(), Some(stale_id));
    }

    #[test]
    fn codex_newer_writer_activity_overrides_stale_cmdline_resume_uuid() {
        let dir = tempfile::tempdir().unwrap();
        let codex_home = dir.path().join(".codex");
        let codex_sessions_root = codex_home.join("sessions");
        let locks_dir = codex_home.join("thread-writer-locks");
        let snapshots_dir = codex_home.join("shell_snapshots");
        let claude_projects_root = dir.path().join(".claude").join("projects");
        std::fs::create_dir_all(&codex_sessions_root).unwrap();
        std::fs::create_dir_all(&locks_dir).unwrap();
        std::fs::create_dir_all(&snapshots_dir).unwrap();

        let old_id = "11111111-2222-7333-8444-555555555555";
        let new_id = "0b33478a-fdfd-49ef-ace1-810fa2cdcb6d";
        let now = std::time::SystemTime::now();
        let set_mtime = |path: &std::path::Path, mtime: std::time::SystemTime| {
            let file = std::fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap();
            file.set_modified(mtime).unwrap();
        };
        let old_lock = locks_dir.join(format!("{old_id}.lock"));
        let new_lock = locks_dir.join(format!("{new_id}.lock"));
        std::fs::write(&old_lock, b"").unwrap();
        std::fs::write(&new_lock, b"").unwrap();
        set_mtime(&old_lock, now - std::time::Duration::from_secs(30));
        set_mtime(&new_lock, now - std::time::Duration::from_secs(10));

        // cmdline `codex resume old_id`, but new_id has newer writer-lock activity.
        let mut hint = ActiveTerminalHint {
            harness: Some(HarnessKind::Codex),
            session_id: Some(old_id.to_string()),
            cwd: None,
        };
        enrich_terminal_hint(
            &mut hint,
            4242,
            &codex_sessions_root,
            &claude_projects_root,
            std::path::Path::new(""),
        );
        assert_eq!(hint.session_id.as_deref(), Some(new_id));

        // When old_id becomes the newest writer again, argv is kept.
        set_mtime(&old_lock, now);
        let mut hint2 = ActiveTerminalHint {
            harness: Some(HarnessKind::Codex),
            session_id: Some(old_id.to_string()),
            cwd: None,
        };
        enrich_terminal_hint(
            &mut hint2,
            4242,
            &codex_sessions_root,
            &claude_projects_root,
            std::path::Path::new(""),
        );
        assert_eq!(hint2.session_id.as_deref(), Some(old_id));

        // A shell snapshot written for new_id also counts as newer activity evidence.
        set_mtime(&old_lock, now - std::time::Duration::from_secs(60));
        set_mtime(&new_lock, now - std::time::Duration::from_secs(40));
        let snapshot = snapshots_dir.join(format!("{new_id}.1798121664149405000.sh"));
        std::fs::write(&snapshot, b"# snapshot").unwrap();
        set_mtime(&snapshot, now);
        let mut hint3 = ActiveTerminalHint {
            harness: Some(HarnessKind::Codex),
            session_id: Some(old_id.to_string()),
            cwd: None,
        };
        enrich_terminal_hint(
            &mut hint3,
            4242,
            &codex_sessions_root,
            &claude_projects_root,
            std::path::Path::new(""),
        );
        assert_eq!(hint3.session_id.as_deref(), Some(new_id));
    }

    #[test]
    fn picks_most_recently_active_harness_when_ghostty_runs_codex_and_claude_together() {
        let dir = tempfile::tempdir().unwrap();
        let claude_home = dir.path().join(".claude");
        let claude_projects_root = claude_home.join("projects");
        let claude_project_dir = claude_projects_root.join("-workspace-notefork");
        let claude_sessions_dir = claude_home.join("sessions");
        let codex_home = dir.path().join(".codex");
        let codex_sessions_root = codex_home.join("sessions");
        let codex_day_dir = codex_sessions_root.join("2026/12/24");
        let locks_dir = codex_home.join("thread-writer-locks");
        for dir_path in [
            &claude_project_dir,
            &claude_sessions_dir,
            &codex_day_dir,
            &locks_dir,
        ] {
            std::fs::create_dir_all(dir_path).unwrap();
        }

        let rows = parse_ps_rows(
            "\
100 1 /Applications/Ghostty.app/Contents/MacOS/ghostty
101 100 -/bin/zsh
102 101 codex resume 01a278eb-95d3-7ee2-af0a-805ac2ad95b1 --dangerously-bypass
103 100 -/bin/zsh
104 103 claude
",
        );
        let codex_id = "01a278eb-95d3-7ee2-af0a-805ac2ad95b1";
        let claude_id = "0b33478a-fdfd-49ef-ace1-810fa2cdcb6d";
        let now = std::time::SystemTime::now();
        let set_mtime = |path: &std::path::Path, mtime: std::time::SystemTime| {
            let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
            file.set_modified(mtime).unwrap();
        };
        let claude_ts = now - std::time::Duration::from_secs(10);
        let codex_ts = now - std::time::Duration::from_secs(60);
        let claude_ts_ms = claude_ts
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;

        let registry_path = claude_sessions_dir.join("104.json");
        std::fs::write(
            &registry_path,
            serde_json::json!({
                "pid": 104,
                "sessionId": claude_id,
                "cwd": "/workspace/notefork",
                "updatedAt": claude_ts_ms
            })
            .to_string(),
        )
        .unwrap();
        set_mtime(&registry_path, claude_ts);
        let transcript_path = claude_project_dir.join(format!("{claude_id}.jsonl"));
        std::fs::write(&transcript_path, b"{}\n").unwrap();
        set_mtime(&transcript_path, claude_ts);

        let lock_path = locks_dir.join(format!("{codex_id}.lock"));
        std::fs::write(&lock_path, b"").unwrap();
        set_mtime(&lock_path, codex_ts);
        let rollout_path = codex_day_dir.join(format!(
            "rollout-2026-12-15T00-57-17-{codex_id}.jsonl"
        ));
        std::fs::write(&rollout_path, b"{}\n").unwrap();
        set_mtime(&rollout_path, codex_ts);

        // Codex appears first in process-tree order, but Claude was active more recently.
        let candidates = extract_terminal_hint_candidates_from_ps_rows(100, &rows);
        assert_eq!(candidates.len(), 2);
        let (pid, hint) = pick_active_terminal_hint(
            candidates.clone(),
            &codex_sessions_root,
            &claude_projects_root,
            std::path::Path::new(""),
        )
        .unwrap();
        assert_eq!(pid, 104);
        assert_eq!(hint.harness, Some(HarnessKind::Claude));
        assert_eq!(hint.session_id.as_deref(), Some(claude_id));
        assert_eq!(hint.cwd.as_deref(), Some("/workspace/notefork"));

        // When Codex rolls out newer activity than Claude, Codex wins instead.
        let newer = now - std::time::Duration::from_secs(2);
        set_mtime(&rollout_path, newer);
        set_mtime(&transcript_path, codex_ts);
        set_mtime(&registry_path, codex_ts);
        let (pid, hint) = pick_active_terminal_hint(
            candidates,
            &codex_sessions_root,
            &claude_projects_root,
            std::path::Path::new(""),
        )
        .unwrap();
        assert_eq!(pid, 102);
        assert_eq!(hint.harness, Some(HarnessKind::Codex));
        assert_eq!(hint.session_id.as_deref(), Some(codex_id));
    }

    #[test]
    fn detects_agy_cli_hints_and_resolves_last_conversation_mapping() {
        let dir = tempfile::tempdir().unwrap();
        let cli_home = dir.path().join(".gemini/antigravity-cli");
        let brain = cli_home.join("brain");
        let conv_id = "34305e88-c7e0-467d-89dc-352aa78dde49";
        let stale_id = "11111111-2222-7333-8444-555555555555";
        std::fs::create_dir_all(cli_home.join("cache")).unwrap();
        std::fs::create_dir_all(cli_home.join("presence")).unwrap();
        std::fs::create_dir_all(&brain).unwrap();
        std::fs::write(
            cli_home.join("cache").join("last_conversations.json"),
            serde_json::json!({
                "/workspace/notefork": conv_id,
                "/workspace/other/": stale_id
            })
            .to_string(),
        )
        .unwrap();

        let rows = parse_ps_rows(
            "\
100 1 /Applications/Ghostty.app/Contents/MacOS/ghostty
101 100 -/bin/zsh
102 101 agy --conversation=34305e88-c7e0-467d-89dc-352aa78dde49
103 100 -/bin/zsh
104 103 agy --conversation 11111111-2222-7333-8444-555555555555
",
        );
        let candidates = extract_terminal_hint_candidates_from_ps_rows(100, &rows);
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].1.harness, Some(HarnessKind::Antigravity));
        assert_eq!(candidates[0].1.session_id.as_deref(), Some(conv_id));
        assert_eq!(candidates[1].1.session_id.as_deref(), Some(stale_id));

        let codex_root = dir.path().join(".codex/sessions");
        let claude_root = dir.path().join(".claude/projects");

        // last_conversations.json wins over a stale launch-time `--conversation` id.
        let mut hint = ActiveTerminalHint {
            harness: Some(HarnessKind::Antigravity),
            session_id: Some(stale_id.to_string()),
            cwd: Some("/workspace/notefork".to_string()),
        };
        enrich_terminal_hint(&mut hint, 4242, &codex_root, &claude_root, &brain);
        assert_eq!(hint.session_id.as_deref(), Some(conv_id));

        // Bare `agy` with no argv id resolves through last_conversations.json too.
        let mut bare = ActiveTerminalHint {
            harness: Some(HarnessKind::Antigravity),
            session_id: None,
            cwd: Some("/workspace/notefork".to_string()),
        };
        enrich_terminal_hint(&mut bare, 4242, &codex_root, &claude_root, &brain);
        assert_eq!(bare.session_id.as_deref(), Some(conv_id));

        // Unknown cwd keeps the argv-derived session id.
        let mut unknown = ActiveTerminalHint {
            harness: Some(HarnessKind::Antigravity),
            session_id: Some(stale_id.to_string()),
            cwd: Some("/workspace/unknown".to_string()),
        };
        enrich_terminal_hint(&mut unknown, 4242, &codex_root, &claude_root, &brain);
        assert_eq!(unknown.session_id.as_deref(), Some(stale_id));
    }

    #[test]
    fn picks_agy_cli_when_its_activity_is_newest_among_ghostty_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let claude_home = dir.path().join(".claude");
        let claude_projects_root = claude_home.join("projects");
        let claude_project_dir = claude_projects_root.join("-workspace-notefork");
        let claude_sessions_dir = claude_home.join("sessions");
        let cli_home = dir.path().join(".gemini/antigravity-cli");
        let agy_brain = cli_home.join("brain");
        for path in [
            &claude_project_dir,
            &claude_sessions_dir,
            &cli_home.join("cache"),
            &cli_home.join("presence"),
            &agy_brain,
        ] {
            std::fs::create_dir_all(path).unwrap();
        }
        let codex_root = dir.path().join(".codex/sessions");

        let claude_id = "0b33478a-fdfd-49ef-ace1-810fa2cdcb6d";
        let agy_id = "34305e88-c7e0-467d-89dc-352aa78dde49";
        let now = std::time::SystemTime::now();
        let set_mtime = |path: &std::path::Path, mtime: std::time::SystemTime| {
            let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
            file.set_modified(mtime).unwrap();
        };
        let ms = |t: std::time::SystemTime| {
            t.duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis() as u64
        };
        let old = now - std::time::Duration::from_secs(60);
        let agy_newer = now - std::time::Duration::from_secs(10);

        let registry_path = claude_sessions_dir.join("102.json");
        std::fs::write(
            &registry_path,
            serde_json::json!({
                "pid": 102,
                "sessionId": claude_id,
                "cwd": "/workspace/notefork",
                "updatedAt": ms(old)
            })
            .to_string(),
        )
        .unwrap();
        set_mtime(&registry_path, old);
        let transcript = claude_project_dir.join(format!("{claude_id}.jsonl"));
        std::fs::write(&transcript, b"{}\n").unwrap();
        set_mtime(&transcript, old);

        let last_convs = cli_home.join("cache").join("last_conversations.json");
        std::fs::write(
            &last_convs,
            serde_json::json!({ "/workspace/notefork": agy_id }).to_string(),
        )
        .unwrap();
        set_mtime(&last_convs, agy_newer);
        let presence = cli_home.join("presence").join(format!("{agy_id}.lock"));
        std::fs::write(&presence, b"").unwrap();
        set_mtime(&presence, agy_newer);

        let candidates = vec![
            (
                102,
                ActiveTerminalHint {
                    harness: Some(HarnessKind::Claude),
                    session_id: None,
                    cwd: None,
                },
            ),
            (
                103,
                ActiveTerminalHint {
                    harness: Some(HarnessKind::Antigravity),
                    session_id: None,
                    cwd: Some("/workspace/notefork".to_string()),
                },
            ),
        ];

        // agy CLI was active more recently than Claude.
        let (pid, hint) = pick_active_terminal_hint(
            candidates.clone(),
            &codex_root,
            &claude_projects_root,
            &agy_brain,
        )
        .unwrap();
        assert_eq!(pid, 103);
        assert_eq!(hint.harness, Some(HarnessKind::Antigravity));
        assert_eq!(hint.session_id.as_deref(), Some(agy_id));

        // When Claude becomes newer, Claude wins instead.
        let claude_newer = now - std::time::Duration::from_secs(2);
        std::fs::write(
            &registry_path,
            serde_json::json!({
                "pid": 102,
                "sessionId": claude_id,
                "cwd": "/workspace/notefork",
                "updatedAt": ms(claude_newer)
            })
            .to_string(),
        )
        .unwrap();
        set_mtime(&registry_path, claude_newer);
        set_mtime(&transcript, claude_newer);
        set_mtime(&last_convs, old);
        set_mtime(&presence, old);
        let (pid, hint) = pick_active_terminal_hint(
            candidates,
            &codex_root,
            &claude_projects_root,
            &agy_brain,
        )
        .unwrap();
        assert_eq!(pid, 102);
        assert_eq!(hint.harness, Some(HarnessKind::Claude));
        assert_eq!(hint.session_id.as_deref(), Some(claude_id));
    }

    #[test]
    fn terminal_antigravity_cli_dispatches_to_summoned_terminal_without_false_mismatch() {
        let ghostty = FrontmostApp {
            bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
            pid: 501,
            name: "Ghostty".to_string(),
        };
        let (target, sid) = resolve_dispatch_target_with_terminal(
            Some(HarnessKind::Antigravity),
            Some(ghostty),
            None,
            "agy-cli-1",
            TerminalApp::ITerm2,
        );
        assert_eq!(target.as_ref().map(|a| a.name.as_str()), Some("Ghostty"));
        assert_eq!(sid.as_deref(), Some("agy-cli-1"));
        assert!(!is_session_mismatch(
            "agy-cli-1",
            sid.as_deref(),
            target.as_ref(),
            false
        ));
    }

    #[test]
    fn resolve_dispatch_target_routes_non_harness_summon_to_viewed_session_harness() {
        let chrome = FrontmostApp {
            bundle_id: "com.google.Chrome".to_string(),
            pid: 500,
            name: "Google Chrome".to_string(),
        };
        let ghostty = FrontmostApp {
            bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
            pid: 501,
            name: "Ghostty".to_string(),
        };
        let grok_build = FrontmostApp {
            bundle_id: CURSOR_BUNDLE_ID.to_string(),
            pid: 502,
            name: "Grok Build".to_string(),
        };

        // Summoned from Chrome while viewing Cursor -> routes directly to Cursor (never Chrome)
        let (target, sid) =
            resolve_dispatch_target(Some(HarnessKind::Cursor), Some(chrome.clone()), None, "cur-1");
        assert_eq!(target.as_ref().map(|a| a.bundle_id.as_str()), Some(CURSOR_BUNDLE_ID));
        assert_eq!(target.as_ref().map(|a| a.name.as_str()), Some("Cursor"));
        assert_eq!(sid.as_deref(), Some("cur-1"));

        // Summoned from Chrome while viewing Antigravity -> routes to Antigravity
        let (target, sid) = resolve_dispatch_target(
            Some(HarnessKind::Antigravity),
            Some(chrome.clone()),
            None,
            "agy-1",
        );
        assert_eq!(
            target.as_ref().map(|a| a.bundle_id.as_str()),
            Some(ANTIGRAVITY_BUNDLE_ID)
        );
        assert_eq!(target.as_ref().map(|a| a.name.as_str()), Some("Antigravity"));
        assert_eq!(sid.as_deref(), Some("agy-1"));

        // Summoned from Chrome while viewing Codex -> routes to Ghostty
        let (target, sid) =
            resolve_dispatch_target(Some(HarnessKind::Codex), Some(chrome), None, "codex-1");
        assert_eq!(
            target.as_ref().map(|a| a.bundle_id.as_str()),
            Some(GHOSTTY_BUNDLE_ID)
        );
        assert_eq!(target.as_ref().map(|a| a.name.as_str()), Some("Ghostty"));
        assert_eq!(sid.as_deref(), Some("codex-1"));

        // Summoned from Ghostty (running s-other) while viewing Claude s-viewed -> preserves mismatch guard
        let (target, sid) = resolve_dispatch_target(
            Some(HarnessKind::Claude),
            Some(ghostty),
            Some("s-other".to_string()),
            "s-viewed",
        );
        assert_eq!(target.as_ref().map(|a| a.name.as_str()), Some("Ghostty"));
        assert_eq!(sid.as_deref(), Some("s-other"));

        // Summoned from Grok Build (Cursor bundle ID) while viewing Cursor -> preserves "Grok Build" name
        let (target, sid) = resolve_dispatch_target(
            Some(HarnessKind::Cursor),
            Some(grok_build),
            Some("cur-1".to_string()),
            "cur-1",
        );
        assert_eq!(target.as_ref().map(|a| a.name.as_str()), Some("Grok Build"));
        assert_eq!(sid.as_deref(), Some("cur-1"));

        // Summoned from Antigravity with non-exact match (summoned_session_id == None) ->
        // does NOT trigger bogus session mismatch guard when sending to viewed Antigravity chat
        let agy = FrontmostApp {
            bundle_id: ANTIGRAVITY_BUNDLE_ID.to_string(),
            pid: 503,
            name: "Antigravity".to_string(),
        };
        let (target, sid) =
            resolve_dispatch_target(Some(HarnessKind::Antigravity), Some(agy), None, "agy-copied");
        assert_eq!(target.as_ref().map(|a| a.name.as_str()), Some("Antigravity"));
        assert_eq!(sid.as_deref(), Some("agy-copied"));

        // Summoned from iTerm2 / Warp / VS Code while viewing Codex -> keeps that exact terminal
        let iterm2 = FrontmostApp {
            bundle_id: ITERM2_BUNDLE_ID.to_string(),
            pid: 504,
            name: "iTerm2".to_string(),
        };
        let (target, sid) = resolve_dispatch_target_with_terminal(
            Some(HarnessKind::Codex),
            Some(iterm2),
            Some("codex-1".to_string()),
            "codex-1",
            TerminalApp::Ghostty,
        );
        assert_eq!(target.as_ref().map(|a| a.name.as_str()), Some("iTerm2"));
        assert_eq!(sid.as_deref(), Some("codex-1"));

        // Summoned from Codex Desktop with non-exact match -> keeps Codex Desktop without false mismatch
        let codex_desktop = FrontmostApp {
            bundle_id: CODEX_DESKTOP_BUNDLE_ID.to_string(),
            pid: 505,
            name: "Codex".to_string(),
        };
        let (target, sid) = resolve_dispatch_target_with_terminal(
            Some(HarnessKind::Codex),
            Some(codex_desktop.clone()),
            None,
            "codex-2",
            TerminalApp::Ghostty,
        );
        assert_eq!(target.as_ref().map(|a| a.bundle_id.as_str()), Some(CODEX_DESKTOP_BUNDLE_ID));
        assert_eq!(sid.as_deref(), Some("codex-2"));

        // Codex Desktop does NOT match Claude session -> falls back to configured default terminal
        let (target, _) = resolve_dispatch_target_with_terminal(
            Some(HarnessKind::Claude),
            Some(codex_desktop),
            None,
            "claude-1",
            TerminalApp::ITerm2,
        );
        assert_eq!(target.as_ref().map(|a| a.name.as_str()), Some("iTerm2"));
        assert_eq!(target.as_ref().map(|a| a.bundle_id.as_str()), Some(ITERM2_BUNDLE_ID));
    }

    #[test]
    fn parse_ps_rows_preserves_multi_space_padding_and_full_command_args() {
        let raw_ps = "\
 4863     1 /System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal
93670     1 /Applications/Ghostty.app/Contents/MacOS/ghostty
93672 93670 /usr/bin/login -flp wenzhang /bin/bash --noprofile --norc -c exec -l /bin/zsh
93674 93672 -/bin/zsh
14468 93674 codex resume 01a278eb-95d3-7ee2-af0a-805ac2ad95b1 --dangerously-bypass-approvals-and-sandbox
24344     1 /Users/wenzhang/.codex/bin/codex app-server daemon pid-update-loop
";
        let rows = parse_ps_rows(raw_ps);
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[0].0, 4863);
        assert_eq!(rows[0].1, 1);
        assert!(rows[0].2.ends_with("Terminal"));

        let (pid, hint) =
            extract_terminal_hint_from_ps_rows(93670, &rows).expect("detects codex under Ghostty");
        assert_eq!(pid, 14468);
        assert_eq!(hint.harness, Some(HarnessKind::Codex));
        assert_eq!(
            hint.session_id.as_deref(),
            Some("01a278eb-95d3-7ee2-af0a-805ac2ad95b1")
        );

        // Terminal.app (4863) has no running CLI children -> returns None (not Ghostty's codex)
        assert!(extract_terminal_hint_from_ps_rows(4863, &rows).is_none());
    }

    #[test]
    fn scores_chat_composer_above_sidebar_search_and_code_editor_and_focuses_gui_hosts() {
        let sidebar_search = ChatInputCandidate {
            role: "AXTextField".to_string(),
            subrole: "AXSearchField".to_string(),
            label: "Search conversations".to_string(),
            enabled: true,
            x: 20.0,
            y: 80.0,
            width: 210.0,
            height: 28.0,
            win_x: 0.0,
            win_y: 0.0,
            win_w: 1440.0,
            win_h: 900.0,
        };
        let code_editor = ChatInputCandidate {
            role: "AXTextArea".to_string(),
            subrole: String::new(),
            label: "Editor content".to_string(),
            enabled: true,
            x: 280.0,
            y: 120.0,
            width: 650.0,
            height: 600.0,
            win_x: 0.0,
            win_y: 0.0,
            win_w: 1440.0,
            win_h: 900.0,
        };
        let chat_composer = ChatInputCandidate {
            role: "AXTextArea".to_string(),
            subrole: String::new(),
            label: "Ask anything...".to_string(),
            enabled: true,
            x: 960.0,
            y: 760.0,
            width: 440.0,
            height: 84.0,
            win_x: 0.0,
            win_y: 0.0,
            win_w: 1440.0,
            win_h: 900.0,
        };

        assert!(score_chat_input_candidate(&sidebar_search).is_none());
        assert!(score_chat_input_candidate(&code_editor).is_none());
        let integrated_terminal = ChatInputCandidate {
            role: "AXTextArea".to_string(),
            subrole: String::new(),
            label: "Terminal 1, zsh".to_string(),
            enabled: true,
            x: 280.0,
            y: 660.0,
            width: 650.0,
            height: 200.0,
            win_x: 0.0,
            win_y: 0.0,
            win_w: 1440.0,
            win_h: 900.0,
        };
        assert!(score_chat_input_candidate(&integrated_terminal).is_none());
        let composer_score =
            score_chat_input_candidate(&chat_composer).expect("composer should score positively");
        assert!(composer_score >= 200);

        let (cx, cy) = compute_composer_click_point(449.0, 632.0, 758.0, 40.0, 0.0, 25.0, 1280.0, 708.0)
            .expect("valid composer click point");
        assert!((449.0..449.0 + 758.0).contains(&cx));
        assert!((632.0..632.0 + 40.0).contains(&cy));
        assert!(compute_composer_click_point(2000.0, 632.0, 758.0, 40.0, 0.0, 25.0, 1280.0, 708.0).is_none());

        assert!(!is_chat_composer_focused_meta("AXButton", "", "Sidebar", true));
        assert!(!is_chat_composer_focused_meta("AXTextArea", "", "Editor content", true));
        assert!(!is_chat_composer_focused_meta("AXTextArea", "", "Terminal 1, zsh", true));
        assert!(is_chat_composer_focused_meta("AXTextArea", "", "Message input", true));

        // dispatch_feedback calls focus_chat_input for Antigravity & Cursor, but not Ghostty
        let driver = MockDriver::new(true);
        let agy_res = dispatch_feedback(
            &driver,
            DispatchRequest {
                viewed_session_id: "agy-1".to_string(),
                summoned_session_id: Some("agy-1".to_string()),
                summoned_app: Some(FrontmostApp {
                    bundle_id: ANTIGRAVITY_BUNDLE_ID.to_string(),
                    pid: 777,
                    name: "Antigravity".to_string(),
                }),
                formatted_text: "hello".to_string(),
                auto_enter: false,
                force_paste: false,
            },
        );
        assert_eq!(agy_res.status, DispatchStatus::Sent);

        let ghostty_res = dispatch_feedback(
            &driver,
            DispatchRequest {
                viewed_session_id: "codex-1".to_string(),
                summoned_session_id: Some("codex-1".to_string()),
                summoned_app: Some(FrontmostApp {
                    bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
                    pid: 888,
                    name: "Ghostty".to_string(),
                }),
                formatted_text: "hello".to_string(),
                auto_enter: false,
                force_paste: false,
            },
        );
        assert_eq!(ghostty_res.status, DispatchStatus::Sent);

        let state = driver.state.lock().unwrap();
        assert_eq!(state.focused_chat_apps, vec![ANTIGRAVITY_BUNDLE_ID.to_string()]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires live Antigravity desktop window and macOS Accessibility permission"]
    fn live_probe_antigravity_chat_input_discovery() {
        let out = Command::new("osascript")
            .args([
                "-l",
                "JavaScript",
                "-e",
                r#"ObjC.import("AppKit"); const apps = $.NSWorkspace.sharedWorkspace.runningApplications; let pid = 0; for (let i = 0; i < apps.count; i++) { const a = apps.objectAtIndex(i); if (a.bundleIdentifier && ObjC.unwrap(a.bundleIdentifier) === "com.google.antigravity") { pid = a.processIdentifier; break; } } String(pid);"#,
            ])
            .output()
            .expect("osascript find Antigravity pid");
        let pid: i32 = String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse()
            .expect("Antigravity pid must be numeric");
        assert!(pid > 0, "Antigravity must be running");
        let app_elem = CfRef::from_owned(unsafe { AXUIElementCreateApplication(pid) })
            .expect("AXUIElementCreateApplication");
        let just_enabled = ensure_electron_accessibility(&app_elem);
        let (
            k_focused_win,
            k_main_win,
            k_role,
            k_subrole,
            k_placeholder,
            k_desc,
            k_title,
            k_help,
            k_enabled,
            k_position,
            k_size,
            k_children,
        ) = (
            CfRef::from_str("AXFocusedWindow").unwrap(),
            CfRef::from_str("AXMainWindow").unwrap(),
            CfRef::from_str("AXRole").unwrap(),
            CfRef::from_str("AXSubrole").unwrap(),
            CfRef::from_str("AXPlaceholderValue").unwrap(),
            CfRef::from_str("AXDescription").unwrap(),
            CfRef::from_str("AXTitle").unwrap(),
            CfRef::from_str("AXHelp").unwrap(),
            CfRef::from_str("AXEnabled").unwrap(),
            CfRef::from_str("AXPosition").unwrap(),
            CfRef::from_str("AXSize").unwrap(),
            CfRef::from_str("AXChildren").unwrap(),
        );
        let found = find_best_chat_input_macos(
            &app_elem,
            just_enabled,
            &k_focused_win,
            &k_main_win,
            &k_role,
            &k_subrole,
            &k_placeholder,
            &k_desc,
            &k_title,
            &k_help,
            &k_enabled,
            &k_position,
            &k_size,
            &k_children,
        );
        let (score, target, pos, sz, win_pos, win_size) =
            found.expect("should discover Antigravity chat composer");
        let (role, subrole, label, enabled) = read_element_input_meta(
            &target,
            &k_role,
            &k_subrole,
            &k_placeholder,
            &k_desc,
            &k_title,
            &k_help,
            &k_enabled,
        );
        let click = compute_composer_click_point(
            pos.x,
            pos.y,
            sz.width,
            sz.height,
            win_pos.x,
            win_pos.y,
            win_size.width,
            win_size.height,
        );
        eprintln!(
            "discovered composer: score={score} role={role} subrole={subrole} label={label:?} enabled={enabled} rect=({:.0},{:.0} {:.0}x{:.0}) click={click:?}",
            pos.x, pos.y, sz.width, sz.height
        );
        assert_eq!(role, "AXTextArea");
        assert!(click.is_some());
    }
}
