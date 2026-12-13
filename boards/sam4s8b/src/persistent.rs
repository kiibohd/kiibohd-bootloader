use atsam4_hal::pac::{GPBR, PMC, RSTC, UDP};
use kiibohd_bootloader::{
    Layout, Manifest,
    download::CompletedDownload,
    journal::{Journal, State},
    update,
};

use crate::{
    PUBLIC_KEY,
    flash::{Installed, Metadata, UNIT},
};

#[path = "../../sam4s/handoff.rs"]
mod handoff;

const APPLICATION: usize = 0x0040_4000;
const JOURNAL: usize = 0x0047_c000;
// Gemini and Keystone reserve both RTIC and RMK settings before the signed journal.
#[cfg(feature = "flash-gemini")]
const APPLICATION_END: usize = crate::gemini::APP_END;
#[cfg(any(feature = "flash-keystone-fs", feature = "flash-keystone-tkl"))]
const APPLICATION_END: usize = crate::keystone::APP_END;
#[cfg(not(any(
    feature = "flash-gemini",
    feature = "flash-keystone-fs",
    feature = "flash-keystone-tkl"
)))]
const APPLICATION_END: usize = 0x0047_a000;
const CAPACITY: usize = APPLICATION_END - APPLICATION;
type Application = Installed<APPLICATION, CAPACITY, JOURNAL>;
const METADATA: Metadata<JOURNAL> = Metadata;

const _: () = assert!(CAPACITY.is_multiple_of(UNIT));
#[cfg(any(
    feature = "flash-gemini",
    feature = "flash-keystone-fs",
    feature = "flash-keystone-tkl"
))]
const _: () = assert!(APPLICATION_END + 4 * UNIT == JOURNAL);
#[cfg(not(any(
    feature = "flash-gemini",
    feature = "flash-keystone-fs",
    feature = "flash-keystone-tkl"
)))]
const _: () = assert!(APPLICATION_END + 2 * UNIT == JOURNAL);
const _: () = assert!(JOURNAL + 2 * UNIT == 0x0047_e000);

pub const LAYOUT: Layout = Layout {
    #[cfg(feature = "flash-gemini")]
    target: crate::gemini::TARGET,
    #[cfg(feature = "flash-keystone-fs")]
    target: crate::keystone::FULLSIZE_TARGET,
    #[cfg(feature = "flash-keystone-tkl")]
    target: crate::keystone::TKL_TARGET,
    #[cfg(not(any(
        feature = "flash-gemini",
        feature = "flash-keystone-fs",
        feature = "flash-keystone-tkl"
    )))]
    target: 0x4b49_5241,
    application: APPLICATION as u32..APPLICATION_END as u32,
    stack: 0x2000_0000..0x2002_0000,
};

pub fn try_boot(reset: &RSTC, backup: &GPBR, udp: &UDP, stay_in_dfu: bool) {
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
    if stay_in_dfu || requested || reset_type.is_user_rst() || reset_type.is_wdt_rst() {
        return;
    }
    let mut flash: Application = Installed;
    if let Ok(vectors) = update::verify_boot(
        &mut Journal::new(METADATA),
        &PUBLIC_KEY,
        &LAYOUT,
        &mut flash,
    ) {
        disconnect_usb(udp);
        // Applications may reconfigure PLLA during startup. Run their entry on
        // the main crystal while retaining the configured flash wait states.
        let pmc = unsafe { &*PMC::ptr() };
        pmc.pmc_mckr.modify(|_, w| w.css().main_clk());
        while pmc.pmc_sr.read().mckrdy().bit_is_clear() {}
        unsafe { handoff::boot(APPLICATION as u32, vectors) };
    }
}

fn disconnect_usb(udp: &UDP) {
    // A debugger or software reset can leave the host tracking the DFU
    // device. Give the host a disconnect before the application attaches.
    let pmc = unsafe { &*PMC::ptr() };
    let clock_was_enabled = pmc.pmc_pcsr1.read().pid34().bit();
    unsafe { pmc.pmc_pcer1.write_with_zero(|w| w.pid34().set_bit()) };
    udp.txvc.modify(|_, w| w.puon().clear_bit());
    // At the maximum 120 MHz master clock this allows at least 10 ms.
    cortex_m::asm::delay(1_200_000);
    if !clock_was_enabled {
        unsafe { pmc.pmc_pcdr1.write_with_zero(|w| w.pid34().set_bit()) };
    }
}

pub struct Streaming(update::InPlace<Application>);

impl Streaming {
    pub const fn new() -> Self {
        Self(update::InPlace::new(Installed))
    }
}

impl crate::dfu::Target for Streaming {
    const REBOOT_AFTER_DETACH: bool = true;

    fn minimum_version(&self) -> Option<u32> {
        match Journal::new(METADATA).state().ok()? {
            State::Recovery { minimum_version }
            | State::BootCandidate {
                minimum_version, ..
            } => Some(minimum_version),
        }
    }

    fn reset(&mut self) {
        self.0.reset();
    }

    fn write(&mut self, manifest: &Manifest, offset: u32, bytes: &[u8]) -> bool {
        self.0.write(manifest, offset, bytes).is_ok()
    }

    fn finish(&mut self, download: CompletedDownload) -> bool {
        self.0.finish(download, &LAYOUT).is_ok()
    }
}
