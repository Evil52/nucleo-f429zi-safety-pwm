# Safety, Security, WCET & HIL Architecture (ISO 26262 / ISO 21434)

## 1. Functional Safety (ISO 26262)

| Mechanism | Implementation | Requirement |
|---|---|---|
| Qualified Compiler | **Ferrocene** LTS (`criticalup.toml`), `no_std`, `no_alloc`, `#![forbid(unsafe_code)]` in `pwm-core` | ISO 26262 Part 8 (TCL) |
| Static Analysis | Strict Clippy (`unwrap_used`, `panic`, `indexing_slicing`, `arithmetic_side_effects`, `float_arithmetic` = `deny`) | ISO 26262 Part 6 |
| Formal Verification | **Kani** bounded model checking (`verify_safety_invariants`) + **Miri** UB checks | ISO 26262 Part 6 Table 9 |
| Coverage | **MC/DC** via `cargo llvm-cov --mcdc` on nightly/Ferrocene | ISO 26262 Part 6 Table 12 |
| Hardware Isolation | Cortex-M4 **MPU** (Flash RO, SRAM XN, Peripherals Device-XN, 256 B Stack Guard -> `MemManage`) | `REQ-SAF-006` |
| Supervision | Dual Watchdog: SW Heartbeat (`MAX_HEARTBEAT_MISSES = 3`) + HW **IWDG** (32 kHz LSI, 500 ms) | `REQ-SAF-004` |
| Safe State | `panic_handler` / `HardFault` / `MemoryManagement` immediately zero TIM3/TIM4 CCR, disable timers, assert LD3 (PB14), halt for IWDG reset | `REQ-SAF-002` |

## 2. Qualified RTOS & Freedom from Interference (FFI)

This reference firmware runs a deterministic 10 ms bare-metal SysTick executive so it flashes directly onto a **NUCLEO-F429ZI**.
For multi-task ASIL C/D ECUs:
- Host `pwm-core` inside a qualified RTOS task (**SafeRTOS**, **AUTOSAR Classic OS**, or **QNX/VxWorks**) via a thin C/Rust FFI shim.
- Isolate ASIL tasks from QM communication/diagnostics tasks using Cortex-M4 MPU regions (each task receives dedicated SRAM RW-XN + peripheral region descriptors on context switch).

## 3. WCET & Stack Usage Budget

- **Control period**: `10 ms` (160,000 cycles @ 16 MHz HSI).
- **Control tick WCET target**: `< 200 µs` (< 2% CPU budget; O(1) integer state machine, zero loops in `tick()`, zero dynamic allocation).
- **Static stack budget**: `< 2 KB` (MPU Stack Guard placed at `0x2002_8000` reserves 32 KB top-of-SRAM for ISR + main stack).
- **Verification**:
  - `cargo-call-stack` static call-graph stack upper bound analysis in CI.
  - `llvm-size` / `arm-none-eabi-size` section regression gate in CI.
  - Hardware cycle counter (`DWT->CYCCNT`) or AbsInt aiT / RapiTime for final target certification.

## 4. Cybersecurity (ISO/SAE 21434 & UNECE R155)

### TARA Summary
- **Asset**: PWM actuator output & firmware image integrity.
- **Threats**: Unauthorized reflashing, rollback to vulnerable firmware, SRAM code execution, malformed command injection.
- **Mitigations**:
  1. **MPU SRAM XN**: prevents code execution from RAM.
  2. **Secure Boot Flash Layout** (production):
     - `0x0800_0000 – 0x0800_FFFF` (64 KB): Immutable Secure Bootloader (write-protected via STM32 Flash Option Bytes `WRP` + `RDP Level 2`).
     - `0x0801_0000 – 0x0801_01FF` (512 B): Signed Image Header (SHA-256 hash, Ed25519/ECDSA-P256 signature, monotonic anti-rollback version).
     - `0x0801_0200 – 0x081F_FFFF`: Application Slot A / B.
  3. **Input Fuzzing**: `fuzz/fuzz_targets/pwm_state_machine.rs` continuously fuzzes all external command bytes.
  4. **Supply Chain**: `cargo vendor` offline builds, `deny.toml` license/advisory gates, CycloneDX **SBOM** artifact in CI.

## 5. HIL & Fault Injection Plan (NUCLEO-F429ZI)

1. Flash via `probe-rs run --chip STM32F429ZITx --release`.
2. Observe complementary 1 kHz PWM breathing on **LD1 (Green, PB0)** and **LD2 (Blue, PB7)** via oscilloscope/logic analyzer.
3. Press **User Button B1 (PC13)** (or drive PC13 from HIL rig) to inject `FaultCode::OverTemperature`:
   - Verify LD1 & LD2 drop to 0% duty within 10 ms.
   - Verify **LD3 (Red, PB14)** latches ON.
4. Press **B1** again to issue `ClearFault` -> verify clean return to `SafeOff` -> `Active`.
5. Fault-inject register corruption / stack overflow via debugger (`probe-rs` / Trace32) -> verify `MemManage` / `ActuatorPlausibility` safe-state halt and IWDG reset within ~500 ms.
