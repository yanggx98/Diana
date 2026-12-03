//! Background web metadata fetching, SSRF validation, and local disk caching for link cards.
//!
//! All cached binaries live under `<vault>/.diana/cache/cards/` and metadata rows live in
//! `<vault>/.diana/diana.db`. Neither touches the user's note folder or `assets/`.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Read as _, Write as _},
    net::ToSocketAddrs as _,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use diana_core::{
    CachedLinkPreview, VaultDb,
    card::{self, PageMetadata},
};
use gpui::RenderImage;
use tempfile::NamedTempFile;

const FETCH_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_REDIRECTS: u32 = 5;
const MAX_HTML_BYTES: u64 = 512 * 1024;
const MAX_IMAGE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_CONCURRENT: usize = 3;
const FAILED_RETRY_COOLDOWN: Duration = Duration::from_secs(300);
const USER_AGENT: &str = concat!("Diana/", env!("CARGO_PKG_VERSION"));

const IMAGE_EXTS: &[&str] = &["png", "jpg", "webp", "gif", "ico", "bmp"];

/// Decoded image ready for GPUI painting.
#[derive(Clone)]
pub(crate) struct CardImage {
    pub data: Arc<RenderImage>,
}

/// Visual state of a card's metadata fetch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FetchState {
    Idle,
    Loading,
    Failed,
}

/// Per-editor runtime state for link card metadata fetches and cached cover/favicon images.
#[derive(Default)]
pub(crate) struct CardStore {
    pub vault_root: Option<PathBuf>,
    pub db: Option<VaultDb>,
    pub allow_network: bool,
    pub revision: u64,
    in_flight_meta: HashSet<String>,
    failed_meta: HashMap<String, Instant>,
    in_flight_images: HashSet<String>,
    failed_images: HashSet<String>,
    /// URL -> local path under `<vault>/.diana/cache/cards/` once downloaded or found on disk.
    image_paths: HashMap<String, PathBuf>,
    /// URL -> decoded GPUI image.
    images: HashMap<String, CardImage>,
}

impl CardStore {
    pub fn set_vault(&mut self, vault_root: Option<PathBuf>, db: Option<VaultDb>) {
        if self.vault_root != vault_root {
            self.vault_root = vault_root;
            self.db = db;
            self.image_paths.clear();
            self.images.clear();
            self.in_flight_meta.clear();
            self.failed_meta.clear();
            self.in_flight_images.clear();
            self.failed_images.clear();
            self.revision += 1;
        } else {
            self.db = db;
        }
    }

    pub fn set_allow_network(&mut self, allow: bool) {
        if self.allow_network != allow {
            self.allow_network = allow;
            if allow {
                self.failed_images.clear();
            }
            self.revision += 1;
        }
    }

    pub fn fetch_state(&self, url: &str) -> FetchState {
        if self.in_flight_meta.contains(url) {
            FetchState::Loading
        } else if self
            .failed_meta
            .get(url)
            .is_some_and(|at| at.elapsed() < FAILED_RETRY_COOLDOWN)
        {
            FetchState::Failed
        } else {
            FetchState::Idle
        }
    }

    pub fn image(&self, url: &str) -> Option<&CardImage> {
        self.images.get(url)
    }

    pub fn image_path(&self, url: &str) -> Option<&PathBuf> {
        self.image_paths.get(url)
    }

    pub fn set_decoded_image(&mut self, url: &str, img: CardImage) -> bool {
        let same = self
            .images
            .get(url)
            .is_some_and(|cur| Arc::ptr_eq(&cur.data, &img.data));
        if !same {
            self.images.insert(url.to_owned(), img);
            self.revision += 1;
        }
        !same
    }

    pub fn mark_image_failed(&mut self, url: &str) {
        if self.failed_images.insert(url.to_owned()) {
            self.revision += 1;
        }
    }

    /// Checks disk cache for an image URL without hitting the network. Returns `true` if a
    /// background download should be started.
    pub fn ensure_image_path(&mut self, url: &str) -> bool {
        if self.image_paths.contains_key(url)
            || self.in_flight_images.contains(url)
            || self.failed_images.contains(url)
        {
            return false;
        }
        let Some(root) = self.vault_root.as_deref() else {
            return false;
        };
        if let Some(existing) = cached_image_path(root, url) {
            self.image_paths.insert(url.to_owned(), existing);
            self.revision += 1;
            return false;
        }
        if !self.allow_network || self.in_flight_images.len() >= MAX_CONCURRENT {
            return false;
        }
        self.in_flight_images.insert(url.to_owned());
        true
    }

    pub fn finish_image(&mut self, url: String, result: Result<PathBuf, &'static str>) {
        self.in_flight_images.remove(&url);
        match result {
            Ok(path) => {
                self.failed_images.remove(&url);
                self.image_paths.insert(url, path);
            }
            Err(_) => {
                self.failed_images.insert(url);
            }
        }
        self.revision += 1;
    }

    /// Returns `true` if a metadata fetch should be queued for `url`.
    pub fn start_meta(&mut self, url: &str, force: bool) -> bool {
        if !force && !self.allow_network {
            return false;
        }
        if self.in_flight_meta.contains(url) {
            return false;
        }
        if !force {
            if self.in_flight_meta.len() >= MAX_CONCURRENT {
                return false;
            }
            if self
                .failed_meta
                .get(url)
                .is_some_and(|at| at.elapsed() < FAILED_RETRY_COOLDOWN)
            {
                return false;
            }
        } else {
            self.failed_meta.remove(url);
            self.failed_images.clear();
        }
        self.in_flight_meta.insert(url.to_owned());
        self.revision += 1;
        true
    }

    pub fn finish_meta(&mut self, url: &str, ok: bool) {
        self.in_flight_meta.remove(url);
        if ok {
            self.failed_meta.remove(url);
        } else {
            self.failed_meta.insert(url.to_owned(), Instant::now());
        }
        self.revision += 1;
    }

    /// Clears all in-memory state (e.g. after the user clears the card cache in Settings).
    pub fn reset_cache(&mut self) {
        self.image_paths.clear();
        self.images.clear();
        self.failed_meta.clear();
        self.failed_images.clear();
        self.revision += 1;
    }
}

/// Directory storing cached cover images and favicons: `<vault>/.diana/cache/cards`.
pub(crate) fn cache_dir(vault_root: &Path) -> PathBuf {
    vault_root.join(".diana").join("cache").join("cards")
}

/// Finds an already-cached image file for `url` on disk, if any.
pub(crate) fn cached_image_path(vault_root: &Path, url: &str) -> Option<PathBuf> {
    let dir = cache_dir(vault_root);
    let key = card::cache_key(url);
    for ext in IMAGE_EXTS {
        let p = dir.join(format!("{key}.{ext}"));
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Deletes all cached card images and metadata rows for the vault.
pub(crate) fn clear_cache(vault_root: &Path, db: Option<&VaultDb>) {
    let dir = cache_dir(vault_root);
    let _ = fs::remove_dir_all(&dir);
    if let Some(db) = db {
        let _ = db.clear_link_previews();
    }
}

/// Fetches HTML metadata for `url`, consulting `db` first unless `force` is true.
pub(crate) fn fetch_metadata(
    url: &str,
    db: Option<&VaultDb>,
    force: bool,
) -> Result<PageMetadata, &'static str> {
    if !force
        && let Some(db) = db
        && let Ok(Some(cached)) = db.link_preview(url)
        && !cached.failed
        && cached.title.is_some()
    {
        return Ok(PageMetadata {
            title: cached.title,
            desc: cached.desc,
            image: cached.image_url,
            favicon: cached.favicon_url,
        });
    }

    let fetched = fetch_page_metadata_network(url);
    if let Some(db) = db {
        let entry = match &fetched {
            Ok(meta) => CachedLinkPreview {
                url: url.to_owned(),
                title: meta.title.clone(),
                desc: meta.desc.clone(),
                image_url: meta.image.clone(),
                favicon_url: meta.favicon.clone(),
                image_file: None,
                favicon_file: None,
                failed: false,
                fetched_at: 0,
            },
            Err(_) => CachedLinkPreview {
                url: url.to_owned(),
                failed: true,
                ..Default::default()
            },
        };
        let _ = db.set_link_preview(&entry);
    }
    fetched
}

fn fetch_page_metadata_network(url: &str) -> Result<PageMetadata, &'static str> {
    let (final_url, content_type, bytes) = fetch_bytes(
        url,
        MAX_HTML_BYTES,
        "text/html,application/xhtml+xml;q=0.9,*/*;q=0.5",
    )?;
    if let Some(ct) = content_type.as_deref() {
        let lower = ct.to_ascii_lowercase();
        if !lower.contains("text/html")
            && !lower.contains("application/xhtml")
            && !lower.contains("text/plain")
        {
            return Err("not html");
        }
    }
    let html = String::from_utf8_lossy(&bytes);
    Ok(card::parse_html_metadata(&html, &final_url))
}

/// Downloads an image URL to `<vault>/.diana/cache/cards/<hash>.<ext>` (reusing an existing
/// cached file if present).
pub(crate) fn download_image_to_cache(
    vault_root: &Path,
    url: &str,
) -> Result<PathBuf, &'static str> {
    if let Some(existing) = cached_image_path(vault_root, url) {
        return Ok(existing);
    }
    let (_final_url, _ct, bytes) = fetch_bytes(
        url,
        MAX_IMAGE_BYTES,
        "image/webp,image/png,image/jpeg,image/gif,image/x-icon,*/*;q=0.5",
    )?;
    let ext = detect_image_ext(&bytes).ok_or("unsupported image")?;
    let dir = cache_dir(vault_root);
    fs::create_dir_all(&dir).map_err(|_| "cache dir error")?;
    let target = dir.join(format!("{}.{ext}", card::cache_key(url)));
    let mut tmp = NamedTempFile::new_in(&dir).map_err(|_| "temp file error")?;
    tmp.write_all(&bytes).map_err(|_| "write error")?;
    tmp.persist(&target).map_err(|_| "persist error")?;
    Ok(target)
}

fn verify_url_ssrf(url: &str) -> Result<(), &'static str> {
    if !card::is_safe_http_url(url) {
        return Err("blocked url");
    }
    let host = card::extract_host(url).ok_or("invalid host")?;
    let port: u16 = if url.trim().starts_with("http://") {
        80
    } else {
        443
    };
    let addrs = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|_| "dns failed")?;
    let mut any = false;
    for addr in addrs {
        any = true;
        if !card::is_public_ip(addr.ip()) {
            return Err("private ip");
        }
    }
    if !any {
        return Err("no dns results");
    }
    Ok(())
}

fn fetch_bytes(
    start_url: &str,
    max_bytes: u64,
    accept: &str,
) -> Result<(String, Option<String>, Vec<u8>), &'static str> {
    let agent = ureq::AgentBuilder::new()
        .timeout(FETCH_TIMEOUT)
        .redirects(0)
        .build();
    let mut current = start_url.trim().to_owned();
    for _ in 0..=MAX_REDIRECTS {
        verify_url_ssrf(&current)?;
        let resp = match agent
            .get(&current)
            .set("User-Agent", USER_AGENT)
            .set("Accept", accept)
            .call()
        {
            Ok(r) => r,
            Err(ureq::Error::Status(code, r)) if (300..400).contains(&code) => {
                let loc = r.header("location").ok_or("redirect without location")?;
                current = card::resolve_url(&current, loc).ok_or("bad redirect")?;
                continue;
            }
            Err(_) => return Err("request failed"),
        };
        let status = resp.status();
        if (300..400).contains(&status) {
            let loc = resp.header("location").ok_or("redirect without location")?;
            current = card::resolve_url(&current, loc).ok_or("bad redirect")?;
            continue;
        }
        if !(200..300).contains(&status) {
            return Err("http error");
        }
        let ct = resp.header("content-type").map(ToOwned::to_owned);
        let mut buf = Vec::new();
        resp.into_reader()
            .take(max_bytes + 1)
            .read_to_end(&mut buf)
            .map_err(|_| "read failed")?;
        if buf.len() as u64 > max_bytes {
            buf.truncate(max_bytes as usize);
        }
        return Ok((current, ct, buf));
    }
    Err("too many redirects")
}

fn detect_image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        Some("png")
    } else if bytes.len() >= 3 && &bytes[..3] == b"\xFF\xD8\xFF" {
        Some("jpg")
    } else if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        Some("gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else if bytes.len() >= 4 && &bytes[..4] == b"\x00\x00\x01\x00" {
        Some("ico")
    } else if bytes.len() >= 2 && &bytes[..2] == b"BM" {
        Some("bmp")
    } else {
        None
    }
}
