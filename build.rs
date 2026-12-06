fn main() {
    if std::env::var_os("CARGO_FEATURE_COMPACT_P256").is_some() {
        println!("cargo:rerun-if-changed=vendor/p256-m/p256-m.c");
        println!("cargo:rerun-if-changed=vendor/p256-m/p256-m.h");
        cc::Build::new()
            .file("vendor/p256-m/p256-m.c")
            .flag_if_supported("-Os")
            .flag_if_supported("-ffreestanding")
            .compile("p256-m");
    }
}
