pub mod alerts;
pub mod bms_check;
pub mod client;
pub mod commands;
pub mod crypto;
pub mod local;
pub mod sources;
pub mod types;
pub mod watchpower;
pub mod watchpower_loads;
pub mod watchpower_history;

use std::sync::Arc;

use client::SolarClient;

#[derive(Clone)]
pub struct InverterState {
    client: Arc<SolarClient>,
}

impl InverterState {
    pub fn new(client: SolarClient) -> Self {
        Self {
            client: Arc::new(client),
        }
    }

    pub fn solar_client(&self) -> SolarClient {
        self.client.as_ref().clone()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum InverterError {
    #[error("credentials not configured: {0}")]
    Config(String),
    #[error("crypto error: {0}")]
    Crypto(String),
    #[error("solar API error: {0}")]
    Api(String),
    #[error("solar auth error: {0}")]
    Auth(String),
    #[error("{}", network_message(.0))]
    Http(#[from] reqwest::Error),
    #[error("invalid time zone: {0}")]
    TimeZone(String),
}

fn network_message(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "The inverter cloud took too long to answer. Check the internet connection and try again.".into()
    } else if let Some(status) = error.status() {
        format!("The inverter cloud answered with an error ({}). Try again in a few minutes.", status.as_u16())
    } else if error.is_decode() || error.is_body() {
        "The inverter cloud sent a reply Solar Hub couldn't read. Try again in a few minutes.".into()
    } else {
        "Couldn't reach the inverter cloud. Check the internet connection and try again.".into()
    }
}