//! STM32F429 Independent Watchdog (IWDG) & Reset-Cause driver (`REQ-SAF-004`, `REQ-SAF-007`).
//!
//! Worst-case LSI timing per STM32F429ZI Datasheet Table 42 (`f_LSI = 17..47 kHz`, typ `32 kHz`):
//! - Prescaler `PR = 0` (`/4`), Reload `RLR = 1175` (`1176` counts => `4704` LSI cycles):
//!   - At `f_LSI_max = 47 kHz`: `t_min = 4704 / 47_000 = 100.1 ms` (10x margin over 10 ms tick).
//!   - At `f_LSI_typ = 32 kHz`: `t_typ = 4704 / 32_000 = 147.0 ms`.
//!   - At `f_LSI_min = 17 kHz`: `t_max = 4704 / 17_000 = 276.7 ms` (**strictly `< 300 ms` FTTI**).

use core::ptr::{read_volatile, write_volatile};

// RCC Clock Control & Status Register (RM0090 §7.3.21)
const RCC_CSR: *mut u32 = 0x4002_3874 as *mut u32;
const RCC_CSR_RMVF: u32 = 1 << 24;
const RCC_CSR_IWDGRSTF: u32 = 1 << 29;
const RCC_CSR_WWDGRSTF: u32 = 1 << 30;

// IWDG registers (RM0090 §21.4)
const IWDG_KR: *mut u32 = 0x4000_3000 as *mut u32;
const IWDG_PR: *mut u32 = 0x4000_3004 as *mut u32;
const IWDG_RLR: *mut u32 = 0x4000_3008 as *mut u32;

// DBGMCU_APB1_FZ (RM0090 §38.16.4): freeze IWDG (bit 12), TIM3 (bit 1), TIM4 (bit 2) when halted by debugger.
const DBGMCU_APB1_FZ: *mut u32 = 0xE004_2008 as *mut u32;

const KEY_RELOAD: u32 = 0xAAAA;
const KEY_UNLOCK: u32 = 0x5555;
const KEY_START: u32 = 0xCCCC;

/// Checks `RCC_CSR` to determine whether this boot was caused by an IWDG or WWDG reset,
/// then clears reset flags (`RMVF`) so subsequent resets are classified accurately.
pub fn check_and_clear_watchdog_reset() -> bool {
    // SAFETY: Reading and clearing reset flags in RCC_CSR at single-core startup.
    unsafe {
        let csr = read_volatile(RCC_CSR);
        let was_wdg = (csr & (RCC_CSR_IWDGRSTF | RCC_CSR_WWDGRSTF)) != 0;
        write_volatile(RCC_CSR, csr | RCC_CSR_RMVF);
        was_wdg
    }
}

/// Starts the STM32 hardware Independent Watchdog bounded to `< 300 ms` worst-case FTTI
/// across the full `17..47 kHz` LSI tolerance (`100.1 ms .. 276.7 ms`).
pub fn start_iwdg_ftti_300ms() {
    // SAFETY: Writing documented STM32F429 RM0090 DBGMCU/IWDG registers during single-core init.
    unsafe {
        let fz = read_volatile(DBGMCU_APB1_FZ);
        write_volatile(DBGMCU_APB1_FZ, fz | (1 << 12) | (1 << 1) | (1 << 2));
        write_volatile(IWDG_KR, KEY_UNLOCK);
        // Prescaler /4 (PR = 0x00)
        write_volatile(IWDG_PR, 0x00);
        // Reload = 1175 => 4 * 1176 = 4704 LSI cycles => 100.1 ms (47 kHz) .. 276.7 ms (17 kHz)
        write_volatile(IWDG_RLR, 1175);
        write_volatile(IWDG_KR, KEY_RELOAD);
        write_volatile(IWDG_KR, KEY_START);
    }
}

/// Refreshes the hardware watchdog counter. Must ONLY be called when `TickReport::safe_to_feed_watchdog` is true.
/// Marked `#[inline(never)]` to provide a deterministic symbol for HIL GDB hardware breakpoints under LTO.
#[inline(never)]
pub fn feed_iwdg() {
    // SAFETY: Writing KEY_RELOAD (0xAAAA) to IWDG_KR is atomic and side-effect-free on other peripherals.
    unsafe {
        write_volatile(IWDG_KR, KEY_RELOAD);
    }
}
