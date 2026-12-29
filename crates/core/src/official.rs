//! Official mirrors, found by themselves. Some projects answer a normal
//! download link by sending you to one mirror, and publish the whole list,
//! with the file's checksum, next to it: `<link>.meta4`. Using several at once
//! avoids being stuck with a slow one, and the checksum shows that every piece
//! was right.
//!
//! Only projects known to offer this are asked, so no other site gets an
//! extra request. Left out on purpose: Fedora, whose lists ask for one
//! connection (`maxconnections="1"`), and openSUSE, where the one mirror it
//! picks measured faster than several (12.9 against 4.5 MB/s).

use crate::metalink::{self, Metalink};
use std::time::Duration;
use swiftdl_engine::{Client, Url};

const PROJECTS: &[&str] = &["download.documentfoundation.org"];
/// The best of the list; the rest are further away.
const MAX_MIRRORS: usize = 8;
const TIMEOUT: Duration = Duration::from_secs(4);
const MAX_LIST: u64 = 1024 * 1024;

/// Where `url`'s mirror list is, when its project publishes one.
fn list_address(url: &str) -> Option<String> {
    let u = Url::parse(url).ok()?;
    let known = u.scheme() == "https" && u.query().is_none() && PROJECTS.contains(&u.host_str()?);
    (known && !u.path().ends_with('/') && !metalink::is_metalink(url)).then(|| format!("{}.meta4", url.split('#').next().unwrap_or(url)))
}

/// Keeps what is safe to use without asking: secure addresses, one per host,
/// and only with a checksum to check the result against.
fn usable(list: Metalink) -> Option<Metalink> {
    list.sha256.as_ref().filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let mut hosts = std::collections::HashSet::new();
    let urls: Vec<String> = list
        .urls
        .into_iter()
        .filter(|u| Url::parse(u).is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some_and(|h| hosts.insert(h.to_string()))))
        .take(MAX_MIRRORS)
        .collect();
    (!urls.is_empty()).then_some(Metalink { urls, ..list })
}

/// The official mirrors and checksum for `url`. `None` when there are none or
/// the list can't be had quickly; the download then goes on without.
pub async fn find(client: &Client, url: &str) -> Option<Metalink> {
    let address = list_address(url)?;
    let fetch = async {
        let resp = client.get(address).send().await.ok()?.error_for_status().ok()?;
        if resp.content_length().is_some_and(|n| n > MAX_LIST) {
            return None;
        }
        resp.text().await.ok()
    };
    usable(metalink::parse(&tokio::time::timeout(TIMEOUT, fetch).await.ok()??).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_only_projects_that_publish_lists() {
        assert_eq!(list_address("https://download.documentfoundation.org/a/b.iso").as_deref(), Some("https://download.documentfoundation.org/a/b.iso.meta4"));
        for other in [
            "https://example.com/b.iso",
            "http://download.documentfoundation.org/a/b.iso",
            "https://download.documentfoundation.org/a/",
            "https://download.documentfoundation.org/a/b.iso.meta4",
            "https://download.documentfoundation.org/a/b.iso?token=1",
            "https://download.documentfoundation.org.evil.example/b.iso",
        ] {
            assert_eq!(list_address(other), None, "{other}");
        }
    }

    #[test]
    fn uses_only_secure_mirrors_and_only_with_a_checksum() {
        let list = |sha: Option<String>| Metalink {
            name: "b.iso".into(),
            size: Some(1),
            sha256: sha,
            urls: ["https://a.example/b", "http://plain.example/b", "https://a.example/again", "https://c.example/b"].map(String::from).to_vec(),
        };
        assert_eq!(usable(list(Some("ab".repeat(32)))).unwrap().urls, ["https://a.example/b", "https://c.example/b"]);
        assert!(usable(list(None)).is_none());
        assert!(usable(list(Some("short".into()))).is_none());
    }

    /// Needs the internet: `cargo test -p swiftdl-app official -- --ignored`
    #[tokio::test]
    #[ignore]
    async fn finds_real_mirrors() {
        let client = swiftdl_engine::build_client().unwrap();
        let found = find(&client, "https://download.documentfoundation.org/libreoffice/stable/26.8.4/win/x86_64/LibreOffice_26.8.4_Win_x86-64.msi").await.unwrap();
        assert!(found.urls.len() > 1, "{found:?}");
    }
}
