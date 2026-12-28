fn main() {
    println!("cargo:rerun-if-changed=assets/arete.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/arete.ico")
            .set("ProductName", "Arete Founder Edition")
            .set("FileDescription", "Arete")
            .compile()
            .expect("embed the Arete window icon");
    }
}
