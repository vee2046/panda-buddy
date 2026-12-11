//! Bubble pacing. One condvar-backed scheduler so pause / resume / interval
//! changes and snooze take effect immediately instead of on the next sleep tick.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Longest single sleep. Keeps the loop responsive after the machine wakes
/// from sleep and after wall-clock jumps, without busy waiting.
const MAX_SLEEP: Duration = Duration::from_secs(30);

struct Inner {
    interval: Duration,
    due: Instant,
    paused: bool,
    snooze_until: Option<Instant>,
}

pub struct Scheduler {
    inner: Mutex<Inner>,
    cv: Condvar,
}

/// Builds a scheduler from the config's minute interval.
pub fn from_minutes(minutes: f64, paused: bool) -> Arc<Scheduler> {
    let secs = (minutes * 60.0).max(1.0);
    Scheduler::new(Duration::from_secs_f64(secs), paused)
}

impl Scheduler {
    pub fn new(interval: Duration, paused: bool) -> Arc<Self> {
        Arc::new(Scheduler {
            inner: Mutex::new(Inner {
                interval,
                due: Instant::now() + interval,
                paused,
                snooze_until: None,
            }),
            cv: Condvar::new(),
        })
    }

    /// Called whenever the config changes: a new interval restarts the
    /// countdown, so the user sees the effect right away.
    pub fn reschedule(&self, interval: Duration, paused: bool) {
        let mut inner = self.inner.lock().unwrap();
        inner.interval = interval.max(Duration::from_millis(500));
        inner.due = Instant::now() + inner.interval;
        inner.paused = paused;
        self.cv.notify_all();
    }

    pub fn snooze(&self, duration: Duration) {
        let mut inner = self.inner.lock().unwrap();
        inner.snooze_until = Some(Instant::now() + duration);
        self.cv.notify_all();
    }

    pub fn is_snoozed(&self) -> bool {
        let inner = self.inner.lock().unwrap();
        matches!(inner.snooze_until, Some(until) if Instant::now() < until)
    }

    /// Seconds until the next bubble, or `None` while paused.
    pub fn seconds_to_due(&self) -> Option<u64> {
        let inner = self.inner.lock().unwrap();
        if inner.paused {
            return None;
        }
        let target = match inner.snooze_until {
            Some(until) if until > inner.due => until,
            _ => inner.due,
        };
        Some(target.saturating_duration_since(Instant::now()).as_secs())
    }

    /// Blocks until a bubble is due, then returns with the countdown restarted.
    pub fn wait_for_due(&self) {
        let mut inner = self.inner.lock().unwrap();
        loop {
            if inner.paused {
                inner = self.cv.wait(inner).unwrap();
                continue;
            }

            let now = Instant::now();
            if let Some(until) = inner.snooze_until {
                if until > now {
                    let wait = (until - now).min(MAX_SLEEP);
                    inner = self.cv.wait_timeout(inner, wait).unwrap().0;
                    continue;
                }
                inner.snooze_until = None;
            }

            if now >= inner.due {
                inner.due = now + inner.interval;
                return;
            }

            let wait = (inner.due - now).min(MAX_SLEEP);
            inner = self.cv.wait_timeout(inner, wait).unwrap().0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn reschedule_restarts_the_countdown() {
        let s = Scheduler::new(Duration::from_secs(600), false);
        s.reschedule(Duration::from_secs(60), false);
        let secs = s.seconds_to_due().expect("running");
        assert!((58..=60).contains(&secs), "got {secs}");
    }

    #[test]
    fn pause_hides_the_countdown() {
        let s = Scheduler::new(Duration::from_secs(5), true);
        assert!(s.seconds_to_due().is_none());
    }

    #[test]
    fn snooze_pushes_the_deadline() {
        let s = Scheduler::new(Duration::from_secs(1), false);
        s.snooze(Duration::from_secs(600));
        assert!(s.is_snoozed());
        let secs = s.seconds_to_due().expect("running");
        assert!(secs >= 599, "got {secs}");
    }

    #[test]
    fn timer_fires_and_keeps_going() {
        let s = Scheduler::new(Duration::from_millis(600), false);
        let (tx, rx) = mpsc::channel();
        let handle = s.clone();
        std::thread::spawn(move || {
            handle.wait_for_due();
            let _ = tx.send(());
        });
        assert!(rx.recv_timeout(Duration::from_secs(3)).is_ok());
    }

    #[test]
    fn resuming_wakes_a_paused_scheduler() {
        let s = Scheduler::new(Duration::from_millis(500), true);
        let (tx, rx) = mpsc::channel();
        let handle = s.clone();
        std::thread::spawn(move || {
            handle.wait_for_due();
            let _ = tx.send(());
        });
        std::thread::sleep(Duration::from_millis(120));
        s.reschedule(Duration::from_millis(500), false);
        assert!(rx.recv_timeout(Duration::from_secs(3)).is_ok());
    }
}
