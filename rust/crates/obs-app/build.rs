//! Icône, nom et version du programme sous Windows (Explorateur, barre des
//! tâches, gestionnaire de tâches).

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=data/icone.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("data/icone.ico")
        .set("ProductName", "OBS Studio en Rust")
        .set("FileDescription", "OBS Studio en Rust")
        .set("InternalName", "obs-rs-studio")
        .set("OriginalFilename", "obs-rs-studio.exe")
        .set("LegalCopyright", "GPL-2.0-or-later")
        .set_language(0x040c);
    if let Err(e) = res.compile() {
        println!("cargo:warning=ressources Windows non ajoutées : {e}");
    }
}
