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

#[cfg(any(
    all(feature = "flash-kira", feature = "flash-gemini"),
    all(feature = "flash-kira", feature = "flash-keystone-fs"),
    all(feature = "flash-kira", feature = "flash-keystone-tkl"),
    all(feature = "flash-gemini", feature = "flash-keystone-fs"),
    all(feature = "flash-gemini", feature = "flash-keystone-tkl"),
    all(feature = "flash-keystone-fs", feature = "flash-keystone-tkl"),
    all(
        feature = "usb-install-smoke",
        any(
            feature = "flash-kira",
            feature = "flash-gemini",
            feature = "flash-keystone-fs",
            feature = "flash-keystone-tkl"
        )
    )
))]
compile_error!("select one flash-linked board or the SRAM install diagnostic");

use paste::paste;

#[path = "../../sam4s/control_bus.rs"]
mod control_bus;
use control_bus::ControlBus;
#[cfg(not(any(
    feature = "usb-install-smoke",
    feature = "flash-kira",
    feature = "flash-gemini",
    feature = "flash-keystone-fs",
    feature = "flash-keystone-tkl"
)))]
#[allow(dead_code)]
mod fixture;
#[cfg(any(
    feature = "usb-install-smoke",
    feature = "flash-kira",
    feature = "flash-gemini",
    feature = "flash-keystone-fs",
    feature = "flash-keystone-tkl"
))]
mod flash;
#[cfg(feature = "flash-gemini")]
#[path = "../../sam4s/gemini.rs"]
mod gemini;
#[cfg(any(feature = "flash-keystone-fs", feature = "flash-keystone-tkl"))]
#[path = "../../sam4s/keystone.rs"]
mod keystone;
#[cfg(feature = "usb-install-smoke")]
#[allow(dead_code)]
mod install_fixture;
#[cfg(any(
    feature = "flash-kira",
    feature = "flash-gemini",
    feature = "flash-keystone-fs",
    feature = "flash-keystone-tkl"
))]
mod persistent;
#[cfg(feature = "usb-install-smoke")]
mod scratch;

#[cfg(not(any(
    feature = "usb-install-smoke",
    feature = "flash-kira",
    feature = "flash-gemini",
    feature = "flash-keystone-fs",
    feature = "flash-keystone-tkl"
)))]
const KEY: &[u8; 65] = &fixture::PUBLIC_KEY;
#[cfg(feature = "usb-install-smoke")]
const KEY: &[u8; 65] = &install_fixture::KEY;

#[cfg(not(any(
    feature = "usb-install-smoke",
    feature = "flash-kira",
    feature = "flash-gemini",
    feature = "flash-keystone-fs",
    feature = "flash-keystone-tkl"
)))]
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

#[cfg(not(feature = "flash-gemini"))]
define_pin_map! {
    struct UsbPins,
    pin dm = b10<SysFn, into_system_function>,
    pin dp = b11<SysFn, into_system_function>,
}

#[cfg(feature = "flash-gemini")]
define_pin_map! {
    struct UsbPins,
    pin dm = b10<SysFn, into_system_function>,
    pin dp = b11<SysFn, into_system_function>,
    pin mux = a12<Output<PushPull>, into_push_pull_output>,
    pin esc_strobe = b1<Output<PushPull>, into_push_pull_output>,
    pin esc_sense = a26<Input<PullDown>, into_pull_down_input>,
}

#[cfg(any(
    feature = "flash-kira",
    feature = "flash-gemini",
    feature = "flash-keystone-fs",
    feature = "flash-keystone-tkl"
))]
const KEY: &[u8; 65] = include_bytes!(env!("KIIBOHD_BOARD_KEY"));
#[cfg(feature = "flash-kira")]
const PRODUCT: &str = "Kira signed DFU";
#[cfg(feature = "flash-gemini")]
const PRODUCT: &str = "Gemini Dusk/Dawn signed DFU";
#[cfg(feature = "flash-keystone-fs")]
const PRODUCT: &str = "Keystone FS signed DFU";
#[cfg(feature = "flash-keystone-tkl")]
const PRODUCT: &str = "Keystone TKL signed DFU";
#[cfg(not(any(
    feature = "flash-gemini",
    feature = "flash-keystone-fs",
    feature = "flash-keystone-tkl"
)))]
const USB_PID: u16 = 0x0012;
#[cfg(feature = "flash-gemini")]
const USB_PID: u16 = gemini::DFU_PID;
#[cfg(feature = "flash-keystone-fs")]
const USB_PID: u16 = keystone::FULLSIZE_DFU_PID;
#[cfg(feature = "flash-keystone-tkl")]
const USB_PID: u16 = keystone::TKL_DFU_PID;

const PUBLIC_KEY: PublicKey = {
    let mut key = [0; 64];
    let mut i = 0;
    while i < key.len() {
        key[i] = KEY[i + 1];
        i += 1;
    }
    key
};
#[cfg(not(any(
    feature = "usb-install-smoke",
    feature = "flash-kira",
    feature = "flash-gemini",
    feature = "flash-keystone-fs",
    feature = "flash-keystone-tkl"
)))]
static LAYOUT: Layout = Layout {
    target: 0x4b49_5241,
    application: 0x0040_4000..0x0047_e000,
    stack: 0x2000_0000..0x2002_0000,
};

#[cfg(feature = "usb-install-smoke")]
static LAYOUT: Layout = scratch::LAYOUT;

#[cfg(any(
    feature = "flash-kira",
    feature = "flash-gemini",
    feature = "flash-keystone-fs",
    feature = "flash-keystone-tkl"
))]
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
    #[cfg(any(feature = "flash-keystone-fs", feature = "flash-keystone-tkl"))]
    {
        // Drive all active-LOW P-MOSFET Hall strobes HIGH (protect 300 mA LDO),
        // park optional solenoid PA16 LOW, and drive PA15 (ISSI SDB / yellow DFU LEDs) LOW.
        let pioa_strobes = if cfg!(feature = "flash-keystone-fs") {
            keystone::PIOA_STROBE_MASK_FS
        } else {
            keystone::PIOA_STROBE_MASK_TKL
        };
        unsafe {
            device
                .MATRIX
                .ccfg_sysio
                .modify(|r, w| w.bits(r.bits() | keystone::CCFG_SYSIO_PB4_PB5));
            device
                .PIOA
                .per
                .write_with_zero(|w| w.bits(pioa_strobes | keystone::PIOA_SAFE_LOW_MASK));
            device.PIOA.sodr.write_with_zero(|w| w.bits(pioa_strobes));
            device
                .PIOA
                .codr
                .write_with_zero(|w| w.bits(keystone::PIOA_SAFE_LOW_MASK));
            device
                .PIOA
                .oer
                .write_with_zero(|w| w.bits(pioa_strobes | keystone::PIOA_SAFE_LOW_MASK));
            device
                .PIOB
                .per
                .write_with_zero(|w| w.bits(keystone::PIOB_STROBE_MASK));
            device
                .PIOB
                .sodr
                .write_with_zero(|w| w.bits(keystone::PIOB_STROBE_MASK));
            device
                .PIOB
                .oer
                .write_with_zero(|w| w.bits(keystone::PIOB_STROBE_MASK));
        }
    }
    #[cfg(any(
        feature = "flash-kira",
        feature = "flash-keystone-fs",
        feature = "flash-keystone-tkl"
    ))]
    persistent::try_boot(&device.RSTC, &device.GPBR, &device.UDP, false);

    #[cfg(feature = "flash-gemini")]
    let alternate_port = device.GPBR.gpbr[7].read().bits() == GEMINI_ALT_USB;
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
    #[cfg(feature = "flash-gemini")]
    let (mut mux, esc_sense, mut probe, mut esc, ticks_per_ms) = {
        use atsam4_hal::{InputPin, OutputPin};
        let mut core = cortex_m::Peripherals::take().unwrap();
        core.DCB.enable_trace();
        core.DWT.enable_cycle_counter();
        let ticks_per_ms = atsam4_hal::clock::get_master_clock_frequency().raw() / 1_000;
        let mut mux = pins.mux;
        if alternate_port {
            mux.set_high().unwrap();
        } else {
            mux.set_low().unwrap();
        }
        let mut strobe = pins.esc_strobe;
        strobe.set_high().unwrap();
        cortex_m::asm::delay(ticks_per_ms / 100);
        let esc_restart = device.GPBR.gpbr[6].read().bits() == GEMINI_ESC_REBOOT;
        if esc_restart {
            unsafe { device.GPBR.gpbr[6].write_with_zero(|w| w.bits(0)) };
        }
        let held = !esc_restart && pins.esc_sense.is_high().unwrap();
        persistent::try_boot(&device.RSTC, &device.GPBR, &device.UDP, held);
        let now = cortex_m::peripheral::DWT::cycle_count();
        (
            mux,
            pins.esc_sense,
            gemini::PortProbe::new(now, ticks_per_ms),
            gemini::EscapeButton::new(now, 6 * ticks_per_ms),
            ticks_per_ms,
        )
    };
    let bus = UsbBusAllocator::new(ControlBus::new(
        device.UDP,
        clocks.peripheral_clocks.udp,
        pins.dm,
        pins.dp,
    ));
    #[cfg(not(any(
        feature = "flash-kira",
        feature = "flash-gemini",
        feature = "flash-keystone-fs",
        feature = "flash-keystone-tkl"
    )))]
    let mut staging = [0; 4096];
    #[cfg(not(any(
        feature = "usb-install-smoke",
        feature = "flash-kira",
        feature = "flash-gemini",
        feature = "flash-keystone-fs",
        feature = "flash-keystone-tkl"
    )))]
    let target = dfu::Staged::new(&mut staging, dfu::verify_staged);
    #[cfg(feature = "usb-install-smoke")]
    let target = dfu::Staged::new(&mut staging, install_staged);
    #[cfg(any(
        feature = "flash-kira",
        feature = "flash-gemini",
        feature = "flash-keystone-fs",
        feature = "flash-keystone-tkl"
    ))]
    let target = persistent::Streaming::new();
    let mut dfu = Dfu::new(bus.interface(), target);
    let strings = StringDescriptors::default().product(PRODUCT);
    #[cfg(feature = "flash-gemini")]
    let strings = strings.manufacturer("Hexgears");
    #[cfg(any(feature = "flash-keystone-fs", feature = "flash-keystone-tkl"))]
    let strings = strings.manufacturer("Input Club");
    let mut usb = UsbDeviceBuilder::new(&bus, UsbVidPid(0x308f, USB_PID))
        .strings(&[strings])
        .unwrap()
        .max_packet_size_0(64)
        .unwrap()
        .build();
    usb.force_reset().unwrap();
    #[cfg(feature = "flash-gemini")]
    let mut addressed = false;
    loop {
        usb.poll(&mut [&mut dfu]);
        dfu.poll_download();
        #[cfg(feature = "flash-gemini")]
        {
            use atsam4_hal::udp::usb_device::device::UsbDeviceState;
            use atsam4_hal::{InputPin, OutputPin, StatefulOutputPin};
            let now = cortex_m::peripheral::DWT::cycle_count();
            match usb.state() {
                UsbDeviceState::Default => addressed = false,
                UsbDeviceState::Addressed | UsbDeviceState::Configured => addressed = true,
                UsbDeviceState::Suspend => {}
            }
            if probe.should_switch(now, addressed) {
                usb.bus().set_connected(false);
                cortex_m::asm::delay(10 * ticks_per_ms);
                let alternate = !mux.is_set_high().unwrap();
                if alternate {
                    mux.set_high().unwrap();
                } else {
                    mux.set_low().unwrap();
                }
                let marker = if alternate { GEMINI_ALT_USB } else { 0 };
                // The factory DFU request uses GPBR0–5. GPBR7 keeps the
                // selected connector across a loader-initiated software reset.
                unsafe { device.GPBR.gpbr[7].write_with_zero(|w| w.bits(marker)) };
                usb.bus().set_connected(true);
            }
            if esc.pressed(esc_sense.is_high().unwrap(), now) {
                // Ignore the still-held Esc on this one restart.
                unsafe { device.GPBR.gpbr[6].write_with_zero(|w| w.bits(GEMINI_ESC_REBOOT)) };
                cortex_m::peripheral::SCB::sys_reset();
            }
        }
        #[cfg(any(
            feature = "flash-kira",
            feature = "flash-gemini",
            feature = "flash-keystone-fs",
            feature = "flash-keystone-tkl"
        ))]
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

#[cfg(feature = "flash-gemini")]
const GEMINI_ALT_USB: u32 = u32::from_be_bytes(*b"GUSB");

#[cfg(feature = "flash-gemini")]
const GEMINI_ESC_REBOOT: u32 = u32::from_be_bytes(*b"GESC");
