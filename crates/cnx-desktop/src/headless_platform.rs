//! Displayless headless GPUI platform wrapper for isolated CI, container, and sandbox E2E runs.
//!
//! Activated only when `CNX_UI_TEST_HEADLESS=1` is set. Delegates foreground/background task
//! scheduling and CoreText/FontKit text shaping to the native headless platform while providing
//! an in-memory `HeadlessAtlas`-backed virtual window so automated runs work without `NSScreen`,
//! WindowServer, X11, or Wayland and never steal foreground focus.

#![allow(clippy::type_complexity)]

use gpui_kit::*;
#[cfg(unix)]
use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
};

pub(crate) fn is_headless_requested() -> bool {
    std::env::var("CNX_UI_TEST_HEADLESS")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

pub(crate) fn headless_application() -> Application {
    #[cfg(unix)]
    {
        let inner = gpui_kit::platform::current_platform(true);
        Application::with_platform(Rc::new(HeadlessTestPlatform::new(inner)))
    }
    #[cfg(not(unix))]
    {
        gpui_kit::platform::headless()
    }
}

#[cfg(unix)]
struct HeadlessTestPlatform {
    inner: Rc<dyn Platform>,
    active_window: Mutex<Option<AnyWindowHandle>>,
    clipboard: Mutex<Option<ClipboardItem>>,
}

#[cfg(unix)]
impl HeadlessTestPlatform {
    fn new(inner: Rc<dyn Platform>) -> Self {
        Self {
            inner,
            active_window: Mutex::new(None),
            clipboard: Mutex::new(None),
        }
    }
}

#[cfg(unix)]
impl Platform for HeadlessTestPlatform {
    fn platform_info(&self) -> PlatformInfo {
        self.inner.platform_info()
    }

    fn background_executor(&self) -> BackgroundExecutor {
        self.inner.foreground_executor().background_executor()
    }

    fn foreground_executor(&self) -> ForegroundExecutor {
        self.inner.foreground_executor()
    }

    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        self.inner.text_system()
    }

    fn run(&self, on_finish_launching: Box<dyn 'static + FnOnce()>) {
        self.inner.run(on_finish_launching);
    }

    fn quit(&self) {
        std::process::exit(0);
    }

    fn restart(&self, _binary_path: Option<PathBuf>, _arguments: Vec<OsString>) {}

    fn activate(&self, _ignoring_other_apps: bool) {}

    fn hide(&self) {}

    fn hide_other_apps(&self) {}

    fn unhide_other_apps(&self) {}

    fn displays(&self) -> Vec<Rc<dyn PlatformDisplay>> {
        Vec::new()
    }

    fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        None
    }

    fn on_displays_changed(&self, _callback: Box<dyn FnMut()>) {}

    fn active_window(&self) -> Option<AnyWindowHandle> {
        *self.active_window.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn open_window(
        &self,
        handle: AnyWindowHandle,
        options: WindowParams,
    ) -> anyhow::Result<Box<dyn PlatformWindow>> {
        *self.active_window.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
        Ok(Box::new(HeadlessTestWindow::new(
            options,
            self.inner.foreground_executor(),
        )))
    }

    fn window_appearance(&self) -> WindowAppearance {
        WindowAppearance::Dark
    }

    fn open_url(&self, _url: &str) {}

    fn on_open_urls(&self, callback: Box<dyn FnMut(Vec<String>)>) {
        self.inner.on_open_urls(callback);
    }

    fn register_url_scheme(&self, _url: &str) -> Task<anyhow::Result<()>> {
        Task::ready(Ok(()))
    }

    fn prompt_for_paths(
        &self,
        _options: PathPromptOptions,
    ) -> futures::channel::oneshot::Receiver<anyhow::Result<Option<Vec<PathBuf>>>> {
        let (tx, rx) = futures::channel::oneshot::channel();
        let _ = tx.send(Ok(None));
        rx
    }

    fn prompt_for_new_path(
        &self,
        _directory: &Path,
        _suggested_name: Option<&str>,
    ) -> futures::channel::oneshot::Receiver<anyhow::Result<Option<PathBuf>>> {
        let (tx, rx) = futures::channel::oneshot::channel();
        let _ = tx.send(Ok(None));
        rx
    }

    fn can_select_mixed_files_and_dirs(&self) -> bool {
        true
    }

    fn reveal_path(&self, _path: &Path) {}

    fn open_with_system(&self, _path: &Path) {}

    fn on_quit(&self, _callback: Box<dyn FnMut() -> bool>) {}

    fn on_reopen(&self, _callback: Box<dyn FnMut()>) {}

    fn on_system_sleep(&self, _callback: Box<dyn FnMut()>) {}

    fn on_system_wake(&self, _callback: Box<dyn FnMut()>) {}

    fn set_menus(&self, _menus: Vec<Menu>, _keymap: &Keymap) {}

    fn set_dock_menu(&self, _menu: Vec<MenuItem>, _keymap: &Keymap) {}

    fn on_app_menu_action(&self, _callback: Box<dyn FnMut(&dyn Action)>) {}

    fn on_will_open_app_menu(&self, _callback: Box<dyn FnMut()>) {}

    fn on_validate_app_menu_command(&self, _callback: Box<dyn FnMut(&dyn Action) -> bool>) {}

    fn thermal_state(&self) -> ThermalState {
        ThermalState::Nominal
    }

    fn on_thermal_state_change(&self, _callback: Box<dyn FnMut()>) {}

    fn prevent_idle_sleep(&self, _reason: &str) -> Task<anyhow::Result<ActivityGuard>> {
        Task::ready(Ok(ActivityGuard::noop()))
    }

    fn app_path(&self) -> anyhow::Result<PathBuf> {
        std::env::current_exe().map_err(Into::into)
    }

    fn path_for_auxiliary_executable(&self, name: &str) -> anyhow::Result<PathBuf> {
        self.inner.path_for_auxiliary_executable(name)
    }

    fn set_cursor_style(&self, _style: CursorStyle) {}

    fn hide_cursor_until_mouse_moves(&self) {}

    fn is_cursor_visible(&self) -> bool {
        true
    }

    fn should_auto_hide_scrollbars(&self) -> bool {
        false
    }

    fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        self.clipboard
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn write_to_clipboard(&self, item: ClipboardItem) {
        *self.clipboard.lock().unwrap_or_else(|e| e.into_inner()) = Some(item);
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn read_from_primary(&self) -> Option<ClipboardItem> {
        None
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn write_to_primary(&self, _item: ClipboardItem) {}

    #[cfg(target_os = "macos")]
    fn read_from_find_pasteboard(&self) -> Option<ClipboardItem> {
        None
    }

    #[cfg(target_os = "macos")]
    fn write_to_find_pasteboard(&self, _item: ClipboardItem) {}

    fn write_credentials(
        &self,
        _url: &str,
        _username: &str,
        _password: &[u8],
    ) -> Task<anyhow::Result<()>> {
        Task::ready(Ok(()))
    }

    fn read_credentials(&self, _url: &str) -> Task<anyhow::Result<Option<(String, Vec<u8>)>>> {
        Task::ready(Ok(None))
    }

    fn delete_credentials(&self, _url: &str) -> Task<anyhow::Result<()>> {
        Task::ready(Ok(()))
    }

    fn keyboard_layout(&self) -> Box<dyn PlatformKeyboardLayout> {
        self.inner.keyboard_layout()
    }

    fn keyboard_mapper(&self) -> Rc<dyn PlatformKeyboardMapper> {
        self.inner.keyboard_mapper()
    }

    fn on_keyboard_layout_change(&self, _callback: Box<dyn FnMut()>) {}
}

#[cfg(unix)]
struct HeadlessWindowState {
    bounds: Bounds<Pixels>,
    title: String,
    bg_appearance: WindowBackgroundAppearance,
    input_handler: Option<PlatformInputHandler>,
}

#[cfg(unix)]
#[derive(Default)]
struct HeadlessWindowCallbacks {
    input: Option<Box<dyn FnMut(PlatformInput) -> DispatchEventResult>>,
    active_status: Option<Box<dyn FnMut(bool)>>,
    visibility: Option<Box<dyn FnMut(WindowVisibility)>>,
    hover_status: Option<Box<dyn FnMut(bool)>>,
    resize: Option<Box<dyn FnMut(Size<Pixels>, f32)>>,
    moved: Option<Box<dyn FnMut()>>,
    display_changed: Option<Box<dyn FnMut()>>,
    should_close: Option<Box<dyn FnMut() -> bool>>,
    hit_test_control: Option<Box<dyn FnMut() -> Option<WindowControlArea>>>,
    close: Option<Box<dyn FnOnce()>>,
    appearance_changed: Option<Box<dyn FnMut()>>,
}

#[cfg(unix)]
struct HeadlessTestWindow {
    state: Mutex<HeadlessWindowState>,
    atlas: Arc<dyn PlatformAtlas>,
    foreground_executor: ForegroundExecutor,
    frame_scheduled: Rc<Cell<bool>>,
    request_frame_cb: Rc<RefCell<Option<Box<dyn FnMut(RequestFrameOptions)>>>>,
    callbacks: RefCell<HeadlessWindowCallbacks>,
}

#[cfg(unix)]
impl HeadlessTestWindow {
    fn new(options: WindowParams, foreground_executor: ForegroundExecutor) -> Self {
        let title = options
            .titlebar
            .as_ref()
            .and_then(|t| t.title.as_ref())
            .map(|s| s.to_string())
            .unwrap_or_default();
        let bounds = options.window_bounds.get_bounds();
        let bounds = if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
            Bounds::new(point(px(0.), px(0.)), size(px(1200.), px(800.)))
        } else {
            bounds
        };
        Self {
            state: Mutex::new(HeadlessWindowState {
                bounds,
                title,
                bg_appearance: WindowBackgroundAppearance::Opaque,
                input_handler: None,
            }),
            atlas: Arc::new(HeadlessAtlas::default()),
            foreground_executor,
            frame_scheduled: Rc::new(Cell::new(false)),
            request_frame_cb: Rc::new(RefCell::new(None)),
            callbacks: RefCell::new(HeadlessWindowCallbacks::default()),
        }
    }
}

#[cfg(unix)]
impl raw_window_handle::HasWindowHandle for HeadlessTestWindow {
    fn window_handle(
        &self,
    ) -> std::result::Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError>
    {
        Err(raw_window_handle::HandleError::NotSupported)
    }
}

#[cfg(unix)]
impl raw_window_handle::HasDisplayHandle for HeadlessTestWindow {
    fn display_handle(
        &self,
    ) -> std::result::Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError>
    {
        Err(raw_window_handle::HandleError::NotSupported)
    }
}

#[cfg(unix)]
impl PlatformWindow for HeadlessTestWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).bounds
    }

    fn is_maximized(&self) -> bool {
        false
    }

    fn window_bounds(&self) -> WindowBounds {
        WindowBounds::Windowed(self.bounds())
    }

    fn content_size(&self) -> Size<Pixels> {
        self.bounds().size
    }

    fn resize(&mut self, size: Size<Pixels>) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .bounds
            .size = size;
    }

    fn scale_factor(&self) -> f32 {
        2.0
    }

    fn appearance(&self) -> WindowAppearance {
        WindowAppearance::Dark
    }

    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        None
    }

    fn mouse_position(&self) -> Point<Pixels> {
        Point::default()
    }

    fn modifiers(&self) -> Modifiers {
        Modifiers::default()
    }

    fn capslock(&self) -> Capslock {
        Capslock::default()
    }

    fn set_input_handler(&mut self, input_handler: PlatformInputHandler) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .input_handler = Some(input_handler);
    }

    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .input_handler
            .take()
    }

    fn prompt(
        &self,
        _level: PromptLevel,
        _msg: &str,
        _detail: Option<&str>,
        _answers: &[PromptButton],
    ) -> Option<futures::channel::oneshot::Receiver<usize>> {
        None
    }

    fn activate(&self) {}

    fn is_active(&self) -> bool {
        true
    }

    fn visibility(&self) -> WindowVisibility {
        WindowVisibility::Visible
    }

    fn is_hovered(&self) -> bool {
        false
    }

    fn background_appearance(&self) -> WindowBackgroundAppearance {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .bg_appearance
    }

    fn set_title(&mut self, title: &str) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).title = title.to_string();
    }

    fn get_title(&self) -> String {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .title
            .clone()
    }

    fn set_background_appearance(&self, background_appearance: WindowBackgroundAppearance) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .bg_appearance = background_appearance;
    }

    fn minimize(&self) {}

    fn zoom(&self) {}

    fn toggle_fullscreen(&self) {}

    fn is_fullscreen(&self) -> bool {
        false
    }

    fn schedule_frame(&self) {
        if self.frame_scheduled.replace(true) {
            return;
        }
        let flag = Rc::clone(&self.frame_scheduled);
        let cb_slot = Rc::clone(&self.request_frame_cb);
        self.foreground_executor
            .spawn(async move {
                flag.set(false);
                let mut cb_opt = cb_slot.borrow_mut().take();
                if let Some(ref mut cb) = cb_opt {
                    cb(RequestFrameOptions::default());
                }
                if cb_slot.borrow().is_none() {
                    *cb_slot.borrow_mut() = cb_opt;
                }
            })
            .detach();
    }

    fn on_request_frame(&self, callback: Box<dyn FnMut(RequestFrameOptions)>) {
        *self.request_frame_cb.borrow_mut() = Some(callback);
    }

    fn on_input(&self, callback: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
        self.callbacks.borrow_mut().input = Some(callback);
    }

    fn on_active_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.callbacks.borrow_mut().active_status = Some(callback);
    }

    fn on_visibility_change(&self, callback: Box<dyn FnMut(WindowVisibility)>) {
        self.callbacks.borrow_mut().visibility = Some(callback);
    }

    fn on_hover_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.callbacks.borrow_mut().hover_status = Some(callback);
    }

    fn on_resize(&self, callback: Box<dyn FnMut(Size<Pixels>, f32)>) {
        self.callbacks.borrow_mut().resize = Some(callback);
    }

    fn on_moved(&self, callback: Box<dyn FnMut()>) {
        self.callbacks.borrow_mut().moved = Some(callback);
    }

    fn on_display_changed(&self, callback: Box<dyn FnMut()>) {
        self.callbacks.borrow_mut().display_changed = Some(callback);
    }

    fn on_should_close(&self, callback: Box<dyn FnMut() -> bool>) {
        self.callbacks.borrow_mut().should_close = Some(callback);
    }

    fn on_hit_test_window_control(&self, callback: Box<dyn FnMut() -> Option<WindowControlArea>>) {
        self.callbacks.borrow_mut().hit_test_control = Some(callback);
    }

    fn on_close(&self, callback: Box<dyn FnOnce()>) {
        self.callbacks.borrow_mut().close = Some(callback);
    }

    fn on_appearance_changed(&self, callback: Box<dyn FnMut()>) {
        self.callbacks.borrow_mut().appearance_changed = Some(callback);
    }

    fn draw(&self, _scene: &Scene) {}

    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        Arc::clone(&self.atlas)
    }

    fn is_subpixel_rendering_supported(&self) -> bool {
        false
    }

    fn gpu_specs(&self) -> Option<GpuSpecs> {
        None
    }

    fn update_ime_position(&self, _bounds: Bounds<Pixels>) {}
}
