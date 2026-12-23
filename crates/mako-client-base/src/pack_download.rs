use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use mako_assets::ResourcePack;
use reqwest::Url;
use sha1::{Digest, Sha1};

use crate::pack_cache::PackCache;

/// The largest server resource pack the client downloads: 250 MiB, as vanilla since 1.18
/// (minecraft.wiki, Server.properties, `resource-pack`).
pub const MAX_DOWNLOAD: u64 = 250 * 1024 * 1024;
pub const CACHE_LIMIT: u64 = 512 * 1024 * 1024;
const CACHE_FOLDER: &str = "server-resource-packs";

pub fn cache_folder(client_cache: &Path) -> PathBuf {
    client_cache.join(CACHE_FOLDER)
}

pub fn http_url(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
}

pub fn checked_hash(hash: &str) -> Option<String> {
    (hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| hash.to_ascii_lowercase())
}

pub(crate) fn valid_hash(bytes: &[u8], hash: &str) -> bool {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    Sha1::digest(bytes)
        .iter()
        .flat_map(|&byte| [HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 15)]])
        .eq(hash.bytes())
}

pub fn download(
    address: &str,
    hash: &str,
    cache: Option<&Path>,
    cancelled: &AtomicBool,
    progress: &dyn Fn(u64, Option<u64>),
) -> Result<ResourcePack> {
    let url = Url::parse(address)
        .ok()
        .filter(http_url)
        .context("invalid resource pack URL")?;
    let hash = checked_hash(hash);
    let cached = cache
        .zip(hash.as_deref())
        .map(|(dir, hash)| (PackCache::new(dir, CACHE_LIMIT, MAX_DOWNLOAD), hash));
    if let Some((cache, hash)) = &cached
        && let Some(bytes) = cache.load(hash)
    {
        return ResourcePack::from_zip("Server Resource Pack".into(), bytes)
            .context("cannot open cached resource pack");
    }
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(900))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 || !http_url(attempt.url()) {
                attempt.error("resource pack redirect rejected")
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|_| anyhow::anyhow!("cannot start resource pack download"))?;
    let mut response = client
        .get(url)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|_| anyhow::anyhow!("resource pack HTTP request failed"))?;
    ensure!(
        response
            .content_length()
            .is_none_or(|len| len <= MAX_DOWNLOAD),
        "resource pack exceeds the 250 MiB download limit"
    );
    let length = response.content_length();
    progress(0, length);
    let mut bytes = Vec::new();
    let mut buffer = [0; 32 * 1024];
    loop {
        ensure!(
            !cancelled.load(Ordering::Relaxed),
            "resource pack download cancelled"
        );
        let count = response
            .read(&mut buffer)
            .map_err(|_| anyhow::anyhow!("resource pack download was interrupted"))?;
        if count == 0 {
            break;
        }
        ensure!(
            (bytes.len() + count) as u64 <= MAX_DOWNLOAD,
            "resource pack exceeds the 250 MiB download limit"
        );
        bytes.extend_from_slice(&buffer[..count]);
        progress(bytes.len() as u64, length);
    }
    ensure!(
        hash.as_ref().is_none_or(|hash| valid_hash(&bytes, hash)),
        "resource pack SHA-1 does not match"
    );
    if let Some((cache, hash)) = &cached
        && let Err(error) = cache.store(hash, &bytes)
    {
        log::warn!("cannot cache resource pack: {error:#}");
    }
    let pack = ResourcePack::from_zip("Server Resource Pack".into(), bytes)
        .context("cannot open downloaded resource pack")?;
    Ok(pack)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_http_and_https_without_credentials_are_allowed() {
        for (address, allowed) in [
            ("https://example.com/r.zip?signature=opaque", true),
            ("http://127.0.0.1:8080/r.zip", true),
            ("https://name:password@example.com/r.zip", false),
            ("file:///r.zip", false),
            ("level://world/resources.zip", false),
        ] {
            assert_eq!(
                Url::parse(address).ok().is_some_and(|url| http_url(&url)),
                allowed
            );
        }
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn downloads_and_caches_a_pack_only_after_the_hash_matches() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let bytes = include_bytes!("../tests/fixtures/resource-pack.zip");
        let digest = Sha1::digest(bytes);
        let hash: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = format!("http://{}/pack.zip", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&mut stream);
                loop {
                    let mut line = String::new();
                    let count = reader.read_line(&mut line).unwrap();
                    if count == 0 || line == "\r\n" {
                        break;
                    }
                }
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    bytes.len()
                )
                .unwrap();
                stream.write_all(bytes).unwrap();
            }
        });
        let cache = tempfile::tempdir().unwrap();
        let cancelled = AtomicBool::new(false);
        let wrong = "0".repeat(40);
        assert!(download(&address, &wrong, Some(cache.path()), &cancelled, &|_, _| {}).is_err());
        assert!(!cache.path().join(&wrong).exists());
        let pack = download(&address, &hash, Some(cache.path()), &cancelled, &|_, _| {}).unwrap();
        assert_eq!(pack.description, "Resource pack download test");
        worker.join().unwrap();
        let other_server = "http://127.0.0.1:9/other-name.zip";
        assert!(
            download(
                other_server,
                &hash,
                Some(cache.path()),
                &cancelled,
                &|_, _| {}
            )
            .is_ok()
        );
        assert!(download(other_server, &hash, None, &cancelled, &|_, _| {}).is_err());
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn corrupt_cached_pack_is_downloaded_again() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let bytes = include_bytes!("../tests/fixtures/resource-pack.zip");
        let digest = Sha1::digest(bytes);
        let hash: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = format!("http://{}/pack.zip", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&mut stream);
            loop {
                let mut line = String::new();
                let count = reader.read_line(&mut line).unwrap();
                if count == 0 || line == "\r\n" {
                    break;
                }
            }
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )
            .unwrap();
            stream.write_all(bytes).unwrap();
        });
        let cache = tempfile::tempdir().unwrap();
        std::fs::write(cache.path().join(&hash), &bytes[..bytes.len() / 2]).unwrap();
        let cancelled = AtomicBool::new(false);
        let pack = download(&address, &hash, Some(cache.path()), &cancelled, &|_, _| {}).unwrap();
        assert_eq!(pack.description, "Resource pack download test");
        worker.join().unwrap();
        assert_eq!(std::fs::read(cache.path().join(&hash)).unwrap(), bytes);
    }

    #[test]
    fn the_pack_cache_stays_inside_the_client_cache() {
        let client = Path::new("cache").join("mako-client");
        assert_eq!(cache_folder(&client), client.join("server-resource-packs"));
    }

    #[test]
    fn cache_keys_require_a_full_hex_digest() {
        let sha = "da39a3ee5e6b4b0d3255bfef95601890afd80709";
        assert_eq!(checked_hash(&sha.to_uppercase()).as_deref(), Some(sha));
        assert!(valid_hash(&[], sha));
        assert!(!valid_hash(b"other", sha));
        assert_eq!(checked_hash("../anything"), None);
        assert_eq!(checked_hash(""), None);
    }
}
