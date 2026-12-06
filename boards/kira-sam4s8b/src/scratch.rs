use kiibohd_bootloader::Layout;

use crate::flash::{self, UNIT};
pub use crate::flash::{Staged, erased};

pub const TEST_IMAGE: usize = 0x0047_8000;
const JOURNAL: usize = TEST_IMAGE + UNIT;
pub const END: usize = JOURNAL + 2 * UNIT;

pub const LAYOUT: Layout = Layout {
    target: 0x4b49_5241,
    application: TEST_IMAGE as u32..JOURNAL as u32,
    stack: 0x2000_0000..0x2002_0000,
};

pub const METADATA: flash::Metadata<JOURNAL> = flash::Metadata;
pub const INSTALLED: flash::Installed<TEST_IMAGE, UNIT, JOURNAL> = flash::Installed;

pub fn clear() -> bool {
    (TEST_IMAGE..END)
        .step_by(UNIT)
        .all(|address| flash::erase_unit(address).is_ok())
        && erased(TEST_IMAGE, END - TEST_IMAGE)
}
