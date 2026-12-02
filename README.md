# NUCLEO-F429ZI Safety-Critical PWM Reference Architecture (Bench-Verified)

Safety-focused embedded Rust reference firmware and verification stack for **STM32 NUCLEO-F429ZI (STM32F429ZIT6)** aligned with **ISO 26262 / ASPICE / ISO 21434** engineering practices.

> **Scope & Qualification Status**: Bench-verified reference architecture. Core logic, formal proofs (Kani), UB checks (Miri), SAST (Clippy, Semgrep, CodeQL), Anti-Brick ELF gate, and live SWD register verification run automatically. Final series certification additionally requires licensed **Ferrocene** (`criticalup.toml`), target **MC/DC** qualification artifacts, and oscilloscope transient verification under the target physical load (see `docs/SAFETY_AND_SECURITY.md`).

## Key Safety Mechanisms

| Layer | Implementation |
|---|---|
| **Core (`pwm-core`)** | `#![no_std]`, `no_alloc`, `#![forbid(unsafe_code)]`, 0 dependencies, unclamped 32-bit dual-channel + `ARR` + physical pad readback |
| **Preload-Safe Shutdown** | Bypasses `TIMx` `OCxPE=1` preload hazard: latches `GPIOB_ODR` LOW, switches `PB0`/`PB7` to GPIO Output `LOW`, clears `CCER`, and flushes shadow `CCR=0` via `EGR.UG=1` |
| **Post-Reset Safety** | Boots strictly in `SafeOff` (0% PWM); inspects `RCC_CSR` (`IWDGRSTF`/`WWDGRSTF`) to latch `FaultLatched(WatchdogReset)` across watchdog resets; requires two-step `ClearFault` -> `SafeOff` -> `Enable` |
| **Supervision & FTTI** | `DWT_CYCCNT` 10 ms window check + hardware `IWDG` (`PR=/4, RLR=1175` => **100.1..276.7 ms** across STM32F429 `17..47 kHz` LSI, `< 300 ms` FTTI), fed ONLY when safe-state/readback holds |
| **Verification & CI** | Pinned `rustc 1.100.0`, `opt-level = 2` (Ferrocene profile), Kani, Miri, LLVM-Cov, LibFuzzer, Semgrep, CodeQL, `cargo-deny`, CycloneDX SBOM, StrictDoc, Anti-Brick ELF gate |

## Hardware Pinout & Operator Controls (NUCLEO-F429ZI)

- **LD1 (Green, `PB0`)** — `TIM3_CH3` 1 kHz PWM in `Active`; forced GPIO Output `LOW` in `SafeOff` / `FaultLatched`
- **LD2 (Blue, `PB7`)** — `TIM4_CH2` 1 kHz complementary PWM in `Active`; forced GPIO Output `LOW` in `SafeOff` / `FaultLatched`
- **LD3 (Red, `PB14`)** — Safety Fault Indicator (`ON` in `FaultLatched` / emergency halt)
- **B1 (User Button, `PC13`)**:
  - Short press (`20..490 ms`) in `SafeOff` -> `Enable` PWM breathing (`Active`)
  - Short press (`20..490 ms`) in `Active` -> `Disable` (`SafeOff`)
  - Long hold (`>= 500 ms`) -> Inject `FaultCode::OverTemperature` (`FaultLatched`)
  - Short press (`20..490 ms`) after releasing fault -> `ClearFault` to `SafeOff` (does NOT auto-start PWM)

## Local Verification & HIL Commands

```powershell
# 1. Strict Clippy (host core + ARM firmware)
cargo clippy -p pwm-core --all-targets -- -D warnings
cargo clippy -p firmware --target thumbv7em-none-eabihf -- -D warnings

# 2. Unit & Fault-Injection tests + Coverage
cargo test -p pwm-core
cargo llvm-cov -p pwm-core --summary-only

# 3. Cross-compile STM32F429ZI Release Firmware (opt-level=2)
cargo build -p firmware --target thumbv7em-none-eabihf --release

# 4. Anti-Brick ELF & Source Safety Gate
python scripts/verify_elf_anti_brick.py target/thumbv7em-none-eabihf/release/firmware

# 5. Live Hardware GDB Register Verification (fails with exit 1 if board/GDB unavailable)
.\scripts\hil_debug.ps1 -GdbPort 61234
```
