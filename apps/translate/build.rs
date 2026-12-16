fn main() {
    #[cfg(target_os = "windows")]
    embed_windows_resources();
}

#[cfg(target_os = "windows")]
fn embed_windows_resources() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo::rerun-if-changed=../../packaging/windows/santhra.ico");
    println!("cargo::rerun-if-changed=../../packaging/windows/santhra-console.manifest");

    let mut res = winresource::WindowsResource::new();
    res.set_icon("../../packaging/windows/santhra.ico")
        .set_manifest_file("../../packaging/windows/santhra-console.manifest")
        .set_language(0x0409)
        .set("CompanyName", "sankity")
        .set("ProductName", "Santhra")
        .set(
            "FileDescription",
            "Santhra Translate - Local neural translation sidecar",
        )
        .set(
            "LegalCopyright",
            "Copyright (c) 2026 sankity (GPL-3.0-or-later)",
        )
        .set("OriginalFilename", "santhra-translate.exe")
        .set("InternalName", "santhra-translate");
    res.compile().expect("compile Windows resources");
}
