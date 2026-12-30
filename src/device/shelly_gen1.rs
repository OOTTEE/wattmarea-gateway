//! First-generation Shelly, such as the Shelly EM: `GET /status` with HTTP Basic.

use anyhow::{Context, bail, ensure};
use async_trait::async_trait;
use reqwest::StatusCode;
use serde_json::Value;
use url::Url;

use super::{Device, Measure, small_json};
use crate::config::{DeviceConfig, Secret, device_url};

pub struct ShellyGen1 {
    http: reqwest::Client,
    status: Url,
    user: String,
    password: Secret,
}

impl ShellyGen1 {
    pub fn new(c: &DeviceConfig, http: reqwest::Client) -> anyhow::Result<Self> {
        let status = device_url(&c.address)?.join("status")?;
        Ok(Self { http, status, user: c.user.clone(), password: c.password.clone() })
    }
}

#[async_trait]
impl Device for ShellyGen1 {
    async fn read(&self) -> anyhow::Result<Vec<Measure>> {
        let mut req = self.http.get(self.status.clone());
        let login = !self.password.reveal().is_empty();
        if login {
            req = req.basic_auth(&self.user, Some(self.password.reveal()));
        }
        let res = req.send().await.map_err(|e| {
            if e.is_timeout() {
                anyhow::anyhow!("it takes too long to answer")
            } else {
                anyhow::anyhow!("it does not answer")
            }
        })?;
        match res.status() {
            StatusCode::OK => {}
            StatusCode::UNAUTHORIZED if login => bail!("it does not accept that user and password"),
            StatusCode::UNAUTHORIZED => bail!("it asks for a user and a password"),
            StatusCode::NOT_FOUND => bail!("it is not a first-generation Shelly"),
            s => bail!("it answered {}", s.as_u16()),
        }
        parse(&small_json(res).await?)
    }
}

/// `emeters` in energy meters, in Wh; `meters` in relays and plugs, in watt-minutes.
fn parse(status: &Value) -> anyhow::Result<Vec<Measure>> {
    let mac = status["mac"].as_str().context("it is not a Shelly")?.to_ascii_lowercase();
    ensure!(mac.len() == 12 && mac.bytes().all(|b| b.is_ascii_hexdigit()), "it is not a Shelly");
    let (list, unit) = match status["emeters"].as_array() {
        Some(list) => (list, 1.0),
        None => (status["meters"].as_array().context("it does not measure")?, 1.0 / 60.0),
    };
    let measures: Vec<_> = list
        .iter()
        .enumerate()
        // It says so itself when it has just started or a clamp fails.
        .filter(|(_, m)| m["is_valid"] != false)
        .filter_map(|(i, m)| {
            let power_w = m["power"].as_f64()?;
            Some(Measure {
                device: mac.clone(),
                channel: i.try_into().ok()?,
                power_w,
                total_wh: m["total"].as_f64()? * unit,
                apparent_va: m["reactive"].as_f64().map(|q| power_w.hypot(q)),
                voltage: m["voltage"].as_f64(),
            })
        })
        .filter(Measure::valid)
        .collect();
    ensure!(!measures.is_empty(), "it has no measurements");
    Ok(measures)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{basic_auth, path},
    };

    use super::*;
    use crate::{config::Kind, device};

    fn shelly(server: &MockServer, password: &str) -> ShellyGen1 {
        let config = DeviceConfig {
            kind: Kind::ShellyGen1,
            address: server.address().to_string(),
            user: "admin".into(),
            password: password.into(),
        };
        ShellyGen1::new(&config, device::client().unwrap()).unwrap()
    }

    fn em() -> Value {
        json!({"mac": "AABBCCDDEEFF", "emeters": [
            {"power": 30.0, "reactive": -40.0, "voltage": 229.0, "is_valid": true, "total": 1000.5},
            {"power": 5.0, "is_valid": false, "total": 7.0},
        ]})
    }

    #[tokio::test]
    async fn reads_with_basic_auth() {
        let server = MockServer::start().await;
        Mock::given(path("/status"))
            .and(basic_auth("admin", "hunter2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(em()))
            .mount(&server)
            .await;
        Mock::given(path("/status"))
            .respond_with(ResponseTemplate::new(401))
            .with_priority(9)
            .mount(&server)
            .await;
        let list = shelly(&server, "hunter2").read().await.unwrap();
        let expected = Measure {
            device: "aabbccddeeff".into(),
            channel: 0,
            power_w: 30.0,
            total_wh: 1000.5,
            apparent_va: Some(50.0),
            voltage: Some(229.0),
        };
        assert_eq!(list, [expected], "a clamp that isn't valid is left out");
        for (password, says) in [("wrong-one", "does not accept"), ("", "asks for")] {
            let e = format!("{:#}", shelly(&server, password).read().await.unwrap_err());
            assert!(e.contains(says) && !e.contains("wrong-one"), "{e}");
        }
    }

    #[tokio::test]
    async fn without_a_password_none_is_sent() {
        let server = MockServer::start().await;
        Mock::given(path("/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(em()))
            .mount(&server)
            .await;
        shelly(&server, "").read().await.unwrap();
        assert!(!server.received_requests().await.unwrap()[0].headers.contains_key("authorization"));
    }

    #[tokio::test]
    async fn a_redirect_does_not_take_the_password_away() {
        let (server, other) = (MockServer::start().await, MockServer::start().await);
        let to = format!("{}/status", other.uri());
        Mock::given(path("/status"))
            .respond_with(ResponseTemplate::new(302).insert_header("location", to.as_str()))
            .mount(&server)
            .await;
        assert!(shelly(&server, "hunter2").read().await.is_err());
        assert!(other.received_requests().await.unwrap().is_empty());
    }

    #[test]
    fn relays_count_in_watt_minutes() {
        let v = json!({"mac": "AABBCCDDEEFF", "meters": [{"power": 60.0, "total": 120}]});
        assert_eq!(parse(&v).unwrap()[0].total_wh, 2.0);
    }

    #[test]
    fn whatever_is_not_a_meter_is_an_error() {
        for v in [
            json!({}),
            json!({"mac": "x", "meters": []}),
            json!({"mac": "AABBCCDDEEFF"}),
            json!({"mac": "AABBCCDDEEFF", "meters": [{"power": 0}]}),
            json!({"mac": "AABBCCDDEEFF", "emeters": [{"power": 1e9, "total": 1}]}),
            json!({"mac": "AABBCCDDEEFF", "emeters": [{"power": 1, "total": -1}]}),
        ] {
            assert!(parse(&v).is_err(), "{v}");
        }
    }
}
