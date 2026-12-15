//! The load-time entry: when the runner's own GTA+ setting is absent, watch
//! for the title image and hand it to [`crate::gta_plus`].

use core::ffi::c_void;
use core::ptr;

use crate::{gta_plus, image};

type Handle = *mut c_void;

const STD_ERROR_HANDLE: u32 = -12i32 as u32;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetEnvironmentVariableW(name: *const u16, buffer: *mut u16, size: u32) -> u32;
    fn OutputDebugStringA(text: *const u8);
    fn GetStdHandle(which: u32) -> Handle;
    fn GetModuleHandleW(name: *const u16) -> Handle;
    fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
    fn WriteFile(
        handle: Handle,
        data: *const u8,
        len: u32,
        written: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
}

#[allow(dead_code)] // the fields document the loader's record; only dll_base is read
#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *const u16,
}

#[allow(dead_code)]
#[repr(C)]
struct LdrDllNotificationData {
    flags: u32,
    full_dll_name: *const UnicodeString,
    base_dll_name: *const UnicodeString,
    dll_base: *mut c_void,
    size_of_image: u32,
}

const LDR_DLL_NOTIFICATION_REASON_LOADED: u32 = 1;

type Notification =
    unsafe extern "system" fn(u32, *const LdrDllNotificationData, *mut c_void);
type Register =
    unsafe extern "system" fn(u32, Option<Notification>, *mut c_void, *mut *mut c_void) -> i32;

const NTDLL: [u16; 10] = wide("ntdll.dll");
const REGISTER_NAME: &[u8] = b"LdrRegisterDllNotification\0";

/// `LdrRegisterDllNotification` is exported by ntdll but absent from the
/// SDK's import library, so it is resolved by name at load time.
fn register_function() -> Option<Register> {
    // SAFETY: ntdll is always loaded and the name is NUL-terminated.
    unsafe {
        let module = GetModuleHandleW(NTDLL.as_ptr());
        if module.is_null() {
            return None;
        }
        let address = GetProcAddress(module, REGISTER_NAME.as_ptr());
        if address.is_null() {
            None
        } else {
            Some(core::mem::transmute::<*mut c_void, Register>(address))
        }
    }
}

const fn wide<const N: usize>(text: &str) -> [u16; N] {
    let bytes = text.as_bytes();
    let mut units = [0u16; N];
    let mut i = 0;
    while i < bytes.len() {
        units[i] = bytes[i] as u16;
        i += 1;
    }
    units
}

const LARP_GTA_PLUS: [u16; 14] = wide("LARP_GTA_PLUS");

/// True when the runner already has a GTA+ setting (the launcher of a build
/// with the built-in option always writes `LARP_GTA_PLUS`, `0` or `1`).
fn runner_owns_setting() -> bool {
    let mut value = [0u16; 8];
    // SAFETY: a NUL-terminated name and a local buffer of its length.
    (unsafe {
        GetEnvironmentVariableW(LARP_GTA_PLUS.as_ptr(), value.as_mut_ptr(), value.len() as u32)
    }) > 0
}

/// CRT constructor: runs when the runner loads this DLL from `mods`.
///
/// # Safety
/// Called by the C runtime during DLL initialization, under the loader lock.
pub unsafe extern "C" fn init() {
    if runner_owns_setting() {
        say("GTA+ unlock: the runner already has a GTA+ setting; leaving the decision to it.");
        return;
    }
    let Some(register) = register_function() else {
        say("GTA+ unlock: loader notifications unavailable; no hooks installed.");
        return;
    };
    let mut cookie = ptr::null_mut();
    // SAFETY: registration is process-wide and the callback is 'static.
    let status = unsafe { register(0, Some(notification), ptr::null_mut(), &mut cookie) };
    if status < 0 {
        say("GTA+ unlock: loader notifications unavailable; no hooks installed.");
        return;
    }
    // A host that loads mods after the title is already mapped: check now.
    if let Some(base) = image::matching_title_image() {
        gta_plus::install_once(base);
    }
}

unsafe extern "system" fn notification(
    reason: u32,
    data: *const LdrDllNotificationData,
    _context: *mut c_void,
) {
    if reason != LDR_DLL_NOTIFICATION_REASON_LOADED || data.is_null() {
        return;
    }
    // SAFETY: the loader passes a valid record for the duration of the call.
    let base = unsafe { (*data).dll_base } as usize;
    if image::matches_title(base) {
        gta_plus::install_once(base);
    }
}

/// Writes one fixed message to the debugger and to stderr, without
/// allocating (this can run under the loader lock).
pub fn say(message: &'static str) {
    let mut text = [0u8; 128];
    let len = message.len().min(text.len() - 1);
    text[..len].copy_from_slice(&message.as_bytes()[..len]);
    // SAFETY: `text` is NUL-terminated; the handle is checked before use.
    unsafe {
        OutputDebugStringA(text.as_ptr());
        let handle = GetStdHandle(STD_ERROR_HANDLE);
        if !handle.is_null() && handle as isize != -1 {
            let mut written = 0u32;
            WriteFile(handle, message.as_ptr(), message.len() as u32, &mut written, ptr::null_mut());
            WriteFile(handle, b"\n".as_ptr(), 1, &mut written, ptr::null_mut());
        }
    }
}
