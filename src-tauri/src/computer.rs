use chrono_tz::Tz;

pub fn resolve_time_zone(saved: &str, system: Option<&str>) -> Tz {
    saved
        .trim()
        .parse()
        .ok()
        .or_else(|| system.and_then(|name| name.parse().ok()))
        .unwrap_or(chrono_tz::UTC)
}

pub fn time_zone() -> Tz {
    resolve_time_zone("", iana_time_zone::get_timezone().ok().as_deref())
}

pub fn kind() -> &'static str {
    if cfg!(target_os = "macos") {
        "mac"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}

pub fn word() -> &'static str {
    if cfg!(target_os = "android") {
        "phone"
    } else if cfg!(target_os = "macos") {
        "Mac"
    } else if cfg!(target_os = "windows") {
        "PC"
    } else {
        "computer"
    }
}

pub fn this() -> String {
    format!("this {}", word())
}

pub fn the() -> String {
    format!("the {}", word())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_time_zone_wins_over_the_computers() {
        assert_eq!(resolve_time_zone("Asia/Karachi", Some("Europe/Berlin")), chrono_tz::Asia::Karachi);
        assert_eq!(resolve_time_zone(" America/New_York ", None), chrono_tz::America::New_York);
    }

    #[test]
    fn nothing_saved_follows_the_computer() {
        assert_eq!(resolve_time_zone("", Some("Europe/Berlin")), chrono_tz::Europe::Berlin);
        assert_eq!(resolve_time_zone("not a zone", Some("Australia/Sydney")), chrono_tz::Australia::Sydney);
    }

    #[test]
    fn with_neither_it_is_utc() {
        assert_eq!(resolve_time_zone("", None), chrono_tz::UTC);
        assert_eq!(resolve_time_zone("", Some("nowhere")), chrono_tz::UTC);
    }
}
