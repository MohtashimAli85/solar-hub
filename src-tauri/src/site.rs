use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Duration as ChronoDuration, NaiveDateTime, Utc};
use serde::Serialize;
use tokio::sync::Mutex;

use crate::automation::history::Sample;
use crate::automation::loads;
use crate::automation::solar::{self, MeasuredPv, PvPoint, PvShape};
use crate::automation::weather::{self, Forecast};

const WEATHER_REFRESH: Duration = Duration::from_secs(30 * 60);
const WEATHER_RETRY: Duration = Duration::from_secs(10 * 60);
const WEATHER_MAX_AGE: Duration = Duration::from_secs(6 * 3600);

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SolarOutlook {
    pub sunrise: Option<NaiveDateTime>,
    pub sunset: Option<NaiveDateTime>,
    pub panel_watts: Option<f64>,
    pub expected: Vec<PvPoint>,
    pub measured: Vec<MeasuredPv>,
    pub fetched_at: Option<NaiveDateTime>,
    pub location_set: bool,
}

pub fn solar_outlook(
    forecast: Option<&Forecast>,
    panel_watts: Option<f64>,
    measured: Vec<MeasuredPv>,
    now: NaiveDateTime,
) -> SolarOutlook {
    let today = forecast.and_then(|forecast| forecast.daily.iter().find(|day| day.date == now.date()));
    let sunrise = today.and_then(|day| day.sunrise);
    let sunset = today.and_then(|day| day.sunset);
    let panel_watts = panel_watts.filter(|watts| watts.is_finite() && *watts > 0.0);
    let expected = match (forecast, panel_watts) {
        (Some(forecast), Some(watts)) => {
            let midnight = now.date().and_hms_opt(0, 0, 0).expect("midnight");
            let shape = PvShape::learn(
                &[] as &[Sample],
                forecast,
                watts,
                loads::default_pv_ratio(),
                midnight - ChronoDuration::days(1),
                sunrise.unwrap_or(midnight + ChronoDuration::hours(6)),
                sunset.unwrap_or(midnight + ChronoDuration::hours(18)),
            );
            solar::expected_today(&shape, forecast, watts, None, now)
                .into_iter()
                .map(|point| PvPoint { at: point.at, watts: point.watts.clamp(0.0, watts) })
                .collect()
        }
        _ => Vec::new(),
    };
    SolarOutlook { sunrise, sunset, panel_watts, expected, measured, fetched_at: None, location_set: false }
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::weather::{DayWeather, HourWeather};
    use chrono::NaiveDate;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 3).unwrap()
    }

    fn clear_forecast() -> Forecast {
        let hourly = (0..24)
            .map(|hour| {
                let from_noon = (f64::from(hour) - 12.0).abs();
                let radiation = if (7..=17).contains(&hour) { (900.0 * (1.0 - from_noon / 6.0)).max(0.0) } else { 0.0 };
                HourWeather {
                    at: day().and_hms_opt(hour, 0, 0).unwrap() + ChronoDuration::hours(1),
                    temp_c: Some(20.0),
                    cloud_pct: Some(0.0),
                    radiation_w_m2: Some(radiation),
                }
            })
            .collect();
        let daily = vec![DayWeather {
            date: day(),
            radiation_kwh_m2: None,
            sunshine_h: None,
            rain_prob_pct: None,
            temp_min_c: None,
            sunrise: Some(day().and_hms_opt(7, 10, 0).unwrap()),
            sunset: Some(day().and_hms_opt(17, 20, 0).unwrap()),
        }];
        Forecast { hourly, daily }
    }

    fn now() -> NaiveDateTime {
        day().and_hms_opt(10, 0, 0).unwrap()
    }

    fn watts_at(points: &[PvPoint], hour: u32) -> f64 {
        points.iter().find(|p| p.at == day().and_hms_opt(hour, 0, 0).unwrap()).map_or(f64::NAN, |p| p.watts)
    }

    #[test]
    fn no_forecast_gives_nothing() {
        let outlook = solar_outlook(None, Some(3000.0), Vec::new(), now());
        assert!(outlook.expected.is_empty());
        assert_eq!(outlook.sunrise, None);
        assert_eq!(outlook.sunset, None);
        assert_eq!(outlook.panel_watts, Some(3000.0));
    }

    #[test]
    fn no_panel_size_gives_no_curve_but_keeps_sun_times() {
        let forecast = clear_forecast();
        for panel in [None, Some(0.0)] {
            let outlook = solar_outlook(Some(&forecast), panel, Vec::new(), now());
            assert!(outlook.expected.is_empty());
            assert_eq!(outlook.panel_watts, None);
            assert_eq!(outlook.sunrise, Some(day().and_hms_opt(7, 10, 0).unwrap()));
            assert_eq!(outlook.sunset, Some(day().and_hms_opt(17, 20, 0).unwrap()));
        }
    }

    #[test]
    fn clear_sky_curve_is_dark_at_night_and_bounded_by_the_panels() {
        let forecast = clear_forecast();
        let outlook = solar_outlook(Some(&forecast), Some(3000.0), Vec::new(), now());
        assert!(!outlook.expected.is_empty());
        assert_eq!(watts_at(&outlook.expected, 2), 0.0);
        assert_eq!(watts_at(&outlook.expected, 22), 0.0);
        let noon = watts_at(&outlook.expected, 12);
        assert!(noon > 1500.0, "noon was {noon}");
        assert!(outlook.expected.iter().all(|p| (0.0..=3000.0).contains(&p.watts)));
        let peak = outlook.expected.iter().max_by(|a, b| a.watts.total_cmp(&b.watts)).unwrap();
        assert!((11..=13).contains(&chrono::Timelike::hour(&peak.at)));
    }

    #[test]
    fn measured_points_pass_through_unheld() {
        let measured = vec![MeasuredPv { at: day().and_hms_opt(9, 0, 0).unwrap(), watts: 800.0, held_back: false }];
        let outlook = solar_outlook(None, None, measured.clone(), now());
        assert_eq!(outlook.measured, measured);
    }
}
