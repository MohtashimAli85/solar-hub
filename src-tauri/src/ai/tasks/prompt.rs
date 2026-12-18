pub fn fixed(value: f64, digits: usize) -> String {
    if !value.is_finite() {
        return if value.is_nan() { "NaN".to_string() } else if value.is_sign_negative() { "-Infinity".to_string() } else { "Infinity".to_string() };
    }
    let factor = 10_f64.powi(digits as i32);
    let scaled = value * factor;
    let rounded = if scaled >= 0.0 {
        (scaled + 0.5).floor() as i128
    } else {
        (scaled - 0.5).ceil() as i128
    };
    let negative = value < 0.0 || (value == 0.0 && value.is_sign_negative() && rounded != 0);
    let magnitude = rounded.unsigned_abs();
    let digits_text = if digits == 0 {
        magnitude.to_string()
    } else {
        let padded = format!("{:0width$}", magnitude, width = digits + 1);
        let split = padded.len() - digits;
        format!("{}.{}", &padded[..split], &padded[split..])
    };
    if negative {
        format!("-{digits_text}")
    } else {
        digits_text
    }
}

pub fn n(value: Option<f64>, unit: &str, digits: usize) -> String {
    match value {
        Some(value) => format!("{}{unit}", fixed(value, digits)),
        None => "unknown".to_string(),
    }
}

pub fn lines<T>(rows: &[T], format: impl Fn(&T) -> String, empty: &str) -> String {
    if rows.is_empty() {
        empty.to_string()
    } else {
        rows.iter().map(format).collect::<Vec<_>>().join("\n")
    }
}

pub fn pad(text: String, width: usize) -> String {
    if text.chars().count() >= width {
        text
    } else {
        format!("{:>width$}", text, width = width)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_matches_javascript_to_fixed() {
        assert_eq!(fixed(0.5, 0), "1");
        assert_eq!(fixed(2.5, 0), "3");
        assert_eq!(fixed(-0.5, 0), "-1");
        assert_eq!(fixed(26.5, 1), "26.5");
        assert_eq!(fixed(4.25, 1), "4.3");
        assert_eq!(fixed(-4.25, 1), "-4.3");
    }
}
