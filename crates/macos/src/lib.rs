//! Safe API over the small AppKit boundary required by KeyGen's native host.

/// Composition events contain only bounded, owned UTF-8; no Cocoa object escapes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextInputEvent {
    Preedit(String),
    Commit(String),
    Cancel,
}

/// Main-thread-only owner of the native input client. AppKit validates the
/// window identity on attachment; the retained view uses a weak window link,
/// so closing the window before this guard is dropped remains safe.
/// What an assistive reader (VoiceOver) is told about the edited text: the
/// app draws the text itself, so the input view stands in for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextAccessibility {
    pub label: String,
    pub value: String,
    /// The selection as (anchor, caret) in characters (Unicode scalars) of
    /// `value`; equal is a bare caret.
    pub selection: (u32, u32),
    /// The edited area: content-local logical points, top-left origin.
    pub frame: [f64; 4],
}

impl TextAccessibility {
    /// The selection in UTF-16 code units (start, length), as AppKit counts.
    pub fn utf16_range(&self) -> (usize, usize) {
        let (a, b) = (
            self.selection.0.min(self.selection.1),
            self.selection.0.max(self.selection.1),
        );
        let units = |chars: u32| -> usize {
            self.value
                .chars()
                .take(chars as usize)
                .map(char::len_utf16)
                .sum()
        };
        (units(a), units(b) - units(a))
    }

    /// The caret's line, counting line breaks before it (zero-based).
    pub fn caret_line(&self) -> usize {
        self.value
            .chars()
            .take(self.selection.1 as usize)
            .filter(|c| *c == '\n')
            .count()
    }
}

pub struct TextInput {
    #[cfg(target_os = "macos")]
    handle: std::ptr::NonNull<core::ffi::c_void>,
    enabled: bool,
    accessibility: Option<TextAccessibility>,
    _main_thread: std::marker::PhantomData<std::rc::Rc<()>>,
}

impl TextInput {
    pub fn attach(window_identity: usize) -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        {
            // Only this module calls the compiled AppKit adapter. Its lifetime
            // is owned here, and !Send/!Sync keeps all subsequent calls local.
            let handle = std::ptr::NonNull::new(unsafe { kg_text_input_attach(window_identity) })
                .ok_or("cannot attach native text input to this main-thread window")?;
            Ok(Self {
                handle,
                enabled: false,
                accessibility: None,
                _main_thread: std::marker::PhantomData,
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = window_identity;
            Err("native composition adapter is unavailable on this platform".into())
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Coordinates are content-local logical points, with a top-left origin.
    pub fn set_caret(&mut self, caret: Option<[f64; 4]>) {
        let caret = caret.filter(|r| r.iter().all(|v| v.is_finite()) && r[2] > 0.0 && r[3] > 0.0);
        self.enabled = caret.is_some();
        #[cfg(target_os = "macos")]
        {
            let [x, y, width, height] = caret.unwrap_or([0.0, 0.0, 1.0, 1.0]);
            unsafe { kg_text_input_set(self.handle.as_ptr(), self.enabled, x, y, width, height) };
        }
    }

    /// Tells VoiceOver what the edited text is; `None` hides the element.
    /// Crosses into AppKit only when something changed.
    pub fn set_accessibility(&mut self, accessibility: Option<TextAccessibility>) {
        if accessibility == self.accessibility {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            let shown = accessibility.clone().unwrap_or_default();
            let (start, length) = shown.utf16_range();
            let [x, y, width, height] = shown.frame;
            unsafe {
                kg_text_input_accessibility(
                    self.handle.as_ptr(),
                    accessibility.is_some(),
                    shown.label.as_ptr(),
                    shown.label.len(),
                    shown.value.as_ptr(),
                    shown.value.len(),
                    start,
                    length,
                    shown.caret_line(),
                    x,
                    y,
                    width,
                    height,
                )
            };
        }
        self.accessibility = accessibility;
    }

    pub fn poll(&mut self) -> Option<TextInputEvent> {
        #[cfg(target_os = "macos")]
        {
            let mut bytes = [0u8; 4096];
            let mut length = 0usize;
            let kind = unsafe {
                kg_text_input_poll(
                    self.handle.as_ptr(),
                    bytes.as_mut_ptr(),
                    bytes.len(),
                    &mut length,
                )
            };
            let text = String::from_utf8(bytes.get(..length)?.to_vec()).ok()?;
            match kind {
                1 => Some(TextInputEvent::Preedit(text)),
                2 => Some(TextInputEvent::Commit(text)),
                3 => Some(TextInputEvent::Cancel),
                _ => None,
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }
}

impl Drop for TextInput {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        unsafe {
            kg_text_input_detach(self.handle.as_ptr())
        };
    }
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn kg_text_input_attach(identity: usize) -> *mut core::ffi::c_void;
    fn kg_text_input_set(
        handle: *mut core::ffi::c_void,
        enabled: bool,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    );
    fn kg_text_input_poll(
        handle: *mut core::ffi::c_void,
        buffer: *mut u8,
        capacity: usize,
        length: *mut usize,
    ) -> usize;
    fn kg_text_input_detach(handle: *mut core::ffi::c_void);
    #[allow(clippy::too_many_arguments)]
    fn kg_text_input_accessibility(
        handle: *mut core::ffi::c_void,
        present: bool,
        label: *const u8,
        label_len: usize,
        value: *const u8,
        value_len: usize,
        start: usize,
        length: usize,
        line: usize,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    );
}

/// A pointer shape the host can reassert directly through AppKit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeCursor {
    Arrow,
    IBeam,
}

/// Sets the pointer shape now, even when it is already the requested one.
/// Main thread only, like every AppKit call here; a no-op off macOS.
pub fn set_cursor(cursor: NativeCursor) {
    #[cfg(target_os = "macos")]
    unsafe {
        kg_cursor_set(match cursor {
            NativeCursor::Arrow => 0,
            NativeCursor::IBeam => 1,
        })
    };
    #[cfg(not(target_os = "macos"))]
    let _ = cursor;
}

/// The longest gap between two clicks that still makes a double-click: the
/// person's macOS setting, else 0.5 s (AppKit's default) off macOS or when
/// the value is unusable.
pub fn double_click_interval() -> std::time::Duration {
    #[cfg(target_os = "macos")]
    {
        let seconds = unsafe { kg_double_click_interval() };
        if seconds.is_finite() && (0.05..=5.0).contains(&seconds) {
            return std::time::Duration::from_secs_f64(seconds);
        }
    }
    std::time::Duration::from_millis(500)
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn kg_cursor_set(shape: i32);
    fn kg_double_click_interval() -> f64;
}

const MAX_WINDOW_DIMENSION: usize = 4096;

/// Measured native outer-frame geometry in global top-left logical points.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WindowFrame {
    pub x: i32,
    pub y: i32,
    pub width: usize,
    pub height: usize,
}

fn validate_dimensions(width: usize, height: usize) -> Result<(), String> {
    if width == 0 || height == 0 || width > MAX_WINDOW_DIMENSION || height > MAX_WINDOW_DIMENSION {
        return Err("window dimensions must be between 1 and 4096 points".into());
    }
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
fn top_left_frame(
    x: f64,
    bottom: f64,
    width: f64,
    height: f64,
    primary_top: f64,
) -> Result<WindowFrame, String> {
    let values = [x, bottom, width, height, primary_top];
    if values.iter().any(|value| !value.is_finite()) || width <= 0.0 || height <= 0.0 {
        return Err("native window returned invalid frame geometry".into());
    }
    let x = x.round();
    let y = (primary_top - bottom - height).round();
    let width = width.round();
    let height = height.round();
    if x < f64::from(i32::MIN)
        || x > f64::from(i32::MAX)
        || y < f64::from(i32::MIN)
        || y > f64::from(i32::MAX)
        || width < 1.0
        || width > MAX_WINDOW_DIMENSION as f64
        || height < 1.0
        || height > MAX_WINDOW_DIMENSION as f64
    {
        return Err("native window frame is outside supported bounds".into());
    }
    Ok(WindowFrame {
        x: x as i32,
        y: y as i32,
        width: width as usize,
        height: height as usize,
    })
}

#[cfg(target_os = "macos")]
mod appkit {
    use core::ffi::c_void;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSSize {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSRect {
        origin: NSPoint,
        size: NSSize,
    }

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const i8) -> *mut c_void;
        fn sel_registerName(name: *const i8) -> *mut c_void;
        fn objc_msgSend();
    }

    pub(super) fn set_size(width: usize, height: usize) -> Result<(), String> {
        unsafe {
            let window = application_window()?;
            let current = object_rect(window, selector(b"frame\0"));
            let frame = NSRect {
                origin: NSPoint {
                    x: current.origin.x,
                    y: current.origin.y + current.size.height - height as f64,
                },
                size: NSSize {
                    width: width as f64,
                    height: height as f64,
                },
            };
            set_frame(window, frame);
        }
        Ok(())
    }

    pub(super) fn set_bounds(x: i32, y: i32, width: usize, height: usize) -> Result<(), String> {
        unsafe {
            let window = application_window()?;
            let primary_top = primary_top()?;
            set_frame(
                window,
                NSRect {
                    origin: NSPoint {
                        x: f64::from(x),
                        y: primary_top - f64::from(y) - height as f64,
                    },
                    size: NSSize {
                        width: width as f64,
                        height: height as f64,
                    },
                },
            );
        }
        Ok(())
    }

    pub(super) fn observe() -> Result<super::WindowFrame, String> {
        unsafe {
            let window = application_window()?;
            let frame = object_rect(window, selector(b"frame\0"));
            super::top_left_frame(
                frame.origin.x,
                frame.origin.y,
                frame.size.width,
                frame.size.height,
                primary_top()?,
            )
        }
    }

    /// Called only by the native host. No object pointer escapes this call:
    /// AppKit owns the window/view, and main-thread validation prevents races
    /// with teardown. The exact MTKView class guards every selector below.
    pub(super) fn explicit_presentation(draw: bool) -> Result<(), String> {
        unsafe {
            let query: unsafe extern "C" fn(*mut c_void, *mut c_void) -> i8 =
                std::mem::transmute(objc_msgSend as *const ());
            if query(
                objc_getClass(c"NSThread".as_ptr()),
                selector(b"isMainThread\0"),
            ) == 0
            {
                return Err("Metal presentation requires the main thread".into());
            }
            let window = application_window()?;
            let content = send_object(window, selector(b"contentView\0"));
            let children = send_object(content, selector(b"subviews\0"));
            let metal_class = objc_getClass(c"MTKView".as_ptr());
            if children.is_null() || metal_class.is_null() {
                return Err("native Metal view is unavailable".into());
            }
            let is_kind: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i8 =
                std::mem::transmute(objc_msgSend as *const ());
            for index in 0..send_count(children, selector(b"count\0")) {
                let view = send_index(children, index);
                if is_kind(view, selector(b"isKindOfClass:\0"), metal_class) == 0 {
                    continue;
                }
                if draw {
                    let send: unsafe extern "C" fn(*mut c_void, *mut c_void) =
                        std::mem::transmute(objc_msgSend as *const ());
                    send(view, selector(b"draw\0"));
                } else {
                    let set: unsafe extern "C" fn(*mut c_void, *mut c_void, i8) =
                        std::mem::transmute(objc_msgSend as *const ());
                    set(view, selector(b"setPaused:\0"), 1);
                    set(view, selector(b"setEnableSetNeedsDisplay:\0"), 0);
                }
                return Ok(());
            }
            Err("native Metal view is unavailable".into())
        }
    }

    unsafe fn set_frame(window: *mut c_void, frame: NSRect) {
        let send: unsafe extern "C" fn(*mut c_void, *mut c_void, NSRect, i8) =
            std::mem::transmute(objc_msgSend as *const ());
        send(window, selector(b"setFrame:display:\0"), frame, 1);
    }

    unsafe fn object_rect(object: *mut c_void, selector: *mut c_void) -> NSRect {
        let send: unsafe extern "C" fn(*mut c_void, *mut c_void) -> NSRect =
            std::mem::transmute(objc_msgSend as *const ());
        send(object, selector)
    }

    unsafe fn primary_top() -> Result<f64, String> {
        let frame = object_rect(primary_screen()?, selector(b"frame\0"));
        Ok(frame.origin.y + frame.size.height)
    }

    unsafe fn primary_screen() -> Result<*mut c_void, String> {
        let class = objc_getClass(c"NSScreen".as_ptr());
        let screens = send_object(class, selector(b"screens\0"));
        if screens.is_null() || send_count(screens, selector(b"count\0")) == 0 {
            Err("cannot locate the primary display".into())
        } else {
            Ok(send_index(screens, 0))
        }
    }

    unsafe fn selector(name: &'static [u8]) -> *mut c_void {
        sel_registerName(name.as_ptr().cast())
    }

    unsafe fn send_object(object: *mut c_void, selector: *mut c_void) -> *mut c_void {
        let send: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        send(object, selector)
    }

    unsafe fn send_count(object: *mut c_void, selector: *mut c_void) -> usize {
        let send: unsafe extern "C" fn(*mut c_void, *mut c_void) -> usize =
            std::mem::transmute(objc_msgSend as *const ());
        send(object, selector)
    }

    unsafe fn send_index(object: *mut c_void, index: usize) -> *mut c_void {
        let send: unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        send(object, selector(b"objectAtIndex:\0"), index)
    }

    unsafe fn application_window() -> Result<*mut c_void, String> {
        let class = objc_getClass(c"NSApplication".as_ptr());
        if class.is_null() {
            return Err("cannot locate NSApplication".into());
        }
        let application = send_object(class, selector(b"sharedApplication\0"));
        let mut window = send_object(application, selector(b"mainWindow\0"));
        if window.is_null() {
            window = send_object(application, selector(b"keyWindow\0"));
        }
        if window.is_null() {
            let windows = send_object(application, selector(b"windows\0"));
            if !windows.is_null() && send_count(windows, selector(b"count\0")) > 0 {
                window = send_index(windows, 0);
            }
        }
        if window.is_null() {
            Err("cannot locate the application's native window".into())
        } else {
            Ok(window)
        }
    }
}

pub fn set_window_size(width: usize, height: usize) -> Result<(), String> {
    validate_dimensions(width, height)?;
    #[cfg(target_os = "macos")]
    {
        appkit::set_size(width, height)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (width, height);
        Err("in-place native window sizing is unsupported on this host".into())
    }
}

pub fn set_window_bounds(x: i32, y: i32, width: usize, height: usize) -> Result<(), String> {
    validate_dimensions(width, height)?;
    if x == i32::MIN || y == i32::MIN {
        return Err("window coordinates are outside supported bounds".into());
    }
    #[cfg(target_os = "macos")]
    {
        appkit::set_bounds(x, y, width, height)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (x, y, width, height);
        Err("in-place native window bounds are unsupported on this host".into())
    }
}

pub fn observe_window_frame() -> Result<WindowFrame, String> {
    #[cfg(target_os = "macos")]
    {
        appkit::observe()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("native window observation is unsupported on this host".into())
    }
}

/// Opt the current host window into MetalKit's explicit drawing mode.
pub fn enable_explicit_presentation() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        appkit::explicit_presentation(false)
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("explicit Metal presentation is unsupported on this host".into())
    }
}

/// Submit the current host frame on the main thread, outside any draw callback.
pub fn present_frame() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        appkit::explicit_presentation(true)
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("explicit Metal presentation is unsupported on this host".into())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn accessibility_ranges_are_utf16_and_lines_count_breaks() {
        let text = super::TextAccessibility {
            value: "a\u{1F600}b\nc".into(),
            selection: (3, 1),
            ..Default::default()
        };
        // The emoji is two UTF-16 units: chars 1..3 are units 1..4.
        assert_eq!(text.utf16_range(), (1, 3));
        let caret = super::TextAccessibility {
            selection: (5, 5),
            ..text
        };
        assert_eq!((caret.utf16_range(), caret.caret_line()), ((6, 0), 1));
    }

    #[test]
    fn double_click_interval_is_a_usable_time() {
        // The macOS setting when there is one, else AppKit's 0.5 s default.
        let interval = super::double_click_interval();
        assert!(
            interval >= std::time::Duration::from_millis(50)
                && interval <= std::time::Duration::from_secs(5),
            "{interval:?}"
        );
        #[cfg(not(target_os = "macos"))]
        assert_eq!(interval, std::time::Duration::from_millis(500));
    }

    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn explicit_presentation_refuses_non_main_thread_calls() {
        let results = std::thread::spawn(|| (enable_explicit_presentation(), present_frame()))
            .join()
            .unwrap();
        assert_eq!(
            results.0.unwrap_err(),
            "Metal presentation requires the main thread"
        );
        assert_eq!(
            results.1.unwrap_err(),
            "Metal presentation requires the main thread"
        );
    }

    #[test]
    fn top_left_conversion_preserves_negative_origins() {
        assert_eq!(
            top_left_frame(-1440.0, 120.0, 960.0, 628.0, 1117.0).unwrap(),
            WindowFrame {
                x: -1440,
                y: 369,
                width: 960,
                height: 628,
            }
        );
    }

    #[test]
    fn frame_and_request_bounds_fail_closed() {
        assert!(validate_dimensions(0, 628).is_err());
        assert!(validate_dimensions(960, 4097).is_err());
        assert!(set_window_size(0, 628).is_err());
        assert!(set_window_bounds(i32::MIN, 0, 960, 628).is_err());
        assert!(top_left_frame(0.0, 0.0, f64::NAN, 628.0, 1117.0).is_err());
        assert!(top_left_frame(0.0, 0.0, 960.0, -1.0, 1117.0).is_err());
    }
}
