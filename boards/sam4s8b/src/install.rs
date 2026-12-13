#![no_std]
#![no_main]

use core::ptr::{addr_of_mut, read_volatile, write_volatile};
use kiibohd_bootloader::{
    Error, PublicKey,
    journal::Journal,
    update::{self, InstallError},
};
use panic_halt as _;

mod flash;
#[path = "../../sam4s/handoff.rs"]
mod handoff;
mod install_fixture;

mod scratch;
use scratch::{END, INSTALLED, LAYOUT, METADATA, Staged, TEST_IMAGE, erased};

#[unsafe(no_mangle)]
static mut KIRA_INSTALL_RESULT: u32 = 0;

fn run() -> u32 {
    if !erased(TEST_IMAGE, END - TEST_IMAGE) {
        return 1;
    }
    let key: &PublicKey = install_fixture::KEY[1..].try_into().unwrap();
    let mut tampered = install_fixture::IMAGE;
    tampered[12] ^= 1;
    let mut flash = INSTALLED;
    let bad = update::install(
        &install_fixture::MANIFEST,
        key,
        &LAYOUT,
        0,
        &mut Staged(&tampered),
        &mut flash,
    );
    if !matches!(bad, Err(InstallError::Image(Error::Digest)))
        || !erased(TEST_IMAGE, END - TEST_IMAGE)
    {
        return 2;
    }

    let install = update::install(
        &install_fixture::MANIFEST,
        key,
        &LAYOUT,
        0,
        &mut Staged(&install_fixture::IMAGE),
        &mut flash,
    );
    let boot = update::verify_boot(&mut Journal::new(METADATA), key, &LAYOUT, &mut flash);
    if let (Ok(installed), Ok(verified)) = (install, boot)
        && installed == verified
    {
        // The signed fixture executes from the scratch flash and calls the
        // SRAM continuation with its cookie and the MSP it actually observed.
        unsafe { handoff::jump(TEST_IMAGE as u32, verified, fixture_return) };
    }
    cleanup(3)
}

extern "C" fn fixture_return(cookie: u32, stack: u32) -> ! {
    let vtor = 0xe000_ed08 as *mut u32;
    let actual_vtor = unsafe { read_volatile(vtor) };
    unsafe { write_volatile(vtor, 0x2000_0000) };
    cortex_m::asm::dsb();
    cortex_m::asm::isb();
    let result = if cookie == 0x42 && stack == 0x2001_f000 && actual_vtor == TEST_IMAGE as u32 {
        0x4b42_4c04
    } else {
        5
    };
    finish(cleanup(result))
}

fn cleanup(result: u32) -> u32 {
    if scratch::clear() { result } else { 4 }
}

#[cortex_m_rt::entry]
fn main() -> ! {
    let _peripherals = atsam4_hal::pac::Peripherals::take().unwrap();
    // SRAM diagnostic only. The debugger resets the target afterward.
    unsafe { write_volatile(0x400e_1454 as *mut u32, 1 << 15) };
    finish(run())
}

fn finish(result: u32) -> ! {
    unsafe { write_volatile(addr_of_mut!(KIRA_INSTALL_RESULT), result) };
    kira_install_done()
}

#[inline(never)]
#[unsafe(no_mangle)]
extern "C" fn kira_install_done() -> ! {
    cortex_m::asm::bkpt();
    loop {
        core::hint::spin_loop();
    }
}
