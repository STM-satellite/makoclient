use bytemuck::{Pod, Zeroable};

pub const POS_BITS: u32 = 9;
pub const POS_MASK: u32 = (1 << POS_BITS) - 1;
pub const Y_SHIFT: u32 = 9;
pub const Z_SHIFT: u32 = 18;
pub const CORNER_SHIFT: u32 = 27;
pub const FACE_SHIFT: u32 = 29;
pub const TILE_BITS: u32 = 12;
pub const TILE_MASK: u32 = (1 << TILE_BITS) - 1;
pub const OVERLAY_SHIFT: u32 = 12;
pub const TINT_SHIFT: u32 = 24;
pub const TINT_MASK: u32 = 0xF;
pub const TINT_LOW_BITS: u32 = 4;
pub const TINT_HIGH_SHIFT: u32 = 30;
pub const TINT_HIGH_MASK: u32 = 3;
pub const TINT_TOP_BIT: u32 = 6;
pub const TINT_TOP_SHIFT: u32 = 31;
pub const TINT_SLOTS: usize = 1 << 7;
pub const ROT_SHIFT: u32 = 28;
pub const ROT_MASK: u32 = 3;
pub const LIGHT_MASK: u32 = 0xFF;
pub const BLOCK_LIGHT_SHIFT: u32 = 8;
pub const AO_SHIFT: u32 = 16;
pub const AO_MASK: u32 = 7;
pub const FACE_CROSS: u32 = 6;
pub const POS_SCALE: u32 = 16;
pub const FACE_MODEL: u32 = 7;
pub const MODEL_FRACTION_BITS: u32 = 3;
pub const MODEL_BIAS: u32 = 16 << MODEL_FRACTION_BITS;
pub const MODEL_UV_SHIFT: u32 = 12;
pub const MODEL_V_SHIFT: u32 = 19;
pub const MODEL_UV_MASK: u32 = 0x7F;
pub const MODEL_TINT_SHIFT: u32 = 26;
pub const MODEL_FRACTION_SHIFT: u32 = 19;
pub const MODEL_SHADE_SHIFT: u32 = 28;
pub const MODEL_NO_SHADE: u32 = 6;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Pod, Zeroable)]
pub struct PackedVertex {
    pub w0: u32,
    pub w1: u32,
    pub w2: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VertexFields {
    pub x: u32,
    pub y: u32,
    pub z: u32,
    pub corner: u32,
    pub face: u32,
    pub tile: u32,
    pub overlay: u32,
    pub tint: u32,
    pub rotation: u32,
    pub sky: u32,
    pub block: u32,
    pub ao: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelVertexFields {
    pub x: u32,
    pub y: u32,
    pub z: u32,
    pub u: u32,
    pub v: u32,
    pub tile: u32,
    pub tint: u32,
    pub shade: u32,
    pub sky: u32,
    pub block: u32,
    pub ao: u32,
}

impl PackedVertex {
    pub const fn pack_model(f: ModelVertexFields) -> Self {
        let frac = MODEL_FRACTION_BITS;
        let mask = (1 << frac) - 1;
        Self {
            w0: ((f.x >> frac) & POS_MASK)
                | (((f.y >> frac) & POS_MASK) << Y_SHIFT)
                | (((f.z >> frac) & POS_MASK) << Z_SHIFT)
                | (FACE_MODEL << FACE_SHIFT),
            w1: (f.tile & TILE_MASK)
                | ((f.u & MODEL_UV_MASK) << MODEL_UV_SHIFT)
                | ((f.v & MODEL_UV_MASK) << MODEL_V_SHIFT)
                | ((f.tint & TINT_MASK) << MODEL_TINT_SHIFT)
                | (((f.tint >> TINT_LOW_BITS) & TINT_HIGH_MASK) << TINT_HIGH_SHIFT),
            w2: (f.sky & LIGHT_MASK)
                | ((f.block & LIGHT_MASK) << BLOCK_LIGHT_SHIFT)
                | ((f.ao & AO_MASK) << AO_SHIFT)
                | ((f.x & mask) << MODEL_FRACTION_SHIFT)
                | ((f.y & mask) << (MODEL_FRACTION_SHIFT + frac))
                | ((f.z & mask) << (MODEL_FRACTION_SHIFT + 2 * frac))
                | ((f.shade & 7) << MODEL_SHADE_SHIFT)
                | (((f.tint >> TINT_TOP_BIT) & 1) << TINT_TOP_SHIFT),
        }
    }

    pub const fn is_model(self) -> bool {
        (self.w0 >> FACE_SHIFT) & 7 == FACE_MODEL
    }

    pub const fn unpack_model(self) -> ModelVertexFields {
        let frac = MODEL_FRACTION_BITS;
        let mask = (1 << frac) - 1;
        ModelVertexFields {
            x: ((self.w0 & POS_MASK) << frac) | ((self.w2 >> MODEL_FRACTION_SHIFT) & mask),
            y: (((self.w0 >> Y_SHIFT) & POS_MASK) << frac)
                | ((self.w2 >> (MODEL_FRACTION_SHIFT + frac)) & mask),
            z: (((self.w0 >> Z_SHIFT) & POS_MASK) << frac)
                | ((self.w2 >> (MODEL_FRACTION_SHIFT + 2 * frac)) & mask),
            u: (self.w1 >> MODEL_UV_SHIFT) & MODEL_UV_MASK,
            v: (self.w1 >> MODEL_V_SHIFT) & MODEL_UV_MASK,
            tile: self.w1 & TILE_MASK,
            tint: ((self.w1 >> MODEL_TINT_SHIFT) & TINT_MASK)
                | (((self.w1 >> TINT_HIGH_SHIFT) & TINT_HIGH_MASK) << TINT_LOW_BITS)
                | ((self.w2 >> TINT_TOP_SHIFT) << TINT_TOP_BIT),
            shade: (self.w2 >> MODEL_SHADE_SHIFT) & 7,
            sky: self.w2 & LIGHT_MASK,
            block: (self.w2 >> BLOCK_LIGHT_SHIFT) & LIGHT_MASK,
            ao: (self.w2 >> AO_SHIFT) & AO_MASK,
        }
    }

    pub fn model_position(self) -> [f32; 3] {
        let f = self.unpack_model();
        let scale = (POS_SCALE << MODEL_FRACTION_BITS) as f32;
        [f.x, f.y, f.z].map(|v| (v as f32 - MODEL_BIAS as f32) / scale)
    }

    pub const fn pack(f: VertexFields) -> Self {
        Self {
            w0: (f.x & POS_MASK)
                | ((f.y & POS_MASK) << Y_SHIFT)
                | ((f.z & POS_MASK) << Z_SHIFT)
                | ((f.corner & 3) << CORNER_SHIFT)
                | ((f.face & 7) << FACE_SHIFT),
            w1: (f.tile & TILE_MASK)
                | ((f.overlay & TILE_MASK) << OVERLAY_SHIFT)
                | ((f.tint & TINT_MASK) << TINT_SHIFT)
                | ((f.rotation & ROT_MASK) << ROT_SHIFT)
                | (((f.tint >> TINT_LOW_BITS) & TINT_HIGH_MASK) << TINT_HIGH_SHIFT),
            w2: (f.sky & LIGHT_MASK)
                | ((f.block & LIGHT_MASK) << BLOCK_LIGHT_SHIFT)
                | ((f.ao & AO_MASK) << AO_SHIFT)
                | (((f.tint >> TINT_TOP_BIT) & 1) << TINT_TOP_SHIFT),
        }
    }

    pub const fn unpack(self) -> VertexFields {
        VertexFields {
            x: self.w0 & POS_MASK,
            y: (self.w0 >> Y_SHIFT) & POS_MASK,
            z: (self.w0 >> Z_SHIFT) & POS_MASK,
            corner: (self.w0 >> CORNER_SHIFT) & 3,
            face: (self.w0 >> FACE_SHIFT) & 7,
            tile: self.w1 & TILE_MASK,
            overlay: (self.w1 >> OVERLAY_SHIFT) & TILE_MASK,
            tint: ((self.w1 >> TINT_SHIFT) & TINT_MASK)
                | (((self.w1 >> TINT_HIGH_SHIFT) & TINT_HIGH_MASK) << TINT_LOW_BITS)
                | ((self.w2 >> TINT_TOP_SHIFT) << TINT_TOP_BIT),
            rotation: (self.w1 >> ROT_SHIFT) & ROT_MASK,
            sky: self.w2 & LIGHT_MASK,
            block: (self.w2 >> BLOCK_LIGHT_SHIFT) & LIGHT_MASK,
            ao: (self.w2 >> AO_SHIFT) & AO_MASK,
        }
    }

    pub fn local_position(self) -> [f32; 3] {
        let f = self.unpack();
        let s = POS_SCALE as f32;
        let bias = if f.face == FACE_CROSS { s } else { 0.0 };
        [
            (f.x as f32 - bias) / s,
            f.y as f32 / s,
            (f.z as f32 - bias) / s,
        ]
    }
}

pub fn corner_uv(face: u32, corner: u32) -> [f32; 2] {
    let hi = ((corner >> 1) & 1) as f32;
    let lo = (((corner + 1) >> 1) & 1) as f32;
    match face {
        0 => [lo, 1.0 - hi],
        1 => [lo, hi],
        _ => [hi, lo],
    }
}

pub fn rotate_uv(uv: [f32; 2], rotation: u32) -> [f32; 2] {
    let [u, v] = uv;
    match rotation & 3 {
        1 => [v, 1.0 - u],
        2 => [1.0 - u, 1.0 - v],
        3 => [1.0 - v, u],
        _ => [u, v],
    }
}

pub fn face_shade(face: u32) -> f32 {
    match face {
        1 => 0.5,
        2 | 3 => 0.8,
        4 | 5 => 0.6,
        _ => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertex_is_twelve_bytes() {
        assert_eq!(std::mem::size_of::<PackedVertex>(), 12);
    }

    #[test]
    fn pack_unpack_round_trip() {
        for &(x, y, z) in &[(0, 0, 0), (256, 256, 256), (17, 200, 3), (511, 1, 77)] {
            for corner in 0..4 {
                for face in 0..7 {
                    let f = VertexFields {
                        x,
                        y,
                        z,
                        corner,
                        face,
                        tile: 1023 + face,
                        overlay: 4095 - corner,
                        tint: 127 - corner * 37,
                        rotation: (corner + face) & 3,
                        sky: 240 - corner * 4,
                        block: 17 + face,
                        ao: corner + face % 2,
                    };
                    assert_eq!(PackedVertex::pack(f).unpack(), f);
                }
            }
        }
    }

    #[test]
    fn known_word_layout() {
        let v = PackedVertex::pack(VertexFields {
            x: 1,
            y: 2,
            z: 3,
            corner: 3,
            face: 5,
            tile: 7,
            overlay: 9,
            tint: 2,
            rotation: 3,
            sky: 200,
            block: 33,
            ao: 3,
        });
        assert_eq!(v.w0, 1 | (2 << 9) | (3 << 18) | (3 << 27) | (5 << 29));
        assert_eq!(v.w1, 7 | (9 << 12) | (2 << 24) | (3 << 28));
        assert_eq!(v.w2, 200 | (33 << 8) | (3 << 16));
        assert_eq!(v.local_position(), [1.0 / 16.0, 2.0 / 16.0, 3.0 / 16.0]);
    }

    #[test]
    fn high_tint_bits_live_in_the_top_of_w1_for_both_layouts() {
        let plain = PackedVertex::pack(VertexFields {
            x: 0,
            y: 0,
            z: 0,
            corner: 0,
            face: 0,
            tile: 0,
            overlay: 0,
            tint: 0x75,
            rotation: 1,
            sky: 0,
            block: 0,
            ao: 0,
        });
        assert_eq!(plain.w1, (5 << 24) | (1 << 28) | (3 << 30));
        assert_eq!(plain.w2, 1 << 31);
        assert_eq!(plain.unpack().tint, 0x75);
        let model = PackedVertex::pack_model(ModelVertexFields {
            x: 0,
            y: 0,
            z: 0,
            u: 0,
            v: 0,
            tile: 0,
            tint: 0x75,
            shade: 0,
            sky: 0,
            block: 0,
            ao: 0,
        });
        assert_eq!(model.w1, (5 << 26) | (3 << 30));
        assert_eq!(model.w2, 1 << 31);
        assert_eq!(model.unpack_model().tint, 0x75);
        assert_eq!(TINT_SLOTS, 128);
    }

    #[test]
    fn rotation_stays_in_the_top_two_bits_of_w1() {
        for rotation in 0..4 {
            let v = PackedVertex::pack(VertexFields {
                x: 0,
                y: 0,
                z: 0,
                corner: 0,
                face: 0,
                tile: 0xFFF,
                overlay: 0xFFF,
                tint: 0xF,
                rotation,
                sky: 0,
                block: 0,
                ao: 0,
            });
            assert_eq!(v.unpack().rotation, rotation);
            assert_eq!(v.w1 & 0x0FFF_FFFF, 0x0FFF_FFFF);
            assert_eq!(v.w1 >> 30, 0);
        }
    }

    #[test]
    fn model_vertex_round_trips_and_keeps_the_fraction_bits() {
        for &(x, y, z) in &[(0, 0, 0), (129, 2047, 4095), (7, 8, 9), (2204, 300, 1025)] {
            let f = ModelVertexFields {
                x,
                y,
                z,
                u: 64,
                v: 33,
                tile: 1023,
                tint: 105,
                shade: 6,
                sky: 252,
                block: 17,
                ao: 3,
            };
            let packed = PackedVertex::pack_model(f);
            assert!(packed.is_model());
            assert_eq!(packed.unpack_model(), f);
        }
        let plain = PackedVertex::pack(VertexFields {
            x: 1,
            y: 1,
            z: 1,
            corner: 0,
            face: 6,
            tile: 1,
            overlay: 0,
            tint: 0,
            rotation: 0,
            sky: 0,
            block: 0,
            ao: 0,
        });
        assert!(!plain.is_model());
    }

    #[test]
    fn model_position_removes_the_bias() {
        let v = PackedVertex::pack_model(ModelVertexFields {
            x: MODEL_BIAS + 4 * 16 * 8,
            y: MODEL_BIAS - 4,
            z: MODEL_BIAS,
            u: 0,
            v: 0,
            tile: 0,
            tint: 0,
            shade: 0,
            sky: 0,
            block: 0,
            ao: 0,
        });
        assert_eq!(v.model_position(), [4.0, -4.0 / 128.0, 0.0]);
    }

    #[test]
    fn rotate_uv_cycles_the_unit_square() {
        let uv = [0.25, 0.75];
        assert_eq!(rotate_uv(uv, 0), uv);
        assert_eq!(rotate_uv(uv, 4), uv);
        let mut seen = vec![uv];
        for r in 1..4 {
            let next = rotate_uv(uv, r);
            assert!(!seen.contains(&next));
            seen.push(next);
        }
        assert_eq!(rotate_uv(rotate_uv(uv, 1), 3), uv);
        assert_eq!(rotate_uv(uv, 2), [0.75, 0.25]);
    }

    #[test]
    fn shader_uses_the_same_layout() {
        let src = include_str!("shader.wgsl");
        for needle in [
            "w0 & 0x1FFu",
            "(w0 >> 9u) & 0x1FFu",
            "(w0 >> 18u) & 0x1FFu",
            "(w0 >> 27u) & 3u",
            "(w0 >> 29u) & 7u",
            "vec3<f32>(16.0, 0.0, 16.0), face == 6u",
            "w1 & 0xFFFu",
            "(w1 >> 12u) & 0xFFFu",
            "(w1 >> 24u) & 0xFu",
            "(w1 >> 28u) & 3u",
            "(w1 >> 30u) & 3u",
            "(w1 >> 26u) & 0xFu",
            "palettes[base + index]",
            "(w2 >> 31u) << 6u",
            "w2 & 0xFFu",
            "(w2 >> 8u) & 0xFFu",
            "(w2 >> 16u) & 7u",
            "1.0 / 16.0",
        ] {
            assert!(src.contains(needle), "{needle}");
        }
    }

    #[test]
    fn shader_parses_and_validates() {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};
        let module = wgpu::naga::front::wgsl::parse_str(include_str!("shader.wgsl")).unwrap();
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap();
        let names: Vec<_> = module
            .entry_points
            .iter()
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["vs_main", "fs_opaque", "fs_cutout", "fs_translucent"]
        );
    }

    #[test]
    fn corner_uvs_cover_the_unit_square() {
        for face in 0..6 {
            let mut seen: Vec<[u32; 2]> = (0..4)
                .map(|c| corner_uv(face, c).map(|v| v as u32))
                .collect();
            seen.sort_unstable();
            assert_eq!(seen, vec![[0, 0], [0, 1], [1, 0], [1, 1]]);
        }
        assert_eq!(corner_uv(2, 0), [0.0, 0.0]);
        assert_eq!(corner_uv(2, 2), [1.0, 1.0]);
        assert_eq!(corner_uv(0, 0), [0.0, 1.0]);
    }
}
