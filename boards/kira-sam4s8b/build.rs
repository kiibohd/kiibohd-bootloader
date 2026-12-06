fn main() {
    println!("cargo:rerun-if-changed=memory.x");
    println!("cargo:rustc-link-search={}", env!("CARGO_MANIFEST_DIR"));
    let footprint = if std::env::var_os("CARGO_FEATURE_USB_INSTALL_SMOKE").is_some() {
        24 * 1024
    } else {
        16 * 1024
    };
    println!("cargo:rustc-link-arg=--defsym=__kira_diagnostic_size={footprint}");
    println!("cargo:rustc-link-arg=-Tlink.x");
    println!("cargo:rustc-link-arg-bin=kira-sam4s8b-dfu=-Tdefmt.x");
}
