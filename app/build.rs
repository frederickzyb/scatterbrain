fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("slint build");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set_manifest_file("manifest.xml");
        res.set("ProductName", "Scatterbrain");
        res.set("FileDescription", "Scatterbrain");
        res.compile().expect("windows resource");
    }
    println!("cargo:rerun-if-changed=manifest.xml");
    println!("cargo:rerun-if-changed=assets/icon.ico");
}
