use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::mpsc::{Receiver, Sender, channel};

use mako_assets::Image;
use mako_peakstone::http::Http;
use mako_peakstone::mods::{self, Folders};
use mako_render::Renderer;

use crate::importer::{PEAKSTONE_ICON_BASE, PEAKSTONE_ICON_SLOTS, decode_client_icon, fit_icon};
use crate::peakstone_mods::GAME_VERSION;

const MAX_EDGE: u32 = 1024;
const MAX_BYTES: usize = 1024 * 1024;

type Loaded = (String, Option<Image>);

#[derive(Debug)]
pub struct CatalogIcons {
    slots: HashMap<String, u16>,
    images: Vec<(u16, Image)>,
    stale: bool,
    asked: HashSet<String>,
    next: u16,
    tx: Sender<Loaded>,
    rx: Receiver<Loaded>,
}

impl Default for CatalogIcons {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            slots: HashMap::new(),
            images: Vec::new(),
            stale: false,
            asked: HashSet::new(),
            next: 0,
            tx,
            rx,
        }
    }
}

impl CatalogIcons {
    pub fn slot(&self, id: &str) -> Option<u16> {
        self.slots.get(id).copied()
    }

    pub fn request<'a>(&mut self, folders: &Folders, ids: impl Iterator<Item = &'a str>) {
        let wanted: Vec<String> = ids
            .filter(|id| !self.slots.contains_key(*id) && self.asked.insert((*id).to_owned()))
            .map(str::to_owned)
            .collect();
        if wanted.is_empty() {
            return;
        }
        let folders = folders.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let http = Http::new(concat!("MakoClient/", env!("MAKO_RELEASE_VERSION"))).ok();
            for id in wanted {
                let image = http
                    .as_ref()
                    .and_then(|http| mods::icon(&folders, http, &id, false, GAME_VERSION))
                    .and_then(|bytes| decode(&bytes));
                if tx.send((id, image)).is_err() {
                    break;
                }
            }
        });
    }

    pub fn reupload(&mut self) {
        self.stale = true;
    }

    pub fn pump(&mut self, renderer: &Renderer) {
        self.upload_stale(&mut |slot, image| renderer.set_server_icon(slot, image));
        while let Ok((id, image)) = self.rx.try_recv() {
            match image {
                Some(image) => self.place(renderer, id, &image),
                None => {
                    self.asked.remove(&id);
                }
            }
        }
    }

    pub fn place(&mut self, renderer: &Renderer, id: String, image: &Image) {
        self.place_with(
            &mut |slot, image| renderer.set_server_icon(slot, image),
            id,
            image,
        );
    }

    fn upload_stale(&mut self, upload: &mut dyn FnMut(u16, &Image) -> bool) {
        if std::mem::take(&mut self.stale) {
            for (slot, image) in &self.images {
                upload(*slot, image);
            }
        }
    }

    fn place_with(
        &mut self,
        upload: &mut dyn FnMut(u16, &Image) -> bool,
        id: String,
        image: &Image,
    ) {
        if self.next >= PEAKSTONE_ICON_SLOTS || self.slots.contains_key(&id) {
            return;
        }
        let slot = PEAKSTONE_ICON_BASE + self.next;
        if upload(slot, image) {
            self.images.push((slot, image.clone()));
            self.next += 1;
            self.slots.insert(id, slot);
        }
    }
}

pub(crate) fn decode(bytes: &[u8]) -> Option<Image> {
    if mods::image_mime(bytes)? == "image/webp" {
        decode_webp(bytes)
    } else {
        decode_client_icon(bytes)
    }
}

fn decode_webp(bytes: &[u8]) -> Option<Image> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(bytes)).ok()?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || width > MAX_EDGE || height > MAX_EDGE {
        return None;
    }
    let alpha = decoder.has_alpha();
    let mut data = vec![0; decoder.output_buffer_size()?];
    decoder.read_image(&mut data).ok()?;
    let rgba = if alpha {
        data
    } else {
        data.as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[r, g, b]| [r, g, b, 255])
            .collect()
    };
    fit_icon(&Image {
        width,
        height,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(edge: u32) -> Image {
        Image {
            width: edge,
            height: edge,
            rgba: [30, 140, 200, 255].repeat((edge * edge) as usize),
        }
    }

    #[test]
    fn png_icons_are_fitted_to_the_slot_size() {
        let png = mako_assets::encode_png(&solid(128)).unwrap();
        let image = decode(&png).unwrap();
        assert_eq!((image.width, image.height), (64, 64));
    }

    #[test]
    fn unknown_or_broken_bytes_give_no_icon() {
        assert!(decode(b"not an image").is_none());
        assert!(decode(&[0xff, 0xd8, 0xff, 0x00]).is_none());
        assert!(decode(b"\x89PNG\r\n\x1a\nbroken").is_none());
    }

    #[test]
    fn placed_icons_are_uploaded_again() {
        let mut icons = CatalogIcons::default();
        let mut uploads = Vec::new();
        let mut upload = |slot: u16, _: &Image| {
            uploads.push(slot);
            true
        };
        icons.place_with(&mut upload, "mod".into(), &solid(64));
        icons.upload_stale(&mut upload);
        icons.reupload();
        icons.upload_stale(&mut upload);
        icons.upload_stale(&mut upload);
        assert_eq!(uploads, vec![PEAKSTONE_ICON_BASE; 2]);
    }
}
