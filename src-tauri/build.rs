fn main() {
    println!("cargo:rerun-if-changed=icons/tray-template.png");
    tauri_build::build()
}
