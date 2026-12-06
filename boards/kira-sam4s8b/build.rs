fn main() {
    println!("cargo:rerun-if-changed=memory.x");
    println!("cargo:rustc-link-search={}", env!("CARGO_MANIFEST_DIR"));
    println!("cargo:rerun-if-env-changed=KIIBOHD_KIRA_SIGNING_PUBLIC_KEY");
    if std::env::var_os("CARGO_FEATURE_FLASH_KIRA").is_some() {
        let key = std::env::var_os("KIIBOHD_KIRA_SIGNING_PUBLIC_KEY")
            .expect("set KIIBOHD_KIRA_SIGNING_PUBLIC_KEY to a raw 65-byte SEC1 public point");
        let key = std::fs::canonicalize(key).expect("resolve the Kira signing public key");
        let bytes = std::fs::read(&key).expect("read the Kira signing public key");
        assert!(
            bytes.len() == 65 && bytes[0] == 4,
            "expected an uncompressed SEC1 public point"
        );
        println!("cargo:rerun-if-changed={}", key.display());
        println!("cargo:rustc-env=KIIBOHD_KIRA_KEY={}", key.display());
        for (symbol, value) in [
            ("__kira_text_base", 0x0040_0000),
            ("__kira_ram_base", 0x2000_0000),
            ("__kira_ram_size", 128 * 1024),
        ] {
            println!("cargo:rustc-link-arg-bin=kira-sam4s8b-dfu=--defsym={symbol}={value}");
        }
    }
    println!("cargo:rustc-link-arg=-Tlink.x");
    println!("cargo:rustc-link-arg-bin=kira-sam4s8b-dfu=-Tdefmt.x");
}
