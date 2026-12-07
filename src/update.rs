//! Hardware-independent update transaction.

use crate::{
    BootVectors, Error, Layout, MANIFEST_SIZE, Manifest, PublicKey, download::CompletedDownload,
    journal,
};

const BUFFER_SIZE: usize = 512;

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

/// Streams an authenticated download into the only application slot.
/// Resetting a started transfer preserves its pending flash journal record.
pub struct InPlace<F> {
    flash: F,
    page: [u8; BUFFER_SIZE],
    received: u32,
}

impl<F: ApplicationFlash> InPlace<F> {
    pub const fn new(flash: F) -> Self {
        Self {
            flash,
            page: [0; BUFFER_SIZE],
            received: 0,
        }
    }

    pub fn reset(&mut self) {
        self.received = 0;
    }

    /// The manifest has already passed signature, bounds, and version checks.
    pub fn write(
        &mut self,
        manifest: &Manifest,
        offset: u32,
        mut bytes: &[u8],
    ) -> Result<(), InstallError<(), F::Error>> {
        if offset != self.received
            || bytes.is_empty()
            || bytes.len() > manifest.length().saturating_sub(offset) as usize
        {
            return Err(InstallError::Image(Error::Length));
        }
        if offset == 0 {
            self.flash.begin(manifest).map_err(InstallError::Flash)?;
        }
        while !bytes.is_empty() {
            let used = self.received as usize % BUFFER_SIZE;
            let count = bytes.len().min(BUFFER_SIZE - used);
            self.page[used..used + count].copy_from_slice(&bytes[..count]);
            self.received += count as u32;
            bytes = &bytes[count..];
            if used + count == BUFFER_SIZE {
                self.flash
                    .write(self.received - BUFFER_SIZE as u32, &self.page)
                    .map_err(InstallError::Flash)?;
            }
        }
        Ok(())
    }

    pub fn finish(
        &mut self,
        download: CompletedDownload,
        layout: &Layout,
    ) -> Result<BootVectors, InstallError<(), F::Error>> {
        let manifest = download.manifest;
        if self.received != manifest.length() {
            return Err(InstallError::Image(Error::Length));
        }
        let used = self.received as usize % BUFFER_SIZE;
        if used != 0 {
            self.flash
                .write(self.received - used as u32, &self.page[..used])
                .map_err(InstallError::Flash)?;
        }
        let mut verifier = manifest.verifier();
        for (offset, count) in image_chunks(manifest.length()) {
            let page = &mut self.page[..count];
            self.flash.read(offset, page).map_err(InstallError::Flash)?;
            verifier.update(page).map_err(InstallError::Image)?;
        }
        let vectors = verifier.finish(layout).map_err(InstallError::Image)?;
        self.flash
            .commit(&download.header, manifest.version())
            .map_err(InstallError::Flash)?;
        self.reset();
        Ok(vectors)
    }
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
