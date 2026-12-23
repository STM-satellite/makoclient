//! The `lightmap` texture of shader packs: the light of every pair of block and sky light levels.

use crate::daylight::Lighting;
use crate::queue_gate::GatedQueue;

/// One texel for each light level, 0 to 15.
pub(crate) const LIGHTMAP_SIZE: u32 = 16;

const BYTES_PER_TEXEL: u32 = 4;

/// Block light goes to the right and sky light down, 0 to 15.
fn texels(lighting: &Lighting) -> Vec<u8> {
    let mut out = Vec::with_capacity((LIGHTMAP_SIZE * LIGHTMAP_SIZE * BYTES_PER_TEXEL) as usize);
    for sky in 0..LIGHTMAP_SIZE as u8 {
        for block in 0..LIGHTMAP_SIZE as u8 {
            let color = lighting.light(sky, block);
            out.extend(color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8));
            out.push(255);
        }
    }
    out
}

/// What the texture holds, to skip uploads that would change nothing.
#[derive(Default)]
struct Contents {
    lighting: Option<Lighting>,
    /// Empty until the first upload.
    texels: Vec<u8>,
}

impl Contents {
    /// Takes over the light of this frame; returns whether the texels have to be uploaded.
    fn refresh(&mut self, lighting: &Lighting) -> bool {
        if self.lighting.as_ref() == Some(lighting) {
            return false;
        }
        self.lighting = Some(*lighting);
        let texels = texels(lighting);
        let changed = texels != self.texels;
        self.texels = texels;
        changed
    }
}

/// The 16x16 `lightmap` texture of shader packs (`LIGHTMAP_BINDING` of mako-shaderpack).
pub(crate) struct Lightmap {
    view: wgpu::TextureView,
    contents: Contents,
}

impl Lightmap {
    pub fn new(device: &wgpu::Device) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lightmap"),
            size: wgpu::Extent3d {
                width: LIGHTMAP_SIZE,
                height: LIGHTMAP_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        Self {
            view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
            contents: Contents::default(),
        }
    }

    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    /// Uploads the light of this frame if it changed since the last upload; returns whether it
    /// did. An unchanged `lighting` costs one comparison, and a change too small for the 8 bit
    /// texels is not uploaded.
    pub fn update(&mut self, queue: &GatedQueue, lighting: &Lighting) -> bool {
        if !self.contents.refresh(lighting) {
            return false;
        }
        queue.write_texture(
            self.view.texture().as_image_copy(),
            &self.contents.texels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(LIGHTMAP_SIZE * BYTES_PER_TEXEL),
                rows_per_image: Some(LIGHTMAP_SIZE),
            },
            wgpu::Extent3d {
                width: LIGHTMAP_SIZE,
                height: LIGHTMAP_SIZE,
                depth_or_array_layers: 1,
            },
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(texels: &[u8], block: usize, sky: usize) -> [u8; 4] {
        let start = (sky * LIGHTMAP_SIZE as usize + block) * 4;
        std::array::from_fn(|channel| texels[start + channel])
    }

    #[test]
    fn block_light_goes_right_and_sky_light_down() {
        let noon = texels(&Lighting::FULL);
        assert_eq!(noon.len(), 1024);
        assert!(noon.chunks(4).all(|texel| texel[3] == 255));
        assert!(at(&noon, 0, 15)[0] > 240, "the sky is bright at noon");
        let torch = at(&noon, 8, 0);
        assert!(torch[0] > torch[2], "torches are warm");
        assert!(at(&noon, 0, 0)[0] < 20, "no light is dark");
    }

    #[test]
    fn night_darkens_sky_light_but_not_block_light() {
        let noon = texels(&Lighting::FULL);
        let night = texels(&Lighting {
            sun: 0.0,
            ..Lighting::FULL
        });
        assert!(at(&night, 0, 15)[0] < at(&noon, 0, 15)[0] / 2);
        for block in 0..16 {
            assert_eq!(at(&night, block, 0), at(&noon, block, 0));
        }
    }

    #[test]
    fn flicker_changes_block_light_only() {
        let steady = texels(&Lighting::FULL);
        let flickering = texels(&Lighting {
            flicker: 0.5,
            ..Lighting::FULL
        });
        assert!(at(&flickering, 8, 0)[0] > at(&steady, 8, 0)[0]);
        for sky in 0..16 {
            assert_eq!(at(&flickering, 0, sky), at(&steady, 0, sky));
        }
    }

    #[test]
    fn gamma_and_night_vision_brighten_the_dark_corner() {
        let dark = at(&texels(&Lighting::FULL), 0, 0)[0];
        let gamma = texels(&Lighting {
            gamma: 1.0,
            ..Lighting::FULL
        });
        let seeing = texels(&Lighting {
            night_vision: 1.0,
            ..Lighting::FULL
        });
        assert!(at(&gamma, 0, 0)[0] > dark);
        assert!(at(&seeing, 0, 0)[0] > dark);
    }

    #[test]
    fn only_visible_changes_are_dirty() {
        let mut contents = Contents::default();
        assert!(contents.refresh(&Lighting::FULL), "the first is dirty");
        assert!(!contents.refresh(&Lighting::FULL), "the same is clean");
        let night = Lighting {
            sun: 0.0,
            ..Lighting::FULL
        };
        assert!(contents.refresh(&night), "a change is dirty");
        assert_eq!(contents.texels, texels(&night));
        let nearly = Lighting {
            flicker: 1e-7,
            ..night
        };
        assert_ne!(nearly, night);
        assert!(!contents.refresh(&nearly), "too small for 8 bits is clean");
        assert_eq!(contents.lighting, Some(nearly));
    }
}
