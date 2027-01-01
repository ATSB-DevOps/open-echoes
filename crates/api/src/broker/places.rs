//! How many calls to Google run at the same time, for all workers together, and for how long none may be sent.

use crate::error::AppError;
use axum::http::StatusCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

/// How long a call waits for its place. With the call itself it has to stay below the 5 minutes that a worker waits for an answer.
const LONGEST: Duration = Duration::from_secs(120);
const WHOLE: Duration = Duration::from_secs(285);
/// Seconds after which to ask again when no place became free.
const AGAIN: u64 = 15;

pub struct Places {
    free: Arc<Semaphore>,
    until: Mutex<Option<Instant>>,
}
/// Held until the call has its answer.
pub struct Place {
    _permit: OwnedSemaphorePermit,
    asked: Instant,
}
impl Place {
    /// What is left for the call itself.
    pub fn left(&self) -> Duration {
        WHOLE.saturating_sub(self.asked.elapsed())
    }
}

impl Places {
    pub fn new(number: usize) -> Self {
        Self { free: Arc::new(Semaphore::new(number)), until: Mutex::new(None) }
    }
    /// The provider refuses: nobody sends anything for so many seconds.
    pub fn pause(&self, seconds: u64) {
        let until = Instant::now() + Duration::from_secs(seconds.min(crate::jobs::LONGEST_WAIT));
        if let Ok(mut now) = self.until.lock() {
            *now = (*now).max(Some(until));
        }
    }
    /// For tests: the time that the provider named has passed.
    pub fn resume(&self) {
        *self.until.lock().unwrap() = None;
    }
    /// How much longer nothing may be sent.
    pub fn paused(&self) -> Duration {
        let until = self.until.lock().ok().and_then(|u| *u);
        until.map_or(Duration::ZERO, |u| u.saturating_duration_since(Instant::now()))
    }
    /// Waits for a place, in the order in which calls came. Err: the seconds after which to ask again.
    pub async fn take(&self) -> Result<Place, u64> {
        let asked = Instant::now();
        let refused = |pause: Duration| Err(pause.as_secs() + 1);
        if self.paused() > LONGEST {
            return refused(self.paused());
        }
        let Ok(Ok(permit)) = tokio::time::timeout(LONGEST, self.free.clone().acquire_owned()).await else {
            return Err(AGAIN);
        };
        loop {
            let pause = self.paused();
            if pause.is_zero() {
                return Ok(Place { _permit: permit, asked });
            }
            if asked.elapsed() + pause > LONGEST {
                return refused(pause);
            }
            tokio::time::sleep(pause).await;
        }
    }
}

pub fn busy(seconds: u64) -> AppError {
    let mut e = AppError::new(StatusCode::SERVICE_UNAVAILABLE, "model_busy", "Google is busy. Echoes will try again.");
    e.retry_after = Some(seconds);
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn calls_wait_for_a_place_and_for_the_provider() {
        let places = Places::new(1);
        let first = places.take().await.unwrap_or_else(|_| panic!());
        let start = Instant::now();
        assert_eq!(places.take().await.err(), Some(AGAIN));
        assert_eq!(start.elapsed(), LONGEST);
        drop(first);
        places.pause(30);
        let start = Instant::now();
        let place = places.take().await.unwrap_or_else(|_| panic!());
        assert_eq!((start.elapsed().as_secs(), place.left().as_secs()), (30, 255));
        drop(place);
        // A long pause is said at once, and a shorter one does not take it back.
        places.pause(600);
        places.pause(5);
        let start = Instant::now();
        assert!(places.take().await.err() > Some(595));
        assert_eq!(start.elapsed(), Duration::ZERO);
    }
}
