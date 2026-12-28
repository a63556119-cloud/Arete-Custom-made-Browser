fn main() {
    println!("cargo:rerun-if-changed=../Home/arete.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("../Home/arete.ico")
            .set("ProductName", "Arete Desktop")
            .set("FileDescription", "Arete")
            .compile()
            .expect("embed the Arete window icon");
    }
}
