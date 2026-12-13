#![no_std]
#![no_main]

mod dfu;
mod usb;

use cortex_m::peripheral::{scb::VectActive, syst::SystClkSource, SCB};
use mk20dx_hal::{pac, prelude::*, usb::UsbBus};

#[cfg(all(feature = "mk20d5", feature = "mk20d7"))]
compile_error!("Select one MK20 family");
#[cfg(all(feature = "mk20d7", feature = "legacy-4k"))]
compile_error!("The supported MK20D7 keyboards use an 8 KiB boot region");

pub(crate) const APP_START: u32 = if cfg!(feature = "legacy-4k") {
    4096
} else {
    8192
};
pub(crate) const FLASH_END: u32 = if cfg!(feature = "mk20d7") {
    256 * 1024
} else {
    128 * 1024
};
pub(crate) const COMMIT_ADDR: u32 = FLASH_END - mk20dx_hal::flash::SECTOR_SIZE;
const RAM_BASE: u32 = if cfg!(feature = "mk20d7") {
    0x1fff8000
} else {
    0x1fffe000
};
const RAM_END: u32 = if cfg!(feature = "mk20d7") {
    0x20008000
} else {
    0x20002000
};
const LEGACY_REQUEST: &[u8] = b"\xff\x00\x7fRESET TO LOADER\x7f\x00\xff\x00";

// The HAL supplies the recoverable FSEC configuration at 0x400.
#[used]
static KEEP_FLASH_CONFIG: &[u8; 16] = &mk20dx_hal::flash_config::FLASH_CONFIG;

// The watchdog unlock must complete before .data and .bss initialization.
core::arch::global_asm!(
    r#"
    .section .text.__pre_init,"ax",%progbits
    .global __pre_init
    .thumb_func
__pre_init:
    ldr r0, =0x40052000
    movw r1, #0xc520
    strh r1, [r0, #0x0e]
    movw r1, #0xd928
    strh r1, [r0, #0x0e]
    nop
    nop
    ldrh r1, [r0]
    bic r1, r1, #1
    strh r1, [r0]
    bx lr
"#
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        cortex_m::asm::wfi();
    }
}

fn take_recovery_request() -> bool {
    const RFVBAT: *mut u8 = 0x4003e000 as *mut u8;
    const SRS0: *const u8 = 0x4007f000 as *const u8;
    // RFVBAT retains the application's request across a system reset.
    unsafe {
        let requested = LEGACY_REQUEST
            .iter()
            .enumerate()
            .all(|(i, byte)| RFVBAT.add(i).read_volatile() == *byte);
        if requested {
            for i in 0..LEGACY_REQUEST.len() {
                RFVBAT.add(i).write_volatile(0);
            }
        }
        requested || SRS0.read_volatile() & 0x40 != 0
    }
}

pub(crate) fn vector_valid(end: u32) -> bool {
    if !(APP_START + 8..=COMMIT_ADDR).contains(&end) {
        return false;
    }
    let stack = unsafe { (APP_START as *const u32).read_volatile() };
    let reset = unsafe { ((APP_START + 4) as *const u32).read_volatile() };
    stack > RAM_BASE
        && stack <= RAM_END
        && stack % 8 == 0
        && reset & 1 == 1
        && (APP_START + 8..end).contains(&(reset & !1))
}

#[cortex_m_rt::entry]
fn main() -> ! {
    if !take_recovery_request() && dfu::installed_image_valid() {
        // No USB or timers have been initialized on this path.
        debug_assert_eq!(SCB::vect_active(), VectActive::ThreadMode);
        unsafe {
            (*SCB::PTR).vtor.write(APP_START);
            cortex_m::asm::bootload(APP_START as *const u32);
        }
    }
    let dp = pac::Peripherals::take().unwrap();
    let mut syst = cortex_m::Peripherals::take().unwrap().SYST;
    #[cfg(feature = "mk20d7")]
    let osc = dp.osc;
    #[cfg(feature = "mk20d5")]
    let osc = dp.osc0;
    #[cfg(feature = "frdm")]
    let clocks = dp.mcg.constrain().freeze_with_osc(
        mk20dx_hal::clocks::ClockSpeed::Mhz48,
        mk20dx_hal::clocks::OscConfig::frdm_8mhz(),
        osc,
        &dp.sim,
    );
    #[cfg(not(feature = "frdm"))]
    let clocks = dp.mcg.constrain().freeze(osc, &dp.sim);
    let (flash, _) = dp.ftfl.flash();
    // EP0 uses four buffers, all provided by the four-endpoint BDT tail.
    let mut usb = usb::Control::new(UsbBus::with_buffers(dp.usb0, &dp.sim, &clocks, &mut []));
    let mut dfu = dfu::Dfu::new(flash);
    syst.set_clock_source(SystClkSource::Core);
    syst.set_reload(clocks.core_clk().to_raw() / 1000 - 1);
    syst.clear_current();
    syst.enable_counter();
    let mut delay = 100;
    loop {
        usb.poll(&mut dfu);
        if syst.has_wrapped() && dfu.leave_requested() {
            delay -= 1;
            if delay == 0 {
                SCB::sys_reset();
            }
        }
    }
}
