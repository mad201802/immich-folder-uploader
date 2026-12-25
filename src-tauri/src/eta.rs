//! Current speed, and remaining time as a range. Disk and network are measured separately, because
//! reading runs ahead of sending and is usually much faster.

use serde::Serialize;
use std::time::Duration;

/// The steps of every batch, in this order.
#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// Computing checksums.
    Reading,
    /// Asking which files the server has.
    #[default]
    Checking,
    Sending,
    /// Asking whether everything arrived.
    Confirming,
    Album,
}

/// The state of the run at one moment.
pub struct Sample {
    pub phase: Phase,
    pub offline: bool,
    /// Bytes so far.
    pub read: u64,
    pub sent: u64,
    /// Bytes still to come. Files that may already be on the server count as unsent.
    pub unread: u64,
    pub unsent: u64,
}

/// How far back the recent speed looks, in seconds.
const RECENT: f64 = 120.0;
/// Seconds of sending before there is an estimate at all.
const ENOUGH: f64 = 30.0;
/// The shown value changes only this often, or it would flicker.
const REFRESH: f64 = 10.0;

#[derive(Default)]
struct Speed {
    bytes: f64,
    seconds: f64,
    recent_bytes: f64,
    recent_seconds: f64,
}

impl Speed {
    fn add(&mut self, bytes: f64, seconds: f64) {
        let fade = (-seconds / RECENT).exp();
        self.bytes += bytes;
        self.seconds += seconds;
        self.recent_bytes = self.recent_bytes * fade + bytes;
        self.recent_seconds = self.recent_seconds * fade + seconds;
    }

    /// Seconds for `left` bytes at the average and at the recent speed.
    fn time(&self, left: u64) -> Option<[f64; 2]> {
        let known = self.bytes > 0.0 && self.recent_bytes > 0.0;
        known.then(|| {
            [
                left as f64 * self.seconds / self.bytes,
                left as f64 * self.recent_seconds / self.recent_bytes,
            ]
        })
    }
}

#[derive(Default)]
pub struct Eta {
    disk: Speed,
    network: Speed,
    read: u64,
    sent: u64,
    age: f64,
    shown: Option<[u64; 2]>,
}

impl Eta {
    /// Call regularly. Returns the shortest and longest likely time in seconds.
    pub fn update(&mut self, now: &Sample, passed: Duration) -> Option<[u64; 2]> {
        // A computer that was asleep did not work slowly.
        let seconds = passed.as_secs_f64().min(2.0);
        let read = now.read.saturating_sub(self.read) as f64;
        let sent = now.sent.saturating_sub(self.sent) as f64;
        (self.read, self.sent) = (now.read, now.sent);
        if now.offline {
            // Nobody knows when the connection will be back.
            self.shown = None;
            return None;
        }
        match now.phase {
            Phase::Reading => self.disk.add(read, seconds),
            Phase::Sending => self.network.add(sent, seconds),
            // Quick questions to the server. They say nothing about either speed.
            Phase::Checking | Phase::Confirming | Phase::Album => {}
        }
        self.age += seconds;
        if self.shown.is_none() || self.age >= REFRESH {
            self.age = 0.0;
            self.shown = self.estimate(now);
        }
        self.shown
    }

    fn estimate(&self, now: &Sample) -> Option<[u64; 2]> {
        if self.network.seconds < ENOUGH {
            return None;
        }
        let send = self.network.time(now.unsent)?;
        // Without a measurement assume a slow disk rather than a fast one.
        let read = self.disk.time(now.unread);
        let read = read.or_else(|| self.network.time(now.unread))?;
        let low = send[0].min(send[1]) + read[0].min(read[1]);
        let high = send[0].max(send[1]) + read[0].max(read[1]);
        // A short measurement proves little: double after one minute, 20 % after ten.
        // Never below 10 %, as the recent speed lags behind a connection that slows down.
        let doubt = 1.1 + 60.0 / self.network.seconds;
        Some([low as u64, (high * doubt).ceil() as u64])
    }
}

/// How far back the displayed speed looks, in seconds.
const CURRENT: f64 = 3.0;

/// Speed at this moment, smoothed just enough to be readable.
#[derive(Default)]
pub struct Rate {
    seen: u64,
    bytes: f64,
    seconds: f64,
}

impl Rate {
    /// Call regularly with the bytes so far. Returns bytes per second.
    pub fn update(&mut self, total: u64, passed: Duration) -> u64 {
        // A retry starts again from zero.
        let new = total.checked_sub(self.seen).unwrap_or(total);
        self.seen = total;
        let fade = (-passed.as_secs_f64() / CURRENT).exp();
        self.bytes = self.bytes * fade + new as f64;
        self.seconds = self.seconds * fade + passed.as_secs_f64();
        if self.seconds > 0.0 {
            (self.bytes / self.seconds) as u64
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_follows_the_current_speed() {
        let tick = Duration::from_millis(250);
        let mut rate = Rate::default();
        assert_eq!(rate.update(0, Duration::ZERO), 0);
        let fast = (1..=40).map(|i| rate.update(i * 250, tick)).last();
        assert!((990..=1010).contains(&fast.unwrap()), "{fast:?}");
        let idle = (0..80).map(|_| rate.update(10_000, tick)).last();
        assert!(idle.unwrap() < 10, "{idle:?}");
        // A retry counts what it sends, not what it lost.
        assert!(rate.update(250, tick) < 1000);
    }

    type Log = Vec<(u64, Option<[u64; 2]>)>;

    /// Plays a run in batches and returns (second, estimate) and the real duration.
    fn simulate(batches: u64, disk: u64, network: impl Fn(u64) -> u64) -> (Log, u64) {
        const BATCH: u64 = 2000;
        let (mut eta, mut log, mut second) = (Eta::default(), Vec::new(), 0);
        let (mut read, mut sent) = (0, 0);
        while sent < batches * BATCH {
            let phase = if read <= sent || read % BATCH != 0 {
                read += disk.min(BATCH - read % BATCH);
                Phase::Reading
            } else {
                sent += network(second).min(read - sent);
                Phase::Sending
            };
            second += 1;
            let now = Sample {
                phase,
                offline: false,
                read,
                sent,
                unread: batches * BATCH - read,
                unsent: batches * BATCH - sent,
            };
            log.push((second, eta.update(&now, Duration::from_secs(1))));
        }
        (log, second)
    }

    #[test]
    fn real_time_lies_in_the_range() {
        let (log, end) = simulate(40, 100, |_| 10);
        assert!(log[..40].iter().all(|(_, eta)| eta.is_none()), "too early");
        let known: Vec<_> = log.iter().filter_map(|(s, e)| Some((*s, (*e)?))).collect();
        assert!(known.len() > 8000);
        for (second, [low, high]) in known {
            let left = end - second;
            // The value may be up to REFRESH old.
            assert!(
                low <= left + 12 && left <= high + 12,
                "{second}: {low} {left} {high}"
            );
        }
    }

    #[test]
    fn follows_a_connection_that_slows_down() {
        let (log, end) = simulate(20, 100, |second| if second < 1000 { 20 } else { 5 });
        let (second, eta) = log[1400];
        let [low, high] = eta.unwrap();
        let left = end - second;
        assert!(low < left && left <= high, "{low} {left} {high}");
    }

    #[test]
    fn offline_has_no_estimate_and_does_not_count_as_slow() {
        let mut eta = Eta::default();
        let mut at = |sent, offline| {
            let now = Sample {
                phase: Phase::Sending,
                offline,
                read: 0,
                sent,
                unread: 0,
                unsent: 100_000 - sent,
            };
            eta.update(&now, Duration::from_secs(1))
        };
        let before = (1..=100).map(|s| at(s * 10, false)).last().unwrap();
        assert!((1..=500).all(|_| at(1000, true).is_none()));
        let after = at(1010, false).unwrap();
        assert!(after[1] <= before.unwrap()[1]);
    }
}
