//! Readings waiting to be sent, in memory.

use std::{collections::VecDeque, sync::Mutex};

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::device::Measure;

/// Several hours of a home. Usage isn't lost with the older ones: it comes from the counter.
const MAX: usize = 20_000;

/// The format of `POST /api/ingest`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Reading {
    pub device: String,
    pub channel: i16,
    pub taken_at: DateTime<Utc>,
    pub power_w: f64,
    pub total_wh: f64,
    pub apparent_va: Option<f64>,
    pub voltage: Option<f64>,
}

impl Reading {
    pub fn new(m: Measure, taken_at: DateTime<Utc>) -> Self {
        Self {
            device: m.device,
            channel: m.channel,
            taken_at,
            power_w: m.power_w,
            total_wh: m.total_wh,
            apparent_va: m.apparent_va,
            voltage: m.voltage,
        }
    }
}

#[derive(Default)]
pub struct Queue(Mutex<VecDeque<Reading>>);

impl Queue {
    pub fn push(&self, list: impl IntoIterator<Item = Reading>) {
        let mut q = self.0.lock().unwrap();
        q.extend(list);
        let extra = q.len().saturating_sub(MAX);
        q.drain(..extra);
    }

    /// Takes the oldest ones.
    pub fn take(&self, max: usize) -> Vec<Reading> {
        let mut q = self.0.lock().unwrap();
        let n = q.len().min(max);
        q.drain(..n).collect()
    }

    /// Puts back the ones that couldn't be sent, in their place.
    pub fn put_back(&self, list: Vec<Reading>) {
        let mut q = self.0.lock().unwrap();
        let room = MAX.saturating_sub(q.len());
        for r in list.into_iter().rev().take(room) {
            q.push_front(r);
        }
    }

    pub fn len(&self) -> usize {
        self.0.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use chrono::TimeDelta;

    use super::*;

    pub fn reading(secs: i64) -> Reading {
        Reading {
            device: "aabbccddeeff".into(),
            channel: 0,
            taken_at: DateTime::UNIX_EPOCH + TimeDelta::seconds(secs),
            power_w: 1.0,
            total_wh: 1.0,
            apparent_va: None,
            voltage: None,
        }
    }

    #[test]
    fn keeps_the_order_and_drops_the_oldest() {
        let q = Queue::default();
        q.push((0..5).map(reading));
        let first = q.take(2);
        assert_eq!(first, [reading(0), reading(1)]);
        q.push([reading(5)]);
        q.put_back(first);
        assert_eq!(q.take(9), (0..6).map(reading).collect::<Vec<_>>());

        q.push((0..MAX as i64 + 3).map(reading));
        assert_eq!(q.len(), MAX);
        let first = q.take(2);
        assert_eq!(first[0], reading(3));
        q.push([reading(0)]);
        q.put_back(first);
        assert_eq!((q.len(), q.take(1)[0].clone()), (MAX, reading(4)), "the oldest one no longer fits");
    }
}
