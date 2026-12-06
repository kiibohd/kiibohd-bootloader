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
            Result as UsbResult,
            class_prelude::*,
            control::{Recipient, RequestType},
            device::{UsbDeviceBuilder, UsbVidPid},
        },
    },
};
use kiibohd_bootloader::{Layout, Manifest, PublicKey, download::Download};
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

const TRANSFER: usize = 64;
const STAGE_SIZE: usize = 4096;
const DFU_IDLE: u8 = 2;
const DOWNLOAD_IDLE: u8 = 5;
const ERROR: u8 = 10;
const ERR_FILE: u8 = 2;
const ERR_STALLED_PACKET: u8 = 15;

struct Dfu {
    interface: InterfaceNumber,
    download: Option<Download<'static>>,
    staging: [u8; STAGE_SIZE],
    pending: Option<(u16, usize)>,
    packet: [u8; TRANSFER],
    state: u8,
    status: u8,
}

impl Dfu {
    fn new(interface: InterfaceNumber) -> Self {
        Self {
            interface,
            download: None,
            staging: [0; STAGE_SIZE],
            pending: None,
            packet: [0; TRANSFER],
            state: DFU_IDLE,
            status: 0,
        }
    }

    fn reset_session(&mut self) {
        self.download = None;
        self.pending = None;
        self.state = DFU_IDLE;
        self.status = 0;
    }

    fn poll_download(&mut self) {
        let Some((block, count)) = self.pending.take() else {
            return;
        };
        if count == 0 {
            let verified = self.download.take().and_then(|download| {
                let header = download.finish::<()>(block).ok()?;
                let manifest = Manifest::authenticate(&header, &PUBLIC_KEY, &LAYOUT, 0).ok()?;
                let mut image = manifest.verifier();
                image
                    .update(self.staging.get(..manifest.length() as usize)?)
                    .ok()?;
                image.finish(&LAYOUT).ok()
            });
            if verified.is_some() {
                self.reset_session();
            } else {
                self.fail(ERR_FILE);
            }
            return;
        }

        let download = self
            .download
            .get_or_insert_with(|| Download::new(&PUBLIC_KEY, &LAYOUT, 0));
        let staging = &mut self.staging;
        if download
            .write_block(block, &self.packet[..count], |offset, data| {
                let offset = offset as usize;
                staging
                    .get_mut(offset..offset + data.len())
                    .ok_or(())?
                    .copy_from_slice(data);
                Ok::<(), ()>(())
            })
            .is_ok()
        {
            self.state = DOWNLOAD_IDLE;
        } else {
            self.fail(ERR_FILE);
        }
    }

    fn fail(&mut self, status: u8) {
        self.state = ERROR;
        self.status = status;
        self.pending = None;
        self.download = None;
    }

    fn matches(&self, request: &atsam4_hal::udp::usb_device::control::Request) -> bool {
        request.request_type == RequestType::Class
            && request.recipient == Recipient::Interface
            && request.index == u16::from(u8::from(self.interface))
    }
}

impl<B: UsbBus> UsbClass<B> for Dfu {
    fn get_configuration_descriptors(&self, writer: &mut DescriptorWriter) -> UsbResult<()> {
        writer.interface(self.interface, 0xfe, 1, 2)?;
        // Manifestation tolerant, download to SRAM only, DFU 1.1.
        writer.write(0x21, &[0x05, 0, 0, TRANSFER as u8, 0, 0x01, 0x01])
    }

    fn reset(&mut self) {
        self.reset_session();
    }

    fn control_in(&mut self, transfer: ControlIn<B>) {
        let request = transfer.request();
        if !self.matches(request) {
            return;
        }
        match request.request {
            3 => {
                let _ = transfer.accept_with(&[self.status, 0, 0, 0, self.state, 0]);
            }
            5 => {
                let _ = transfer.accept_with(&[self.state]);
            }
            _ => {}
        }
    }

    fn control_out(&mut self, transfer: ControlOut<B>) {
        let request = transfer.request();
        if !self.matches(request) {
            return;
        }
        match request.request {
            1 if matches!(self.state, DFU_IDLE | DOWNLOAD_IDLE)
                && self.pending.is_none()
                && transfer.data().len() <= TRANSFER =>
            {
                let data = transfer.data();
                self.packet[..data.len()].copy_from_slice(data);
                let pending = (request.value, data.len());
                if transfer.accept().is_ok() {
                    self.pending = Some(pending);
                }
            }
            4 | 6 if request.length == 0 => {
                self.reset_session();
                let _ = transfer.accept();
            }
            _ => {
                self.fail(ERR_STALLED_PACKET);
                let _ = transfer.reject();
            }
        }
    }
}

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
    let bus = UsbBusAllocator::new(UdpBus::new(
        device.UDP,
        clocks.peripheral_clocks.udp,
        pins.dm,
        pins.dp,
    ));
    let mut dfu = Dfu::new(bus.interface());
    let mut usb = UsbDeviceBuilder::new(&bus, UsbVidPid(0x308f, 0x0012))
        .product("SAM4SD32C SRAM DFU diagnostic")
        .max_packet_size_0(64)
        .build();
    loop {
        usb.poll(&mut [&mut dfu]);
        dfu.poll_download();
    }
}
