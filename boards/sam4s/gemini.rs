//! Gemini Dusk/Dawn flash layout and DFU connector policy.
pub const TARGET: u32 = u32::from_be_bytes(*b"GEMI");
pub const APP_END: usize = 0x0047_8000;
pub const DFU_PID: u16 = 0x0014;

pub struct PortProbe {
    deadline: u32,
    delay_ms: u32,
    ticks_per_ms: u32,
}

impl PortProbe {
    pub fn new(now: u32, ticks_per_ms: u32) -> Self {
        Self {
            deadline: now.wrapping_add(ticks_per_ms * 1_000),
            delay_ms: 1_000,
            ticks_per_ms,
        }
    }

    /// While unaddressed, probe both connectors with progressively longer dwell.
    pub fn should_switch(&mut self, now: u32, host_has_address: bool) -> bool {
        if host_has_address {
            *self = Self::new(now, self.ticks_per_ms);
            return false;
        }
        if (now.wrapping_sub(self.deadline) as i32) < 0 {
            return false;
        }
        self.delay_ms = (self.delay_ms + 500).min(4_000);
        self.deadline = now.wrapping_add(self.delay_ms * self.ticks_per_ms);
        true
    }
}

/// Detect a new Esc press after the key has settled in the released state.
pub struct EscapeButton {
    level: bool,
    stable: bool,
    since: u32,
    settle_ticks: u32,
}

impl EscapeButton {
    pub fn new(now: u32, settle_ticks: u32) -> Self {
        Self {
            level: true,
            stable: true,
            since: now,
            settle_ticks,
        }
    }

    pub fn pressed(&mut self, level: bool, now: u32) -> bool {
        if self.level != level {
            self.level = level;
            self.since = now;
        }
        if self.stable != level && now.wrapping_sub(self.since) >= self.settle_ticks {
            self.stable = level;
            return level;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connector_probe_wraps_and_resets_when_host_takes_ownership() {
        let mut probe = PortProbe::new(u32::MAX - 500, 1);
        assert!(!probe.should_switch(498, false));
        assert!(probe.should_switch(499, false));
        assert!(!probe.should_switch(1998, false));
        assert!(probe.should_switch(1999, false));
        assert!(!probe.should_switch(10_000, true));
        assert!(!probe.should_switch(10_999, false));
        assert!(probe.should_switch(11_000, false));
        let mut now = 12_500;
        for delay in [2_000, 2_500, 3_000, 3_500, 4_000, 4_000] {
            assert!(probe.should_switch(now, false));
            now += delay;
            assert!(!probe.should_switch(now - 1, false));
        }
    }

    #[test]
    fn esc_requires_release_and_filters_bounce_before_restarting() {
        let mut esc = EscapeButton::new(0, 5);
        assert!(!esc.pressed(true, 10));
        assert!(!esc.pressed(false, 11));
        assert!(!esc.pressed(true, 15));
        assert!(!esc.pressed(false, u32::MAX - 2));
        assert!(!esc.pressed(false, 2));
        assert!(!esc.pressed(true, 3));
        assert!(!esc.pressed(true, 7));
        assert!(esc.pressed(true, 8));
        assert!(!esc.pressed(true, 10));
    }

    #[test]
    fn gemini_identity_targets_its_own_application_region() {
        assert_ne!(TARGET, u32::from_be_bytes(*b"KIRA"));
        assert_eq!(APP_END - 0x0040_4000, 464 * 1024);
        assert_eq!(DFU_PID, 0x0014);
    }
}
