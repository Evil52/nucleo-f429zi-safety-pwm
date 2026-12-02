#![no_main]

use libfuzzer_sys::fuzz_target;
use pwm_core::{
    ControlCommand, FaultCode, MAX_DUTY_PERMILLE, PwmActuator, SafePwmController, SafetyState,
};

struct FuzzActuator {
    primary: u16,
    secondary: u16,
    fault_led: bool,
    corrupt_readback: bool,
}

impl PwmActuator for FuzzActuator {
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

fuzz_target!(|data: &[u8]| {
    let mut ctrl = SafePwmController::new();
    let mut act = FuzzActuator {
        primary: 0,
        secondary: 0,
        fault_led: false,
        corrupt_readback: false,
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

        match op % 7 {
            0 => ctrl.handle_command(ControlCommand::Enable),
            1 => ctrl.handle_command(ControlCommand::Disable),
            2 => ctrl.handle_command(ControlCommand::SetTargetPermille(val)),
            3 => ctrl.handle_command(ControlCommand::EnableBreathing { step_permille: val }),
            4 => ctrl.handle_command(ControlCommand::ClearFault),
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
