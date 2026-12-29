//! Choosing a video's format: the current app's pickers (app/ui/src/download.ts),
//! without any interface.

use crate::format::size;
use swiftdl_core::media::Stream;

/// Codecs in the order preferred when two streams are otherwise alike.
const PREF: [&str; 5] = ["H.264", "VP9", "AV1", "H.265", "VP8"];
pub const CONTAINERS: [&str; 3] = ["mp4", "mkv", "webm"];

/// What to hand the downloader for the choice on screen.
#[derive(Default, Debug)]
pub struct Pick {
    pub format: String,
    pub ext: String,
    pub size: Option<u64>,
    /// "H.264 1920×1080 60 fps  +  AAC 129 kbps"
    pub about: String,
    pub warning: String,
    pub ok: bool,
    /// Whether there is a picture to put subtitles into.
    pub has_video: bool,
}

/// Picture-only streams, or the ready-made files when a site has none.
pub fn videos(all: &[Stream]) -> Vec<&Stream> {
    let video: Vec<&Stream> = all.iter().filter(|s| s.kind == "video").collect();
    if video.is_empty() { all.iter().filter(|s| s.kind == "both").collect() } else { video }
}

pub fn audios(all: &[Stream]) -> Vec<&Stream> {
    all.iter().filter(|s| s.kind == "audio").collect()
}

fn codec(c: &Option<String>) -> &str {
    c.as_deref().unwrap_or_default()
}

fn allowed(container: &str, video_codec: &str) -> bool {
    match container {
        "mp4" => ["H.264", "H.265", "AV1", "VP9"].contains(&video_codec),
        "webm" => ["VP8", "VP9", "AV1"].contains(&video_codec),
        _ => true,
    }
}

/// The file types offered, as (value, label). M4A comes first: it plays everywhere.
pub fn formats(all: &[Stream], audio: bool) -> Vec<(String, String)> {
    if !audio {
        return CONTAINERS.iter().map(|c| (c.to_string(), if *c == "webm" { "WebM".into() } else { c.to_uppercase() })).collect();
    }
    let mut exts: Vec<&str> = vec![];
    for s in audios(all) {
        if !exts.contains(&s.ext.as_str()) {
            exts.push(&s.ext);
        }
    }
    exts.sort_by_key(|e| *e != "m4a");
    exts.into_iter()
        .map(|e| {
            let name = match e {
                "m4a" => "M4A (AAC)".to_string(),
                "webm" => "WebM (Opus)".into(),
                "opus" => "Opus".into(),
                "ogg" => "Ogg".into(),
                other => other.to_uppercase(),
            };
            (e.to_string(), name)
        })
        .collect()
}

/// The codecs of a file type, as (value, label).
pub fn codecs(all: &[Stream], audio: bool, container: &str) -> Vec<(String, String)> {
    let mut found: Vec<String> = vec![];
    let streams = if audio { audios(all) } else { videos(all) };
    for s in streams {
        let c = if audio { codec(&s.audio_codec) } else { codec(&s.video_codec) };
        let fits = if audio { s.ext == container } else { allowed(container, c) };
        if fits && !c.is_empty() && !found.iter().any(|f| f == c) {
            found.push(c.to_string());
        }
    }
    let mut out = vec![];
    if !audio {
        found.sort_by_key(|c| PREF.iter().position(|p| p == c));
        out.push(("auto".to_string(), "Auto (best compatible)".to_string()));
    }
    out.extend(found.into_iter().map(|c| (c.clone(), c)));
    out
}

pub struct Choice<'a> {
    pub stream: &'a Stream,
    pub height: Option<u64>,
    pub label: String,
}

fn fps(s: &Stream) -> String {
    s.fps.filter(|f| *f > 30.5).map(|f| format!("{}", f.round())).unwrap_or_default()
}

fn bitrate(s: &Stream) -> f64 {
    s.bitrate.unwrap_or(0.0)
}

fn best<'a>(list: impl IntoIterator<Item = &'a Stream>) -> Option<&'a Stream> {
    list.into_iter().reduce(|a, b| if bitrate(b) > bitrate(a) { b } else { a })
}

/// The sound that goes with a picture in this container.
pub fn audio_for<'a>(all: &'a [Stream], container: &str) -> Option<&'a Stream> {
    let audio = audios(all);
    let of = |keep: &dyn Fn(&Stream) -> bool| best(audio.iter().copied().filter(|s| keep(s)));
    match container {
        "mp4" => of(&|s| s.ext == "m4a").or_else(|| of(&|s| codec(&s.audio_codec) == "Opus")).or_else(|| of(&|_| true)),
        "webm" => of(&|s| ["Opus", "Vorbis"].contains(&codec(&s.audio_codec))),
        _ => of(&|_| true),
    }
}

/// The quality list: audio by bitrate, video one entry per height.
pub fn choices<'a>(all: &'a [Stream], audio: bool, container: &str, want: &str) -> Vec<Choice<'a>> {
    if audio {
        let mut list: Vec<&Stream> = audios(all).into_iter().filter(|s| s.ext == container && (want.is_empty() || codec(&s.audio_codec) == want)).collect();
        list.sort_by(|a, b| bitrate(b).total_cmp(&bitrate(a)));
        return list
            .into_iter()
            .map(|s| {
                let mut label = s.bitrate.filter(|b| *b > 0.0).map_or_else(|| "Audio".to_string(), |b| format!("{} kbps", b.round()));
                if let Some(rate) = s.sample_rate.filter(|r| *r > 0) {
                    label += &format!(" · {} kHz", (rate as f64 / 100.0).round() / 10.0);
                }
                if let Some(n) = s.size.filter(|n| *n > 0) {
                    label += &format!(" · {}", size(n));
                }
                Choice { stream: s, height: None, label }
            })
            .collect();
    }
    // High frame rate first, then the preferred codec, then the bigger bitrate.
    let rank = |s: &Stream| (s.fps.unwrap_or(0.0) < 30.5, PREF.iter().position(|p| *p == codec(&s.video_codec)), -bitrate(s));
    let mut by_height: std::collections::BTreeMap<u64, &Stream> = Default::default();
    for s in videos(all) {
        let Some(height) = s.height.filter(|h| *h > 0) else { continue };
        let c = codec(&s.video_codec);
        if !allowed(container, c) || (want != "auto" && !want.is_empty() && c != want) {
            continue;
        }
        let entry = by_height.entry(height).or_insert(s);
        if rank(s) < rank(entry) {
            *entry = s;
        }
    }
    by_height
        .into_iter()
        .rev()
        .map(|(height, s)| {
            let sound = if s.kind == "both" { None } else { audio_for(all, container) };
            let total = s.size.filter(|n| *n > 0).map(|n| n + sound.and_then(|a| a.size).unwrap_or(0));
            let label = format!("{height}p{}{}", fps(s), total.map(|n| format!(" · {}", size(n))).unwrap_or_default());
            Choice { stream: s, height: Some(height), label }
        })
        .collect()
}

/// The same height as before if it's still there, else the best up to 1080p.
pub fn default_choice(list: &[Choice], previous: Option<u64>) -> usize {
    list.iter()
        .position(|c| c.height.is_some() && c.height == previous)
        .or_else(|| list.iter().position(|c| c.height.is_none_or(|h| h <= 1080)))
        .unwrap_or(0)
}

fn describe(video: Option<&Stream>, audio: Option<&Stream>) -> String {
    let mut parts = vec![];
    if let Some(v) = video {
        let mut text = v.video_codec.clone().unwrap_or_else(|| "Video".into());
        if let (Some(w), Some(h)) = (v.width, v.height) {
            text += &format!(" {w}×{h}");
        }
        if let Some(f) = v.fps.filter(|f| *f > 0.0) {
            text += &format!(" {} fps", f.round());
        }
        parts.push(text);
    }
    if let Some(a) = audio {
        let mut text = a.audio_codec.clone().unwrap_or_else(|| "Audio".into());
        if let Some(b) = a.bitrate.filter(|b| *b > 0.0) {
            text += &format!(" {} kbps", b.round());
        }
        parts.push(text);
    }
    parts.join("  +  ")
}

/// What is wrong or risky about putting these two into this container, and
/// whether it stops the download.
fn warning(container: &str, video: &Stream, audio: Option<&Stream>) -> (String, bool) {
    let v = codec(&video.video_codec);
    let a = audio.map(|a| codec(&a.audio_codec));
    if container == "webm" {
        match a {
            Some(a) if !(allowed("webm", v) && ["Opus", "Vorbis"].contains(&a)) => {
                return (format!("WebM can't hold {v} + {a}. Choose MKV or another stream."), false);
            }
            None => return ("This video has no audio stream that fits WebM. Choose MP4 or MKV.".into(), false),
            _ => {}
        }
    }
    if container == "mp4" && (v == "VP9" || v == "AV1" || a == Some("Opus")) {
        return ("MP4 with this codec may not play in every player. H.264 plays everywhere.".into(), true);
    }
    (String::new(), true)
}

/// A video with sound from two streams, or a ready-made file that has both.
fn joined(video: &Stream, audio: Option<&Stream>, container: &str) -> Pick {
    let ready = video.kind == "both";
    let audio = if ready { None } else { audio };
    let (warning, ok) = if ready { (String::new(), true) } else { warning(container, video, audio) };
    Pick {
        format: audio.map_or_else(|| video.id.clone(), |a| format!("{}+{}", video.id, a.id)),
        ext: if ready { video.ext.clone() } else { container.to_string() },
        size: video.size.filter(|n| *n > 0).map(|n| n + audio.and_then(|a| a.size).unwrap_or(0)),
        about: describe(Some(video), audio),
        warning,
        ok,
        has_video: true,
    }
}

fn alone(audio: &Stream) -> Pick {
    Pick { format: audio.id.clone(), ext: audio.ext.clone(), size: audio.size, about: describe(None, Some(audio)), ok: true, ..Default::default() }
}

/// The pick of the simple pickers.
pub fn simple(all: &[Stream], audio: bool, container: &str, choice: Option<&Choice>) -> Pick {
    match choice {
        None => Pick::default(),
        Some(c) if audio => alone(c.stream),
        Some(c) => joined(c.stream, audio_for(all, container), container),
    }
}

/// The pick of "All formats": any video stream and any audio stream.
pub fn manual(video: Option<&Stream>, audio: Option<&Stream>, container: &str) -> Pick {
    match (video, audio) {
        (None, None) => Pick { warning: "Choose a video or an audio stream".into(), ..Default::default() },
        (None, Some(a)) => alone(a),
        (Some(v), Some(a)) if v.kind != "both" => joined(v, Some(a), container),
        (Some(v), _) => Pick { format: v.id.clone(), ext: v.ext.clone(), size: v.size, about: describe(Some(v), None), ok: true, has_video: true, ..Default::default() },
    }
}

pub fn video_label(s: &Stream) -> String {
    let mut parts = vec![s.height.filter(|h| *h > 0).map_or_else(|| if s.note.is_empty() { "video".into() } else { s.note.clone() }, |h| format!("{h}p{}", fps(s)))];
    parts.extend(s.video_codec.clone());
    if s.kind == "both" {
        parts.extend(s.audio_codec.as_ref().map(|a| format!("+ {a}")));
    }
    parts.push(s.ext.to_uppercase());
    parts.extend(s.size.filter(|n| *n > 0).map(size));
    parts.push(format!("id {}", s.id));
    parts.join(" · ")
}

pub fn audio_label(s: &Stream) -> String {
    let mut parts = vec![s.audio_codec.clone().unwrap_or_else(|| "audio".into())];
    parts.extend(s.bitrate.filter(|b| *b > 0.0).map(|b| format!("{} kbps", b.round())));
    parts.extend(s.sample_rate.filter(|r| *r > 0).map(|r| format!("{} kHz", (r as f64 / 100.0).round() / 10.0)));
    parts.push(s.ext.to_uppercase());
    parts.extend(s.size.filter(|n| *n > 0).map(size));
    parts.push(format!("id {}", s.id));
    parts.join(" · ")
}

fn safe_name(text: &str) -> String {
    let spaced: String = text.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { ' ' } else { c }).collect();
    let tidy = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = tidy.trim_end_matches(['.', ' ']).chars().take(150).collect();
    if cut.is_empty() { "video".into() } else { cut }
}

/// The whole file name. Only the title is shortened, never the extension: it
/// decides the output format.
pub fn safe_file_name(text: &str, ext: &str) -> String {
    let text = text.trim();
    let own = text.rsplit_once('.').filter(|(_, e)| (2..=4).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric()));
    let (stem, ext) = own.unwrap_or((text, ext));
    format!("{}.{ext}", safe_name(stem))
}

/// `name` with its extension changed to the chosen one.
pub fn with_ext(name: &str, ext: &str) -> String {
    let stem = name.rsplit_once('.').filter(|(_, e)| (2..=4).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric())).map_or(name, |(s, _)| s);
    format!("{stem}.{ext}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(id: &str, kind: &'static str, ext: &str, v: &str, a: &str, height: u64, fps: f64, bitrate: f64) -> Stream {
        Stream {
            id: id.into(),
            kind,
            ext: ext.into(),
            video_codec: (!v.is_empty()).then(|| v.into()),
            audio_codec: (!a.is_empty()).then(|| a.into()),
            width: (height > 0).then(|| height * 16 / 9),
            height: (height > 0).then_some(height),
            fps: (fps > 0.0).then_some(fps),
            bitrate: Some(bitrate),
            sample_rate: None,
            size: Some(1 << 20),
            note: String::new(),
        }
    }

    fn site() -> Vec<Stream> {
        vec![
            stream("4k", "video", "webm", "VP9", "", 2160, 60.0, 9000.0),
            stream("hd-vp9", "video", "webm", "VP9", "", 1080, 60.0, 3000.0),
            stream("hd-h264", "video", "mp4", "H.264", "", 1080, 60.0, 4000.0),
            stream("hd-slow", "video", "mp4", "H.264", "", 1080, 30.0, 8000.0),
            stream("aac", "audio", "m4a", "", "AAC", 0, 0.0, 129.0),
            stream("opus", "audio", "webm", "", "Opus", 0, 0.0, 160.0),
        ]
    }

    #[test]
    fn one_quality_per_height_and_1080p_to_start_with() {
        let all = site();
        let list = choices(&all, false, "mp4", "auto");
        assert_eq!(list.iter().map(|c| c.stream.id.as_str()).collect::<Vec<_>>(), ["4k", "hd-h264"]);
        assert_eq!(default_choice(&list, None), 1);
        assert_eq!(default_choice(&list, Some(2160)), 0);
        let pick = simple(&all, false, "mp4", list.get(1));
        assert_eq!((pick.format.as_str(), pick.ext.as_str(), pick.size, pick.ok), ("hd-h264+aac", "mp4", Some(2 << 20), true));
        assert_eq!(codecs(&all, false, "mp4").iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), ["auto", "H.264", "VP9"]);
        assert_eq!(formats(&all, true).iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["m4a", "webm"]);
    }

    #[test]
    fn containers_that_cannot_hold_the_codecs_are_refused() {
        let all = site();
        assert!(!manual(Some(&all[2]), Some(&all[4]), "webm").ok);
        assert!(manual(Some(&all[0]), Some(&all[5]), "webm").ok);
        let risky = manual(Some(&all[0]), Some(&all[4]), "mp4");
        assert!(risky.ok && !risky.warning.is_empty());
        assert!(!manual(None, None, "mp4").ok);
        assert_eq!(manual(None, Some(&all[4]), "mp4").ext, "m4a");
    }

    #[test]
    fn file_names_keep_their_extension() {
        assert_eq!(safe_file_name("A: b/c?.mp4", "webm"), "A b c.mp4");
        assert_eq!(safe_file_name("", "mp4"), "video.mp4");
        assert_eq!(safe_file_name(&"x".repeat(400), "mkv").len(), 154);
        assert_eq!(with_ext("song.mp4", "m4a"), "song.m4a");
        assert_eq!(with_ext("v1.2 notes", "mp4"), "v1.2 notes.mp4");
    }
}
