fn main() {
    // 把应用清单嵌入 exe：XAML Islands 需要 maxversiontested / supportedOS / DPI 感知声明。
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("demo.manifest");
    println!("cargo:rerun-if-changed=demo.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
}
