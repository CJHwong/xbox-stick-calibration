use eframe::egui;
use std::cell::Cell;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use windows_sys::core::w;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::{Shell::*, WindowsAndMessaging::*};

const CLASS: *const u16 = w!("XboxStickCalibration.Tray");
const CALLBACK: u32 = WM_APP + 31;
const REOPEN: u32 = WM_APP + 32;
const PLAY_STATE: u32 = WM_APP + 33;
const BACKGROUND_WORK: u32 = WM_APP + 34;
const EXPLORER_RETRY: usize = 1;
const WORKER_POLL: usize = 2;
const OPEN: usize = 1;
const START: usize = 2;
const STOP: usize = 3;
const QUIT: usize = 4;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Action {
    Open,
    StartPlay,
    StopPlay,
    Quit,
}

pub fn reopen_existing() -> bool {
    unsafe {
        let window = FindWindowW(CLASS, null());
        !window.is_null() && PostMessageW(window, REOPEN, 0, 0) != 0
    }
}

pub struct Tray {
    window: isize,
    events: Receiver<Action>,
    worker: Option<JoinHandle<()>>,
    play_state: Option<(bool, bool)>,
    background_work: bool,
}

impl Tray {
    pub fn new(context: egui::Context, main_window: isize) -> Result<Self, String> {
        let (commands, events) = mpsc::channel();
        let (startup, ready) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("Notification area".into())
            .spawn(move || unsafe {
                let result = run(main_window, context, commands, &startup);
                if let Err(error) = result {
                    let _ = startup.send(Err(error));
                }
            })
            .map_err(|error| error.to_string())?;
        let window = ready.recv().map_err(|error| error.to_string())??;
        Ok(Self {
            window,
            events,
            worker: Some(worker),
            play_state: None,
            background_work: false,
        })
    }

    pub fn try_recv(&self) -> Option<Action> {
        self.events.try_recv().ok()
    }

    pub fn set_background_work(&mut self, active: bool) {
        if self.background_work == active {
            return;
        }
        self.background_work = active;
        unsafe {
            PostMessageW(self.window as HWND, BACKGROUND_WORK, active as usize, 0);
        }
    }

    pub fn set_play(&mut self, playing: bool, enabled: bool) {
        if self.play_state == Some((playing, enabled)) {
            return;
        }
        self.play_state = Some((playing, enabled));
        unsafe {
            PostMessageW(
                self.window as HWND,
                PLAY_STATE,
                playing as usize,
                enabled as isize,
            );
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            // The popup has its own modal loop. Cancel it before closing its owner.
            PostMessageW(self.window as HWND, WM_CANCELMODE, 0, 0);
            PostMessageW(self.window as HWND, WM_CLOSE, 0, 0);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct State {
    main: HWND,
    context: egui::Context,
    actions: Sender<Action>,
    icon: HICON,
    taskbar_created: u32,
    playing: Cell<bool>,
    enabled: Cell<bool>,
}

impl State {
    fn emit(&self, action: Action) {
        if self.actions.send(action).is_err() {
            return;
        }
        self.context.request_repaint();
        unsafe {
            // Winit translates this posted message into a redraw even when the window is hidden.
            PostMessageW(self.main, WM_PAINT, 0, 0);
        }
    }

    fn notification(&self, window: HWND) -> NOTIFYICONDATAW {
        let mut notice: NOTIFYICONDATAW = unsafe { zeroed() };
        notice.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        notice.hWnd = window;
        notice.uID = 1;
        notice.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        notice.uCallbackMessage = CALLBACK;
        notice.hIcon = self.icon;
        let tip = if self.playing.get() {
            "Xbox Stick Calibration (Play on)"
        } else {
            "Xbox Stick Calibration"
        };
        for (cell, character) in notice.szTip.iter_mut().zip(tip.encode_utf16()) {
            *cell = character;
        }
        notice
    }

    unsafe fn add_icon(&self, window: HWND) -> bool {
        let mut notice = self.notification(window);
        if Shell_NotifyIconW(NIM_ADD, &notice) == 0 {
            return false;
        }
        notice.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        if Shell_NotifyIconW(NIM_SETVERSION, &notice) != 0 {
            return true;
        }
        Shell_NotifyIconW(NIM_DELETE, &notice);
        false
    }

    unsafe fn popup(&self, window: HWND, location: WPARAM) {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            self.emit(Action::Open);
            return;
        }
        let play = if self.playing.get() {
            (STOP, w!("Stop Play"))
        } else {
            (START, w!("Start Play"))
        };
        let flags = if self.enabled.get() {
            MF_STRING
        } else {
            MF_STRING | MF_GRAYED
        };
        let complete = AppendMenuW(menu, MF_STRING, OPEN, w!("Open calibration")) != 0
            && AppendMenuW(menu, flags, play.0, play.1) != 0
            && AppendMenuW(menu, MF_SEPARATOR, 0, null()) != 0
            && AppendMenuW(menu, MF_STRING, QUIT, w!("Quit")) != 0;
        if complete {
            SetForegroundWindow(window);
            let selection = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                location as i16 as i32,
                (location >> 16) as i16 as i32,
                0,
                window,
                null(),
            );
            if let Some(action) = match selection as usize {
                OPEN => Some(Action::Open),
                START => Some(Action::StartPlay),
                STOP => Some(Action::StopPlay),
                QUIT => Some(Action::Quit),
                _ => None,
            } {
                self.emit(action);
            }
            PostMessageW(window, WM_NULL, 0, 0);
        } else {
            self.emit(Action::Open);
        }
        DestroyMenu(menu);
    }
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    param: WPARAM,
    detail: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        let create = &*(detail as *const CREATESTRUCTW);
        SetWindowLongPtrW(window, GWLP_USERDATA, create.lpCreateParams as isize);
    }
    let Some(state) = (GetWindowLongPtrW(window, GWLP_USERDATA) as *const State).as_ref() else {
        return DefWindowProcW(window, message, param, detail);
    };
    match message {
        CALLBACK => match detail as u32 & 0xffff {
            NIN_SELECT => state.emit(Action::Open),
            keyboard if keyboard == NIN_SELECT | NINF_KEY => state.emit(Action::Open),
            WM_CONTEXTMENU => state.popup(window, param),
            _ => {}
        },
        REOPEN => state.emit(Action::Open),
        PLAY_STATE => {
            state.playing.set(param != 0);
            state.enabled.set(detail != 0);
            Shell_NotifyIconW(NIM_MODIFY, &state.notification(window));
        }
        BACKGROUND_WORK => {
            if param != 0 {
                SetTimer(window, WORKER_POLL, 500, None);
            } else {
                KillTimer(window, WORKER_POLL);
            }
        }
        WM_TIMER if param == WORKER_POLL => {
            state.context.request_repaint();
            PostMessageW(state.main, WM_PAINT, 0, 0);
        }
        restart
            if restart == state.taskbar_created
                || (message == WM_TIMER && param == EXPLORER_RETRY) =>
        {
            if state.add_icon(window) {
                KillTimer(window, EXPLORER_RETRY);
            } else {
                SetTimer(window, EXPLORER_RETRY, 1500, None);
            }
        }
        WM_DESTROY => {
            Shell_NotifyIconW(NIM_DELETE, &state.notification(window));
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(window, message, param, detail),
    }
    0
}

fn bitmap_resource(size: usize, rgba: &[u8]) -> Vec<u8> {
    let mut bitmap = Vec::new();
    bitmap.extend(40_u32.to_le_bytes());
    bitmap.extend((size as i32).to_le_bytes());
    bitmap.extend((2 * size as i32).to_le_bytes());
    bitmap.extend(1_u16.to_le_bytes());
    bitmap.extend(32_u16.to_le_bytes());
    bitmap.resize(40, 0);
    for row in rgba.chunks_exact(size * 4).rev() {
        for pixel in row.as_chunks::<4>().0 {
            bitmap.extend([pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
    }
    let mask_stride = size.div_ceil(32) * 4;
    bitmap.resize(bitmap.len() + size * mask_stride, 0);
    bitmap
}

fn last_error(operation: &str) -> String {
    format!("{operation}: {}", std::io::Error::last_os_error())
}

unsafe fn run(
    main: isize,
    context: egui::Context,
    actions: Sender<Action>,
    startup: &mpsc::SyncSender<Result<isize, String>>,
) -> Result<(), String> {
    let instance = GetModuleHandleW(null());
    let class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        lpszClassName: CLASS,
        ..zeroed()
    };
    if RegisterClassW(&class) == 0 {
        return Err(last_error("Register tray window"));
    }
    let bitmap = bitmap_resource(32, &crate::icon::rgba(32));
    let icon =
        CreateIconFromResourceEx(bitmap.as_ptr(), bitmap.len() as u32, 1, 0x30000, 32, 32, 0);
    if icon.is_null() {
        let error = last_error("Create tray icon");
        UnregisterClassW(CLASS, instance);
        return Err(error);
    }
    let state = State {
        main: main as HWND,
        context,
        actions,
        icon,
        taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
        playing: Cell::new(false),
        enabled: Cell::new(false),
    };
    let result = window_loop(&state, instance, startup);
    DestroyIcon(icon);
    UnregisterClassW(CLASS, instance);
    result
}

unsafe fn window_loop(
    state: &State,
    instance: *mut core::ffi::c_void,
    startup: &mpsc::SyncSender<Result<isize, String>>,
) -> Result<(), String> {
    if state.taskbar_created == 0 {
        return Err(last_error("Register taskbar restart message"));
    }
    // Explorer broadcasts TaskbarCreated to top-level windows. A message-only window would miss it.
    let window = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        CLASS,
        CLASS,
        WS_POPUP,
        0,
        0,
        0,
        0,
        null_mut(),
        null_mut(),
        instance,
        state as *const State as _,
    );
    if window.is_null() {
        return Err(last_error("Create tray window"));
    }
    if !state.add_icon(window) {
        let error = last_error("Add notification icon");
        DestroyWindow(window);
        return Err(error);
    }
    if startup.send(Ok(window as isize)).is_err() {
        DestroyWindow(window);
        return Ok(());
    }
    let mut message: MSG = zeroed();
    loop {
        match GetMessageW(&mut message, null_mut(), 0, 0) {
            -1 => {
                let error = last_error("Read tray message");
                DestroyWindow(window);
                return Err(error);
            }
            0 => return Ok(()),
            _ => {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn bitmap_resource_preserves_alpha_and_flips_rows_for_windows() {
        let rgba = [5, 6, 7, 8, 0, 0, 0, 0, 1, 2, 3, 4, 0, 0, 0, 0];
        let bitmap = super::bitmap_resource(2, &rgba);
        assert_eq!(&bitmap[40..44], &[3, 2, 1, 4]);
        assert_eq!(&bitmap[48..52], &[7, 6, 5, 8]);
        assert_eq!(bitmap.len(), 40 + 16 + 8);
    }
}
