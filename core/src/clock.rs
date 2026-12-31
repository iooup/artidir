//! The clock, injected wherever time is recorded, so tests choose it
//! (`AGENTS.md`: clock and time zone).

use std::time::{Duration, SystemTime};

pub(crate) trait Clock: Send + Sync {
    fn now(&self) -> SystemTime;
}

/// The system's wall clock.
pub(crate) struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// Milliseconds since the Unix epoch; 0 before it.
pub(crate) fn unix_ms(time: SystemTime) -> u64 {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The time `ms` milliseconds after the Unix epoch.
pub(crate) fn from_unix_ms(ms: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_millis(ms)
}

#[cfg(test)]
pub(crate) mod fake {
    use super::Clock;
    use std::sync::Mutex;
    use std::time::{Duration, SystemTime};

    /// A clock that moves only when told to.
    pub(crate) struct FakeClock(Mutex<SystemTime>);

    impl FakeClock {
        /// Starts at midnight UTC of the day `days` after 1970-01-01.
        pub(crate) fn at_day(days: u64) -> FakeClock {
            FakeClock(Mutex::new(
                SystemTime::UNIX_EPOCH + Duration::from_secs(days * 86_400),
            ))
        }

        /// Starts at `at`.
        pub(crate) fn at(at: SystemTime) -> FakeClock {
            FakeClock(Mutex::new(at))
        }

        pub(crate) fn advance(&self, by: Duration) {
            let mut now = self.0.lock().unwrap();
            *now += by;
        }
    }

    impl Clock for FakeClock {
        fn now(&self) -> SystemTime {
            *self.0.lock().unwrap()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{from_unix_ms, unix_ms};
    use std::time::{Duration, SystemTime};

    #[test]
    fn the_system_clock_is_the_wall_clock() {
        use super::{Clock, SystemClock};
        assert!(unix_ms(SystemClock.now()) > 0);
    }

    #[test]
    fn milliseconds_round_trip() {
        let t = SystemTime::UNIX_EPOCH + Duration::from_millis(1_790_553_600_123);
        assert_eq!(unix_ms(t), 1_790_553_600_123);
        assert_eq!(from_unix_ms(1_790_553_600_123), t);
        assert_eq!(unix_ms(SystemTime::UNIX_EPOCH - Duration::from_secs(1)), 0);
    }
}
