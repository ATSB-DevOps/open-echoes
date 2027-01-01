//! Writes a ZIP straight into an encrypted blob. Files are stored without compression, so that the
//! verifier page can read them in place, and every size and checksum is known before its header.

use crate::blob::{BlobWriter, NewBlob};
use crate::error::{AppError, Result};

struct Entry {
    name: String,
    crc: u32,
    size: u32,
    offset: u32,
}
pub struct ZipWriter {
    out: BlobWriter,
    entries: Vec<Entry>,
    left: u64,
}

fn too_large() -> AppError {
    AppError::invalid("The evidence pack would be larger than 4 GB, which this format cannot hold.")
}
fn narrow(n: u64) -> Result<u32> {
    u32::try_from(n).ok().filter(|n| *n < u32::MAX).ok_or_else(too_large)
}

/// 1 January 1980, the zero of ZIP times. The real time is in the signed manifest.
const DATE: u16 = 0x21;
const UTF8: u16 = 0x0800;

impl ZipWriter {
    pub fn new(out: BlobWriter) -> Self {
        Self { out, entries: vec![], left: 0 }
    }
    /// Starts a file. Exactly `size` bytes must follow through [`write`](Self::write).
    pub async fn start(&mut self, name: &str, size: u64, crc: u32) -> Result<()> {
        if self.left != 0 {
            return Err(AppError::internal(anyhow::anyhow!("the previous file in the pack is incomplete")));
        }
        let entry = Entry { name: name.to_owned(), crc, size: narrow(size)?, offset: narrow(self.out.size())? };
        let mut h = Vec::with_capacity(30 + name.len());
        h.extend(0x0403_4b50u32.to_le_bytes());
        for v in [20, UTF8, 0, 0, DATE] {
            h.extend(v.to_le_bytes());
        }
        for v in [crc, entry.size, entry.size] {
            h.extend(v.to_le_bytes());
        }
        h.extend((name.len() as u16).to_le_bytes());
        h.extend(0u16.to_le_bytes());
        h.extend(name.as_bytes());
        self.out.write(&h).await?;
        self.entries.push(entry);
        self.left = size;
        Ok(())
    }
    pub async fn write(&mut self, data: &[u8]) -> Result<()> {
        self.left =
            self.left.checked_sub(data.len() as u64).ok_or_else(|| AppError::internal(anyhow::anyhow!("a file in the pack grew")))?;
        self.out.write(data).await
    }
    pub async fn add(&mut self, name: &str, data: &[u8]) -> Result<()> {
        self.start(name, data.len() as u64, crc32fast::hash(data)).await?;
        self.write(data).await
    }
    pub async fn finish(mut self) -> Result<NewBlob> {
        let start = narrow(self.out.size())?;
        let mut d = Vec::new();
        for e in &self.entries {
            d.extend(0x0201_4b50u32.to_le_bytes());
            for v in [20, 20, UTF8, 0, 0, DATE] {
                d.extend(v.to_le_bytes());
            }
            for v in [e.crc, e.size, e.size] {
                d.extend(v.to_le_bytes());
            }
            for v in [e.name.len() as u16, 0, 0, 0, 0] {
                d.extend(v.to_le_bytes());
            }
            d.extend(0u32.to_le_bytes());
            d.extend(e.offset.to_le_bytes());
            d.extend(e.name.as_bytes());
        }
        let count = self.entries.len() as u16;
        let size = narrow(d.len() as u64)?;
        d.extend(0x0605_4b50u32.to_le_bytes());
        for v in [0, 0, count, count] {
            d.extend(v.to_le_bytes());
        }
        d.extend(size.to_le_bytes());
        d.extend(start.to_le_bytes());
        d.extend(0u16.to_le_bytes());
        self.out.write(&d).await?;
        self.out.finish().await
    }
}
