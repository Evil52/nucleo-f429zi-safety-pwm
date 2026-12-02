# NUCLEO-F429ZI Safety-Critical PWM LED (Automotive Rust 2026 Reference)

Production-grade embedded Rust template for **STM32 NUCLEO-F429ZI (STM32F429ZIT6)** built around the 2026 automotive functional safety & cybersecurity stack (**ISO 26262 / ASPICE / ISO 21434**).

## Stack Overview

| Layer | Implementation |
|---|---|
| **Toolchain** | `no_std`, `no_alloc`, **Ferrocene** manifest (`criticalup.toml`) + pinned `rust-toolchain.toml` |
| **Static Analysis** | Strict Clippy (`unwrap_used`, `panic`, `indexing_slicing`, `arithmetic_side_effects`, `float_arithmetic` = `deny`) |
| **Formal & UB Verification** | **Kani** (`#[kani::proof]` in `pwm-core`) + **Miri** |
| **Testing & Coverage** | Host unit/integration & fault-injection tests, **LLVM-Cov / MC/DC**, **LibFuzzer** (`fuzz/`) |
| **Supply Chain** | `deny.toml` (`cargo-deny`), `cargo vendor --locked`, **CycloneDX SBOM** |
| **Traceability** | **StrictDoc** (`docs/requirements.sdoc`, `REQ-SAF-001`..`REQ-SEC-001`) |
| **Hardware Safety** | Cortex-M4 **MPU** (Flash RO, SRAM XN, 256 B Stack Guard), **IWDG** (500 ms), Safe-State panic/HardFault/MemManage handlers |
| **Cybersecurity & RTOS** | **ISO/SAE 21434** Secure Boot flash map & TARA, qualified RTOS/MPU isolation notes (`docs/SAFETY_AND_SECURITY.md`) |

## Hardware Pinout (STM32 NUCLEO-F429ZI / MB1137)

- **LD1 (Green)** — `PB0` -> `TIM3_CH3` (AF2), 1 kHz PWM (`0..=1000` permille)
- **LD2 (Blue)** — `PB7` -> `TIM4_CH2` (AF2), 1 kHz complementary PWM
- **LD3 (Red)** — `PB14` -> Hardware Safety Fault Indicator
- **B1 (User Button)** — `PC13` -> Live HIL / manual Fault Injection & Fault Clear

## Local Verification Commands

```powershell
# 1. Strict Clippy (host core + ARM firmware)
cargo clippy -p pwm-core --all-targets -- -D warnings
cargo clippy -p firmware --target thumbv7em-none-eabihf -- -D warnings

# 2. Unit & Fault-Injection tests
cargo test -p pwm-core

# 3. Code Coverage
cargo llvm-cov -p pwm-core

# 4. Cross-compile STM32F429ZI Release Firmware
cargo build -p firmware --target thumbv7em-none-eabihf --release

# 5. Anti-Brick ELF & Source Safety Gate (must pass before flashing!)
python scripts/verify_elf_anti_brick.py target/thumbv7em-none-eabihf/release/firmware

# 6. Safe Flash + Hardware Register Verification via ST-LINK GDB Server / OpenOCD
.\scripts\hil_debug.ps1 -GdbPort 61234

# 7. Offline supply chain vendor
cargo vendor --locked vendor
```
