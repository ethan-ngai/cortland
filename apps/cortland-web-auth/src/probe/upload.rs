use cortland_core::LibraryPlayback;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Deserialize)]
pub(crate) struct Page {
    data: Vec<Song>,
    next: Option<String>,
    meta: Option<Meta>,
}

#[derive(Deserialize)]
struct Meta {
    total: Option<usize>,
}

#[derive(Deserialize)]
struct Song {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    attributes: Option<Attributes>,
    #[serde(default)]
    relationships: Relationships,
}

#[derive(Deserialize)]
struct Attributes {
    #[serde(rename = "playParams")]
    playback: Option<LibraryPlayback>,
    #[serde(flatten)]
    fields: serde_json::Map<String, Value>,
}

#[derive(Default, Deserialize)]
struct Relationships {
    catalog: Option<Catalog>,
}

#[derive(Deserialize)]
struct Catalog {
    data: Vec<serde::de::IgnoredAny>,
}

impl Song {
    fn upload(&self) -> Option<&Attributes> {
        let attrs = self.attributes.as_ref()?;
        let linked = self
            .relationships
            .catalog
            .as_ref()
            .is_some_and(|c| !c.data.is_empty());
        attrs
            .playback
            .as_ref()?
            .identifies_upload(&self.kind, &self.id, linked)
            .then_some(attrs)
    }
}

#[derive(Default)]
pub(crate) struct Scan {
    offset: usize,
    boundary: Option<String>,
    total: Option<usize>,
    boundaries: HashSet<String>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Step {
    Next,
    Verify(String),
    Done(&'static str),
}

const CHANGED: &str = "Library changed during the check. Try again.";
const INVALID: &str = "Unexpected library response. Try again.";

impl Scan {
    pub fn next_page_number(&self) -> usize {
        self.boundaries.len() + 1
    }

    pub fn path(&self) -> String {
        format!(
            "/v1/me/library/songs?include=catalog&limit=100&offset={}",
            self.offset
        )
    }

    pub fn accept(&mut self, page: Page) -> Result<Step, &'static str> {
        let songs = page.data;
        if songs.len() > 100
            || songs
                .iter()
                .any(|s| s.kind != "library-songs" || s.id.trim().is_empty())
        {
            return Err(INVALID);
        }
        let total = page.meta.and_then(|m| m.total);
        if self.total.zip(total).is_some_and(|(old, new)| old != new)
            || self
                .boundary
                .as_ref()
                .is_some_and(|id| songs.first().map(|s| &s.id) != Some(id))
        {
            return Err(CHANGED);
        }
        self.total = total.or(self.total);
        let end = self.offset.checked_add(songs.len()).ok_or(INVALID)?;
        if self
            .total
            .is_some_and(|n| end > n || (end < n) != page.next.is_some())
        {
            return Err(CHANGED);
        }
        if let Some(song) = songs.iter().find(|s| s.upload().is_some()) {
            return Ok(Step::Verify(song.id.clone()));
        }
        let Some(next) = page.next else {
            return Ok(Step::Done(
                "No personal upload identified in the returned library.",
            ));
        };
        // Never send an SDK request to a response-supplied URL. Re-read one
        // boundary song so an insertion or removal cannot silently shift pages.
        let query = next.strip_prefix("/v1/me/library/songs?").ok_or(INVALID)?;
        let mut offsets = query.split('&').filter_map(|s| s.strip_prefix("offset="));
        if offsets.next().and_then(|s| s.parse().ok()) != Some(end)
            || offsets.next().is_some()
            || songs.len() < 2
        {
            return Err(INVALID);
        }
        // Retain only one ID per page to catch repeated pages even when
        // Apple omits the total and keeps advancing the offset.
        let boundary = songs.into_iter().last().ok_or(INVALID)?.id;
        if !self.boundaries.insert(boundary.clone()) {
            return Err(CHANGED);
        }
        self.offset = end - 1;
        self.boundary = Some(boundary);
        Ok(Step::Next)
    }
}

impl Page {
    pub fn report(&self, id: &str) -> Result<String, &'static str> {
        let [song] = self.data.as_slice() else {
            return Err(CHANGED);
        };
        if song.id != id || self.next.is_some() {
            return Err(CHANGED);
        }
        let fields = &song.upload().ok_or(CHANGED)?.fields;
        let lyrics = match fields.get("hasLyrics") {
            Some(Value::Bool(true)) => "true",
            Some(Value::Bool(false)) => "false",
            Some(Value::Null) | None => "missing",
            _ => return Err(INVALID),
        };
        let available = [
            "name",
            "artistName",
            "albumName",
            "composerName",
            "artwork",
            "releaseDate",
            "trackNumber",
            "discNumber",
            "genreNames",
            "durationInMillis",
            "copyright",
            "inFavorites",
            "isrc",
            "dateAdded",
        ]
        .into_iter()
        .filter(|key| match fields.get(*key) {
            None | Some(Value::Null) => false,
            Some(Value::String(s)) => !s.trim().is_empty(),
            Some(Value::Array(a)) => !a.is_empty(),
            Some(Value::Object(o)) => !o.is_empty(),
            _ => true,
        })
        .collect::<Vec<_>>();
        let names = if available.is_empty() {
            "none".to_owned()
        } else {
            available.join(", ")
        };
        Ok(format!(
            "Upload identity verified. Library hasLyrics flag is {lyrics}. Custom lyrics and audio were not checked. Metadata returned — {names}."
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page(value: Value) -> Page {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn validate_boundaries_and_reject_untrusted_continuations() {
        let song = |id: &str| json!({"type":"library-songs","id":id});
        let mut first =
            json!({"data":[song("a"),song("b")],"next":"/v1/me/library/songs?offset=2"});
        let mut scan = Scan::default();
        assert_eq!(scan.next_page_number(), 1);
        assert_eq!(scan.accept(page(first.clone())), Ok(Step::Next));
        assert!(scan.path().ends_with("offset=1"));
        assert_eq!(scan.next_page_number(), 2);
        assert_eq!(scan.accept(page(json!({"data":[song("c")]}))), Err(CHANGED));
        for bad in [
            "https://example.org/?offset=2",
            "/v1/me/library/songs?offset=2&offset=3",
            "/v1/me/library/songs?offset=0",
        ] {
            first["next"] = json!(bad);
            assert_eq!(Scan::default().accept(page(first.clone())), Err(INVALID));
        }
    }

    #[test]
    fn finds_an_upload_after_ten_pages_even_if_only_the_first_page_has_a_total() {
        let mut scan = Scan::default();
        for n in 0..11 {
            let start = n * 99;
            assert_eq!(scan.next_page_number(), n + 1);
            assert!(scan.path().ends_with(&format!("offset={start}")));
            let songs = (start..start + 100)
                .map(|i| json!({"id":format!("i.{i}"),"type":"library-songs"}))
                .collect::<Vec<_>>();
            let mut batch = json!({"data": songs});
            if n == 0 {
                batch["meta"] = json!({"total":1090});
            }
            if n < 10 {
                batch["next"] = json!(format!("/v1/me/library/songs?offset={}", start + 100));
                assert_eq!(scan.accept(page(batch)), Ok(Step::Next));
            } else {
                batch["data"][99]["attributes"] =
                    json!({"playParams":{"id":"i.1089","kind":"song","isLibrary":true}});
                assert_eq!(scan.accept(page(batch)), Ok(Step::Verify("i.1089".into())));
            }
        }
    }

    #[test]
    fn repeated_boundary_cannot_keep_a_scan_alive_without_a_total() {
        let mut scan = Scan::default();
        for (start, result) in [(0, Ok(Step::Next)), (1, Err(CHANGED))] {
            let batch = json!({"data":[{"id":format!("i.{start}"),"type":"library-songs"},{"id":"i.1","type":"library-songs"}],
                "next":format!("/v1/me/library/songs?offset={}",start+2)});
            assert_eq!(scan.accept(page(batch)), result);
        }
    }

    #[test]
    fn exact_upload_report_never_includes_values_or_infers_lyrics() {
        let mut data = json!({"data":[{"id":"i.private","type":"library-songs","attributes":{
            "name":"secret","inFavorites":false,"playParams":{"id":"i.private","kind":"song","isLibrary":true}
        }}]});
        for flag in [Value::Null, json!(true), json!(false)] {
            data["data"][0]["attributes"]["hasLyrics"] = flag.clone();
            let result = page(data.clone());
            let report = result.report("i.private").unwrap();
            assert!(report.contains("inFavorites"));
            assert!(!report.contains("inFavorites: false"));
            assert!(report.contains(if flag.is_null() {
                "missing"
            } else if flag == true {
                "true"
            } else {
                "false"
            }));
            assert!(!report.contains("secret") && !report.contains("private"));
            assert_eq!(result.report("i.other"), Err(CHANGED));
            assert_eq!(
                Scan::default().accept(result),
                Ok(Step::Verify("i.private".into()))
            );
        }
        data["data"][0]["relationships"] = json!({"catalog":{"data":[{"id":"123"}]}});
        assert_eq!(page(data).report("i.private"), Err(CHANGED));
    }
}
