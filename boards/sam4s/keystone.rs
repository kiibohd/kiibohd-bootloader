//! Keystone Fullsize and TKL flash layout, USB identities, and safe GPIO masks.
#![allow(dead_code)]

pub const FULLSIZE_TARGET: u32 = u32::from_be_bytes(*b"KSFS");
pub const TKL_TARGET: u32 = u32::from_be_bytes(*b"KSTK");
pub const APP_END: usize = 0x0047_8000;
pub const FULLSIZE_DFU_PID: u16 = 0x0026;
pub const TKL_DFU_PID: u16 = 0x0028;

/// Release PB4 (Strobe5 / TDI) and PB5 (Strobe6 / TDO) from JTAG to PIOB.
pub const CCFG_SYSIO_PB4_PB5: u32 = (1 << 4) | (1 << 5);

/// Active-LOW P-MOSFET Hall strobe pins on PIOB (Strobe1..Strobe7).
pub const PIOB_STROBE_MASK: u32 =
    (1 << 0) | (1 << 1) | (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 14);

/// Active-LOW P-MOSFET Hall strobe pins on PIOA for TKL (Strobe8..Strobe18).
pub const PIOA_STROBE_MASK_TKL: u32 = (1 << 0)
    | (1 << 1)
    | (1 << 2)
    | (1 << 5)
    | (1 << 6)
    | (1 << 7)
    | (1 << 8)
    | (1 << 9)
    | (1 << 10)
    | (1 << 23)
    | (1 << 24);

/// Active-LOW P-MOSFET Hall strobe pins on PIOA for Fullsize (Strobe8..Strobe22).
pub const PIOA_STROBE_MASK_FS: u32 =
    PIOA_STROBE_MASK_TKL | (1 << 25) | (1 << 26) | (1 << 27) | (1 << 28);

/// PA15 drives IS31FL3743B SDB (active-HIGH) and yellow DFU/debug LEDs (active-LOW).
pub const PIOA_SDB_MASK: u32 = 1 << 15;

/// PA16 drives the optional solenoid N-MOSFET gate (active-HIGH, must boot LOW).
pub const PIOA_SOLENOID_MASK: u32 = 1 << 16;

/// Combined PIOA pins driven LOW during bootloader/DFU (ISSI shutdown + DFU LEDs on + solenoid off).
pub const PIOA_SAFE_LOW_MASK: u32 = PIOA_SDB_MASK | PIOA_SOLENOID_MASK;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keystone_identities_and_layout_are_distinct_and_aligned() {
        let kira = u32::from_be_bytes(*b"KIRA");
        let gemini = u32::from_be_bytes(*b"GEMI");
        assert_ne!(FULLSIZE_TARGET, TKL_TARGET);
        assert_ne!(FULLSIZE_TARGET, kira);
        assert_ne!(FULLSIZE_TARGET, gemini);
        assert_ne!(TKL_TARGET, kira);
        assert_ne!(TKL_TARGET, gemini);
        assert_eq!(APP_END - 0x0040_4000, 464 * 1024);
        assert_eq!(FULLSIZE_DFU_PID, 0x0026);
        assert_eq!(TKL_DFU_PID, 0x0028);
    }

    #[test]
    fn safe_gpio_masks_match_schematic_pin_counts_and_do_not_overlap() {
        assert_eq!(PIOB_STROBE_MASK.count_ones(), 7);
        assert_eq!(PIOA_STROBE_MASK_TKL.count_ones(), 11);
        assert_eq!(PIOA_STROBE_MASK_FS.count_ones(), 15);
        assert_eq!(
            (PIOB_STROBE_MASK.count_ones() + PIOA_STROBE_MASK_TKL.count_ones()),
            18
        );
        assert_eq!(
            (PIOB_STROBE_MASK.count_ones() + PIOA_STROBE_MASK_FS.count_ones()),
            22
        );
        assert_eq!(PIOA_STROBE_MASK_FS & PIOA_SAFE_LOW_MASK, 0);
        // Never touch SWD (PB6/PB7), USB (PB10/PB11), crystal (PB8/PB9), or layout straps (PA29/PA30).
        let reserved_b = (1 << 6) | (1 << 7) | (1 << 8) | (1 << 9) | (1 << 10) | (1 << 11);
        let reserved_a = (1 << 29) | (1 << 30);
        assert_eq!(PIOB_STROBE_MASK & reserved_b, 0);
        assert_eq!((PIOA_STROBE_MASK_FS | PIOA_SAFE_LOW_MASK) & reserved_a, 0);
    }
}
