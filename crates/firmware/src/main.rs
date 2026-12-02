//! STM32 NUCLEO-F429ZI Safety-Critical Reference PWM LED Firmware.
//!
//! Safety properties enforced at boot and runtime:
//! - Boots strictly into `SafeOff` (0% duty, PB0/PB7 driven LOW as GPIO outputs) — NEVER auto-starts PWM.
//! - If `RCC_CSR` reports an `IWDG`/`WWDG` reset, latches `FaultLatched(WatchdogReset)` immediately on boot.
//! - Two-step operator acknowledgement on User Button `B1` (`PC13`):
//!   - Short press (`20..490 ms`) in `FaultLatched` -> `ClearFault` -> `SafeOff` (only when fault is inactive).
//!   - Short press (`20..490 ms`) in `SafeOff` -> `Enable` + `EnableBreathing` -> `Active`.
//!   - Short press (`20..490 ms`) in `Active` -> `Disable` -> `SafeOff`.
//!   - Long hold (`>= 500 ms`) -> injects `FaultCode::OverTemperature` while held.
//! - Measures actual loop period via Cortex-M4 `DWT_CYCCNT` (`144_000..=176_000` cycles @ 16 MHz).
//! - Feeds `IWDG` ONLY if `TickReport::safe_to_feed_watchdog` confirms hardware safe-state/readback integrity.

#![no_std]
#![no_main]

mod mpu;
mod pwm_hw;
mod safe_panic;
mod watchdog;

use core::ptr::{read_volatile, write_volatile};
use cortex_m::peripheral::syst::SystClkSource;
use cortex_m_rt::entry;
use pwm_core::{ControlCommand, FaultCode, SafePwmController, SafetyState};

use crate::pwm_hw::NucleoF429Pwm;

// Cortex-M4 CoreDebug & DWT cycle counter registers for independent loop-period verification
const COREDEBUG_DEMCR: *mut u32 = 0xE000_EDFC as *mut u32;
const DWT_CTRL: *mut u32 = 0xE000_1000 as *mut u32;
const DWT_CYCCNT: *mut u32 = 0xE000_1004 as *mut u32;
const SYST_CSR: *const u32 = 0xE000_E010 as *const u32;

// Nominal 10 ms @ 16 MHz HSI = 160_000 cycles; allowed window ±10% (144_000 ..= 176_000)
const MIN_TICK_CYCLES: u32 = 144_000;
const MAX_TICK_CYCLES: u32 = 176_000;

fn init_dwt_cycle_counter() {
    // SAFETY: Enabling Cortex-M4 TRCENA and DWT CYCCNT in privileged startup before loop.
    unsafe {
        write_volatile(COREDEBUG_DEMCR, read_volatile(COREDEBUG_DEMCR) | (1 << 24));
        write_volatile(DWT_CYCCNT, 0);
        write_volatile(DWT_CTRL, read_volatile(DWT_CTRL) | 1);
    }
}

#[inline]
fn read_dwt_cyccnt() -> u32 {
    // SAFETY: Read-only access to Cortex-M4 DWT_CYCCNT register.
    unsafe { read_volatile(DWT_CYCCNT) }
}

#[entry]
fn main() -> ! {
    // 1. Enable Cortex-M4 MPU (Flash RO, SRAM XN, Peripherals Device-XN, 256B Stack Guard).
    mpu::init_mpu();

    // 2. Initialize hardware in physical Safe State (PB0/PB7 GPIO Output LOW, CCER=0).
    let mut hw = NucleoF429Pwm::init();

    // 3. Inspect RCC_CSR before starting loop: if rebooted by IWDG/WWDG, latch WatchdogReset!
    let rebooted_by_watchdog = watchdog::check_and_clear_watchdog_reset();

    let mut controller = SafePwmController::new();
    if rebooted_by_watchdog {
        controller.inject_fault(FaultCode::WatchdogReset);
    }

    // 4. Configure SysTick (10 ms @ 16 MHz HSI) + DWT cycle counter for timing supervision.
    if let Some(mut cp) = cortex_m::Peripherals::take() {
        cp.SYST.set_clock_source(SystClkSource::Core);
        cp.SYST.set_reload(159_999);
        cp.SYST.clear_current();
        cp.SYST.enable_counter();
    }
    init_dwt_cycle_counter();

    // 5. Start hardware IWDG (< 300 ms worst-case FTTI across 17..47 kHz LSI).
    watchdog::start_iwdg_ftti_300ms();

    // Prime initial SysTick boundary before measuring delta cycles.
    // SAFETY: Read-only poll of Cortex-M4 SYST_CSR register.
    while (unsafe { read_volatile(SYST_CSR) } & (1 << 16)) == 0 {
        cortex_m::asm::nop();
    }
    let mut last_cyccnt = read_dwt_cyccnt();
    let mut button_held_ticks: u16 = 0;
    let mut long_press_latched = false;

    loop {
        // Wait for deterministic 10 ms SysTick boundary; also detect overrun if COUNTFLAG was already set!
        // SAFETY: Read-only poll of Cortex-M4 SYST_CSR register.
        let already_expired = (unsafe { read_volatile(SYST_CSR) } & (1 << 16)) != 0;
        if !already_expired {
            // SAFETY: Read-only poll of Cortex-M4 SYST_CSR register.
            while (unsafe { read_volatile(SYST_CSR) } & (1 << 16)) == 0 {
                cortex_m::asm::nop();
            }
        }

        let now_cyccnt = read_dwt_cyccnt();
        let elapsed_cycles = now_cyccnt.wrapping_sub(last_cyccnt);
        last_cyccnt = now_cyccnt;

        let timing_window_ok =
            !already_expired && (MIN_TICK_CYCLES..=MAX_TICK_CYCLES).contains(&elapsed_cycles);

        // Two-step operator button & fault-injection handling on B1 (PC13):
        let button = NucleoF429Pwm::is_user_button_pressed();
        if button {
            button_held_ticks = button_held_ticks.saturating_add(1);
            if button_held_ticks >= 50 && !long_press_latched {
                // Held >= 500 ms: inject simulated persistent fault while button remains held
                controller.inject_fault(FaultCode::OverTemperature);
                long_press_latched = true;
            }
        } else {
            if (2..50).contains(&button_held_ticks) && !long_press_latched {
                // Debounced short press released (fault_condition_active == false):
                match controller.state() {
                    SafetyState::FaultLatched(_) => {
                        // Step 1: Acknowledge fault -> transitions ONLY to SafeOff (PWM remains 0%)
                        controller.handle_command(ControlCommand::ClearFault, false);
                    }
                    SafetyState::SafeOff => {
                        // Step 2: Explicit Enable from SafeOff -> Active
                        controller.handle_command(ControlCommand::Enable, false);
                        controller.handle_command(
                            ControlCommand::EnableBreathing { step_permille: 10 },
                            false,
                        );
                    }
                    SafetyState::Active => {
                        controller.handle_command(ControlCommand::Disable, false);
                    }
                }
            }
            button_held_ticks = 0;
            long_press_latched = false;
        }

        // Execute safety-critical control step + unclamped dual-channel/pin plausibility check.
        let report = controller.tick(&mut hw, timing_window_ok);

        // Feed hardware IWDG ONLY if hardware verified active plausibility OR physical Safe State!
        if report.safe_to_feed_watchdog {
            watchdog::feed_iwdg();
        } else {
            pwm_hw::emergency_safe_state();
        }
    }
}
