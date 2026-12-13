//! Control-endpoint-only USB device. No application-facing class shares EP0.
use mk20dx_hal::usb::UsbBus as Mk20Bus;
use usb_device::{
    bus::{PollResult, UsbBus},
    endpoint::EndpointType,
    UsbDirection,
};

use crate::dfu::{Dfu, BLOCK};

const OUT: u8 = 0;
const IN: u8 = 0x80;
const DEVICE: [u8; 18] = [
    18, 1, 0, 2, 0, 0, 0, 64, 0xfe, 0xca, 0x21, 0x40, 0, 1, 0, 0, 0, 1,
];
const CONFIG: [u8; 27] = [
    9,
    2,
    27,
    0,
    1,
    1,
    0,
    0x80,
    50,
    9,
    4,
    0,
    0,
    0,
    0xfe,
    1,
    2,
    0,
    9,
    0x21,
    0x09,
    100,
    0,
    BLOCK as u8,
    0,
    0x10,
    1,
];

pub struct Control {
    bus: Mk20Bus,
    address: Option<u8>,
    configuration: u8,
    download: Option<(u16, u16)>,
}

impl Control {
    pub fn new(mut bus: Mk20Bus) -> Self {
        bus.alloc_ep(
            UsbDirection::Out,
            Some(OUT.into()),
            EndpointType::Control,
            64,
            0,
        )
        .unwrap();
        bus.alloc_ep(
            UsbDirection::In,
            Some(IN.into()),
            EndpointType::Control,
            64,
            0,
        )
        .unwrap();
        bus.enable();
        Self {
            bus,
            address: None,
            configuration: 0,
            download: None,
        }
    }

    fn stall(&self) {
        self.bus.set_stalled(IN.into(), true);
    }

    fn reply(&self, response: &[u8], length: u16) {
        if self
            .bus
            .write(
                IN.into(),
                &response[..response.len().min(usize::from(length))],
            )
            .is_err()
        {
            self.stall();
        }
    }

    fn setup(&mut self, dfu: &mut Dfu, buf: &[u8; 8]) {
        let value = u16::from_le_bytes([buf[2], buf[3]]);
        let index = u16::from_le_bytes([buf[4], buf[5]]);
        let length = u16::from_le_bytes([buf[6], buf[7]]);
        self.address = None;
        self.download = None;
        match (buf[0], buf[1]) {
            (0x80, 6) if value == 0x0100 && index == 0 => self.reply(&DEVICE, length),
            (0x80, 6) if value == 0x0200 && index == 0 => self.reply(&CONFIG, length),
            (0x81, 6) if value == 0x2100 && index == 0 => self.reply(&CONFIG[18..], length),
            (0x00, 5) if value <= 127 && index == 0 && length == 0 => {
                self.address = Some(value as u8);
                self.reply(&[], 0);
            }
            (0x00, 9) if value <= 1 && index == 0 && length == 0 => {
                self.configuration = value as u8;
                self.reply(&[], 0);
            }
            (0x80, 8) if value == 0 && index == 0 => self.reply(&[self.configuration], length),
            (0x80..=0x82, 0) if value == 0 && index == 0 => self.reply(&[0, 0], length),
            (0x81, 10) if self.configuration == 1 && value == 0 && index == 0 => {
                self.reply(&[0], length)
            }
            (0x01, 11) if self.configuration == 1 && value == 0 && index == 0 && length == 0 => {
                self.reply(&[], 0)
            }
            (0x21, code) if self.configuration == 1 && index == 0 => {
                if code == 1 && (1..=BLOCK as u16).contains(&length) {
                    self.download = Some((value, length));
                } else if length == 0 && dfu.request(code, value, &[]) {
                    self.reply(&[], 0);
                } else {
                    self.stall();
                }
            }
            (0xa1, 3) if self.configuration == 1 && index == 0 => self.reply(&dfu.status(), length),
            (0xa1, 5) if self.configuration == 1 && index == 0 => {
                self.reply(&[dfu.state()], length)
            }
            _ => self.stall(),
        }
    }

    pub fn poll(&mut self, dfu: &mut Dfu) {
        match self.bus.poll() {
            PollResult::Reset => {
                self.bus.reset();
                self.address = None;
                self.configuration = 0;
                self.download = None;
                dfu.reset();
            }
            PollResult::Data {
                ep_out,
                ep_in_complete,
                ep_setup,
            } => {
                if ep_in_complete & 1 != 0 {
                    if let Some(address) = self.address.take() {
                        self.bus.set_device_address(address);
                    }
                }
                if ep_setup & 1 != 0 {
                    let mut setup = [0; 8];
                    if self.bus.read(OUT.into(), &mut setup) == Ok(8) {
                        self.setup(dfu, &setup);
                    }
                } else if ep_out & 1 != 0 {
                    let mut data = [0; BLOCK];
                    if let Ok(length) = self.bus.read(OUT.into(), &mut data) {
                        if let Some((block, expected)) = self.download.take() {
                            if length == usize::from(expected)
                                && dfu.request(1, block, &data[..length])
                            {
                                self.reply(&[], 0);
                            } else {
                                self.stall();
                            }
                        } else if length != 0 {
                            self.stall();
                        }
                    }
                }
            }
            _ => {}
        }
    }
}
