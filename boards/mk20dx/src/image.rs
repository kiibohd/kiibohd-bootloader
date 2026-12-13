use core::ops::Range;

pub fn vectors_valid(stack: u32, entry: u32, ram: Range<u32>, app: Range<u32>) -> bool {
    stack > ram.start
        && stack <= ram.end
        && stack % 8 == 0
        && entry & 1 == 1
        && app.contains(&(entry & !1))
}

pub fn crc_update(mut crc: u32, bytes: &[u8]) -> u32 {
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_is_independent_of_usb_block_boundaries() {
        let expected = !0xcbf4_3926;
        assert_eq!(crc_update(u32::MAX, b"123456789"), expected);
        assert_eq!(
            crc_update(crc_update(u32::MAX, b"1234"), b"56789"),
            expected
        );
    }

    #[test]
    fn rejects_bad_vectors_before_handoff() {
        let ram = 0x1fff_e000..0x2000_2000;
        let app = 0x2008..0x2464;
        assert!(vectors_valid(0x2000_2000, 0x2009, ram.clone(), app.clone()));
        for stack in [ram.start, ram.end + 8, ram.end - 4, u32::MAX] {
            assert!(!vectors_valid(stack, 0x2009, ram.clone(), app.clone()));
        }
        for entry in [0x2001, 0x2008, 0x2465, u32::MAX] {
            assert!(!vectors_valid(ram.end, entry, ram.clone(), app.clone()));
        }
    }
}
