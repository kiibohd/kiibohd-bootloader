use mk20dx_hal::flash::{Flash, FlashError, SECTOR_SIZE};

use crate::{vector_valid, APP_START, COMMIT_ADDR};

pub(crate) const BLOCK: usize = 64;
const MAGIC: u32 = 0x4b323044;
const OK: u8 = 0;
const ERR_WRITE: u8 = 3;
const ERR_ADDRESS: u8 = 8;
const ERR_NOT_DONE: u8 = 9;
const IDLE: u8 = 2;
const SYNC: u8 = 3;
const DOWNLOAD_IDLE: u8 = 5;
const MANIFEST_SYNC: u8 = 6;
const MANIFEST_WAIT_RESET: u8 = 8;
const ERROR: u8 = 10;

fn crc_update(mut crc: u32, bytes: &[u8]) -> u32 {
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    crc
}

fn image_matches(end: u32, crc: u32) -> bool {
    if !vector_valid(end) {
        return false;
    }
    let image =
        unsafe { core::slice::from_raw_parts(APP_START as *const u8, (end - APP_START) as usize) };
    crc_update(u32::MAX, image) == crc
}

pub(crate) fn installed_image_valid() -> bool {
    let record = COMMIT_ADDR as *const u32;
    unsafe {
        record.read_volatile() == MAGIC
            && image_matches(record.add(1).read_volatile(), record.add(2).read_volatile())
    }
}

pub(crate) struct Dfu {
    flash: Flash,
    state: u8,
    status: u8,
    offset: u32,
    next_block: u16,
    crc: u32,
    short_block: bool,
    leave: bool,
}

impl Dfu {
    pub fn new(flash: Flash) -> Self {
        Self {
            flash,
            state: IDLE,
            status: OK,
            offset: APP_START,
            next_block: 0,
            crc: u32::MAX,
            short_block: false,
            leave: false,
        }
    }

    pub fn leave_requested(&self) -> bool {
        self.leave
    }

    fn fail(&mut self, status: u8) {
        self.status = status;
        self.state = ERROR;
    }

    fn write(&mut self, data: &[u8]) -> Result<(), FlashError> {
        if self.offset == APP_START {
            self.flash.erase_sector(COMMIT_ADDR)?;
        }
        if self.offset % SECTOR_SIZE == 0 {
            self.flash.erase_sector(self.offset)?;
        }
        for (i, chunk) in data.chunks(4).enumerate() {
            let mut word = [0xff; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            self.flash
                .program_longword(self.offset + i as u32 * 4, &word)?;
        }
        Ok(())
    }

    fn download(&mut self, block: u16, data: &[u8]) {
        if self.state == IDLE {
            self.offset = APP_START;
            self.next_block = 0;
            self.crc = u32::MAX;
            self.short_block = false;
        }
        if !matches!(self.state, IDLE | DOWNLOAD_IDLE) || block != self.next_block {
            self.fail(ERR_ADDRESS);
            return;
        }
        if data.is_empty() {
            if self.state != DOWNLOAD_IDLE || !image_matches(self.offset, self.crc) {
                self.fail(ERR_NOT_DONE);
            } else if self
                .flash
                .program_longword(COMMIT_ADDR + 4, &self.offset.to_le_bytes())
                .and_then(|_| {
                    self.flash
                        .program_longword(COMMIT_ADDR + 8, &self.crc.to_le_bytes())
                })
                .and_then(|_| {
                    self.flash
                        .program_longword(COMMIT_ADDR, &MAGIC.to_le_bytes())
                })
                .is_err()
            {
                self.fail(ERR_WRITE);
            } else {
                self.state = MANIFEST_SYNC;
            }
            return;
        }
        if self.short_block || data.len() > BLOCK || self.offset + data.len() as u32 > COMMIT_ADDR {
            self.fail(ERR_ADDRESS);
        } else if self.write(data).is_err() {
            self.fail(ERR_WRITE);
        } else {
            self.short_block = data.len() < BLOCK;
            self.next_block += 1;
            self.offset += data.len() as u32;
            self.crc = crc_update(self.crc, data);
            self.state = SYNC;
        }
    }

    pub fn reset(&mut self) {
        self.status = OK;
        self.state = IDLE;
    }

    pub fn request(&mut self, code: u8, block: u16, data: &[u8]) -> bool {
        match code {
            1 => self.download(block, data),
            0 if data.is_empty() && installed_image_valid() => self.leave = true,
            4 if data.is_empty() && self.state == ERROR => self.reset(),
            6 if data.is_empty() && matches!(self.state, IDLE | SYNC | DOWNLOAD_IDLE) => {
                self.reset()
            }
            _ => return false,
        }
        true
    }

    pub fn status(&mut self) -> [u8; 6] {
        if self.state == SYNC {
            self.state = DOWNLOAD_IDLE;
        } else if self.state == MANIFEST_SYNC {
            self.state = MANIFEST_WAIT_RESET;
            self.leave = true;
        }
        [self.status, 0, 0, 0, self.state, 0]
    }

    pub fn state(&self) -> u8 {
        self.state
    }
}
