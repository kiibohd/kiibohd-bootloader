#![no_std]

pub mod download;
pub mod journal;
pub mod update;

use core::ops::Range;

mod crypto;

/// The provisioned P-256 public point as big-endian X and Y coordinates.
pub type PublicKey = [u8; 64];

use sha2::{Digest, Sha256};

const MAGIC: &[u8; 8] = b"KIIBLD01";
pub const MANIFEST_SIZE: usize = 120;
const SIGNED_SIZE: usize = 56;

pub struct Layout {
    /// Product identity provisioned into this board's bootloader.
    pub target: u32,
    pub application: Range<u32>,
    /// Valid descending stack memory. The upper endpoint is a valid initial SP.
    pub stack: Range<u32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    ManifestFormat,
    Signature,
    Target,
    Rollback,
    Bounds,
    Length,
    Digest,
    VectorTable,
}

#[derive(Clone, Copy, Debug)]
pub struct Manifest {
    address: u32,
    length: u32,
    version: u32,
    digest: [u8; 32],
}

impl Manifest {
    /// Authenticate the metadata before permitting any application flash writes.
    pub fn authenticate(
        wire: &[u8],
        key: &PublicKey,
        layout: &Layout,
        minimum_version: u32,
    ) -> Result<Self, Error> {
        let wire: &[u8; MANIFEST_SIZE] = wire.try_into().map_err(|_| Error::ManifestFormat)?;
        if &wire[..8] != MAGIC {
            return Err(Error::ManifestFormat);
        }

        let signature = wire[SIGNED_SIZE..].try_into().unwrap();
        if !crypto::verify(key, &wire[..SIGNED_SIZE], signature) {
            return Err(Error::Signature);
        }
        let word = |offset| u32::from_le_bytes(wire[offset..offset + 4].try_into().unwrap());
        if word(8) != layout.target {
            return Err(Error::Target);
        }
        let version = word(12);
        if version < minimum_version {
            return Err(Error::Rollback);
        }

        let address = word(16);
        let length = word(20);
        let end = address.checked_add(length).ok_or(Error::Bounds)?;
        if address != layout.application.start || length < 8 || end > layout.application.end {
            return Err(Error::Bounds);
        }
        Ok(Self {
            address,
            length,
            version,
            digest: wire[24..SIGNED_SIZE].try_into().unwrap(),
        })
    }

    pub fn address(&self) -> u32 {
        self.address
    }

    pub fn length(&self) -> u32 {
        self.length
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    /// Use this verifier on flash readback before committing the image and
    /// again before booting. Read exactly the authorized application range.
    pub fn verifier(&self) -> ImageVerifier<'_> {
        ImageVerifier {
            manifest: self,
            digest: Sha256::new(),
            received: 0,
            vectors: [0; 8],
        }
    }
}

pub struct ImageVerifier<'a> {
    manifest: &'a Manifest,
    digest: Sha256,
    received: u32,
    vectors: [u8; 8],
}

#[derive(Debug, Eq, PartialEq)]
pub struct BootVectors {
    pub stack_pointer: u32,
    /// Thumb reset handler, including bit zero.
    pub reset_handler: u32,
}

impl ImageVerifier<'_> {
    pub fn update(&mut self, data: &[u8]) -> Result<(), Error> {
        let count = u32::try_from(data.len()).map_err(|_| Error::Length)?;
        let end = self.received.checked_add(count).ok_or(Error::Length)?;
        if end > self.manifest.length {
            return Err(Error::Length);
        }

        if self.received < 8 {
            let start = self.received as usize;
            let vector_bytes = data.len().min(8 - start);
            self.vectors[start..start + vector_bytes].copy_from_slice(&data[..vector_bytes]);
        }
        self.digest.update(data);
        self.received = end;
        Ok(())
    }

    pub fn finish(self, layout: &Layout) -> Result<BootVectors, Error> {
        if self.received != self.manifest.length {
            return Err(Error::Length);
        }
        if self.digest.finalize().as_slice() != self.manifest.digest {
            return Err(Error::Digest);
        }

        let stack_pointer = u32::from_le_bytes(self.vectors[..4].try_into().unwrap());
        let reset_handler = u32::from_le_bytes(self.vectors[4..].try_into().unwrap());

        let code = self.manifest.address + 8..self.manifest.address + self.manifest.length;
        if stack_pointer & 7 != 0
            || stack_pointer <= layout.stack.start
            || stack_pointer > layout.stack.end
            || reset_handler & 1 == 0
            || !code.contains(&(reset_handler & !1))
        {
            return Err(Error::VectorTable);
        }

        Ok(BootVectors {
            stack_pointer,
            reset_handler,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::{Signature, SigningKey, signature::Signer};

    const BOARD_LAYOUT: Layout = Layout {
        target: 0x4b49_5241,
        application: 0x0040_4000..0x0047_e000,
        stack: 0x2000_0000..0x2002_0000,
    };

    const P256_TEST_KEY: [u8; 32] = [7; 32];

    fn image(stack: u32, reset: u32) -> [u8; 16] {
        let mut image = [0xa5; 16];
        image[..4].copy_from_slice(&stack.to_le_bytes());
        image[4..8].copy_from_slice(&reset.to_le_bytes());
        image
    }

    fn sign(
        image: &[u8],
        target: u32,
        version: u32,
        address: u32,
    ) -> (PublicKey, [u8; MANIFEST_SIZE]) {
        let key = SigningKey::from_slice(&P256_TEST_KEY).unwrap();
        let mut wire = [0; MANIFEST_SIZE];
        wire[..8].copy_from_slice(MAGIC);
        for (field, value) in wire[8..24].as_chunks_mut::<4>().0.iter_mut().zip([
            target,
            version,
            address,
            image.len() as u32,
        ]) {
            field.copy_from_slice(&value.to_le_bytes());
        }
        wire[24..SIGNED_SIZE].copy_from_slice(&Sha256::digest(image));
        let signature: Signature = key.sign(&wire[..SIGNED_SIZE]);
        wire[SIGNED_SIZE..].copy_from_slice(&signature.to_bytes());
        let point = key.verifying_key().to_sec1_point(false);
        (point.as_bytes()[1..].try_into().unwrap(), wire)
    }

    #[test]
    fn verifies_chunked_image_with_the_stack_at_top_of_ram() {
        let data = image(0x2002_0000, 0x0040_4009);
        let (key, wire) = sign(
            &data,
            BOARD_LAYOUT.target,
            2,
            BOARD_LAYOUT.application.start,
        );
        let manifest = Manifest::authenticate(&wire, &key, &BOARD_LAYOUT, 2).unwrap();
        assert_eq!(
            (manifest.address(), manifest.length(), manifest.version()),
            (0x0040_4000, 16, 2)
        );
        let mut verifier = manifest.verifier();
        for chunk in data.chunks(3) {
            verifier.update(chunk).unwrap();
        }
        assert_eq!(
            verifier.finish(&BOARD_LAYOUT),
            Ok(BootVectors {
                stack_pointer: 0x2002_0000,
                reset_handler: 0x0040_4009,
            })
        );
    }

    #[test]
    fn rejects_unsigned_modified_wrong_target_rollback_and_out_of_range_manifests() {
        let data = image(0x2002_0000, 0x0040_4009);
        let start = BOARD_LAYOUT.application.start;
        let target = BOARD_LAYOUT.target;
        for (id, version, address, floor, expected) in [
            (target + 1, 2, start, 0, Error::Target),
            (target, 2, start, 3, Error::Rollback),
            (target, 2, start - 4, 0, Error::Bounds),
            (target, 2, u32::MAX, 0, Error::Bounds),
        ] {
            let (key, wire) = sign(&data, id, version, address);
            assert_eq!(
                Manifest::authenticate(&wire, &key, &BOARD_LAYOUT, floor).unwrap_err(),
                expected
            );
        }
        let (key, wire) = sign(&data, target, 2, start);
        let other = SigningKey::from_slice(&[8; 32]).unwrap();
        let other_point = other.verifying_key().to_sec1_point(false);
        let other_key = other_point.as_bytes()[1..].try_into().unwrap();
        assert_eq!(
            Manifest::authenticate(&wire, other_key, &BOARD_LAYOUT, 0).unwrap_err(),
            Error::Signature
        );
        assert_eq!(
            Manifest::authenticate(&wire[..119], &key, &BOARD_LAYOUT, 0).unwrap_err(),
            Error::ManifestFormat
        );
        let mut edited = wire;
        edited[12] ^= 1;
        assert_eq!(
            Manifest::authenticate(&edited, &key, &BOARD_LAYOUT, 0).unwrap_err(),
            Error::Signature
        );
        edited[SIGNED_SIZE..].fill(0);
        assert_eq!(
            Manifest::authenticate(&edited, &key, &BOARD_LAYOUT, 0).unwrap_err(),
            Error::Signature
        );
    }

    #[test]
    fn power_loss_or_corrupted_readback_cannot_produce_boot_vectors() {
        let mut data = image(0x2002_0000, 0x0040_4009);
        let (key, wire) = sign(
            &data,
            BOARD_LAYOUT.target,
            2,
            BOARD_LAYOUT.application.start,
        );
        let manifest = Manifest::authenticate(&wire, &key, &BOARD_LAYOUT, 0).unwrap();
        let mut truncated = manifest.verifier();
        truncated.update(&data[..8]).unwrap();
        assert_eq!(truncated.finish(&BOARD_LAYOUT), Err(Error::Length));

        data[15] ^= 1;
        let mut corrupted = manifest.verifier();
        corrupted.update(&data).unwrap();
        assert_eq!(corrupted.update(&[0]), Err(Error::Length));
        assert_eq!(corrupted.finish(&BOARD_LAYOUT), Err(Error::Digest));
    }

    #[test]
    fn correctly_signed_invalid_reset_vectors_and_stacks_are_rejected() {
        for (stack, reset) in [
            (0x2000_0000, 0x0040_4009),
            (0x2002_0001, 0x0040_4009),
            (0x2002_0008, 0x0040_4009),
            (0x2002_0000, 0x0040_4008),
            (0x2002_0000, 0x0040_3fff),
            (0x2002_0000, 0x0040_4011),
        ] {
            let data = image(stack, reset);
            let (key, wire) = sign(
                &data,
                BOARD_LAYOUT.target,
                2,
                BOARD_LAYOUT.application.start,
            );
            let manifest = Manifest::authenticate(&wire, &key, &BOARD_LAYOUT, 0).unwrap();
            let mut verifier = manifest.verifier();
            verifier.update(&data).unwrap();
            assert_eq!(verifier.finish(&BOARD_LAYOUT), Err(Error::VectorTable));
        }
    }

    struct Staged([u8; 16]);

    impl update::ImageSource for Staged {
        type Error = ();

        fn read(&mut self, offset: u32, buffer: &mut [u8]) -> Result<(), ()> {
            let offset = offset as usize;
            buffer.copy_from_slice(&self.0[offset..offset + buffer.len()]);
            Ok(())
        }
    }

    #[derive(Default)]
    struct MemoryFlash {
        bytes: [u8; 16],
        started: bool,
        committed: Option<u32>,
        corrupt_write: bool,
    }

    impl update::ImageSource for MemoryFlash {
        type Error = ();

        fn read(&mut self, offset: u32, buffer: &mut [u8]) -> Result<(), ()> {
            let offset = offset as usize;
            buffer.copy_from_slice(&self.bytes[offset..offset + buffer.len()]);
            Ok(())
        }
    }

    impl update::ApplicationFlash for MemoryFlash {
        fn begin(&mut self, _: &Manifest) -> Result<(), ()> {
            self.started = true;
            self.committed = None;
            Ok(())
        }

        fn write(&mut self, offset: u32, buffer: &[u8]) -> Result<(), ()> {
            assert!(self.started);
            let offset = offset as usize;
            self.bytes[offset..offset + buffer.len()].copy_from_slice(buffer);
            if self.corrupt_write {
                self.bytes[offset] ^= 1;
            }
            Ok(())
        }

        fn commit(&mut self, _: &[u8; MANIFEST_SIZE], version: u32) -> Result<(), ()> {
            self.committed = Some(version);
            Ok(())
        }
    }

    #[test]
    fn installation_rejects_tampered_staging_before_flash_and_corruption_before_commit() {
        let data = image(0x2002_0000, 0x0040_4009);
        let (key, wire) = sign(
            &data,
            BOARD_LAYOUT.target,
            2,
            BOARD_LAYOUT.application.start,
        );
        let mut staged = Staged(data);
        let mut flash = MemoryFlash::default();

        staged.0[15] ^= 1;
        assert_eq!(
            update::install(&wire, &key, &BOARD_LAYOUT, 1, &mut staged, &mut flash),
            Err(update::InstallError::Image(Error::Digest))
        );
        assert!(!flash.started);

        staged.0 = data;
        flash.corrupt_write = true;
        assert_eq!(
            update::install(&wire, &key, &BOARD_LAYOUT, 1, &mut staged, &mut flash),
            Err(update::InstallError::Image(Error::Digest))
        );
        assert!(flash.started);
        assert_eq!(flash.committed, None);

        flash.corrupt_write = false;
        update::install(&wire, &key, &BOARD_LAYOUT, 1, &mut staged, &mut flash).unwrap();
        assert_eq!(flash.committed, Some(2));
        assert_eq!(flash.bytes, data);
    }

    mod streaming {
        use super::*;
        use crate::{
            download::Download,
            update::{ApplicationFlash, ImageSource, InPlace, InstallError},
        };
        use core::cell::{Cell, RefCell};

        struct Slot {
            bytes: RefCell<[u8; 1025]>,
            pending: Cell<bool>,
            ready: Cell<Option<u32>>,
            corrupt: Cell<bool>,
        }

        impl Slot {
            fn new() -> Self {
                Self {
                    bytes: RefCell::new([0; 1025]),
                    pending: Cell::new(false),
                    ready: Cell::new(Some(2)),
                    corrupt: Cell::new(false),
                }
            }
        }

        impl ImageSource for &Slot {
            type Error = ();

            fn read(&mut self, offset: u32, buffer: &mut [u8]) -> Result<(), ()> {
                let offset = offset as usize;
                buffer.copy_from_slice(&self.bytes.borrow()[offset..offset + buffer.len()]);
                Ok(())
            }
        }

        impl ApplicationFlash for &Slot {
            fn begin(&mut self, _: &Manifest) -> Result<(), ()> {
                self.pending.set(true);
                self.ready.set(None);
                Ok(())
            }

            fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), ()> {
                assert!(self.pending.get());
                let offset = offset as usize;
                assert!(offset.is_multiple_of(512));
                assert!(!bytes.is_empty() && bytes.len() <= 512);
                let mut flash = self.bytes.borrow_mut();
                flash[offset..offset + bytes.len()].copy_from_slice(bytes);
                if self.corrupt.get() {
                    flash[offset] ^= 1;
                }
                Ok(())
            }

            fn commit(&mut self, _: &[u8; MANIFEST_SIZE], version: u32) -> Result<(), ()> {
                assert!(self.pending.replace(false));
                self.ready.set(Some(version));
                Ok(())
            }
        }

        fn bundle() -> (PublicKey, [u8; MANIFEST_SIZE + 1025]) {
            let mut bytes = [0xa5; MANIFEST_SIZE + 1025];
            bytes[MANIFEST_SIZE..MANIFEST_SIZE + 16]
                .copy_from_slice(&image(0x2002_0000, 0x0040_4009));
            let (key, wire) = sign(
                &bytes[MANIFEST_SIZE..],
                BOARD_LAYOUT.target,
                3,
                BOARD_LAYOUT.application.start,
            );
            bytes[..MANIFEST_SIZE].copy_from_slice(&wire);
            (key, bytes)
        }

        fn install(
            bytes: &[u8],
            key: &PublicKey,
            slot: &Slot,
        ) -> Result<BootVectors, InstallError<(), ()>> {
            let mut writer = InPlace::new(slot);
            let mut download = Download::new(key, &BOARD_LAYOUT, 2);
            for (block, chunk) in bytes.chunks(64).enumerate() {
                download
                    .write_authorized_block(block as u16, chunk, |manifest, offset, data| {
                        writer.write(manifest, offset, data)
                    })
                    .unwrap();
            }
            let last_block = bytes.len().div_ceil(64) as u16;
            writer.finish(download.complete::<()>(last_block).unwrap(), &BOARD_LAYOUT)
        }

        #[test]
        fn split_manifest_and_partial_final_page_commit_only_after_flash_readback() {
            let (key, bytes) = bundle();
            let slot = Slot::new();
            install(&bytes, &key, &slot).unwrap();
            assert_eq!(slot.ready.get(), Some(3));
            assert!(!slot.pending.get());
            assert_eq!(&slot.bytes.borrow()[..], &bytes[MANIFEST_SIZE..]);
        }

        #[test]
        fn invalid_manifest_leaves_slot_ready_and_interruption_keeps_slot_pending() {
            let (key, mut bytes) = bundle();
            let slot = Slot::new();
            let mut writer = InPlace::new(&slot);
            let mut download = Download::new(&key, &BOARD_LAYOUT, 4);
            assert!(
                download
                    .write_authorized_block(0, &bytes[..128], |manifest, offset, data| {
                        writer.write(manifest, offset, data)
                    })
                    .is_err()
            );
            assert_eq!(slot.ready.get(), Some(2));
            assert!(!slot.pending.get());
            bytes[MANIFEST_SIZE - 1] ^= 1;
            let mut download = Download::new(&key, &BOARD_LAYOUT, 2);
            assert!(
                download
                    .write_authorized_block(0, &bytes[..128], |manifest, offset, data| {
                        writer.write(manifest, offset, data)
                    })
                    .is_err()
            );
            assert!(!slot.pending.get());

            bytes[MANIFEST_SIZE - 1] ^= 1;
            let mut download = Download::new(&key, &BOARD_LAYOUT, 2);
            download
                .write_authorized_block(
                    0,
                    &bytes[..MANIFEST_SIZE + 512],
                    |manifest, offset, data| writer.write(manifest, offset, data),
                )
                .unwrap();
            assert!(download.complete::<()>(1).is_err());
            writer.reset();
            assert!(slot.pending.get());
            assert_eq!(slot.ready.get(), None);
            install(&bytes, &key, &slot).unwrap();
            assert_eq!(slot.ready.get(), Some(3));
        }

        #[test]
        fn corrupt_programming_or_payload_leaves_recovery_pending() {
            let (key, mut bytes) = bundle();
            let slot = Slot::new();
            slot.corrupt.set(true);
            assert_eq!(
                install(&bytes, &key, &slot),
                Err(InstallError::Image(Error::Digest))
            );
            assert!(slot.pending.get());
            assert_eq!(slot.ready.get(), None);
            slot.corrupt.set(false);
            bytes[MANIFEST_SIZE + 900] ^= 1;
            assert_eq!(
                install(&bytes, &key, &slot),
                Err(InstallError::Image(Error::Digest))
            );
            assert!(slot.pending.get());
            assert_eq!(slot.ready.get(), None);
        }
    }

    #[test]
    fn dfu_blocks_can_split_the_manifest_and_stage_only_application_bytes() {
        use download::Download;
        let data = image(0x2002_0000, 0x0040_4009);
        let (key, wire) = sign(
            &data,
            BOARD_LAYOUT.target,
            2,
            BOARD_LAYOUT.application.start,
        );
        let mut bundle = [0; MANIFEST_SIZE + 16];
        bundle[..MANIFEST_SIZE].copy_from_slice(&wire);
        bundle[MANIFEST_SIZE..].copy_from_slice(&data);
        let mut download = Download::new(&key, &BOARD_LAYOUT, 2);
        let mut staged = [0; 16];
        for (block, chunk) in bundle.chunks(64).enumerate() {
            download
                .write_block(block as u16, chunk, |offset, bytes| {
                    let offset = offset as usize;
                    staged[offset..offset + bytes.len()].copy_from_slice(bytes);
                    Ok::<_, ()>(())
                })
                .unwrap();
        }
        assert_eq!(download.finish::<()>(3), Ok(wire));
        assert_eq!(staged, data);
    }

    #[test]
    fn dfu_drops_bad_signatures_and_rejects_wrong_sequence_and_short_payload() {
        use download::{Download, DownloadError};
        let data = image(0x2002_0000, 0x0040_4009);
        let (key, wire) = sign(
            &data,
            BOARD_LAYOUT.target,
            2,
            BOARD_LAYOUT.application.start,
        );
        let untouched =
            |_: u32, _: &[u8]| -> Result<(), ()> { panic!("staging should be untouched") };
        let mut wrong = Download::new(&key, &BOARD_LAYOUT, 2);
        assert_eq!(
            wrong.write_block(1, &wire, untouched),
            Err(DownloadError::Block)
        );
        assert_eq!(
            wrong.write_block(0, &wire, untouched),
            Err(DownloadError::Block)
        );

        let mut bad = wire;
        bad[12] ^= 1;
        let mut wrong = Download::new(&key, &BOARD_LAYOUT, 2);
        assert_eq!(
            wrong.write_block(0, &bad, untouched),
            Err(DownloadError::Image(Error::Signature))
        );

        let mut short = Download::new(&key, &BOARD_LAYOUT, 2);
        short.write_block(0, &wire, untouched).unwrap();
        assert_eq!(
            short.finish::<()>(1),
            Err(DownloadError::Image(Error::Length))
        );

        let mut long = Download::new(&key, &BOARD_LAYOUT, 2);
        long.write_block(0, &wire, untouched).unwrap();
        assert_eq!(
            long.write_block(1, &[0; 17], untouched),
            Err(DownloadError::Image(Error::Length))
        );
    }

    struct TestJournal([[u8; journal::RECORD_SIZE]; 2]);

    impl journal::Storage for TestJournal {
        type Error = ();

        fn read(&mut self, slot: usize, record: &mut [u8; journal::RECORD_SIZE]) -> Result<(), ()> {
            *record = self.0[slot];
            Ok(())
        }

        fn erase(&mut self, slot: usize) -> Result<(), ()> {
            self.0[slot].fill(0xff);
            Ok(())
        }

        fn program(&mut self, slot: usize, offset: usize, bytes: &[u8]) -> Result<(), ()> {
            self.0[slot][offset..offset + bytes.len()].copy_from_slice(bytes);
            Ok(())
        }
    }

    #[test]
    fn boot_requires_a_committed_manifest_and_rechecks_flash_each_time() {
        let data = image(0x2002_0000, 0x0040_4009);
        let (key, wire) = sign(
            &data,
            BOARD_LAYOUT.target,
            2,
            BOARD_LAYOUT.application.start,
        );
        let mut journal = journal::Journal::new(TestJournal([[0xff; journal::RECORD_SIZE]; 2]));
        let mut flash = Staged(data);
        journal.begin(2).unwrap();
        assert_eq!(
            update::verify_boot(&mut journal, &key, &BOARD_LAYOUT, &mut flash),
            Err(update::BootError::Recovery)
        );
        journal.commit(&wire, 2).unwrap();
        assert!(update::verify_boot(&mut journal, &key, &BOARD_LAYOUT, &mut flash).is_ok());
        flash.0[15] ^= 1;
        assert_eq!(
            update::verify_boot(&mut journal, &key, &BOARD_LAYOUT, &mut flash),
            Err(update::BootError::Image(Error::Digest))
        );
    }

    #[test]
    fn signed_gemini_update_requires_matching_target_and_preserves_settings_bound() {
        let layout = Layout {
            target: crate::gemini::TARGET,
            application: BOARD_LAYOUT.application.start..crate::gemini::APP_END as u32,
            stack: BOARD_LAYOUT.stack.clone(),
        };
        let data = image(layout.stack.end, layout.application.start + 9);
        let (key, wire) = sign(&data, layout.target, 2, layout.application.start);
        let manifest = Manifest::authenticate(&wire, &key, &layout, 0).unwrap();
        let mut image = manifest.verifier();
        image.update(&data).unwrap();
        assert!(image.finish(&layout).is_ok());
        assert_eq!(
            Manifest::authenticate(&wire, &key, &BOARD_LAYOUT, 0).unwrap_err(),
            Error::Target
        );
        static OVERSIZE: [u8; crate::gemini::APP_END - 0x0040_4000 + 1] =
            [0; crate::gemini::APP_END - 0x0040_4000 + 1];
        let (key, wire) = sign(&OVERSIZE, layout.target, 2, layout.application.start);
        assert_eq!(
            Manifest::authenticate(&wire, &key, &layout, 0).unwrap_err(),
            Error::Bounds
        );
    }

    #[test]
    fn signed_keystone_updates_isolate_fullsize_tkl_and_preserve_settings_bounds() {
        for (target, other) in [
            (crate::keystone::FULLSIZE_TARGET, crate::keystone::TKL_TARGET),
            (crate::keystone::TKL_TARGET, crate::keystone::FULLSIZE_TARGET),
        ] {
            let layout = Layout {
                target,
                application: BOARD_LAYOUT.application.start..crate::keystone::APP_END as u32,
                stack: BOARD_LAYOUT.stack.clone(),
            };
            let other_layout = Layout {
                target: other,
                application: layout.application.clone(),
                stack: layout.stack.clone(),
            };
            let data = image(layout.stack.end, layout.application.start + 9);
            let (key, wire) = sign(&data, layout.target, 2, layout.application.start);
            let manifest = Manifest::authenticate(&wire, &key, &layout, 0).unwrap();
            let mut verifier = manifest.verifier();
            verifier.update(&data).unwrap();
            assert!(verifier.finish(&layout).is_ok());
            assert_eq!(
                Manifest::authenticate(&wire, &key, &other_layout, 0).unwrap_err(),
                Error::Target
            );
            assert_eq!(
                Manifest::authenticate(&wire, &key, &BOARD_LAYOUT, 0).unwrap_err(),
                Error::Target
            );
            static OVERSIZE: [u8; crate::keystone::APP_END - 0x0040_4000 + 1] =
                [0; crate::keystone::APP_END - 0x0040_4000 + 1];
            let (key, wire) = sign(&OVERSIZE, layout.target, 2, layout.application.start);
            assert_eq!(
                Manifest::authenticate(&wire, &key, &layout, 0).unwrap_err(),
                Error::Bounds
            );
        }
    }

    #[test]
    fn kira_fixture_passes_only_the_matching_board_and_public_key() {
        mod kira {
            include!("../boards/sam4s8b/src/fixture.rs");
        }
        let key = kira::PUBLIC_KEY[1..].try_into().unwrap();
        let manifest = Manifest::authenticate(&kira::MANIFEST, key, &BOARD_LAYOUT, 0).unwrap();
        let mut image = manifest.verifier();
        image.update(&kira::IMAGE).unwrap();
        assert!(image.finish(&BOARD_LAYOUT).is_ok());

        let wrong_board = Layout {
            target: 0x4433_3243,
            ..BOARD_LAYOUT
        };
        assert_eq!(
            Manifest::authenticate(&kira::MANIFEST, key, &wrong_board, 0).unwrap_err(),
            Error::Target
        );
    }
}

#[cfg(test)]
#[path = "../boards/sam4s/gemini.rs"]
mod gemini;

#[cfg(test)]
#[path = "../boards/sam4s/keystone.rs"]
mod keystone;
