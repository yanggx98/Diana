//! Finding, verifying, unpacking, and installing Diana releases. No networking here: the app
//! fetches release metadata and assets and hands them to the helpers in this module.

use std::{
    fmt, fs,
    io::{self, Cursor, Read as _, Write as _},
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Deserialize;
use sha2::{Digest as _, Sha256};

/// Maximum decompressed executable size accepted from a release archive (256 MiB).
pub const MAX_BINARY_SIZE: u64 = 256 * 1024 * 1024;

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

/// Supported release packaging targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    WindowsX64,
    LinuxX64,
    MacosArm64,
    MacosX64,
}

impl Platform {
    /// The platform this binary was built for, if it matches a published release target.
    pub fn current() -> Option<Self> {
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        {
            Some(Self::WindowsX64)
        }
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            Some(Self::LinuxX64)
        }
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            Some(Self::MacosArm64)
        }
        #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
        {
            Some(Self::MacosX64)
        }
        #[cfg(not(any(
            all(target_os = "windows", target_arch = "x86_64"),
            all(target_os = "linux", target_arch = "x86_64"),
            all(target_os = "macos", target_arch = "aarch64"),
            all(target_os = "macos", target_arch = "x86_64"),
        )))]
        {
            None
        }
    }

    /// Expected release archive filename for `version`.
    pub fn asset_name(self, version: Version) -> String {
        match self {
            Self::WindowsX64 => format!("Diana-{version}-windows-x64.zip"),
            Self::LinuxX64 => format!("Diana-{version}-linux-x64.tar.gz"),
            Self::MacosArm64 => format!("Diana-{version}-macos-arm64.zip"),
            Self::MacosX64 => format!("Diana-{version}-macos-x64.zip"),
        }
    }
}

impl Release {
    /// Whether this release is newer than `current`.
    pub fn is_newer_than(&self, current: Version) -> bool {
        self.version > current
    }

    /// Returns `(archive_asset, sha256_asset)` for `platform` when both are attached to the
    /// release.
    pub fn package_for(&self, platform: Platform) -> Option<(&Asset, &Asset)> {
        let archive_name = platform.asset_name(self.version);
        let checksum_name = format!("{archive_name}.sha256");
        let archive = self.assets.iter().find(|a| a.name == archive_name)?;
        let checksum = self.assets.iter().find(|a| a.name == checksum_name)?;
        Some((archive, checksum))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("the release data could not be read: {0}")]
    Json(String),
    #[error("the release tag {0:?} is not a version number")]
    BadTag(String),
    #[error("the checksum file is invalid: {0}")]
    BadChecksum(String),
    #[error("checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },
    #[error("the release archive could not be unpacked: {0}")]
    Archive(String),
    #[error("the update could not be installed: {0}")]
    Install(String),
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

/// Computes the lowercase hex SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

/// Parses a `.sha256` file (`<64-hex>  <filename>`) and verifies that any listed filename matches
/// `expected_filename`.
pub fn parse_sha256(text: &str, expected_filename: &str) -> Result<String, UpdateError> {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .ok_or_else(|| UpdateError::BadChecksum("empty checksum file".into()))?;
    let mut parts = line.split_whitespace();
    let hash = parts
        .next()
        .ok_or_else(|| UpdateError::BadChecksum("missing hash".into()))?;
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(UpdateError::BadChecksum(format!(
            "not a 64-character hex SHA-256 digest: {hash:?}"
        )));
    }
    if let Some(raw_name) = parts.next() {
        let name = raw_name.trim_start_matches('*');
        let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
        if file != expected_filename {
            return Err(UpdateError::BadChecksum(format!(
                "checksum is for {file:?}, expected {expected_filename:?}"
            )));
        }
    }
    Ok(hash.to_ascii_lowercase())
}

/// Verifies that `bytes` match `expected_hex` (case-insensitive 64-char hex SHA-256).
pub fn verify_sha256(bytes: &[u8], expected_hex: &str) -> Result<(), UpdateError> {
    let actual = sha256_hex(bytes);
    let expected = expected_hex.trim().to_ascii_lowercase();
    if actual != expected {
        return Err(UpdateError::ChecksumMismatch { expected, actual });
    }
    Ok(())
}

/// Extracts the Diana executable bytes from a verified release archive.
pub fn extract_executable(
    platform: Platform,
    archive_bytes: &[u8],
) -> Result<Vec<u8>, UpdateError> {
    match platform {
        Platform::WindowsX64 => extract_from_zip(archive_bytes, |name| {
            let normalized = name.replace('\\', "/");
            normalized.eq_ignore_ascii_case("Diana.exe")
                || normalized
                    .rsplit('/')
                    .next()
                    .is_some_and(|f| f.eq_ignore_ascii_case("Diana.exe"))
        }),
        Platform::MacosArm64 | Platform::MacosX64 => extract_from_zip(archive_bytes, |name| {
            let normalized = name.replace('\\', "/");
            normalized.ends_with("Diana.app/Contents/MacOS/Diana")
        }),
        Platform::LinuxX64 => extract_from_tar_gz(archive_bytes, |name| {
            let normalized = name.trim_start_matches("./");
            normalized == "diana" || normalized.ends_with("/diana")
        }),
    }
}

fn extract_from_zip(
    archive_bytes: &[u8],
    matches_target: impl Fn(&str) -> bool,
) -> Result<Vec<u8>, UpdateError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(archive_bytes))
        .map_err(|e| UpdateError::Archive(e.to_string()))?;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| UpdateError::Archive(e.to_string()))?;
        let Ok(name) = entry.name() else {
            continue;
        };
        if entry.is_dir() || !matches_target(&name) {
            continue;
        }
        if entry.size() > MAX_BINARY_SIZE {
            return Err(UpdateError::Archive("executable exceeds size limit".into()));
        }
        let mut out = Vec::with_capacity(entry.size().min(MAX_BINARY_SIZE) as usize);
        entry
            .take(MAX_BINARY_SIZE + 1)
            .read_to_end(&mut out)
            .map_err(|e| UpdateError::Archive(e.to_string()))?;
        if out.len() as u64 > MAX_BINARY_SIZE {
            return Err(UpdateError::Archive("executable exceeds size limit".into()));
        }
        return Ok(out);
    }
    Err(UpdateError::Archive(
        "executable not found in zip archive".into(),
    ))
}

fn extract_from_tar_gz(
    archive_bytes: &[u8],
    matches_target: impl Fn(&str) -> bool,
) -> Result<Vec<u8>, UpdateError> {
    let mut gz = flate2::read::GzDecoder::new(Cursor::new(archive_bytes));
    let mut header = [0u8; 512];
    loop {
        match read_exact_or_eof(&mut gz, &mut header)
            .map_err(|e| UpdateError::Archive(e.to_string()))?
        {
            false => break,
            true if header.iter().all(|&b| b == 0) => break,
            true => {}
        }
        let name = tar_entry_name(&header);
        let size = parse_tar_octal(&header[124..136])
            .ok_or_else(|| UpdateError::Archive("invalid tar entry size".into()))?;
        let typeflag = header[156];
        let is_file = matches!(typeflag, 0 | b'0');
        let padded = size.div_ceil(512) * 512;
        if is_file && matches_target(&name) {
            if size > MAX_BINARY_SIZE {
                return Err(UpdateError::Archive("executable exceeds size limit".into()));
            }
            let mut out = vec![0u8; size as usize];
            gz.read_exact(&mut out)
                .map_err(|e| UpdateError::Archive(e.to_string()))?;
            return Ok(out);
        }
        io::copy(&mut (&mut gz).take(padded), &mut io::sink())
            .map_err(|e| UpdateError::Archive(e.to_string()))?;
    }
    Err(UpdateError::Archive(
        "executable not found in tar.gz archive".into(),
    ))
}

fn read_exact_or_eof(reader: &mut impl io::Read, buf: &mut [u8]) -> io::Result<bool> {
    let mut offset = 0;
    while offset < buf.len() {
        let n = reader.read(&mut buf[offset..])?;
        if n == 0 {
            return if offset == 0 {
                Ok(false)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated tar header",
                ))
            };
        }
        offset += n;
    }
    Ok(true)
}

fn tar_entry_name(header: &[u8; 512]) -> String {
    let trim = |slice: &[u8]| {
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        String::from_utf8_lossy(&slice[..end]).into_owned()
    };
    let name = trim(&header[0..100]);
    let prefix = trim(&header[345..500]);
    if prefix.is_empty() {
        name
    } else {
        format!("{prefix}/{name}")
    }
}

fn parse_tar_octal(field: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(field)
        .ok()?
        .trim_matches(|c: char| c == '\0' || c.is_ascii_whitespace());
    if text.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(text, 8).ok()
}

/// Path used on Windows to park the running executable while swapping in the updated one.
pub fn old_binary_path(current_exe: &Path) -> PathBuf {
    let mut name = current_exe.file_name().unwrap_or_default().to_os_string();
    name.push(".old");
    current_exe.with_file_name(name)
}

/// Removes a leftover `.old` executable parked by a previous Windows in-app update.
pub fn cleanup_old_binary(current_exe: &Path) {
    let old = old_binary_path(current_exe);
    let _ = fs::remove_file(old);
}

/// Replaces `current_exe` with `new_binary` safely using same-directory staging.
///
/// On Windows, the running executable is renamed to `<exe>.old` before moving the new binary into
/// place (and rolled back if the second rename fails). On Unix, the staged executable is marked
/// `0o755` and atomically renamed over `current_exe`.
pub fn install_binary(current_exe: &Path, new_binary: &[u8]) -> Result<(), UpdateError> {
    let parent = current_exe
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| UpdateError::Install("cannot determine executable directory".into()))?;
    let mut staged_name = current_exe.file_name().unwrap_or_default().to_os_string();
    staged_name.push(".new");
    let staged = parent.join(staged_name);

    {
        let mut file =
            fs::File::create(&staged).map_err(|e| UpdateError::Install(e.to_string()))?;
        file.write_all(new_binary)
            .and_then(|()| file.sync_all())
            .map_err(|e| {
                let _ = fs::remove_file(&staged);
                UpdateError::Install(e.to_string())
            })?;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o755)).map_err(|e| {
            let _ = fs::remove_file(&staged);
            UpdateError::Install(e.to_string())
        })?;
        fs::rename(&staged, current_exe).map_err(|e| {
            let _ = fs::remove_file(&staged);
            UpdateError::Install(e.to_string())
        })?;
    }

    #[cfg(windows)]
    {
        let old = old_binary_path(current_exe);
        let _ = fs::remove_file(&old);
        fs::rename(current_exe, &old).map_err(|e| {
            let _ = fs::remove_file(&staged);
            UpdateError::Install(e.to_string())
        })?;
        if let Err(e) = fs::rename(&staged, current_exe) {
            let _ = fs::rename(&old, current_exe);
            let _ = fs::remove_file(&staged);
            return Err(UpdateError::Install(e.to_string()));
        }
    }

    Ok(())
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

    #[test]
    fn package_for_matches_archive_and_checksum_assets() {
        let json = r#"{
            "tag_name": "v0.3.0",
            "assets": [
                {"name": "Diana-0.3.0-windows-x64.zip", "size": 100,
                 "browser_download_url": "https://github.com/yanggx98/Diana/releases/download/v0.3.0/Diana-0.3.0-windows-x64.zip"},
                {"name": "Diana-0.3.0-windows-x64.zip.sha256", "size": 90,
                 "browser_download_url": "https://github.com/yanggx98/Diana/releases/download/v0.3.0/Diana-0.3.0-windows-x64.zip.sha256"},
                {"name": "Diana-0.3.0-linux-x64.tar.gz", "size": 100,
                 "browser_download_url": "https://github.com/yanggx98/Diana/releases/download/v0.3.0/Diana-0.3.0-linux-x64.tar.gz"}
            ]
        }"#;
        let release = parse_latest(json).unwrap().unwrap();
        let (archive, checksum) = release.package_for(Platform::WindowsX64).unwrap();
        assert_eq!(archive.name, "Diana-0.3.0-windows-x64.zip");
        assert_eq!(checksum.name, "Diana-0.3.0-windows-x64.zip.sha256");
        // missing checksum asset means not installable
        assert!(release.package_for(Platform::LinuxX64).is_none());
    }

    #[test]
    fn sha256_parsing_and_verification_detect_mismatch_and_wrong_name() {
        let payload = b"hello diana";
        let digest = sha256_hex(payload);
        let file = format!("{digest}  Diana-0.3.0-windows-x64.zip\r\n");
        let parsed = parse_sha256(&file, "Diana-0.3.0-windows-x64.zip").unwrap();
        assert_eq!(parsed, digest);
        verify_sha256(payload, &parsed).unwrap();
        assert!(matches!(
            verify_sha256(b"tampered", &parsed),
            Err(UpdateError::ChecksumMismatch { .. })
        ));
        assert!(matches!(
            parse_sha256(&file, "other.zip"),
            Err(UpdateError::BadChecksum(_))
        ));
    }

    #[test]
    fn extracts_executable_from_windows_and_macos_zips() {
        let build_zip = |path: &str, bytes: &[u8]| {
            let mut cursor = Cursor::new(Vec::new());
            {
                let mut writer = zip::ZipWriter::new(&mut cursor);
                writer
                    .start_file(path, zip::write::SimpleFileOptions::default())
                    .unwrap();
                writer.write_all(bytes).unwrap();
                writer.finish().unwrap();
            }
            cursor.into_inner()
        };

        let win_zip = build_zip("Diana-0.3.0-windows-x64/Diana.exe", b"MZ-new-diana");
        assert_eq!(
            extract_executable(Platform::WindowsX64, &win_zip).unwrap(),
            b"MZ-new-diana"
        );

        let mac_zip = build_zip(
            "Diana-0.3.0-macos-arm64/Diana.app/Contents/MacOS/Diana",
            b"MACHO-new-diana",
        );
        assert_eq!(
            extract_executable(Platform::MacosArm64, &mac_zip).unwrap(),
            b"MACHO-new-diana"
        );
    }

    #[test]
    fn extracts_executable_from_linux_tar_gz() {
        let payload = b"ELF-new-diana";
        let mut header = [0u8; 512];
        let name = b"Diana-0.3.0-linux-x64/diana";
        header[..name.len()].copy_from_slice(name);
        header[100..108].copy_from_slice(b"0000755\0");
        let size = format!("{:011o}\0", payload.len());
        header[124..136].copy_from_slice(size.as_bytes());
        header[156] = b'0';
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&header).unwrap();
        encoder.write_all(payload).unwrap();
        let pad = 512 - (payload.len() % 512);
        encoder.write_all(&vec![0u8; pad]).unwrap();
        encoder.write_all(&[0u8; 1024]).unwrap();
        let archive = encoder.finish().unwrap();

        assert_eq!(
            extract_executable(Platform::LinuxX64, &archive).unwrap(),
            payload
        );
    }

    #[test]
    fn install_binary_replaces_file_and_cleanup_removes_old() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Diana.exe");
        fs::write(&exe, b"old-binary").unwrap();
        install_binary(&exe, b"new-binary").unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new-binary");
        cleanup_old_binary(&exe);
        assert!(!old_binary_path(&exe).exists());
    }
}
