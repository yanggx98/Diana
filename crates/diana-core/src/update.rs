//! Finding out whether a newer Diana release exists. No networking here: the app fetches the
//! JSON of GitHub's "latest release" endpoint and hands it to [`parse_latest`].

use std::{fmt, time::Duration};

use serde::Deserialize;

/// The GitHub repository that publishes the releases.
pub const REPO: &str = "yanggx98/Diana";

/// How long to wait between two automatic checks.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// The address of the "latest release" data.
pub fn latest_release_api() -> String {
    format!("https://api.github.com/repos/{REPO}/releases/latest")
}

/// A release number, `major.minor.patch`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    /// Reads `1.2.3`, `v1.2.3` or `1.2` (patch 0). Anything else, such as a pre-release suffix
    /// (`1.2.3-beta.1`), gives `None`.
    pub fn parse(text: &str) -> Option<Version> {
        let text = text.trim();
        let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
        let mut parts = text.split('.');
        let mut number = || -> Option<u64> {
            let part = parts.next()?;
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            part.parse().ok()
        };
        let major = number()?;
        let minor = number()?;
        let patch = match parts.next() {
            Some(part) => {
                if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                part.parse().ok()?
            }
            None => 0,
        };
        parts.next().is_none().then_some(Version {
            major,
            minor,
            patch,
        })
    }

    /// The version this program was built as.
    pub fn current() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version {
            major: 0,
            minor: 0,
            patch: 0,
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// A file attached to a release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

/// A published release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// The tag as published (`v0.2.0`).
    pub tag: String,
    /// The release's page on GitHub (always an address inside [`REPO`]).
    pub url: String,
    /// The release notes, as written (Markdown).
    pub notes: String,
    pub assets: Vec<Asset>,
}

impl Release {
    /// Whether this release is newer than `current`.
    pub fn is_newer_than(&self, current: Version) -> bool {
        self.version > current
    }
}

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("the release data could not be read: {0}")]
    Json(String),
    #[error("the release tag {0:?} is not a version number")]
    BadTag(String),
}

#[derive(Deserialize)]
struct RawRelease {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<RawAsset>,
}

#[derive(Deserialize)]
struct RawAsset {
    name: String,
    #[serde(default)]
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// Reads the JSON of a GitHub release. A draft or a pre-release gives `Ok(None)`: updates only
/// follow stable releases.
pub fn parse_latest(json: &str) -> Result<Option<Release>, UpdateError> {
    let raw: RawRelease =
        serde_json::from_str(json).map_err(|e| UpdateError::Json(e.to_string()))?;
    if raw.draft || raw.prerelease {
        return Ok(None);
    }
    let version =
        Version::parse(&raw.tag_name).ok_or_else(|| UpdateError::BadTag(raw.tag_name.clone()))?;
    let page = format!("https://github.com/{REPO}/");
    // the page address comes from the network: only an address in our own repository is used
    let url = if raw.html_url.starts_with(&page) {
        raw.html_url
    } else {
        format!("{page}releases/tag/{}", raw.tag_name)
    };
    let assets = raw
        .assets
        .into_iter()
        .filter(|a| a.browser_download_url.starts_with(&page))
        .map(|a| Asset {
            name: a.name,
            url: a.browser_download_url,
            size: a.size,
        })
        .collect();
    Ok(Some(Release {
        version,
        tag: raw.tag_name,
        url,
        notes: raw.body.unwrap_or_default(),
        assets,
    }))
}

/// Whether an automatic check is due: never checked, a day has passed, or the clock went back
/// past the last check. Times are seconds since the Unix epoch.
pub fn check_is_due(last_checked: Option<u64>, now: u64) -> bool {
    match last_checked {
        None => true,
        Some(last) => now < last || now - last >= CHECK_INTERVAL.as_secs(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(major: u64, minor: u64, patch: u64) -> Version {
        Version {
            major,
            minor,
            patch,
        }
    }

    #[test]
    fn versions_parse_with_or_without_a_v() {
        assert_eq!(Version::parse("0.1.0"), Some(v(0, 1, 0)));
        assert_eq!(Version::parse("v1.20.3"), Some(v(1, 20, 3)));
        assert_eq!(Version::parse(" V2.0 "), Some(v(2, 0, 0)));
        for bad in [
            "",
            "v",
            "1",
            "1.2.3.4",
            "1.2.x",
            "1..2",
            "1.2.3-beta.1",
            "1.2.3+5",
            "-1.2.3",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn versions_compare_by_number_not_by_text() {
        assert!(v(0, 10, 0) > v(0, 9, 9));
        assert!(v(1, 0, 0) > v(0, 99, 99));
        assert!(v(0, 1, 1) > v(0, 1, 0));
        assert_eq!(v(0, 1, 0).to_string(), "0.1.0");
        assert_eq!(Version::current().to_string(), env!("CARGO_PKG_VERSION"));
    }

    const RELEASE: &str = r###"{
        "tag_name": "v0.2.0",
        "html_url": "https://github.com/yanggx98/Diana/releases/tag/v0.2.0",
        "body": "## Added\n- things",
        "draft": false,
        "prerelease": false,
        "assets": [
            {"name": "Diana-0.2.0-windows-x64.zip", "size": 1234,
             "browser_download_url": "https://github.com/yanggx98/Diana/releases/download/v0.2.0/Diana-0.2.0-windows-x64.zip"},
            {"name": "evil.zip", "size": 1,
             "browser_download_url": "https://example.com/evil.zip"}
        ],
        "unknown_field": 1
    }"###;

    #[test]
    fn a_release_is_read_and_foreign_assets_are_dropped() {
        let release = parse_latest(RELEASE).unwrap().unwrap();
        assert_eq!(release.version, v(0, 2, 0));
        assert_eq!(release.tag, "v0.2.0");
        assert_eq!(release.notes, "## Added\n- things");
        assert_eq!(release.assets.len(), 1);
        assert_eq!(release.assets[0].name, "Diana-0.2.0-windows-x64.zip");
        assert_eq!(release.assets[0].size, 1234);
        assert!(release.is_newer_than(v(0, 1, 0)));
        assert!(!release.is_newer_than(v(0, 2, 0)));
        assert!(!release.is_newer_than(v(0, 3, 0)));
    }

    #[test]
    fn a_page_address_outside_the_repository_is_replaced() {
        let json = r#"{"tag_name": "v0.3.0", "html_url": "https://evil.example/x"}"#;
        let release = parse_latest(json).unwrap().unwrap();
        assert_eq!(
            release.url,
            "https://github.com/yanggx98/Diana/releases/tag/v0.3.0"
        );
        assert!(release.assets.is_empty());
        assert_eq!(release.notes, "");
    }

    #[test]
    fn drafts_and_prereleases_are_ignored() {
        for flag in ["draft", "prerelease"] {
            let json = format!(r#"{{"tag_name": "v9.0.0", "{flag}": true}}"#);
            assert_eq!(parse_latest(&json).unwrap(), None, "{flag}");
        }
    }

    #[test]
    fn broken_data_is_an_error() {
        assert!(matches!(
            parse_latest("not json"),
            Err(UpdateError::Json(_))
        ));
        assert!(matches!(
            parse_latest(r#"{"message": "Not Found"}"#),
            Err(UpdateError::Json(_))
        ));
        assert!(matches!(
            parse_latest(r#"{"tag_name": "nightly"}"#),
            Err(UpdateError::BadTag(_))
        ));
    }

    #[test]
    fn a_check_is_due_after_a_day_or_when_the_clock_went_back() {
        let day = CHECK_INTERVAL.as_secs();
        assert!(check_is_due(None, 1000));
        assert!(!check_is_due(Some(1000), 1000 + day - 1));
        assert!(check_is_due(Some(1000), 1000 + day));
        assert!(check_is_due(Some(5000), 1000));
    }
}
