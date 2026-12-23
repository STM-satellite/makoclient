use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, ensure};
use mako_peakstone::store::write_atomic;
use mako_render::Attach;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::cosmetics::{
    CATEGORY_CAPE, CapeArt, Catalog as Loaded, Collection as LoadedCollection,
    Creator as LoadedCreator, CreatorLinks, HdArt, ItemMeta, Source,
};
use crate::model_cosmetics::ModelItem;

const CATALOG_URL: &str = "https://updates.makoclient.com/cosmetics/catalog.json";
const FILES_URL: &str = "https://updates.makoclient.com/cosmetics/files/";
const USER_AGENT: &str = concat!("MakoClient/", env!("CARGO_PKG_VERSION"));
const CATALOG_FILE: &str = "catalog.json";
const FILES_DIR: &str = "files";
const CATALOG_VERSION: u32 = 1;
const MAX_CATALOG_BYTES: u64 = 1024 * 1024;
const MAX_TEXTURE_BYTES: u64 = 64 * 1024;
const MAX_HD_BYTES: u64 = 8 * 1024 * 1024;
const MAX_MODEL_BYTES: u64 = mako_render::cosmetic_model::MAX_JSON_BYTES as u64;
const MODEL_SUFFIX: &str = ".json";
const MAX_BANNER_BYTES: u64 = 1024 * 1024;
const MAX_AVATAR_BYTES: u64 = 256 * 1024;
const BANNER_SIZE: (u32, u32) = (2048, 1024);
const AVATAR_SIZE: (u32, u32) = (512, 512);
const MAX_REMOTE_CAPES: usize = 256;
const MAX_COLLECTIONS: usize = 128;
const MAX_CREATORS: usize = 256;
const MAX_LIST: usize = 256;
const MAX_TAGS: usize = 16;
const MAX_ID: usize = 64;
const MAX_TAG: usize = 32;
const MAX_HD_FRAMES: u32 = 256;
const MAX_FRAME_MS: u64 = 10_000;
const MAX_PRICE: u64 = 1_000_000;
const MAX_LABEL: usize = 40;
const MAX_TITLE: usize = 60;
const MAX_HINT: usize = 120;
const MAX_ABOUT: usize = 600;
const MAX_LINK: usize = 200;
const DEFAULT_ORDER: i64 = 1000;
const LINK_HOSTS: [(&str, &[&str]); 4] = [
    (
        "youtube",
        &[
            "youtube.com",
            "www.youtube.com",
            "m.youtube.com",
            "youtu.be",
        ],
    ),
    ("tiktok", &["tiktok.com", "www.tiktok.com"]),
    ("twitch", &["twitch.tv", "www.twitch.tv"]),
    ("discord", &["discord.gg", "discord.com", "www.discord.com"]),
];

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct Catalog {
    version: u32,
    #[serde(default)]
    capes: Vec<Cape>,
    #[serde(default)]
    collections: Vec<Collection>,
    #[serde(default)]
    creators: Vec<Creator>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct Cape {
    item: String,
    label: String,
    #[serde(default)]
    hint: String,
    #[serde(default)]
    locked: String,
    #[serde(default)]
    about: String,
    #[serde(default = "default_order")]
    order: i64,
    texture: File,
    #[serde(default)]
    hd: Option<Hd>,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    added: Option<String>,
    #[serde(default)]
    creator: Option<String>,
    #[serde(default)]
    collection: Option<String>,
    #[serde(default)]
    price_coins: Option<u64>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    model: Option<File>,
    #[serde(default)]
    model_texture: Option<File>,
    #[serde(default)]
    attach: Option<String>,
    #[serde(default)]
    over_armour: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct File {
    sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct Hd {
    sha256: String,
    frame_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct Collection {
    id: String,
    title: String,
    #[serde(default)]
    subtitle: String,
    #[serde(default)]
    banner: Option<File>,
    #[serde(default)]
    items: Vec<String>,
    #[serde(default = "default_order")]
    order: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct Creator {
    id: String,
    name: String,
    #[serde(default)]
    avatar: Option<File>,
    #[serde(default)]
    banner: Option<File>,
    #[serde(default)]
    links: Links,
    #[serde(default)]
    since: Option<String>,
    #[serde(default)]
    items: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
struct Links {
    #[serde(default)]
    youtube: Option<String>,
    #[serde(default)]
    tiktok: Option<String>,
    #[serde(default)]
    twitch: Option<String>,
    #[serde(default)]
    discord: Option<String>,
}

fn default_order() -> i64 {
    DEFAULT_ORDER
}

pub fn start() {
    let dir = crate::menu::config_dir().map(|dir| dir.join("cosmetics"));
    let spawned = std::thread::Builder::new()
        .name("mako-capes".into())
        .spawn(move || run(dir));
    if let Err(error) = spawned {
        log::warn!("cannot start the cape catalog thread: {error}");
    }
}

fn run(dir: Option<PathBuf>) {
    let dir = dir.as_deref();
    if let Some(catalog) = dir.and_then(load_cached) {
        crate::cosmetics::apply_catalog(catalog);
    }
    match fetch(dir) {
        Ok(catalog) => crate::cosmetics::apply_catalog(catalog),
        Err(error) => log::info!("cannot update the cape catalog: {error:#}"),
    }
}

fn load_cached(dir: &Path) -> Option<Loaded> {
    let raw = read_limited(&dir.join(CATALOG_FILE), MAX_CATALOG_BYTES)?;
    match parse(&raw) {
        Ok(catalog) => Some(load(&catalog, |sha, limit| {
            cached_file(dir, sha, limit).ok_or_else(|| anyhow::anyhow!("{sha}.png is not cached"))
        })),
        Err(error) => {
            log::info!("ignoring the cached cape catalog: {error:#}");
            None
        }
    }
}

fn fetch(dir: Option<&Path>) -> Result<Loaded> {
    let client = reqwest::blocking::Client::builder()
        .https_only(true)
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let raw = download(&client, CATALOG_URL, MAX_CATALOG_BYTES)?;
    let catalog = parse(&raw)?;
    let loaded = load(&catalog, |sha, limit| file(&client, dir, sha, limit));
    if let Some(dir) = dir {
        if let Err(error) = write_atomic(&dir.join(CATALOG_FILE), &raw) {
            log::info!("cannot cache the cape catalog: {error}");
        }
        prune(dir, &catalog);
    }
    Ok(loaded)
}

fn parse(raw: &[u8]) -> Result<Catalog> {
    let mut catalog: Catalog = serde_json::from_slice(raw)?;
    ensure!(
        catalog.version == CATALOG_VERSION,
        "unknown cape catalog version {}",
        catalog.version
    );
    let mut seen = HashSet::new();
    catalog
        .capes
        .retain(|cape| valid(cape) && seen.insert(cape.item.clone()));
    catalog.capes.truncate(MAX_REMOTE_CAPES);
    let mut seen = HashSet::new();
    catalog.collections.retain(|collection| {
        valid_id(&collection.id)
            && !collection.title.trim().is_empty()
            && text(&collection.title, MAX_TITLE)
            && text(&collection.subtitle, MAX_HINT)
            && collection
                .banner
                .as_ref()
                .is_none_or(|f| valid_sha(&f.sha256))
            && seen.insert(collection.id.clone())
    });
    catalog.collections.truncate(MAX_COLLECTIONS);
    let mut seen = HashSet::new();
    catalog.creators.retain(|creator| {
        valid_id(&creator.id)
            && !creator.name.trim().is_empty()
            && text(&creator.name, MAX_LABEL)
            && creator.avatar.as_ref().is_none_or(|f| valid_sha(&f.sha256))
            && creator.banner.as_ref().is_none_or(|f| valid_sha(&f.sha256))
            && seen.insert(creator.id.clone())
    });
    catalog.creators.truncate(MAX_CREATORS);
    Ok(catalog)
}

fn valid(cape: &Cape) -> bool {
    crate::cosmetics::valid_item(&cape.item)
        && !cape.label.trim().is_empty()
        && text(&cape.label, MAX_LABEL)
        && text(&cape.hint, MAX_HINT)
        && text(&cape.locked, MAX_HINT)
        && text(&cape.about, MAX_ABOUT)
        && valid_sha(&cape.texture.sha256)
        && cape
            .hd
            .as_ref()
            .is_none_or(|hd| valid_sha(&hd.sha256) && (1..=MAX_FRAME_MS).contains(&hd.frame_ms))
        && cape
            .category
            .as_deref()
            .is_none_or(|c| valid_id(c) && c.len() <= MAX_TAG)
        && source(cape).is_some()
        && model_fields_ok(cape)
}

fn model_fields_ok(cape: &Cape) -> bool {
    if cape.model.is_none() && cape.model_texture.is_none() && cape.attach.is_none() {
        return true;
    }
    cape.category.as_deref().is_some_and(|c| c != CATEGORY_CAPE)
        && cape.model.as_ref().is_some_and(|f| valid_sha(&f.sha256))
        && cape
            .model_texture
            .as_ref()
            .is_some_and(|f| valid_sha(&f.sha256))
        && cape.attach.as_deref().and_then(Attach::from_name).is_some()
}

fn source(cape: &Cape) -> Option<Source> {
    let source = match cape.source.as_deref() {
        None | Some("code") => Source::Code,
        Some("coins") => Source::Coins,
        Some("free") => Source::Free,
        Some("private") => Source::Private,
        Some(_) => return None,
    };
    let priced = cape.price_coins.is_some_and(|price| price <= MAX_PRICE);
    match source {
        Source::Coins => priced.then_some(source),
        Source::Code | Source::Free | Source::Private => {
            cape.price_coins.is_none().then_some(source)
        }
    }
}

fn valid_id(id: &str) -> bool {
    (1..=MAX_ID).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

fn text(text: &str, max: usize) -> bool {
    text.chars().count() <= max && !text.chars().any(char::is_control)
}

fn valid_sha(sha: &str) -> bool {
    sha.len() == 64 && sha.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

fn date(date: Option<&str>) -> Option<Arc<str>> {
    let date = date?;
    (date.len() == 10 && date.parse::<jiff::civil::Date>().is_ok()).then(|| date.into())
}

fn link(kind: &str, url: Option<&str>) -> Option<Arc<str>> {
    let url = url?;
    let hosts = LINK_HOSTS
        .iter()
        .find(|(name, _)| *name == kind)
        .map(|(_, hosts)| *hosts)?;
    let parsed = reqwest::Url::parse(url).ok()?;
    let ok = url.len() <= MAX_LINK
        && parsed.scheme() == "https"
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.port().is_none()
        && parsed.host_str().is_some_and(|host| hosts.contains(&host));
    if !ok {
        log::info!("ignoring the {kind} link {url:?} in the cape catalog");
    }
    ok.then(|| parsed.as_str().into())
}

fn ids(list: &[String]) -> Arc<[Arc<str>]> {
    list.iter()
        .filter(|id| valid_id(id))
        .take(MAX_LIST)
        .map(|id| Arc::from(id.as_str()))
        .collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn load(catalog: &Catalog, mut get: impl FnMut(&str, u64) -> Result<Vec<u8>>) -> Loaded {
    let capes = catalog
        .capes
        .iter()
        .filter(|cape| cape.category.as_deref().is_none_or(|c| c == CATEGORY_CAPE))
        .filter_map(|cape| art(cape, &mut get))
        .collect();
    let models = catalog
        .capes
        .iter()
        .filter_map(|cape| model_item(cape, &mut get))
        .collect();
    let collections = catalog
        .collections
        .iter()
        .map(|collection| LoadedCollection {
            id: collection.id.as_str().into(),
            title: collection.title.trim().into(),
            subtitle: collection.subtitle.as_str().into(),
            banner: image(
                &mut get,
                collection.banner.as_ref(),
                MAX_BANNER_BYTES,
                BANNER_SIZE,
            ),
            items: ids(&collection.items),
            order: collection.order,
        })
        .collect();
    let creators = catalog
        .creators
        .iter()
        .map(|creator| LoadedCreator {
            id: creator.id.as_str().into(),
            name: creator.name.trim().into(),
            avatar: image(
                &mut get,
                creator.avatar.as_ref(),
                MAX_AVATAR_BYTES,
                AVATAR_SIZE,
            ),
            banner: image(
                &mut get,
                creator.banner.as_ref(),
                MAX_BANNER_BYTES,
                BANNER_SIZE,
            ),
            links: CreatorLinks {
                youtube: link("youtube", creator.links.youtube.as_deref()),
                tiktok: link("tiktok", creator.links.tiktok.as_deref()),
                twitch: link("twitch", creator.links.twitch.as_deref()),
                discord: link("discord", creator.links.discord.as_deref()),
            },
            since: date(creator.since.as_deref()),
            items: ids(&creator.items),
        })
        .collect();
    Loaded {
        capes,
        collections,
        creators,
        models,
    }
}

fn image(
    get: &mut impl FnMut(&str, u64) -> Result<Vec<u8>>,
    file: Option<&File>,
    limit: u64,
    (max_w, max_h): (u32, u32),
) -> Option<Arc<[u8]>> {
    let sha = file?.sha256.as_str();
    let bytes = get(sha, limit).and_then(|bytes| {
        let image = mako_assets::decode_png(&bytes)?;
        ensure!(
            image.width <= max_w && image.height <= max_h,
            "{sha}.png is {}x{}, larger than {max_w}x{max_h}",
            image.width,
            image.height
        );
        Ok(bytes)
    });
    match bytes {
        Ok(bytes) => Some(bytes.into()),
        Err(error) => {
            log::info!("ignoring a catalog picture: {error:#}");
            None
        }
    }
}

fn art(
    cape: &Cape,
    get: &mut impl FnMut(&str, u64) -> Result<Vec<u8>>,
) -> Option<(String, CapeArt)> {
    let texture = cape.texture.sha256.as_str();
    let png = get(texture, MAX_TEXTURE_BYTES).and_then(|bytes| {
        mako_assets::player_cape(&bytes)?;
        Ok(bytes)
    });
    let png = match png {
        Ok(png) => png,
        Err(error) => {
            log::info!("skipping the cape {}: {error:#}", cape.item);
            return None;
        }
    };
    let hd = cape.hd.as_ref().and_then(|hd| {
        let frames = get(&hd.sha256, MAX_HD_BYTES).and_then(|bytes| {
            check_frames(&bytes)?;
            Ok(bytes)
        });
        match frames {
            Ok(frames) => Some(HdArt {
                frames: frames.into(),
                frame: Duration::from_millis(hd.frame_ms),
            }),
            Err(error) => {
                log::info!("the cape {} has no HD art: {error:#}", cape.item);
                None
            }
        }
    });
    let meta = item_meta(cape, CATEGORY_CAPE);
    let art = CapeArt {
        label: cape.label.trim().into(),
        hint: cape.hint.as_str().into(),
        locked: cape.locked.as_str().into(),
        about: cape.about.as_str().into(),
        order: cape.order,
        key: format!("mako-cape-{texture}").into(),
        png: png.into(),
        hd,
        meta,
    };
    Some((cape.item.clone(), art))
}

fn item_meta(cape: &Cape, category: &str) -> ItemMeta {
    ItemMeta {
        category: category.into(),
        tags: cape
            .tags
            .iter()
            .filter(|tag| valid_id(tag) && tag.len() <= MAX_TAG)
            .take(MAX_TAGS)
            .map(|tag| Arc::from(tag.as_str()))
            .collect(),
        added: date(cape.added.as_deref()),
        creator: cape
            .creator
            .as_deref()
            .filter(|id| valid_id(id))
            .map(Arc::from),
        collection: cape
            .collection
            .as_deref()
            .filter(|id| valid_id(id))
            .map(Arc::from),
        price_coins: cape.price_coins.and_then(|price| u32::try_from(price).ok()),
        source: source(cape).unwrap_or_default(),
    }
}

fn model_item(
    cape: &Cape,
    get: &mut impl FnMut(&str, u64) -> Result<Vec<u8>>,
) -> Option<ModelItem> {
    let geometry = cape.model.as_ref()?.sha256.as_str();
    let texture = cape.model_texture.as_ref()?.sha256.as_str();
    let attach = Attach::from_name(cape.attach.as_deref()?)?;
    let art = get(texture, MAX_TEXTURE_BYTES).and_then(|png| {
        let geometry = get(&format!("{geometry}{MODEL_SUFFIX}"), MAX_MODEL_BYTES)?;
        crate::model_cosmetics::read_art(&cape.item, &geometry, &png, attach)
    });
    match art {
        Ok((model, image)) => Some(ModelItem {
            item: cape.item.as_str().into(),
            label: cape.label.trim().into(),
            hint: cape.hint.as_str().into(),
            locked: cape.locked.as_str().into(),
            about: cape.about.as_str().into(),
            order: cape.order,
            key: format!("mako-model-{texture}").into(),
            attach,
            over_armour: cape.over_armour,
            model: Arc::new(model),
            texture: Arc::new(image),
            meta: item_meta(cape, cape.category.as_deref().unwrap_or_default()),
        }),
        Err(error) => {
            log::info!("skipping the cosmetic {}: {error:#}", cape.item);
            None
        }
    }
}

fn check_frames(bytes: &[u8]) -> Result<()> {
    let image = mako_assets::decode_png(bytes)?;
    let (front_w, front_h) = mako_render::HD_CAPE_FRONT;
    ensure!(
        image.width % front_w == 0 && image.height % front_h == 0,
        "HD frames are {}x{}, not whole {front_w}x{front_h} faces",
        image.width,
        image.height
    );
    let frames = (image.width / front_w) * (image.height / front_h);
    ensure!(
        (1..=MAX_HD_FRAMES).contains(&frames),
        "HD art has {frames} frames"
    );
    Ok(())
}

fn download(client: &reqwest::blocking::Client, url: &str, limit: u64) -> Result<Vec<u8>> {
    let response = client.get(url).send()?.error_for_status()?;
    ensure!(
        response.content_length().is_none_or(|len| len <= limit),
        "{url} is too large"
    );
    let mut bytes = Vec::new();
    response.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "{url} is too large");
    Ok(bytes)
}

fn file(
    client: &reqwest::blocking::Client,
    dir: Option<&Path>,
    sha: &str,
    limit: u64,
) -> Result<Vec<u8>> {
    if let Some(bytes) = dir.and_then(|dir| cached_file(dir, sha, limit)) {
        return Ok(bytes);
    }
    let name = file_name(sha);
    let bytes = download(client, &format!("{FILES_URL}{name}"), limit)?;
    ensure!(
        sha256_hex(&bytes) == bare_sha(sha),
        "{name} does not match its SHA-256"
    );
    if let Some(dir) = dir
        && let Err(error) = write_atomic(&file_path(dir, sha), &bytes)
    {
        log::info!("cannot cache {sha}.png: {error}");
    }
    Ok(bytes)
}

fn bare_sha(name: &str) -> &str {
    name.strip_suffix(MODEL_SUFFIX).unwrap_or(name)
}

fn file_name(sha: &str) -> String {
    if sha.ends_with(MODEL_SUFFIX) {
        sha.to_string()
    } else {
        format!("{sha}.png")
    }
}

fn file_path(dir: &Path, sha: &str) -> PathBuf {
    dir.join(FILES_DIR).join(file_name(sha))
}

fn cached_file(dir: &Path, sha: &str, limit: u64) -> Option<Vec<u8>> {
    let bytes = read_limited(&file_path(dir, sha), limit)?;
    (sha256_hex(&bytes) == bare_sha(sha)).then_some(bytes)
}

fn read_limited(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

fn prune(dir: &Path, catalog: &Catalog) {
    let capes = catalog.capes.iter().flat_map(|cape| {
        std::iter::once(cape.texture.sha256.as_str())
            .chain(cape.hd.as_ref().map(|hd| hd.sha256.as_str()))
            .chain(cape.model.as_ref().map(|file| file.sha256.as_str()))
            .chain(cape.model_texture.as_ref().map(|file| file.sha256.as_str()))
    });
    let collections = catalog
        .collections
        .iter()
        .filter_map(|collection| collection.banner.as_ref());
    let creators = catalog
        .creators
        .iter()
        .flat_map(|creator| creator.avatar.iter().chain(&creator.banner));
    let keep: HashSet<&str> = capes
        .chain(collections.chain(creators).map(|file| file.sha256.as_str()))
        .collect();
    let Ok(files) = std::fs::read_dir(dir.join(FILES_DIR)) else {
        return;
    };
    for file in files.flatten() {
        let name = file.file_name();
        let Some(sha) = name.to_str().and_then(|name| {
            name.strip_suffix(".png")
                .or_else(|| name.strip_suffix(MODEL_SUFFIX))
        }) else {
            continue;
        };
        if valid_sha(sha)
            && !keep.contains(sha)
            && let Err(error) = std::fs::remove_file(file.path())
        {
            log::info!("cannot remove the old cape file {sha}.png: {error}");
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const TEXTURE: &[u8] = include_bytes!("../../mako-client-cosmetics/assets/capes/mako-beta.png");
    const FRAMES: &[u8] =
        include_bytes!("../../mako-client-cosmetics/assets/capes/mako-beta-hd.png");

    fn catalog(capes: &str) -> String {
        format!(r#"{{"version":1,"capes":[{capes}]}}"#)
    }

    fn cape(item: &str, texture: &str, hd: Option<&str>) -> String {
        let hd = hd.map_or(String::new(), |sha| {
            format!(r#","hd":{{"sha256":"{sha}","frame_ms":125}}"#)
        });
        format!(
            r#"{{"item":"{item}","label":"Test","hint":"h","locked":"l","about":"a","order":5,"texture":{{"sha256":"{texture}"}}{hd}}}"#
        )
    }

    fn files() -> impl FnMut(&str, u64) -> Result<Vec<u8>> {
        let texture = sha256_hex(TEXTURE);
        let frames = sha256_hex(FRAMES);
        move |sha: &str, limit: u64| {
            let bytes = if sha == texture {
                TEXTURE
            } else if sha == frames {
                FRAMES
            } else {
                anyhow::bail!("missing {sha}")
            };
            ensure!(bytes.len() as u64 <= limit, "too large");
            Ok(bytes.to_vec())
        }
    }

    #[test]
    fn a_valid_catalog_loads_its_capes_with_hd_art() {
        let texture = sha256_hex(TEXTURE);
        let frames = sha256_hex(FRAMES);
        let raw = catalog(&cape("test_cape", &texture, Some(&frames)));
        let capes = load(&parse(raw.as_bytes()).unwrap(), files()).capes;
        assert_eq!(capes.len(), 1);
        let (item, art) = &capes[0];
        assert_eq!(item, "test_cape");
        assert_eq!(&*art.label, "Test");
        assert_eq!(art.order, 5);
        assert_eq!(&*art.png, TEXTURE);
        assert_eq!(&*art.key, format!("mako-cape-{texture}"));
        let hd = art.hd.as_ref().unwrap();
        assert_eq!(&*hd.frames, FRAMES);
        assert_eq!(hd.frame, Duration::from_millis(125));
        assert_eq!(art.meta, ItemMeta::default());
    }

    #[test]
    fn bad_entries_are_dropped_and_the_rest_kept() {
        let texture = sha256_hex(TEXTURE);
        let frames = sha256_hex(FRAMES);
        let entries = [
            cape("good", &texture, None),
            cape("good", &texture, None),
            cape("Bad Item", &texture, None),
            cape("beta", &texture, None),
            cape("short_sha", "abc", None),
            cape("upper_sha", &texture.to_uppercase(), None),
            cape("bad_hd", &texture, Some("zz")),
            cape("missing", &"0".repeat(64), None),
            cape("hd_is_not_a_texture", &frames, None),
            cape("texture_is_not_hd", &texture, Some(&texture)),
        ];
        let parsed = parse(catalog(&entries.join(",")).as_bytes()).unwrap();
        let items: Vec<&str> = parsed.capes.iter().map(|c| c.item.as_str()).collect();
        assert_eq!(
            items,
            [
                "good",
                "missing",
                "hd_is_not_a_texture",
                "texture_is_not_hd"
            ]
        );
        let capes = load(&parsed, files()).capes;
        let loaded: Vec<(&str, bool)> = capes
            .iter()
            .map(|(item, art)| (item.as_str(), art.hd.is_some()))
            .collect();
        assert_eq!(loaded, [("good", false), ("texture_is_not_hd", false)]);
    }

    #[test]
    fn text_and_versions_are_checked() {
        assert!(parse(br#"{"version":2,"capes":[]}"#).is_err());
        assert!(parse(b"not json").is_err());
        assert!(parse(br#"{"version":1,"capes":[],"later":true}"#).is_ok());
        assert!(parse(br#"{"version":1}"#).is_ok());
        let texture = sha256_hex(TEXTURE);
        let long =
            cape("long", &texture, None).replace("\"Test\"", &format!("\"{}\"", "x".repeat(41)));
        let control = cape("control", &texture, None).replace("\"h\"", "\"a\\u0007b\"");
        let blank = cape("blank", &texture, None).replace("\"Test\"", "\"  \"");
        let raw = catalog(&[long, control, blank].join(","));
        assert!(parse(raw.as_bytes()).unwrap().capes.is_empty());
        let mut many = Vec::new();
        for n in 0..MAX_REMOTE_CAPES + 5 {
            many.push(cape(&format!("cape_{n}"), &texture, None));
        }
        let raw = catalog(&many.join(","));
        assert_eq!(parse(raw.as_bytes()).unwrap().capes.len(), MAX_REMOTE_CAPES);
    }

    #[test]
    fn store_fields_are_read_and_checked() {
        let texture = sha256_hex(TEXTURE);
        let with = |item: &str, extra: &str| {
            let base = cape(item, &texture, None);
            format!("{},{extra}}}", base.strip_suffix('}').unwrap())
        };
        let entries = [
            with(
                "sold",
                r#""category":"cape","tags":["animated","Bad Tag","hd"],"added":"2026-12-04","creator":"neo","collection":"winter","price_coins":250,"source":"coins","later":1"#,
            ),
            with("free", r#""source":"free","added":"2026-13-40""#),
            with("coins_without_price", r#""source":"coins""#),
            with("code_with_price", r#""price_coins":10"#),
            with("too_expensive", r#""source":"coins","price_coins":2000000"#),
            with("future_source", r#""source":"trade""#),
            with("wings", r#""category":"wings""#),
        ];
        let parsed = parse(catalog(&entries.join(",")).as_bytes()).unwrap();
        let items: Vec<&str> = parsed.capes.iter().map(|c| c.item.as_str()).collect();
        assert_eq!(items, ["sold", "free", "wings"]);
        let capes = load(&parsed, files()).capes;
        assert_eq!(capes.len(), 2);
        let sold = &capes[0].1.meta;
        assert_eq!(&*sold.category, "cape");
        let tags: Vec<&str> = sold.tags.iter().map(|t| &**t).collect();
        assert_eq!(tags, ["animated", "hd"]);
        assert_eq!(sold.added.as_deref(), Some("2026-12-04"));
        assert_eq!(sold.creator.as_deref(), Some("neo"));
        assert_eq!(sold.collection.as_deref(), Some("winter"));
        assert_eq!(sold.price_coins, Some(250));
        assert_eq!(sold.source, Source::Coins);
        let free = &capes[1].1.meta;
        assert_eq!(free.source, Source::Free);
        assert_eq!(free.added, None);
    }

    #[test]
    fn collections_and_creators_are_read_and_checked() {
        let banner = sha256_hex(TEXTURE);
        let raw = format!(
            r#"{{"version":1,
            "collections":[
              {{"id":"winter","title":"Winter","subtitle":"Cold capes","banner":{{"sha256":"{banner}"}},"items":["sold","Bad Id"],"order":3}},
              {{"id":"winter","title":"Again"}},
              {{"id":"Bad","title":"Bad"}},
              {{"id":"empty","title":" "}}
            ],
            "creators":[
              {{"id":"neo","name":"M00nNeo","avatar":{{"sha256":"{banner}"}},"banner":{{"sha256":"{}"}},
                "links":{{"youtube":"https://www.youtube.com/@neo","tiktok":"http://tiktok.com/@neo",
                          "twitch":"https://evil.example/twitch.tv","discord":"https://discord.gg/abc"}},
                "since":"2026-11-01","items":["sold"]}},
              {{"id":"nameless","name":""}}
            ]}}"#,
            "0".repeat(64)
        );
        let parsed = parse(raw.as_bytes()).unwrap();
        let loaded = load(&parsed, files());
        assert_eq!(loaded.collections.len(), 1);
        let winter = &loaded.collections[0];
        assert_eq!(&*winter.title, "Winter");
        assert_eq!(&*winter.subtitle, "Cold capes");
        assert_eq!(winter.banner.as_deref(), Some(TEXTURE));
        assert_eq!(winter.items.len(), 1);
        assert_eq!(winter.order, 3);
        assert_eq!(loaded.creators.len(), 1);
        let neo = &loaded.creators[0];
        assert_eq!(&*neo.name, "M00nNeo");
        assert_eq!(neo.avatar.as_deref(), Some(TEXTURE));
        assert!(neo.banner.is_none());
        assert_eq!(
            neo.links.youtube.as_deref(),
            Some("https://www.youtube.com/@neo")
        );
        assert!(neo.links.tiktok.is_none());
        assert!(neo.links.twitch.is_none());
        assert_eq!(neo.links.discord.as_deref(), Some("https://discord.gg/abc"));
        assert_eq!(neo.since.as_deref(), Some("2026-11-01"));
        assert_eq!(neo.items.len(), 1);
    }

    #[test]
    fn links_must_be_https_on_the_platform() {
        assert!(link("twitch", Some("https://www.twitch.tv/neo")).is_some());
        assert!(link("twitch", Some("https://twitch.tv:8443/neo")).is_none());
        assert!(link("twitch", Some("https://user@twitch.tv/neo")).is_none());
        assert!(link("twitch", Some("https://twitch.tv.evil.example/neo")).is_none());
        assert!(link("youtube", Some("javascript:alert(1)")).is_none());
        assert!(link("myspace", Some("https://myspace.com/neo")).is_none());
        let long = format!("https://youtu.be/{}", "a".repeat(MAX_LINK));
        assert!(link("youtube", Some(&long)).is_none());
        assert!(link("youtube", None).is_none());
    }

    #[test]
    fn files_are_cached_by_hash_and_old_ones_pruned() {
        let dir = tempfile::tempdir().unwrap();
        let texture = sha256_hex(TEXTURE);
        let old = "1".repeat(64);
        write_atomic(&file_path(dir.path(), &texture), TEXTURE).unwrap();
        write_atomic(&file_path(dir.path(), &old), b"old").unwrap();
        write_atomic(&dir.path().join(FILES_DIR).join("keep.txt"), b"x").unwrap();
        assert_eq!(
            cached_file(dir.path(), &texture, MAX_TEXTURE_BYTES).as_deref(),
            Some(TEXTURE)
        );
        assert!(cached_file(dir.path(), &old, MAX_TEXTURE_BYTES).is_none());
        assert!(cached_file(dir.path(), &texture, 10).is_none());

        let raw = catalog(&cape("cached", &texture, None));
        write_atomic(&dir.path().join(CATALOG_FILE), raw.as_bytes()).unwrap();
        let loaded = load_cached(dir.path()).unwrap();
        assert_eq!(loaded.capes.len(), 1);

        prune(dir.path(), &parse(raw.as_bytes()).unwrap());
        assert!(file_path(dir.path(), &texture).exists());
        assert!(!file_path(dir.path(), &old).exists());
        assert!(dir.path().join(FILES_DIR).join("keep.txt").exists());
    }

    #[test]
    fn the_catalog_address_is_https() {
        assert!(CATALOG_URL.starts_with("https://"));
        assert!(FILES_URL.starts_with("https://") && FILES_URL.ends_with('/'));
    }

    const HAT_GEOMETRY: &str = r#"{"format_version":"1.12.0","minecraft:geometry":[{"description":{"identifier":"geometry.t","texture_width":32,"texture_height":32},"bones":[{"name":"hat","cubes":[{"origin":[-4,32,-4],"size":[8,2,8],"uv":[0,0]}]}]}]}"#;
    const WIDE_GEOMETRY: &str = r#"{"format_version":"1.12.0","minecraft:geometry":[{"description":{"identifier":"geometry.t","texture_width":16,"texture_height":16},"bones":[{"name":"hat","cubes":[{"origin":[-4,32,-4],"size":[8,2,8],"uv":[0,0]}]}]}]}"#;

    fn hat_png() -> Vec<u8> {
        let image = mako_assets::Image {
            width: 32,
            height: 32,
            rgba: vec![255; 32 * 32 * 4],
        };
        mako_assets::encode_png(&image).unwrap()
    }

    fn hat_entry(item: &str, attach: &str, category: &str, geometry: &str) -> String {
        let texture = sha256_hex(&hat_png());
        let model = sha256_hex(geometry.as_bytes());
        format!(
            r#"{{"item":"{item}","label":"Hat","hint":"h","locked":"l","about":"a","order":5,"texture":{{"sha256":"{texture}"}},"category":"{category}","attach":"{attach}","model":{{"sha256":"{model}"}},"model_texture":{{"sha256":"{texture}"}}}}"#
        )
    }

    fn model_files(geometry: &'static str) -> impl FnMut(&str, u64) -> Result<Vec<u8>> {
        let png = hat_png();
        let texture = sha256_hex(&png);
        let model = format!("{}.json", sha256_hex(geometry.as_bytes()));
        move |name: &str, limit: u64| {
            let bytes = if name == texture {
                png.clone()
            } else if name == model {
                geometry.as_bytes().to_vec()
            } else {
                anyhow::bail!("missing {name}")
            };
            ensure!(bytes.len() as u64 <= limit, "too large");
            Ok(bytes)
        }
    }

    #[test]
    fn model_items_load_beside_the_capes_with_their_geometry_and_texture() {
        let raw = catalog(&hat_entry("test_hat", "head", "hat", HAT_GEOMETRY));
        let loaded = load(&parse(raw.as_bytes()).unwrap(), model_files(HAT_GEOMETRY));
        assert!(loaded.capes.is_empty());
        let [hat] = loaded.models.as_slice() else {
            panic!("expected one model item");
        };
        assert_eq!(&*hat.item, "test_hat");
        assert_eq!(&*hat.label, "Hat");
        assert_eq!(hat.attach, Attach::Head);
        assert!(!hat.over_armour);
        assert_eq!(hat.model.quads().len(), 6);
        assert_eq!((hat.texture.width, hat.texture.height), (32, 32));
        assert_eq!(&*hat.key, format!("mako-model-{}", sha256_hex(&hat_png())));
        assert_eq!(&*hat.meta.category, "hat");
    }

    #[test]
    fn inconsistent_model_fields_drop_the_entry() {
        let entries = [
            hat_entry("good", "head", "hat", HAT_GEOMETRY),
            hat_entry("bad_attach", "nose", "hat", HAT_GEOMETRY),
            hat_entry("as_cape", "head", "cape", HAT_GEOMETRY),
            hat_entry("no_attach", "head", "hat", HAT_GEOMETRY).replace(r#""attach":"head","#, ""),
            hat_entry("bad_sha", "head", "hat", HAT_GEOMETRY)
                .replace(&sha256_hex(HAT_GEOMETRY.as_bytes()), "abc"),
        ];
        let parsed = parse(catalog(&entries.join(",")).as_bytes()).unwrap();
        let items: Vec<&str> = parsed.capes.iter().map(|c| c.item.as_str()).collect();
        assert_eq!(items, ["good"]);
    }

    #[test]
    fn a_model_with_missing_or_mismatched_files_is_skipped() {
        let raw = catalog(&hat_entry("wide", "head", "hat", WIDE_GEOMETRY));
        let parsed = parse(raw.as_bytes()).unwrap();
        assert!(load(&parsed, model_files(WIDE_GEOMETRY)).models.is_empty());
        let raw = catalog(&hat_entry("lost", "head", "hat", HAT_GEOMETRY));
        let parsed = parse(raw.as_bytes()).unwrap();
        assert!(load(&parsed, files()).models.is_empty());
    }

    #[test]
    fn geometry_files_are_cached_pruned_and_named_by_hash() {
        let dir = tempfile::tempdir().unwrap();
        let geometry = format!("{}.json", sha256_hex(HAT_GEOMETRY.as_bytes()));
        let stale = format!("{}.json", "2".repeat(64));
        assert!(file_path(dir.path(), &geometry).ends_with(&geometry));
        write_atomic(&file_path(dir.path(), &geometry), HAT_GEOMETRY.as_bytes()).unwrap();
        write_atomic(&file_path(dir.path(), &stale), b"{}").unwrap();
        assert_eq!(
            cached_file(dir.path(), &geometry, MAX_MODEL_BYTES).as_deref(),
            Some(HAT_GEOMETRY.as_bytes())
        );
        assert!(cached_file(dir.path(), &stale, MAX_MODEL_BYTES).is_none());
        let raw = catalog(&hat_entry("kept", "head", "hat", HAT_GEOMETRY));
        prune(dir.path(), &parse(raw.as_bytes()).unwrap());
        assert!(file_path(dir.path(), &geometry).exists());
        assert!(!file_path(dir.path(), &stale).exists());
    }
}
