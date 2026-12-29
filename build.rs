//! The name and the icon that Windows shows for rbx.exe. After a change: `python draw.py ../../kit/icon/kit.ico` and `rc /fo rbx.res rbx.rc` in icon/.
fn main() {
    println!("cargo:rerun-if-changed=icon/rbx.res");
    println!("cargo:rustc-link-arg-bins={}/icon/rbx.res", env!("CARGO_MANIFEST_DIR"));
}
