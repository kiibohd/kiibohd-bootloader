#![no_std]
#![no_main]

use core::ptr::{addr_of_mut, write_volatile};
use kiibohd_bootloader::{Error, Layout, Manifest};
use panic_halt as _;

mod fixture;

// Read by the debugger after the test. The image is linked entirely in SRAM.
#[unsafe(no_mangle)]
static mut SMOKE_RESULT: u32 = 0;

#[cortex_m_rt::entry]
fn main() -> ! {
    // This diagnostic starts at the reset clock. Disable the watchdog for
    // the slow signature checks. The probe resets the board afterward.
    unsafe { write_volatile(0x400e_1454 as *mut u32, 1 << 15) };
    let result = run();
    unsafe { write_volatile(addr_of_mut!(SMOKE_RESULT), result) };
    loop {
        core::hint::spin_loop();
    }
}

fn run() -> u32 {
    let layout = Layout {
        target: 0x4433_3243,
        application: 0x0040_4000..0x004f_e000,
        stack: 0x2000_0000..0x2002_8000,
    };
    let key = fixture::PUBLIC_KEY[1..].try_into().unwrap();

    let mut rejected = fixture::MANIFEST;
    rejected[12] ^= 1;
    if !matches!(
        Manifest::authenticate(&rejected, &key, &layout, 0),
        Err(Error::Signature)
    ) {
        return 1;
    }

    let manifest = match Manifest::authenticate(&fixture::MANIFEST, &key, &layout, 2) {
        Ok(manifest) => manifest,
        Err(_) => return 2,
    };
    let mut image = manifest.verifier();
    if image.update(&fixture::IMAGE).is_err() || image.finish(&layout).is_err() {
        return 3;
    }
    0x4b42_4c01
}
