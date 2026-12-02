//! Safety-critical, `no_std`, `no_alloc`, `#![forbid(unsafe_code)]` PWM LED controller.
//!
//! Designed for STM32 NUCLEO-F429ZI safety reference architecture:
//! - Deterministic fixed-point integer arithmetic (no floats, no panics, no heap).
//! - Explicit fail-safe state machine (`SafeOff` / `Active` / `FaultLatched`).
//! - Unclamped 32-bit dual-channel + period + physical safe-pin readback verification.
//! - Explicit fault-condition gating on `ClearFault` (never auto-restarts into `Active`).

#![no_std]
#![forbid(unsafe_code)]

/// Maximum PWM duty cycle in permille (`0..=1000` => `0.0%..=100.0%`).
pub const MAX_DUTY_PERMILLE: u16 = 1000;

/// Expected timer auto-reload register (`ARR`) value for 1 kHz PWM (`1000 - 1 = 999`).
pub const EXPECTED_PWM_ARR: u32 = (MAX_DUTY_PERMILLE as u32) - 1;

/// Safe default PWM duty cycle when in `SafeOff` or `FaultLatched`.
pub const SAFE_DUTY_PERMILLE: u16 = 0;

/// Maximum allowed consecutive timing/heartbeat violations before latching a fault.
pub const MAX_HEARTBEAT_MISSES: u8 = 3;

/// Safety fault codes (traced to `REQ-SAF-002`, `REQ-SAF-007`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultCode {
    /// No active fault.
    None,
    /// MCU rebooted due to hardware Independent/Window Watchdog (`RCC_CSR.IWDGRSTF/WWDGRSTF`).
    WatchdogReset,
    /// Supply voltage out of bounds (under/over-voltage).
    SupplyOutOfRange,
    /// MCU die or board over-temperature / external fault line active.
    OverTemperature,
    /// Timing / heartbeat supervisor window violated.
    HeartbeatTimeout,
    /// Invalid or out-of-range external command received.
    InvalidCommand,
    /// Hardware register or physical pin readback mismatch detected.
    ActuatorPlausibility,
}

/// Operating state of the safety-critical PWM controller (traced to `REQ-SAF-001`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafetyState {
    /// Outputs forced to physical LOW (0% duty); waiting for explicit operator enable.
    SafeOff,
    /// Normal complementary PWM operation.
    Active,
    /// Fault latched: outputs forced LOW, red fault LED asserted until fault clears + `ClearFault`.
    FaultLatched(FaultCode),
}

/// Command inputs to the PWM controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlCommand {
    /// Enable normal PWM operation (accepted ONLY from `SafeOff` when no fault is present).
    Enable,
    /// Return from `Active` to `SafeOff`.
    Disable,
    /// Set explicit target duty in permille (`0..=1000`).
    SetTargetPermille(u16),
    /// Enable deterministic triangle-wave breathing mode with step permille per tick.
    EnableBreathing {
        /// Step increment per control tick (`1..=100`).
        step_permille: u16,
    },
    /// Clear a latched fault into `SafeOff` (accepted ONLY when `fault_condition_active == false`).
    ClearFault,
}

/// Unclamped 32-bit hardware readback snapshot (`REQ-SAF-005`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActuatorReadback {
    /// Raw 32-bit primary compare register (`TIM3_CCR3`), NOT clamped prior to comparison.
    pub primary_ccr: u32,
    /// Raw 32-bit secondary compare register (`TIM4_CCR2`), NOT clamped prior to comparison.
    pub secondary_ccr: u32,
    /// Raw 32-bit primary period register (`TIM3_ARR`).
    pub primary_arr: u32,
    /// Raw 32-bit secondary period register (`TIM4_ARR`).
    pub secondary_arr: u32,
    /// `true` iff both physical output pins are verified de-energized (LOW) in safe state.
    pub outputs_deenergized: bool,
}

/// Hardware abstraction for the dual-channel PWM actuator and safe-state override.
pub trait PwmActuator {
    /// Connects PWM outputs and updates primary & secondary duty cycles (`0..=1000`).
    fn set_pwm_duties(&mut self, primary_permille: u16, secondary_permille: u16);

    /// Immediately disconnects timer outputs, forces shadow registers to 0 via `UG`,
    /// and drives physical pins LOW as GPIO outputs (`REQ-SAF-002`, `REQ-SAF-008`).
    fn force_safe_outputs(&mut self);

    /// Assert (`true`) or deassert (`false`) the hardware red fault LED (LD3 / PB14).
    fn set_fault_led(&mut self, active: bool);

    /// Reads raw 32-bit hardware registers and physical pin state without clamping.
    fn readback(&self) -> ActuatorReadback;
}

/// Output snapshot produced on every deterministic control tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickReport {
    /// Current controller state after this tick.
    pub state: SafetyState,
    /// Applied primary PWM duty cycle (`0..=1000`).
    pub primary_duty: u16,
    /// Applied secondary PWM duty cycle (`0..=1000`).
    pub secondary_duty: u16,
    /// Whether the fault indicator LED is asserted.
    pub fault_led: bool,
    /// `true` ONLY when hardware readback confirms either valid active PWM or verified physical Safe State.
    /// If `false`, the caller MUST NOT feed the hardware watchdog (`IWDG`).
    pub safe_to_feed_watchdog: bool,
}

/// Deterministic `no_std`/`no_alloc` PWM controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SafePwmController {
    state: SafetyState,
    current_duty: u16,
    target_duty: u16,
    breathing: bool,
    breathing_up: bool,
    breathing_step: u16,
    missed_heartbeats: u8,
}

impl Default for SafePwmController {
    fn default() -> Self {
        Self::new()
    }
}

impl SafePwmController {
    /// Creates a new controller initialized strictly in `SafeOff` with 0% duty (`REQ-SAF-001`).
    pub const fn new() -> Self {
        Self {
            state: SafetyState::SafeOff,
            current_duty: SAFE_DUTY_PERMILLE,
            target_duty: SAFE_DUTY_PERMILLE,
            breathing: false,
            breathing_up: true,
            breathing_step: 10,
            missed_heartbeats: 0,
        }
    }

    /// Returns the current safety state.
    pub const fn state(&self) -> SafetyState {
        self.state
    }

    /// Returns the current primary duty cycle in permille (`0..=1000`).
    pub const fn current_duty(&self) -> u16 {
        self.current_duty
    }

    /// Latches a safety fault and resets internal setpoints to `SAFE_DUTY_PERMILLE` (`REQ-SAF-002`).
    pub fn inject_fault(&mut self, fault: FaultCode) {
        if fault == FaultCode::None {
            return;
        }
        self.state = SafetyState::FaultLatched(fault);
        self.current_duty = SAFE_DUTY_PERMILLE;
        self.target_duty = SAFE_DUTY_PERMILLE;
        self.breathing = false;
    }

    /// Feeds the software heartbeat counter.
    pub fn feed_heartbeat(&mut self) {
        self.missed_heartbeats = 0;
    }

    /// Applies an external control command with full input and fault-condition gating (`REQ-SAF-003`, `REQ-SAF-007`).
    ///
    /// - `fault_condition_active`: if `true`, `Enable` and `ClearFault` are rejected.
    /// - `ClearFault` transitions ONLY to `SafeOff`, never directly to `Active`.
    pub fn handle_command(&mut self, cmd: ControlCommand, fault_condition_active: bool) {
        if fault_condition_active && !matches!(self.state, SafetyState::FaultLatched(_)) {
            self.inject_fault(FaultCode::OverTemperature);
            return;
        }

        match cmd {
            ControlCommand::Enable => {
                if !fault_condition_active && matches!(self.state, SafetyState::SafeOff) {
                    self.state = SafetyState::Active;
                    self.missed_heartbeats = 0;
                }
            }
            ControlCommand::Disable => {
                if !matches!(self.state, SafetyState::FaultLatched(_)) {
                    self.state = SafetyState::SafeOff;
                    self.current_duty = SAFE_DUTY_PERMILLE;
                    self.target_duty = SAFE_DUTY_PERMILLE;
                    self.breathing = false;
                }
            }
            ControlCommand::SetTargetPermille(duty) => {
                if duty > MAX_DUTY_PERMILLE {
                    self.inject_fault(FaultCode::InvalidCommand);
                } else if matches!(self.state, SafetyState::Active) {
                    self.breathing = false;
                    self.target_duty = duty;
                }
            }
            ControlCommand::EnableBreathing { step_permille } => {
                if step_permille == 0 || step_permille > 100 {
                    self.inject_fault(FaultCode::InvalidCommand);
                } else if matches!(self.state, SafetyState::Active) {
                    self.breathing = true;
                    self.breathing_step = step_permille;
                }
            }
            ControlCommand::ClearFault => {
                // ClearFault is strictly gated on the physical fault condition having cleared,
                // and transitions ONLY to SafeOff (never directly re-energizing the load).
                if !fault_condition_active && matches!(self.state, SafetyState::FaultLatched(_)) {
                    self.state = SafetyState::SafeOff;
                    self.current_duty = SAFE_DUTY_PERMILLE;
                    self.target_duty = SAFE_DUTY_PERMILLE;
                    self.breathing = false;
                    self.missed_heartbeats = 0;
                }
            }
        }
    }

    /// Executes one deterministic control tick and verifies hardware readback.
    ///
    /// Returns `TickReport` including `safe_to_feed_watchdog`. If `safe_to_feed_watchdog` is `false`,
    /// hardware failed to hold safe state and the caller MUST withhold `IWDG` reload.
    pub fn tick<A: PwmActuator>(&mut self, actuator: &mut A, timing_window_ok: bool) -> TickReport {
        if matches!(self.state, SafetyState::Active) {
            if timing_window_ok {
                self.missed_heartbeats = 0;
            } else {
                self.missed_heartbeats = self.missed_heartbeats.saturating_add(1);
                if self.missed_heartbeats >= MAX_HEARTBEAT_MISSES {
                    self.inject_fault(FaultCode::HeartbeatTimeout);
                }
            }
        }

        match self.state {
            SafetyState::SafeOff => {
                self.current_duty = SAFE_DUTY_PERMILLE;
                actuator.force_safe_outputs();
                actuator.set_fault_led(false);

                let rb = actuator.readback();
                let safe_held =
                    rb.outputs_deenergized && rb.primary_ccr == 0 && rb.secondary_ccr == 0;
                if !safe_held {
                    self.inject_fault(FaultCode::ActuatorPlausibility);
                    actuator.force_safe_outputs();
                    actuator.set_fault_led(true);
                    return TickReport {
                        state: self.state,
                        primary_duty: SAFE_DUTY_PERMILLE,
                        secondary_duty: SAFE_DUTY_PERMILLE,
                        fault_led: true,
                        safe_to_feed_watchdog: false,
                    };
                }

                TickReport {
                    state: self.state,
                    primary_duty: SAFE_DUTY_PERMILLE,
                    secondary_duty: SAFE_DUTY_PERMILLE,
                    fault_led: false,
                    safe_to_feed_watchdog: true,
                }
            }
            SafetyState::FaultLatched(_) => {
                self.current_duty = SAFE_DUTY_PERMILLE;
                actuator.force_safe_outputs();
                actuator.set_fault_led(true);

                let rb = actuator.readback();
                let safe_held =
                    rb.outputs_deenergized && rb.primary_ccr == 0 && rb.secondary_ccr == 0;

                TickReport {
                    state: self.state,
                    primary_duty: SAFE_DUTY_PERMILLE,
                    secondary_duty: SAFE_DUTY_PERMILLE,
                    fault_led: true,
                    safe_to_feed_watchdog: safe_held,
                }
            }
            SafetyState::Active => {
                self.step_duty();
                let primary = self.current_duty;
                let secondary = MAX_DUTY_PERMILLE.saturating_sub(primary);

                actuator.set_pwm_duties(primary, secondary);

                // Unclamped dual-channel + ARR plausibility check (`REQ-SAF-005`).
                let rb = actuator.readback();
                let plausible = rb.primary_ccr == u32::from(primary)
                    && rb.secondary_ccr == u32::from(secondary)
                    && rb.primary_arr == EXPECTED_PWM_ARR
                    && rb.secondary_arr == EXPECTED_PWM_ARR;

                if !plausible {
                    self.inject_fault(FaultCode::ActuatorPlausibility);
                    actuator.force_safe_outputs();
                    actuator.set_fault_led(true);

                    let rb_after = actuator.readback();
                    let safe_held = rb_after.outputs_deenergized
                        && rb_after.primary_ccr == 0
                        && rb_after.secondary_ccr == 0;

                    return TickReport {
                        state: self.state,
                        primary_duty: SAFE_DUTY_PERMILLE,
                        secondary_duty: SAFE_DUTY_PERMILLE,
                        fault_led: true,
                        safe_to_feed_watchdog: safe_held,
                    };
                }

                actuator.set_fault_led(false);
                TickReport {
                    state: self.state,
                    primary_duty: primary,
                    secondary_duty: secondary,
                    fault_led: false,
                    safe_to_feed_watchdog: true,
                }
            }
        }
    }

    fn step_duty(&mut self) {
        if self.breathing {
            if self.breathing_up {
                let next = self.current_duty.saturating_add(self.breathing_step);
                if next >= MAX_DUTY_PERMILLE {
                    self.current_duty = MAX_DUTY_PERMILLE;
                    self.breathing_up = false;
                } else {
                    self.current_duty = next;
                }
            } else {
                let next = self.current_duty.saturating_sub(self.breathing_step);
                if next == 0 {
                    self.current_duty = 0;
                    self.breathing_up = true;
                } else {
                    self.current_duty = next;
                }
            }
        } else {
            self.current_duty = if self.target_duty > MAX_DUTY_PERMILLE {
                MAX_DUTY_PERMILLE
            } else {
                self.target_duty
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Injection {
        None,
        CcrOverflow,
        SecondaryMismatch,
        StuckHighPin,
    }

    struct MockActuator {
        primary_ccr: u32,
        secondary_ccr: u32,
        primary_arr: u32,
        secondary_arr: u32,
        deenergized: bool,
        fault_led: bool,
        injection: Injection,
    }

    impl MockActuator {
        const fn new() -> Self {
            Self {
                primary_ccr: 0,
                secondary_ccr: 0,
                primary_arr: EXPECTED_PWM_ARR,
                secondary_arr: EXPECTED_PWM_ARR,
                deenergized: true,
                fault_led: false,
                injection: Injection::None,
            }
        }
    }

    impl PwmActuator for MockActuator {
        fn set_pwm_duties(&mut self, primary_permille: u16, secondary_permille: u16) {
            self.deenergized = false;
            self.primary_ccr = if self.injection == Injection::CcrOverflow {
                0x0000_FFFF
            } else {
                u32::from(primary_permille)
            };
            self.secondary_ccr = if self.injection == Injection::SecondaryMismatch {
                u32::from(secondary_permille).wrapping_add(1)
            } else {
                u32::from(secondary_permille)
            };
        }

        fn force_safe_outputs(&mut self) {
            self.primary_ccr = 0;
            self.secondary_ccr = 0;
            self.deenergized = self.injection != Injection::StuckHighPin;
        }

        fn set_fault_led(&mut self, active: bool) {
            self.fault_led = active;
        }

        fn readback(&self) -> ActuatorReadback {
            ActuatorReadback {
                primary_ccr: self.primary_ccr,
                secondary_ccr: self.secondary_ccr,
                primary_arr: self.primary_arr,
                secondary_arr: self.secondary_arr,
                outputs_deenergized: self.deenergized,
            }
        }
    }

    #[test]
    fn req_saf_001_starts_in_safe_off_and_verifies_deenergized() {
        let mut ctrl = SafePwmController::new();
        let mut act = MockActuator::new();
        let r = ctrl.tick(&mut act, true);
        assert_eq!(r.state, SafetyState::SafeOff);
        assert_eq!(r.primary_duty, 0);
        assert_eq!(r.secondary_duty, 0);
        assert!(!r.fault_led);
        assert!(r.safe_to_feed_watchdog);
    }

    #[test]
    fn req_saf_002_and_007_clear_fault_blocked_while_fault_present_and_never_autostarts() {
        let mut ctrl = SafePwmController::new();
        let mut act = MockActuator::new();
        ctrl.handle_command(ControlCommand::Enable, false);
        ctrl.handle_command(ControlCommand::SetTargetPermille(750), false);
        let r = ctrl.tick(&mut act, true);
        assert_eq!(r.primary_duty, 750);
        assert_eq!(r.secondary_duty, 250);

        ctrl.inject_fault(FaultCode::WatchdogReset);
        // ClearFault while fault_condition_active == true MUST stay FaultLatched
        ctrl.handle_command(ControlCommand::ClearFault, true);
        let r = ctrl.tick(&mut act, true);
        assert_eq!(r.state, SafetyState::FaultLatched(FaultCode::WatchdogReset));
        assert_eq!(r.primary_duty, 0);
        assert!(r.fault_led);

        // Once fault_condition_active == false, ClearFault transitions ONLY to SafeOff
        ctrl.handle_command(ControlCommand::ClearFault, false);
        let r = ctrl.tick(&mut act, true);
        assert_eq!(r.state, SafetyState::SafeOff);
        assert_eq!(r.primary_duty, 0);
        assert!(!r.fault_led);
    }

    #[test]
    fn req_saf_003_rejects_out_of_range_commands() {
        let mut ctrl = SafePwmController::new();
        let mut act = MockActuator::new();
        ctrl.handle_command(ControlCommand::Enable, false);
        ctrl.handle_command(ControlCommand::SetTargetPermille(1001), false);
        let r = ctrl.tick(&mut act, true);
        assert_eq!(
            r.state,
            SafetyState::FaultLatched(FaultCode::InvalidCommand)
        );
        assert_eq!(r.primary_duty, 0);
        assert!(r.fault_led);

        ctrl.handle_command(ControlCommand::ClearFault, false);
        ctrl.handle_command(ControlCommand::Enable, false);
        ctrl.handle_command(ControlCommand::EnableBreathing { step_permille: 0 }, false);
        assert_eq!(
            ctrl.state(),
            SafetyState::FaultLatched(FaultCode::InvalidCommand)
        );
    }

    #[test]
    fn req_saf_004_heartbeat_timeout_latches_fault() {
        let mut ctrl = SafePwmController::new();
        let mut act = MockActuator::new();
        ctrl.handle_command(ControlCommand::Enable, false);
        ctrl.handle_command(ControlCommand::SetTargetPermille(500), false);

        assert_eq!(ctrl.tick(&mut act, false).state, SafetyState::Active);
        assert_eq!(ctrl.tick(&mut act, false).state, SafetyState::Active);
        ctrl.feed_heartbeat();
        assert_eq!(ctrl.tick(&mut act, false).state, SafetyState::Active);
        assert_eq!(ctrl.tick(&mut act, false).state, SafetyState::Active);
        let r = ctrl.tick(&mut act, false);
        assert_eq!(
            r.state,
            SafetyState::FaultLatched(FaultCode::HeartbeatTimeout)
        );
        assert_eq!(r.primary_duty, 0);
        assert!(r.fault_led);
    }

    #[test]
    fn req_saf_005_catches_unclamped_ccr_above_1000_and_secondary_mismatch() {
        // Specifically tests reviewer's finding: commanded 1000 vs raw register 0xFFFF!
        let mut ctrl = SafePwmController::new();
        let mut act = MockActuator::new();
        act.injection = Injection::CcrOverflow;
        ctrl.handle_command(ControlCommand::Enable, false);
        ctrl.handle_command(ControlCommand::SetTargetPermille(1000), false);

        let r = ctrl.tick(&mut act, true);
        assert_eq!(
            r.state,
            SafetyState::FaultLatched(FaultCode::ActuatorPlausibility)
        );
        assert_eq!(r.primary_duty, 0);
        assert!(r.fault_led);
        assert!(r.safe_to_feed_watchdog);

        // Also test secondary channel mismatch
        let mut ctrl2 = SafePwmController::new();
        let mut act2 = MockActuator::new();
        act2.injection = Injection::SecondaryMismatch;
        ctrl2.handle_command(ControlCommand::Enable, false);
        ctrl2.handle_command(ControlCommand::SetTargetPermille(400), false);
        let r2 = ctrl2.tick(&mut act2, true);
        assert_eq!(
            r2.state,
            SafetyState::FaultLatched(FaultCode::ActuatorPlausibility)
        );
    }

    #[test]
    fn req_saf_008_stuck_high_output_withholds_watchdog_feed() {
        let mut ctrl = SafePwmController::new();
        let mut act = MockActuator::new();
        act.injection = Injection::StuckHighPin;

        let r = ctrl.tick(&mut act, true);
        assert_eq!(
            r.state,
            SafetyState::FaultLatched(FaultCode::ActuatorPlausibility)
        );
        assert!(!r.safe_to_feed_watchdog);
    }

    #[test]
    fn breathing_waveform_bounds_and_reversal() {
        let mut ctrl = SafePwmController::new();
        let mut act = MockActuator::new();
        ctrl.handle_command(ControlCommand::Enable, false);
        ctrl.handle_command(ControlCommand::EnableBreathing { step_permille: 50 }, false);

        let mut saw_peak = false;
        let mut saw_zero_after_peak = false;
        for _ in 0..50 {
            let r = ctrl.tick(&mut act, true);
            assert!(r.primary_duty <= MAX_DUTY_PERMILLE);
            assert_eq!(
                r.primary_duty.saturating_add(r.secondary_duty),
                MAX_DUTY_PERMILLE
            );
            assert!(r.safe_to_feed_watchdog);
            if r.primary_duty == MAX_DUTY_PERMILLE {
                saw_peak = true;
            }
            if saw_peak && r.primary_duty == 0 {
                saw_zero_after_peak = true;
            }
        }
        assert!(saw_peak);
        assert!(saw_zero_after_peak);
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    struct KaniActuator {
        primary_ccr: u32,
        secondary_ccr: u32,
        deenergized: bool,
        fault_led: bool,
        corrupt_ccr: u32,
        stuck_pin: bool,
    }

    impl PwmActuator for KaniActuator {
        fn set_pwm_duties(&mut self, primary_permille: u16, secondary_permille: u16) {
            self.deenergized = false;
            self.primary_ccr = u32::from(primary_permille).wrapping_add(self.corrupt_ccr);
            self.secondary_ccr = u32::from(secondary_permille);
        }
        fn force_safe_outputs(&mut self) {
            self.primary_ccr = 0;
            self.secondary_ccr = 0;
            self.deenergized = !self.stuck_pin;
        }
        fn set_fault_led(&mut self, active: bool) {
            self.fault_led = active;
        }
        fn readback(&self) -> ActuatorReadback {
            ActuatorReadback {
                primary_ccr: self.primary_ccr,
                secondary_ccr: self.secondary_ccr,
                primary_arr: EXPECTED_PWM_ARR,
                secondary_arr: EXPECTED_PWM_ARR,
                outputs_deenergized: self.deenergized,
            }
        }
    }

    /// Formal proof:
    /// 1. Output duties NEVER exceed MAX_DUTY_PERMILLE.
    /// 2. FaultLatched ALWAYS forces 0% duty and fault_led=true.
    /// 3. ClearFault NEVER transitions directly into Active, and NEVER clears while fault_present=true.
    /// 4. Stuck-high physical pin ALWAYS sets safe_to_feed_watchdog=false.
    #[kani::proof]
    fn verify_safety_invariants() {
        let mut ctrl = SafePwmController::new();
        let stuck_pin: bool = kani::any();
        let mut act = KaniActuator {
            primary_ccr: 0,
            secondary_ccr: 0,
            deenergized: !stuck_pin,
            fault_led: false,
            corrupt_ccr: kani::any(),
            stuck_pin,
        };

        let raw_duty: u16 = kani::any();
        let step: u16 = kani::any();
        let hb: bool = kani::any();
        let fault_present: bool = kani::any();

        ctrl.handle_command(ControlCommand::Enable, fault_present);
        if kani::any() {
            ctrl.handle_command(ControlCommand::SetTargetPermille(raw_duty), fault_present);
        } else {
            ctrl.handle_command(
                ControlCommand::EnableBreathing {
                    step_permille: step,
                },
                fault_present,
            );
        }

        let report = ctrl.tick(&mut act, hb);
        assert!(report.primary_duty <= MAX_DUTY_PERMILLE);
        assert!(report.secondary_duty <= MAX_DUTY_PERMILLE);
        if matches!(report.state, SafetyState::FaultLatched(_)) {
            assert_eq!(report.primary_duty, 0);
            assert_eq!(report.secondary_duty, 0);
            assert!(report.fault_led);
            if stuck_pin {
                assert!(!report.safe_to_feed_watchdog);
            }

            // Prove ClearFault never jumps directly to Active and respects fault_present
            ctrl.handle_command(ControlCommand::ClearFault, fault_present);
            if fault_present {
                assert!(matches!(ctrl.state(), SafetyState::FaultLatched(_)));
            } else {
                assert_eq!(ctrl.state(), SafetyState::SafeOff);
            }
        }
    }
}
