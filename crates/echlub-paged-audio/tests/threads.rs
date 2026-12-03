//! A render thread reading pages while a loader thread installs, evicts and
//! collects without pause. Every freed block is overwritten with 0xFF before it
//! goes back to the allocator, so a page read after it was freed shows up as
//! NaN samples (and fails the check) instead of passing by luck.
//!
//! This runs the real memory orderings on the real hardware for a while; it
//! cannot show the absence of a race. (`loom` was not available offline.)
//!
//!   cargo test -p echlub-paged-audio --test threads

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use echlub_paged_audio::{Page, PagedAudio, RenderEpoch, RetireList};

struct Poisoning;

unsafe impl GlobalAlloc for Poisoning {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        std::ptr::write_bytes(p, 0xFF, l.size());
        System.dealloc(p, l)
    }
}

#[global_allocator]
static A: Poisoning = Poisoning;

const PAGES: usize = 6;
const FRAMES: usize = 64;

/// Page `i`, generation `g`: every sample is `i * 1000 + g % 1000`.
fn sample(i: usize, g: u64) -> f32 {
    (i * 1000) as f32 + (g % 1000) as f32
}

#[test]
fn a_render_thread_never_sees_a_freed_or_torn_page() {
    let table = Arc::new(PagedAudio::new(1, (PAGES * FRAMES) as u64, FRAMES as u32));
    let epoch = Arc::new(RenderEpoch::new());
    let stop = Arc::new(AtomicBool::new(false));
    let reads = Arc::new(AtomicU64::new(0));

    let reader = {
        let (table, epoch, stop, reads) = (table.clone(), epoch.clone(), stop.clone(), reads.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                epoch.bump(); // a render call begins
                for i in 0..table.page_count() {
                    if let Some(p) = table.page(i) {
                        let s = p.samples();
                        assert_eq!(s.len(), FRAMES);
                        let first = s[0];
                        assert!(first >= (i * 1000) as f32 && first < (i * 1000 + 1000) as f32, "page {i} holds {first}: freed or from another slot");
                        // Hold the page across a yield, so that the loader gets to run (and, if the
                        // rule were wrong, to free the page) while this render call still has it.
                        std::thread::yield_now();
                        assert!(s.iter().all(|&v| v == first), "page {i} is torn");
                        reads.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        })
    };

    let mut retire = RetireList::new();
    let mut freed = 0usize;
    for round in 0..30_000u64 {
        let i = (round as usize * 5) % PAGES;
        if round % 3 == 0 {
            table.evict(i, &mut retire, &epoch);
        } else {
            table.install(i, Page::new(vec![sample(i, round); FRAMES]), &mut retire, &epoch).unwrap();
        }
        freed += retire.collect(&epoch);
        if round % 64 == 0 {
            std::thread::yield_now();
        }
    }
    stop.store(true, Ordering::Relaxed);
    reader.join().unwrap();

    // The positive controls: the two threads really overlapped.
    assert!(reads.load(Ordering::Relaxed) > 1_000, "the reader read only {} pages", reads.load(Ordering::Relaxed));
    assert!(freed > 1_000, "the loader freed only {freed} pages while the reader ran");
}
