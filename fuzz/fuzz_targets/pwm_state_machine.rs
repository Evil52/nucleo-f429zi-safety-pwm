#![no_main]

use libfuzzer_sys::fuzz_target;
use pwm_core::{
    ActuatorReadback, ControlCommand, EXPECTED_PWM_ARR, FaultCode, MAX_DUTY_PERMILLE, PwmActuator,
    SafePwmController, SafetyState,
};

struct FuzzActuator {
    primary_ccr: u32,
    secondary_ccr: u32,
    deenergized: bool,
    fault_led: bool,
    corrupt_readback: bool,
    stuck_pin: bool,
}

impl PwmActuator for FuzzActuator {
    fn set_pwm_duties(&mut self, primary_permille: u16, secondary_permille: u16) {
        self.deenergized = false;
        self.primary_ccr = if self.corrupt_readback {
            u32::from(primary_permille).wrapping_add(1)
        } else {
            u32::from(primary_permille)
        };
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

fuzz_target!(|data: &[u8]| {
    let mut ctrl = SafePwmController::new();
    let mut act = FuzzActuator {
        primary_ccr: 0,
        secondary_ccr: 0,
        deenergized: true,
        fault_led: false,
        corrupt_readback: false,
        stuck_pin: false,
    };

    for chunk in data.chunks(4) {
        if chunk.len() < 4 {
            break;
        }
        let op = chunk[0];
        let val = u16::from_le_bytes([chunk[1], chunk[2]]);
        let flags = chunk[3];
        act.corrupt_readback = (flags & 1) != 0;
        let hb_ok = (flags & 2) != 0;
        let fault_present = (flags & 4) != 0;
        act.stuck_pin = (flags & 8) != 0;

        match op % 7 {
            0 => ctrl.handle_command(ControlCommand::Enable, fault_present),
            1 => ctrl.handle_command(ControlCommand::Disable, fault_present),
            2 => ctrl.handle_command(ControlCommand::SetTargetPermille(val), fault_present),
            3 => ctrl.handle_command(
                ControlCommand::EnableBreathing { step_permille: val },
                fault_present,
            ),
            4 => ctrl.handle_command(ControlCommand::ClearFault, fault_present),
            5 => ctrl.inject_fault(FaultCode::OverTemperature),
            _ => ctrl.feed_heartbeat(),
        }

        let report = ctrl.tick(&mut act, hb_ok);
        assert!(report.primary_duty <= MAX_DUTY_PERMILLE);
        assert!(report.secondary_duty <= MAX_DUTY_PERMILLE);
        if matches!(report.state, SafetyState::FaultLatched(_)) {
            assert_eq!(report.primary_duty, 0);
            assert_eq!(report.secondary_duty, 0);
            assert!(report.fault_led);
        }
    }
});
