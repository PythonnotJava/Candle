//! Shared text semantics. Candle indexes Unicode scalar values, not bytes.
pub fn position(text: &str, needle: &str, last: bool) -> i64 {
    let found = if last {
        text.rfind(needle)
    } else {
        text.find(needle)
    };
    found.map_or(-1, |byte| text[..byte].chars().count() as i64)
}

pub fn split(text: &str, separator: &str) -> Vec<String> {
    if separator.is_empty() {
        return vec![text.to_owned()];
    }
    text.split(separator).map(str::to_owned).collect()
}

pub fn parse_int_or(text: &str, radix: i64, fallback: i64) -> i64 {
    if !(2..=36).contains(&radix) {
        return fallback;
    }
    i64::from_str_radix(text.trim(), radix as u32).unwrap_or(fallback)
}

/// Shortest round-tripping decimal, retaining a decimal point on whole doubles.
pub fn format_double(value: f64) -> String {
    let mut out = value.to_string();
    if value.is_finite() && !out.contains(['.', 'e', 'E']) {
        out.push_str(".0");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalar_offsets_and_empty_parts() {
        assert_eq!(position("烛😀烛", "烛", true), 2);
        assert_eq!(position("烛😀烛", "", true), 3);
        assert_eq!(position("烛😀烛", "😀", false), 1);
        assert_eq!(split("|😀||", "|"), ["", "😀", "", ""]);
        assert_eq!(split("烛", ""), ["烛"]);
    }

    #[test]
    fn numbers_round_trip_and_out_of_range_is_rejected() {
        assert_eq!(parse_int_or(" -8000000000000000 ", 16, 0), i64::MIN);
        assert_eq!(parse_int_or("9223372036854775808", 10, -1), -1);
        assert_eq!(parse_int_or("1x", 10, -1), -1);
        assert_eq!(parse_int_or("123", 37, -1), -1);
        assert_eq!(format_double(-0.0), "-0.0");
        for v in [f64::MAX, f64::MIN_POSITIVE, 0.1, 1.0 / 3.0, f64::INFINITY] {
            assert_eq!(format_double(v).parse::<f64>().unwrap(), v);
        }
    }
}
