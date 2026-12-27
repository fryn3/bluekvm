//! Embed the Windows executable icon for Explorer, SDL and the taskbar. Linux uses the desktop entry.

fn main() {
    println!("cargo::rerun-if-changed=packaging/bluekvm.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // Use an absolute path because windres and rc.exe resolve relative paths differently.
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap().replace('\\', "/");
    let rc = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("bluekvm.rc");
    std::fs::write(&rc, format!("1 ICON \"{dir}/packaging/bluekvm.ico\"\n")).unwrap();
    embed_resource::compile(&rc, embed_resource::NONE).manifest_optional().unwrap();
}
