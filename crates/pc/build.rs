fn main() {
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico").set("ProductName", "MiroTel").set("FileDescription", "MiroTel");
        res.compile().expect("ressources Windows");
    }
}
