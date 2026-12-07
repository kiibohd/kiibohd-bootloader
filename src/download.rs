//! Framing for a signed image arriving in sequential USB DFU blocks.

use crate::{Error, Layout, MANIFEST_SIZE, Manifest, PublicKey};

#[derive(Debug, Eq, PartialEq)]
pub enum DownloadError<E> {
    Block,
    Image(Error),
    Stage(E),
}

/// Collects and authenticates the manifest before accepting payload bytes.
/// A failed download must be discarded before retrying.
pub struct Download<'a> {
    key: &'a PublicKey,
    layout: &'a Layout,
    minimum_version: u32,
    header: [u8; MANIFEST_SIZE],
    header_len: usize,
    manifest: Option<Manifest>,
    payload_len: u32,
    next_block: u32,
    failed: bool,
}

/// A complete download whose authenticated manifest has passed framing checks.
/// The payload still needs verification before it can be committed.
pub struct CompletedDownload {
    pub(crate) header: [u8; MANIFEST_SIZE],
    pub(crate) manifest: Manifest,
}

impl CompletedDownload {
    pub fn header(&self) -> &[u8; MANIFEST_SIZE] {
        &self.header
    }
}

impl<'a> Download<'a> {
    pub fn new(key: &'a PublicKey, layout: &'a Layout, minimum_version: u32) -> Self {
        Self {
            key,
            layout,
            minimum_version,
            header: [0; MANIFEST_SIZE],
            header_len: 0,
            manifest: None,
            payload_len: 0,
            next_block: 0,
            failed: false,
        }
    }

    /// Accept a nonempty DNLOAD block. The callback writes to staging storage
    /// at a payload-relative offset and must leave application flash alone.
    pub fn write_block<E>(
        &mut self,
        block: u16,
        bytes: &[u8],
        stage: impl FnOnce(u32, &[u8]) -> Result<(), E>,
    ) -> Result<(), DownloadError<E>> {
        self.write_authorized_block(block, bytes, |_, offset, data| stage(offset, data))
    }

    /// Pass the authenticated manifest and payload offset to a direct writer.
    pub fn write_authorized_block<E>(
        &mut self,
        block: u16,
        bytes: &[u8],
        write: impl FnOnce(&Manifest, u32, &[u8]) -> Result<(), E>,
    ) -> Result<(), DownloadError<E>> {
        if self.failed || self.next_block != u32::from(block) || bytes.is_empty() {
            self.failed = true;
            return Err(DownloadError::Block);
        }
        self.failed = true;
        let header_count = bytes.len().min(MANIFEST_SIZE - self.header_len);
        let (header, data) = bytes.split_at(header_count);
        self.header[self.header_len..self.header_len + header_count].copy_from_slice(header);
        self.header_len += header_count;

        if self.header_len == MANIFEST_SIZE && self.manifest.is_none() {
            self.manifest = Some(
                Manifest::authenticate(&self.header, self.key, self.layout, self.minimum_version)
                    .map_err(DownloadError::Image)?,
            );
        }
        if !data.is_empty() {
            let length =
                u32::try_from(data.len()).map_err(|_| DownloadError::Image(Error::Length))?;
            let manifest = self.manifest.as_ref().unwrap();
            let remaining = manifest.length() - self.payload_len;
            if length > remaining {
                return Err(DownloadError::Image(Error::Length));
            }
            write(manifest, self.payload_len, data).map_err(DownloadError::Stage)?;
            self.payload_len += length;
        }

        self.next_block += 1;
        self.failed = false;
        Ok(())
    }

    /// Validate the zero-length terminating DNLOAD block before installation.
    /// The returned manifest still needs full staged-image verification.
    pub fn finish<E>(self, block: u16) -> Result<[u8; MANIFEST_SIZE], DownloadError<E>> {
        Ok(self.complete::<E>(block)?.header)
    }

    /// Return the authenticated manifest together with its original wire bytes.
    pub fn complete<E>(self, block: u16) -> Result<CompletedDownload, DownloadError<E>> {
        if self.failed || self.next_block != u32::from(block) {
            return Err(DownloadError::Block);
        }
        let manifest = self.manifest.ok_or(DownloadError::Image(Error::Length))?;
        if self.payload_len != manifest.length() {
            return Err(DownloadError::Image(Error::Length));
        }
        Ok(CompletedDownload {
            header: self.header,
            manifest,
        })
    }
}
