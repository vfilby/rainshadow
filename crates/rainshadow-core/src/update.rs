//! Is there a newer rainshadow? Every build on main is published as a GitHub release
//! (`.github/workflows/desktop.yml`); this asks GitHub for the latest one. The caller
//! compares versions (`rainshadow_version::is_newer`) and decides what to tell the user.
//!
//! The request goes to api.github.com, not to any rainshadow server, and carries nothing
//! about the user: GitHub sees an IP address and a `rainshadow/<version>` user agent. The
//! desktop app makes it only while Settings → Check for updates is on.

use std::time::Duration;

use serde::Deserialize;

use crate::transport::{TransportError, check_server_url, tls_config};

/// GitHub's "latest release" (drafts and pre-releases excluded).
pub const LATEST_RELEASE_URL: &str = "https://api.github.com/repos/vfilby/rainshadow/releases/latest";
/// Where release pages live; a release URL from anywhere else is refused.
pub const RELEASES_PAGE: &str = "https://github.com/vfilby/rainshadow/releases/";
/// Point the check at another URL serving the same JSON (testing). Its release links are
/// then accepted from that host too.
pub const UPDATE_URL_ENV: &str = "RAINSHADOW_UPDATE_URL";

/// The newest published release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// The version, without the tag's `v`.
    pub version: String,
    /// Its release page, with the downloads.
    pub url: String,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
}

/// Fetch the latest release (None: nothing published yet). `user_agent` is required by
/// GitHub (`rainshadow/0.2.17`).
pub async fn latest_release(user_agent: &str) -> Result<Option<Release>, TransportError> {
    let override_url = std::env::var(UPDATE_URL_ENV).ok().filter(|u| !u.is_empty());
    let url = override_url.as_deref().unwrap_or(LATEST_RELEASE_URL);
    check_server_url(origin(url).as_deref().map_or(url, |o| o.trim_end_matches('/')))?;
    let http = reqwest::Client::builder()
        .use_preconfigured_tls(tls_config()?)
        .https_only(override_url.is_none())
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(10))
        .user_agent(user_agent)
        .build()
        .map_err(|e| TransportError::Network(format!("HTTP client setup: {e}")))?;
    let r = http
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| TransportError::Network(format!("checking for updates: {e}")))?;
    if r.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !r.status().is_success() {
        return Err(TransportError::Network(format!("checking for updates: GitHub said {}", r.status())));
    }
    let body = r
        .bytes()
        .await
        .map_err(|e| TransportError::Network(format!("checking for updates: {e}")))?;
    let page_prefix = match &override_url {
        Some(u) => origin(u).unwrap_or_default(),
        None => RELEASES_PAGE.to_string(),
    };
    parse_release(&body, &page_prefix).map(Some)
}

/// Parse GitHub's release JSON; `html_url` must start with `page_prefix`.
pub fn parse_release(body: &[u8], page_prefix: &str) -> Result<Release, TransportError> {
    let gh: GhRelease = serde_json::from_slice(body)
        .map_err(|e| TransportError::Protocol(format!("update check: unexpected reply: {e}")))?;
    let version = gh.tag_name.trim_start_matches('v').to_string();
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+');
    if version.is_empty() || !version.chars().all(plain) {
        return Err(TransportError::Protocol(format!("update check: odd tag {:?}", gh.tag_name)));
    }
    if page_prefix.is_empty() || !gh.html_url.starts_with(page_prefix) {
        return Err(TransportError::Protocol(format!("update check: release page {:?} isn't on GitHub", gh.html_url)));
    }
    Ok(Release { version, url: gh.html_url })
}

/// `scheme://host[:port]/` of a URL.
fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split('/').next()?;
    Some(format!("{scheme}://{host}/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_release() {
        let body = br#"{"tag_name":"v0.2.17","html_url":"https://github.com/vfilby/rainshadow/releases/tag/v0.2.17","draft":false,"assets":[]}"#;
        assert_eq!(
            parse_release(body, RELEASES_PAGE).unwrap(),
            Release { version: "0.2.17".into(), url: "https://github.com/vfilby/rainshadow/releases/tag/v0.2.17".into() }
        );
    }

    #[test]
    fn refuses_other_pages_and_odd_tags() {
        let elsewhere = br#"{"tag_name":"v9.9.9","html_url":"https://evil.example/download"}"#;
        assert!(parse_release(elsewhere, RELEASES_PAGE).is_err());
        let odd = br#"{"tag_name":"v1 <b>","html_url":"https://github.com/vfilby/rainshadow/releases/tag/x"}"#;
        assert!(parse_release(odd, RELEASES_PAGE).is_err());
        assert!(parse_release(b"not json", RELEASES_PAGE).is_err());
        let local = br#"{"tag_name":"v1.0.0","html_url":"http://127.0.0.1:9/r/1"}"#;
        assert!(parse_release(local, &origin("http://127.0.0.1:9/latest").unwrap()).is_ok());
    }

    /// Talks to GitHub: `cargo test -p rainshadow-core -- --ignored live_latest_release`.
    #[tokio::test]
    #[ignore]
    async fn live_latest_release() {
        println!("{:?}", latest_release("rainshadow/test").await.unwrap());
    }
}
