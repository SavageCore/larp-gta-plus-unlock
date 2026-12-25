//! A minimal x64 detour for the two title functions this mod hooks.
//!
//! ```text
//! target:      jmp relay            ; E9 rel32 over its first instructions
//! relay:       jmp [rip+0]; <hook>
//! trampoline:  <the displaced instructions>
//!              jmp target + their length
//! ```
//!
//! The caller names the displaced bytes (whole, position-independent
//! instructions from the disassembly of the one supported build); they are
//! checked against the image before anything is written, so another build is
//! refused rather than broken. There is no instruction decoder and no
//! relocation: both prologues are pushes and a stack adjustment.

use core::cell::Cell;
use core::ffi::c_void;
use core::ptr;
use core::slice;
use core::sync::atomic::{AtomicUsize, Ordering};

const MEM_COMMIT: u32 = 0x1000;
const MEM_RESERVE: u32 = 0x2000;
const PAGE_EXECUTE_READ: u32 = 0x20;
const PAGE_EXECUTE_READWRITE: u32 = 0x40;
const PAGE_READWRITE: u32 = 0x04;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
    fn VirtualAlloc(
        address: *mut c_void,
        size: usize,
        allocation_type: u32,
        protect: u32,
    ) -> *mut c_void;
    fn VirtualProtect(
        address: *const c_void,
        size: usize,
        new_protect: u32,
        old_protect: *mut u32,
    ) -> i32;
    fn FlushInstructionCache(
        process: *mut c_void,
        address: *const c_void,
        size: usize,
    ) -> i32;
}

/// `jmp [rip+0]`, followed by the absolute address.
const RELAY: [u8; 6] = [0xff, 0x25, 0, 0, 0, 0];
const RELAY_LEN: usize = RELAY.len() + core::mem::size_of::<u64>();
const PAGE: usize = 0x1000;
const GRANULARITY: usize = 0x10000;
/// The most bytes a detour displaces here (the prologues are 5 and 7).
const MAX_DISPLACED: usize = 19;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetourError {
    /// Fewer than five bytes: no room for the jump.
    TooShort,
    /// The image does not hold the expected instructions.
    OtherCode,
    /// No page within a 32-bit jump of the target.
    NoRoomNearby,
    /// A page or the target could not be made writable or executable.
    Protect,
    /// The instruction cache could not be flushed after writing code.
    Flush,
    /// The jump was written but the original bytes could not be restored;
    /// the detour may still be active.
    RollbackFailed,
}

/// A detour written into a nearby page but not yet in place.
#[derive(Debug)]
pub struct Prepared {
    target: usize,
    len: usize,
    relay: usize,
    trampoline: usize,
    /// The target's original bytes, kept so [`Prepared::rollback`] can put
    /// them back.
    displaced: [u8; MAX_DISPLACED],
    /// The target's protection before commit made it writable; 0 until
    /// commit has run. `Cell` because commit takes `&self`.
    protect: Cell<u32>,
}

/// Checks `displaced` against the code at `target`, and writes the relay and
/// the trampoline for `hook` into a page within reach of it. Nothing at
/// `target` changes until [`Prepared::commit`].
///
/// # Safety
/// `target` is the start of a function in mapped code whose first
/// `displaced.len()` bytes are whole instructions that no branch targets and
/// that hold no relative branch or RIP-relative operand; `hook` has the
/// function's signature and lives as long as the process.
pub unsafe fn prepare(
    target: usize,
    displaced: &[u8],
    hook: usize,
) -> Result<Prepared, DetourError> {
    let len = displaced.len();
    if !(5..=MAX_DISPLACED).contains(&len) {
        return Err(DetourError::TooShort);
    }
    // SAFETY: mapped code, by contract.
    if unsafe { slice::from_raw_parts(target as *const u8, len) } != displaced {
        return Err(DetourError::OtherCode);
    }
    let page = alloc_near(target)?;
    let relay = page;
    let trampoline = page + RELAY_LEN;

    let mut code = [0u8; RELAY_LEN + MAX_DISPLACED + 5];
    code[..RELAY.len()].copy_from_slice(&RELAY);
    code[RELAY.len()..RELAY_LEN].copy_from_slice(&(hook as u64).to_le_bytes());
    code[RELAY_LEN..RELAY_LEN + len].copy_from_slice(displaced);
    let back = RELAY_LEN + len;
    // `back` is an index into `code`, which is written at `page`: the jump's
    // next instruction is at page + back + 5, not trampoline + back + 5.
    let jump = i32::try_from(target as i64 + len as i64 - (page as i64 + back as i64 + 5))
        .map_err(|_| DetourError::NoRoomNearby)?;
    code[back] = 0xE9;
    code[back + 1..back + 5].copy_from_slice(&jump.to_le_bytes());
    let written = back + 5;

    // SAFETY: our fresh private page, writable now and executable after.
    unsafe {
        ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, written);
        let mut old = 0u32;
        if VirtualProtect(page as *const c_void, PAGE, PAGE_EXECUTE_READ, &mut old) == 0 {
            return Err(DetourError::Protect);
        }
        if FlushInstructionCache(GetCurrentProcess(), page as *const c_void, written) == 0 {
            return Err(DetourError::Flush);
        }
    }
    let mut saved = [0u8; MAX_DISPLACED];
    saved[..len].copy_from_slice(displaced);
    Ok(Prepared { target, len, relay, trampoline, displaced: saved, protect: Cell::new(0) })
}

impl Prepared {
    /// Puts the jump in place and publishes the trampoline in `original`
    /// before the hook can be reached.
    ///
    /// Every step is checked. A failure before the jump is written leaves
    /// the target untouched; a failure after it (restoring protection or
    /// flushing the instruction cache) undoes the jump with
    /// [`Prepared::rollback`] before returning, so an `Err` other than
    /// [`DetourError::RollbackFailed`] means no change remains in place.
    pub fn commit(&self, original: &AtomicUsize) -> Result<(), DetourError> {
        let jump = i32::try_from(self.relay as i64 - (self.target as i64 + 5))
            .map_err(|_| DetourError::NoRoomNearby)?;
        // SAFETY: the target is mapped code of `len` bytes, by prepare's contract.
        unsafe {
            let mut old = 0u32;
            if VirtualProtect(
                self.target as *const c_void,
                self.len,
                PAGE_EXECUTE_READWRITE,
                &mut old,
            ) == 0
            {
                return Err(DetourError::Protect);
            }
            self.protect.set(old);
            original.store(self.trampoline, Ordering::Release);
            let entry = slice::from_raw_parts_mut(self.target as *mut u8, self.len);
            entry[0] = 0xE9;
            entry[1..5].copy_from_slice(&jump.to_le_bytes());
            entry[5..].fill(0xcc);
            let mut current = 0u32;
            if VirtualProtect(self.target as *const c_void, self.len, old, &mut current) == 0 {
                return Err(match self.rollback(original) {
                    Ok(()) => DetourError::Protect,
                    Err(_) => DetourError::RollbackFailed,
                });
            }
            if FlushInstructionCache(GetCurrentProcess(), self.target as *const c_void, self.len)
                == 0
            {
                return Err(match self.rollback(original) {
                    Ok(()) => DetourError::Flush,
                    Err(_) => DetourError::RollbackFailed,
                });
            }
        }
        Ok(())
    }

    /// Undoes [`Prepared::commit`]: restores the original bytes, clears
    /// `original`, and restores the target's original protection, checking
    /// every step. The relay/trampoline page is left allocated but
    /// unreachable once the target bytes are back.
    ///
    /// The caller keeps prepare's contract: no thread is executing the
    /// target or the hook while this runs.
    pub fn rollback(&self, original: &AtomicUsize) -> Result<(), DetourError> {
        // SAFETY: the target is mapped code of `len` bytes, by prepare's contract.
        unsafe {
            let mut old = 0u32;
            if VirtualProtect(
                self.target as *const c_void,
                self.len,
                PAGE_EXECUTE_READWRITE,
                &mut old,
            ) == 0
            {
                return Err(DetourError::Protect);
            }
            // Commit's saved protection wins: if restoring it failed
            // there, the page may still be writable and `old` would
            // wrongly be the writable value.
            let restore = match self.protect.get() {
                0 => old,
                saved => saved,
            };
            ptr::copy_nonoverlapping(
                self.displaced.as_ptr(),
                self.target as *mut u8,
                self.len,
            );
            original.store(0, Ordering::Release);
            let mut current = 0u32;
            if VirtualProtect(self.target as *const c_void, self.len, restore, &mut current) == 0
            {
                return Err(DetourError::Protect);
            }
            if FlushInstructionCache(GetCurrentProcess(), self.target as *const c_void, self.len)
                == 0
            {
                return Err(DetourError::Flush);
            }
        }
        Ok(())
    }
}

/// The outcome of committing a pair of detours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairError {
    /// Nothing remains in place: either nothing was committed, or the
    /// first detour was rolled back after the second failed.
    Failed(DetourError),
    /// A detour may still be in place because rolling it back failed.
    RollbackFailed(DetourError),
}

fn pair_error(error: DetourError) -> PairError {
    match error {
        DetourError::RollbackFailed => PairError::RollbackFailed(error),
        error => PairError::Failed(error),
    }
}

/// Commits `first`, then `second`. If the second commit fails, the first
/// detour is rolled back, so a failure leaves both targets as they were
/// unless a rollback itself fails (see [`PairError::RollbackFailed`]).
pub fn commit_pair(
    first: &Prepared,
    first_original: &AtomicUsize,
    second: &Prepared,
    second_original: &AtomicUsize,
) -> Result<(), PairError> {
    first.commit(first_original).map_err(pair_error)?;
    if let Err(error) = second.commit(second_original) {
        let second_may_remain = matches!(error, DetourError::RollbackFailed);
        // Best effort even when the second detour may remain: the pair is
        // only consistent with both gone or both in place.
        let first_rolled_back = first.rollback(first_original).is_ok();
        return Err(if second_may_remain || !first_rolled_back {
            PairError::RollbackFailed(error)
        } else {
            PairError::Failed(error)
        });
    }
    Ok(())
}

/// A zeroed, read/write page within a 32-bit jump of `target`.
fn alloc_near(target: usize) -> Result<usize, DetourError> {
    let around = target & !(GRANULARITY - 1);
    for step in 1..=0x7fff {
        let distance = step * GRANULARITY;
        for candidate in [around.checked_add(distance), around.checked_sub(distance)] {
            let Some(address) = candidate else { continue };
            // SAFETY: reserving free address space; failure returns null.
            let page = unsafe {
                VirtualAlloc(address as *mut c_void, PAGE, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE)
            };
            if !page.is_null() {
                return Ok(page as usize);
            }
        }
    }
    Err(DetourError::NoRoomNearby)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::transmute;

    /// A private executable page holding `code`.
    fn code_page(code: &[u8]) -> usize {
        // SAFETY: a private test allocation; nothing runs its bytes while they are copied.
        unsafe {
            let page = VirtualAlloc(
                ptr::null_mut(),
                PAGE,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            );
            assert!(!page.is_null());
            ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
            FlushInstructionCache(GetCurrentProcess(), page, code.len());
            page as usize
        }
    }

    static FORWARD: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "system" fn plus_one(value: u32) -> u32 {
        // SAFETY: commit publishes the trampoline before the hook is reachable.
        let original: unsafe extern "system" fn(u32) -> u32 =
            unsafe { transmute(FORWARD.load(Ordering::Acquire)) };
        // SAFETY: the same signature as the function it stands in for.
        unsafe { original(value) }.wrapping_add(1)
    }

    #[test]
    fn detours_and_forwards_to_the_original() {
        // push rsi; sub rsp, 20h; mov eax, ecx; add rsp, 20h; pop rsi; ret
        let code = [
            0x56, 0x48, 0x83, 0xec, 0x20, 0x89, 0xc8, 0x48, 0x83, 0xc4, 0x20, 0x5e, 0xc3,
        ];
        let target = code_page(&code);
        // SAFETY: the page holds this function's exact code.
        let function: unsafe extern "system" fn(u32) -> u32 = unsafe { transmute(target) };
        // SAFETY: a plain call of the page's code.
        assert_eq!(unsafe { function(7) }, 7);

        // SAFETY: the page holds the named whole instructions; hook has the same signature.
        let prepared =
            unsafe { prepare(target, &code[..5], plus_one as *const () as usize) }.unwrap();
        prepared.commit(&FORWARD).unwrap();
        // SAFETY: as above.
        assert_eq!(unsafe { function(7) }, 8);
        assert_eq!(unsafe { function(u32::MAX) }, 0);
    }

    // Each test below uses its own hook and original slot, so the tests
    // can run in parallel without stepping on each other's detours.
    static ROLLBACK_FORWARD: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "system" fn plus_one_rollback(value: u32) -> u32 {
        // SAFETY: commit publishes the trampoline before the hook is reachable.
        let original: unsafe extern "system" fn(u32) -> u32 =
            unsafe { transmute(ROLLBACK_FORWARD.load(Ordering::Acquire)) };
        // SAFETY: the same signature as the function it stands in for.
        unsafe { original(value) }.wrapping_add(1)
    }

    static PAIR_FORWARD: AtomicUsize = AtomicUsize::new(0);
    static PAIR_SECOND_FORWARD: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "system" fn plus_one_pair(value: u32) -> u32 {
        // SAFETY: commit publishes the trampoline before the hook is reachable.
        let original: unsafe extern "system" fn(u32) -> u32 =
            unsafe { transmute(PAIR_FORWARD.load(Ordering::Acquire)) };
        // SAFETY: the same signature as the function it stands in for.
        unsafe { original(value) }.wrapping_add(1)
    }

    const MEM_RELEASE: u32 = 0x8000;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualFree(address: *mut c_void, size: usize, free_type: u32) -> i32;
    }

    /// push rsi; sub rsp, 20h; mov eax, ecx; add rsp, 20h; pop rsi; ret
    const IDENTITY: [u8; 13] = [
        0x56, 0x48, 0x83, 0xec, 0x20, 0x89, 0xc8, 0x48, 0x83, 0xc4, 0x20, 0x5e, 0xc3,
    ];

    #[test]
    fn rollback_restores_target_and_clears_original() {
        let target = code_page(&IDENTITY);
        // SAFETY: the page holds this function's exact code.
        let function: unsafe extern "system" fn(u32) -> u32 = unsafe { transmute(target) };
        // SAFETY: the page holds the named whole instructions; hook has the same signature.
        let prepared =
            unsafe { prepare(target, &IDENTITY[..5], plus_one_rollback as *const () as usize) }
                .unwrap();
        prepared.commit(&ROLLBACK_FORWARD).unwrap();
        // SAFETY: as above.
        assert_eq!(unsafe { function(7) }, 8);

        prepared.rollback(&ROLLBACK_FORWARD).unwrap();
        // SAFETY: as above; the original bytes are back in place.
        assert_eq!(unsafe { function(7) }, 7);
        assert_eq!(ROLLBACK_FORWARD.load(Ordering::Acquire), 0);
    }

    #[test]
    fn second_commit_failure_rolls_back_first() {
        let first_target = code_page(&IDENTITY);
        let second_target = code_page(&IDENTITY);
        // SAFETY: the page holds this function's exact code.
        let first_function: unsafe extern "system" fn(u32) -> u32 =
            unsafe { transmute(first_target) };
        // SAFETY: both pages hold the named whole instructions; hooks have the same signature.
        let first = unsafe {
            prepare(first_target, &IDENTITY[..5], plus_one_pair as *const () as usize)
        }
        .unwrap();
        let second = unsafe {
            prepare(second_target, &IDENTITY[..5], plus_one_pair as *const () as usize)
        }
        .unwrap();
        // Freeing the second target makes its commit fail at making the
        // target writable, after the first detour is already in place.
        // SAFETY: a private page allocated by code_page and no longer used.
        let freed = unsafe { VirtualFree(second_target as *mut c_void, 0, MEM_RELEASE) };
        assert_ne!(freed, 0);

        let error =
            commit_pair(&first, &PAIR_FORWARD, &second, &PAIR_SECOND_FORWARD).unwrap_err();
        assert_eq!(error, PairError::Failed(DetourError::Protect));
        // The first detour was rolled back: original bytes and slot restored.
        // SAFETY: as above.
        assert_eq!(unsafe { first_function(7) }, 7);
        assert_eq!(PAIR_FORWARD.load(Ordering::Acquire), 0);
        assert_eq!(PAIR_SECOND_FORWARD.load(Ordering::Acquire), 0);
    }

    #[test]
    fn refuses_code_that_is_not_the_expected_instructions() {
        let code = [0x90u8; 16];
        let target = code_page(&code);
        // SAFETY: the page is mapped code; deliberately wrong bytes must be refused.
        let error = unsafe {
            prepare(target, &[0x56, 0x48, 0x83, 0xec, 0x20], plus_one as *const () as usize)
        }
        .unwrap_err();
        assert_eq!(error, DetourError::OtherCode);
    }
}
