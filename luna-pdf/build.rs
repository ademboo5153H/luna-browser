fn main() {
    println!("cargo:rerun-if-changed=icons/pdf.ico");
    let mut res = tauri_winres::WindowsResource::new();
    res.set_icon("icons/pdf.ico");
    if let Err(err) = res.compile() {
        panic!("Failed to compile luna-pdf Windows resources: {err}");
    }
}
