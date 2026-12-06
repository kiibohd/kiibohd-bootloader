//! Two-slot metadata journal. Each slot occupies its own erase unit.

use crate::MANIFEST_SIZE;

const MAGIC: [u8; 4] = *b"KJR1";
const READY: u32 = 0x5244_5901;
const PENDING: u32 = 0x504e_4401;
const END: usize = 20 + MANIFEST_SIZE;
const CHECKSUM: usize = END + 4;
pub const RECORD_SIZE: usize = CHECKSUM + 4;
const COMPLETE: [u8; 4] = [0; 4];

/// Erase and program operations must be synchronous, and the final four bytes
/// must be independently programmable without erasing or modifying the body.
pub trait Storage {
    type Error;

    fn read(&mut self, slot: usize, record: &mut [u8; RECORD_SIZE]) -> Result<(), Self::Error>;
    fn erase(&mut self, slot: usize) -> Result<(), Self::Error>;
    fn program(&mut self, slot: usize, offset: usize, bytes: &[u8]) -> Result<(), Self::Error>;
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    Storage(E),
    Corrupt,
    Rollback,
    OutOfSequence,
    SequenceExhausted,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum State {
    Recovery {
        minimum_version: u32,
    },
    BootCandidate {
        minimum_version: u32,
        manifest: [u8; MANIFEST_SIZE],
    },
}

#[derive(Clone)]
struct Record {
    slot: usize,
    sequence: u32,
    state: u32,
    floor: u32,
    version: u32,
    manifest: [u8; MANIFEST_SIZE],
}

pub struct Journal<S> {
    storage: S,
}

impl<S: Storage> Journal<S> {
    pub fn new(storage: S) -> Self {
        Self { storage }
    }

    /// A candidate must still pass image signature, digest and vector checks.
    pub fn state(&mut self) -> Result<State, Error<S::Error>> {
        match self.latest()? {
            None => Ok(State::Recovery { minimum_version: 0 }),
            Some(record) if record.state == READY => Ok(State::BootCandidate {
                minimum_version: record.floor,
                manifest: record.manifest,
            }),
            Some(record) => Ok(State::Recovery {
                minimum_version: record.floor,
            }),
        }
    }

    /// Persist recovery-only state before modifying the application partition.
    pub fn begin(&mut self, version: u32) -> Result<(), Error<S::Error>> {
        let current = self.latest()?;
        let floor = current.as_ref().map_or(0, |record| record.floor);
        if version < floor {
            return Err(Error::Rollback);
        }
        self.publish(current, PENDING, floor, version, &[0; MANIFEST_SIZE])
    }

    /// Call after authenticated flash readback. Publication raises the floor
    /// and publishes the associated manifest as one journal record.
    pub fn commit(
        &mut self,
        manifest: &[u8; MANIFEST_SIZE],
        version: u32,
    ) -> Result<(), Error<S::Error>> {
        let current = self.latest()?;
        if !current
            .as_ref()
            .is_some_and(|record| record.state == PENDING && record.version == version)
        {
            return Err(Error::OutOfSequence);
        }
        self.publish(current, READY, version, version, manifest)
    }

    fn latest(&mut self) -> Result<Option<Record>, Error<S::Error>> {
        let mut latest: Option<Record> = None;
        for slot in 0..2 {
            let mut raw = [0; RECORD_SIZE];
            self.storage.read(slot, &mut raw).map_err(Error::Storage)?;
            if raw[CHECKSUM..] != COMPLETE {
                continue;
            }
            let word = |offset| u32::from_le_bytes(raw[offset..offset + 4].try_into().unwrap());
            let (sequence, state, floor, version) = (word(4), word(8), word(12), word(16));
            if raw[..4] != MAGIC
                || sequence == 0
                || !matches!(state, READY | PENDING)
                || version < floor
                || (state == READY && version != floor)
                || word(END) != checksum(&raw[..END])
            {
                return Err(Error::Corrupt);
            }
            if let Some(previous) = &latest {
                if previous.sequence == sequence
                    || (sequence > previous.sequence && floor < previous.floor)
                    || (sequence < previous.sequence && floor > previous.floor)
                {
                    return Err(Error::Corrupt);
                }
                if sequence < previous.sequence {
                    continue;
                }
            }
            latest = Some(Record {
                slot,
                sequence,
                state,
                floor,
                version,
                manifest: raw[20..END].try_into().unwrap(),
            });
        }
        Ok(latest)
    }

    fn publish(
        &mut self,
        previous: Option<Record>,
        state: u32,
        floor: u32,
        version: u32,
        manifest: &[u8; MANIFEST_SIZE],
    ) -> Result<(), Error<S::Error>> {
        let slot = previous.as_ref().map_or(0, |record| 1 - record.slot);
        let sequence = previous
            .map_or(0, |record| record.sequence)
            .checked_add(1)
            .ok_or(Error::SequenceExhausted)?;
        let mut raw = [0; CHECKSUM];
        raw[..4].copy_from_slice(&MAGIC);
        for (bytes, value) in raw[4..20]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip([sequence, state, floor, version])
        {
            bytes.copy_from_slice(&value.to_le_bytes());
        }
        raw[20..END].copy_from_slice(manifest);
        let crc = checksum(&raw[..END]);
        raw[END..].copy_from_slice(&crc.to_le_bytes());
        self.storage.erase(slot).map_err(Error::Storage)?;
        self.storage
            .program(slot, 0, &raw)
            .map_err(Error::Storage)?;
        self.storage
            .program(slot, CHECKSUM, &COMPLETE)
            .map_err(Error::Storage)
    }
}

/// Detects torn writes and accidental corruption. Authenticating metadata
/// against arbitrary flash writes requires hardware protection.
fn checksum(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone)]
    struct Memory {
        records: [[u8; RECORD_SIZE]; 2],
        remaining_program_bytes: usize,
    }

    impl Storage for Memory {
        type Error = ();

        fn read(&mut self, slot: usize, record: &mut [u8; RECORD_SIZE]) -> Result<(), ()> {
            *record = self.records[slot];
            Ok(())
        }

        fn erase(&mut self, slot: usize) -> Result<(), ()> {
            self.records[slot].fill(0xff);
            Ok(())
        }

        fn program(&mut self, slot: usize, offset: usize, bytes: &[u8]) -> Result<(), ()> {
            for (i, value) in bytes.iter().enumerate() {
                if self.remaining_program_bytes == 0 {
                    return Err(());
                }
                self.remaining_program_bytes -= 1;
                self.records[slot][offset + i] &= value;
            }
            Ok(())
        }
    }

    fn fresh() -> Journal<Memory> {
        Journal::new(Memory {
            records: [[0xff; RECORD_SIZE]; 2],
            remaining_program_bytes: usize::MAX,
        })
    }

    #[test]
    fn committed_version_becomes_the_floor_and_begin_invalidates_boot() {
        let mut journal = fresh();
        assert_eq!(journal.state(), Ok(State::Recovery { minimum_version: 0 }));
        assert_eq!(
            journal.commit(&[0; MANIFEST_SIZE], 4),
            Err(Error::OutOfSequence)
        );
        journal.begin(4).unwrap();
        assert_eq!(
            journal.commit(&[0; MANIFEST_SIZE], 5),
            Err(Error::OutOfSequence)
        );
        let manifest = [0x42; MANIFEST_SIZE];
        journal.commit(&manifest, 4).unwrap();
        assert_eq!(
            journal.state(),
            Ok(State::BootCandidate {
                minimum_version: 4,
                manifest
            })
        );
        assert_eq!(journal.begin(3), Err(Error::Rollback));
        journal.begin(5).unwrap();
        assert_eq!(journal.state(), Ok(State::Recovery { minimum_version: 4 }));
    }

    #[test]
    fn interruption_at_every_programmed_byte_preserves_previous_safe_state() {
        let mut committed = fresh();
        committed.begin(3).unwrap();
        let manifest = [3; MANIFEST_SIZE];
        committed.commit(&manifest, 3).unwrap();
        let mut pending = Journal::new(committed.storage.clone());
        pending.begin(4).unwrap();

        for cut in 0..RECORD_SIZE {
            let mut begin = Journal::new(committed.storage.clone());
            begin.storage.remaining_program_bytes = cut;
            assert_eq!(begin.begin(4), Err(Error::Storage(())));
            assert_eq!(
                begin.state(),
                Ok(State::BootCandidate {
                    minimum_version: 3,
                    manifest
                })
            );

            let mut commit = Journal::new(pending.storage.clone());
            commit.storage.remaining_program_bytes = cut;
            assert_eq!(
                commit.commit(&[4; MANIFEST_SIZE], 4),
                Err(Error::Storage(()))
            );
            assert_eq!(commit.state(), Ok(State::Recovery { minimum_version: 3 }));
        }
    }

    #[test]
    fn corrupt_complete_record_never_falls_back_to_an_older_floor() {
        let mut journal = fresh();
        journal.begin(4).unwrap();
        journal.commit(&[4; MANIFEST_SIZE], 4).unwrap();
        journal.storage.records[1][20] ^= 1;
        assert_eq!(journal.state(), Err(Error::Corrupt));
        assert_eq!(journal.begin(3), Err(Error::Corrupt));
    }
}
