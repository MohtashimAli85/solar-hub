use std::f64::consts::PI;

use chrono::{DateTime, Duration, Local, NaiveTime, SecondsFormat, TimeZone, Utc};

use super::agent::{SunInfo, SunToday, SunTomorrow};

const DAY_MS: f64 = 86_400_000.0;
const J1970: f64 = 2_440_588.0;
const J2000: f64 = 2_451_545.0;
const J0: f64 = 0.0009;
const RAD: f64 = PI / 180.0;
const OBLIQUITY: f64 = RAD * 23.4397;
const SUNRISE_ALTITUDE: f64 = -0.833 * RAD;

const EARLY_MORNING_MINUTES: i64 = 90;

pub fn part_of_day(now: NaiveTime, sunrise: NaiveTime, sunset: NaiveTime) -> &'static str {
    let hour = |hour| NaiveTime::from_hms_opt(hour, 0, 0).unwrap_or(sunset);
    if now >= sunrise - Duration::minutes(EARLY_MORNING_MINUTES) && now < sunrise {
        "early morning"
    } else if now >= sunrise && now < hour(11) {
        "morning"
    } else if now >= hour(11) && now < hour(14) {
        "midday"
    } else if now >= hour(14) && now < sunset {
        "afternoon"
    } else if now >= sunset && now < hour(21) {
        "evening"
    } else {
        "night"
    }
}

pub fn with_part_of_day(time: String, now: NaiveTime, sunrise: NaiveTime, sunset: NaiveTime) -> String {
    let part = part_of_day(now, sunrise, sunset);
    let note = if part == "early morning" { ", not night" } else { "" };
    format!("{time} ({part}{note}; sunrise {}, sunset {})", sunrise.format("%H:%M"), sunset.format("%H:%M"))
}

fn to_days(at: DateTime<Utc>) -> f64 {
    at.timestamp_millis() as f64 / DAY_MS - 0.5 + J1970 - J2000
}

fn from_julian(julian: f64) -> Option<DateTime<Utc>> {
    Utc.timestamp_millis_opt(((julian + 0.5 - J1970) * DAY_MS).round() as i64).single()
}

fn solar_mean_anomaly(days: f64) -> f64 {
    RAD * (357.5291 + 0.985_600_28 * days)
}

fn ecliptic_longitude(anomaly: f64) -> f64 {
    let centre = RAD * (1.9148 * anomaly.sin() + 0.02 * (2.0 * anomaly).sin() + 0.0003 * (3.0 * anomaly).sin());
    anomaly + centre + RAD * 102.9372 + PI
}

fn declination(longitude: f64) -> f64 {
    (longitude.sin() * OBLIQUITY.sin()).asin()
}

fn right_ascension(longitude: f64) -> f64 {
    (longitude.sin() * OBLIQUITY.cos()).atan2(longitude.cos())
}

fn transit(days: f64, anomaly: f64, longitude: f64) -> f64 {
    J2000 + days + 0.0053 * anomaly.sin() - 0.0069 * (2.0 * longitude).sin()
}

pub fn altitude_deg(latitude: f64, longitude: f64, at: DateTime<Utc>) -> f64 {
    let (lw, phi) = (RAD * -longitude, RAD * latitude);
    let days = to_days(at);
    let l = ecliptic_longitude(solar_mean_anomaly(days));
    let hour_angle = RAD * (280.16 + 360.985_623_5 * days) - lw - right_ascension(l);
    let dec = declination(l);
    (phi.sin() * dec.sin() + phi.cos() * dec.cos() * hour_angle.cos()).asin() / RAD
}

fn rise_and_set(latitude: f64, longitude: f64, around: DateTime<Utc>) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let (lw, phi) = (RAD * -longitude, RAD * latitude);
    let days = to_days(around);
    let cycle = (days - J0 - lw / (2.0 * PI) + 0.5).floor();
    let approx = |hour_angle: f64| J0 + (hour_angle + lw) / (2.0 * PI) + cycle;
    let days_at_noon = approx(0.0);
    let anomaly = solar_mean_anomaly(days_at_noon);
    let l = ecliptic_longitude(anomaly);
    let dec = declination(l);
    let noon = transit(days_at_noon, anomaly, l);
    let hour_angle = ((SUNRISE_ALTITUDE.sin() - phi.sin() * dec.sin()) / (phi.cos() * dec.cos())).acos();
    if !hour_angle.is_finite() {
        return None;
    }
    let set = transit(approx(hour_angle), anomaly, l);
    Some((from_julian(noon - (set - noon))?, from_julian(set)?))
}

pub fn sun_info(latitude: f64, longitude: f64, now: DateTime<Utc>, noon_today: DateTime<Utc>, noon_tomorrow: DateTime<Utc>) -> Option<SunInfo> {
    let (sunrise, sunset) = rise_and_set(latitude, longitude, noon_today)?;
    let (next_sunrise, _) = rise_and_set(latitude, longitude, noon_tomorrow)?;
    let iso = |at: DateTime<Utc>| at.to_rfc3339_opts(SecondsFormat::Millis, true);
    Some(SunInfo {
        today: SunToday { sunrise: iso(sunrise), sunset: iso(sunset) },
        tomorrow: SunTomorrow { sunrise: iso(next_sunrise) },
        altitude_deg: altitude_deg(latitude, longitude, now),
    })
}

pub fn sun_info_now(latitude: f64, longitude: f64) -> Option<SunInfo> {
    let now = Local::now();
    let noon = |days: i64| {
        let date = now.date_naive() + chrono::Duration::days(days);
        Local.from_local_datetime(&date.and_hms_opt(12, 0, 0)?).earliest().map(|at| at.with_timezone(&Utc))
    };
    sun_info(latitude, longitude, now.with_timezone(&Utc), noon(0)?, noon(1)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    #[test]
    fn the_part_of_day_follows_the_sun() {
        let time = |hour, minute| NaiveTime::from_hms_opt(hour, minute, 0).unwrap();
        let (sunrise, sunset) = (time(7, 5), time(17, 5));
        for (hour, minute, part) in [
            (3, 0, "night"),
            (5, 34, "night"),
            (5, 35, "early morning"),
            (6, 0, "early morning"),
            (7, 5, "morning"),
            (11, 0, "midday"),
            (14, 0, "afternoon"),
            (17, 5, "evening"),
            (20, 59, "evening"),
            (21, 0, "night"),
            (0, 0, "night"),
        ] {
            assert_eq!(part_of_day(time(hour, minute), sunrise, sunset), part, "{hour}:{minute:02}");
        }
        assert_eq!(
            with_part_of_day("06:00".into(), time(6, 0), sunrise, sunset),
            "06:00 (early morning, not night; sunrise 07:05, sunset 17:05)"
        );
    }

    fn close(found: &str, expected: &str) {
        let gap = (at(found) - at(expected)).num_seconds().abs();
        assert!(gap <= 60, "{found} is {gap}s from {expected}");
    }

    #[test]
    fn lahore_matches_the_node_script() {
        let info = sun_info(31.52, 74.36, at("2026-12-06T07:00:00Z"), at("2026-12-06T07:00:00Z"), at("2026-12-07T07:00:00Z")).unwrap();
        close(&info.today.sunrise, "2026-12-06T01:49:13.504Z");
        close(&info.today.sunset, "2026-12-06T12:00:32.610Z");
        close(&info.tomorrow.sunrise, "2026-12-07T01:49:59.346Z");
        assert!((info.altitude_deg - 36.0137).abs() < 0.01);
    }

    #[test]
    fn new_york_and_sydney_match_the_node_script() {
        let ny = sun_info(40.7, -74.0, at("2026-06-21T12:00:00Z"), at("2026-06-21T16:00:00Z"), at("2026-06-22T16:00:00Z")).unwrap();
        close(&ny.today.sunrise, "2026-06-21T09:26:16.060Z");
        close(&ny.today.sunset, "2026-06-22T00:31:48.467Z");
        let sydney = sun_info(-33.9, 151.2, at("2026-03-01T01:00:00Z"), at("2026-03-01T01:00:00Z"), at("2026-03-02T01:00:00Z")).unwrap();
        close(&sydney.today.sunrise, "2026-02-28T19:43:57.455Z");
        close(&sydney.today.sunset, "2026-03-01T08:34:21.868Z");
    }

    #[test]
    fn no_sunrise_in_polar_night() {
        assert!(sun_info(80.0, 0.0, at("2026-12-21T12:00:00Z"), at("2026-12-21T12:00:00Z"), at("2026-12-22T12:00:00Z")).is_none());
    }
}
