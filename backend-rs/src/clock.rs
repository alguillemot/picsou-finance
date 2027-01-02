//! The injectable clock: every "now" and "today" in the app comes from here, so tests fix it.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use chrono_tz::Tz;

pub trait Clock: Send + Sync + std::fmt::Debug {
    fn now(&self) -> DateTime<Utc>;
}

#[derive(Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    // The one place that reads the system clock (clippy.toml).
    #[allow(clippy::disallowed_methods)]
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

/// A clock that only moves when told to: its time, and what each reading adds to it.
#[derive(Debug)]
pub struct FixedClock(Mutex<(DateTime<Utc>, chrono::Duration)>);

impl FixedClock {
    pub fn new(at: DateTime<Utc>) -> Self {
        Self(Mutex::new((at, chrono::Duration::zero())))
    }

    pub fn set(&self, at: DateTime<Utc>) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).0 = at;
    }

    pub fn advance(&self, by: Duration) {
        let mut clock = self.0.lock().unwrap_or_else(|e| e.into_inner());
        clock.0 += chrono::Duration::from_std(by).unwrap_or(chrono::Duration::MAX);
    }

    /// From now on each reading is a millisecond after the one before, so that a test tells what the
    /// code read first.
    pub fn tick(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).1 = chrono::Duration::milliseconds(1);
    }
}

impl Clock for FixedClock {
    fn now(&self) -> DateTime<Utc> {
        let mut clock = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let (now, step) = *clock;
        clock.0 = now + step;
        now
    }
}

/// The clock plus the application's civil time zone (APP_TIMEZONE).
#[derive(Debug, Clone)]
pub struct AppClock {
    clock: Arc<dyn Clock>,
    zone: Tz,
}

impl AppClock {
    pub fn new(clock: Arc<dyn Clock>, zone: Tz) -> Self {
        Self { clock, zone }
    }

    pub fn now(&self) -> DateTime<Utc> {
        self.clock.now()
    }

    pub fn zone(&self) -> Tz {
        self.zone
    }

    /// LocalDate.now() in the application zone.
    pub fn today(&self) -> NaiveDate {
        self.now().with_timezone(&self.zone).date_naive()
    }

    /// LocalDateTime.now() in the application zone.
    pub fn local_now(&self) -> NaiveDateTime {
        self.now().with_timezone(&self.zone).naive_local()
    }
}
