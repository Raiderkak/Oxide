fn main() {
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
