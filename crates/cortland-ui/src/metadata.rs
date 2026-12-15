//! Music metadata follows the desktop locale, independently of the account storefront.
use chrono::{Locale, NaiveDate};
use std::sync::LazyLock;

/// Only normalize local comparisons. Keep original titles for display and Apple requests.
pub(crate) fn search_key(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let compatible = icu_normalizer::ComposingNormalizer::new_nfkc().normalize(text);
    icu_casemap::CaseMapper::new()
        .fold_string(&compatible)
        .into_owned()
}

pub(crate) static METADATA: LazyLock<Metadata> = LazyLock::new(|| {
    let locale = std::env::var("CORTLAND_LOCALE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(sys_locale::get_locale)
        .unwrap_or_default();
    Metadata::new(locale.trim())
});

#[derive(Clone, Copy)]
pub(crate) enum Unit {
    Song,
    Album,
    Item,
    Hour,
    Minute,
}

pub(crate) struct Metadata(Locale);

impl Metadata {
    pub(crate) fn new(tag: &str) -> Self {
        let normalized = tag.replace('_', "-").to_ascii_lowercase();
        Self(match normalized.split('-').next().unwrap_or("") {
            "fr" => Locale::fr_FR,
            "es" => Locale::es_ES,
            "de" => Locale::de_DE,
            "ja" => Locale::ja_JP,
            "zh" if normalized
                .split('-')
                .any(|s| matches!(s, "hant" | "tw" | "hk" | "mo")) =>
            {
                Locale::zh_TW
            }
            "zh" => Locale::zh_CN,
            "en" if normalized
                .split('-')
                .any(|s| matches!(s, "gb" | "ie" | "au" | "nz" | "in")) =>
            {
                Locale::en_GB
            }
            _ => Locale::en_US,
        })
    }

    pub(crate) fn language_index(&self) -> usize {
        match self.0 {
            Locale::fr_FR => 1,
            Locale::de_DE => 2,
            Locale::es_ES => 3,
            Locale::ja_JP => 4,
            Locale::zh_CN => 5,
            Locale::zh_TW => 6,
            _ => 0,
        }
    }

    pub(crate) fn concert_date(&self, date: NaiveDate, pattern: &str) -> String {
        date.format_localized(pattern, self.0).to_string()
    }

    pub(crate) fn release(&self, date: Option<&str>, year: Option<u16>) -> Option<String> {
        let Some(raw) = date.filter(|s| !s.trim().is_empty()) else {
            return year.filter(|year| *year > 0).map(|year| year.to_string());
        };
        // Preserve a year-only date and any display text already supplied by the catalog.
        let Ok(date) = raw.parse::<NaiveDate>() else {
            return Some(raw.to_owned());
        };
        let pattern = match self.0 {
            Locale::fr_FR | Locale::en_GB => "%-d %B %Y",
            Locale::es_ES => "%-d de %B de %Y",
            Locale::de_DE => "%-d. %B %Y",
            Locale::ja_JP | Locale::zh_CN | Locale::zh_TW => "%Y年%-m月%-d日",
            _ => "%B %-d, %Y",
        };
        Some(date.format_localized(pattern, self.0).to_string())
    }

    pub(crate) fn count(&self, unit: Unit, n: u64) -> String {
        let forms = match self.0 {
            Locale::ja_JP => {
                return format!(
                    "{n}{}",
                    ["曲", "アルバム", "項目", "時間", "分"][unit as usize]
                );
            }
            Locale::zh_CN => {
                return format!(
                    "{n}{}",
                    ["首歌", "张专辑", "项", "小时", "分钟"][unit as usize]
                );
            }
            Locale::zh_TW => {
                return format!(
                    "{n}{}",
                    ["首歌", "張專輯", "項", "小時", "分鐘"][unit as usize]
                );
            }
            Locale::fr_FR => [
                ("titre", "titres"),
                ("album", "albums"),
                ("élément", "éléments"),
                ("heure", "heures"),
                ("minute", "minutes"),
            ],
            Locale::de_DE => [
                ("Titel", "Titel"),
                ("Album", "Alben"),
                ("Eintrag", "Einträge"),
                ("Stunde", "Stunden"),
                ("Minute", "Minuten"),
            ],
            Locale::es_ES => [
                ("canción", "canciones"),
                ("álbum", "álbumes"),
                ("elemento", "elementos"),
                ("hora", "horas"),
                ("minuto", "minutos"),
            ],
            _ => [
                ("song", "songs"),
                ("album", "albums"),
                ("item", "items"),
                ("hour", "hours"),
                ("minute", "minutes"),
            ],
        };
        let (one, many) = forms[unit as usize];
        let label = if n == 1 || (n == 0 && self.0 == Locale::fr_FR) {
            one
        } else {
            many
        };
        format!("{n} {label}")
    }

    pub(crate) fn summary(&self, songs: usize, seconds: u64) -> String {
        let count = self.count(Unit::Song, songs as u64);
        if songs == 0 {
            return count;
        }
        let minutes = (seconds.saturating_add(30) / 60).max(1);
        let (hours, minutes) = (minutes / 60, minutes % 60);
        let mut parts = vec![count];
        if hours > 0 {
            parts.push(self.count(Unit::Hour, hours));
        }
        if minutes > 0 {
            parts.push(self.count(Unit::Minute, minutes));
        }
        parts.join(match self.0 {
            Locale::zh_CN | Locale::zh_TW => "，",
            Locale::ja_JP => "、",
            _ => ", ",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn locale_order_plural_forms_and_runtime_boundaries() {
        for (tag, date, summary) in [
            ("en_GB", "9 February 2024", "2 songs, 1 hour, 1 minute"),
            ("de-DE", "9. Februar 2024", "2 Titel, 1 Stunde, 1 Minute"),
            (
                "es-MX",
                "9 de febrero de 2024",
                "2 canciones, 1 hora, 1 minuto",
            ),
            ("fr-FR", "9 février 2024", "2 titres, 1 heure, 1 minute"),
            ("ja-JP", "2024年2月9日", "2曲、1時間、1分"),
            ("zh-Hant-HK", "2024年2月9日", "2首歌，1小時，1分鐘"),
        ] {
            let metadata = Metadata::new(tag);
            assert_eq!(metadata.release(Some("2024-02-09"), None).unwrap(), date);
            assert_eq!(metadata.summary(2, 3660), summary);
        }
        let fallback = Metadata::new("und");
        assert_eq!(fallback.summary(0, 0), "0 songs");
        assert_eq!(fallback.summary(1, 1), "1 song, 1 minute");
        assert_eq!(fallback.summary(1, 3599), "1 song, 1 hour");
        assert_eq!(Metadata::new("fr").count(Unit::Album, 0), "0 album");
    }
}
