//! The window itself, its key, and the thread they share.
//!
//! What it knows about the game is its process id, and which window Windows says is in front. It
//! never opens the game's process and never looks at its window.

use crate::key::{Key, Listener};
use crate::picture::{Face, Painter, Picture};
use crate::spot::{Area, Spot};
use crate::{Host, Wishes};
use blackbox_core::log;
use std::cell::Cell;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::w;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetMonitorInfoW,
    MonitorFromWindow, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    GetWindowRect, GetWindowThreadProcessId, LoadCursorW, MsgWaitForMultipleObjectsEx,
    PeekMessageW, RegisterClassW, SetCursor, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    UpdateLayeredWindow, GWL_EXSTYLE, HTCAPTION, HWND_TOPMOST, IDC_SIZEALL, MA_NOACTIVATE, MSG,
    MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_EXITSIZEMOVE, WM_HOTKEY,
    WM_MOUSEACTIVATE, WM_MOVING, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_SETCURSOR, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

/// How often it looks which window is in front.
const LOOK: Duration = Duration::from_millis(250);
/// How often it asks for the key while Windows does not report it. Nobody presses it for less.
const LISTEN: Duration = Duration::from_millis(35);
/// A game that comes to the front may push itself above all others.
const RAISE: Duration = Duration::from_secs(2);
/// Windows reports a key long before it has been noticed otherwise.
const REPORTED: Duration = Duration::from_millis(600);

/// The key counts whatever else is held down, because a player always holds something down.
const HELD: [u32; 8] = [
    0,
    MOD_SHIFT,
    MOD_CONTROL,
    MOD_ALT,
    MOD_SHIFT | MOD_CONTROL,
    MOD_SHIFT | MOD_ALT,
    MOD_CONTROL | MOD_ALT,
    MOD_SHIFT | MOD_CONTROL | MOD_ALT,
];

const STYLE: u32 = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;

thread_local! {
    /// The user has just let go of the window.
    static DROPPED: Cell<bool> = const { Cell::new(false) };
}

pub fn run(mut host: impl Host) {
    let Some(mut window) = Window::new() else {
        log!("the small window could not be created");
        return;
    };
    let mut ear = Ear::default();
    let mut stage = Stage::default();
    let mut next_look = Instant::now();
    loop {
        let now = Instant::now();
        if now >= next_look {
            next_look = now + LOOK;
            let Some(next) = host.wishes() else {
                break;
            };
            let playing = stage.look(next.game);
            if playing && next.face.as_ref().is_some_and(|f| f.loose) {
                host.settled();
            }
            ear.listen_to(window.handle, next.key.filter(|_| stage.listens(&next)));
            window.show(&stage, &next, playing);
        }

        let mut pressed = false;
        // Handles everything that has arrived, above all the key.
        let mut message = MSG::default();
        // SAFETY: the message is valid, and all windows of this thread are its own.
        while unsafe { PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) } != 0 {
            if message.message == WM_HOTKEY {
                pressed = true;
                ear.reported = Some(Instant::now());
            }
            unsafe { DispatchMessageW(&message) };
        }
        pressed |= ear.hears();
        if pressed {
            host.pressed();
            next_look = Instant::now();
        }
        if DROPPED.take() {
            if let Some(spot) = window.spot() {
                host.moved(spot);
                window.at = None;
                next_look = Instant::now();
            }
        }

        let wait = if ear.asks_often() { LISTEN } else { LOOK };
        let wait = wait.min(next_look.saturating_duration_since(Instant::now()));
        let wait = wait.as_millis() as u32 + 1;
        // SAFETY: it waits for nothing but messages.
        unsafe { MsgWaitForMultipleObjectsEx(0, null(), wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
    }
    ear.listen_to(window.handle, None);
}

/// Which window is in front, and on which screen the game was last.
#[derive(Default)]
struct Stage {
    playing: bool,
    /// The window in front lies on another screen than the game.
    beside: bool,
    screen: Option<HMONITOR>,
}

impl Stage {
    /// Returns whether the game is in front.
    fn look(&mut self, game: Option<u32>) -> bool {
        let mut process = 0;
        // SAFETY: the pointer is valid, and both calls cope with a window that is gone.
        let (front, monitor) = unsafe {
            let front = GetForegroundWindow();
            GetWindowThreadProcessId(front, &mut process);
            (front, MonitorFromWindow(front, MONITOR_DEFAULTTOPRIMARY))
        };
        self.playing = game.is_some_and(|id| id == process) && !front.is_null();
        // It may have been unplugged.
        let screen = self.screen.filter(|s| Screen::of(*s).is_some());
        self.screen = screen;
        if self.playing || game.is_none() && screen.is_none() {
            self.screen = Some(monitor);
        }
        self.beside = !front.is_null() && self.screen.is_some_and(|s| s != monitor);
        self.playing
    }

    /// The key belongs to the game while there is one.
    fn listens(&self, wishes: &Wishes) -> bool {
        self.playing || wishes.game.is_none()
    }

    fn is_open(&self, wishes: &Wishes, loose: bool) -> bool {
        loose || self.playing || wishes.game.is_none() || self.beside
    }
}

/// Listens to the key.
#[derive(Default)]
struct Ear {
    key: Option<Key>,
    /// Another program had it before.
    taken: bool,
    listener: Listener,
    /// When Windows last reported the key by itself.
    reported: Option<Instant>,
}

impl Ear {
    fn listen_to(&mut self, window: HWND, key: Option<Key>) {
        if key == self.key {
            return;
        }
        // SAFETY: the window belongs to this thread.
        unsafe {
            for id in 1..=HELD.len() as i32 {
                UnregisterHotKey(window, id);
            }
            if let Some(key) = key {
                // Drops what was pressed before.
                GetAsyncKeyState(i32::from(key.number()));
                let taken = (1..).zip(HELD).map(|(id, held)| {
                    let number = u32::from(key.number());
                    RegisterHotKey(window, id, held | MOD_NOREPEAT, number) == 0
                });
                // The first one is the key alone.
                let taken = taken.collect::<Vec<_>>()[0];
                if taken && !self.taken {
                    log!("another program has the key {key}, so it is asked for");
                }
                self.taken = taken;
            }
        }
        self.key = key;
        self.listener.start_over();
    }

    fn asks_often(&self) -> bool {
        self.key.is_some() && self.listener.is_alone()
    }

    /// Whether the key was pressed without Windows reporting it.
    fn hears(&mut self) -> bool {
        let Some(key) = self.key else {
            return false;
        };
        // SAFETY: no pointers are involved.
        let state = unsafe { GetAsyncKeyState(i32::from(key.number())) } as u16;
        let reported = self.reported.is_some_and(|at| at.elapsed() < REPORTED);
        let alone = self.listener.is_alone();
        let pressed = self
            .listener
            .look(state & 0x8000 != 0, state & 1 != 0, reported);
        if self.listener.is_alone() != alone {
            log!("Windows does not report the key {key} here, so it is asked for");
        }
        pressed
    }
}

struct Window {
    handle: HWND,
    painter: Painter,
    drawn: Option<(Face, f32)>,
    size: (i32, i32),
    at: Option<(i32, i32)>,
    visible: bool,
    loose: bool,
    raised: Instant,
}

impl Window {
    fn new() -> Option<Window> {
        // SAFETY: the class and the window belong to this thread, and all strings are constants.
        let handle = unsafe {
            let module = GetModuleHandleW(null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(answer),
                hInstance: module,
                lpszClassName: w!("BlackBoxOverlay"),
                ..WNDCLASSW::default()
            };
            // Fails when it exists already, which does no harm.
            RegisterClassW(&class);
            CreateWindowExW(
                STYLE | WS_EX_TRANSPARENT,
                class.lpszClassName,
                w!("الصندوق الأسود فوق اللعبة"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                module,
                null(),
            )
        };
        (!handle.is_null()).then(|| Window {
            handle,
            painter: Painter::default(),
            drawn: None,
            size: (0, 0),
            at: None,
            visible: false,
            loose: false,
            raised: Instant::now(),
        })
    }

    fn show(&mut self, stage: &Stage, wishes: &Wishes, playing: bool) {
        let screen = stage.screen.and_then(Screen::of);
        let loose = |face: &Face| face.loose && !playing;
        let face = wishes
            .face
            .as_ref()
            .filter(|face| stage.is_open(wishes, loose(face)));
        let (Some(screen), Some(face)) = (screen, face) else {
            if std::mem::take(&mut self.visible) {
                // SAFETY: the window belongs to this thread.
                unsafe { ShowWindow(self.handle, SW_HIDE) };
            }
            return;
        };

        let face = Face {
            loose: loose(face),
            ..face.clone()
        };
        if face.loose != self.loose {
            self.loose = face.loose;
            let through = if self.loose { 0 } else { WS_EX_TRANSPARENT };
            // SAFETY: the window belongs to this thread.
            unsafe { SetWindowLongPtrW(self.handle, GWL_EXSTYLE, (STYLE | through) as isize) };
        }
        let look = Some((face, screen.scale));
        let mut picture = None;
        if self.drawn != look {
            let (face, scale) = look.as_ref().expect("it was just made");
            let new = self.painter.paint(face, *scale);
            self.size = (new.width as i32, new.height as i32);
            picture = Some(new);
            self.drawn = look;
        }
        let at = wishes.spot.on(screen.area, self.size);
        if picture.is_some() || self.at != Some(at) {
            if !self.draw(picture.as_ref(), at) {
                self.drawn = None;
            }
            self.at = Some(at);
        }
        // SAFETY: the window belongs to this thread.
        unsafe {
            if !self.visible || self.raised.elapsed() > RAISE {
                let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                SetWindowPos(self.handle, HWND_TOPMOST, 0, 0, 0, 0, keep);
                self.raised = Instant::now();
            }
            if !std::mem::replace(&mut self.visible, true) {
                ShowWindow(self.handle, SW_SHOWNOACTIVATE);
            }
        }
    }

    /// Hands a new picture to Windows, or only moves the old one.
    fn draw(&self, picture: Option<&Picture>, (x, y): (i32, i32)) -> bool {
        let at = POINT { x, y };
        let Some(picture) = picture else {
            // SAFETY: only the position is given, so nothing else changes.
            return unsafe {
                UpdateLayeredWindow(
                    self.handle,
                    null_mut(),
                    &at,
                    null(),
                    null_mut(),
                    null(),
                    0,
                    null(),
                    0,
                ) != 0
            };
        };
        let (width, height) = (picture.width as i32, picture.height as i32);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // From top to bottom.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..BITMAPINFOHEADER::default()
            },
            ..BITMAPINFO::default()
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let size = SIZE {
            cx: width,
            cy: height,
        };
        // SAFETY: the bitmap has exactly the size of the picture, and everything that is created
        // here is given back here.
        unsafe {
            let memory = CreateCompatibleDC(null_mut());
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(memory, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(memory);
                return false;
            }
            std::ptr::copy_nonoverlapping(
                picture.pixels.as_ptr(),
                bits.cast::<u8>(),
                picture.pixels.len(),
            );
            let before = SelectObject(memory, bitmap);
            let done = UpdateLayeredWindow(
                self.handle,
                null_mut(),
                &at,
                &size,
                memory,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            );
            SelectObject(memory, before);
            DeleteObject(bitmap);
            DeleteDC(memory);
            done != 0
        }
    }

    /// Where the user has left it.
    fn spot(&self) -> Option<Spot> {
        let mut place = RECT::default();
        // SAFETY: the pointer is valid.
        let (known, monitor) = unsafe {
            (
                GetWindowRect(self.handle, &mut place) != 0,
                MonitorFromWindow(self.handle, MONITOR_DEFAULTTONEAREST),
            )
        };
        let screen = Screen::of(monitor).filter(|_| known)?;
        Some(Spot::of(area(place), screen.area))
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: the window belongs to this thread and is not used any more.
        unsafe { DestroyWindow(self.handle) };
    }
}

struct Screen {
    area: Area,
    scale: f32,
}

impl Screen {
    /// `None` if it has been unplugged.
    fn of(monitor: HMONITOR) -> Option<Screen> {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..MONITORINFO::default()
        };
        let (mut dpi, mut same) = (96, 96);
        // SAFETY: all pointers are valid. Without the second answer, the usual scale does.
        let known = unsafe {
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
            GetMonitorInfoW(monitor, &mut info) != 0
        };
        known.then(|| Screen {
            area: area(info.rcMonitor),
            scale: dpi as f32 / 96.0,
        })
    }
}

fn area(rect: RECT) -> Area {
    Area {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

/// Answers Windows. The mouse only ever reaches this window while it may be dragged.
unsafe extern "system" fn answer(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_NCHITTEST => return HTCAPTION as LRESULT,
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_NCLBUTTONDBLCLK => return 0,
        // A window that is never active would only jump to its new place at the end.
        WM_MOVING => {
            let to = &*(lparam as *const RECT);
            let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            SetWindowPos(window, null_mut(), to.left, to.top, 0, 0, flags);
            return 1;
        }
        WM_SETCURSOR => {
            SetCursor(LoadCursorW(null_mut(), IDC_SIZEALL));
            return 1;
        }
        WM_EXITSIZEMOVE => DROPPED.set(true),
        _ => {}
    }
    DefWindowProcW(window, message, wparam, lparam)
}
