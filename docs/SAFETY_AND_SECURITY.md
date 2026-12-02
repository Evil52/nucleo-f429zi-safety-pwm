# Safety, Security, HARA, WCET & HIL Architecture

## 1. Item Definition & Hazard Analysis (ISO 26262-3 HARA)

- **Target Item (Reference Function)**: Automotive body/indicator dual-channel PWM固态 lamp driver (`LD1/PB0` primary, `LD2/PB7` complementary).
- **Hazard**: Unintended illumination / stuck-high output after fault or unintended re-activation following a watchdog reset.
- **Safety Goal (`SG-01`, ASIL B)**: Prevent unintended PWM output activation; upon any internal/external fault, force both outputs to physical `0 V` (`LOW`) within **FTTI ≤ 300 ms** and remain de-energized across resets until explicit two-step fault acknowledgement + enable.
- **Safe State**: Physical pads `PB0` and `PB7` actively driven `LOW` (`0 V`) as GPIO outputs, timer `CCER` disabled, shadow `CCR = 0` flushed via `UG = 1`, fault indicator `PB14` asserted.

> **Medical / Therapeutic Actuator Caveat (IEC 62304 / ISO 14971)**:
> De-energizing outputs (`PWM = 0%`) is a valid Safe State ONLY for fail-off loads (indicators, heaters, non-essential solenoids). For life-sustaining medical equipment (infusion pumps, ventilators, circulatory support), stopping actuation can itself harm the patient; those systems require ISO 14971 hazard analysis, IEC 62304 software safety classification (Class B/C), fallback/limp-home actuation, and independent hardware alarm/supervision circuits.

## 2. Worst-Case Watchdog & Reaction Timing Budget

Per **STM32F429ZI Datasheet Table 42**, the internal `LSI` RC oscillator spans **`17 kHz .. 47 kHz`** (nominal `32 kHz`).
`IWDG` is configured with prescaler `PR = 0` (`/4`) and reload `RLR = 1175` (`4 * 1176 = 4704` LSI cycles):

| Corner | LSI Frequency | Timeout `t_IWDG` | Assessment |
|---|---|---|---|
| Fast silicon corner | `47 kHz` (max) | **100.1 ms** | `10×` margin above `10 ms` control loop (no false resets) |
| Nominal | `32 kHz` (typ) | **147.0 ms** | Nominal bench reset time |
| Slow silicon corner | `17 kHz` (min) | **276.7 ms** | Strictly **`< 300 ms` FTTI** upper bound |

- **Synchronous fault reaction** (`OverTemperature`, `ActuatorPlausibility`, `InvalidCommand`, `HardFault`, `MemManage`, `panic`): `< 10 ms` (immediate GPIO `LOW` override + `EGR.UG = 1`, zero wait for timer update event).
- **CPU deadlock reaction** (`IWDG` timeout -> reboot -> `RCC_CSR.IWDGRSTF` check -> `FaultLatched(WatchdogReset)`): `≤ 276.7 ms + boot (< 5 ms) < 300 ms`.
- **Conditional Watchdog Feeding**: `IWDG` is fed ONLY when `TickReport::safe_to_feed_watchdog` confirms either valid unclamped `CCR`/`ARR` readback in `Active` mode OR verified `GPIOB_IDR` `LOW` levels on `PB0` & `PB7` in `SafeOff`/`FaultLatched`.

## 3. Compiler & Toolchain Qualification Notes

- Release profile uses `opt-level = 2` in `Cargo.toml` to match the **Ferrocene Safety Manual** qualified optimization level.
- Public GitHub Actions pins upstream `rustc 1.100.0` (`dtolnay/rust-toolchain` + `rust-version = "1.100.0"`). For formal ISO 26262 Part 8 qualification, switch CI runners to licensed **Ferrocene** via `criticalup.toml` and collect qualified **MC/DC** coverage + oscilloscope fault-transition captures across PWM phases.

## 4. Cybersecurity (ISO/SAE 21434) & Secure Boot Flash Map

- **MPU SRAM XN**: prevents code execution from RAM; 256 B Stack Guard at `0x2002_8000` traps stack overflow via `MemManage`.
- **Production Flash Map**:
  - `0x0800_0000 – 0x0800_FFFF` (64 KB): Immutable Secure Bootloader (`WRP` protected).
  - `0x0801_0000 – 0x0801_01FF` (512 B): Signed Image Header (SHA-256 + Ed25519/ECDSA-P256 + anti-rollback counter).
  - `0x0801_0200 – 0x081F_FFFF`: Application image.
