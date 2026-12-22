use std::io::{Cursor, Write};

use super::*;

const META: &[u8] =
    br#"{"pack":{"pack_format":1,"description":{"text":"Local","extra":[{"text":" pack"}]}}}"#;
const STONE: &str = "assets/minecraft/textures/blocks/stone.png";
const SOUNDS: &str = "assets/minecraft/sounds/example.ogg";
const LANG: &str = "assets/minecraft/lang/en_US.lang";

#[test]
fn folder_and_zip_overlay_jar_resources_in_priority_order() {
    let temp = crate::tests::TempDir::new();
    let minecraft = MinecraftDir::at(&temp.0);
    let local = minecraft.resource_pack_dir();
    let folder = local.join("A folder");
    std::fs::create_dir_all(folder.join("assets/minecraft/lang")).unwrap();
    std::fs::write(folder.join("pack.mcmeta"), META).unwrap();
    std::fs::write(folder.join(LANG), b"local=value").unwrap();

    let red_pixel = Image {
        width: 1,
        height: 1,
        rgba: vec![255, 0, 0, 255],
    };
    let png = encode_png(&red_pixel).unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (path, bytes) in [
        ("pack.mcmeta", META),
        ("pack.png", &png),
        (STONE, &png),
        (LANG, b"local=new"),
        (SOUNDS, b"sound"),
    ] {
        zip.start_file(path, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    let zip = zip.finish().unwrap().into_inner();
    std::fs::write(local.join("B archive.zip"), &zip).unwrap();
    std::fs::write(local.join("invalid.zip"), b"not a zip").unwrap();

    // The file system decides the order, like the real client.
    let mut packs = minecraft.resource_packs().unwrap();
    packs.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(packs.len(), 2);
    assert_eq!(packs[0].name, "A folder");
    assert_eq!(packs[0].description, "Local pack");
    assert_eq!(packs[1].name, "B archive.zip");
    assert_eq!(packs[1].icon.as_deref(), Some(&red_pixel));
    assert_eq!(
        ResourcePack::from_zip("Server".into(), zip).unwrap().format,
        1
    );
    crate::tests::write_jar(&temp.0, "test", &[(LANG, b"base=value".to_vec())]);

    let mut jar = minecraft.version("test").unwrap().with_packs(packs.clone());
    assert_eq!(jar.read(LANG).unwrap(), b"local=new");
    assert_eq!(
        jar.read_layers(LANG).unwrap(),
        [
            b"base=value".to_vec(),
            b"local=value".to_vec(),
            b"local=new".to_vec()
        ]
    );
    let atlas = jar.block_atlas().unwrap();
    assert_eq!(atlas.image, red_pixel);

    let store = AssetStore::from_index(br#"{"objects":{}}"#, temp.0.join("objects"))
        .unwrap()
        .with_packs(packs);
    assert!(store.contains("minecraft/sounds/example.ogg"));
    assert_eq!(
        store.read("minecraft/sounds/example.ogg").unwrap(),
        b"sound"
    );
}

#[test]
fn a_pack_adds_normal_and_specular_textures_to_the_jar_blocks() {
    let temp = crate::tests::TempDir::new();
    let minecraft = MinecraftDir::at(&temp.0);
    let pixel = |rgba: [u8; 4]| {
        encode_png(&Image {
            width: 1,
            height: 1,
            rgba: rgba.to_vec(),
        })
        .unwrap()
    };
    let blocks = "assets/minecraft/textures/blocks";
    crate::tests::write_jar(
        &temp.0,
        "test",
        &[
            (&format!("{blocks}/dirt.png"), pixel([1, 1, 1, 255])),
            (STONE, pixel([2, 2, 2, 255])),
        ],
    );
    let root = minecraft.resource_pack_dir().join("PBR");
    std::fs::create_dir_all(root.join(blocks)).unwrap();
    std::fs::write(root.join("pack.mcmeta"), META).unwrap();
    for (name, rgba) in [("stone_n", [1, 2, 3, 4]), ("stone_s", [5, 6, 7, 8])] {
        std::fs::write(root.join(format!("{blocks}/{name}.png")), pixel(rgba)).unwrap();
    }

    let plain = minecraft.version("test").unwrap().block_atlas().unwrap();
    assert!(plain.normals.is_none() && plain.specular.is_none());

    let packs = minecraft.resource_packs().unwrap();
    let mut jar = minecraft.version("test").unwrap().with_packs(packs);
    let decoded = jar.decode_block_textures().unwrap();
    for atlas in [
        jar.block_atlas_from(&decoded).unwrap(),
        jar.block_atlas().unwrap(),
        jar.block_atlas_with_entities().unwrap(),
    ] {
        assert_eq!(atlas.image, plain.image);
        assert_eq!(atlas.tiles, plain.tiles);
        // Dirt is the first pixel and stone the second; the lower row is not used.
        let normals = atlas.normals.unwrap();
        assert_eq!((normals.width, normals.height), (2, 2));
        assert_eq!(normals.rgba[..4], FLAT_NORMAL);
        assert_eq!(normals.rgba[4..8], [1, 2, 3, 4]);
        assert_eq!(normals.rgba[8..], FLAT_NORMAL.repeat(2));
        let specular = atlas.specular.unwrap();
        assert_eq!((specular.width, specular.height), (2, 2));
        assert_eq!(specular.rgba[..4], NO_SPECULAR);
        assert_eq!(specular.rgba[4..8], [5, 6, 7, 8]);
        assert_eq!(specular.rgba[8..], NO_SPECULAR.repeat(2));
    }
}

#[test]
fn pack_rejects_invalid_metadata_and_paths() {
    let temp = crate::tests::TempDir::new();
    let root = temp.0.join("pack");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("pack.mcmeta"), b"{}").unwrap();
    assert!(ResourcePack::open(&root).is_err());

    std::fs::write(root.join("pack.mcmeta"), META).unwrap();
    std::fs::write(temp.0.join("outside"), b"out").unwrap();
    let pack = ResourcePack::open(&root).unwrap();
    for path in [
        "../outside",
        "/outside",
        "C:/outside",
        r"..\outside",
        "file:stream",
    ] {
        assert!(pack.read(path).is_err(), "{path}");
    }
}
