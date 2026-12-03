use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use tokio::sync::Mutex;

use crate::automation::weather::{self, Forecast};

const WEATHER_REFRESH: Duration = Duration::from_secs(30 * 60);
const WEATHER_RETRY: Duration = Duration::from_secs(10 * 60);
const WEATHER_MAX_AGE: Duration = Duration::from_secs(6 * 3600);

pub fn same_place(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
}

fn age(at: DateTime<Utc>) -> Duration {
    (Utc::now() - at).to_std().unwrap_or_default()
}

struct WeatherCache {
    fetched_at: DateTime<Utc>,
    latitude: f64,
    longitude: f64,
    forecast: Forecast,
}

#[derive(Default)]
struct WeatherMemory {
    cache: Option<WeatherCache>,
    failed_at: Option<DateTime<Utc>>,
}

#[derive(Clone)]
pub struct SiteWeather {
    http: reqwest::Client,
    memory: Arc<Mutex<WeatherMemory>>,
}

impl Default for SiteWeather {
    fn default() -> Self {
        Self::new()
    }
}

impl SiteWeather {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .expect("weather http client");
        Self { http, memory: Arc::default() }
    }

    pub async fn forecast(&self, latitude: f64, longitude: f64, force: bool) -> Option<Forecast> {
        let mut memory = self.memory.lock().await;
        let fresh = !force
            && memory.cache.as_ref().is_some_and(|cache| {
                same_place((cache.latitude, cache.longitude), (latitude, longitude)) && age(cache.fetched_at) < WEATHER_REFRESH
            });
        let backing_off = !force && memory.failed_at.is_some_and(|at| age(at) < WEATHER_RETRY);
        if !fresh && !backing_off {
            match weather::fetch(&self.http, latitude, longitude).await {
                Ok(forecast) => {
                    memory.cache = Some(WeatherCache {
                        fetched_at: Utc::now(),
                        latitude,
                        longitude,
                        forecast,
                    });
                    memory.failed_at = None;
                }
                Err(error) => {
                    tracing::warn!("weather forecast unavailable: {error}");
                    memory.failed_at = Some(Utc::now());
                }
            }
        }
        memory
            .cache
            .as_ref()
            .filter(|cache| {
                same_place((cache.latitude, cache.longitude), (latitude, longitude)) && age(cache.fetched_at) < WEATHER_MAX_AGE
            })
            .map(|cache| cache.forecast.clone())
    }

    pub async fn fetched_at(&self) -> Option<DateTime<Utc>> {
        self.memory.lock().await.cache.as_ref().map(|cache| cache.fetched_at)
    }
}
