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
        let lang = locale
            .split(['_', '.', '@', '-'])
            .next()
            .unwrap_or("en")
            .to_ascii_lowercase();

        let disk_path = format!(
            "/boot/system/data/locale/catalogs/application/x-vnd.RenkuOS-Shell/{lang}.catkeys"
        );
        if let Ok(text) = std::fs::read_to_string(Path::new(&disk_path)) {
            let mut cat = Self::parse_catkeys(&text);
            cat.lang = lang;
            return cat;
        }

        let builtin = match lang.as_str() {
            "fr" => FR_CATKEYS,
            "de" => DE_CATKEYS,
            "es" => ES_CATKEYS,
            "ja" => JA_CATKEYS,
            _ => EN_CATKEYS,
        };
        let mut cat = Self::parse_catkeys(builtin);
        cat.lang = lang;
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
}
