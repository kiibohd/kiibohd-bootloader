fn main() {
    println!("cargo:rerun-if-changed=memory.x");
    println!("cargo:rustc-link-search={}", env!("CARGO_MANIFEST_DIR"));
    println!("cargo:rustc-link-arg=-Tlink.x");
    if std::env::var_os("CARGO_FEATURE_USB_DFU").is_some() {
        println!("cargo:rustc-link-arg-bin=sam4sd32c-dfu=-Tdefmt.x");
    }
}
