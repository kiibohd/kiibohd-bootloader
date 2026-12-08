#![no_std]
#![no_main]

use atsam4_hal::{
    clock::{ClockController, MainClock, SlowClock},
    define_pin_map,
    gpio::*,
    pac::Peripherals,
    udp::usb_device::{
        bus::UsbBusAllocator,
        device::{StringDescriptors, UsbDeviceBuilder, UsbVidPid},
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
    target: 0x4433_3243,
    application: 0x0040_4000..0x004f_e000,
    stack: 0x2000_0000..0x2002_8000,
};

#[path = "../../sam4s/control_bus.rs"]
mod control_bus;
use control_bus::ControlBus;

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
        &device.EFC1,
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
        (
            device.PIOC,
            clocks.peripheral_clocks.pio_c.into_enabled_clock(),
        ),
    );
    let pins = UsbPins::new(ports, &device.MATRIX);
    let bus = UsbBusAllocator::new(ControlBus::new(
        device.UDP,
        clocks.peripheral_clocks.udp,
        pins.dm,
        pins.dp,
    ));
    let mut staging = [0; 4096];
    let mut dfu = Dfu::new(
        bus.interface(),
        dfu::Staged::new(&mut staging, dfu::verify_staged),
    );
    let mut usb = UsbDeviceBuilder::new(&bus, UsbVidPid(0x308f, 0x0012))
        .strings(&[StringDescriptors::default().product("SAM4SD32C SRAM DFU diagnostic")])
        .unwrap()
        .max_packet_size_0(64)
        .unwrap()
        .build();
    loop {
        usb.poll(&mut [&mut dfu]);
        dfu.poll_download();
    }
}
