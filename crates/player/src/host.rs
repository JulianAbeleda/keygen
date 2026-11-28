//! Generic native application host. Product crates provide only state and drawing.
use keygen_engine::{Canvas, Surface};
pub use keygen_macos::{double_click_interval, TextAccessibility, TextInputEvent};
use minifb::{CursorStyle, InputCallback, Key, MouseButton, MouseMode, Window, WindowOptions};
use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HostEvent {
    Key {
        key: Key,
        pressed: bool,
        modifiers: Modifiers,
    },
    Text(char),
    Pointer {
        x: f32,
        y: f32,
        button: Option<MouseButton>,
        pressed: bool,
        /// The keys held with this pointer event (Shift+click extends a
        /// selection).
        modifiers: Modifiers,
    },
    Scroll {
        /// Native vertical scroll delta. Fractional values are preserved so
        /// product code can distinguish a gentle trackpad movement from a
        /// coarse or accelerated wheel event.
        delta: f32,
    },
    Tick(Duration),
    Close,
}

/// Product-requested native pointer treatment. Keep this intentionally small:
/// applications describe the interaction affordance while the host owns the
/// platform cursor implementation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PointerCursor {
    #[default]
    Default,
    Text,
}

/// Modifier state sampled with each key event. This is deliberately generic
/// host metadata; applications decide what combinations mean.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub super_key: bool,
}

/// Sanitize a native vertical wheel delta without destroying its precision.
/// Invalid and zero values are ignored and pathological magnitudes are
/// bounded before crossing the generic host boundary.
pub(crate) fn normalize_scroll_delta(value: f32) -> Option<f32> {
    if !value.is_finite() || value == 0.0 {
        return None;
    }
    Some(value.clamp(-32.0, 32.0))
}

#[derive(Clone, Debug)]
pub struct HostContext {
    pub elapsed: Duration,
    pub frame: u64,
    pub width: usize,
    pub height: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettledWindowObservation {
    /// Measured outer-frame origin in global top-left logical points.
    pub x: i32,
    pub y: i32,
    /// Measured outer-frame dimensions in logical points.
    pub width: usize,
    pub height: usize,
    /// Backing dimensions of the frame most recently submitted for display.
    pub drawable_width: usize,
    pub drawable_height: usize,
    pub density: u8,
}

/// A bounded application request applied by the native host between frames.
/// Product state and labels remain application-owned; the host only manages
/// generic window lifecycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowRequest {
    Resize {
        width: usize,
        height: usize,
    },
    /// Move and resize the existing native window without recreating it.
    Bounds {
        x: i32,
        y: i32,
        width: usize,
        height: usize,
    },
}

pub trait Application {
    fn frame(&mut self, canvas: &mut Canvas, context: HostContext);
    fn event(&mut self, _event: HostEvent) {}
    /// Enable native composition only for an editable surface. The rectangle
    /// anchors the system candidate panel; product rendering remains owned here.
    fn text_input_caret(&self) -> Option<[f64; 4]> {
        None
    }
    /// What VoiceOver reads for the edited text (value, selection, frame);
    /// `None` exposes no text element.
    fn text_accessibility(&self) -> Option<TextAccessibility> {
        None
    }
    fn composition(&mut self, event: TextInputEvent) {
        if let TextInputEvent::Commit(text) = event {
            for character in text.chars() {
                self.event(HostEvent::Text(character));
            }
        }
    }
    /// Return false when the previously presented buffer remains valid. The
    /// host will continue polling native events without rerasterizing it.
    fn needs_redraw(&self) -> bool {
        true
    }
    fn should_close(&self) -> bool {
        false
    }
    /// Cursor requested for the most recently delivered pointer position.
    fn pointer_cursor(&self) -> PointerCursor {
        PointerCursor::Default
    }
    /// Consume a pending native-window request. The default keeps existing
    /// applications source-compatible and window-static.
    fn take_window_request(&mut self) -> Option<WindowRequest> {
        None
    }
    fn observe_settled_window(&mut self, _observation: SettledWindowObservation) {}
}

#[derive(Clone, Debug)]
pub struct WindowPolicy {
    pub width: usize,
    pub height: usize,
    /// Physical raster pixels per logical drawing pixel. A value of 2 renders
    /// crisp text on common Retina displays while preserving app coordinates.
    pub pixel_density: u8,
    /// Maximum presentation rate. Keeping this explicit prevents static native
    /// screens from consuming a full CPU core in the platform event loop.
    pub target_fps: usize,
    pub resizable: bool,
    pub fullscreen: bool,
    pub title: String,
}

const MIN_WINDOW_WIDTH: usize = 320;
const MIN_WINDOW_HEIGHT: usize = 240;
const MAX_WINDOW_DIMENSION: usize = 4096;

fn clamp_window_bounds(
    x: i32,
    y: i32,
    width: usize,
    height: usize,
) -> Result<(i32, i32, usize, usize), String> {
    let width = width.clamp(MIN_WINDOW_WIDTH, MAX_WINDOW_DIMENSION);
    let height = height.clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_DIMENSION);
    if x == i32::MIN || y == i32::MIN {
        return Err("window bounds position is invalid".into());
    }
    Ok((x, y, width, height))
}

impl WindowPolicy {
    /// Return drawable backing dimensions for this logical window.
    pub fn physical_size(&self) -> Result<(usize, usize), String> {
        let density = usize::from(self.pixel_density);
        let width = self
            .width
            .checked_mul(density)
            .ok_or_else(|| "window backing width overflows usize".to_owned())?;
        let height = self
            .height
            .checked_mul(density)
            .ok_or_else(|| "window backing height overflows usize".to_owned())?;
        Ok((width, height))
    }
}

impl Default for WindowPolicy {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            pixel_density: 1,
            target_fps: 60,
            resizable: true,
            fullscreen: false,
            title: "KeyGen".into(),
        }
    }
}

/// Run an application in a native minifb window. The application owns all state;
/// this host only translates platform input and presents its deterministic frame.
pub fn run<A: Application>(mut app: A, policy: WindowPolicy) -> Result<(), String> {
    if !(1..=4).contains(&policy.pixel_density) {
        return Err("window pixel_density must be between 1 and 4".into());
    }
    if !(1..=240).contains(&policy.target_fps) {
        return Err("window target_fps must be between 1 and 240".into());
    }
    policy.physical_size()?;
    let pending_input = Rc::new(RefCell::new(PendingInput::default()));
    let mut active_policy = policy;
    let mut window = create_window(&active_policy, pending_input.clone())?;
    let mut text_input: Option<keygen_macos::TextInput> = None;
    // Explicit presentation is the macOS default: minifb's MTKView is paused and draws only when a frame is
    // presented. In minifb's own timed mode the view re-uploads the last frame to the GPU at display rate for
    // as long as the window lives, changed or not: about 15% of a core for a window at rest at 60 ticks
    // (Tensoh and the Arkey launcher, 2026-11-28), 0.3% in this mode. NP-010 kept timed mode only because
    // explicit mode did not make navigation smoother; it was never weighed for the idle cost.
    // KEYGEN_TIMED_PRESENT=1 restores timed mode.
    let manual_presentation =
        cfg!(target_os = "macos") && std::env::var("KEYGEN_TIMED_PRESENT").as_deref() != Ok("1");
    if manual_presentation {
        keygen_macos::enable_explicit_presentation()?;
        window.set_target_fps(0);
    }
    let started = Instant::now();
    let interval = Duration::from_secs_f64(1.0 / active_policy.target_fps as f64);
    let mut deadline = started;
    let mut previous = started;
    let mut frame = 0;
    let mut previous_pointer = None;
    let mut previous_left_down = false;
    let mut cursor_sync = CursorSync::default();
    let mut window_observation_pending = false;
    // minifb's macOS Metal backend consumes the submitted pixel pointer on an
    // asynchronous display callback. Keep several complete submissions alive
    // so neither a transition frame nor the final static frame can point at a
    // temporary Vec that Rust has already released.
    let mut presented_frames: VecDeque<Vec<u32>> = VecDeque::with_capacity(5);
    let mut retired_packed = Vec::new();
    while window.is_open() && !app.should_close() {
        if manual_presentation {
            if let Some(wait) = deadline.checked_duration_since(Instant::now()) {
                std::thread::sleep(wait);
            }
            deadline = next_frame_deadline(deadline, Instant::now(), interval);
        }
        let now = Instant::now();
        let delta = now.duration_since(previous);
        previous = now;
        // A non-resizable product changes size only through an accepted
        // WindowRequest. AppKit applies that request immediately, while
        // minifb's cached size may lag behind it. Keep the raster contract on
        // the accepted fixed preset instead of presenting a stale-size frame.
        let (window_width, window_height) = if active_policy.resizable {
            window.get_size()
        } else {
            (active_policy.width, active_policy.height)
        };
        let context = HostContext {
            elapsed: now.duration_since(started),
            frame,
            width: window_width,
            height: window_height,
        };
        app.event(HostEvent::Tick(delta));
        // macOS may deliver committed text and Return during the same host
        // frame. Apply the text callback first so Return submits the complete
        // Composer value instead of observing the previous frame's text.
        let (mut committed_text, native_keys) = {
            let mut pending = pending_input.borrow_mut();
            (
                pending.text.drain(..).collect::<Vec<_>>(),
                pending.keys.drain(..).collect::<Vec<_>>(),
            )
        };
        if let Some(input) = &mut text_input {
            if input.enabled() {
                committed_text.clear();
            }
            while let Some(event) = input.poll() {
                app.composition(event);
            }
        }
        let key_events = native_keys
            .into_iter()
            .map(|(key, pressed)| (key, pressed, modifiers(&window)))
            .collect::<Vec<_>>();
        dispatch_frame_input(&mut app, committed_text, key_events);
        if let Some((_, vertical)) = window.get_scroll_wheel() {
            if let Some(delta) = normalize_scroll_delta(vertical) {
                app.event(HostEvent::Scroll { delta });
            }
        }
        let mut pointer_moved = false;
        if let Some((x, y)) = window.get_mouse_pos(MouseMode::Clamp) {
            let down = window.get_mouse_down(MouseButton::Left);
            let pointer = (x, y);
            if previous_pointer != Some(pointer) {
                pointer_moved = true;
                app.event(HostEvent::Pointer {
                    x,
                    y,
                    button: None,
                    pressed: down,
                    modifiers: modifiers(&window),
                });
                previous_pointer = Some(pointer);
            }
            if down != previous_left_down {
                app.event(HostEvent::Pointer {
                    x,
                    y,
                    button: Some(MouseButton::Left),
                    pressed: down,
                    modifiers: modifiers(&window),
                });
                previous_left_down = down;
            }
        }
        let inside = window.get_mouse_pos(MouseMode::Discard).is_some();
        let active = window.is_active();
        match cursor_sync.frame(app.pointer_cursor(), active, inside, pointer_moved) {
            Some(CursorSet::Changed(cursor)) => window.set_cursor_style(native_cursor(cursor)),
            Some(CursorSet::Reassert(cursor)) => keygen_macos::set_cursor(match cursor {
                PointerCursor::Default => keygen_macos::NativeCursor::Arrow,
                PointerCursor::Text => keygen_macos::NativeCursor::IBeam,
            }),
            None => {}
        }
        if let Some(request) = app.take_window_request() {
            match request {
                WindowRequest::Resize { width, height } => {
                    let (_, _, width, height) = clamp_window_bounds(0, 0, width, height)?;
                    active_policy.width = width;
                    active_policy.height = height;
                    apply_window_size(width, height)?;
                }
                WindowRequest::Bounds {
                    x,
                    y,
                    width,
                    height,
                } => {
                    let (x, y, width, height) = clamp_window_bounds(x, y, width, height)?;
                    active_policy.width = width;
                    active_policy.height = height;
                    apply_window_bounds(x, y, width, height)?;
                }
            }
            window_observation_pending = true;
            // The native window, callback, focus, input composition, and
            // presentation queue remain alive across the request. The next
            // submitted frame reports the platform's measured geometry.
            continue;
        }
        #[cfg(target_os = "macos")]
        if text_input.is_none() && app.text_input_caret().is_some() {
            text_input = Some(keygen_macos::TextInput::attach(
                window.get_window_handle() as usize
            )?);
        }
        if let Some(input) = &mut text_input {
            input.set_caret(app.text_input_caret());
            input.set_accessibility(app.text_accessibility());
        }
        if frame == 0 || window_observation_pending || app.needs_redraw() {
            let mut canvas = Canvas::new_scaled(
                window_width as u32,
                window_height as u32,
                f32::from(active_policy.pixel_density),
                [0, 0, 0, 255],
            );
            app.frame(&mut canvas, context);
            let physical_width = canvas.surface().width as usize;
            let physical_height = canvas.surface().height as usize;
            canvas.surface().packed_rgb_into(&mut retired_packed);
            presented_frames.push_back(std::mem::take(&mut retired_packed));
            window
                .update_with_buffer(
                    presented_frames.back().expect("presented frame was queued"),
                    physical_width,
                    physical_height,
                )
                .map_err(|e| e.to_string())?;
            if manual_presentation {
                keygen_macos::present_frame()?;
            }
            app.observe_settled_window(observe_settled_window(
                &window,
                physical_width,
                physical_height,
                active_policy.pixel_density,
            )?);
            window_observation_pending = false;
            // Three Metal buffers may be in flight. Keep those plus the latest
            // submitted frame alive until a later presentation advances them.
            while presented_frames.len() > 4 {
                // Refill next frame, only after the established retirement point.
                retired_packed = presented_frames.pop_front().expect("queue exceeds four");
            }
        } else {
            window.update();
        }
        frame += 1;
    }
    app.event(HostEvent::Close);
    Ok(())
}

/// What the host does with the pointer shape this frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CursorSet {
    /// The app asked for a different shape.
    Changed(PointerCursor),
    /// The same shape again. minifb skips a style it already set, and AppKit
    /// resets the cursor to the arrow on activation and at window edges, so
    /// without this an I-beam the app still wants is lost until the pointer
    /// leaves the text and comes back (CM-010).
    Reassert(PointerCursor),
}

/// Decides when to set the pointer shape: on a change, and again when the
/// window has just become active or the pointer moved inside the content.
/// Never while the window is inactive or the pointer is outside it, so
/// another application's cursor is left alone.
#[derive(Clone, Copy, Debug, Default)]
struct CursorSync {
    previous: PointerCursor,
    was_active: bool,
}

impl CursorSync {
    fn frame(
        &mut self,
        cursor: PointerCursor,
        active: bool,
        inside: bool,
        moved: bool,
    ) -> Option<CursorSet> {
        let became_active = active && !self.was_active;
        self.was_active = active;
        if cursor != self.previous {
            self.previous = cursor;
            return Some(CursorSet::Changed(cursor));
        }
        (active && inside && (became_active || moved)).then_some(CursorSet::Reassert(cursor))
    }
}

fn next_frame_deadline(previous: Instant, now: Instant, interval: Duration) -> Instant {
    let next = previous + interval;
    if next > now {
        next
    } else {
        now + interval
    }
}

fn native_cursor(cursor: PointerCursor) -> CursorStyle {
    match cursor {
        PointerCursor::Default => CursorStyle::Arrow,
        PointerCursor::Text => CursorStyle::Ibeam,
    }
}

fn validate_window_size(width: usize, height: usize) -> Result<(), String> {
    if !(MIN_WINDOW_WIDTH..=MAX_WINDOW_DIMENSION).contains(&width)
        || !(MIN_WINDOW_HEIGHT..=MAX_WINDOW_DIMENSION).contains(&height)
    {
        return Err("requested window size must be within 320x240 and 4096x4096".into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn observe_settled_window(
    _window: &Window,
    drawable_width: usize,
    drawable_height: usize,
    density: u8,
) -> Result<SettledWindowObservation, String> {
    let frame = crate::native::observe_window_frame()?;
    Ok(SettledWindowObservation {
        x: frame.x,
        y: frame.y,
        width: frame.width,
        height: frame.height,
        drawable_width,
        drawable_height,
        density,
    })
}

#[cfg(not(target_os = "macos"))]
fn observe_settled_window(
    window: &Window,
    drawable_width: usize,
    drawable_height: usize,
    density: u8,
) -> Result<SettledWindowObservation, String> {
    let (x, y) = window.get_position();
    let (width, height) = window.get_size();
    Ok(SettledWindowObservation {
        x: i32::try_from(x).map_err(|_| "native window x coordinate exceeds i32".to_owned())?,
        y: i32::try_from(y).map_err(|_| "native window y coordinate exceeds i32".to_owned())?,
        width,
        height,
        drawable_width,
        drawable_height,
        density,
    })
}

fn apply_window_bounds(x: i32, y: i32, width: usize, height: usize) -> Result<(), String> {
    crate::native::set_window_bounds(x, y, width, height)
}

fn apply_window_size(width: usize, height: usize) -> Result<(), String> {
    crate::native::set_window_size(width, height)
}

fn create_window(
    policy: &WindowPolicy,
    pending_input: Rc<RefCell<PendingInput>>,
) -> Result<Window, String> {
    validate_window_size(policy.width, policy.height)?;
    policy.physical_size()?;
    let mut options = WindowOptions {
        resize: policy.resizable,
        ..WindowOptions::default()
    };
    options.borderless = policy.fullscreen;
    let mut window = Window::new(&policy.title, policy.width, policy.height, options)
        .map_err(|error| error.to_string())?;
    window.set_target_fps(policy.target_fps);
    window.set_input_callback(Box::new(InputCollector {
        pending: pending_input,
    }));
    Ok(window)
}

fn modifiers(window: &Window) -> Modifiers {
    Modifiers {
        shift: window.is_key_down(Key::LeftShift) || window.is_key_down(Key::RightShift),
        ctrl: window.is_key_down(Key::LeftCtrl) || window.is_key_down(Key::RightCtrl),
        alt: window.is_key_down(Key::LeftAlt) || window.is_key_down(Key::RightAlt),
        super_key: window.is_key_down(Key::LeftSuper) || window.is_key_down(Key::RightSuper),
    }
}

#[derive(Default)]
struct PendingInput {
    text: Vec<u32>,
    keys: Vec<(Key, bool)>,
}

struct InputCollector {
    pending: Rc<RefCell<PendingInput>>,
}

impl InputCallback for InputCollector {
    fn add_char(&mut self, codepoint: u32) {
        self.pending.borrow_mut().text.push(codepoint);
    }

    fn set_key_state(&mut self, key: Key, state: bool) {
        self.pending.borrow_mut().keys.push((key, state));
    }
}

fn dispatch_frame_input<A: Application>(
    app: &mut A,
    text: impl IntoIterator<Item = u32>,
    keys: impl IntoIterator<Item = (Key, bool, Modifiers)>,
) {
    for codepoint in text {
        if let Some(character) = char::from_u32(codepoint) {
            app.event(HostEvent::Text(character));
        }
    }
    for (key, pressed, modifiers) in keys {
        app.event(HostEvent::Key {
            key,
            pressed,
            modifiers,
        });
    }
}

/// Render one dynamic frame without opening a window, useful for tests and captures.
pub fn render_frame<A: Application>(
    app: &mut A,
    width: usize,
    height: usize,
    elapsed: Duration,
    frame: u64,
) -> Surface {
    render_frame_scaled(app, width, height, 1, frame, elapsed.as_millis() as u64)
        .expect("density 1 headless render cannot fail")
}

/// Render a logical frame into a physical-resolution backing surface without
/// opening a window. `view` is the deterministic frame/view identifier and
/// `now_ms` is supplied by the caller so captures do not read a clock.
pub fn render_frame_scaled<A: Application>(
    app: &mut A,
    logical_width: usize,
    logical_height: usize,
    pixel_density: u8,
    view: u64,
    now_ms: u64,
) -> Result<Surface, String> {
    if !(1..=4).contains(&pixel_density) {
        return Err("headless pixel_density must be between 1 and 4".into());
    }
    let density = usize::from(pixel_density);
    let width = logical_width
        .checked_mul(density)
        .ok_or_else(|| "headless backing width overflows usize".to_owned())?;
    let height = logical_height
        .checked_mul(density)
        .ok_or_else(|| "headless backing height overflows usize".to_owned())?;
    let width_u32 =
        u32::try_from(width).map_err(|_| "headless backing width exceeds u32".to_owned())?;
    let height_u32 =
        u32::try_from(height).map_err(|_| "headless backing height exceeds u32".to_owned())?;
    let logical_width_u32 =
        u32::try_from(logical_width).map_err(|_| "logical width exceeds u32".to_owned())?;
    let logical_height_u32 =
        u32::try_from(logical_height).map_err(|_| "logical height exceeds u32".to_owned())?;
    debug_assert_eq!(width_u32, logical_width_u32 * u32::from(pixel_density));
    debug_assert_eq!(height_u32, logical_height_u32 * u32::from(pixel_density));
    let mut canvas = Canvas::new_scaled(
        logical_width_u32,
        logical_height_u32,
        f32::from(pixel_density),
        [0, 0, 0, 255],
    );
    app.frame(
        &mut canvas,
        HostContext {
            elapsed: Duration::from_millis(now_ms),
            frame: view,
            width: logical_width,
            height: logical_height,
        },
    );
    Ok(canvas.into_surface())
}

#[cfg(test)]
mod tests {
    #[test]
    fn frame_deadlines_preserve_phase_and_skip_missed_slots() {
        let start = std::time::Instant::now();
        let interval = std::time::Duration::from_millis(16);
        assert_eq!(
            super::next_frame_deadline(start, start + interval / 2, interval),
            start + interval
        );
        assert_eq!(
            super::next_frame_deadline(start, start + interval * 3, interval),
            start + interval * 4
        );
    }

    use super::*;

    struct SolidApp;
    impl Application for SolidApp {
        fn frame(&mut self, canvas: &mut Canvas, _context: HostContext) {
            canvas.clear([255, 0, 0, 255]);
        }
    }

    #[derive(Default)]
    struct EventRecorder(Vec<HostEvent>);
    impl Application for EventRecorder {
        fn frame(&mut self, _canvas: &mut Canvas, _context: HostContext) {}
        fn event(&mut self, event: HostEvent) {
            self.0.push(event);
        }
    }

    #[test]
    fn composition_delivers_only_committed_unicode_text() {
        let mut recorder = EventRecorder::default();
        assert_eq!(recorder.text_input_caret(), None);
        recorder.composition(keygen_macos::TextInputEvent::Preedit("nihao".into()));
        recorder.composition(keygen_macos::TextInputEvent::Cancel);
        assert!(recorder.0.is_empty());
        recorder.composition(keygen_macos::TextInputEvent::Commit("你好日本語é🦀".into()));
        assert_eq!(
            recorder.0,
            "你好日本語é🦀"
                .chars()
                .map(HostEvent::Text)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn committed_text_precedes_action_keys_from_the_same_host_frame() {
        let mut recorder = EventRecorder::default();
        dispatch_frame_input(
            &mut recorder,
            ['O' as u32, 'K' as u32],
            [(Key::Enter, true, Modifiers::default())],
        );
        assert_eq!(
            recorder.0,
            [
                HostEvent::Text('O'),
                HostEvent::Text('K'),
                HostEvent::Key {
                    key: Key::Enter,
                    pressed: true,
                    modifiers: Modifiers::default(),
                },
            ]
        );
    }

    #[test]
    fn native_key_callback_preserves_press_and_release_events() {
        let pending = Rc::new(RefCell::new(PendingInput::default()));
        let mut collector = InputCollector {
            pending: pending.clone(),
        };
        collector.set_key_state(Key::Enter, true);
        collector.set_key_state(Key::Enter, false);
        assert_eq!(
            pending.borrow().keys,
            [(Key::Enter, true), (Key::Enter, false)]
        );
    }

    #[test]
    fn scaled_headless_render_uses_physical_dimensions() {
        let surface = render_frame_scaled(&mut SolidApp, 3, 2, 2, 7, 125).unwrap();
        assert_eq!((surface.width, surface.height), (6, 4));
    }

    #[test]
    fn scaled_headless_render_rejects_invalid_density() {
        assert!(render_frame_scaled(&mut SolidApp, 3, 2, 0, 0, 0).is_err());
        assert!(render_frame_scaled(&mut SolidApp, 3, 2, 5, 0, 0).is_err());
    }

    #[test]
    fn pointer_cursor_defaults_to_arrow_and_maps_text_to_ibeam() {
        assert_eq!(SolidApp.pointer_cursor(), PointerCursor::Default);
        assert_eq!(native_cursor(PointerCursor::Default), CursorStyle::Arrow);
        assert_eq!(native_cursor(PointerCursor::Text), CursorStyle::Ibeam);
    }

    #[test]
    fn a_kept_text_cursor_is_reasserted_after_activation_and_on_moves_inside() {
        use super::{CursorSet, CursorSync, PointerCursor::*};
        let mut sync = CursorSync::default();
        // The first front frame is an activation: the arrow is asserted once.
        assert_eq!(
            sync.frame(Default, true, true, false),
            Some(CursorSet::Reassert(Default))
        );
        // Front, pointer resting outside text: nothing more to do.
        assert_eq!(sync.frame(Default, true, true, false), None);
        // Into the text: a change, set through minifb.
        assert_eq!(
            sync.frame(Text, true, true, true),
            Some(CursorSet::Changed(Text))
        );
        // Resting there: no repeated calls every frame.
        assert_eq!(sync.frame(Text, true, true, false), None);
        // Another app takes focus: the shape is left alone.
        assert_eq!(sync.frame(Text, false, true, true), None);
        assert_eq!(sync.frame(Text, false, true, false), None);
        // Back in front with the pointer unmoved: AppKit showed the arrow,
        // so the I-beam is set again although the app's shape never changed.
        assert_eq!(
            sync.frame(Text, true, true, false),
            Some(CursorSet::Reassert(Text))
        );
        assert_eq!(sync.frame(Text, true, true, false), None);
        // A move inside the window reasserts (window edges reset it too).
        assert_eq!(
            sync.frame(Text, true, true, true),
            Some(CursorSet::Reassert(Text))
        );
        // A move with the pointer outside the content never sets a cursor.
        assert_eq!(sync.frame(Text, true, false, true), None);
        // Leaving the text is still an ordinary change.
        assert_eq!(
            sync.frame(Default, true, true, true),
            Some(CursorSet::Changed(Default))
        );
    }

    #[test]
    fn policy_maps_logical_window_to_backing_pixels() {
        let policy = WindowPolicy {
            width: 1600,
            height: 900,
            pixel_density: 2,
            ..WindowPolicy::default()
        };
        assert_eq!(policy.physical_size().unwrap(), (3200, 1800));
    }

    #[test]
    fn policy_rejects_backing_dimension_overflow() {
        let policy = WindowPolicy {
            width: usize::MAX,
            pixel_density: 2,
            ..WindowPolicy::default()
        };
        assert!(policy.physical_size().is_err());
    }

    #[test]
    fn runtime_window_requests_are_bounded_and_product_neutral() {
        assert_eq!(validate_window_size(720, 640), Ok(()));
        assert_eq!(validate_window_size(1600, 900), Ok(()));
        assert!(validate_window_size(319, 640).is_err());
        assert!(validate_window_size(720, 239).is_err());
        assert!(validate_window_size(4097, 900).is_err());
        assert_eq!(
            WindowRequest::Resize {
                width: 1600,
                height: 900
            },
            WindowRequest::Resize {
                width: 1600,
                height: 900
            }
        );
        assert_eq!(
            clamp_window_bounds(-12, 24, 200, 9_000).unwrap(),
            (-12, 24, 320, 4096)
        );
        assert!(clamp_window_bounds(i32::MIN, 0, 640, 480).is_err());
        assert_eq!(
            WindowRequest::Bounds {
                x: 10,
                y: 20,
                width: 640,
                height: 480,
            },
            WindowRequest::Bounds {
                x: 10,
                y: 20,
                width: 640,
                height: 480,
            }
        );
    }

    #[test]
    fn scroll_normalization_discards_invalid_and_zero_values() {
        assert_eq!(normalize_scroll_delta(0.0), None);
        assert_eq!(normalize_scroll_delta(f32::NAN), None);
        assert_eq!(normalize_scroll_delta(f32::INFINITY), None);
        assert_eq!(normalize_scroll_delta(f32::NEG_INFINITY), None);
    }

    #[test]
    fn scroll_normalization_preserves_fraction_sign_and_clamps() {
        assert_eq!(normalize_scroll_delta(0.1), Some(0.1));
        assert_eq!(normalize_scroll_delta(-0.1), Some(-0.1));
        assert_eq!(normalize_scroll_delta(1.6), Some(1.6));
        assert_eq!(normalize_scroll_delta(-1.6), Some(-1.6));
        assert_eq!(normalize_scroll_delta(100.0), Some(32.0));
        assert_eq!(normalize_scroll_delta(-100.0), Some(-32.0));
    }

    #[test]
    fn key_event_carries_generic_modifiers() {
        let event = HostEvent::Key {
            key: Key::A,
            pressed: true,
            modifiers: Modifiers {
                shift: true,
                ctrl: false,
                alt: true,
                super_key: false,
            },
        };
        assert_eq!(
            event,
            HostEvent::Key {
                key: Key::A,
                pressed: true,
                modifiers: Modifiers {
                    shift: true,
                    ctrl: false,
                    alt: true,
                    super_key: false,
                },
            }
        );
        assert_eq!(
            HostEvent::Scroll { delta: -3.0 },
            HostEvent::Scroll { delta: -3.0 }
        );
    }
}
