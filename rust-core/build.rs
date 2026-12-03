fn main() {
    let exports = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/proxy.def");
    println!("cargo:rerun-if-changed={}", exports.display());
    println!("cargo:rustc-cdylib-link-arg=/DEF:{}", exports.display());
}
