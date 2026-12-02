//! Deterministic Safe-State panic and Cortex-M exception handlers (`REQ-SAF-002`).
//!
//! Guarantees that any unexpected fault (`MemManage` / MPU violation, `HardFault`, or panic)
//! immediately de-energizes PWM outputs, asserts LD3 Red Fault LED, and halts until IWDG reset.

use core::panic::PanicInfo;
use cortex_m_rt::{ExceptionFrame, exception};

use crate::pwm_hw::emergency_safe_state;

fn enter_safe_halt() -> ! {
    cortex_m::interrupt::disable();
    emergency_safe_state();
    // Do NOT feed IWDG: hardware watchdog will perform a deterministic reset into Safe State.
    loop {
        cortex_m::asm::wfi();
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    enter_safe_halt()
}

#[exception]
#[allow(unsafe_code)]
unsafe fn HardFault(_ef: &ExceptionFrame) -> ! {
    enter_safe_halt()
}

#[exception]
#[allow(unsafe_code)]
unsafe fn MemoryManagement() -> ! {
    enter_safe_halt()
}
