//! Finding the title image among the process's loaded modules.

use core::ffi::c_void;
use core::mem;
use core::ptr;
use core::slice;

use crate::gta_plus::{
    MEMBERSHIP_ENTRY, MEMBERSHIP_RVA, PRODUCT_STATUS_ENTRY, PRODUCT_STATUS_RVA,
};

type Handle = *mut c_void;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> Handle;
    fn K32EnumProcessModules(
        process: Handle,
        modules: *mut Handle,
        size: u32,
        needed: *mut u32,
    ) -> i32;
}

/// The base of the first loaded module that is the supported title build.
pub fn matching_title_image() -> Option<usize> {
    let mut modules = [ptr::null_mut(); 1024];
    let mut needed = 0u32;
    // SAFETY: the current process's pseudo handle and a local array.
    let listed = unsafe {
        K32EnumProcessModules(
            GetCurrentProcess(),
            modules.as_mut_ptr(),
            mem::size_of_val(&modules) as u32,
            &mut needed,
        )
    };
    if listed == 0 {
        return None;
    }
    let count = (needed as usize / mem::size_of::<Handle>()).min(modules.len());
    modules[..count]
        .iter()
        .map(|&module| module as usize)
        .find(|&base| matches_title(base))
}

/// True when `base` is the supported title image: a PE whose entries at both
/// hook RVAs are the disassembled prologues. This is name-agnostic, so it
/// works under any loader that maps the image as a module.
pub fn matches_title(base: usize) -> bool {
    if base == 0 {
        return false;
    }
    // SAFETY: base is a module handle from the loader, so its PE image is
    // mapped and readable; the PE header is checked before anything further.
    unsafe {
        if ptr::read_unaligned(base as *const u16) != 0x5a4d {
            return false; // "MZ"
        }
        let nt = base + ptr::read_unaligned((base + 0x3c) as *const u32) as usize;
        if ptr::read_unaligned(nt as *const u32) != u32::from_le_bytes(*b"PE\0\0") {
            return false;
        }
        let image_size = ptr::read_unaligned((nt + 0x50) as *const u32) as usize;
        if image_size < MEMBERSHIP_RVA + MEMBERSHIP_ENTRY.len()
            || image_size < PRODUCT_STATUS_RVA + PRODUCT_STATUS_ENTRY.len()
        {
            return false;
        }
        let membership =
            slice::from_raw_parts((base + MEMBERSHIP_RVA) as *const u8, MEMBERSHIP_ENTRY.len());
        let product = slice::from_raw_parts(
            (base + PRODUCT_STATUS_RVA) as *const u8,
            PRODUCT_STATUS_ENTRY.len(),
        );
        membership == &MEMBERSHIP_ENTRY[..] && product == &PRODUCT_STATUS_ENTRY[..]
    }
}
