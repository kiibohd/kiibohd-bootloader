#![no_std]
#![no_main]

use core::ptr::{addr_of_mut, read_volatile, write_volatile};
use kiibohd_bootloader::{
    Error, Layout, MANIFEST_SIZE, Manifest, PublicKey,
    journal::{Journal, RECORD_SIZE, Storage},
    update::{self, ApplicationFlash, ImageSource, InstallError},
};
use panic_halt as _;

#[path = "../../sam4s/handoff.rs"]
mod handoff;
mod install_fixture;

const BANK: usize = 0x0040_0000;
const EFC: usize = 0x400e_0a00;
const PAGE: usize = 512;
const UNIT: usize = 8 * PAGE;
const TEST_IMAGE: usize = 0x0047_8000;
const END: usize = TEST_IMAGE + 3 * UNIT;
const RECORD_MARKER: usize = RECORD_SIZE - 4;

const LAYOUT: Layout = Layout {
    target: 0x4b49_5241,
    application: TEST_IMAGE as u32..(TEST_IMAGE + UNIT) as u32,
    stack: 0x2000_0000..0x2002_0000,
};

#[unsafe(no_mangle)]
static mut KIRA_INSTALL_RESULT: u32 = 0;

#[derive(Debug, Eq, PartialEq)]
enum FlashError {
    Bounds,
    NotErased,
    Command,
    Journal,
}

fn erased(start: usize, length: usize) -> bool {
    (start..start + length)
        .step_by(4)
        .all(|word| unsafe { read_volatile(word as *const u32) == u32::MAX })
}

fn read(address: usize, data: &mut [u8]) {
    for (index, byte) in data.iter_mut().enumerate() {
        *byte = unsafe { read_volatile((address + index) as *const u8) };
    }
}

fn erase_unit(address: usize) -> Result<(), FlashError> {
    if !(TEST_IMAGE..END).contains(&address) || !address.is_multiple_of(UNIT) {
        return Err(FlashError::Bounds);
    }
    command(7, ((address - BANK) / PAGE) as u32 | 1)
}

fn program_page(address: usize, bytes: &[u8]) -> Result<(), FlashError> {
    if !(TEST_IMAGE..END).contains(&address) || !address.is_multiple_of(PAGE) || bytes.len() > PAGE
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
    cortex_m::asm::dsb();
    unsafe { write_volatile(fcr, command) };
    loop {
        let status = unsafe { read_volatile(fsr) };
        if status & 1 != 0 {
            cortex_m::asm::dsb();
            return status;
        }
    }
}

struct Metadata;

impl Metadata {
    fn address(slot: usize) -> Result<usize, FlashError> {
        if slot < 2 {
            Ok(TEST_IMAGE + (slot + 1) * UNIT)
        } else {
            Err(FlashError::Bounds)
        }
    }
}

impl Storage for Metadata {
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

struct Installed;

impl ImageSource for Installed {
    type Error = FlashError;

    fn read(&mut self, offset: u32, data: &mut [u8]) -> Result<(), Self::Error> {
        let offset = offset as usize;
        if offset > UNIT || data.len() > UNIT - offset {
            return Err(FlashError::Bounds);
        }
        read(TEST_IMAGE + offset, data);
        Ok(())
    }
}

impl ApplicationFlash for Installed {
    fn begin(&mut self, manifest: &Manifest) -> Result<(), Self::Error> {
        if manifest.address() as usize != TEST_IMAGE || manifest.length() as usize > UNIT {
            return Err(FlashError::Bounds);
        }
        Journal::new(Metadata)
            .begin(manifest.version())
            .map_err(|_| FlashError::Journal)?;
        erase_unit(TEST_IMAGE)
    }

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Self::Error> {
        let offset = offset as usize;
        if offset >= UNIT || bytes.len() > UNIT - offset {
            return Err(FlashError::Bounds);
        }
        program_page(TEST_IMAGE + offset, bytes)
    }

    fn commit(&mut self, manifest: &[u8; MANIFEST_SIZE], version: u32) -> Result<(), Self::Error> {
        Journal::new(Metadata)
            .commit(manifest, version)
            .map_err(|_| FlashError::Journal)
    }
}

struct Staged<'a>(&'a [u8]);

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

fn run() -> u32 {
    if !erased(TEST_IMAGE, END - TEST_IMAGE) {
        return 1;
    }
    let key: &PublicKey = install_fixture::KEY[1..].try_into().unwrap();
    let mut tampered = install_fixture::IMAGE;
    tampered[12] ^= 1;
    let mut flash = Installed;
    let bad = update::install(
        &install_fixture::MANIFEST,
        key,
        &LAYOUT,
        0,
        &mut Staged(&tampered),
        &mut flash,
    );
    if !matches!(bad, Err(InstallError::Image(Error::Digest)))
        || !erased(TEST_IMAGE, END - TEST_IMAGE)
    {
        return 2;
    }

    let install = update::install(
        &install_fixture::MANIFEST,
        key,
        &LAYOUT,
        0,
        &mut Staged(&install_fixture::IMAGE),
        &mut flash,
    );
    let boot = update::verify_boot(&mut Journal::new(Metadata), key, &LAYOUT, &mut flash);
    if let (Ok(installed), Ok(verified)) = (install, boot)
        && installed == verified
    {
        // The signed fixture executes from the scratch flash and calls the
        // SRAM continuation with its cookie and the MSP it actually observed.
        unsafe { handoff::jump(TEST_IMAGE as u32, verified, fixture_return) };
    }
    cleanup(3)
}

extern "C" fn fixture_return(cookie: u32, stack: u32) -> ! {
    let vtor = 0xe000_ed08 as *mut u32;
    let actual_vtor = unsafe { read_volatile(vtor) };
    unsafe { write_volatile(vtor, 0x2000_0000) };
    cortex_m::asm::dsb();
    cortex_m::asm::isb();
    let result = if cookie == 0x42 && stack == 0x2001_f000 && actual_vtor == TEST_IMAGE as u32 {
        0x4b42_4c04
    } else {
        5
    };
    finish(cleanup(result))
}

fn cleanup(result: u32) -> u32 {
    let cleaned = (TEST_IMAGE..END)
        .step_by(UNIT)
        .all(|address| erase_unit(address).is_ok())
        && erased(TEST_IMAGE, END - TEST_IMAGE);
    if cleaned { result } else { 4 }
}

#[cortex_m_rt::entry]
fn main() -> ! {
    let _peripherals = atsam4_hal::pac::Peripherals::take().unwrap();
    // SRAM diagnostic only. The debugger resets the target afterward.
    unsafe { write_volatile(0x400e_1454 as *mut u32, 1 << 15) };
    finish(run())
}

fn finish(result: u32) -> ! {
    unsafe { write_volatile(addr_of_mut!(KIRA_INSTALL_RESULT), result) };
    kira_install_done()
}

#[inline(never)]
#[unsafe(no_mangle)]
extern "C" fn kira_install_done() -> ! {
    cortex_m::asm::bkpt();
    loop {
        core::hint::spin_loop();
    }
}
