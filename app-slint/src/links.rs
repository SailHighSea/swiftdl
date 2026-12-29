//! What counts as a link, in dropped text and in command line arguments.

/// The first web or magnet link in `text`, as the current app picks it.
pub fn first_url(text: &str) -> Option<&str> {
    text.split_whitespace().find(|word| {
        ["http://", "https://", "magnet:?"].iter().any(|prefix| {
            word.len() > prefix.len() && word.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
        })
    })
}

/// Splits what a second launch sent into its arguments, without the folder it
/// ran in (first) or its program path (second). `separator` is NUL, or `|` from
/// copies built with an older single-instance plugin, which also end in a NUL.
pub fn forwarded_args(data: &[u8], separator: char) -> Vec<String> {
    let data = if separator == '|' { data.split(|b| *b == 0).next().unwrap_or_default() } else { data };
    String::from_utf8_lossy(data).split(separator).skip(2).map(str::to_string).collect()
}

#[cfg(test)]
mod tests {
    use super::{first_url, forwarded_args};

    #[test]
    fn finds_the_first_link_only() {
        assert_eq!(first_url("see HTTPS://a.test/x.zip and http://b.test"), Some("HTTPS://a.test/x.zip"));
        assert_eq!(first_url("http://a.test/1\r\nhttp://a.test/2"), Some("http://a.test/1"));
        assert_eq!(first_url("magnet:?xt=urn:btih:abc"), Some("magnet:?xt=urn:btih:abc"));
        for none in ["", "https://", "ftp://a.test/x", "file:///c:/x", "héllo wörld", "htt"] {
            assert_eq!(first_url(none), None, "{none}");
        }
    }

    #[test]
    fn reads_both_message_formats_and_survives_junk() {
        assert_eq!(forwarded_args(b"C:\\dir\0app.exe\0http://a.test/?q=a|b", '\0'), ["http://a.test/?q=a|b"]);
        assert_eq!(forwarded_args(b"C:\\dir|app.exe|--hidden\0", '|'), ["--hidden"]);
        for junk in [&b""[..], b"only", b"\xff\xfe\0"] {
            assert!(forwarded_args(junk, '\0').is_empty());
        }
    }
}
