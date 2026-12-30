fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/icon.ico");
        println!("cargo:rerun-if-changed=assets/icon.rc");
        let _ = embed_resource::compile("assets/icon.rc", embed_resource::ParamsIncludeDirs(["assets"]));
    }
}
