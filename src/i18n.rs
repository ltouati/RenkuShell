// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Localization catalog loader supporting Haiku `.catkeys` files with built-in
//! catalogs for English, French, German, Spanish, and Japanese.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::path::Path;

const EN_CATKEYS: &str = include_str!("../data/locale/catalogs/en.catkeys");
const FR_CATKEYS: &str = include_str!("../data/locale/catalogs/fr.catkeys");
const DE_CATKEYS: &str = include_str!("../data/locale/catalogs/de.catkeys");
const ES_CATKEYS: &str = include_str!("../data/locale/catalogs/es.catkeys");
const JA_CATKEYS: &str = include_str!("../data/locale/catalogs/ja.catkeys");

#[derive(Debug, Clone, Default)]
pub struct Catalog {
    lang: String,
    entries: HashMap<String, String>,
}

impl Catalog {
    pub fn lang(&self) -> &str {
        if self.lang.is_empty() {
            "en"
        } else {
            &self.lang
        }
    }
    pub fn from_system_locale() -> Self {
        let locale = std::env::var("LC_MESSAGES")
            .or_else(|_| std::env::var("LC_ALL"))
            .or_else(|_| std::env::var("LANG"))
            .unwrap_or_else(|_| "en_US.UTF-8".to_string());
        Self::for_locale(&locale)
    }

    pub fn for_locale(locale: &str) -> Self {
        let lang = renku_kit::safe_locale_code(locale);

        let builtin = match lang.as_str() {
            "fr" => FR_CATKEYS,
            "de" => DE_CATKEYS,
            "es" => ES_CATKEYS,
            "ja" => JA_CATKEYS,
            _ => EN_CATKEYS,
        };
        let mut cat = Self::parse_catkeys(builtin);
        cat.lang = lang.clone();

        let user_cat = renku_kit::user_home_dir("/boot/home")
            .join("config/data/locale/catalogs/application/x-vnd.RenkuOS-Shell")
            .join(format!("{lang}.catkeys"));
        let sys_cat = std::path::PathBuf::from(format!(
            "/boot/system/data/locale/catalogs/application/x-vnd.RenkuOS-Shell/{lang}.catkeys"
        ));
        for disk_path in [sys_cat, user_cat] {
            if let Ok(text) = renku_kit::read_bounded_file_nofollow(Path::new(&disk_path), 64 * 1024)
            {
                let overlay = Self::parse_catkeys(&text);
                cat.entries.extend(overlay.entries);
            }
        }
        cat
    }

    pub fn parse_catkeys(raw: &str) -> Self {
        let mut entries = HashMap::new();
        for (idx, line) in raw.lines().enumerate() {
            if idx == 0 || line.trim().is_empty() {
                continue;
            }
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() >= 4 {
                entries.insert(parts[0].to_string(), parts[3].to_string());
            }
        }
        Self {
            lang: "en".to_string(),
            entries,
        }
    }

    pub fn tr<'a>(&'a self, key: &'a str) -> &'a str {
        self.entries.get(key).map(|s| s.as_str()).unwrap_or(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_french_and_english_catalogs_with_fallback() {
        let en = Catalog::for_locale("en_US.UTF-8");
        assert_eq!(en.tr("Control Center"), "Control Center");
        let fr = Catalog::for_locale("fr_FR.UTF-8");
        assert_eq!(fr.tr("Do Not Disturb"), "Ne pas déranger");
        assert_eq!(fr.tr("Clear All"), "Tout effacer");
        assert_eq!(fr.tr("Unknown Key"), "Unknown Key");
    }

    #[test]
    fn all_five_locales_cover_all_shell_catalog_keys() {
        let en = Catalog::parse_catkeys(EN_CATKEYS);
        let required = [
            "Display & Appearance",
            "Battery & Power",
            "Sound Output",
            "Customize Controls",
            "For 1 Hour",
            "Until Evening",
            "Until Turned Off",
            "Turn Off",
            "Dismiss Group",
            "Today",
            "Unread",
            "Important",
            "Mute",
            "Unmute",
            "Keep Awake",
            "Su",
            "Mo",
            "Tu",
            "We",
            "Th",
            "Fr",
            "Sa",
        ];
        for key in required {
            assert!(
                en.entries.contains_key(key),
                "en.catkeys missing key: {key}"
            );
        }
        for (lang, raw) in [
            ("fr", FR_CATKEYS),
            ("de", DE_CATKEYS),
            ("es", ES_CATKEYS),
            ("ja", JA_CATKEYS),
        ] {
            let cat = Catalog::parse_catkeys(raw);
            for key in en.entries.keys() {
                assert!(
                    cat.entries.contains_key(key),
                    "{lang}.catkeys missing key: {key}"
                );
            }
        }
    }

    #[test]
    fn sanitizes_malicious_locale_strings_against_path_traversal() {
        let cat = Catalog::for_locale("../../etc/passwd");
        assert_eq!(cat.lang(), "en");
        let cat2 = Catalog::for_locale("fr/../../../tmp/evil");
        assert_eq!(cat2.lang(), "en");
    }
}
