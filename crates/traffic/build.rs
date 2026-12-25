fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // No other file has to be installed along with this one.
    static_vcruntime::metabuild();

    // Windows shows this name when it asks whether the service may be installed.
    let mut about = tauri_winres::WindowsResource::new();
    about.set("FileDescription", "الصندوق الأسود: خدمة توقيت الحزم");
    about.set("ProductName", "الصندوق الأسود");
    about.set_icon("../../src-tauri/icons/icon.ico");
    println!("cargo:rerun-if-changed=../../src-tauri/icons/icon.ico");
    about
        .compile()
        .expect("the name and the icon can be written into the program");
}
