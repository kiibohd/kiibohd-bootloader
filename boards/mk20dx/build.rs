use std::{env, fs, path::PathBuf};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let boot_size = 8192;
    let (ram_base, ram_size) = if cfg!(feature = "mk20d7") {
        (0x1fff8000_u32, 64)
    } else {
        (0x1fffe000_u32, 16)
    };
    fs::write(
        out.join("memory.x"),
        format!(
            "MEMORY {{ FLASH : ORIGIN = 0, LENGTH = {boot_size}\n RAM : ORIGIN = {ram_base:#x}, LENGTH = {ram_size}K }}\n\
             _stext = 0x410;\n\
             SECTIONS {{ .flashconfig 0x400 : {{ KEEP(*(.flashconfig)); }} > FLASH }} INSERT AFTER .vector_table;\n\
             ASSERT(SIZEOF(.flashconfig) == 16, \"missing Kinetis flash configuration\");\n\
             ASSERT((LOADADDR(.data) + SIZEOF(.data)) <= {boot_size}, \"bootloader exceeds its flash region\");\n"
        ),
    )
    .unwrap();
    println!("cargo:rustc-link-search={}", out.display());
    println!("cargo:rustc-link-arg=-Tlink.x");
    println!("cargo:rerun-if-changed=build.rs");
}
