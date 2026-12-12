fn main() {
    let v = env!("CARGO_PKG_VERSION");
    let p: Vec<&str> = v.split('.').collect();
    let comma = format!("{},{},{},0", p[0], p.get(1).unwrap_or(&"0"), p.get(2).unwrap_or(&"0"));
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap().replace('\\', "/");
    let rc = std::fs::read_to_string("app.rc").unwrap()
        .replace("@VER_COMMA@", &comma)
        .replace("@VER_STR@", v)
        .replace("@DIR@", &dir);
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("app.rc");
    std::fs::write(&out, rc).unwrap();
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=icons/icon.ico");
    embed_resource::compile(&out, embed_resource::NONE).manifest_required().unwrap();
}