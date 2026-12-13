fn main() {
    println!("cargo:rerun-if-changed=memory.x");
    println!("cargo:rustc-link-search={}", env!("CARGO_MANIFEST_DIR"));
    let key_variable = if std::env::var_os("CARGO_FEATURE_FLASH_GEMINI").is_some() {
        Some("KIIBOHD_GEMINI_SIGNING_PUBLIC_KEY")
    } else if std::env::var_os("CARGO_FEATURE_FLASH_KIRA").is_some() {
        Some("KIIBOHD_KIRA_SIGNING_PUBLIC_KEY")
    } else if std::env::var_os("CARGO_FEATURE_FLASH_KEYSTONE_FS").is_some() {
        Some("KIIBOHD_KEYSTONE_FS_SIGNING_PUBLIC_KEY")
    } else if std::env::var_os("CARGO_FEATURE_FLASH_KEYSTONE_TKL").is_some() {
        Some("KIIBOHD_KEYSTONE_TKL_SIGNING_PUBLIC_KEY")
    } else {
        None
    };
    if let Some(variable) = key_variable {
        println!("cargo:rerun-if-env-changed={variable}");
        let key = std::env::var_os(variable)
            .unwrap_or_else(|| panic!("set {variable} to a raw 65-byte SEC1 public point"));
        let key = std::fs::canonicalize(key).expect("resolve the board signing public key");
        let bytes = std::fs::read(&key).expect("read the board signing public key");
        assert!(
            bytes.len() == 65 && bytes[0] == 4,
            "expected an uncompressed SEC1 public point"
        );
        println!("cargo:rerun-if-changed={}", key.display());
        println!("cargo:rustc-env=KIIBOHD_BOARD_KEY={}", key.display());
        for (symbol, value) in [
            ("__sam4s8b_text_base", 0x0040_0000),
            ("__sam4s8b_ram_base", 0x2000_0000),
            ("__sam4s8b_ram_size", 128 * 1024),
        ] {
            println!("cargo:rustc-link-arg-bin=sam4s8b-dfu=--defsym={symbol}={value}");
        }
    }
    println!("cargo:rustc-link-arg=-Tlink.x");
    println!("cargo:rustc-link-arg-bin=sam4s8b-dfu=-Tdefmt.x");
}
