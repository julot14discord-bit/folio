use std::process::Command;
fn main() {
    println!("cargo:rerun-if-changed=assets");
    let out = std::env::var("OUT_DIR").unwrap();
    let obj = format!("{out}/folio.res.o");
    let ok = Command::new("x86_64-w64-mingw32-windres")
        .args(["-I", "assets", "assets/folio.rc", "-O", "coff", "-o", &obj])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    assert!(ok, "windres a échoué (paquet gcc-mingw-w64-x86-64 requis)");
    println!("cargo:rustc-link-arg-bins={obj}");
}
