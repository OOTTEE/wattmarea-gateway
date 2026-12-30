//! Sends the readings to Wattmarea. Sending a batch twice is safe: usage comes from the counter.

use std::time::Duration;

use reqwest::StatusCode;
use serde_json::{Value, json};
use url::Url;

use crate::{
    config::Secret,
    queue::{Queue, Reading},
};

/// Wattmarea's limits: 200 readings and 32 KB per batch, and 60 batches a minute.
const BATCH: usize = 100;
/// Batches in a row when catching up.
const BURST: usize = 10;

pub struct Sender {
    http: reqwest::Client,
    ingest: Url,
    token: Secret,
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Nothing left to send, or a whole burst sent.
    Sent,
    /// What was left stays in the queue. The text says why.
    Later(String),
}

impl Sender {
    pub fn new(server: &Url, token: Secret) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            // It would take the token somewhere else.
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("wattmarea-gateway/", env!("CARGO_PKG_VERSION")))
            .build()?;
        let mut ingest = server.clone();
        ingest.set_path(&format!("{}/api/ingest", server.path().trim_end_matches('/')));
        Ok(Self { http, ingest, token })
    }

    pub async fn flush(&self, queue: &Queue) -> Outcome {
        for _ in 0..BURST {
            let batch = queue.take(BATCH);
            if batch.is_empty() {
                break;
            }
            match self.send(&batch).await {
                Ok(()) => {}
                Err(Failure::Refused(why)) => {
                    // Repeating it would block the ones behind forever.
                    tracing::error!(readings = batch.len(), why, "Wattmarea refuses these readings: dropped");
                }
                Err(Failure::Later(why)) => {
                    queue.put_back(batch);
                    return Outcome::Later(why);
                }
            }
        }
        Outcome::Sent
    }

    async fn send(&self, batch: &[Reading]) -> Result<(), Failure> {
        let later = |s: &str| Failure::Later(s.to_owned());
        let res = self
            .http
            .post(self.ingest.clone())
            .bearer_auth(self.token.reveal())
            .json(&json!({ "readings": batch }))
            .send()
            .await
            .map_err(|e| {
                later(if e.is_timeout() { "it takes too long to answer" } else { "it does not answer" })
            })?;
        match res.status() {
            StatusCode::OK => {
                let v: Value = res.json().await.unwrap_or_default();
                if v["accepted"].is_null() {
                    return Err(later("that address is not Wattmarea, or it is older than 0.6.0"));
                }
                if v["rejected"].as_u64().is_some_and(|n| n > 0) {
                    tracing::warn!(rejected = %v["rejected"], "readings out of time: check this machine's clock");
                }
                Ok(())
            }
            StatusCode::UNAUTHORIZED => Err(later("the token is not valid or has been revoked")),
            StatusCode::TOO_MANY_REQUESTS => Err(later("too many batches")),
            s @ (StatusCode::BAD_REQUEST
            | StatusCode::PAYLOAD_TOO_LARGE
            | StatusCode::UNPROCESSABLE_ENTITY) => Err(Failure::Refused(s.as_u16())),
            s if s.is_redirection() => Err(later("it redirects: write the final address in server")),
            StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED => {
                Err(later("that address is not Wattmarea, or it is older than 0.6.0"))
            }
            s => Err(Failure::Later(format!("it answered {}", s.as_u16()))),
        }
    }
}

enum Failure {
    Later(String),
    Refused(u16),
}

#[cfg(test)]
mod tests {
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method, path},
    };

    use super::*;
    use crate::queue::tests::reading;

    async fn answer(server: &MockServer, status: u16, body: Value) {
        server.reset().await;
        Mock::given(method("POST"))
            .and(path("/api/ingest"))
            .and(header("authorization", "Bearer abc"))
            .respond_with(ResponseTemplate::new(status).set_body_json(body))
            .mount(server)
            .await;
    }

    #[tokio::test]
    async fn nothing_is_lost_or_reordered_after_an_outage() {
        let server = MockServer::start().await;
        let sender = Sender::new(&server.uri().parse().unwrap(), "abc".into()).unwrap();
        let queue = Queue::default();
        queue.push((0..250).map(reading));
        for status in [500, 502, 429, 401, 404, 302] {
            answer(&server, status, json!({})).await;
            assert!(matches!(sender.flush(&queue).await, Outcome::Later(_)), "{status}");
            assert_eq!(queue.len(), 250, "{status}");
        }
        answer(&server, 200, json!({"hello": 1})).await;
        assert!(matches!(sender.flush(&queue).await, Outcome::Later(_)), "another program answers");

        answer(&server, 200, json!({"accepted": 100, "rejected": 0})).await;
        assert_eq!(sender.flush(&queue).await, Outcome::Sent);
        assert!(queue.is_empty());
        let sent: Vec<Value> = server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .flat_map(|r| r.body_json::<Value>().unwrap()["readings"].as_array().unwrap().clone())
            .collect();
        let expected: Vec<_> = (0..250).map(|i| serde_json::to_value(reading(i)).unwrap()).collect();
        assert_eq!(sent, expected);
    }

    #[tokio::test]
    async fn a_refused_batch_does_not_block_the_next_ones() {
        let server = MockServer::start().await;
        let sender = Sender::new(&server.uri().parse().unwrap(), "abc".into()).unwrap();
        let queue = Queue::default();
        queue.push((0..150).map(reading));
        answer(&server, 400, json!({"error": "x"})).await;
        assert_eq!(sender.flush(&queue).await, Outcome::Sent);
        assert_eq!((queue.len(), server.received_requests().await.unwrap().len()), (0, 2));
    }

    #[test]
    fn a_full_batch_fits_in_32_kb() {
        let mut r = reading(1_767_000_000);
        (r.device, r.channel) = ("x".repeat(64), 99);
        (r.power_w, r.total_wh) = (-1234567.123456789, 123456789012.12345);
        (r.apparent_va, r.voltage) = (Some(1234567.123456789), Some(229.123456789012));
        assert!(serde_json::to_vec(&json!({"readings": vec![r; BATCH]})).unwrap().len() < 32 * 1024);
    }

    #[test]
    fn the_server_may_have_a_path() {
        let ingest = |s: &str| Sender::new(&s.parse().unwrap(), "x".into()).unwrap().ingest.to_string();
        assert_eq!(ingest("https://a.example"), "https://a.example/api/ingest");
        assert_eq!(ingest("https://a.example/luz/"), "https://a.example/luz/api/ingest");
    }
}
