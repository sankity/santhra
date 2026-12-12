use std::path::Path;

fn main() {
    println!("cargo::rerun-if-changed=i18n");
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let dir = Path::new(&manifest).join("i18n");
    let out = std::env::var("OUT_DIR").expect("OUT_DIR");
    rune_i18n::codegen::generate(&dir, Path::new(&out)).expect("generate i18n catalogs");
}
