//! STM32 NUCLEO-F429ZI (MB1137) hardware PWM LED & Fault LED driver (`REQ-SAF-001`, `REQ-SAF-005`, `REQ-SAF-008`).
//!
//! Pinout (NUCLEO-F429ZI):
//! - LD1 (Green): PB0  -> `TIM3_CH3` (AF2) in `Active`, forced GPIO Output `LOW` in Safe State
//! - LD2 (Blue):  PB7  -> `TIM4_CH2` (AF2) in `Active`, forced GPIO Output `LOW` in Safe State
//! - LD3 (Red):   PB14 -> GPIO Output, Safety Fault Indicator
//! - B1  (User):  PC13 -> GPIO Input (active high), two-step operator Acknowledge / Enable / Fault test

use core::ptr::{read_volatile, write_volatile};
use pwm_core::{ActuatorReadback, EXPECTED_PWM_ARR, MAX_DUTY_PERMILLE, PwmActuator};

// RCC registers
const RCC_AHB1ENR: *mut u32 = 0x4002_3830 as *mut u32;
const RCC_APB1ENR: *mut u32 = 0x4002_3840 as *mut u32;

// GPIOB registers (LD1=PB0, LD2=PB7, LD3=PB14)
const GPIOB_MODER: *mut u32 = 0x4002_0400 as *mut u32;
const GPIOB_IDR: *const u32 = 0x4002_0410 as *const u32;
const GPIOB_BSRR: *mut u32 = 0x4002_0418 as *mut u32;
const GPIOB_AFRL: *mut u32 = 0x4002_0420 as *mut u32;

// GPIOC registers (B1=PC13)
const GPIOC_MODER: *mut u32 = 0x4002_0800 as *mut u32;
const GPIOC_IDR: *const u32 = 0x4002_0810 as *const u32;

// TIM3 registers (CH3 -> PB0)
const TIM3_CR1: *mut u32 = 0x4000_0400 as *mut u32;
const TIM3_EGR: *mut u32 = 0x4000_0414 as *mut u32;
const TIM3_CCMR2: *mut u32 = 0x4000_041C as *mut u32;
const TIM3_CCER: *mut u32 = 0x4000_0420 as *mut u32;
const TIM3_PSC: *mut u32 = 0x4000_0428 as *mut u32;
const TIM3_ARR: *mut u32 = 0x4000_042C as *mut u32;
const TIM3_CCR3: *mut u32 = 0x4000_043C as *mut u32;

// TIM4 registers (CH2 -> PB7)
const TIM4_CR1: *mut u32 = 0x4000_0800 as *mut u32;
const TIM4_EGR: *mut u32 = 0x4000_0814 as *mut u32;
const TIM4_CCMR1: *mut u32 = 0x4000_0818 as *mut u32;
const TIM4_CCER: *mut u32 = 0x4000_0820 as *mut u32;
const TIM4_PSC: *mut u32 = 0x4000_0828 as *mut u32;
const TIM4_ARR: *mut u32 = 0x4000_082C as *mut u32;
const TIM4_CCR2: *mut u32 = 0x4000_0838 as *mut u32;

/// Hardware actuator implementation for NUCLEO-F429ZI.
pub struct NucleoF429Pwm {
    _private: (),
}

impl NucleoF429Pwm {
    /// Initializes RCC clocks, GPIOB/GPIOC pins in physical Safe State (PB0/PB7 driven LOW),
    /// and prepares 1 kHz PWM timebases on `TIM3_CH3` & `TIM4_CH2` with outputs disconnected.
    pub fn init() -> Self {
        // SAFETY: Configuring STM32F429 RM0090 RCC, GPIO, TIM3, TIM4 registers once at startup.
        unsafe {
            // Enable GPIOB (bit 1) and GPIOC (bit 2) clocks + readback delay barrier
            write_volatile(
                RCC_AHB1ENR,
                read_volatile(RCC_AHB1ENR) | (1 << 1) | (1 << 2),
            );
            let _ = read_volatile(RCC_AHB1ENR);

            // Enable TIM3 (bit 1) and TIM4 (bit 2) clocks
            write_volatile(
                RCC_APB1ENR,
                read_volatile(RCC_APB1ENR) | (1 << 1) | (1 << 2),
            );
            let _ = read_volatile(RCC_APB1ENR);

            // Glitch-free safe init: latch ODR0=0, ODR7=0, ODR14=0 BEFORE setting MODER to Output
            write_volatile(GPIOB_BSRR, (1 << 16) | (1 << 23) | (1 << 30));

            // Configure PB0, PB7, PB14 initially as General Purpose Outputs (0b01) -> physical LOW
            let mut moder = read_volatile(GPIOB_MODER);
            moder &= !(0b11 | (0b11 << 14) | (0b11 << 28));
            moder |= 0b01 | (0b01 << 14) | (0b01 << 28);
            write_volatile(GPIOB_MODER, moder);

            // Pre-configure AF2 in AFRL for PB0 (bits 3:0) and PB7 (bits 31:28) for Active mode
            let mut afrl = read_volatile(GPIOB_AFRL);
            afrl &= !(0xF | (0xF << 28));
            afrl |= 2 | (2 << 28);
            write_volatile(GPIOB_AFRL, afrl);

            // Configure PC13 (User Button B1) as Input (0b00)
            let mut c_moder = read_volatile(GPIOC_MODER);
            c_moder &= !(0b11 << 26);
            write_volatile(GPIOC_MODER, c_moder);

            // TIM3_CH3: 16 MHz HSI / (15 + 1) = 1 MHz; ARR = 999 => 1 kHz PWM; output disabled (CCER=0)
            write_volatile(TIM3_CCER, 0);
            write_volatile(TIM3_PSC, 15);
            write_volatile(TIM3_ARR, EXPECTED_PWM_ARR);
            write_volatile(TIM3_CCR3, 0);
            write_volatile(TIM3_CCMR2, (0b110 << 4) | (1 << 3)); // PWM mode 1 + OC3PE=1
            write_volatile(TIM3_EGR, 1); // UG=1 flushes 0 into active shadow registers
            write_volatile(TIM3_CR1, (1 << 7) | 1);

            // TIM4_CH2: 16 MHz HSI / (15 + 1) = 1 MHz; ARR = 999 => 1 kHz PWM; output disabled (CCER=0)
            write_volatile(TIM4_CCER, 0);
            write_volatile(TIM4_PSC, 15);
            write_volatile(TIM4_ARR, EXPECTED_PWM_ARR);
            write_volatile(TIM4_CCR2, 0);
            write_volatile(TIM4_CCMR1, (0b110 << 12) | (1 << 11)); // PWM mode 1 + OC2PE=1
            write_volatile(TIM4_EGR, 1); // UG=1 flushes 0 into active shadow registers
            write_volatile(TIM4_CR1, (1 << 7) | 1);
        }

        Self { _private: () }
    }

    /// Reads NUCLEO-F429ZI User Button B1 (PC13, active high).
    pub fn is_user_button_pressed() -> bool {
        // SAFETY: Read-only access to GPIOC_IDR register.
        (unsafe { read_volatile(GPIOC_IDR) } & (1 << 13)) != 0
    }
}

/// Shared low-level hardware de-energization routine:
/// 1. Latches `GPIOB_ODR` bits 0 and 7 LOW.
/// 2. Switches `PB0` and `PB7` from AF to GPIO Output so pads are actively held at `0 V`.
/// 3. Disables `TIM3_CCER` / `TIM4_CCER`, writes `CCR = 0`, and issues `UG = 1` (`EGR`)
///    so preload registers flush `0` into shadow registers even when `OCxPE = 1`.
#[inline]
fn hardware_deenergize_pwm_pins() {
    // SAFETY: Atomic/register writes to GPIOB, TIM3, TIM4 per RM0090 §8.4 and §18.4.
    unsafe {
        write_volatile(GPIOB_BSRR, (1 << 16) | (1 << 23));

        let mut moder = read_volatile(GPIOB_MODER);
        moder &= !(0b11 | (0b11 << 14));
        moder |= 0b01 | (0b01 << 14);
        write_volatile(GPIOB_MODER, moder);

        write_volatile(TIM3_CCER, 0);
        write_volatile(TIM4_CCER, 0);
        write_volatile(TIM3_CCR3, 0);
        write_volatile(TIM4_CCR2, 0);
        // Force Update Generation (UG=1) BEFORE any counter stop so shadow CCR latches 0!
        write_volatile(TIM3_EGR, 1);
        write_volatile(TIM4_EGR, 1);
    }
}

impl PwmActuator for NucleoF429Pwm {
    fn set_pwm_duties(&mut self, primary_permille: u16, secondary_permille: u16) {
        let p = u32::from(primary_permille.min(MAX_DUTY_PERMILLE));
        let s = u32::from(secondary_permille.min(MAX_DUTY_PERMILLE));
        // SAFETY: Updating TIM3_CCR3, TIM4_CCR2, CCER, and switching PB0/PB7 to AF2.
        unsafe {
            write_volatile(TIM3_CCR3, p);
            write_volatile(TIM4_CCR2, s);
            write_volatile(TIM3_CCER, 1 << 8);
            write_volatile(TIM4_CCER, 1 << 4);

            let mut moder = read_volatile(GPIOB_MODER);
            moder &= !(0b11 | (0b11 << 14));
            moder |= 0b10 | (0b10 << 14);
            write_volatile(GPIOB_MODER, moder);
        }
    }

    fn force_safe_outputs(&mut self) {
        hardware_deenergize_pwm_pins();
    }

    fn set_fault_led(&mut self, active: bool) {
        let mask: u32 = if active { 1 << 14 } else { 1 << 30 };
        // SAFETY: Atomic set/reset register write on GPIOB_BSRR (PB14 / LD3 Red).
        unsafe {
            write_volatile(GPIOB_BSRR, mask);
        }
    }

    fn readback(&self) -> ActuatorReadback {
        // SAFETY: Read-only access to TIM3, TIM4, and GPIOB registers without clamping!
        unsafe {
            let primary_ccr = read_volatile(TIM3_CCR3);
            let secondary_ccr = read_volatile(TIM4_CCR2);
            let primary_arr = read_volatile(TIM3_ARR);
            let secondary_arr = read_volatile(TIM4_ARR);

            let moder = read_volatile(GPIOB_MODER);
            let idr = read_volatile(GPIOB_IDR);
            let tim3_ccer = read_volatile(TIM3_CCER);
            let tim4_ccer = read_volatile(TIM4_CCER);

            let pb0_gpio_out = (moder & 0b11) == 0b01;
            let pb7_gpio_out = ((moder >> 14) & 0b11) == 0b01;
            let timers_disconnected = (tim3_ccer & (1 << 8)) == 0 && (tim4_ccer & (1 << 4)) == 0;
            let pads_low = (idr & ((1 << 0) | (1 << 7))) == 0;

            ActuatorReadback {
                primary_ccr,
                secondary_ccr,
                primary_arr,
                secondary_arr,
                outputs_deenergized: pb0_gpio_out
                    && pb7_gpio_out
                    && timers_disconnected
                    && pads_low,
            }
        }
    }
}

/// Immediately forces hardware outputs into physical LOW Safe State from fault/panic handlers.
///
/// Bypasses `OCxPE=1` preload hazard by clamping `PB0`/`PB7` to GPIO Output `LOW`, disabling
/// `CCER`, flushing shadow registers via `EGR.UG = 1`, stopping `CR1`, and asserting `PB14`.
pub fn emergency_safe_state() {
    hardware_deenergize_pwm_pins();
    // SAFETY: Stopping timers after UG flush and asserting LD3 Red Fault LED (PB14).
    unsafe {
        write_volatile(TIM3_CR1, 0);
        write_volatile(TIM4_CR1, 0);
        write_volatile(GPIOB_BSRR, 1 << 14);
    }
}
