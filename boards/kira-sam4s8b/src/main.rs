#![no_std]
#![no_main]

#[cfg(not(any(feature = "usb-install-smoke", feature = "flash-kira")))]
use atsam4_hal::udp::UdpBus;
use atsam4_hal::{
    clock::{ClockController, MainClock, SlowClock},
    define_pin_map,
    gpio::*,
    pac::{MATRIX, Peripherals},
    udp::usb_device::{
        bus::UsbBusAllocator,
        device::{UsbDeviceBuilder, UsbVidPid},
    },
};
use kiibohd_bootloader::{Layout, PublicKey};
use panic_halt as _;

#[cfg(all(feature = "usb-install-smoke", feature = "flash-kira"))]
compile_error!("select either the flash-linked bootloader or the SRAM install diagnostic");

use paste::paste;

#[cfg(any(feature = "usb-install-smoke", feature = "flash-kira"))]
mod control_bus;
#[cfg(not(any(feature = "usb-install-smoke", feature = "flash-kira")))]
#[allow(dead_code)]
mod fixture;
#[cfg(any(feature = "usb-install-smoke", feature = "flash-kira"))]
mod flash;
#[cfg(feature = "usb-install-smoke")]
#[allow(dead_code)]
mod install_fixture;
#[cfg(feature = "flash-kira")]
mod persistent;
#[cfg(feature = "usb-install-smoke")]
mod scratch;
#[cfg(any(feature = "usb-install-smoke", feature = "flash-kira"))]
use control_bus::ControlBus as UdpBus;

#[cfg(not(any(feature = "usb-install-smoke", feature = "flash-kira")))]
const KEY: &[u8; 65] = &fixture::PUBLIC_KEY;
#[cfg(feature = "usb-install-smoke")]
const KEY: &[u8; 65] = &install_fixture::KEY;

#[cfg(not(any(feature = "usb-install-smoke", feature = "flash-kira")))]
const PRODUCT: &str = "Kira SRAM DFU diagnostic";
#[cfg(feature = "usb-install-smoke")]
const PRODUCT: &str = "Kira scratch DFU diagnostic";

// Keep HAL logging out of the size-constrained USB diagnostic.
#[defmt::global_logger]
struct SilentLogger;

unsafe impl defmt::Logger for SilentLogger {
    fn acquire() {}
    unsafe fn flush() {}
    unsafe fn release() {}
    unsafe fn write(_: &[u8]) {}
}

define_pin_map! {
    struct UsbPins,
    pin dm = b10<SysFn, into_system_function>,
    pin dp = b11<SysFn, into_system_function>,
}

#[cfg(feature = "flash-kira")]
const KEY: &[u8; 65] = include_bytes!(env!("KIIBOHD_KIRA_KEY"));
#[cfg(feature = "flash-kira")]
const PRODUCT: &str = "Kira signed DFU";

const PUBLIC_KEY: PublicKey = {
    let mut key = [0; 64];
    let mut i = 0;
    while i < key.len() {
        key[i] = KEY[i + 1];
        i += 1;
    }
    key
};
#[cfg(not(any(feature = "usb-install-smoke", feature = "flash-kira")))]
static LAYOUT: Layout = Layout {
    target: 0x4b49_5241,
    application: 0x0040_4000..0x0047_e000,
    stack: 0x2000_0000..0x2002_0000,
};

#[cfg(feature = "usb-install-smoke")]
static LAYOUT: Layout = scratch::LAYOUT;

#[cfg(feature = "flash-kira")]
static LAYOUT: Layout = persistent::LAYOUT;

#[path = "../../sam4s/dfu.rs"]
mod dfu;
use dfu::Dfu;

#[cortex_m_rt::entry]
fn main() -> ! {
    let device = Peripherals::take().unwrap();
    // The bootloader and diagnostics manage the update without the watchdog.
    unsafe { core::ptr::write_volatile(0x400e_1454 as *mut u32, 1 << 15) };
    let mut clocks = ClockController::new(
        device.PMC,
        &device.SUPC,
        &device.EFC0,
        MainClock::Crystal12Mhz,
        SlowClock::RcOscillator32Khz,
    );
    #[cfg(feature = "flash-kira")]
    persistent::try_boot(&device.RSTC, &device.GPBR, &device.UDP);

    let ports = Ports::new(
        (
            device.PIOA,
            clocks.peripheral_clocks.pio_a.into_enabled_clock(),
        ),
        (
            device.PIOB,
            clocks.peripheral_clocks.pio_b.into_enabled_clock(),
        ),
    );
    let pins = UsbPins::new(ports, &device.MATRIX);
    let bus = UsbBusAllocator::new(UdpBus::new(
        device.UDP,
        clocks.peripheral_clocks.udp,
        pins.dm,
        pins.dp,
    ));
    #[cfg(not(feature = "flash-kira"))]
    let mut staging = [0; 4096];
    #[cfg(not(any(feature = "usb-install-smoke", feature = "flash-kira")))]
    let target = dfu::Staged::new(&mut staging, dfu::verify_staged);
    #[cfg(feature = "usb-install-smoke")]
    let target = dfu::Staged::new(&mut staging, install_staged);
    #[cfg(feature = "flash-kira")]
    let target = persistent::Streaming::new();
    let mut dfu = Dfu::new(bus.interface(), target);
    let mut usb = UsbDeviceBuilder::new(&bus, UsbVidPid(0x308f, 0x0012))
        .product(PRODUCT)
        .max_packet_size_0(64)
        .build();
    usb.force_reset().unwrap();
    loop {
        usb.poll(&mut [&mut dfu]);
        dfu.poll_download();
        #[cfg(feature = "flash-kira")]
        if dfu.reboot_requested() {
            // Give the status packet for DFU_DETACH time to leave endpoint zero.
            cortex_m::asm::delay(1_200_000);
            cortex_m::peripheral::SCB::sys_reset();
        }
    }
}

#[cfg(feature = "usb-install-smoke")]
fn install_staged(header: &[u8; kiibohd_bootloader::MANIFEST_SIZE], staging: &[u8]) -> bool {
    use kiibohd_bootloader::{journal::Journal, update};
    use scratch::{END, INSTALLED, METADATA, Staged, TEST_IMAGE, erased};

    if !erased(TEST_IMAGE, END - TEST_IMAGE) {
        return false;
    }
    let mut flash = INSTALLED;
    let installed = update::install(
        header,
        &PUBLIC_KEY,
        &LAYOUT,
        0,
        &mut Staged(staging),
        &mut flash,
    );
    let verified = installed.is_ok_and(|vectors| {
        update::verify_boot(
            &mut Journal::new(METADATA),
            &PUBLIC_KEY,
            &LAYOUT,
            &mut flash,
        ) == Ok(vectors)
    });
    let clean = erased(TEST_IMAGE, END - TEST_IMAGE) || scratch::clear();
    verified && clean
}
