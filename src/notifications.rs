// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Pure notification history model, per-app grouping, collapse/expand state,
//! and human-friendly relative timestamp formatting.

#![forbid(unsafe_code)]

use crate::i18n::Catalog;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationKind {
    Information,
    Important,
    Error,
    Progress,
}

impl NotificationKind {
    pub fn from_raw(raw: i32) -> Self {
        match raw {
            1 => Self::Important,
            2 => Self::Error,
            3 => Self::Progress,
            _ => Self::Information,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationItem {
    pub id: i64,
    pub timestamp: i64,
    pub kind: NotificationKind,
    pub group: String,
    pub title: String,
    pub content: String,
    pub source_sig: String,
    pub source_name: String,
    pub on_click_app: String,
    pub read: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationFilter {
    All,
    Unread,
    Important,
}

/// Filters notification items according to the active pill tab.
pub fn filter_notifications(
    entries: &[NotificationItem],
    filter: NotificationFilter,
) -> Vec<NotificationItem> {
    entries
        .iter()
        .filter(|e| match filter {
            NotificationFilter::All => true,
            NotificationFilter::Unread => !e.read,
            NotificationFilter::Important => {
                matches!(e.kind, NotificationKind::Important | NotificationKind::Error)
            }
        })
        .cloned()
        .collect()
}

/// Returns the stable app identifier used for per-app muting (`source_sig` if
/// present, otherwise `group`).
pub fn notification_app_key(item: &NotificationItem) -> String {
    let sig = item.source_sig.trim();
    if !sig.is_empty() {
        sig.to_string()
    } else {
        item.group.trim().to_string()
    }
}

/// Returns the application signature to launch/focus when clicking a
/// notification card, ignoring non-app shell signatures.
pub fn notification_launch_target(item: &NotificationItem) -> Option<&str> {
    [item.on_click_app.trim(), item.source_sig.trim()]
        .into_iter()
        .find(|cand| {
            cand.starts_with("application/")
                && !cand.eq_ignore_ascii_case("application/x-vnd.Be-TSKB")
                && !cand.eq_ignore_ascii_case("application/x-vnd.RenkuOS-Shell")
        })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotificationSnapshot {
    pub dnd: bool,
    pub dnd_until: i64,
    pub unread_count: usize,
    pub entries: Vec<NotificationItem>,
    pub muted_apps: Vec<String>,
    pub server_available: bool,
}

/// Notifications grouped by source/group name preserving recency order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationGroup {
    pub name: String,
    pub source_sig: String,
    pub items: Vec<NotificationItem>,
}

/// Normalizes equivalent external notification group keys (e.g. `Desktop Sharing`
/// and `Remote Desktop`) so notifications from the same subsystem merge cleanly
/// into one group instead of appearing twice.
pub fn canonical_group_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "System".to_string()
    } else if trimmed.eq_ignore_ascii_case("Desktop Sharing")
        || trimmed.eq_ignore_ascii_case("Remote Desktop")
    {
        "Remote Desktop".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Groups newest-first notification entries by canonical group name, preserving
/// the order of the most recent notification per group.
pub fn group_notifications(entries: &[NotificationItem]) -> Vec<NotificationGroup> {
    let mut groups: Vec<NotificationGroup> = Vec::new();
    let mut index_by_name: HashMap<String, usize> = HashMap::new();

    for item in entries {
        let key = canonical_group_name(&item.group);
        if let Some(&idx) = index_by_name.get(&key) {
            groups[idx].items.push(item.clone());
        } else {
            let idx = groups.len();
            index_by_name.insert(key.clone(), idx);
            groups.push(NotificationGroup {
                name: key,
                source_sig: item.source_sig.clone(),
                items: vec![item.clone()],
            });
        }
    }
    groups
}

/// Flattens grouped notifications into visible cards given the set of expanded
/// group names: collapsed multi-item groups show only their newest item plus
/// `collapsed_extra > 0` (`+N more` badge).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleNotificationCard {
    pub item: NotificationItem,
    pub group_name: String,
    pub collapsed_extra: usize,
    pub is_group_head: bool,
    pub group_expanded: bool,
}

pub fn build_visible_cards(
    entries: &[NotificationItem],
    expanded_groups: &HashSet<String>,
) -> Vec<VisibleNotificationCard> {
    let groups = group_notifications(entries);
    let mut cards = Vec::new();
    for group in groups {
        let expanded = expanded_groups.contains(&group.name);
        if expanded || group.items.len() <= 1 {
            for (i, item) in group.items.into_iter().enumerate() {
                cards.push(VisibleNotificationCard {
                    item,
                    group_name: group.name.clone(),
                    collapsed_extra: 0,
                    is_group_head: i == 0,
                    group_expanded: expanded && i == 0,
                });
            }
        } else {
            let extra = group.items.len().saturating_sub(1);
            if let Some(first) = group.items.into_iter().next() {
                cards.push(VisibleNotificationCard {
                    item: first,
                    group_name: group.name,
                    collapsed_extra: extra,
                    is_group_head: true,
                    group_expanded: false,
                });
            }
        }
    }
    cards
}

/// Formats a Unix timestamp relative to `now_secs` in concise, scannable copy.
pub fn format_relative_time(timestamp: i64, now_secs: i64, catalog: &Catalog) -> String {
    if timestamp <= 0 || now_secs <= timestamp {
        return catalog.tr("Just now").to_string();
    }
    let delta = now_secs - timestamp;
    if delta < 60 {
        catalog.tr("Just now").to_string()
    } else if delta < 3600 {
        let mins = delta / 60;
        format!("{mins}m")
    } else if delta < 86_400 {
        let hours = delta / 3600;
        format!("{hours}h")
    } else {
        let days = delta / 86_400;
        format!("{days}d")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(id: i64, group: &str, title: &str, ts: i64) -> NotificationItem {
        NotificationItem {
            id,
            timestamp: ts,
            kind: NotificationKind::Information,
            group: group.to_string(),
            title: title.to_string(),
            content: "Body".to_string(),
            source_sig: format!("application/x-{group}"),
            source_name: group.to_string(),
            on_click_app: String::new(),
            read: false,
        }
    }

    #[test]
    fn groups_by_recency_and_collapses_extra_items_until_expanded() {
        let entries = vec![
            sample(4, "Mail", "New message 2", 400),
            sample(3, "Tracker", "Copy done", 300),
            sample(2, "Mail", "New message 1", 200),
            sample(1, "Mail", "Old message", 100),
        ];

        let groups = group_notifications(&entries);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].name, "Mail");
        assert_eq!(groups[0].items.len(), 3);
        assert_eq!(groups[1].name, "Tracker");
        assert_eq!(groups[1].items.len(), 1);

        // Equivalent Remote Desktop / Desktop Sharing groups merge into one card.
        let rd_entries = vec![
            sample(10, "Remote Desktop", "Session 2", 500),
            sample(9, "Desktop Sharing", "Session 1", 400),
        ];
        let rd_groups = group_notifications(&rd_entries);
        assert_eq!(rd_groups.len(), 1);
        assert_eq!(rd_groups[0].name, "Remote Desktop");
        assert_eq!(rd_groups[0].items.len(), 2);

        // Collapsed by default: Mail shows 1 head card with +2 more
        let collapsed = build_visible_cards(&entries, &HashSet::new());
        assert_eq!(collapsed.len(), 2);
        assert_eq!(collapsed[0].item.id, 4);
        assert_eq!(collapsed[0].collapsed_extra, 2);
        assert_eq!(collapsed[1].item.id, 3);
        assert_eq!(collapsed[1].collapsed_extra, 0);

        // Expanded Mail shows all 3 Mail cards + Tracker card
        let mut expanded_set = HashSet::new();
        expanded_set.insert("Mail".to_string());
        let expanded = build_visible_cards(&entries, &expanded_set);
        assert_eq!(expanded.len(), 4);
        assert_eq!(expanded[0].item.id, 4);
        assert!(expanded[0].group_expanded);
        assert_eq!(expanded[2].item.id, 1);
        assert_eq!(expanded[3].item.id, 3);
    }

    #[test]
    fn formats_relative_timestamps_cleanly() {
        let cat = Catalog::for_locale("en_US.UTF-8");
        assert_eq!(format_relative_time(1000, 1020, &cat), "Just now");
        assert_eq!(format_relative_time(1000, 1300, &cat), "5m");
        assert_eq!(format_relative_time(1000, 8200, &cat), "2h");
        assert_eq!(format_relative_time(1000, 200_000, &cat), "2d");
    }

    #[test]
    fn filters_notifications_and_resolves_app_mute_and_launch_targets() {
        let items = vec![
            NotificationItem {
                id: 1,
                timestamp: 100,
                kind: NotificationKind::Information,
                group: "Mail".into(),
                title: "Info".into(),
                content: "Body".into(),
                source_sig: "application/x-vnd.Be-MAIL".into(),
                source_name: "Mail".into(),
                on_click_app: String::new(),
                read: false,
            },
            NotificationItem {
                id: 2,
                timestamp: 90,
                kind: NotificationKind::Important,
                group: "Package daemon".into(),
                title: "Warning".into(),
                content: "Repo failed".into(),
                source_sig: String::new(),
                source_name: String::new(),
                on_click_app: String::new(),
                read: true,
            },
            NotificationItem {
                id: 3,
                timestamp: 80,
                kind: NotificationKind::Error,
                group: "Remote Desktop".into(),
                title: "Error".into(),
                content: "Stopped".into(),
                source_sig: "application/x-vnd.Haiku-ScreenCaster".into(),
                source_name: "HaikuRemoteDesktop".into(),
                on_click_app: "application/x-vnd.Haiku-ScreenCaster".into(),
                read: false,
            },
        ];

        assert_eq!(filter_notifications(&items, NotificationFilter::All).len(), 3);
        let unread = filter_notifications(&items, NotificationFilter::Unread);
        assert_eq!(unread.iter().map(|i| i.id).collect::<Vec<_>>(), vec![1, 3]);
        let imp = filter_notifications(&items, NotificationFilter::Important);
        assert_eq!(imp.iter().map(|i| i.id).collect::<Vec<_>>(), vec![2, 3]);

        assert_eq!(notification_app_key(&items[0]), "application/x-vnd.Be-MAIL");
        assert_eq!(notification_app_key(&items[1]), "Package daemon");
        assert_eq!(
            notification_launch_target(&items[0]),
            Some("application/x-vnd.Be-MAIL")
        );
        assert_eq!(notification_launch_target(&items[1]), None);
        assert_eq!(
            notification_launch_target(&items[2]),
            Some("application/x-vnd.Haiku-ScreenCaster")
        );
    }
}
