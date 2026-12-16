use std::path::Path;

fn main() {
    println!("cargo::rerun-if-changed=i18n");
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let dir = Path::new(&manifest).join("i18n");
    let out = std::env::var("OUT_DIR").expect("OUT_DIR");
    rune_i18n::codegen::generate(&dir, Path::new(&out)).expect("generate i18n catalogs");

    #[cfg(target_os = "windows")]
    embed_windows_resources();
}

#[cfg(target_os = "windows")]
fn embed_windows_resources() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo::rerun-if-changed=../../packaging/windows/santhra.ico");
    println!("cargo::rerun-if-changed=../../packaging/windows/santhra-desktop.manifest");

    let mut res = winresource::WindowsResource::new();
    res.set_icon("../../packaging/windows/santhra.ico")
        .set_manifest_file("../../packaging/windows/santhra-desktop.manifest")
        .set_language(0x0409)
        .set("CompanyName", "sankity")
        .set("ProductName", "Santhra")
        .set(
            "FileDescription",
            "Santhra - Offline live captions for system audio",
        )
        .set(
            "LegalCopyright",
            "Copyright (c) 2026 sankity (GPL-3.0-or-later)",
        )
        .set("OriginalFilename", "santhra-desktop.exe")
        .set("InternalName", "santhra-desktop");
    res.compile().expect("compile Windows resources");
}
