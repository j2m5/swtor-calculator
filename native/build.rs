use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

fn build_app_icon(out: &Path, windows: bool) {
    use image::codecs::ico::{IcoEncoder, IcoFrame};
    use image::imageops::{resize, FilterType::Lanczos3};

    println!("cargo:rerun-if-changed=assets/icon.png");
    let mut source = image::open("assets/icon.png")
        .expect("read app icon")
        .into_rgba8();
    assert_eq!(source.width(), source.height(), "app icon must be square");
    // Filter premultiplied colors so the transparent margin cannot leave dark fringes.
    for pixel in source.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        for color in &mut pixel.0[..3] {
            *color = ((u16::from(*color) * alpha + 127) / 255) as u8;
        }
    }
    let master = resize(&source, 256, 256, Lanczos3);
    let frame = |size| {
        let mut pixels = resize(&master, size, size, Lanczos3);
        for pixel in pixels.pixels_mut() {
            let alpha = u16::from(pixel[3]);
            if alpha > 0 && alpha < 255 {
                for color in &mut pixel.0[..3] {
                    *color = ((u16::from(*color) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
        }
        pixels
    };
    if windows {
        let sizes = [
            16, 20, 24, 28, 32, 36, 40, 48, 56, 64, 72, 80, 96, 112, 128, 160, 192, 256,
        ];
        let frames: Vec<_> = sizes
            .into_iter()
            .map(|size| {
                IcoFrame::as_png(
                    frame(size).as_raw(),
                    size,
                    size,
                    image::ExtendedColorType::Rgba8,
                )
                .expect("encode application icon frame")
            })
            .collect();
        let file = fs::File::create(out.join("app.ico")).expect("create Windows app icon");
        IcoEncoder::new(file)
            .encode_images(&frames)
            .expect("write Windows app icon");
    } else {
        frame(128)
            .save(out.join("window-icon.png"))
            .expect("write desktop window icon");
    }
}

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    let windows = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    build_app_icon(&out, windows);
    if windows {
        println!("cargo:rerun-if-env-changed=SWTOR_UPDATE_PUBLIC_KEY_FILE");
        let public_key = env::var_os("SWTOR_UPDATE_PUBLIC_KEY_FILE").map(|path| {
            let path = PathBuf::from(path);
            println!("cargo:rerun-if-changed={}", path.display());
            let key = fs::read(&path).expect("read update public key");
            assert_eq!(key.len(), 32, "expected a raw 32-byte Ed25519 public key");
            key
        });
        fs::write(
            out.join("update-public-key.bin"),
            public_key.unwrap_or_default(),
        )
        .expect("embed update public key");
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon(
            out.join("app.ico")
                .to_str()
                .expect("UTF-8 build output path"),
        );
        let product_name = "SWTOR Gear Calculator";
        resource.set("ProductName", product_name);
        resource.set("FileDescription", product_name);
        if !env!("CARGO_PKG_VERSION_PRE").is_empty() {
            resource.set_version_info(
                winresource::VersionInfo::FILEFLAGS,
                winresource::VersionInfo::VS_FF_PRERELEASE,
            );
        }
        resource
            .compile()
            .expect("embed Windows icon and version information");
    }

    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/slint-project.json", config)
        .expect("compile calculator window");

    // Both game tables refer to the same artwork by filename. Embed each icon once.
    let mut icons = BTreeSet::new();
    for path in ["data/catalog.json", "data/buffs.json"] {
        println!("cargo:rerun-if-changed={path}");
        let rows: Vec<serde_json::Value> =
            serde_json::from_slice(&fs::read(path).expect("read game data"))
                .expect("parse game data");
        for row in rows {
            icons.insert(row["icon"].as_str().expect("game data icon").to_owned());
        }
    }
    let mut source = String::from("fn icon_bytes(name: &str) -> &'static [u8] { match name {\n");
    for name in icons {
        let path = format!("/assets/{name}");
        writeln!(
            source,
            "{name:?} => include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), {path:?})),"
        )
        .unwrap();
    }
    source.push_str("_ => panic!(\"unknown game icon: {}\", name), } }\n");
    fs::write(out.join("icons.rs"), source).expect("write embedded icon table");
}
