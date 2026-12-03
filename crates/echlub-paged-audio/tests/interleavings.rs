//! A small model checker for the retire rule: every way a render thread's
//! calls and a loader's steps can interleave, executed one after the other on
//! the real types, with the allocator watching which pages have been freed.
//!
//! What this covers: that no interleaving of whole steps (a render call's
//! bump, load, read and return; a loader's evict, collect, install) reads a
//! page after it was freed, and that a page is freed exactly when the epoch
//! has passed it by two. What it does not cover: memory orderings (a step is
//! atomic here); the thread test covers those by running for real.
//!
//!   cargo test -p echlub-paged-audio --test interleavings

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};

use echlub_paged_audio::{Page, PagedAudio, RenderEpoch, RetireList};

// --- an allocator that keeps a log of what was freed, per thread ---------------------

const LOG_SLOTS: usize = 256;

thread_local! {
    static LIVE_BYTES: Cell<isize> = const { Cell::new(0) };
    // (address, sequence number) of each free since the log was cleared; no allocation to keep it.
    static LOG: RefCell<[(usize, u64); LOG_SLOTS]> = const { RefCell::new([(0, 0); LOG_SLOTS]) };
    static SEQ: Cell<u64> = const { Cell::new(0) };
}

struct Watching;

unsafe impl GlobalAlloc for Watching {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        // try_with: a thread that is starting or ending has no thread-local state to keep.
        let _ = LIVE_BYTES.try_with(|c| c.set(c.get() + l.size() as isize));
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        let _ = LIVE_BYTES.try_with(|c| c.set(c.get() - l.size() as isize));
        let _ = SEQ.try_with(|s| {
            let n = s.get() + 1;
            s.set(n);
            let _ = LOG.try_with(|log| {
                if let Ok(mut log) = log.try_borrow_mut() {
                    log[(n as usize) % LOG_SLOTS] = (p as usize, n);
                }
            });
        });
        System.dealloc(p, l)
    }
}

#[global_allocator]
static A: Watching = Watching;

/// The sequence number of the latest free so far.
fn now() -> u64 {
    SEQ.with(|s| s.get())
}
/// Whether the block at `addr` was freed after sequence number `since`, even if
/// the address has been handed out again since.
fn freed_since(addr: usize, since: u64) -> bool {
    LOG.with(|log| log.borrow().iter().any(|&(a, n)| a == addr && n > since))
}
fn live() -> isize {
    LIVE_BYTES.with(|c| c.get())
}

// --- the actors ----------------------------------------------------------------------

/// One render call is four steps: begin (bump), load page 0, read it, return.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Reader {
    Begin,
    Load,
    Read,
    Return,
}

/// The loader's script, in order.
#[derive(Clone, Copy, Debug)]
enum Loader {
    Evict,
    Collect,
    Install(f32),
}

const CALLS: usize = 3;
const SCRIPT: [Loader; 7] = [Loader::Evict, Loader::Collect, Loader::Install(2.0), Loader::Collect, Loader::Install(3.0), Loader::Collect, Loader::Collect];
const PAGE: usize = 8;

fn page_of(v: f32) -> Page {
    Page::new(vec![v; PAGE])
}

/// What went wrong in one schedule, if anything.
struct Run {
    /// A page was read after it was freed.
    use_after_free: usize,
    /// A page whose samples were not all one value (a mix of two pages).
    torn: usize,
}

/// Runs one schedule: bit `i` of `mask` says whether step `i` of the merged
/// order belongs to the loader (1) or the reader (0). `free_early` makes the
/// loader's `collect` use a counter of its own that it advances itself: the
/// mistake the epoch exists to prevent.
fn run(mask: u32, free_early: bool) -> Run {
    let table = PagedAudio::new(1, PAGE as u64, PAGE as u32);
    let epoch = RenderEpoch::new();
    let own = RenderEpoch::new(); // used only by the broken loader
    let mut retire = RetireList::new();
    table.install(0, page_of(1.0), &mut retire, &epoch).unwrap();

    let mut result = Run { use_after_free: 0, torn: 0 };
    let total = CALLS * 4 + SCRIPT.len();
    let (mut r_step, mut l_step) = (0usize, 0usize);
    let mut held: Option<(&Page, usize, usize, u64)> = None; // the page, its two addresses, the free counter at load
    for i in 0..total {
        if mask >> i & 1 == 1 {
            match SCRIPT[l_step] {
                Loader::Evict => {
                    table.evict(0, &mut retire, &epoch);
                }
                Loader::Collect if free_early => {
                    own.bump();
                    own.bump();
                    // The broken loader stamped pages with the render epoch (small numbers) and
                    // judges them by a counter it advanced itself (larger): it frees at once.
                    retire.collect(&own);
                }
                Loader::Collect => {
                    retire.collect(&epoch);
                }
                Loader::Install(v) => {
                    table.install(0, page_of(v), &mut retire, &epoch).unwrap();
                }
            }
            l_step += 1;
        } else {
            let phase = [Reader::Begin, Reader::Load, Reader::Read, Reader::Return][r_step % 4];
            match phase {
                Reader::Begin => epoch.bump(),
                Reader::Load => {
                    held = table.page(0).map(|p| (p, p as *const Page as usize, p.samples().as_ptr() as usize, now()));
                }
                Reader::Read => {
                    if let Some((p, page_at, samples_at, seq)) = held {
                        if freed_since(page_at, seq) || freed_since(samples_at, seq) {
                            result.use_after_free += 1; // freed while held: do not touch the memory
                        } else {
                            let s = p.samples();
                            if s.iter().any(|&v| v != s[0]) {
                                result.torn += 1;
                            }
                        }
                    }
                }
                Reader::Return => held = None,
            }
            r_step += 1;
        }
    }
    result
}

/// Every placement of the loader's steps among the reader's.
fn masks() -> impl Iterator<Item = u32> {
    let total = CALLS * 4 + SCRIPT.len();
    (0u32..1 << total).filter(|m| m.count_ones() as usize == SCRIPT.len())
}

#[test]
fn no_interleaving_reads_a_page_after_it_was_freed() {
    let (mut schedules, mut loads) = (0usize, 0usize);
    for m in masks() {
        let r = run(m, false);
        assert_eq!((r.use_after_free, r.torn), (0, 0), "schedule {m:#b}");
        schedules += 1;
        loads += 1;
    }
    // C(19, 7) schedules, all of them run.
    assert_eq!(schedules, 50_388);
    assert!(loads > 0);
}

/// The control: the same checker, on a loader that frees too early, must see a
/// page read after it was freed in some schedule. Otherwise the check above
/// proves nothing.
#[test]
fn control_a_loader_that_frees_too_early_is_caught() {
    let caught: usize = masks().map(|m| run(m, true).use_after_free).sum();
    assert!(caught > 0, "the checker cannot see a premature free");
}

#[test]
fn a_page_is_freed_exactly_two_epochs_after_it_was_evicted() {
    let epoch = RenderEpoch::new();
    let mut retire = RetireList::new();
    let table = PagedAudio::new(1, 1000, 1000);
    let base = live();
    table.install(0, Page::new(vec![0.0; 1000]), &mut retire, &epoch).unwrap();
    let with_page = live();
    assert!(with_page - base >= 4000, "the pages samples are live");
    table.evict(0, &mut retire, &epoch);
    // (the retire list's own bookkeeping may allocate a few bytes: compare in whole pages)
    let page_bytes = 3500; // a page is 4000 bytes of samples
    assert!(live() - with_page < page_bytes / 4, "evicted, not freed");
    epoch.bump();
    retire.collect(&epoch);
    assert!(live() - with_page < page_bytes / 4, "one epoch is not enough");
    epoch.bump();
    retire.collect(&epoch);
    assert!(with_page - live() >= page_bytes, "two epochs: freed, on the loader's thread");
}

#[test]
fn dropping_the_table_and_the_list_frees_what_is_left() {
    let epoch = RenderEpoch::new();
    let base = live();
    {
        let mut retire = RetireList::new();
        let table = PagedAudio::new(1, 2000, 1000);
        table.install(0, Page::new(vec![0.0; 1000]), &mut retire, &epoch).unwrap();
        table.install(1, Page::new(vec![0.0; 1000]), &mut retire, &epoch).unwrap();
        table.install(0, Page::new(vec![1.0; 1000]), &mut retire, &epoch).unwrap(); // retires the first
        assert_eq!(retire.len(), 1);
        assert!(live() - base >= 12_000);
    }
    assert!(live() - base < 4000, "table and retire list freed all three pages");
}
