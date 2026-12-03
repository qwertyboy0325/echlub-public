#![doc = include_str!("../README.md")]

pub mod plan;
pub mod source;
pub mod table;

pub use plan::{plan, PageNeed, PlanClip, PlanWindow, BEHIND, PINNED_ONLY};
pub use source::{ChunkError, ChunkSet, NotResident, PcmSource};
pub use table::{Page, PageError, PagedAudio, RenderEpoch, RetireList, PAGE_FRAMES, RETIRE_EPOCHS};
