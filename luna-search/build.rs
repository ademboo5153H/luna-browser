fn main() {
    println!("cargo:rerun-if-changed=icons/search.ico");
    let mut res = tauri_winres::WindowsResource::new();
    res.set_icon("icons/search.ico");
    if let Err(err) = res.compile() {
        panic!("Failed to compile luna-search Windows resources: {err}");
    }
}
