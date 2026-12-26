#[cfg(target_os = "macos")]
use std::thread;
#[cfg(target_os = "macos")]
use std::time::Duration;

#[cfg(target_os = "macos")]
use super::{MacOsError, Result, WindowFocusHint};

#[cfg(target_os = "macos")]
pub(crate) fn is_ax_trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

/// Ask macOS to register the current bundle in Privacy & Security -> Accessibility
/// (especially helpful after an unsigned update resets the stale TCC entry) and
/// return whether Accessibility trust is already granted.
#[cfg(target_os = "macos")]
pub(crate) fn prompt_ax_trust() -> bool {
    unsafe {
        let keys = [kAXTrustedCheckOptionPrompt];
        let values = [kCFBooleanTrue];
        let Some(opts) = CfRef::from_owned(CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            &kCFTypeDictionaryKeyCallBacks as *const _,
            &kCFTypeDictionaryValueCallBacks as *const _,
        )) else {
            return AXIsProcessTrusted();
        };
        AXIsProcessTrustedWithOptions(opts.0)
    }
}

#[cfg(target_os = "macos")]
pub(crate) const FOCUS_SETTLE_DELAY: Duration = Duration::from_millis(80);
#[cfg(target_os = "macos")]
pub(crate) const AUTO_ENTER_DEBOUNCE: Duration = Duration::from_millis(120);
#[cfg(target_os = "macos")]
pub(crate) const NEW_CHAT_SETTLE_DELAY: Duration = Duration::from_millis(220);

#[cfg(target_os = "macos")]
pub(crate) const K_CG_EVENT_FLAG_MASK_COMMAND: u64 = 0x0010_0000;
#[cfg(target_os = "macos")]
const K_CG_HID_EVENT_TAP: u32 = 0;
#[cfg(target_os = "macos")]
pub(crate) const K_VK_ANSI_V: u16 = 9;
#[cfg(target_os = "macos")]
pub(crate) const K_VK_ANSI_N: u16 = 45;
#[cfg(target_os = "macos")]
pub(crate) const K_VK_RETURN: u16 = 36;

#[cfg(target_os = "macos")]
#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: *const std::ffi::c_void) -> bool;
    static kAXTrustedCheckOptionPrompt: *const std::ffi::c_void;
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
pub(crate) fn read_focused_window_hint_macos(pid: i32) -> WindowFocusHint {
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
pub(crate) fn focus_chat_input_macos(pid: i32) -> bool {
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
pub(crate) fn post_key_event(virtual_key: u16, flags: u64) -> Result<()> {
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


#[cfg(all(test, target_os = "macos"))]
mod ax_live_tests {
    use std::process::Command;

    use super::*;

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
