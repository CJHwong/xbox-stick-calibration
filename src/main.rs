#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod cloak;
#[cfg(windows)]
mod icon;
#[cfg(windows)]
mod play;
#[cfg(any(windows, test))]
mod profile;
#[cfg(windows)]
mod scan;
#[cfg(windows)]
mod setup;
#[cfg(windows)]
mod ui;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Pad {
    pub buttons: u16,
    pub lt: u8,
    pub rt: u8,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
}

pub const GUIDE_BUTTON: u16 = 0x0400;

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct InputState {
    packet: u32,
    pad: Pad,
}

#[cfg(windows)]
pub fn read_pad(slot: u32) -> Option<Pad> {
    #[link(name = "xinput")]
    extern "system" {
        fn XInputGetState(slot: u32, state: *mut InputState) -> u32;
    }
    let mut state = InputState::default();
    (unsafe { XInputGetState(slot, &mut state) } == 0).then_some(state.pad)
}

#[cfg(windows)]
fn read_tester_pad(slot: u32) -> Option<Pad> {
    use std::sync::OnceLock;
    use windows_sys::{
        core::w,
        Win32::System::LibraryLoader::{
            GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
        },
    };
    type ExtendedRead = unsafe extern "system" fn(u32, *mut InputState) -> u32;
    static READER: OnceLock<Option<ExtendedRead>> = OnceLock::new();
    let reader = READER.get_or_init(|| unsafe {
        // Ordinal 100 uses the XINPUT_STATE layout and includes the Guide bit.
        // Keep this system DLL loaded for the lifetime of the cached function pointer.
        let module = LoadLibraryExW(
            w!("xinput1_4.dll"),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if module.is_null() {
            return None;
        }
        GetProcAddress(module, 100usize as *const u8).map(|address| {
            std::mem::transmute::<unsafe extern "system" fn() -> isize, ExtendedRead>(address)
        })
    });
    let Some(read) = reader else {
        return read_pad(slot);
    };
    let mut state = InputState::default();
    (unsafe { read(slot, &mut state) } == 0).then_some(state.pad)
}

#[cfg(windows)]
fn start() -> Result<(), String> {
    match std::env::args().nth(1).as_deref() {
        None => ui::run(),
        Some("--play") => play::run(),
        Some("--restore") => cloak::recover(),
        Some("--setup-drivers") => setup::run(),
        Some(_) => Err("Unknown option.".into()),
    }
}

#[cfg(windows)]
fn main() {
    if let Err(error) = start() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
#[cfg(not(windows))]
fn main() {
    eprintln!("Run Xbox Stick Calibration on Windows.");
}
