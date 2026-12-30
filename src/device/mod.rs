//! What the gateway reads. Each technology is an adapter that implements `Device`.

pub mod shelly_gen1;

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;

use crate::config::{DeviceConfig, Kind};

/// One channel of a device, now.
#[derive(Debug, Clone, PartialEq)]
pub struct Measure {
    /// Always the same for each device, such as its MAC. Not its address, which can change.
    pub device: String,
    /// From 0.
    pub channel: i16,
    pub power_w: f64,
    /// Accumulated imported energy.
    pub total_wh: f64,
    pub apparent_va: Option<f64>,
    pub voltage: Option<f64>,
}

impl Measure {
    /// What Wattmarea accepts. A single wrong one would make it refuse the whole batch.
    pub fn valid(&self) -> bool {
        let sane = |v: f64| v.abs() <= 1e7;
        !self.device.is_empty()
            && self.device.len() <= 64
            && (0..=99).contains(&self.channel)
            && sane(self.power_w)
            && (0.0..=1e12).contains(&self.total_wh)
            && self.apparent_va.is_none_or(sane)
            && self.voltage.is_none_or(sane)
    }
}

/// A device at home that can be read.
#[async_trait]
pub trait Device: Send + Sync {
    /// Every channel, read at once. Errors never carry the password.
    async fn read(&self) -> anyhow::Result<Vec<Measure>>;
}

pub fn open(config: &DeviceConfig, http: &reqwest::Client) -> anyhow::Result<Arc<dyn Device>> {
    Ok(match config.kind {
        Kind::ShellyGen1 => Arc::new(shelly_gen1::ShellyGen1::new(config, http.clone())?),
    })
}

/// Devices never redirect: following it would take the password somewhere else.
pub fn client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .timeout(Duration::from_secs(6))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()?)
}

const MAX_BODY: usize = 64 * 1024;

/// Any device on the network can answer: neither its size nor its content can be trusted.
pub(crate) async fn small_json(mut res: reqwest::Response) -> anyhow::Result<serde_json::Value> {
    let mut body = Vec::new();
    while let Some(part) = res.chunk().await.map_err(|e| e.without_url())? {
        anyhow::ensure!(body.len() + part.len() <= MAX_BODY, "the answer is too large");
        body.extend_from_slice(&part);
    }
    serde_json::from_slice(&body).map_err(|_| anyhow::anyhow!("the answer is not JSON"))
}
