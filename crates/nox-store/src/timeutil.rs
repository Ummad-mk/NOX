//! RFC 3339 UTC with milliseconds. nox-core stays clock-free; only nox-store reads time.
//! (NOX spec 1.8.)

pub fn now_rfc3339_ms() -> String {
    let now = time::OffsetDateTime::now_utc();
    let fmt = time::format_description::well_known::Rfc3339;
    // milliseconds precision
    let s = now
        .format(&fmt)
        .unwrap_or_else(|_| "1970-01-01T00:00:00.000Z".to_string());
    normalize_ms(&s)
}

fn normalize_ms(s: &str) -> String {
    // ensure exactly 3 fractional digits + 'Z'
    let s = s.strip_suffix('Z').unwrap_or(s);
    match s.split_once('.') {
        Some((head, frac)) => {
            let mut frac = frac.to_string();
            frac.truncate(3);
            while frac.len() < 3 {
                frac.push('0');
            }
            format!("{head}.{frac}Z")
        }
        None => format!("{s}.000Z"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn shape() {
        let s = super::now_rfc3339_ms();
        assert!(s.ends_with('Z'), "{s}");
        let (head, frac) = s.strip_suffix('Z').unwrap().split_once('.').unwrap();
        assert_eq!(frac.len(), 3, "{s}");
        assert_eq!(head.len(), 19, "{s}");
    }
}
