fn main() {
    // Updates are verified once the public key is committed to the repository.
    println!("cargo:rustc-check-cfg=cfg(signed_updates)");
    println!("cargo:rerun-if-changed=assets");
    if std::path::Path::new("assets/update.pub").exists() {
        println!("cargo:rustc-cfg=signed_updates");
    }
    // Embed the app icon and version info into oxide.exe (Windows only).
    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "Oxide");
        res.set("FileDescription", "Oxide Browser");
        res.compile().expect("failed to embed the icon");
    }
}
