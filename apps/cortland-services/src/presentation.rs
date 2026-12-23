//! Return durable artwork and metadata without exporting playback URLs.
use cortland_core::{AlbumPresentation, ArtistPresentation};
use serde_json::{Value, json};

pub(super) fn album(page: AlbumPresentation) -> Value {
    let mut tracks: Vec<_> = page.popular_tracks.into_iter().collect();
    tracks.sort_unstable();
    json!({"popular_tracks":tracks, "has_motion":page.motion_url.is_some()})
}

pub(super) fn artist(page: ArtistPresentation) -> Value {
    json!({
        "bio":page.bio,
        "logo_url":page.logo_url,
        "wide_image":page.wide_image,
        "motion_poster":page.motion_poster,
        "has_motion":page.motion_url.is_some(),
        "concerts":page.concerts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Query, server::serve};
    use cortland_core::{ArtistConcert, ConcertSchedule};

    #[test]
    fn presentation_contract_keeps_venue_time_and_omits_signed_assets() {
        let input = br#"{"id":1,"method":"artistPresentation","params":{"id":"42"}}
{"id":2,"method":"artistConcerts","params":{"id":"42"}}
{"id":3,"method":"albumPresentation","params":{"id":"l.saved"}}
{"id":4,"method":"albumPresentation","params":{"id":"123"}}
{"id":5,"method":"artistPresentation","params":{"id":"l.saved"}}
{"id":6,"method":"artistConcerts","params":{"id":"42/other"}}
{"id":7,"method":"albumPresentation","params":{"id":"p.list"}}
{"id":8,"method":"artistPresentation","params":{"id":"42","url":"https://example.org"}}
"#;
        let concert = ArtistConcert {
            id: "ce.show".into(),
            city: "Oslo".into(),
            details: "Live".into(),
            schedule: Some(ConcertSchedule {
                local_date: "2027-01-01".into(),
                local_time: "00:30".into(),
                venue: "Hall".into(),
            }),
        };
        let signed = || Some("https://is1-ssl.mzstatic.com/image?token=private".into());
        let public = "https://is1-ssl.mzstatic.com/image.jpg";
        let mut output = Vec::new();
        serve(input.as_slice(), &mut output, |query| {
            Ok(match query {
                Query::ArtistPresentation { id } if id == "42" => artist(ArtistPresentation {
                    logo_url: signed(),
                    wide_image: Some(public.into()),
                    motion_poster: signed(),
                    motion_url: signed(),
                    bio: Some("Biography".into()),
                    concerts: vec![concert.clone()],
                }),
                Query::ArtistConcerts { id } if id == "42" => json!([concert]),
                Query::AlbumPresentation { id } if id == "l.saved" || id == "123" => {
                    album(AlbumPresentation {
                        popular_tracks: ["22".into(), "11".into()].into(),
                        motion_url: signed(),
                    })
                }
                _ => panic!("unexpected request"),
            })
        })
        .unwrap();
        let raw = String::from_utf8(output).unwrap();
        assert!(!raw.contains("private"));
        let rows: Vec<Value> = raw
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows.len(), 8);
        let shows = json!([{"id":"ce.show","city":"Oslo","details":"Live","schedule":{
            "local_date":"2027-01-01","local_time":"00:30","venue":"Hall"
        }}]);
        assert_eq!(
            rows[0]["result"],
            json!({"logo_url":null,"wide_image":public,
            "motion_poster":null,"has_motion":true,"bio":"Biography","concerts":shows})
        );
        assert_eq!(rows[1]["result"], shows);
        for row in &rows[2..4] {
            assert_eq!(
                row["result"],
                json!({"popular_tracks":["11","22"],"has_motion":true})
            );
        }
        assert!(
            rows[4..]
                .iter()
                .all(|row| row["error"]["code"] == "invalid")
        );
    }
}
