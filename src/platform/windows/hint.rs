//! The hint window: layered (`UpdateLayeredWindow`, per-pixel alpha),
//! topmost, click-through, never activated, owned by the bar window. Created on first use and
//! reused. A new hint fades in, driven by the bar window's timer.

use std::cell::{Cell, RefCell};
use std::mem::size_of;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, HWND_TOPMOST, RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, SetWindowTextW, ShowWindow, ULW_ALPHA,
    UpdateLayeredWindow, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

use super::render::Renderer;
use crate::platform::guard::guard;
use crate::platform::{Canvas, Rect};

const CLASS_NAME: PCWSTR = w!("Infodock.Hint");

/// The fade-in of a layered window: when it started and how long it takes. None once it is done,
/// and none at all for a window that is there at once.
#[derive(Default)]
pub(super) struct FadeIn(Cell<Option<(Instant, Duration)>>);

impl FadeIn {
    pub(super) fn start(&self, length: Duration) {
        let fade = (!length.is_zero()).then(|| (Instant::now(), length));
        self.0.set(fade);
    }

    /// The opacity it has reached.
    pub(super) fn alpha(&self) -> u8 {
        self.0.get().map_or(255, |(since, length)| {
            let progress = since.elapsed().as_secs_f32() / length.as_secs_f32();
            (progress.min(1.0) * 255.0) as u8
        })
    }

    pub(super) fn stop(&self) {
        self.0.set(None);
    }
}

fn blend(alpha: u8) -> BLENDFUNCTION {
    BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: alpha,
        AlphaFormat: AC_SRC_ALPHA as u8,
    }
}

/// The hint window only shows what it is given; everything goes to the default procedure.
unsafe extern "system" fn hint_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    guard(
        "the hint window's procedure",
        || LRESULT(0),
        // SAFETY: default processing for our own window.
        || unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    )
}

/// Gives `hwnd` the title `name`, which screen readers read as its name, when it
/// differs from `last`.
pub(super) fn name_window(hwnd: HWND, name: &str, last: &RefCell<String>) {
    if *last.borrow() != name {
        // SAFETY: plain call on our own window.
        if unsafe { SetWindowTextW(hwnd, &HSTRING::from(name)) }.is_ok() {
            *last.borrow_mut() = name.to_owned();
        }
    }
}

pub(super) struct HintWindow {
    hwnd: HWND,
    /// Its title as last set.
    name: RefCell<String>,
    renderer: RefCell<Renderer>,
    visible: Cell<bool>,
    fade: FadeIn,
}

impl HintWindow {
    /// Creates the (hidden) hint window, owned by the bar window.
    pub(super) fn new(owner: HWND) -> Result<Self> {
        // SAFETY: plain class registration and window creation; the window is never destroyed
        // before the process ends.
        unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None)?.into();
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(hint_proc),
                hInstance: instance,
                lpszClassName: CLASS_NAME,
                ..Default::default()
            };
            // A second registration fails harmlessly.
            RegisterClassExW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE,
                CLASS_NAME,
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                Some(owner),
                None,
                Some(instance),
                None,
            )?;
            Ok(Self {
                hwnd,
                name: RefCell::new(String::new()),
                renderer: RefCell::new(Renderer::new()?),
                visible: Cell::new(false),
                fade: FadeIn::default(),
            })
        }
    }

    /// Renders and shows the hint at `rect` (physical screen px), titled `name` for screen
    /// readers; one that appears fades in over `fade`. Returns whether a fade-in started (the
    /// caller then steps it with [`Self::fade_step`]).
    pub(super) fn show(
        &self,
        rect: Rect,
        scale: f32,
        name: &str,
        fade: Duration,
        paint: &mut dyn FnMut(&mut dyn Canvas),
    ) -> Result<bool> {
        name_window(self.hwnd, name, &self.name);
        let (width, height) = (rect.width().max(1), rect.height().max(1));
        let dc = self
            .renderer
            .borrow_mut()
            .draw(width, height, scale, |canvas| paint(canvas))?;
        let appearing = !self.visible.get();
        if appearing {
            self.fade.start(fade);
        }
        let alpha = self.fade.alpha();
        // SAFETY: plain calls on our own window; the frame's DC stays valid until the next draw.
        unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&POINT {
                    x: rect.left,
                    y: rect.top,
                }),
                Some(&SIZE {
                    cx: width,
                    cy: height,
                }),
                Some(dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend(alpha)),
                ULW_ALPHA,
            )?;
            if appearing {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
                self.visible.set(true);
            }
        }
        Ok(appearing && !fade.is_zero())
    }

    /// Advances the fade-in; returns whether it goes on.
    pub(super) fn fade_step(&self) -> bool {
        if !self.visible.get() {
            return false;
        }
        let alpha = self.fade.alpha();
        // SAFETY: changes only the window's opacity; position, size and content stay.
        let _ = unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                None,
                None,
                None,
                None,
                None,
                COLORREF(0),
                Some(&blend(alpha)),
                ULW_ALPHA,
            )
        };
        if alpha == 255 {
            self.fade.stop();
        }
        alpha < 255
    }

    pub(super) fn hide(&self) {
        if self.visible.replace(false) {
            self.fade.stop();
            // SAFETY: plain call on our own window.
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }
}
