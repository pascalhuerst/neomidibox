//! Observation of the MIDI clock (24 pulses per quarter note).

/// MIDI clock pulses per quarter note.
const PULSES_PER_BEAT: u32 = 24;
/// Pulse intervals averaged for the tempo: one beat, which also cancels out
/// any swing or jitter pattern that repeats per beat.
const WINDOW: usize = PULSES_PER_BEAT as usize;
/// Without a pulse for this long the clock is considered gone (the slowest
/// tempo that can be shown is therefore 5 BPM).
const TIMEOUT_US: u32 = 500_000;
/// Intervals needed before a tempo is reported.
const MIN_INTERVALS: usize = 3;

/// What the sender said about its transport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    /// Neither start, continue nor stop was seen yet.
    Unknown,
    /// Started or continued.
    Playing,
    /// Stopped.
    Stopped,
}

/// Measures the tempo of an incoming MIDI clock and counts beats.
#[derive(Clone, Debug)]
pub struct ClockTracker {
    last_pulse_at: Option<u32>,
    /// Ring buffer of the most recent pulse intervals in microseconds.
    intervals: [u32; WINDOW],
    interval_count: usize,
    next_interval: usize,
    transport: Transport,
    /// Position of the most recent pulse, counted from the start.
    position: Option<u32>,
    next_position: u32,
}

impl ClockTracker {
    /// Creates a tracker that has not seen a clock yet.
    pub const fn new() -> Self {
        Self {
            last_pulse_at: None,
            intervals: [0; WINDOW],
            interval_count: 0,
            next_interval: 0,
            transport: Transport::Unknown,
            position: None,
            next_position: 0,
        }
    }

    /// A timing clock message arrived at `timestamp_us`.
    pub fn pulse(&mut self, timestamp_us: u32) {
        if let Some(last) = self.last_pulse_at {
            let interval = timestamp_us.wrapping_sub(last);
            if interval < TIMEOUT_US {
                self.intervals[self.next_interval] = interval;
                self.next_interval = (self.next_interval + 1) % WINDOW;
                self.interval_count = (self.interval_count + 1).min(WINDOW);
            } else {
                self.interval_count = 0;
            }
        }
        self.last_pulse_at = Some(timestamp_us);

        // Many devices keep the clock running while stopped: the song
        // position then stands still.
        if self.transport != Transport::Stopped {
            self.position = Some(self.next_position);
            self.next_position = self.next_position.wrapping_add(1);
        }
    }

    /// A start message arrived: the next pulse is the first of the song.
    pub fn start(&mut self) {
        self.transport = Transport::Playing;
        self.position = None;
        self.next_position = 0;
    }

    /// A continue message arrived.
    pub fn resume(&mut self) {
        self.transport = Transport::Playing;
    }

    /// A stop message arrived.
    pub fn stop(&mut self) {
        self.transport = Transport::Stopped;
    }

    /// Forgets the tempo if the clock stopped arriving.
    pub fn expire(&mut self, now_us: u32) {
        if self
            .last_pulse_at
            .is_some_and(|last| now_us.wrapping_sub(last) >= TIMEOUT_US)
        {
            self.last_pulse_at = None;
            self.interval_count = 0;
            if self.transport == Transport::Unknown {
                self.position = None;
                self.next_position = 0;
            }
        }
    }

    /// Whether clock pulses are arriving.
    pub const fn is_present(&self) -> bool {
        self.last_pulse_at.is_some()
    }

    /// Tempo in tenths of a beat per minute, once it can be measured.
    pub fn tempo_decibpm(&self) -> Option<u32> {
        if self.interval_count < MIN_INTERVALS {
            return None;
        }
        let sum: u64 = self.intervals[..self.interval_count]
            .iter()
            .map(|&interval| u64::from(interval))
            .sum();
        if sum == 0 {
            return None;
        }
        // BPM = 60 s / (24 * average interval).
        let numerator = 10 * 60_000_000 / u64::from(PULSES_PER_BEAT) * self.interval_count as u64;
        Some(((numerator + sum / 2) / sum) as u32)
    }

    /// Transport state announced by the sender.
    pub const fn transport(&self) -> Transport {
        self.transport
    }

    /// Beat within a 4/4 bar, 0..=3, while the song position is advancing.
    pub fn beat(&self) -> Option<u32> {
        if !self.is_present() || self.transport == Transport::Stopped {
            return None;
        }
        self.position.map(|position| position / PULSES_PER_BEAT % 4)
    }
}

impl Default for ClockTracker {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sends `count` pulses at `bpm`, returns the time of the last one.
    fn run(clock: &mut ClockTracker, start_us: u32, bpm: f64, count: u32) -> u32 {
        let interval = 60e6 / bpm / 24.0;
        let mut last = start_us;
        for pulse in 0..count {
            last = start_us.wrapping_add((f64::from(pulse) * interval).round() as u32);
            clock.pulse(last);
        }
        last
    }

    #[test]
    fn measures_common_tempos_to_a_tenth_of_a_bpm() {
        for bpm in [30.0, 89.5, 120.0, 133.3, 174.0, 300.0] {
            let mut clock = ClockTracker::new();
            run(&mut clock, 0, bpm, 48);
            assert_eq!(clock.tempo_decibpm(), Some((bpm * 10.0_f64).round() as u32));
        }
    }

    #[test]
    fn needs_a_few_pulses_and_survives_timestamp_wrap() {
        let mut clock = ClockTracker::new();
        run(&mut clock, u32::MAX - 30_000, 120.0, 3);
        assert_eq!(clock.tempo_decibpm(), None);
        let mut clock = ClockTracker::new();
        run(&mut clock, u32::MAX - 30_000, 120.0, 30);
        assert_eq!(clock.tempo_decibpm(), Some(1200));
    }

    #[test]
    fn follows_a_tempo_change_within_a_beat() {
        let mut clock = ClockTracker::new();
        let last = run(&mut clock, 0, 120.0, 48);
        run(&mut clock, last + 12_500, 200.0, 25);
        assert_eq!(clock.tempo_decibpm(), Some(2000));
    }

    #[test]
    fn clock_that_stops_arriving_is_forgotten() {
        let mut clock = ClockTracker::new();
        let last = run(&mut clock, 0, 120.0, 48);
        clock.expire(last + 100_000);
        assert!(clock.is_present());
        clock.expire(last + TIMEOUT_US);
        assert!(!clock.is_present());
        assert_eq!(clock.tempo_decibpm(), None);
        assert_eq!(clock.beat(), None);
    }

    #[test]
    fn beats_count_from_start_and_stand_still_while_stopped() {
        let mut clock = ClockTracker::new();
        // Free running clock, transport never announced: beats still count.
        let last = run(&mut clock, 0, 120.0, 30);
        assert_eq!(clock.beat(), Some(1));

        clock.start();
        let last = run(&mut clock, last + 20_000, 120.0, 1);
        assert_eq!(clock.beat(), Some(0));
        let last = run(&mut clock, last + 20_000, 120.0, 24 * 3);
        assert_eq!(clock.beat(), Some(3));
        let last = run(&mut clock, last + 20_000, 120.0, 24);
        assert_eq!(clock.beat(), Some(0), "bar wraps around");

        clock.stop();
        let last = run(&mut clock, last + 20_000, 120.0, 24);
        assert_eq!(clock.beat(), None);
        assert_eq!(clock.transport(), Transport::Stopped);

        clock.resume();
        run(&mut clock, last + 20_000, 120.0, 24);
        assert_eq!(clock.beat(), Some(1), "continues where it stopped");
    }
}
