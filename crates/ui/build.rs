//! Embeds the web app's icons (icons/web, rendered from its own React icon
//! components) and the bundled fonts, so the binary carries them; on Windows
//! it also embeds the app icon.

use std::fmt::Write as _;
use std::path::Path;

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut out = String::from("pub static WEB_ICONS: &[(&str, &[u8])] = &[\n");
    let mut icons: Vec<_> = std::fs::read_dir(root.join("icons/web")).unwrap().flatten().map(|e| e.path()).collect();
    icons.sort();
    for path in icons.iter().filter(|p| p.extension().is_some_and(|e| e == "svg")) {
        let name = path.file_stem().unwrap().to_string_lossy();
        writeln!(out, "    ({name:?}, include_bytes!({:?})),", path.to_string_lossy()).unwrap();
    }
    out.push_str("];\n\npub static FONTS: &[&[u8]] = &[\n");
    let mut fonts: Vec<_> = std::fs::read_dir(root.join("fonts")).unwrap().flatten().map(|e| e.path()).collect();
    fonts.sort();
    for path in fonts.iter().filter(|p| p.extension().is_some_and(|e| e == "ttf")) {
        writeln!(out, "    include_bytes!({:?}),", path.to_string_lossy()).unwrap();
    }
    out.push_str("];\n");
    std::fs::write(Path::new(&std::env::var("OUT_DIR").unwrap()).join("web_assets.rs"), out).unwrap();
    println!("cargo::rerun-if-changed=icons/web");
    println!("cargo::rerun-if-changed=fonts");
    println!("cargo::rerun-if-changed=assets/sonora.ico");

    // The exe's icon (resource 1, which the window and taskbar also use) and version info.
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/sonora.ico").set("ProductName", "Sonora").set("FileDescription", "Sonora").set("LegalCopyright", "GPL-3.0-or-later");
        if let Err(e) = res.compile() {
            println!("cargo::warning=couldn't embed the icon: {e}");
        }
    }
}
