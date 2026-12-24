//! What the mixer does when the sound output fails: it goes on mixing, so voices and tracks keep their pace, and opens
//! the port again after a few errors in a row, then once a second.

/// Errors in a row before the port is opened again.
const REOPEN_AFTER: u32 = 3;
/// Failed grains between two tries to open it from there: about a second of 512-frame grains at 44.1 kHz.
const REOPEN_EVERY: u32 = 86;

/// The output's errors in a row.
#[derive(Debug, Default)]
pub struct Outage {
    failed: u32,
    told: bool,
}

impl Outage {
    /// A grain the port did not take; whether to open the port again before the next.
    pub const fn failed(&mut self) -> bool {
        let past = self.failed + 1;
        self.failed = past;
        past >= REOPEN_AFTER && (past - REOPEN_AFTER).is_multiple_of(REOPEN_EVERY)
    }

    /// The port took a grain.
    pub const fn passed(&mut self) {
        self.failed = 0;
    }

    /// Whether to tell of this error: the run's first alone, one line for the player's log.
    pub const fn tells(&mut self) -> bool {
        !std::mem::replace(&mut self.told, true)
    }
}

#[cfg(test)]
mod tests {
    use super::Outage;

    #[test]
    fn the_port_opens_again_after_three_errors_in_a_row_then_once_a_second() {
        let mut outage = Outage::default();
        assert!(!outage.failed());
        assert!(!outage.failed());
        outage.passed();
        let reopened: Vec<u32> = (1..=200).filter(|_| outage.failed()).collect();
        assert_eq!(reopened, [3, 89, 175]);
    }

    #[test]
    fn a_run_tells_of_its_first_error_alone() {
        let mut outage = Outage::default();
        assert!(outage.tells());
        outage.passed();
        assert!(!outage.tells());
    }
}
