fn main() {
    println!("cargo:rerun-if-changed=../src-tauri/icons/icon.ico");
    let mut resource = tauri_winres::WindowsResource::new();
    resource.set_icon("../src-tauri/icons/icon.ico");
    resource.set("FileDescription", "Luna Monitor");
    resource.set("ProductName", "Luna Monitor");
    resource
        .compile()
        .expect("Could not compile Luna Monitor Windows resources");
}
