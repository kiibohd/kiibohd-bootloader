#![no_std]
#![no_main]

use core::ptr::{addr_of_mut, read_volatile, write_volatile};
use kiibohd_bootloader::journal::{Journal, RECORD_SIZE, State, Storage};
use panic_halt as _;

const BANK1: usize = 0x0050_0000;
const EFC1: usize = 0x400e_0c00;
const SCRATCH: usize = 0x005f_e000;
const PAGE: usize = 512;
const ERASE_UNIT: usize = 8 * PAGE;
const MARKER: usize = RECORD_SIZE - 4;
const SUCCESS: u32 = 0x4b42_4c02;

#[unsafe(no_mangle)]
static mut FLASH_SMOKE_RESULT: u32 = 0;

#[derive(Debug, Eq, PartialEq)]
enum FlashError {
    Bounds,
    NotErased,
    Command,
}

struct ScratchFlash;

impl ScratchFlash {
    fn address(slot: usize) -> Result<usize, FlashError> {
        if slot < 2 {
            Ok(SCRATCH + slot * ERASE_UNIT)
        } else {
            Err(FlashError::Bounds)
        }
    }

    fn erased(address: usize, length: usize) -> bool {
        (address..address + length)
            .step_by(4)
            .all(|word| unsafe { read_volatile(word as *const u32) == u32::MAX })
    }
}

impl Storage for ScratchFlash {
    type Error = FlashError;

    fn read(&mut self, slot: usize, record: &mut [u8; RECORD_SIZE]) -> Result<(), Self::Error> {
        let base = Self::address(slot)?;
        let (body, marker) = record.split_at_mut(MARKER);
        for (address, bytes) in [(base, body), (base + PAGE, marker)] {
            for (index, byte) in bytes.iter_mut().enumerate() {
                *byte = unsafe { read_volatile((address + index) as *const u8) };
            }
        }
        Ok(())
    }

    fn erase(&mut self, slot: usize) -> Result<(), Self::Error> {
        let base = Self::address(slot)?;
        let page = ((base - BANK1) / PAGE) as u32;
        // EPA argument low bits 01 select eight pages.
        command(7, page | 1)
    }

    fn program(&mut self, slot: usize, offset: usize, bytes: &[u8]) -> Result<(), Self::Error> {
        let base = Self::address(slot)?;
        let address = match (offset, bytes.len()) {
            (0, MARKER) => base,
            (MARKER, 4) => base + PAGE,
            _ => return Err(FlashError::Bounds),
        };
        if !Self::erased(address, PAGE) {
            return Err(FlashError::NotErased);
        }

        for index in 0..PAGE / 4 {
            let start = index * 4;
            let word = bytes.get(start..start + 4).map_or(u32::MAX, |word| {
                u32::from_le_bytes(word.try_into().unwrap())
            });
            unsafe { write_volatile((address + start) as *mut u32, word) };
        }
        command(1, ((address - BANK1) / PAGE) as u32)
    }
}

fn command(opcode: u32, argument: u32) -> Result<(), FlashError> {
    let command = 0x5a00_0000 | (argument << 8) | opcode;
    let status = cortex_m::interrupt::free(|_| run_command(command));
    if status & 0x0e == 0 {
        Ok(())
    } else {
        Err(FlashError::Command)
    }
}

// Keep the command and busy wait in SRAM so the target never fetches
// instructions from a flash bank that is being erased or programmed.
#[inline(never)]
#[unsafe(link_section = ".data.ramfunc")]
fn run_command(command: u32) -> u32 {
    let fcr = (EFC1 + 4) as *mut u32;
    let fsr = (EFC1 + 8) as *const u32;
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

#[cortex_m_rt::entry]
fn main() -> ! {
    let _peripherals = atsam4_hal::pac::Peripherals::take().unwrap();
    // The watchdog is disabled for this SRAM diagnostic only.
    unsafe { write_volatile(0x400e_1454 as *mut u32, 1 << 15) };
    let status = if !ScratchFlash::erased(SCRATCH, 2 * ERASE_UNIT) {
        1
    } else {
        let mut journal = Journal::new(ScratchFlash);
        let manifest = [0x42; 120];
        let verified = journal.begin(7).is_ok()
            && journal.state() == Ok(State::Recovery { minimum_version: 0 })
            && journal.commit(&manifest, 7).is_ok()
            && journal.state()
                == Ok(State::BootCandidate {
                    minimum_version: 7,
                    manifest,
                });
        let mut flash = ScratchFlash;
        let cleaned = flash.erase(0).is_ok()
            && flash.erase(1).is_ok()
            && ScratchFlash::erased(SCRATCH, 2 * ERASE_UNIT);
        match (verified, cleaned) {
            (true, true) => SUCCESS,
            (false, true) => 2,
            _ => 3,
        }
    };
    unsafe { write_volatile(addr_of_mut!(FLASH_SMOKE_RESULT), status) };
    loop {
        core::hint::spin_loop();
    }
}
