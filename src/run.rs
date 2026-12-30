//! Reads the devices and sends what they say, until it is stopped.

use std::{sync::Arc, time::Duration};

use chrono::Utc;
use tokio::{
    task::JoinSet,
    time::{Instant, MissedTickBehavior, interval, sleep, timeout},
};

use crate::{
    config::Config,
    device::{self, Device},
    queue::{Queue, Reading},
    send::{Outcome, Sender},
};

const FIRST_WAIT: Duration = Duration::from_secs(10);
const MAX_WAIT: Duration = Duration::from_secs(300);

/// Waits longer after each failure, and says only the first one and the recovery.
#[derive(Default)]
struct Patience {
    failures: u32,
    until: Option<Instant>,
}

impl Patience {
    fn ready(&self) -> bool {
        self.until.is_none_or(|t| Instant::now() >= t)
    }

    /// Whether it is the first one in a row.
    fn failed(&mut self) -> bool {
        self.until = Some(Instant::now() + wait(self.failures));
        self.failures += 1;
        self.failures == 1
    }

    /// Whether it was failing.
    fn worked(&mut self) -> bool {
        self.until = None;
        std::mem::take(&mut self.failures) > 0
    }
}

fn wait(failures: u32) -> Duration {
    (FIRST_WAIT * 2u32.pow(failures.min(5))).min(MAX_WAIT)
}

struct Meter {
    address: String,
    device: Arc<dyn Device>,
    patience: Patience,
}

pub async fn run(config: Config, stop: impl Future<Output = ()>) -> anyhow::Result<()> {
    let http = device::client()?;
    let mut meters = Vec::new();
    for d in &config.devices {
        meters.push(Meter {
            address: d.address.clone(),
            device: device::open(d, &http)?,
            patience: Patience::default(),
        });
    }
    let sender = Sender::new(&config.server, config.token)?;
    let queue = Queue::default();
    let every = Duration::from_secs(config.interval_seconds);
    tokio::select! {
        () = read(&mut meters, &queue, every) => {}
        () = send(&sender, &queue, every) => {}
        () = stop => {}
    }
    // What has just been read. What doesn't fit in this time is recovered with the counter.
    let _ = timeout(Duration::from_secs(5), sender.flush(&queue)).await;
    Ok(())
}

async fn read(meters: &mut [Meter], queue: &Queue, every: Duration) {
    let mut tick = interval(every);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        round(meters, queue).await;
    }
}

async fn round(meters: &mut [Meter], queue: &Queue) {
    // The same for all: Wattmarea adds up the clamps read at the same moment.
    let at = Utc::now();
    let mut running = JoinSet::new();
    for (i, m) in meters.iter().enumerate().filter(|(_, m)| m.patience.ready()) {
        let device = m.device.clone();
        running.spawn(async move { (i, device.read().await) });
    }
    while let Some(r) = running.join_next().await {
        let Ok((i, result)) = r else { continue };
        let m = &mut meters[i];
        match result {
            Ok(list) => {
                if m.patience.worked() {
                    tracing::info!(device = m.address, "read again");
                }
                queue.push(list.into_iter().map(|x| Reading::new(x, at)));
            }
            Err(e) => {
                if m.patience.failed() {
                    tracing::warn!(device = m.address, error = format!("{e:#}"), "not read: trying again");
                }
            }
        }
    }
}

async fn send(sender: &Sender, queue: &Queue, every: Duration) {
    let mut patience = Patience::default();
    let mut started = false;
    loop {
        sleep(every.min(FIRST_WAIT)).await;
        if queue.is_empty() || !patience.ready() {
            continue;
        }
        match sender.flush(queue).await {
            Outcome::Sent => {
                if patience.worked() || !started {
                    started = true;
                    tracing::info!(waiting = queue.len(), "sending to Wattmarea");
                }
            }
            Outcome::Later(why) => {
                if patience.failed() {
                    tracing::warn!(why, waiting = queue.len(), "not sent: trying again");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;

    use super::*;
    use crate::device::Measure;

    struct Fake(&'static str);

    #[async_trait]
    impl Device for Fake {
        async fn read(&self) -> anyhow::Result<Vec<Measure>> {
            anyhow::ensure!(self.0 != "broken", "off");
            Ok(vec![Measure {
                device: self.0.into(),
                channel: 0,
                power_w: 1.0,
                total_wh: 1.0,
                apparent_va: None,
                voltage: None,
            }])
        }
    }

    #[tokio::test]
    async fn a_broken_device_does_not_stop_the_others() {
        let mut meters = ["a", "broken", "b"].map(|name| Meter {
            address: name.into(),
            device: Arc::new(Fake(name)),
            patience: Patience::default(),
        });
        let queue = Queue::default();
        round(&mut meters, &queue).await;
        let list = queue.take(9);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].taken_at, list[1].taken_at);
        assert!(!meters[1].patience.ready() && meters[0].patience.ready());
    }

    #[test]
    fn waits_longer_each_time() {
        let secs: Vec<_> = (0..8).map(|n| wait(n).as_secs()).collect();
        assert_eq!(secs, [10, 20, 40, 80, 160, 300, 300, 300]);
        let mut p = Patience::default();
        assert_eq!([p.failed(), p.failed(), p.worked(), p.worked()], [true, false, true, false]);
        assert!(p.ready());
    }
}
