#![no_std]
#![no_main]

use atsam4_hal::{
    clock::{ClockController, MainClock, SlowClock},
    define_pin_map,
    gpio::*,
    pac::{MATRIX, Peripherals},
    udp::{
        UdpBus,
        usb_device::{
            bus::UsbBusAllocator,
            device::{UsbDeviceBuilder, UsbVidPid},
        },
    },
};
use kiibohd_bootloader::{Layout, PublicKey};
use panic_halt as _;
use paste::paste;

#[allow(dead_code)]
mod fixture;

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

const PUBLIC_KEY: PublicKey = {
    let mut key = [0; 64];
    let mut i = 0;
    while i < key.len() {
        key[i] = fixture::PUBLIC_KEY[i + 1];
        i += 1;
    }
    key
};
static LAYOUT: Layout = Layout {
    target: 0x4b49_5241,
    application: 0x0040_4000..0x0047_e000,
    stack: 0x2000_0000..0x2002_0000,
};

#[path = "../../sam4s/dfu.rs"]
mod dfu;
use dfu::Dfu;

#[cortex_m_rt::entry]
fn main() -> ! {
    let device = Peripherals::take().unwrap();
    // This SRAM-only diagnostic runs until the probe resets the board.
    unsafe { core::ptr::write_volatile(0x400e_1454 as *mut u32, 1 << 15) };
    let mut clocks = ClockController::new(
        device.PMC,
        &device.SUPC,
        &device.EFC0,
        MainClock::Crystal12Mhz,
        SlowClock::RcOscillator32Khz,
    );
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
    let mut dfu = Dfu::new(bus.interface());
    let mut usb = UsbDeviceBuilder::new(&bus, UsbVidPid(0x308f, 0x0012))
        .product("Kira SRAM DFU diagnostic")
        .max_packet_size_0(64)
        .build();
    usb.force_reset().unwrap();
    loop {
        usb.poll(&mut [&mut dfu]);
        dfu.poll_download();
    }
}
