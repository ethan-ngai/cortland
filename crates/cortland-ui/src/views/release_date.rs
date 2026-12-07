use chrono::NaiveDate;

pub(super) fn release_date_label(date: Option<&str>, year: Option<u16>) -> Option<String> {
    if let Some(date) = date.filter(|date| !date.trim().is_empty()) {
        // Catalog dates can be year-only, and sample dates can already be display text.
        return Some(match date.parse::<NaiveDate>() {
            Ok(date) => date.format("%B %-d, %Y").to_string(),
            Err(_) => date.to_owned(),
        });
    }

    year.filter(|year| *year > 0).map(|year| year.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_release_dates_at_their_available_precision() {
        for (date, year, expected) in [
            (Some("2026-10-15"), Some(2026), Some("October 15, 2026")),
            (Some("2024-02-09"), None, Some("February 9, 2024")),
            (Some("2026"), None, Some("2026")),
            (Some("Sep 18, 2026"), None, Some("Sep 18, 2026")),
            (Some(""), Some(2026), Some("2026")),
            (None, Some(2026), Some("2026")),
            (None, Some(0), None),
            (None, None, None),
        ] {
            assert_eq!(release_date_label(date, year).as_deref(), expected);
        }
    }
}
