fn main() {
    #[cfg(target_os = "windows")]
    {
        let ico = "assets/royovoz.ico";
        if std::path::Path::new(ico).exists() {
            let mut res = winresource::WindowsResource::new();
            res.set_icon(ico);
            res.set("ProductName", "RoyoVoz");
            res.set("FileDescription", "RoyoVoz — Dictado por voz nativo para Windows");
            res.set("CompanyName", "RoyoTech");
            res.set("LegalCopyright", "GPL-3.0-or-later");
            res.compile().expect("Failed to embed Windows icon/resources");
        }
    }
}
