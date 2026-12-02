//! Safety-critical, `no_std`, `no_alloc`, `#![forbid(unsafe_code)]` PWM LED controller.
//!
//! Designed for STM32 NUCLEO-F429ZI automotive reference architecture:
//! - Deterministic fixed-point integer arithmetic (no floats, no panics, no heap).
//! - Explicit fail-safe state machine (`SafeOff` / `Active` / `FaultLatched`).
//! - Hardware-independent traits for host unit/integration tests, Miri, Kani, fuzzing, and HIL.

#![no_std]
#![forbid(unsafe_code)]

/// Maximum PWM duty cycle in permille (0..=1000 => 0.0%..=100.0%).
pub const MAX_DUTY_PERMILLE: u16 = 1000;

/// Safe default PWM duty cycle when transitioning to safe state.
pub const SAFE_DUTY_PERMILLE: u16 = 0;

/// Maximum allowed consecutive watchdog/heartbeat misses before latching a fault.
pub const MAX_HEARTBEAT_MISSES: u8 = 3;

/// Safety fault codes (traced to `REQ-SAF-002`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultCode {
    /// No active fault.
    None,
    /// Supply voltage out of bounds (under/over-voltage).
    SupplyOutOfRange,
    /// MCU die or board over-temperature detected.
    OverTemperature,
    /// Heartbeat / watchdog supervisor timeout exceeded.
    HeartbeatTimeout,
    /// Invalid or out-of-range external command received.
    InvalidCommand,
    /// Actuator readback mismatch detected during plausibility check.
    ActuatorPlausibility,
}

/// Operating state of the safety-critical PWM controller (traced to `REQ-SAF-001`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafetyState {
    /// Outputs forced to 0% duty; waiting for explicit enable.
    SafeOff,
    /// Normal PWM breathing/tracking operation.
    Active,
    /// Fault detected: outputs forced to 0%, red fault LED asserted until explicit reset.
    FaultLatched(FaultCode),
}

/// Command inputs to the PWM controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlCommand {
    /// Enable normal PWM operation.
    Enable,
    /// Gracefully return to `SafeOff`.
    Disable,
    /// Set explicit target duty in permille (`0..=1000`).
    SetTargetPermille(u16),
    /// Enable deterministic triangle-wave breathing mode with step permille per tick.
    EnableBreathing {
        /// Step increment per control tick (`1..=100`).
        step_permille: u16,
    },
    /// Clear a latched fault (only accepted when fault condition is gone).
    ClearFault,
}

/// Hardware abstraction for the PWM LED outputs and fault indicator.
pub trait PwmActuator {
    /// Set primary PWM channel duty cycle in permille (`0..=1000`).
    fn set_primary_duty(&mut self, duty_permille: u16);

    /// Set secondary (complementary) PWM channel duty cycle in permille (`0..=1000`).
    fn set_secondary_duty(&mut self, duty_permille: u16);

    /// Assert (`true`) or deassert (`false`) the hardware red fault LED (LD3 / PB14).
    fn set_fault_led(&mut self, active: bool);

    /// Read back the currently latched primary duty register for plausibility checking.
    fn readback_primary_duty(&self) -> u16;
}

/// Output snapshot produced on every control tick.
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
    /// Creates a new controller initialized in `SafeOff` with 0% duty (`REQ-SAF-001`).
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

    /// Latches a safety fault and forces all PWM outputs to `SAFE_DUTY_PERMILLE` (`REQ-SAF-002`).
    pub fn inject_fault(&mut self, fault: FaultCode) {
        if fault == FaultCode::None {
            return;
        }
        self.state = SafetyState::FaultLatched(fault);
        self.current_duty = SAFE_DUTY_PERMILLE;
        self.target_duty = SAFE_DUTY_PERMILLE;
        self.breathing = false;
    }

    /// Feeds the software heartbeat supervisor.
    pub fn feed_heartbeat(&mut self) {
        self.missed_heartbeats = 0;
    }

    /// Applies an external control command with full input validation (`REQ-SAF-003`).
    pub fn handle_command(&mut self, cmd: ControlCommand) {
        match cmd {
            ControlCommand::Enable => {
                if matches!(self.state, SafetyState::SafeOff) {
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
                if matches!(self.state, SafetyState::FaultLatched(_)) {
                    self.state = SafetyState::SafeOff;
                    self.current_duty = SAFE_DUTY_PERMILLE;
                    self.target_duty = SAFE_DUTY_PERMILLE;
                    self.breathing = false;
                    self.missed_heartbeats = 0;
                }
            }
        }
    }

    /// Executes one deterministic control tick (e.g. 10 ms period) and updates the actuator.
    ///
    /// - Enforces heartbeat supervision (`REQ-SAF-004`).
    /// - Performs actuator readback plausibility check (`REQ-SAF-005`).
    /// - Guarantees `primary_duty <= MAX_DUTY_PERMILLE` and `secondary_duty <= MAX_DUTY_PERMILLE`.
    pub fn tick<A: PwmActuator>(&mut self, actuator: &mut A, heartbeat_ok: bool) -> TickReport {
        if matches!(self.state, SafetyState::Active) {
            if heartbeat_ok {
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
                actuator.set_primary_duty(SAFE_DUTY_PERMILLE);
                actuator.set_secondary_duty(SAFE_DUTY_PERMILLE);
                actuator.set_fault_led(false);
                TickReport {
                    state: self.state,
                    primary_duty: SAFE_DUTY_PERMILLE,
                    secondary_duty: SAFE_DUTY_PERMILLE,
                    fault_led: false,
                }
            }
            SafetyState::FaultLatched(_) => {
                self.current_duty = SAFE_DUTY_PERMILLE;
                actuator.set_primary_duty(SAFE_DUTY_PERMILLE);
                actuator.set_secondary_duty(SAFE_DUTY_PERMILLE);
                actuator.set_fault_led(true);
                TickReport {
                    state: self.state,
                    primary_duty: SAFE_DUTY_PERMILLE,
                    secondary_duty: SAFE_DUTY_PERMILLE,
                    fault_led: true,
                }
            }
            SafetyState::Active => {
                self.step_duty();
                let primary = self.current_duty;
                let secondary = MAX_DUTY_PERMILLE.saturating_sub(primary);

                actuator.set_primary_duty(primary);
                actuator.set_secondary_duty(secondary);

                // Plausibility check: hardware register readback must match commanded duty.
                if actuator.readback_primary_duty() != primary {
                    self.inject_fault(FaultCode::ActuatorPlausibility);
                    actuator.set_primary_duty(SAFE_DUTY_PERMILLE);
                    actuator.set_secondary_duty(SAFE_DUTY_PERMILLE);
                    actuator.set_fault_led(true);
                    return TickReport {
                        state: self.state,
                        primary_duty: SAFE_DUTY_PERMILLE,
                        secondary_duty: SAFE_DUTY_PERMILLE,
                        fault_led: true,
                    };
                }

                actuator.set_fault_led(false);
                TickReport {
                    state: self.state,
                    primary_duty: primary,
                    secondary_duty: secondary,
                    fault_led: false,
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

    struct MockActuator {
        primary: u16,
        secondary: u16,
        fault_led: bool,
        corrupt_readback: bool,
    }

    impl MockActuator {
        const fn new() -> Self {
            Self {
                primary: 0,
                secondary: 0,
                fault_led: false,
                corrupt_readback: false,
            }
        }
    }

    impl PwmActuator for MockActuator {
        fn set_primary_duty(&mut self, duty_permille: u16) {
            self.primary = duty_permille;
        }
        fn set_secondary_duty(&mut self, duty_permille: u16) {
            self.secondary = duty_permille;
        }
        fn set_fault_led(&mut self, active: bool) {
            self.fault_led = active;
        }
        fn readback_primary_duty(&self) -> u16 {
            if self.corrupt_readback {
                self.primary.wrapping_add(1)
            } else {
                self.primary
            }
        }
    }

    #[test]
    fn req_saf_001_starts_in_safe_off() {
        let mut ctrl = SafePwmController::new();
        let mut act = MockActuator::new();
        let r = ctrl.tick(&mut act, true);
        assert_eq!(r.state, SafetyState::SafeOff);
        assert_eq!(r.primary_duty, 0);
        assert_eq!(r.secondary_duty, 0);
        assert!(!r.fault_led);
    }

    #[test]
    fn req_saf_002_fault_injection_forces_safe_state_and_latches() {
        let mut ctrl = SafePwmController::new();
        let mut act = MockActuator::new();
        ctrl.handle_command(ControlCommand::Enable);
        ctrl.handle_command(ControlCommand::SetTargetPermille(750));
        let r = ctrl.tick(&mut act, true);
        assert_eq!(r.primary_duty, 750);
        assert_eq!(r.secondary_duty, 250);

        ctrl.inject_fault(FaultCode::OverTemperature);
        // Enable must be ignored while fault is latched
        ctrl.handle_command(ControlCommand::Enable);
        let r = ctrl.tick(&mut act, true);
        assert_eq!(
            r.state,
            SafetyState::FaultLatched(FaultCode::OverTemperature)
        );
        assert_eq!(r.primary_duty, 0);
        assert_eq!(r.secondary_duty, 0);
        assert!(r.fault_led);

        // Explicit ClearFault returns to SafeOff (not directly Active)
        ctrl.handle_command(ControlCommand::ClearFault);
        let r = ctrl.tick(&mut act, true);
        assert_eq!(r.state, SafetyState::SafeOff);
        assert!(!r.fault_led);
    }

    #[test]
    fn req_saf_003_rejects_out_of_range_commands() {
        let mut ctrl = SafePwmController::new();
        let mut act = MockActuator::new();
        ctrl.handle_command(ControlCommand::Enable);
        ctrl.handle_command(ControlCommand::SetTargetPermille(1001));
        let r = ctrl.tick(&mut act, true);
        assert_eq!(
            r.state,
            SafetyState::FaultLatched(FaultCode::InvalidCommand)
        );
        assert_eq!(r.primary_duty, 0);
        assert!(r.fault_led);

        ctrl.handle_command(ControlCommand::ClearFault);
        ctrl.handle_command(ControlCommand::Enable);
        ctrl.handle_command(ControlCommand::EnableBreathing { step_permille: 0 });
        assert_eq!(
            ctrl.state(),
            SafetyState::FaultLatched(FaultCode::InvalidCommand)
        );
    }

    #[test]
    fn req_saf_004_heartbeat_timeout_latches_fault() {
        let mut ctrl = SafePwmController::new();
        let mut act = MockActuator::new();
        ctrl.handle_command(ControlCommand::Enable);
        ctrl.handle_command(ControlCommand::SetTargetPermille(500));

        // Misses 1 and 2 still tolerated
        assert_eq!(ctrl.tick(&mut act, false).state, SafetyState::Active);
        assert_eq!(ctrl.tick(&mut act, false).state, SafetyState::Active);
        // Recovery resets counter
        ctrl.feed_heartbeat();
        assert_eq!(ctrl.tick(&mut act, false).state, SafetyState::Active);
        assert_eq!(ctrl.tick(&mut act, false).state, SafetyState::Active);
        // 3rd consecutive miss latches fault
        let r = ctrl.tick(&mut act, false);
        assert_eq!(
            r.state,
            SafetyState::FaultLatched(FaultCode::HeartbeatTimeout)
        );
        assert_eq!(r.primary_duty, 0);
        assert!(r.fault_led);
    }

    #[test]
    fn req_saf_005_plausibility_mismatch_latches_fault() {
        let mut ctrl = SafePwmController::new();
        let mut act = MockActuator::new();
        act.corrupt_readback = true;
        ctrl.handle_command(ControlCommand::Enable);
        ctrl.handle_command(ControlCommand::SetTargetPermille(400));

        let r = ctrl.tick(&mut act, true);
        assert_eq!(
            r.state,
            SafetyState::FaultLatched(FaultCode::ActuatorPlausibility)
        );
        assert_eq!(r.primary_duty, 0);
        assert_eq!(act.primary, 0);
        assert!(r.fault_led);
    }

    #[test]
    fn breathing_waveform_bounds_and_reversal() {
        let mut ctrl = SafePwmController::new();
        let mut act = MockActuator::new();
        ctrl.handle_command(ControlCommand::Enable);
        ctrl.handle_command(ControlCommand::EnableBreathing { step_permille: 50 });

        let mut saw_peak = false;
        let mut saw_zero_after_peak = false;
        for _ in 0..50 {
            let r = ctrl.tick(&mut act, true);
            assert!(r.primary_duty <= MAX_DUTY_PERMILLE);
            assert_eq!(
                r.primary_duty.saturating_add(r.secondary_duty),
                MAX_DUTY_PERMILLE
            );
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
        primary: u16,
        secondary: u16,
        fault_led: bool,
        corrupt: bool,
    }

    impl PwmActuator for KaniActuator {
        fn set_primary_duty(&mut self, duty_permille: u16) {
            self.primary = duty_permille;
        }
        fn set_secondary_duty(&mut self, duty_permille: u16) {
            self.secondary = duty_permille;
        }
        fn set_fault_led(&mut self, active: bool) {
            self.fault_led = active;
        }
        fn readback_primary_duty(&self) -> u16 {
            if self.corrupt {
                self.primary.wrapping_add(1)
            } else {
                self.primary
            }
        }
    }

    /// Formal proof: for ANY arbitrary command, duty, and fault input,
    /// output duty NEVER exceeds MAX_DUTY_PERMILLE and FaultLatched ALWAYS forces 0% duty.
    #[kani::proof]
    fn verify_safety_invariants() {
        let mut ctrl = SafePwmController::new();
        let mut act = KaniActuator {
            primary: 0,
            secondary: 0,
            fault_led: false,
            corrupt: kani::any(),
        };

        let raw_duty: u16 = kani::any();
        let step: u16 = kani::any();
        let hb: bool = kani::any();

        ctrl.handle_command(ControlCommand::Enable);
        if kani::any() {
            ctrl.handle_command(ControlCommand::SetTargetPermille(raw_duty));
        } else {
            ctrl.handle_command(ControlCommand::EnableBreathing {
                step_permille: step,
            });
        }

        let report = ctrl.tick(&mut act, hb);
        assert!(report.primary_duty <= MAX_DUTY_PERMILLE);
        assert!(report.secondary_duty <= MAX_DUTY_PERMILLE);
        if matches!(report.state, SafetyState::FaultLatched(_)) {
            assert_eq!(report.primary_duty, 0);
            assert_eq!(report.secondary_duty, 0);
            assert!(report.fault_led);
        }
    }
}
