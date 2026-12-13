use core::ptr::{read_volatile, write_volatile};
use kiibohd_bootloader::{
    MANIFEST_SIZE, Manifest,
    journal::{Journal, RECORD_SIZE, Storage},
    update::{ApplicationFlash, ImageSource},
};

const BANK: usize = 0x0040_0000;
const EFC: usize = 0x400e_0a00;
const PAGE: usize = 512;
pub const UNIT: usize = 8 * PAGE;
const RECORD_MARKER: usize = RECORD_SIZE - 4;

#[derive(Debug, Eq, PartialEq)]
pub enum FlashError {
    Bounds,
    NotErased,
    Command,
    Journal,
}

pub fn erased(start: usize, length: usize) -> bool {
    (start..start + length)
        .step_by(4)
        .all(|word| unsafe { read_volatile(word as *const u32) == u32::MAX })
}

fn read(address: usize, data: &mut [u8]) {
    for (index, byte) in data.iter_mut().enumerate() {
        *byte = unsafe { read_volatile((address + index) as *const u8) };
    }
}

pub(super) fn erase_unit(address: usize) -> Result<(), FlashError> {
    if !(0x0040_4000..0x0047_e000).contains(&address) || !address.is_multiple_of(UNIT) {
        return Err(FlashError::Bounds);
    }
    command(7, ((address - BANK) / PAGE) as u32 | 1)
}

fn program_page(address: usize, bytes: &[u8]) -> Result<(), FlashError> {
    if !(0x0040_4000..0x0047_e000).contains(&address)
        || !address.is_multiple_of(PAGE)
        || bytes.len() > PAGE
    {
        return Err(FlashError::Bounds);
    }
    if !erased(address, PAGE) {
        return Err(FlashError::NotErased);
    }
    for index in 0..PAGE / 4 {
        let mut word = [0xff; 4];
        let offset = index * 4;
        if let Some(tail) = bytes.get(offset..) {
            let count = tail.len().min(4);
            word[..count].copy_from_slice(&tail[..count]);
        }
        unsafe { write_volatile((address + offset) as *mut u32, u32::from_le_bytes(word)) };
    }
    command(1, ((address - BANK) / PAGE) as u32)
}

fn command(opcode: u32, argument: u32) -> Result<(), FlashError> {
    let status = cortex_m::interrupt::free(|_| run_command(0x5a00_0000 | (argument << 8) | opcode));
    if status & 0x0e == 0 {
        Ok(())
    } else {
        Err(FlashError::Command)
    }
}

#[inline(never)]
#[unsafe(link_section = ".data.ramfunc")]
fn run_command(command: u32) -> u32 {
    let fcr = (EFC + 4) as *mut u32;
    let fsr = (EFC + 8) as *const u32;
    unsafe {
        core::arch::asm!("dsb", options(nostack, preserves_flags));
        write_volatile(fcr, command);
    }
    loop {
        let status = unsafe { read_volatile(fsr) };
        if status & 1 != 0 {
            unsafe { core::arch::asm!("dsb", options(nostack, preserves_flags)) };
            return status;
        }
    }
}

pub struct Metadata<const BASE: usize>;

impl<const BASE: usize> Metadata<BASE> {
    fn address(slot: usize) -> Result<usize, FlashError> {
        if slot < 2 {
            Ok(BASE + slot * UNIT)
        } else {
            Err(FlashError::Bounds)
        }
    }
}

impl<const BASE: usize> Storage for Metadata<BASE> {
    type Error = FlashError;

    fn read(&mut self, slot: usize, record: &mut [u8; RECORD_SIZE]) -> Result<(), Self::Error> {
        let address = Self::address(slot)?;
        let (body, marker) = record.split_at_mut(RECORD_MARKER);
        read(address, body);
        read(address + PAGE, marker);
        Ok(())
    }

    fn erase(&mut self, slot: usize) -> Result<(), Self::Error> {
        erase_unit(Self::address(slot)?)
    }

    fn program(&mut self, slot: usize, offset: usize, bytes: &[u8]) -> Result<(), Self::Error> {
        let address = Self::address(slot)?;
        match (offset, bytes.len()) {
            (0, RECORD_MARKER) => program_page(address, bytes),
            (RECORD_MARKER, 4) => program_page(address + PAGE, bytes),
            _ => Err(FlashError::Bounds),
        }
    }
}

pub struct Installed<const IMAGE: usize, const CAPACITY: usize, const JOURNAL: usize>;

impl<const IMAGE: usize, const CAPACITY: usize, const JOURNAL: usize> ImageSource
    for Installed<IMAGE, CAPACITY, JOURNAL>
{
    type Error = FlashError;

    fn read(&mut self, offset: u32, data: &mut [u8]) -> Result<(), Self::Error> {
        let offset = offset as usize;
        if offset > CAPACITY || data.len() > CAPACITY - offset {
            return Err(FlashError::Bounds);
        }
        read(IMAGE + offset, data);
        Ok(())
    }
}

impl<const IMAGE: usize, const CAPACITY: usize, const JOURNAL: usize> ApplicationFlash
    for Installed<IMAGE, CAPACITY, JOURNAL>
{
    fn begin(&mut self, manifest: &Manifest) -> Result<(), Self::Error> {
        const { assert!(IMAGE.is_multiple_of(UNIT) && CAPACITY.is_multiple_of(UNIT)) };
        if manifest.address() as usize != IMAGE || manifest.length() as usize > CAPACITY {
            return Err(FlashError::Bounds);
        }
        Journal::new(Metadata::<JOURNAL>)
            .begin(manifest.version())
            .map_err(|_| FlashError::Journal)?;
        Ok(())
    }

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Self::Error> {
        let offset = offset as usize;
        if offset >= CAPACITY
            || !offset.is_multiple_of(PAGE)
            || bytes.is_empty()
            || bytes.len() > PAGE.min(CAPACITY - offset)
        {
            return Err(FlashError::Bounds);
        }
        // Limit each DFU block to one sector erase and one page program.
        if offset.is_multiple_of(UNIT) {
            erase_unit(IMAGE + offset)?;
        }
        program_page(IMAGE + offset, bytes)
    }

    fn commit(&mut self, manifest: &[u8; MANIFEST_SIZE], version: u32) -> Result<(), Self::Error> {
        Journal::new(Metadata::<JOURNAL>)
            .commit(manifest, version)
            .map_err(|_| FlashError::Journal)
    }
}

#[cfg(any(feature = "usb-install-smoke", feature = "install-smoke"))]
pub struct Staged<'a>(pub &'a [u8]);

#[cfg(any(feature = "usb-install-smoke", feature = "install-smoke"))]
impl ImageSource for Staged<'_> {
    type Error = FlashError;

    fn read(&mut self, offset: u32, data: &mut [u8]) -> Result<(), Self::Error> {
        let offset = offset as usize;
        data.copy_from_slice(
            self.0
                .get(offset..offset + data.len())
                .ok_or(FlashError::Bounds)?,
        );
        Ok(())
    }
}
