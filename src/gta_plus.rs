//! The GTA+ membership override: two detours in the supported title build.

use core::mem::transmute;
use core::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

use crate::detour::{self, PairError};
use crate::notify::say;

/// The membership kind the title asks about for GTA+.
pub const MEMBERSHIP_KIND: u32 = 0;
/// The product key GTA+ is identified by in the product-status query.
pub const PRODUCT_KEY: u32 = 0x24fb_bfb7;
/// Where that key sits in the product record.
pub const PRODUCT_KEY_AT: usize = 0x10;

/// `(user, membership_kind) -> status` in the supported build.
pub const MEMBERSHIP_RVA: usize = 0x19c_f6b0;
/// push rsi; push rdi; push rbx; sub rsp, 20h.
pub const MEMBERSHIP_ENTRY: [u8; 7] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20];
/// `(context, product) -> status` in the supported build.
pub const PRODUCT_STATUS_RVA: usize = 0x19c_f670;
/// push rsi; sub rsp, 20h.
pub const PRODUCT_STATUS_ENTRY: [u8; 5] = [0x56, 0x48, 0x83, 0xec, 0x20];

type Membership = unsafe extern "system" fn(u32, u32) -> u8;
type ProductStatus = unsafe extern "system" fn(usize, *const u8) -> u8;

static ORIGINAL_MEMBERSHIP: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_PRODUCT_STATUS: AtomicUsize = AtomicUsize::new(0);
/// 0 = not tried, 1 = installing, 2 = installed, 3 = failed.
static STATE: AtomicU8 = AtomicU8::new(0);

unsafe extern "system" fn membership(user: u32, kind: u32) -> u8 {
    if kind == MEMBERSHIP_KIND {
        return 1;
    }
    // SAFETY: commit publishes the original before the hook is reachable.
    let original: Membership = unsafe { transmute(ORIGINAL_MEMBERSHIP.load(Ordering::Acquire)) };
    // SAFETY: the same arguments and ABI as the title's function.
    unsafe { original(user, kind) }
}

unsafe extern "system" fn product_status(context: usize, product: *const u8) -> u8 {
    // SAFETY: the original function reads this same field of its product argument.
    let key = unsafe { product.add(PRODUCT_KEY_AT).cast::<u32>().read_unaligned() };
    if key == PRODUCT_KEY {
        return 1;
    }
    // SAFETY: commit publishes the original before the hook is reachable.
    let original: ProductStatus =
        unsafe { transmute(ORIGINAL_PRODUCT_STATUS.load(Ordering::Acquire)) };
    // SAFETY: the same arguments and ABI as the title's function.
    unsafe { original(context, product) }
}

/// Installs both detours once for the title image at `base`. Its caller has
/// already checked that both entries are the supported build's.
pub fn install_once(base: usize) {
    if STATE.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire).is_err() {
        return;
    }
    // SAFETY: the image check read these entries from the mapped image, and
    // the title has not started (mods load before it).
    match unsafe { install(base) } {
        Ok(()) => {
            STATE.store(2, Ordering::Release);
            say("GTA+ unlock: detours installed; local GTA+ membership is active.");
        }
        Err(PairError::RollbackFailed(_)) => {
            STATE.store(3, Ordering::Release);
            say(concat!(
                "GTA+ unlock: could not install detours; ",
                "rollback failed, a detour may still be active."
            ));
        }
        Err(PairError::Failed(_)) => {
            STATE.store(3, Ordering::Release);
            say("GTA+ unlock: could not install detours; no changes made.");
        }
    }
}

unsafe fn install(base: usize) -> Result<(), PairError> {
    let membership_target = base.wrapping_add(MEMBERSHIP_RVA);
    let product_target = base.wrapping_add(PRODUCT_STATUS_RVA);
    // Build both before either is in place: a failure leaves the image as it was.
    // SAFETY: mapped image entries, by the caller's contract.
    let membership = unsafe {
        detour::prepare(membership_target, &MEMBERSHIP_ENTRY, membership as *const () as usize)
    }
    .map_err(PairError::Failed)?;
    let product = unsafe {
        detour::prepare(product_target, &PRODUCT_STATUS_ENTRY, product_status as *const () as usize)
    }
    .map_err(PairError::Failed)?;
    // If the second commit fails, the first detour is rolled back.
    detour::commit_pair(
        &membership,
        &ORIGINAL_MEMBERSHIP,
        &product,
        &ORIGINAL_PRODUCT_STATUS,
    )
}
