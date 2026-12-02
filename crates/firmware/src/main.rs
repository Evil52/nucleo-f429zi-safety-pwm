//! STM32 NUCLEO-F429ZI Automotive Safety-Critical PWM LED Firmware.
//!
//! Architecture:
//! - `#![no_std]`, `#![no_main]`, zero dynamic allocation (`no_alloc`).
//! - Hardware MPU isolation (Flash RO, SRAM XN, 256B Stack Guard).
//! - Hardware Independent Watchdog (IWDG, ~500 ms).
//! - Deterministic 10 ms control loop driving `pwm_core::SafePwmController`.
//! - User Button B1 (PC13) acts as a live HIL/manual fault-injection trigger.

#![no_std]
#![no_main]

mod mpu;
mod pwm_hw;
mod safe_panic;
mod watchdog;

use cortex_m::peripheral::syst::SystClkSource;
use cortex_m_rt::entry;
use pwm_core::{ControlCommand, FaultCode, SafePwmController, SafetyState};

use crate::pwm_hw::NucleoF429Pwm;

#[entry]
fn main() -> ! {
    // 1. Enable Cortex-M4 MPU (Flash RO, SRAM XN, Peripherals Device-XN, Stack Guard).
    mpu::init_mpu();

    // 2. Configure SysTick for deterministic 10 ms period at 16 MHz HSI (160_000 cycles).
    if let Some(mut cp) = cortex_m::Peripherals::take() {
        cp.SYST.set_clock_source(SystClkSource::Core);
        cp.SYST.set_reload(159_999);
        cp.SYST.clear_current();
        cp.SYST.enable_counter();
    }

    // 3. Initialize NUCLEO-F429ZI hardware PWM (LD1 PB0, LD2 PB7, LD3 PB14, B1 PC13).
    let mut hw = NucleoF429Pwm::init();

    // 4. Start hardware Independent Watchdog (~500 ms timeout).
    watchdog::start_iwdg_500ms();

    // 5. Initialize safety-critical PWM controller in SafeOff, then enter breathing mode.
    let mut controller = SafePwmController::new();
    controller.handle_command(ControlCommand::Enable);
    controller.handle_command(ControlCommand::EnableBreathing { step_permille: 10 });

    let mut prev_button = false;

    loop {
        // Wait for deterministic 10 ms SysTick boundary (COUNTFLAG bit 16 in SYST_CSR).
        // SAFETY: Read-only poll of Cortex-M4 SysTick CSR register (0xE000_E010).
        while (unsafe { core::ptr::read_volatile(0xE000_E010 as *const u32) } & (1 << 16)) == 0 {
            cortex_m::asm::nop();
        }

        // Manual / HIL Fault Injection via NUCLEO User Button B1 (PC13 rising edge).
        let button = NucleoF429Pwm::is_user_button_pressed();
        if button && !prev_button {
            match controller.state() {
                SafetyState::FaultLatched(_) => {
                    controller.handle_command(ControlCommand::ClearFault);
                    controller.handle_command(ControlCommand::Enable);
                    controller
                        .handle_command(ControlCommand::EnableBreathing { step_permille: 10 });
                }
                SafetyState::SafeOff | SafetyState::Active => {
                    controller.inject_fault(FaultCode::OverTemperature);
                }
            }
        }
        prev_button = button;

        // Execute safety-critical control step + actuator plausibility check.
        let _report = controller.tick(&mut hw, true);

        // Feed hardware IWDG only after successful control cycle completion.
        watchdog::feed_iwdg();
    }
}
