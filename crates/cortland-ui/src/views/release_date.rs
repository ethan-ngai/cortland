pub(super) fn release_date_label(date: Option<&str>, year: Option<u16>) -> Option<String> {
    crate::metadata::METADATA.release(date, year)
}

#[cfg(test)]
mod tests {
    use crate::metadata::Metadata;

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
            assert_eq!(
                Metadata::new("en-US").release(date, year).as_deref(),
                expected
            );
        }
    }
}
