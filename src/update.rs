//! Hardware-independent update transaction.

use crate::{BootVectors, Error, Layout, MANIFEST_SIZE, Manifest, PublicKey, journal};

const BUFFER_SIZE: usize = 256;

pub trait ImageSource {
    type Error;

    /// Read exactly the supplied buffer length from an image-relative offset.
    fn read(&mut self, offset: u32, buffer: &mut [u8]) -> Result<(), Self::Error>;
}

pub trait ApplicationFlash: ImageSource {
    /// Invalidate the destination before erasing it. Reset or power loss before
    /// commit must leave the destination unavailable for boot.
    fn begin(&mut self, manifest: &Manifest) -> Result<(), Self::Error>;

    /// Program bytes at an image-relative offset inside the authorized range.
    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Self::Error>;

    /// Atomically publish the manifest and monotonic version floor.
    fn commit(&mut self, manifest: &[u8; MANIFEST_SIZE], version: u32) -> Result<(), Self::Error>;
}

#[derive(Debug, Eq, PartialEq)]
pub enum InstallError<Source, Flash> {
    Image(Error),
    Source(Source),
    Flash(Flash),
}

#[derive(Debug, Eq, PartialEq)]
pub enum BootError<Metadata, Flash> {
    Metadata(journal::Error<Metadata>),
    Recovery,
    Image(Error),
    Flash(Flash),
}

/// Read and verify the committed image before the board executes its vectors.
pub fn verify_boot<S: journal::Storage, F: ImageSource>(
    journal: &mut journal::Journal<S>,
    key: &PublicKey,
    layout: &Layout,
    flash: &mut F,
) -> Result<BootVectors, BootError<S::Error, F::Error>> {
    let state = journal.state().map_err(BootError::Metadata)?;
    let journal::State::BootCandidate {
        minimum_version,
        manifest,
    } = state
    else {
        return Err(BootError::Recovery);
    };
    let authorized = Manifest::authenticate(&manifest, key, layout, minimum_version)
        .map_err(BootError::Image)?;
    let mut verifier = authorized.verifier();
    let mut buffer = [0; BUFFER_SIZE];
    for (offset, count) in image_chunks(authorized.length()) {
        let bytes = &mut buffer[..count];
        flash.read(offset, bytes).map_err(BootError::Flash)?;
        verifier.update(bytes).map_err(BootError::Image)?;
    }
    verifier.finish(layout).map_err(BootError::Image)
}

/// Verify the staged payload before touching application flash. Re-read
/// programmed flash and verify it before making it eligible for boot.
pub fn install<S: ImageSource, F: ApplicationFlash>(
    manifest: &[u8; MANIFEST_SIZE],
    key: &PublicKey,
    layout: &Layout,
    minimum_version: u32,
    source: &mut S,
    flash: &mut F,
) -> Result<BootVectors, InstallError<S::Error, F::Error>> {
    let authorized = Manifest::authenticate(manifest, key, layout, minimum_version)
        .map_err(InstallError::Image)?;
    let mut buffer = [0; BUFFER_SIZE];
    let mut staged = authorized.verifier();
    for (offset, count) in image_chunks(authorized.length()) {
        let bytes = &mut buffer[..count];
        source.read(offset, bytes).map_err(InstallError::Source)?;
        staged.update(bytes).map_err(InstallError::Image)?;
    }
    staged.finish(layout).map_err(InstallError::Image)?;

    flash.begin(&authorized).map_err(InstallError::Flash)?;
    for (offset, count) in image_chunks(authorized.length()) {
        let bytes = &mut buffer[..count];
        source.read(offset, bytes).map_err(InstallError::Source)?;
        flash.write(offset, bytes).map_err(InstallError::Flash)?;
    }

    let mut installed = authorized.verifier();
    for (offset, count) in image_chunks(authorized.length()) {
        let bytes = &mut buffer[..count];
        flash.read(offset, bytes).map_err(InstallError::Flash)?;
        installed.update(bytes).map_err(InstallError::Image)?;
    }
    let vectors = installed.finish(layout).map_err(InstallError::Image)?;
    flash
        .commit(manifest, authorized.version())
        .map_err(InstallError::Flash)?;
    Ok(vectors)
}

fn image_chunks(length: u32) -> impl Iterator<Item = (u32, usize)> {
    (0..length)
        .step_by(BUFFER_SIZE)
        .map(move |offset| (offset, (length - offset).min(BUFFER_SIZE as u32) as usize))
}
