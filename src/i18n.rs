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
        let locale = std::env::var("LC_ALL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| {
                std::env::var("LC_MESSAGES")
                    .ok()
                    .filter(|v| !v.trim().is_empty())
            })
            .or_else(|| std::env::var("LANG").ok().filter(|v| !v.trim().is_empty()))
            .unwrap_or_else(|| "en_US.UTF-8".to_string());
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

/// Cleans raw jargon (`RSL`, `H264`, redundant instructional filler) and
/// translates common external SDK widget & notification strings cleanly
/// through the active RenkuShell `Catalog`.
pub fn localize_sdk_text(raw: &str, catalog: &Catalog) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // Exact catalog match first (covers Remote Desktop, Linux VM, Up Next, Stopped, etc.)
    let direct = catalog.tr(trimmed);
    if direct != trimmed {
        return direct.to_string();
    }

    // Strip internal acronym/codec/filler jargon and translate segments separated by ` · `
    let cleaned = trimmed
        .replace("RSL · ", "Linux · ")
        .replace(" · Click to open shell", "")
        .replace("Click to open shell", "")
        .replace(" · H264", "")
        .replace("H264 · ", "")
        .replace(" · H.264", "")
        .replace("H.264 · ", "");

    let parts: Vec<String> = cleaned
        .split(" · ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|seg| {
            let tr = catalog.tr(seg);
            if tr != seg {
                return tr.to_string();
            }
            // Handle "<N> live" / "<N> items" / "<N> item" / "<N> client(s)" patterns
            if let Some(num) = seg.strip_suffix(" live") {
                return format!("{num} {}", catalog.tr("live"));
            }
            if let Some(num) = seg.strip_suffix(" items") {
                return format!("{num} {}", catalog.tr("items"));
            }
            if let Some(num) = seg.strip_suffix(" item") {
                return format!("{num} {}", catalog.tr("item"));
            }
            if let Some(num) = seg.strip_suffix(" clients") {
                return format!("{num} {}", catalog.tr("clients"));
            }
            if let Some(num) = seg.strip_suffix(" client") {
                return format!("{num} {}", catalog.tr("client"));
            }
            if let Some(rest) = seg.strip_prefix("Browser connected from ") {
                let localized_rest = rest
                    .replace("(1 active)", &format!("({})", catalog.tr("1 active")))
                    .replace(" active)", &format!(" {})", catalog.tr("active")));
                return format!("{} {localized_rest}", catalog.tr("Connected from"));
            }
            if let Some(rest) = seg.strip_prefix("Connected from ") {
                let localized_rest = rest
                    .replace("(1 active)", &format!("({})", catalog.tr("1 active")))
                    .replace(" active)", &format!(" {})", catalog.tr("active")));
                return format!("{} {localized_rest}", catalog.tr("Connected from"));
            }
            seg.to_string()
        })
        .collect();

    let joined = parts.join(" · ");
    let direct_after = catalog.tr(&joined);
    if direct_after != joined {
        direct_after.to_string()
    } else {
        joined
    }
}

/// Normalizes duplicate external notification group names (e.g. `Desktop Sharing`
/// and `Remote Desktop`) into a single consistent localized group display name.
pub fn normalize_notification_group_label(group: &str, catalog: &Catalog) -> String {
    let trimmed = group.trim();
    if trimmed.eq_ignore_ascii_case("Desktop Sharing")
        || trimmed.eq_ignore_ascii_case("Remote Desktop")
    {
        return catalog.tr("Remote Desktop").to_string();
    }
    localize_sdk_text(trimmed, catalog)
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
        assert_eq!(fr.tr("Mute"), "Couper");
        assert_eq!(fr.tr("Cast"), "Diffuser");
        assert_eq!(fr.tr("Unknown Key"), "Unknown Key");

        // SDK widget jargon cleanup + French localization
        assert_eq!(localize_sdk_text("RSL · ubuntu", &fr), "Linux · ubuntu");
        assert_eq!(
            localize_sdk_text("Stopped · Click to open shell", &fr),
            "Arrêté"
        );
        assert_eq!(localize_sdk_text("1 client · H264", &fr), "1 client");
        assert_eq!(localize_sdk_text("Capturing · 6 items", &fr), "Actif · 6 éléments");
        assert_eq!(localize_sdk_text("LIVE", &fr), "EN DIRECT");
        assert_eq!(
            localize_sdk_text("Browser connected from 192.168.86.50 (1 active).", &fr),
            "Connecté depuis 192.168.86.50 (1 actif)."
        );
        assert_eq!(
            normalize_notification_group_label("Desktop Sharing", &fr),
            "Bureau à distance"
        );
        assert_eq!(
            normalize_notification_group_label("Remote Desktop", &en),
            "Remote Desktop"
        );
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
            "Privacy",
            "Screen Sharing",
            "Recent Requests",
            "Capturing now",
            "Add Application…",
            "Access revoked",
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
