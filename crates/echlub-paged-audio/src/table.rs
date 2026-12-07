//! The page table and the rule that frees a page.
//!
//! A source's audio is held in pages: the part of a take near the playhead
//! is resident, the rest is not. Platform-neutral and free of I/O: whoever
//! fetches and decodes (a Worker, a file reader thread) lives in a host.
//!
//! The rules of the real-time thread: reading a page
//! ([`PagedAudio::page`]) costs one `Acquire` load per page crossed and
//! never allocates, locks or waits. A page that is not there is **silence
//! plus a count** ([`PagedAudio::misses`]), which the reader adds with
//! [`PagedAudio::note_misses`].
//!
//! # The page protocol
//!
//! * **Install** (loader side): build the whole page off the audio thread,
//!   then [`PagedAudio::install`] publishes it with a `Release` store.
//! * **Evict** (loader side): [`PagedAudio::evict`] swaps the pointer out
//!   and puts the old page on a [`RetireList`], stamped with the
//!   [`RenderEpoch`] as it is then. The page is freed only when the epoch
//!   has advanced by [`RETIRE_EPOCHS`]: the engine bumps the epoch at the
//!   start of every render call, so by then every call that could have
//!   loaded the old pointer has returned. No lock, no free on the audio
//!   thread; the loader frees.
//! * The engine whose render calls read these pages must be the one that
//!   bumps the [`RenderEpoch`] the loader passes to `evict` and `collect`
//!   (in the EchLub engine, `Status::render_epoch`). That pairing is the one thing
//!   the types cannot check.

use std::ptr::NonNull;
use std::sync::atomic::{fence, AtomicPtr, AtomicU64, Ordering};

/// Engine-rate frames per page: 256 KiB of stereo `f32`.
pub const PAGE_FRAMES: u32 = 32_768;

/// A page is freed once the render epoch is this far past the one it was
/// retired at. One would do (a call that started before the retirement has
/// ended when the next one starts); two leaves a margin.
pub const RETIRE_EPOCHS: u64 = 2;

/// A counter the engine bumps at the start of each render call, read by
/// the loader to decide when a retired page is safe to free.
#[derive(Debug, Default)]
pub struct RenderEpoch(AtomicU64);

impl RenderEpoch {
    pub const fn new() -> Self {
        RenderEpoch(AtomicU64::new(0))
    }
    /// Audio thread: a render call begins.
    ///
    /// The `SeqCst` fence pairs with the `SeqCst` fences in
    /// [`PagedAudio::install`] and [`PagedAudio::evict`] to forbid the
    /// store-buffering reordering where the audio thread bumps the epoch
    /// and still loads an evicted pointer while the loader swaps the slot
    /// and still reads the pre-bump epoch.
    #[inline]
    pub fn bump(&self) {
        self.0.fetch_add(1, Ordering::Release);
        fence(Ordering::SeqCst);
    }
    /// The epoch as of now.
    #[inline]
    pub fn now(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }
}

/// One resident page: `frames * channels` interleaved samples at the
/// engine's rate (the last page of a source may be shorter than a full one).
#[derive(Debug, PartialEq)]
pub struct Page {
    samples: Box<[f32]>,
}

impl Page {
    pub fn new(samples: Vec<f32>) -> Page {
        Page { samples: samples.into_boxed_slice() }
    }
    pub fn samples(&self) -> &[f32] {
        &self.samples
    }
    /// Heap bytes held.
    pub fn bytes(&self) -> usize {
        self.samples.len() * 4
    }
}

/// A page that does not fit its slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageError {
    /// No such page in this source.
    Index,
    /// The page has not the length this slot needs.
    Length { expected: usize, got: usize },
}

/// The page table of one source: `frames` engine-rate frames of
/// `channels` (1 or 2), in pages of `page_frames`.
pub struct PagedAudio {
    channels: u16,
    frames: u64,
    page_frames: u32,
    pages: Box<[AtomicPtr<Page>]>,
    misses: AtomicU64,
    /// The host's own key for the file this table stands for (0: none), so
    /// that a table can be named across instances without its pages.
    source: u64,
}

// A raw pointer table is `Send + Sync` only through the protocol above.
unsafe impl Send for PagedAudio {}
unsafe impl Sync for PagedAudio {}

impl std::fmt::Debug for PagedAudio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PagedAudio")
            .field("channels", &self.channels)
            .field("frames", &self.frames)
            .field("page_frames", &self.page_frames)
            .field("resident", &self.resident_pages())
            .field("misses", &self.misses())
            .finish()
    }
}

/// Two tables are equal when they are the same table.
impl PartialEq for PagedAudio {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl PagedAudio {
    /// A table with no page resident. `channels` is 1 or 2.
    pub fn new(channels: u16, frames: u64, page_frames: u32) -> PagedAudio {
        PagedAudio::with_source(channels, frames, page_frames, 0)
    }

    /// [`PagedAudio::new`] for the source the host names `source` (not 0).
    pub fn with_source(channels: u16, frames: u64, page_frames: u32, source: u64) -> PagedAudio {
        let page_frames = page_frames.max(1);
        let n = frames.div_ceil(page_frames as u64) as usize;
        PagedAudio {
            channels: channels.max(1),
            frames,
            page_frames,
            pages: (0..n).map(|_| AtomicPtr::new(std::ptr::null_mut())).collect(),
            misses: AtomicU64::new(0),
            source,
        }
    }

    /// The host's key for the file this table stands for (0: none).
    pub fn source(&self) -> u64 {
        self.source
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }
    /// Frames of the whole source, resident or not.
    pub fn frames(&self) -> u64 {
        self.frames
    }
    pub fn page_frames(&self) -> u32 {
        self.page_frames
    }
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }
    /// Frames page `i` holds (a full page, or the last one's remainder).
    pub fn page_len(&self, i: usize) -> usize {
        let from = i as u64 * self.page_frames as u64;
        self.frames.saturating_sub(from).min(self.page_frames as u64) as usize
    }
    /// Samples (not frames) page `i` must hold.
    pub fn page_samples(&self, i: usize) -> usize {
        self.page_len(i) * self.channels as usize
    }

    /// Audio thread: page `i`, if it is resident. The reference is good for
    /// the render call that took it (see the page protocol); do not keep
    /// it longer.
    #[inline]
    pub fn page(&self, i: usize) -> Option<&Page> {
        let p = self.pages.get(i)?.load(Ordering::Acquire);
        // SAFETY: a page is freed only through the retire list, two render
        // epochs after it left the table; a reference does not outlive a
        // render call.
        unsafe { p.as_ref() }
    }

    /// Whether page `i` is resident.
    pub fn is_resident(&self, i: usize) -> bool {
        self.pages.get(i).is_some_and(|p| !p.load(Ordering::Acquire).is_null())
    }

    /// Loader: publish `page` as page `i`. A page already there is retired.
    pub fn install(&self, i: usize, page: Page, retire: &mut RetireList, epoch: &RenderEpoch) -> Result<(), PageError> {
        let slot = self.pages.get(i).ok_or(PageError::Index)?;
        let expected = self.page_samples(i);
        if page.samples.len() != expected {
            return Err(PageError::Length { expected, got: page.samples.len() });
        }
        let new = Box::into_raw(Box::new(page));
        let old = slot.swap(new, Ordering::AcqRel);
        // Pairs with `RenderEpoch::bump`'s SeqCst fence (store-buffering):
        // ensures any render call whose `page()` can still load `old` has
        // not yet published a post-bump epoch that `epoch.now()` misses.
        fence(Ordering::SeqCst);
        retire.push(old, epoch.now());
        Ok(())
    }

    /// Loader: take page `i` out of the table. It is freed by
    /// [`RetireList::collect`] once no render call can still hold it.
    /// `false` if it was not resident.
    pub fn evict(&self, i: usize, retire: &mut RetireList, epoch: &RenderEpoch) -> bool {
        let Some(slot) = self.pages.get(i) else { return false };
        let old = slot.swap(std::ptr::null_mut(), Ordering::AcqRel);
        // Pairs with `RenderEpoch::bump`'s SeqCst fence (same store-buffering
        // ordering as `install`).
        fence(Ordering::SeqCst);
        retire.push(old, epoch.now())
    }

    /// Pages in the table right now.
    pub fn resident_pages(&self) -> usize {
        (0..self.pages.len()).filter(|&i| self.is_resident(i)).count()
    }

    /// Heap bytes of the resident pages.
    pub fn resident_bytes(&self) -> usize {
        (0..self.pages.len()).filter(|&i| self.is_resident(i)).map(|i| self.page_samples(i) * 4).sum()
    }

    /// Frames read while their page was absent, since the last
    /// [`take_misses`](Self::take_misses).
    pub fn misses(&self) -> u64 {
        self.misses.load(Ordering::Relaxed)
    }
    /// Read and reset the miss count.
    pub fn take_misses(&self) -> u64 {
        self.misses.swap(0, Ordering::Relaxed)
    }
    /// Audio thread: `n` frames were silent for want of a page.
    #[inline]
    pub fn note_misses(&self, n: u64) {
        self.misses.fetch_add(n, Ordering::Relaxed);
    }
}

impl Drop for PagedAudio {
    fn drop(&mut self) {
        // The last reference: no render call holds the table any more.
        for p in self.pages.iter_mut() {
            let p = *p.get_mut();
            if !p.is_null() {
                // SAFETY: installed by `install` from a `Box`, owned by the table.
                drop(unsafe { Box::from_raw(p) });
            }
        }
    }
}

/// A page taken out of a table, waiting for the render epoch to pass.
struct Retired {
    epoch: u64,
    page: NonNull<Page>,
}

// Owned exclusively by the list.
unsafe impl Send for Retired {}

/// Pages evicted or replaced, freed by the loader once [`RETIRE_EPOCHS`]
/// render calls have begun since.
#[derive(Default)]
pub struct RetireList {
    list: Vec<Retired>,
}

impl RetireList {
    pub fn new() -> Self {
        Self::default()
    }

    fn push(&mut self, old: *mut Page, epoch: u64) -> bool {
        match NonNull::new(old) {
            Some(page) => {
                self.list.push(Retired { epoch, page });
                true
            }
            None => false,
        }
    }

    /// Pages waiting.
    pub fn len(&self) -> usize {
        self.list.len()
    }
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
    /// Heap bytes waiting.
    pub fn bytes(&self) -> usize {
        // SAFETY: not freed while listed.
        self.list.iter().map(|r| unsafe { r.page.as_ref() }.bytes()).sum()
    }

    /// Free the pages the render epoch has passed; how many.
    pub fn collect(&mut self, epoch: &RenderEpoch) -> usize {
        let now = epoch.now();
        let before = self.list.len();
        self.list.retain(|r| {
            if r.epoch + RETIRE_EPOCHS <= now {
                // SAFETY: from `Box::into_raw` in `install`, out of the
                // table since `r.epoch`; no render call that began before
                // then is still running.
                drop(unsafe { Box::from_raw(r.page.as_ptr()) });
                false
            } else {
                true
            }
        });
        before - self.list.len()
    }
}

impl Drop for RetireList {
    /// Frees everything left. Drop the list only when the engine that read
    /// the pages is stopped or gone (the loader's own teardown).
    fn drop(&mut self) {
        for r in self.list.drain(..) {
            // SAFETY: as in `collect`; the caller's contract above.
            drop(unsafe { Box::from_raw(r.page.as_ptr()) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_installed_read_evicted_and_freed_two_epochs_later() {
        let epoch = RenderEpoch::new();
        let mut retire = RetireList::new();
        let t = PagedAudio::new(2, 250, 100);
        assert_eq!((t.page_count(), t.page_len(0), t.page_len(2)), (3, 100, 50));
        assert!(t.page(0).is_none() && !t.is_resident(0));
        assert_eq!(t.install(0, Page::new(vec![0.5; 199]), &mut retire, &epoch), Err(PageError::Length { expected: 200, got: 199 }));
        assert_eq!(t.install(3, Page::new(vec![]), &mut retire, &epoch), Err(PageError::Index));
        t.install(0, Page::new(vec![0.5; 200]), &mut retire, &epoch).unwrap();
        t.install(2, Page::new(vec![0.25; 100]), &mut retire, &epoch).unwrap();
        assert_eq!((t.resident_pages(), t.resident_bytes()), (2, 1200));
        assert_eq!(t.page(0).unwrap().samples()[0], 0.5);
        // A replacement retires the old page.
        t.install(0, Page::new(vec![0.75; 200]), &mut retire, &epoch).unwrap();
        assert_eq!(retire.len(), 1);
        assert!(t.evict(2, &mut retire, &epoch));
        assert!(!t.evict(2, &mut retire, &epoch));
        assert!(!t.evict(9, &mut retire, &epoch));
        assert_eq!((retire.len(), t.resident_pages()), (2, 1));
        // Not freed while the epoch has not moved, nor one call later.
        assert_eq!(retire.collect(&epoch), 0);
        epoch.bump();
        assert_eq!(retire.collect(&epoch), 0);
        epoch.bump();
        assert_eq!(retire.collect(&epoch), 2);
        assert!(retire.is_empty());
        // A page retired later waits its own two epochs.
        t.evict(0, &mut retire, &epoch);
        epoch.bump();
        assert_eq!(retire.collect(&epoch), 0);
        epoch.bump();
        assert_eq!(retire.collect(&epoch), 1);
    }

    #[test]
    fn misses_count_and_reset() {
        let t = PagedAudio::new(1, 10, 4);
        t.note_misses(3);
        t.note_misses(4);
        assert_eq!(t.misses(), 7);
        assert_eq!(t.take_misses(), 7);
        assert_eq!(t.misses(), 0);
    }

    /// A reader on another thread never sees a freed page while the loader
    /// installs, evicts and collects against an epoch the reader bumps.
    #[test]
    fn a_reader_thread_survives_a_loader_that_churns_pages() {
        use std::sync::Arc;
        let t = Arc::new(PagedAudio::new(1, 64, 8));
        let epoch = Arc::new(RenderEpoch::new());
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reader = {
            let (t, epoch, stop) = (t.clone(), epoch.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut sum = 0.0f64;
                while !stop.load(Ordering::Relaxed) {
                    epoch.bump(); // a render call begins
                    for i in 0..t.page_count() {
                        if let Some(p) = t.page(i) {
                            assert!(p.samples().iter().all(|&v| v == i as f32), "page {i} torn or freed");
                            sum += p.samples().iter().map(|&v| v as f64).sum::<f64>();
                        }
                    }
                }
                sum
            })
        };
        let mut retire = RetireList::new();
        for round in 0..20_000usize {
            let i = round % t.page_count();
            if round % 3 == 0 {
                t.evict(i, &mut retire, &epoch);
            } else {
                t.install(i, Page::new(vec![i as f32; 8]), &mut retire, &epoch).unwrap();
            }
            retire.collect(&epoch);
        }
        stop.store(true, Ordering::Relaxed);
        reader.join().unwrap();
    }

    /// Tight single-slot stress test for the store-buffering pairing between
    /// `RenderEpoch::bump` (`fetch_add(Release)` + `fence(SeqCst)` + `page(Acquire)`)
    /// and `install`/`evict` (`swap(AcqRel)` + `fence(SeqCst)` + `epoch.now(Acquire)`).
    /// Each installed page carries a distinct generation tag so a reader that
    /// saw a freed or overwritten page would observe a mismatch.
    #[test]
    fn single_slot_store_buffering_stress() {
        use std::sync::Arc;
        let t = Arc::new(PagedAudio::new(1, 8, 8));
        let epoch = Arc::new(RenderEpoch::new());
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reader = {
            let (t, epoch, stop) = (t.clone(), epoch.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut reads = 0u64;
                while !stop.load(Ordering::Relaxed) {
                    epoch.bump();
                    if let Some(p) = t.page(0) {
                        let s = p.samples();
                        let tag = s[0];
                        assert!(s.iter().all(|&v| v == tag), "page torn or freed: {s:?}");
                        reads += 1;
                    }
                }
                reads
            })
        };
        let mut retire = RetireList::new();
        for generation in 1..=50_000u32 {
            let tag = generation as f32;
            t.install(0, Page::new(vec![tag; 8]), &mut retire, &epoch).unwrap();
            retire.collect(&epoch);
            if generation % 2 == 0 {
                t.evict(0, &mut retire, &epoch);
                retire.collect(&epoch);
            }
        }
        stop.store(true, Ordering::Relaxed);
        reader.join().unwrap();
    }
}
