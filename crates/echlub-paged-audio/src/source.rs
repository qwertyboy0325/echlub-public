//! Where the raw bytes of a paged file come from.
//!
//! No I/O here: a host (a Worker with `fetch`, a thread with `pread`, a page
//! holding a visitor's `File`) gets bytes by whatever means and offers them
//! as a [`PcmSource`]. The source is addressed by **byte offset in the file's
//! data section**, so a set of fetched chunks ([`ChunkSet`]) and a slice of a
//! file in memory fit the same trait, and a reader that finds a gap gets the
//! range to fetch ([`NotResident`]) instead of a guess.

use std::ops::Range;
use std::sync::Arc;

/// Bytes of the data section that are not here (yet): fetch these and ask
/// again. A [`ChunkSet`] names whole chunks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotResident {
    pub bytes: Range<u64>,
}

/// Where the raw audio comes from: the bytes of the file's data section,
/// addressed from its first byte.
pub trait PcmSource {
    /// Fill `out` with the bytes at `offset..offset + out.len()`, or say
    /// which bytes are not resident (the first gap).
    fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), NotResident>;
}

/// The whole data section in memory (a file read whole, a test).
impl PcmSource for [u8] {
    fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), NotResident> {
        let end = offset + out.len() as u64;
        match self.get(offset as usize..end as usize) {
            Some(b) => {
                out.copy_from_slice(b);
                Ok(())
            }
            None => Err(NotResident { bytes: offset.min(self.len() as u64)..end }),
        }
    }
}

impl PcmSource for Vec<u8> {
    fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), NotResident> {
        self.as_slice().read(offset, out)
    }
}

/// A chunk that does not fit its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkError {
    Index,
    Length { expected: usize, got: usize },
}

/// A data section held as fixed-size byte chunks that arrive one by one
/// (fetched files, `Blob.slice`s of a visitor's file) and may be dropped
/// again. The chunk size is a transport choice: chunks need not hold whole
/// frames; a frame that straddles two chunks reads from both.
#[derive(Debug, Clone)]
pub struct ChunkSet {
    total: u64,
    chunk: u64,
    chunks: Vec<Option<Arc<[u8]>>>,
}

impl ChunkSet {
    /// An empty set for `total` bytes in chunks of `chunk` bytes (the last
    /// one may be shorter).
    pub fn new(total: u64, chunk: u64) -> ChunkSet {
        let chunk = chunk.max(1);
        ChunkSet { total, chunk, chunks: vec![None; total.div_ceil(chunk) as usize] }
    }
    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }
    /// The bytes chunk `i` holds, as offsets in the data section.
    pub fn chunk_range(&self, i: usize) -> Range<u64> {
        let a = (i as u64 * self.chunk).min(self.total);
        a..(a + self.chunk).min(self.total)
    }
    /// The chunks that cover `bytes`.
    pub fn chunks_covering(&self, bytes: Range<u64>) -> Range<usize> {
        if bytes.start >= bytes.end || self.total == 0 {
            return 0..0;
        }
        (bytes.start / self.chunk) as usize..(bytes.end.min(self.total).div_ceil(self.chunk)) as usize
    }
    pub fn put(&mut self, i: usize, bytes: impl Into<Arc<[u8]>>) -> Result<(), ChunkError> {
        let bytes = bytes.into();
        let r = self.chunk_range(i);
        let slot = self.chunks.get_mut(i).ok_or(ChunkError::Index)?;
        let expected = (r.end - r.start) as usize;
        if bytes.len() != expected {
            return Err(ChunkError::Length { expected, got: bytes.len() });
        }
        *slot = Some(bytes);
        Ok(())
    }
    pub fn drop_chunk(&mut self, i: usize) -> bool {
        self.chunks.get_mut(i).is_some_and(|c| c.take().is_some())
    }
    pub fn has(&self, i: usize) -> bool {
        self.chunks.get(i).is_some_and(Option::is_some)
    }
    /// The chunks covering `bytes` that are not resident.
    pub fn missing(&self, bytes: Range<u64>) -> Vec<usize> {
        self.chunks_covering(bytes).filter(|&i| !self.has(i)).collect()
    }
    /// Bytes held.
    pub fn resident_bytes(&self) -> u64 {
        self.chunks.iter().flatten().map(|c| c.len() as u64).sum()
    }
}

impl PcmSource for ChunkSet {
    fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), NotResident> {
        let end = offset + out.len() as u64;
        if end > self.total {
            return Err(NotResident { bytes: offset.min(self.total)..end });
        }
        let mut at = offset;
        for i in self.chunks_covering(offset..end) {
            let r = self.chunk_range(i);
            let Some(c) = &self.chunks[i] else { return Err(NotResident { bytes: r }) };
            let (a, b) = (at.max(r.start), end.min(r.end));
            out[(a - offset) as usize..(b - offset) as usize].copy_from_slice(&c[(a - r.start) as usize..(b - r.start) as usize]);
            at = b;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + 3) as u8).collect()
    }

    #[test]
    fn a_slice_reads_what_is_in_it_and_names_what_is_not() {
        let data = bytes(10);
        let mut out = [0u8; 4];
        data.read(3, &mut out).unwrap();
        assert_eq!(&out, &data[3..7]);
        assert_eq!(data.read(8, &mut out), Err(NotResident { bytes: 8..12 }));
        assert_eq!(data.read(20, &mut out), Err(NotResident { bytes: 10..24 }));
    }

    #[test]
    fn a_chunk_set_reads_across_chunks_and_names_the_first_gap() {
        let data = bytes(25);
        let mut set = ChunkSet::new(25, 10);
        assert_eq!(set.chunk_count(), 3);
        assert_eq!(set.chunk_range(2), 20..25);
        assert_eq!(set.chunks_covering(8..21), 0..3);
        assert_eq!(set.missing(0..25), vec![0, 1, 2]);
        set.put(0, data[0..10].to_vec()).unwrap();
        set.put(2, data[20..25].to_vec()).unwrap();
        let mut out = [0u8; 4];
        // A read inside chunk 0 works; one that needs chunk 1 names chunk 1's bytes.
        set.read(2, &mut out).unwrap();
        assert_eq!(&out, &data[2..6]);
        assert_eq!(set.read(8, &mut out), Err(NotResident { bytes: 10..20 }));
        set.put(1, data[10..20].to_vec()).unwrap();
        set.read(8, &mut out).unwrap();
        assert_eq!(&out, &data[8..12], "a read that straddles two chunks reads from both");
        assert_eq!(set.resident_bytes(), 25);
        assert!(set.drop_chunk(1) && !set.drop_chunk(1));
        assert_eq!(set.missing(0..25), vec![1]);
    }

    #[test]
    fn a_chunk_that_does_not_fit_is_refused() {
        let mut set = ChunkSet::new(25, 10);
        assert_eq!(set.put(3, vec![0; 5]), Err(ChunkError::Index));
        assert_eq!(set.put(2, vec![0; 10]), Err(ChunkError::Length { expected: 5, got: 10 }));
        assert_eq!(set.put(0, vec![0; 9]), Err(ChunkError::Length { expected: 10, got: 9 }));
        assert!(!set.has(0));
    }

    #[test]
    fn a_read_past_the_end_is_not_resident_whatever_is_held() {
        let data = bytes(25);
        let mut set = ChunkSet::new(25, 10);
        for i in 0..3 {
            let r = set.chunk_range(i);
            set.put(i, data[r.start as usize..r.end as usize].to_vec()).unwrap();
        }
        let mut out = [0u8; 4];
        assert_eq!(set.read(23, &mut out), Err(NotResident { bytes: 23..27 }));
        let empty = ChunkSet::new(0, 10);
        assert_eq!(empty.chunks_covering(0..5), 0..0);
    }
}
