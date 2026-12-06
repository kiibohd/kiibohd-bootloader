use atsam4_hal::pac::{GPBR, RSTC};
use kiibohd_bootloader::{
    Layout, MANIFEST_SIZE,
    journal::{Journal, State},
    update,
};

use crate::{
    PUBLIC_KEY,
    flash::{Installed, Metadata, Staged, UNIT},
};

#[path = "../../sam4s/handoff.rs"]
mod handoff;

const APPLICATION: usize = 0x0040_4000;
const JOURNAL: usize = 0x0047_c000;
const STAGING_SIZE: usize = 96 * 1024;
const INSTALLED: Installed<APPLICATION, STAGING_SIZE, JOURNAL> = Installed;
const METADATA: Metadata<JOURNAL> = Metadata;

const _: () = assert!(APPLICATION + STAGING_SIZE <= JOURNAL);
const _: () = assert!(JOURNAL + 2 * UNIT == 0x0047_e000);

pub const LAYOUT: Layout = Layout {
    target: 0x4b49_5241,
    application: APPLICATION as u32..(APPLICATION + STAGING_SIZE) as u32,
    stack: 0x2000_0000..0x2002_0000,
};

pub fn staging() -> &'static mut [u8] {
    cortex_m::singleton!(: [u8; STAGING_SIZE] = [0; STAGING_SIZE]).unwrap()
}

pub fn try_boot(reset: &RSTC, backup: &GPBR) {
    // Same GPBR marker as the factory bootloader. It requests signed DFU.
    let magic = b"\xff\x00\x7fRESET TO LOADER\x7f\x00\xff\x00\x00\x00";
    let (words, _) = magic.as_chunks::<4>();
    let requested = backup
        .gpbr
        .iter()
        .zip(words)
        .all(|(reg, word)| reg.read().bits() == u32::from_le_bytes(*word));
    if requested {
        for reg in backup.gpbr.iter().take(words.len()) {
            unsafe { reg.write_with_zero(|w| w.bits(0)) };
        }
    }
    let reset_type = reset.sr.read().rsttyp();
    if requested || reset_type.is_user_rst() || reset_type.is_wdt_rst() {
        return;
    }
    if let Ok(vectors) =
        update::verify_boot(&mut Journal::new(METADATA), &PUBLIC_KEY, &LAYOUT, &mut {
            INSTALLED
        })
    {
        // USB and the peripheral clocks are still in their reset state.
        unsafe { handoff::boot(APPLICATION as u32, vectors) };
    }
}

pub fn install(header: &[u8; MANIFEST_SIZE], staged: &[u8]) -> bool {
    let minimum_version = match Journal::new(METADATA).state() {
        Ok(
            State::Recovery { minimum_version }
            | State::BootCandidate {
                minimum_version, ..
            },
        ) => minimum_version,
        Err(_) => return false,
    };
    let mut flash = INSTALLED;
    update::install(
        header,
        &PUBLIC_KEY,
        &LAYOUT,
        minimum_version,
        &mut Staged(staged),
        &mut flash,
    )
    .is_ok()
}
