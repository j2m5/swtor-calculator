use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::{env, fs};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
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
            .expect("embed Windows version information");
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
