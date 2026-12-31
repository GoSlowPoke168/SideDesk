//! Decides, from one look a minute, when a process has been quiet long enough to give its unused memory back.

use std::time::Duration;

pub const LOOKS: u32 = 3;
/// A process that uses more of the processor than this between two looks is working.
pub const BUSY: Duration = Duration::from_millis(600);
const WORTHWHILE: u64 = 30 << 20;

#[derive(Default)]
pub struct QuietProcess {
    cpu: Option<Duration>,
    quiet: u32,
    kept: u64,
}

impl QuietProcess {
    /// True when its memory should be given back now.
    pub fn look(&mut self, cpu: Duration, memory: u64) -> bool {
        // Nothing is known of the first look, so it doesn't count as quiet.
        let quiet = self.cpu.is_some_and(|last| cpu.saturating_sub(last) < BUSY);
        self.quiet = if quiet { self.quiet.saturating_add(1) } else { 0 };
        self.cpu = Some(cpu);
        self.quiet >= LOOKS && memory.saturating_sub(self.kept) > WORTHWHILE
    }

    pub fn gave_back(&mut self, memory: u64) {
        self.kept = memory;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    struct Program(QuietProcess, Duration);

    impl Program {
        fn new() -> Self {
            Self(QuietProcess::default(), Duration::from_secs(5))
        }

        fn look(&mut self, worked: f64, memory: u64) -> bool {
            self.1 += Duration::from_secs_f64(worked);
            self.0.look(self.1, memory * MB)
        }
    }

    #[test]
    fn gives_back_after_three_quiet_looks() {
        let mut p = Program::new();
        assert_eq!([p.look(0.0, 200), p.look(0.1, 200), p.look(0.1, 200), p.look(0.1, 200)], [false, false, false, true]);
    }

    #[test]
    fn work_starts_the_wait_again() {
        let mut p = Program::new();
        p.look(0.0, 200);
        p.look(0.1, 200);
        p.look(0.1, 200);
        assert_eq!([p.look(2.0, 200), p.look(0.0, 200), p.look(0.0, 200), p.look(0.0, 200)], [false, false, false, true]);
    }

    #[test]
    fn a_small_program_is_left_alone() {
        let mut p = Program::new();
        assert!((0..10).all(|_| !p.look(0.0, 20)));
    }

    #[test]
    fn gives_back_again_only_after_growing() {
        let mut p = Program::new();
        for _ in 0..4 {
            p.look(0.0, 200);
        }
        p.0.gave_back(15 * MB);
        assert!(!p.look(0.0, 40));
        assert!(p.look(0.0, 60));
    }
}
