//! Frame pacing. The time between two redraws wobbles by a millisecond or two even when the display
//! shows frames at an even beat, and moving the world by that wobbling time makes a steady walk
//! advance in uneven steps on screen. The game moves by the average of the last few frame times
//! instead (`frame.average` in `tune.txt`; 1 uses each measured time as it is). Every measured
//! time still counts once, so the game clock never drifts from the real one.

const MOST: usize = 32;

#[derive(Default)]
pub(crate) struct Pace {
    recent: [f32; MOST],
    next: usize,
    seen: usize,
}

impl Pace {
    /// The time to advance the game by this frame, given the measured time since the last one,
    /// averaged over the last `frames` of them.
    pub(crate) fn step(&mut self, measured: f32, frames: f32) -> f32 {
        self.recent[self.next] = measured;
        self.next = (self.next + 1) % MOST;
        self.seen = (self.seen + 1).min(MOST);
        let n = (frames as usize).clamp(1, self.seen);
        (1..=n).map(|back| self.recent[(self.next + MOST - back) % MOST]).sum::<f32>() / n as f32
    }
}

#[cfg(test)]
mod tests {
    use super::Pace;

    #[test]
    fn uneven_frame_times_become_even_steps_and_no_time_is_lost() {
        // A 120 Hz display measured with up to 1.4 ms of wobble either way, as a traced walk showed.
        let mut seed = 7u32;
        let measured: Vec<f32> = (0..600).map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            1.0 / 120.0 + ((seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.0028
        }).collect();
        let mut pace = Pace::default();
        let paced: Vec<f32> = measured.iter().map(|&dt| pace.step(dt, 12.0)).collect();
        let spread = |v: &[f32]| {
            let mean = v.iter().sum::<f32>() / v.len() as f32;
            (v.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / v.len() as f32).sqrt() / mean
        };
        assert!(spread(&paced[12..]) < spread(&measured[12..]) * 0.4, "{} vs {}", spread(&paced[12..]), spread(&measured[12..]));
        let (real, game): (f32, f32) = (measured.iter().sum(), paced.iter().sum());
        assert!((real - game).abs() < 0.02, "the game clock drifted {} s over {} s", real - game, real);
    }

    #[test]
    fn a_window_of_one_frame_changes_nothing() {
        let mut pace = Pace::default();
        for dt in [0.008, 0.011, 0.007] { assert_eq!(pace.step(dt, 1.0), dt); }
    }

    #[test]
    fn a_long_frame_is_made_up_within_the_window() {
        let mut pace = Pace::default();
        let mut game = 0.0;
        for i in 0..40 { game += pace.step(if i == 20 { 0.05 } else { 0.01 }, 12.0); }
        assert!((game - (39.0 * 0.01 + 0.05)).abs() < 1e-4);
    }
}
