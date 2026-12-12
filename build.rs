fn main() {
    // 把应用清单嵌入 exe：XAML Islands 需要 maxversiontested / supportedOS / DPI 感知声明。
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("demo.manifest");
    println!("cargo:rerun-if-changed=demo.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());

    // 使用 UniCrt（Mile.Windows.UniCrt 1.2.410，Simplified Base + VcRuntime Wrapper）：
    // third_party/unicrt 下的 ucrt.lib / vcruntime.lib 是 UniCrt 生成的导入库，
    // 全部指向 ucrtbase.dll。把该目录放在库搜索路径最前面后，
    // exe 不再依赖 api-ms-win-crt-*.dll 与 VCRUNTIME140.dll（需 Win10 19041+）。
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
            Ok("x86_64") => Some("x64"),
            Ok("x86") => Some("x86"),
            Ok("aarch64") => Some("arm64"),
            _ => None,
        };
        if let Some(arch) = arch {
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("third_party/unicrt")
                .join(arch);
            if dir.is_dir() {
                println!("cargo:rerun-if-changed={}", dir.display());
                println!("cargo:rustc-link-search=native={}", dir.display());
            }
        }
    }
}
