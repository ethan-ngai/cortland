// SPDX-License-Identifier: MIT OR Apache-2.0

use std::fmt;
use std::sync::Arc;

#[cfg(target_os = "windows")]
use windows::Storage::Streams::{
    DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference,
};

#[cfg(target_os = "macos")]
type ArtworkSource = Vec<u8>;
#[cfg(target_os = "windows")]
type ArtworkSource = RandomAccessStreamReference;

/// Native artwork derived from encoded image bytes.
#[derive(Clone)]
pub struct NativeArtwork(pub(crate) Arc<ArtworkSource>);

impl NativeArtwork {
    /// Prepares encoded image data for native publication.
    /// On Windows, call from a background thread that can block on a WinRT stream write.
    pub fn from_bytes(bytes: Arc<Vec<u8>>) -> crate::Result<Self> {
        #[cfg(target_os = "macos")]
        return Ok(Self(bytes));

        #[cfg(target_os = "windows")]
        fn prepare(bytes: &[u8]) -> windows::core::Result<RandomAccessStreamReference> {
            let writer = DataWriter::new()?;
            writer.WriteBytes(bytes)?;
            let stream = InMemoryRandomAccessStream::new()?;
            let written = stream.WriteAsync(&writer.DetachBuffer()?)?.join()?;
            if written as usize != bytes.len() {
                return Err(windows::core::Error::new(
                    windows::Win32::Foundation::E_FAIL,
                    "Incomplete in-memory artwork write",
                ));
            }
            stream.Seek(0)?;
            RandomAccessStreamReference::CreateFromStream(&stream)
        }

        #[cfg(target_os = "windows")]
        prepare(&bytes)
            .map(|stream| Self(Arc::new(stream)))
            .map_err(|error| crate::Error::Publish(format!("Preparing SMTC artwork: {error}")))
    }
}

impl PartialEq for NativeArtwork {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl fmt::Debug for NativeArtwork {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NativeArtwork").finish_non_exhaustive()
    }
}
