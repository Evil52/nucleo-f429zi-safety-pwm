//! STM32F429 Independent Watchdog (IWDG) driver (`REQ-SAF-004`).
//!
//! Uses the independent 32 kHz LSI oscillator so a main-clock failure or software
//! deadlock deterministically resets the MCU into Safe State within ~500 ms.

use core::ptr::write_volatile;

const IWDG_KR: *mut u32 = 0x4000_3000 as *mut u32;
const IWDG_PR: *mut u32 = 0x4000_3004 as *mut u32;
const IWDG_RLR: *mut u32 = 0x4000_3008 as *mut u32;

// DBGMCU_APB1_FZ (RM0090 38.16.4): freeze IWDG (bit 12), TIM3 (bit 1), TIM4 (bit 2) when halted by debugger.
const DBGMCU_APB1_FZ: *mut u32 = 0xE004_2008 as *mut u32;

const KEY_RELOAD: u32 = 0xAAAA;
const KEY_UNLOCK: u32 = 0x5555;
const KEY_START: u32 = 0xCCCC;

/// Starts the STM32 hardware Independent Watchdog with ~500 ms timeout.
/// Also configures `DBGMCU_APB1_FZ` so an attached SWD debugger can halt the core
/// without triggering spurious IWDG resets during hardware debugging.
pub fn start_iwdg_500ms() {
    // SAFETY: Writing documented STM32F429 RM0090 DBGMCU/IWDG registers during single-core init.
    unsafe {
        let fz = core::ptr::read_volatile(DBGMCU_APB1_FZ);
        write_volatile(DBGMCU_APB1_FZ, fz | (1 << 12) | (1 << 1) | (1 << 2));
        write_volatile(IWDG_KR, KEY_UNLOCK);
        // Prescaler /32 => ~1 kHz tick from 32 kHz LSI
        write_volatile(IWDG_PR, 0x03);
        // Reload = 500 ticks => ~500 ms timeout
        write_volatile(IWDG_RLR, 500);
        write_volatile(IWDG_KR, KEY_RELOAD);
        write_volatile(IWDG_KR, KEY_START);
    }
}

/// Refreshes the hardware watchdog counter. Must be called every control cycle.
#[inline]
pub fn feed_iwdg() {
    // SAFETY: Writing KEY_RELOAD (0xAAAA) to IWDG_KR is atomic and side-effect-free on other peripherals.
    unsafe {
        write_volatile(IWDG_KR, KEY_RELOAD);
    }
}
