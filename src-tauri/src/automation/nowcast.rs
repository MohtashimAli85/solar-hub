use std::ops::Range;

use chrono::{Duration, NaiveDate, NaiveDateTime, Timelike};
use serde::Serialize;

use crate::automation::history::{ForecastDay, Sample};
use crate::automation::solar::{self, PvPoint, PvShape, BRIGHT_FADE_MINUTES, DARK_FADE_MINUTES};
use crate::automation::weather::{Forecast, HourWeather};

pub const PRIOR_WH: f64 = 250.0;
pub const MIN_EVIDENCE_SAMPLES: usize = 3;
pub const MIN_EVIDENCE_W: f64 = 50.0;
pub const FACTOR_RANGE: (f64, f64) = (0.05, 1.2);
pub const DARK_DAY_FADE_MINUTES: f64 = 720.0;
pub const HISTORY_DAYS: i64 = 7;
pub const MIN_DAY_FORECAST_WH: f64 = 300.0;
pub const NOTE_BELOW: f64 = 0.85;
pub const NOTE_ABOVE: f64 = 1.15;
const MAX_SAMPLE_GAP_SECONDS: i64 = 15 * 60;

pub const FOG_WINDOW_START_HOUR: i64 = 21;
pub const FOG_WINDOW_END_HOUR: u32 = 10;
pub const FOG_DENSE_VISIBILITY_M: f64 = 1000.0;
pub const FOG_LIGHT_VISIBILITY_M: f64 = 2000.0;
pub const FOG_HUMIDITY_PCT: f64 = 90.0;
pub const FOG_MIN_HOURS: usize = 3;
pub const LOW_CLOUD_PCT: f64 = 80.0;
pub const LOW_CLOUD_MIN_HOURS: usize = 4;
pub const LOW_CLOUD_SCALE: f64 = 0.8;
pub const DENSE_FOG_SCALES: [f64; 3] = [0.5, 0.7, 0.85];
pub const LIGHT_FOG_SCALES: [f64; 3] = [0.75, 0.85, 0.95];
const DAYTIME_HOURS: Range<u32> = 8..17;
const MORNING_END_HOUR: u32 = 12;
const MIDDAY_END_HOUR: u32 = 15;

pub const PERSISTENCE_BELOW: f64 = 0.3;
pub const PERSISTENCE_TRUST: f64 = 0.5;
pub const SIMILAR_DAY_RANGE: (f64, f64) = (0.6, 1.6);
pub const BIAS_MIN_DAYS: usize = 3;
pub const BIAS_DEADBAND: f64 = 0.9;
pub const BIAS_WEIGHT: f64 = 0.5;
pub const BIAS_FLOOR: f64 = 0.7;
pub const TOMORROW_MIN_SCALE: f64 = 0.3;
const REDUCED_BELOW: f64 = 0.95;
const LOW_BELOW: f64 = 0.6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fog {
    Clear,
    Light,
    Dense,
    LowCloud,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Today {
    pub factor: f64,
    pub day_factor: Option<f64>,
    pub live_factor: Option<f64>,
    pub raw_ratio: Option<f64>,
    pub forecast_wh: f64,
    pub actual_wh: f64,
    pub fade_minutes: f64,
}

impl Today {
    fn scale_at(&self, at: NaiveDateTime, now: NaiveDateTime) -> f64 {
        let ahead = (at - now).num_minutes() as f64;
        1.0 + (self.factor - 1.0) * (-ahead / self.fade_minutes).exp()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tomorrow {
    pub date: NaiveDate,
    pub fog: Fog,
    pub fog_note: Option<String>,
    pub yesterday_ratio: Option<f64>,
    pub persistence_scale: f64,
    pub recent_bias: Option<f64>,
    pub bias_scale: f64,
    pub scale: f64,
    pub reason: Option<String>,
}

impl Tomorrow {
    fn hour_scale(&self, at: NaiveDateTime) -> f64 {
        let band = if at.hour() < MORNING_END_HOUR {
            0
        } else if at.hour() < MIDDAY_END_HOUR {
            1
        } else {
            2
        };
        let fog = match self.fog {
            Fog::Dense => DENSE_FOG_SCALES[band],
            Fog::Light => LIGHT_FOG_SCALES[band],
            Fog::LowCloud => LOW_CLOUD_SCALE,
            Fog::Clear => 1.0,
        };
        let scale = fog * self.persistence_scale * self.bias_scale;
        if scale < 1.0 {
            scale.max(TOMORROW_MIN_SCALE)
        } else {
            scale
        }
    }

    pub fn confidence(&self) -> &'static str {
        if self.scale >= REDUCED_BELOW {
            "normal"
        } else if self.scale >= LOW_BELOW {
            "reduced"
        } else {
            "low"
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reality {
    pub days: Vec<ForecastDay>,
    pub today: Option<Today>,
    pub tomorrow: Option<Tomorrow>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ForecastCheck {
    pub today_note: Option<String>,
    pub today_factor_pct: Option<f64>,
    pub raw_today_pv: Vec<PvPoint>,
    pub next_day_scale_pct: Option<f64>,
    pub confidence: String,
    pub reason: Option<String>,
}

pub struct Input<'a> {
    pub shape: &'a PvShape,
    pub forecast: &'a Forecast,
    pub samples: &'a [Sample],
    pub pv_array_watts: f64,
    pub now: NaiveDateTime,
    pub next_solar_day: NaiveDate,
    pub live_factor: Option<f64>,
    pub saved: &'a [ForecastDay],
}

struct Evidence {
    day: ForecastDay,
    samples: usize,
}

fn evidence(input: &Input<'_>, cap: f64, date: NaiveDate) -> Option<Evidence> {
    let (mut forecast_wh, mut actual_wh, mut samples) = (0.0, 0.0, 0);
    let mut previous: Option<NaiveDateTime> = None;
    for sample in input.samples.iter().filter(|s| s.at.date() == date && s.at <= input.now) {
        let gap = previous.map_or(0, |at| (sample.at - at).num_seconds().clamp(0, MAX_SAMPLE_GAP_SECONDS));
        previous = Some(sample.at);
        let Some(pv) = sample.pv_w else { continue };
        if !solar::runs_free(sample, cap) {
            continue;
        }
        let Some(expected) = input
            .shape
            .watts(input.forecast, input.pv_array_watts, sample.at)
            .filter(|watts| *watts >= MIN_EVIDENCE_W)
        else {
            continue;
        };
        let hours = gap as f64 / 3600.0;
        forecast_wh += expected * hours;
        actual_wh += pv * hours;
        samples += 1;
    }
    (samples > 0).then_some(Evidence { day: ForecastDay { date, forecast_wh, actual_wh }, samples })
}

fn today_factor(evidence: Option<&Evidence>, live: Option<f64>) -> Option<Today> {
    let day_factor = evidence
        .filter(|e| e.samples >= MIN_EVIDENCE_SAMPLES)
        .map(|e| ((e.day.actual_wh + PRIOR_WH) / (e.day.forecast_wh + PRIOR_WH)).clamp(FACTOR_RANGE.0, FACTOR_RANGE.1));
    let factor = match (day_factor, live) {
        (Some(day), Some(live)) => (day + live) / 2.0,
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => return None,
    }
    .clamp(FACTOR_RANGE.0, FACTOR_RANGE.1);
    let fade_minutes = if factor >= 1.0 {
        BRIGHT_FADE_MINUTES
    } else if day_factor.is_some_and(|day| day < 1.0) {
        DARK_DAY_FADE_MINUTES
    } else {
        DARK_FADE_MINUTES
    };
    Some(Today {
        factor,
        day_factor,
        live_factor: live,
        raw_ratio: evidence.and_then(|e| e.day.ratio()),
        forecast_wh: evidence.map_or(0.0, |e| e.day.forecast_wh),
        actual_wh: evidence.map_or(0.0, |e| e.day.actual_wh),
        fade_minutes,
    })
}

fn distance(metres: f64) -> String {
    if metres < 1000.0 {
        format!("{} m", (metres / 10.0).round() * 10.0)
    } else {
        format!("{:.1} km", metres / 1000.0)
    }
}

pub fn fog_check(forecast: &Forecast, date: NaiveDate) -> (Fog, Option<String>) {
    let Some(midnight) = date.and_hms_opt(0, 0, 0) else { return (Fog::Clear, None) };
    let start = midnight - Duration::hours(24 - FOG_WINDOW_START_HOUR);
    let end = midnight + Duration::hours(i64::from(FOG_WINDOW_END_HOUR));
    let window: Vec<_> = forecast.sky.iter().filter(|h| h.at >= start && h.at <= end).collect();
    let foggy = |limit: f64| {
        window
            .iter()
            .filter(|h| h.visibility_m.is_some_and(|v| v < limit) && h.humidity_pct.is_some_and(|rh| rh >= FOG_HUMIDITY_PCT))
            .count()
    };
    let lowest = window.iter().filter_map(|h| h.visibility_m).reduce(f64::min);
    let humid = window.iter().filter_map(|h| h.humidity_pct).reduce(f64::max);
    let detail = |what: &str| {
        let seen = match (lowest, humid) {
            (Some(vis), Some(rh)) => format!(" (visibility down to {}, humidity up to {rh:.0}%)", distance(vis)),
            _ => String::new(),
        };
        format!("{what}{seen}")
    };
    if foggy(FOG_DENSE_VISIBILITY_M) >= FOG_MIN_HOURS {
        return (Fog::Dense, Some(detail("Dense fog is forecast overnight and into the morning")));
    }
    if foggy(FOG_LIGHT_VISIBILITY_M) >= FOG_MIN_HOURS {
        return (Fog::Light, Some(detail("Mist is forecast overnight and into the morning")));
    }
    let low_cloud = forecast
        .sky
        .iter()
        .filter(|h| h.at.date() == date && DAYTIME_HOURS.contains(&h.at.hour()))
        .filter(|h| h.cloud_low_pct.is_some_and(|c| c >= LOW_CLOUD_PCT))
        .count();
    if low_cloud >= LOW_CLOUD_MIN_HOURS {
        return (Fog::LowCloud, Some("Low cloud is forecast for much of the day".into()));
    }
    (Fog::Clear, None)
}

fn pct(ratio: f64) -> f64 {
    (ratio * 100.0).round()
}

fn about_pct(ratio: f64) -> f64 {
    ((ratio * 100.0 / 5.0).round() * 5.0).max(5.0)
}

fn day_sum(hourly: &[HourWeather], date: NaiveDate, scale: impl Fn(NaiveDateTime) -> f64) -> f64 {
    hourly
        .iter()
        .filter(|h| (h.at - Duration::minutes(30)).date() == date)
        .filter_map(|h| h.radiation_w_m2.map(|r| r * scale(h.at - Duration::minutes(30))))
        .sum()
}

fn tomorrow(input: &Input<'_>, derived: &[ForecastDay], today: Option<&Today>) -> Tomorrow {
    let date = input.next_solar_day;
    let (fog, fog_note) = fog_check(input.forecast, date);
    let eve = date - Duration::days(1);
    let known = |day: &&ForecastDay| day.forecast_wh >= MIN_DAY_FORECAST_WH;
    let yesterday_ratio = derived
        .iter()
        .chain(input.saved)
        .filter(known)
        .filter(|day| day.date == eve)
        .find_map(ForecastDay::ratio);
    let radiation = |day: NaiveDate| input.forecast.day(day).and_then(|d| d.radiation_kwh_m2).filter(|r| *r > 0.0);
    let similar = fog != Fog::Clear
        || radiation(date)
            .zip(radiation(eve))
            .is_some_and(|(next, last)| (SIMILAR_DAY_RANGE.0..=SIMILAR_DAY_RANGE.1).contains(&(next / last)));
    let persistence_scale = match yesterday_ratio {
        Some(ratio) if ratio < PERSISTENCE_BELOW && similar => 1.0 - PERSISTENCE_TRUST * (1.0 - ratio),
        _ => 1.0,
    };

    let mut recent: Vec<&ForecastDay> = derived.iter().chain(input.saved.iter().filter(|s| !derived.iter().any(|d| d.date == s.date))).collect();
    recent.retain(|day| day.date < date && day.date >= date - Duration::days(HISTORY_DAYS) && day.forecast_wh >= MIN_DAY_FORECAST_WH);
    let recent_bias = (recent.len() >= BIAS_MIN_DAYS).then(|| {
        recent.iter().map(|day| day.actual_wh).sum::<f64>() / recent.iter().map(|day| day.forecast_wh).sum::<f64>()
    });
    let bias_scale = recent_bias.map_or(1.0, |bias| (1.0 - BIAS_WEIGHT * (BIAS_DEADBAND - bias).max(0.0)).max(BIAS_FLOOR));

    let mut result = Tomorrow {
        date,
        fog,
        fog_note,
        yesterday_ratio,
        persistence_scale,
        recent_bias,
        bias_scale,
        scale: 1.0,
        reason: None,
    };
    let applies = date != input.now.date() || today.is_none();
    let raw = day_sum(&input.forecast.hourly, date, |_| 1.0);
    if applies && raw > 0.0 {
        result.scale = day_sum(&input.forecast.hourly, date, |at| result.hour_scale(at)) / raw;
    }
    if applies && result.scale < 0.99 {
        let mut parts: Vec<String> = result.fog_note.iter().cloned().collect();
        if persistence_scale < 1.0 {
            let when = if eve == input.now.date() { "Today" } else { "Yesterday" };
            parts.push(format!(
                "{when} the panels made about {}% of the forecast and the coming day looks similar",
                about_pct(yesterday_ratio.unwrap_or(0.0))
            ));
        }
        if bias_scale < 1.0 {
            parts.push(format!("over the last days the panels gave about {}% of the forecast", pct(recent_bias.unwrap_or(1.0))));
        }
        let first = parts.remove(0);
        let rest: String = parts.iter().map(|p| format!("; {p}")).collect();
        result.reason = Some(format!("{first}{rest}. The coming day's sun is scaled to {}%.", pct(result.scale)));
    } else if !applies {
        result.scale = 1.0;
    }
    result
}

pub fn assess(input: &Input<'_>) -> Reality {
    if input.pv_array_watts <= 0.0 {
        return Reality::default();
    }
    let cap = solar::charge_cap(input.samples);
    let today_date = input.now.date();
    let found: Vec<Evidence> = (0..HISTORY_DAYS)
        .rev()
        .filter_map(|back| evidence(input, cap, today_date - Duration::days(back)))
        .collect();
    let today_evidence = found.iter().find(|e| e.day.date == today_date);
    let today = today_factor(today_evidence, input.live_factor);
    let days: Vec<ForecastDay> = found.into_iter().map(|e| e.day).collect();
    let tomorrow = tomorrow(input, &days, today.as_ref());
    Reality { days, today, tomorrow: Some(tomorrow) }
}

pub fn adjust(forecast: &Forecast, reality: &Reality, now: NaiveDateTime) -> Forecast {
    let mut out = forecast.clone();
    let today = now.date();
    let scale_of = |mid: NaiveDateTime| {
        let mut scale = 1.0;
        if mid.date() == today {
            if let Some(factor) = &reality.today {
                scale *= factor.scale_at(mid, now);
            }
        }
        if let Some(next) = reality.tomorrow.as_ref().filter(|t| t.date == mid.date() && (t.date != today || reality.today.is_none())) {
            scale *= next.hour_scale(mid);
        }
        scale
    };
    for hour in out.hourly.iter_mut() {
        let mid = hour.at - Duration::minutes(30);
        if mid <= now {
            continue;
        }
        if let Some(radiation) = hour.radiation_w_m2 {
            hour.radiation_w_m2 = Some(radiation * scale_of(mid));
        }
    }
    for day in out.daily.iter_mut() {
        let before = day_sum(&forecast.hourly, day.date, |_| 1.0);
        let after = day_sum(&out.hourly, day.date, |_| 1.0);
        if before > 0.0 && (after / before - 1.0).abs() > 1e-9 {
            day.radiation_kwh_m2 = day.radiation_kwh_m2.map(|kwh| kwh * after / before);
        }
    }
    out
}

impl Reality {
    pub fn check(&self, raw_today_pv: Vec<PvPoint>) -> ForecastCheck {
        let today = self.today.as_ref();
        let note = today.and_then(|today| {
            if today.factor >= NOTE_BELOW && today.factor <= NOTE_ABOVE {
                return None;
            }
            let direction = if today.factor < 1.0 { "down" } else { "up" };
            Some(match (today.day_factor, today.raw_ratio) {
                (Some(_), Some(ratio)) => {
                    format!("Panels made about {}% of the forecast so far today, so the rest of today is scaled {direction}.", about_pct(ratio))
                }
                _ => format!("Panels are running at about {}% of the forecast right now, so the next hours are scaled {direction}.", about_pct(today.factor)),
            })
        });
        let tomorrow = self.tomorrow.as_ref();
        ForecastCheck {
            raw_today_pv: if note.is_some() { raw_today_pv } else { Vec::new() },
            today_factor_pct: today.map(|t| pct(t.factor)),
            today_note: note,
            next_day_scale_pct: tomorrow.map(|t| pct(t.scale)),
            confidence: tomorrow.map_or("normal", Tomorrow::confidence).to_string(),
            reason: tomorrow.and_then(|t| t.reason.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::weather::{DayWeather, HourWeather, SkyHour};

    fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap().and_hms_opt(hour, minute, 0).unwrap()
    }

    fn bell(hour: u32) -> f64 {
        let mid = f64::from(hour) - 0.5;
        1400.0 / 3.0 * ((mid - 7.1) / 10.2 * std::f64::consts::PI).sin().max(0.0)
    }

    fn forecast() -> Forecast {
        let mut hourly = Vec::new();
        let mut daily = Vec::new();
        for day in 1..=11 {
            let mut sum = 0.0;
            for hour in 0..24u32 {
                let radiation = bell(hour);
                sum += radiation;
                hourly.push(HourWeather { at: at(day, hour, 0) + Duration::hours(1), temp_c: None, cloud_pct: None, radiation_w_m2: Some(radiation) });
            }
            daily.push(DayWeather {
                date: at(day, 0, 0).date(),
                radiation_kwh_m2: Some(sum / 1000.0),
                sunshine_h: None,
                rain_prob_pct: None,
                temp_min_c: None,
                sunrise: None,
                sunset: None,
            });
        }
        Forecast { hourly, daily, sky: Vec::new() }
    }

    fn shape(forecast: &Forecast) -> PvShape {
        PvShape::learn(&[], forecast, 3000.0, 1.0, at(1, 0, 0), at(10, 7, 0), at(10, 17, 20))
    }

    fn sample(when: NaiveDateTime, pv: f64, soc: f64) -> Sample {
        Sample {
            at: when,
            soc: Some(soc),
            load_w: Some(300.0),
            pv_w: Some(pv),
            battery_a: Some(5.0),
            battery_v: Some(25.5),
            grid_on: Some(true),
            grid_basis: String::new(),
            mode: None,
            source: String::new(),
        }
    }

    fn day_samples(day: u32, from: (u32, u32), to: (u32, u32), share: f64, soc: f64) -> Vec<Sample> {
        let forecast = forecast();
        let shape = shape(&forecast);
        let mut out = Vec::new();
        let mut t = at(day, from.0, from.1);
        while t <= at(day, to.0, to.1) {
            let expected = shape.watts(&forecast, 3000.0, t).unwrap_or(0.0);
            out.push(sample(t, expected * share, soc));
            t += Duration::minutes(5);
        }
        out
    }

    fn input<'a>(shape: &'a PvShape, forecast: &'a Forecast, samples: &'a [Sample], now: NaiveDateTime, live: Option<f64>) -> Input<'a> {
        Input {
            shape,
            forecast,
            samples,
            pv_array_watts: 3000.0,
            now,
            next_solar_day: now.date().succ_opt().unwrap(),
            live_factor: live,
            saved: &[],
        }
    }

    fn dark_day() -> Vec<Sample> {
        day_samples(10, (7, 30), (17, 20), 0.1, 25.0)
    }

    fn factor_at(samples: &[Sample], now: NaiveDateTime) -> Today {
        let forecast = forecast();
        let shape = shape(&forecast);
        let seen: Vec<Sample> = samples.iter().filter(|s| s.at <= now).cloned().collect();
        assess(&input(&shape, &forecast, &seen, now, None)).today.unwrap()
    }

    #[test]
    fn a_dark_day_pulls_todays_factor_far_below_one() {
        let samples = dark_day();
        let eleven = factor_at(&samples, at(10, 11, 0));
        let one = factor_at(&samples, at(10, 13, 0));
        let five = factor_at(&samples, at(10, 17, 0));
        println!("FACTORS 11:00={:.3} 13:00={:.3} 17:00={:.3}", eleven.factor, one.factor, five.factor);
        assert!(eleven.factor < 0.35 && eleven.factor > 0.1, "{}", eleven.factor);
        assert!(one.factor < 0.2, "{}", one.factor);
        assert!(five.factor < 0.15 && five.factor > 0.1, "{}", five.factor);
        assert!((one.raw_ratio.unwrap() - 0.1).abs() < 0.01);
    }

    #[test]
    fn the_rest_of_today_is_scaled_down_and_the_past_is_not() {
        let forecast = forecast();
        let shape = shape(&forecast);
        let samples: Vec<Sample> = dark_day().into_iter().filter(|s| s.at <= at(10, 13, 0)).collect();
        let reality = assess(&input(&shape, &forecast, &samples, at(10, 13, 0), None));
        let adjusted = adjust(&forecast, &reality, at(10, 13, 0));
        assert_eq!(adjusted.radiation_during(at(10, 12, 30)), forecast.radiation_during(at(10, 12, 30)));
        let later = adjusted.radiation_during(at(10, 15, 30)).unwrap() / forecast.radiation_during(at(10, 15, 30)).unwrap();
        assert!(later < 0.45, "{later}");
        let day = adjusted.day(at(10, 0, 0).date()).unwrap().radiation_kwh_m2.unwrap();
        assert!(day < forecast.day(at(10, 0, 0).date()).unwrap().radiation_kwh_m2.unwrap());
    }

    #[test]
    fn held_back_hours_do_not_count() {
        let forecast = forecast();
        let shape = shape(&forecast);
        let full = day_samples(10, (7, 30), (13, 0), 0.1, 100.0);
        assert!(assess(&input(&shape, &forecast, &full, at(10, 13, 0), None)).today.is_none());
        let mut mixed = day_samples(10, (7, 30), (10, 0), 1.0, 40.0);
        mixed.extend(day_samples(10, (10, 5), (13, 0), 0.1, 100.0));
        let today = assess(&input(&shape, &forecast, &mixed, at(10, 13, 0), None)).today.unwrap();
        assert!(today.factor > 0.9, "{}", today.factor);
    }

    #[test]
    fn little_evidence_early_in_the_morning_keeps_the_factor_near_one() {
        let samples = day_samples(10, (7, 30), (8, 30), 0.1, 25.0);
        let today = factor_at(&samples, at(10, 8, 30));
        assert!(today.factor > 0.75, "{}", today.factor);
        let forecast = forecast();
        let shape = shape(&forecast);
        let dawn = day_samples(10, (7, 30), (7, 40), 0.1, 25.0);
        assert!(assess(&input(&shape, &forecast, &dawn, at(10, 7, 40), None)).today.is_none());
    }

    fn with_sky(mut forecast: Forecast, visibility: f64, humidity: f64, low_cloud: f64) -> Forecast {
        for day in 10..=11 {
            for hour in 0..24u32 {
                forecast.sky.push(SkyHour {
                    at: at(day, hour, 0),
                    cloud_low_pct: Some(if (8..17).contains(&hour) { low_cloud } else { 0.0 }),
                    visibility_m: Some(visibility),
                    humidity_pct: Some(humidity),
                    direct_w_m2: None,
                    diffuse_w_m2: None,
                });
            }
        }
        forecast
    }

    fn tomorrow_of(forecast: &Forecast, samples: &[Sample]) -> Tomorrow {
        let shape = shape(forecast);
        assess(&input(&shape, forecast, samples, at(10, 21, 0), None)).tomorrow.unwrap()
    }

    #[test]
    fn dense_fog_overnight_trims_tomorrows_morning_and_midday_sun() {
        let foggy = with_sky(forecast(), 400.0, 98.0, 0.0);
        let tomorrow = tomorrow_of(&foggy, &[]);
        assert_eq!(tomorrow.fog, Fog::Dense);
        assert!(tomorrow.scale < 0.8 && tomorrow.scale > 0.5, "{}", tomorrow.scale);
        assert_eq!(tomorrow.confidence(), "reduced");
        assert!(tomorrow.reason.as_deref().unwrap().contains("Dense fog"));
        let shape = shape(&foggy);
        let reality = assess(&input(&shape, &foggy, &[], at(10, 21, 0), None));
        let adjusted = adjust(&foggy, &reality, at(10, 21, 0));
        let morning = adjusted.radiation_during(at(11, 10, 30)).unwrap() / foggy.radiation_during(at(11, 10, 30)).unwrap();
        let afternoon = adjusted.radiation_during(at(11, 16, 30)).unwrap() / foggy.radiation_during(at(11, 16, 30)).unwrap();
        assert!((morning - 0.5).abs() < 1e-9 && (afternoon - 0.85).abs() < 1e-9);
        assert!(adjusted.day(at(11, 0, 0).date()).unwrap().radiation_kwh_m2 < foggy.day(at(11, 0, 0).date()).unwrap().radiation_kwh_m2);
    }

    #[test]
    fn a_clear_night_or_a_short_mist_does_not_trigger_the_haircut() {
        let clear = with_sky(forecast(), 20000.0, 55.0, 0.0);
        let tomorrow = tomorrow_of(&clear, &[]);
        assert_eq!((tomorrow.fog, tomorrow.scale), (Fog::Clear, 1.0));
        assert_eq!(tomorrow.confidence(), "normal");
        assert!(tomorrow.reason.is_none());
        let mut brief = with_sky(forecast(), 20000.0, 70.0, 0.0);
        for hour in brief.sky.iter_mut().filter(|h| h.at.date() == at(11, 0, 0).date() && h.at.hour() < 2) {
            hour.visibility_m = Some(300.0);
            hour.humidity_pct = Some(99.0);
        }
        assert_eq!(tomorrow_of(&brief, &[]).fog, Fog::Clear);
        let dry_haze = with_sky(forecast(), 800.0, 60.0, 0.0);
        assert_eq!(tomorrow_of(&dry_haze, &[]).fog, Fog::Clear);
    }

    #[test]
    fn low_cloud_all_day_trims_a_little() {
        let grey = with_sky(forecast(), 20000.0, 70.0, 90.0);
        let tomorrow = tomorrow_of(&grey, &[]);
        assert_eq!(tomorrow.fog, Fog::LowCloud);
        assert!((tomorrow.scale - LOW_CLOUD_SCALE).abs() < 1e-9);
    }

    #[test]
    fn a_very_dark_day_before_pulls_a_similar_tomorrow_down() {
        let samples = dark_day();
        let tomorrow = tomorrow_of(&forecast(), &samples);
        assert!(tomorrow.yesterday_ratio.unwrap() < 0.15);
        assert!(tomorrow.persistence_scale < 0.6 && tomorrow.persistence_scale > 0.5, "{}", tomorrow.persistence_scale);
        assert!(tomorrow.scale < 0.6);
        assert_eq!(tomorrow.confidence(), "low");
        assert!(tomorrow.reason.as_deref().unwrap().starts_with("Today the panels made about 10%"));
    }

    #[test]
    fn a_dark_day_does_not_carry_over_to_a_very_different_tomorrow() {
        let mut dim = forecast();
        for hour in dim.hourly.iter_mut().filter(|h| (h.at - Duration::minutes(30)).date() == at(10, 0, 0).date()) {
            hour.radiation_w_m2 = hour.radiation_w_m2.map(|r| r * 0.2);
        }
        dim.daily[9].radiation_kwh_m2 = dim.daily[9].radiation_kwh_m2.map(|r| r * 0.2);
        let tomorrow = tomorrow_of(&dim, &dark_day());
        assert_eq!(tomorrow.persistence_scale, 1.0);
        let fine = tomorrow_of(&forecast(), &day_samples(10, (7, 30), (17, 20), 0.8, 25.0));
        assert_eq!(fine.persistence_scale, 1.0);
    }

    #[test]
    fn a_week_of_misses_lowers_the_rolling_bias_and_a_good_week_does_not() {
        let forecast = forecast();
        let shape = shape(&forecast);
        let saved: Vec<ForecastDay> = (3..=9)
            .map(|day| ForecastDay { date: at(day, 0, 0).date(), forecast_wh: 5000.0, actual_wh: 2500.0 })
            .collect();
        let mut with = input(&shape, &forecast, &[], at(10, 21, 0), None);
        with.saved = &saved;
        let tomorrow = assess(&with).tomorrow.unwrap();
        assert!((tomorrow.recent_bias.unwrap() - 0.5).abs() < 1e-9);
        assert!((tomorrow.bias_scale - 0.8).abs() < 1e-9);
        let good: Vec<ForecastDay> = saved.iter().map(|d| ForecastDay { actual_wh: 4900.0, ..d.clone() }).collect();
        with.saved = &good;
        assert_eq!(assess(&with).tomorrow.unwrap().bias_scale, 1.0);
    }

    #[test]
    fn without_any_signal_the_forecast_is_left_exactly_as_it_was() {
        let forecast = forecast();
        let shape = shape(&forecast);
        let reality = assess(&input(&shape, &forecast, &[], at(10, 21, 0), None));
        assert_eq!(adjust(&forecast, &reality, at(10, 21, 0)), forecast);
    }

    #[test]
    fn the_check_says_plainly_when_the_day_was_corrected() {
        let forecast = forecast();
        let shape = shape(&forecast);
        let samples: Vec<Sample> = dark_day().into_iter().filter(|s| s.at <= at(10, 13, 0)).collect();
        let reality = assess(&input(&shape, &forecast, &samples, at(10, 13, 0), None));
        let raw = vec![PvPoint { at: at(10, 12, 0), watts: 1000.0 }];
        let check = reality.check(raw.clone());
        assert_eq!(
            check.today_note.as_deref(),
            Some("Panels made about 10% of the forecast so far today, so the rest of today is scaled down.")
        );
        assert_eq!(check.raw_today_pv, raw);
        let quiet = assess(&input(&shape, &forecast, &[], at(10, 13, 0), None)).check(raw);
        assert!(quiet.today_note.is_none() && quiet.raw_today_pv.is_empty());
    }
}
