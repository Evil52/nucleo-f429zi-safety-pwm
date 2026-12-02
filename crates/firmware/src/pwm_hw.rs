//! STM32 NUCLEO-F429ZI (MB1137) hardware PWM LED & Fault LED driver (`REQ-SAF-001`, `REQ-SAF-005`).
//!
//! Pinout (NUCLEO-F429ZI):
//! - LD1 (Green): PB0  -> `TIM3_CH3` (AF2), 1 kHz PWM (`0..=1000` permille)
//! - LD2 (Blue):  PB7  -> `TIM4_CH2` (AF2), 1 kHz PWM (`0..=1000` permille)
//! - LD3 (Red):   PB14 -> GPIO Output, Safety Fault Indicator
//! - B1  (User):  PC13 -> GPIO Input (active high), triggers Fault Injection / Clear demo

use core::ptr::{read_volatile, write_volatile};
use pwm_core::{MAX_DUTY_PERMILLE, PwmActuator};

// RCC registers
const RCC_AHB1ENR: *mut u32 = 0x4002_3830 as *mut u32;
const RCC_APB1ENR: *mut u32 = 0x4002_3840 as *mut u32;

// GPIOB registers (LD1=PB0, LD2=PB7, LD3=PB14)
const GPIOB_MODER: *mut u32 = 0x4002_0400 as *mut u32;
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
    /// Initializes RCC clocks, GPIOB/GPIOC pins, and 1 kHz PWM on `TIM3_CH3` & `TIM4_CH2`.
    pub fn init() -> Self {
        const ARR_1KHZ: u32 = (MAX_DUTY_PERMILLE as u32).saturating_sub(1);
        // SAFETY: Configuring STM32F429 RM0090 RCC, GPIO, TIM3, TIM4 registers once at startup.
        unsafe {
            // Enable GPIOB (bit 1) and GPIOC (bit 2) clocks
            write_volatile(
                RCC_AHB1ENR,
                read_volatile(RCC_AHB1ENR) | (1 << 1) | (1 << 2),
            );
            // Enable TIM3 (bit 1) and TIM4 (bit 2) clocks
            write_volatile(
                RCC_APB1ENR,
                read_volatile(RCC_APB1ENR) | (1 << 1) | (1 << 2),
            );

            // Configure PB0 (AF), PB7 (AF), PB14 (Output)
            let mut moder = read_volatile(GPIOB_MODER);
            moder &= !(0b11 | (0b11 << 14) | (0b11 << 28));
            moder |= 0b10 | (0b10 << 14) | (0b01 << 28);
            write_volatile(GPIOB_MODER, moder);

            // Configure AF2 for PB0 (bits 3:0) and PB7 (bits 31:28)
            let mut afrl = read_volatile(GPIOB_AFRL);
            afrl &= !(0xF | (0xF << 28));
            afrl |= 2 | (2 << 28);
            write_volatile(GPIOB_AFRL, afrl);

            // Configure PC13 (User Button B1) as Input (0b00)
            let mut c_moder = read_volatile(GPIOC_MODER);
            c_moder &= !(0b11 << 26);
            write_volatile(GPIOC_MODER, c_moder);

            // TIM3_CH3: 16 MHz HSI / (15 + 1) = 1 MHz; ARR = 999 => 1 kHz PWM
            write_volatile(TIM3_PSC, 15);
            write_volatile(TIM3_ARR, ARR_1KHZ);
            write_volatile(TIM3_CCR3, 0);
            // OC3M = 0b110 (PWM mode 1), OC3PE = 1
            write_volatile(TIM3_CCMR2, (0b110 << 4) | (1 << 3));
            // CC3E = 1
            write_volatile(TIM3_CCER, 1 << 8);
            // UG = 1, then ARPE=1 | CEN=1
            write_volatile(TIM3_EGR, 1);
            write_volatile(TIM3_CR1, (1 << 7) | 1);

            // TIM4_CH2: 16 MHz HSI / (15 + 1) = 1 MHz; ARR = 999 => 1 kHz PWM
            write_volatile(TIM4_PSC, 15);
            write_volatile(TIM4_ARR, ARR_1KHZ);
            write_volatile(TIM4_CCR2, 0);
            // OC2M = 0b110 (PWM mode 1), OC2PE = 1
            write_volatile(TIM4_CCMR1, (0b110 << 12) | (1 << 11));
            // CC2E = 1
            write_volatile(TIM4_CCER, 1 << 4);
            // UG = 1, then ARPE=1 | CEN=1
            write_volatile(TIM4_EGR, 1);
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

impl PwmActuator for NucleoF429Pwm {
    fn set_primary_duty(&mut self, duty_permille: u16) {
        let clamped = duty_permille.min(MAX_DUTY_PERMILLE);
        // SAFETY: Writing TIM3_CCR3 capture/compare register (PB0 / LD1 Green).
        unsafe {
            write_volatile(TIM3_CCR3, u32::from(clamped));
        }
    }

    fn set_secondary_duty(&mut self, duty_permille: u16) {
        let clamped = duty_permille.min(MAX_DUTY_PERMILLE);
        // SAFETY: Writing TIM4_CCR2 capture/compare register (PB7 / LD2 Blue).
        unsafe {
            write_volatile(TIM4_CCR2, u32::from(clamped));
        }
    }

    fn set_fault_led(&mut self, active: bool) {
        // BSRR bit 14 sets PB14 high; bit 30 (14 + 16) resets PB14 low.
        let mask: u32 = if active { 1 << 14 } else { 1 << 30 };
        // SAFETY: Atomic set/reset register write on GPIOB_BSRR (PB14 / LD3 Red).
        unsafe {
            write_volatile(GPIOB_BSRR, mask);
        }
    }

    fn readback_primary_duty(&self) -> u16 {
        // SAFETY: Read-only access to TIM3_CCR3 register for plausibility check.
        let raw = unsafe { read_volatile(TIM3_CCR3) };
        u16::try_from(raw.min(u32::from(MAX_DUTY_PERMILLE))).unwrap_or(0)
    }
}

/// Immediately forces hardware outputs into Safe State from fault/panic handlers.
pub fn emergency_safe_state() {
    // SAFETY: Emergency shutdown path called with interrupts masked in fault/panic handlers.
    unsafe {
        write_volatile(TIM3_CCR3, 0);
        write_volatile(TIM4_CCR2, 0);
        write_volatile(TIM3_CR1, 0);
        write_volatile(TIM4_CR1, 0);
        // Assert LD3 Red Fault LED (PB14)
        write_volatile(GPIOB_BSRR, 1 << 14);
    }
}
