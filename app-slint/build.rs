// Builds the Firefox add-on next to the Chromium extension, then the windows.
// Both browsers use the same code (extension/); only the manifest differs:
// Firefox runs a background script rather than a service worker, identifies
// add-ons by ID, and ignores Chrome's "key".

use std::fs;
use std::path::Path;

const FIREFOX_ID: &str = "swiftdl@sailhighsea"; // also in crates/core/src/browser.rs

fn main() {
    let src = Path::new("../extension");
    let out = Path::new("gen/extension-firefox");
    println!("cargo:rerun-if-changed=../extension");
    println!("cargo:rerun-if-env-changed=SWIFTDL_BUILD_TAG");
    let _ = fs::remove_dir_all(out);
    copy_dir(src, out).expect("couldn't copy the extension for Firefox");

    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(src.join("manifest.json")).unwrap()).expect("extension/manifest.json isn't valid JSON");
    let m = manifest.as_object_mut().unwrap();
    m.remove("key");
    m.insert("background".into(), serde_json::json!({ "scripts": ["background.js"] }));
    // Firefox shows its save box before a download exists, so the add-on
    // stops a file's response as it arrives instead (Chrome has no blocking
    // webRequest in Manifest V3, and doesn't need it).
    if let Some(p) = m.get_mut("permissions").and_then(|p| p.as_array_mut()) {
        p.push("webRequestBlocking".into());
    }
    m.insert(
        "browser_specific_settings".into(),
        // Mozilla requires new add-ons to declare the data they collect. The
        // add-on only hands downloads (and their cookies) to SwiftDL on the
        // same computer; nothing is sent anywhere else. Needs Firefox 140+.
        serde_json::json!({ "gecko": {
            "id": FIREFOX_ID,
            "strict_min_version": "140.0",
            "data_collection_permissions": { "required": ["none"] },
        }, "gecko_android": {
            // Android only knows data_collection_permissions from 142.
            "strict_min_version": "142.0",
        } }),
    );
    fs::write(out.join("manifest.json"), serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();

    // Windows: the program's icon and version, which Tauri used to add.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=../app/src-tauri/icons/icon.ico");
        winresource::WindowsResource::new()
            .set_icon("../app/src-tauri/icons/icon.ico")
            .set("ProductName", "SwiftDL")
            .set("FileDescription", "SwiftDL")
            .compile()
            .expect("the program's icon and version weren't added");
    }
    slint_build::compile("ui/app.slint").expect("ui/app.slint didn't compile");
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}
