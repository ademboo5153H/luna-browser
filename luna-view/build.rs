fn main() {
    println!("cargo:rerun-if-changed=../src-tauri/icons/icon.ico");
    let mut resource = tauri_winres::WindowsResource::new();
    resource.set_icon("../src-tauri/icons/icon.ico");
    resource.set("FileDescription", "Luna View");
    resource.set("ProductName", "Luna View");
    resource.compile().expect("Could not embed Luna View icon");
}
