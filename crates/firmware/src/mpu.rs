//! ARMv7-M Memory Protection Unit (MPU) configuration for STM32F429ZI (`REQ-SAF-006`).
//!
//! Enforces:
//! - Flash: Read-Only, Executable (prevents accidental self-modification).
//! - SRAM: Read-Write, Execute-Never (XN) (mitigates code injection / ISO 21434).
//! - Peripherals: Device memory, Read-Write, Execute-Never (XN).
//! - Stack Guard: 256-byte No-Access region at the top-of-BSS / stack boundary (Freedom from Interference).

use core::ptr::{read_volatile, write_volatile};

const MPU_TYPE: *const u32 = 0xE000_ED90 as *const u32;
const MPU_CTRL: *mut u32 = 0xE000_ED94 as *mut u32;
const MPU_RNR: *mut u32 = 0xE000_ED98 as *mut u32;
const MPU_RBAR: *mut u32 = 0xE000_ED9C as *mut u32;
const MPU_RASR: *mut u32 = 0xE000_EDA0 as *mut u32;

const SHCSR: *mut u32 = 0xE000_ED24 as *mut u32;

/// Initializes and enables the Cortex-M4 MPU with deterministic safety regions.
pub fn init_mpu() {
    // SAFETY: Reading Cortex-M4 MPU_TYPE architectural register (0xE000_ED90)
    // in privileged handler/thread startup mode before interrupts are enabled.
    let dregion = (unsafe { read_volatile(MPU_TYPE) } >> 8) & 0xFF;
    if dregion < 4 {
        return;
    }

    cortex_m::asm::dmb();

    // SAFETY: Disabling MPU prior to reconfiguring regions per ARMv7-M Architecture Reference Manual.
    unsafe {
        write_volatile(MPU_CTRL, 0);

        // Region 0: Flash 2 MB @ 0x0800_0000, RO (AP=0b110), Executable, Normal WT (TEX=0, C=1, B=0)
        // SIZE = 20 (2^(20+1) = 2 MB), ENABLE = 1
        write_volatile(MPU_RNR, 0);
        write_volatile(MPU_RBAR, 0x0800_0000);
        write_volatile(MPU_RASR, (0b110 << 24) | (1 << 17) | (20 << 1) | 1);

        // Region 1: SRAM 256 KB window @ 0x2000_0000, RW (AP=0b011), XN=1, Normal WBWA
        // SIZE = 17 (2^(17+1) = 256 KB), ENABLE = 1
        write_volatile(MPU_RNR, 1);
        write_volatile(MPU_RBAR, 0x2000_0000);
        write_volatile(
            MPU_RASR,
            (1 << 28) | (0b011 << 24) | (1 << 19) | (1 << 17) | (1 << 16) | (17 << 1) | 1,
        );

        // Region 2: Peripherals 512 MB @ 0x4000_0000, RW (AP=0b011), XN=1, Shareable Device (B=1)
        // SIZE = 28 (2^(28+1) = 512 MB), ENABLE = 1
        write_volatile(MPU_RNR, 2);
        write_volatile(MPU_RBAR, 0x4000_0000);
        write_volatile(
            MPU_RASR,
            (1 << 28) | (0b011 << 24) | (1 << 16) | (28 << 1) | 1,
        );

        // Region 3: Stack Guard 256 B @ 0x2002_8000 (reserves 32 KB top-of-SRAM for stack),
        // No Access (AP=0b000), XN=1. Overrides Region 1 due to higher region index.
        // SIZE = 7 (2^(7+1) = 256 B), ENABLE = 1
        write_volatile(MPU_RNR, 3);
        write_volatile(MPU_RBAR, 0x2002_8000);
        write_volatile(MPU_RASR, (1 << 28) | (7 << 1) | 1);

        // Enable MemManage fault handler (SHCSR.MEMFAULTENA = bit 16)
        let shcsr = read_volatile(SHCSR);
        write_volatile(SHCSR, shcsr | (1 << 16));

        // Enable MPU with PRIVDEFENA=1 (allows PPB/CoreSight access in privileged mode)
        write_volatile(MPU_CTRL, (1 << 2) | 1);
    }

    cortex_m::asm::dsb();
    cortex_m::asm::isb();
}
