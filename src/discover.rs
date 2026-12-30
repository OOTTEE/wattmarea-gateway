//! Looks for Shelly devices on the home network, without passwords.

use std::{net::Ipv4Addr, str::FromStr, time::Duration};

use anyhow::{Context, ensure};
use tokio::task::JoinSet;

use crate::device::{self, small_json};

const PARALLEL: usize = 64;
const TIMEOUT: Duration = Duration::from_secs(3);

/// A private network of 256 addresses at most: `192.168.1.0/24`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Network {
    base: u32,
    prefix: u32,
}

impl FromStr for Network {
    type Err = anyhow::Error;

    fn from_str(raw: &str) -> anyhow::Result<Self> {
        let (ip, prefix) = raw.split_once('/').context("the size is missing, as in 192.168.1.0/24")?;
        let ip: Ipv4Addr = ip.parse().context("only IPv4 networks, as in 192.168.1.0/24")?;
        let prefix: u32 = prefix.parse().context("the size is not a number")?;
        ensure!((24..=32).contains(&prefix), "the size must be between /24 and /32");
        ensure!(ip.is_private(), "it is not a private network");
        Ok(Self { base: ip.to_bits() & (u32::MAX << (32 - prefix)), prefix })
    }
}

impl Network {
    /// The addresses a device can have: without the network's own nor the broadcast one.
    fn hosts(self) -> impl Iterator<Item = Ipv4Addr> {
        let last = self.base + u32::MAX.checked_shr(self.prefix).unwrap_or(0);
        let edge = u32::from(self.prefix < 31);
        (self.base + edge..=last - edge).map(Ipv4Addr::from_bits)
    }
}

#[derive(Debug, PartialEq)]
pub struct Found {
    pub address: Ipv4Addr,
    pub model: String,
    pub needs_password: bool,
    /// How to write it in the settings. `None`: it can't be read yet.
    pub kind: Option<&'static str>,
}

pub async fn shellies(network: Network) -> anyhow::Result<Vec<Found>> {
    let http = device::client()?;
    let mut found = Vec::new();
    let mut running = JoinSet::new();
    for ip in network.hosts() {
        if running.len() >= PARALLEL
            && let Some(r) = running.join_next().await
        {
            found.extend(r?);
        }
        running.spawn(identify(http.get(format!("http://{ip}/shelly")).timeout(TIMEOUT), ip));
    }
    while let Some(r) = running.join_next().await {
        found.extend(r?);
    }
    found.sort_by_key(|f: &Found| f.address);
    Ok(found)
}

/// Every Shelly answers this without a password, whichever its generation.
async fn identify(req: reqwest::RequestBuilder, address: Ipv4Addr) -> Option<Found> {
    let res = req.send().await.ok()?;
    if res.status() != 200 {
        return None;
    }
    let v = small_json(res).await.ok()?;
    v["mac"].as_str()?;
    let second = v["gen"].as_i64().is_some_and(|g| g > 1);
    let model = if second { v["app"].as_str().or(v["model"].as_str()) } else { v["type"].as_str() }?;
    Some(Found {
        address,
        // It goes to the terminal: nothing that could change it.
        model: model.chars().filter(|c| c.is_ascii_graphic()).take(40).collect(),
        needs_password: v[if second { "auth_en" } else { "auth" }] == true,
        kind: (!second).then_some("shelly_gen1"),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

    use super::*;

    #[test]
    fn only_small_private_networks() {
        let hosts = |s: &str| s.parse::<Network>().unwrap().hosts().collect::<Vec<_>>();
        let all = hosts("192.168.1.77/24");
        assert_eq!(
            (all.len(), all[0].to_string(), all[253].to_string()),
            (254, "192.168.1.1".into(), "192.168.1.254".into())
        );
        assert_eq!(hosts("10.0.0.5/32"), [Ipv4Addr::new(10, 0, 0, 5)]);
        assert_eq!(hosts("10.0.0.4/31").len(), 2);
        assert_eq!(hosts("10.0.0.4/30").len(), 2);
        for bad in ["192.168.1.0", "192.168.0.0/16", "8.8.8.0/24", "x/24", "192.168.1.0/33"] {
            assert!(bad.parse::<Network>().is_err(), "{bad}");
        }
    }

    #[tokio::test]
    async fn both_generations_are_recognized() {
        let ask = async |body: serde_json::Value| {
            let server = MockServer::start().await;
            Mock::given(path("/shelly"))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .mount(&server)
                .await;
            let req = device::client().unwrap().get(format!("{}/shelly", server.uri()));
            identify(req, Ipv4Addr::LOCALHOST).await.map(|f| (f.model, f.needs_password, f.kind))
        };
        let first = json!({"type": "SHEM", "mac": "AABBCCDDEEFF", "auth": true});
        assert_eq!(ask(first).await, Some(("SHEM".into(), true, Some("shelly_gen1"))));
        let second = json!({"app": "Pro\u{1b}[2JEM", "mac": "AABBCCDDEEFF", "gen": 2, "auth_en": false});
        assert_eq!(ask(second).await, Some(("Pro[2JEM".into(), false, None)));
        assert_eq!(ask(json!({"hello": 1})).await, None);
    }
}
