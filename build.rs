fn main() {
    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/lapivac.ico");
        res.set("ProductName", "LapiVac");
        res.set("FileDescription", "LapiVac — Centro de control local para aspiradoras robot");
        res.set("LegalCopyright", "MIT License");
        if let Err(err) = res.compile() {
            println!("cargo:warning=Could not embed Windows icon: {err}");
        }
    }
}
