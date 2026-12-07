use atsam4_hal::udp::usb_device::{
    Result as UsbResult,
    class_prelude::*,
    control::{Recipient, RequestType},
};
use kiibohd_bootloader::{
    MANIFEST_SIZE, Manifest,
    download::{CompletedDownload, Download},
};

use crate::{LAYOUT, PUBLIC_KEY};

const TRANSFER: usize = 64;
const DFU_IDLE: u8 = 2;
const DOWNLOAD_IDLE: u8 = 5;
const ERROR: u8 = 10;
const ERR_FILE: u8 = 2;
const ERR_STALLED_PACKET: u8 = 15;

pub trait Target {
    const REBOOT_AFTER_DETACH: bool = false;

    fn minimum_version(&self) -> Option<u32> {
        Some(0)
    }
    fn reset(&mut self) {}
    fn write(&mut self, manifest: &Manifest, offset: u32, bytes: &[u8]) -> bool;
    fn finish(&mut self, download: CompletedDownload) -> bool;
}

#[allow(dead_code)]
pub struct Staged<'a> {
    buffer: &'a mut [u8],
    finalize: fn(&[u8; MANIFEST_SIZE], &[u8]) -> bool,
}

impl<'a> Staged<'a> {
    #[allow(dead_code)]
    pub fn new(buffer: &'a mut [u8], finalize: fn(&[u8; MANIFEST_SIZE], &[u8]) -> bool) -> Self {
        Self { buffer, finalize }
    }
}

impl Target for Staged<'_> {
    fn write(&mut self, _: &Manifest, offset: u32, bytes: &[u8]) -> bool {
        let offset = offset as usize;
        if let Some(destination) = self.buffer.get_mut(offset..offset + bytes.len()) {
            destination.copy_from_slice(bytes);
            true
        } else {
            false
        }
    }

    fn finish(&mut self, download: CompletedDownload) -> bool {
        (self.finalize)(download.header(), self.buffer)
    }
}

pub struct Dfu<T> {
    interface: InterfaceNumber,
    download: Option<Download<'static>>,
    target: T,
    pending: Option<(u16, usize)>,
    packet: [u8; TRANSFER],
    state: u8,
    status: u8,
    committed: bool,
    reboot: bool,
}

impl<T: Target> Dfu<T> {
    pub fn new(interface: InterfaceNumber, target: T) -> Self {
        Self {
            interface,
            download: None,
            target,
            pending: None,
            packet: [0; TRANSFER],
            state: DFU_IDLE,
            status: 0,
            committed: false,
            reboot: false,
        }
    }

    fn reset_session(&mut self) {
        self.download = None;
        self.pending = None;
        self.target.reset();
        self.state = DFU_IDLE;
        self.status = 0;
        self.committed = false;
    }

    #[allow(dead_code)]
    pub fn reboot_requested(&self) -> bool {
        self.reboot
    }

    pub fn poll_download(&mut self) {
        let Some((block, count)) = self.pending.take() else {
            return;
        };
        if count == 0 {
            let verified = self
                .download
                .take()
                .and_then(|download| download.complete::<()>(block).ok())
                .is_some_and(|download| self.target.finish(download));
            if verified {
                self.reset_session();
                self.committed = true;
            } else {
                self.fail(ERR_FILE);
            }
            return;
        }

        if self.download.is_none() {
            let Some(floor) = self.target.minimum_version() else {
                self.fail(ERR_FILE);
                return;
            };
            self.download = Some(Download::new(&PUBLIC_KEY, &LAYOUT, floor));
        }
        let target = &mut self.target;
        if self
            .download
            .as_mut()
            .unwrap()
            .write_authorized_block(block, &self.packet[..count], |manifest, offset, data| {
                target.write(manifest, offset, data).then_some(()).ok_or(())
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
        self.committed = false;
        self.download = None;
        self.target.reset();
    }

    fn matches(&self, request: &atsam4_hal::udp::usb_device::control::Request) -> bool {
        request.request_type == RequestType::Class
            && request.recipient == Recipient::Interface
            && request.index == u16::from(u8::from(self.interface))
    }
}

impl<B: UsbBus, T: Target> UsbClass<B> for Dfu<T> {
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
            0 if T::REBOOT_AFTER_DETACH && self.committed && request.length == 0 => {
                if transfer.accept().is_ok() {
                    self.reboot = true;
                }
            }
            1 if matches!(self.state, DFU_IDLE | DOWNLOAD_IDLE)
                && self.pending.is_none()
                && transfer.data().len() <= TRANSFER =>
            {
                self.committed = false;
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
