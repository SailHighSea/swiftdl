//! Turning downloads into what the windows show, without any interface types.

use swiftdl_core::manager::{Item, Status};

/// A byte count as the current app writes it: "6.10 GB", "14.2 MB", "412 MB".
pub fn size(bytes: u64) -> String {
    let (value, unit) = parts(bytes as f64);
    format!("{value} {unit}")
}

/// The number and its unit, apart.
pub fn parts(mut n: f64) -> (String, &'static str) {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut unit = 0;
    while n >= 1024.0 && unit < UNITS.len() - 1 {
        n /= 1024.0;
        unit += 1;
    }
    let value = if unit == 0 || n >= 100.0 {
        format!("{}", n.round())
    } else if n < 10.0 {
        format!("{n:.2}")
    } else {
        format!("{n:.1}")
    };
    (value, UNITS[unit])
}

pub fn speed(bytes_per_second: f64) -> String {
    if bytes_per_second < 1.0 { String::new() } else { format!("{}/s", size(bytes_per_second as u64)) }
}

/// "5m 45s", "1h 2m", "32s".
pub fn duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds <= 0.0 {
        return "—".into();
    }
    let s = seconds.ceil() as u64;
    match (s / 3600, s % 3600 / 60, s % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, s) => format!("{m}m {s}s"),
        (h, m, _) => format!("{h}h {m}m"),
    }
}

/// Seconds still to go; infinite while that can't be said.
pub fn eta(item: &Item) -> f64 {
    match item.size {
        Some(total) if item.speed >= 1.0 => total.saturating_sub(item.downloaded) as f64 / item.speed,
        _ => f64::INFINITY,
    }
}

/// "Just now", "5m ago", "1:12 PM", "Yesterday", "Dec 25".
pub fn when<Z: chrono::TimeZone>(at: u64, now: chrono::DateTime<Z>) -> String
where
    Z::Offset: std::fmt::Display,
{
    if at == 0 {
        return String::new();
    }
    let Some(then) = now.timezone().timestamp_millis_opt(at as i64).single() else { return String::new() };
    let minutes = (now.timestamp_millis() - at as i64 + 30_000) / 60_000;
    let (day, today) = (then.date_naive(), now.date_naive());
    if minutes < 1 {
        "Just now".into()
    } else if minutes < 60 {
        format!("{minutes}m ago")
    } else if day == today {
        then.format("%-I:%M %p").to_string()
    } else if today.pred_opt() == Some(day) {
        "Yesterday".into()
    } else {
        then.format("%b %-d").to_string()
    }
}

/// How far along, 0 to 1; negative while the size is unknown.
pub fn progress(item: &Item) -> f32 {
    if item.status == Status::Completed {
        return 1.0;
    }
    item.size.filter(|s| *s > 0).map_or(-1.0, |s| (item.downloaded.min(s) as f64 / s as f64) as f32)
}

/// Progress as ten block characters.
pub fn text_bar(fraction: f32) -> String {
    bar(fraction, 10)
}

pub fn bar(fraction: f32, length: usize) -> String {
    let full = (fraction.clamp(0.0, 1.0) * length as f32).floor() as usize;
    "█".repeat(full) + &"░".repeat(length - full)
}

/// What a video download's format string means, in words.
pub fn quality(format: &str) -> String {
    if let Some((_, rest)) = format.split_once("height=") {
        let height: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if !height.is_empty() {
            return format!("{height}p");
        }
    }
    let id = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    let plain = match format.split_once('+') {
        Some((v, a)) => id(v) && id(a),
        None => id(format),
    };
    match () {
        _ if format.starts_with("ba") => "Audio only".into(),
        _ if format.starts_with("hls") => "Chosen in the browser".into(),
        _ if plain => format!("Format {format}"),
        _ => "Best available".into(),
    }
}

/// The speeds of the last moments as a row of bars.
pub fn spark(history: &[f64]) -> String {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let tail = &history[history.len().saturating_sub(18)..];
    let max = tail.iter().copied().fold(1.0, f64::max);
    tail.iter().map(|v| BARS[((v.max(0.0) / max) * 7.0).round() as usize]).collect()
}

/// The word beside the bar; `place` is the position in the waiting line.
pub fn state_word(item: &Item, place: usize) -> String {
    match item.status {
        Status::Completed => "ok".into(),
        Status::Queued if place > 0 => format!("wait #{place}"),
        Status::Queued => "wait".into(),
        Status::Paused => "hold".into(),
        Status::Error => "err".into(),
        Status::Downloading => match progress(item) {
            p if p < 0.0 => size(item.downloaded),
            p => format!("{}%", (p * 100.0).floor()),
        },
    }
}

pub fn status(item: &Item) -> &'static str {
    match item.status {
        Status::Queued => "Queued",
        Status::Downloading => "Downloading",
        Status::Paused => "Paused",
        Status::Completed => "Completed",
        Status::Error => "Failed",
    }
}

/// The character the Terminal theme shows for a view or category.
pub fn glyph(key: &str) -> &'static str {
    match key {
        "all" => "≡",
        "active" => "↓",
        "done" => "✓",
        "failed" => "✗",
        "Video" => "▶",
        "Music" => "♪",
        "Programs" => ">_",
        "Compressed" => "▤",
        "Torrents" => "∩",
        "Documents" => "¶",
        "Images" => "▨",
        _ => "·",
    }
}

/// The button at the end of a row.
pub fn row_action(status: &Status) -> &'static str {
    match status {
        Status::Completed => "[..]",
        Status::Error => "[r]",
        Status::Paused => "[>]",
        _ => "[||]",
    }
}

pub fn host(url: &str) -> String {
    let rest = url.split_once("://").map_or("", |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default().split(':').next().unwrap_or_default();
    host.strip_prefix("www.").unwrap_or(host).to_lowercase()
}

/// The sidebar's keys: "all", "active", "done", "failed" and "cat:Video".
pub fn in_filter(item: &Item, filter: &str) -> bool {
    match filter {
        "active" => !matches!(item.status, Status::Completed | Status::Error),
        "done" => item.status == Status::Completed,
        "failed" => item.status == Status::Error,
        _ => filter.strip_prefix("cat:").is_none_or(|name| item.category == name),
    }
}

/// The list as shown: filtered, searched and sorted ("date", "name", "size").
pub fn visible<'a>(items: &'a [Item], filter: &str, search: &str, sort: &str) -> Vec<&'a Item> {
    let search = search.trim().to_lowercase();
    let mut shown: Vec<&Item> = items
        .iter()
        .filter(|i| in_filter(i, filter))
        .filter(|i| search.is_empty() || i.filename.to_lowercase().contains(&search) || i.url.to_lowercase().contains(&search))
        .collect();
    match sort {
        "name" => shown.sort_by_cached_key(|i| i.filename.to_lowercase()),
        "size" => shown.sort_by_key(|i| std::cmp::Reverse(i.size.unwrap_or(0))),
        _ => shown.sort_by_key(|i| std::cmp::Reverse((i.added_at, i.id))),
    }
    shown
}

/// "name = limit" lines as the queues setting; entries without a name are dropped.
pub fn parse_queues(text: &str) -> std::collections::BTreeMap<String, usize> {
    text.split([',', '\n'])
        .filter_map(|entry| {
            let (name, limit) = entry.split_once('=').unwrap_or((entry, "1"));
            let name = name.trim();
            (!name.is_empty()).then(|| (name.to_string(), limit.trim().parse().unwrap_or(1).clamp(1, 16)))
        })
        .collect()
}

/// A comma or space separated list of file types, lowercase and without dots.
pub fn parse_types(text: &str) -> Vec<String> {
    text.split([',', ' ']).map(|t| t.trim().trim_start_matches('.').to_lowercase()).filter(|t| !t.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u64, name: &str, status: &str) -> Item {
        serde_json::from_value(serde_json::json!({
            "id": id, "url": format!("https://a.test/{name}"), "filename": name, "path": name,
            "size": 2048, "downloaded": 1024, "status": status, "error": null, "category": "Video",
            "addedAt": id, "completedAt": null, "resumable": true,
        }))
        .unwrap()
    }

    #[test]
    fn numbers_read_as_in_the_current_app() {
        assert_eq!((size(512), size(1536), size(14 << 20 | 1 << 18), size(412 << 20)), ("512 B".into(), "1.50 KB".into(), "14.2 MB".into(), "412 MB".into()));
        assert_eq!(speed(0.0), "");
        assert_eq!((duration(32.0), duration(345.0), duration(3725.0), duration(f64::INFINITY)), ("32s".into(), "5m 45s".into(), "1h 2m".into(), "—".into()));
        assert_eq!(text_bar(0.39), "███░░░░░░░");
        assert_eq!(text_bar(-1.0), "░░░░░░░░░░");
        assert_eq!(spark(&[0.0, 5.0, 10.0]), "▁▅█");
        assert_eq!(host("https://user@www.Example.com:81/a?b"), "example.com");
        assert_eq!(host("magnet:?xt=1"), "");
    }

    #[test]
    fn states_and_dates_read_as_in_the_current_app() {
        let mut i = item(1, "a.mp4", "downloading");
        assert_eq!((progress(&i), state_word(&i, 0)), (0.5, "50%".into()));
        i.speed = 1.0;
        assert_eq!(duration(eta(&i)), "17m 4s");
        i.size = None;
        assert!(progress(&i) < 0.0);
        assert_eq!(state_word(&item(1, "a", "queued"), 2), "wait #2");

        let now = chrono::DateTime::parse_from_rfc3339("2026-12-28T15:00:00+00:00").unwrap();
        let ago = |minutes: i64| when((now.timestamp_millis() - minutes * 60_000) as u64, now);
        assert_eq!((ago(0), ago(39), ago(108), ago(24 * 60), ago(3 * 24 * 60)), ("Just now".into(), "39m ago".into(), "1:12 PM".into(), "Yesterday".into(), "Dec 25".into()));
        assert_eq!(when(0, now), "");
    }

    #[test]
    fn the_list_is_filtered_searched_and_sorted() {
        let items = [item(1, "b.mp4", "paused"), item(2, "a.mp4", "completed"), item(3, "c.mp4", "queued")];
        let names = |f: &str, s: &str, o: &str| visible(&items, f, s, o).iter().map(|i| i.id).collect::<Vec<_>>();
        assert_eq!(names("all", "", "date"), [3, 2, 1]);
        assert_eq!(names("all", "", "name"), [2, 1, 3]);
        assert!(names("failed", "", "date").is_empty());
        assert_eq!(names("active", "", "date"), [3, 1]);
        assert_eq!(names("done", "", "date"), [2]);
        assert_eq!(names("cat:Video", "A.MP", "date"), [2]);
        assert!(names("cat:Music", "", "date").is_empty());
    }

    #[test]
    fn typed_settings_are_tidied() {
        assert_eq!(parse_queues("Night = 1\nBig=99, =3, Plain").into_iter().collect::<Vec<_>>(), [("Big".into(), 16), ("Night".into(), 1), ("Plain".into(), 1)]);
        assert_eq!(parse_types(".PDF, jpg  png,"), ["pdf", "jpg", "png"]);
    }
}
