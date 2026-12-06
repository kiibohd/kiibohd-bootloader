use atsam4_hal::udp::usb_device::{
    Result as UsbResult,
    class_prelude::*,
    control::{Recipient, RequestType},
};
use kiibohd_bootloader::{MANIFEST_SIZE, download::Download};

use crate::{LAYOUT, PUBLIC_KEY};

const TRANSFER: usize = 64;
const STAGE_SIZE: usize = 4096;
const DFU_IDLE: u8 = 2;
const DOWNLOAD_IDLE: u8 = 5;
const ERROR: u8 = 10;
const ERR_FILE: u8 = 2;
const ERR_STALLED_PACKET: u8 = 15;

pub struct Dfu {
    interface: InterfaceNumber,
    download: Option<Download<'static>>,
    staging: [u8; STAGE_SIZE],
    pending: Option<(u16, usize)>,
    packet: [u8; TRANSFER],
    state: u8,
    status: u8,
}

impl Dfu {
    pub fn new(interface: InterfaceNumber) -> Self {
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

    pub fn poll_download(&mut self, finalize: impl FnOnce(&[u8; MANIFEST_SIZE], &[u8]) -> bool) {
        let Some((block, count)) = self.pending.take() else {
            return;
        };
        if count == 0 {
            let verified = self
                .download
                .take()
                .and_then(|download| download.finish::<()>(block).ok())
                .is_some_and(|header| finalize(&header, &self.staging));
            if verified {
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
        // Manifestation tolerant, download supported, DFU 1.1.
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

#[allow(dead_code)]
pub fn verify_staged(header: &[u8; MANIFEST_SIZE], staging: &[u8]) -> bool {
    let Ok(manifest) = kiibohd_bootloader::Manifest::authenticate(header, &PUBLIC_KEY, &LAYOUT, 0)
    else {
        return false;
    };
    let Some(data) = staging.get(..manifest.length() as usize) else {
        return false;
    };
    let mut image = manifest.verifier();
    image.update(data).is_ok() && image.finish(&LAYOUT).is_ok()
}
