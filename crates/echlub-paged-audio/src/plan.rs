//! The planner: which pages of which sources the clips will read in a window
//! around the playhead, most urgent first. Pure arithmetic: no table, no
//! thread, no I/O.

use std::collections::BTreeMap;

/// One clip as the planner sees it: the numbers the clip reader reads with
/// (`read_raw` in the engine's built-in nodes), so slip, trims and a file
/// that starts before the song are covered by the same arithmetic as the read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanClip {
    /// Which source (the host's own key: a content hash, an index).
    pub source: u64,
    pub start: u64,
    pub offset: u64,
    pub len: u64,
    /// The source's frames at the engine rate.
    pub frames: u64,
}

/// What to keep resident around the playhead, in song frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanWindow {
    /// Frames from the playhead the render will read.
    pub ahead: u64,
    /// Frames before it kept for a small seek back.
    pub behind: u64,
    /// The first frames of the song, and of the loop, never evicted.
    pub pin: u64,
    /// The loop, `(start, end)`, while it is on: the window wraps through it.
    pub looping: Option<(u64, u64)>,
    /// Source frames per page.
    pub page_frames: u32,
}

/// A page the plan wants resident.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageNeed {
    pub source: u64,
    pub page: u32,
    /// Smaller is more urgent: song frames until the render first reads it
    /// (ahead); [`BEHIND`] and up for what only a seek back would read;
    /// [`PINNED_ONLY`] and up for pinned pages outside the window.
    pub priority: u64,
    /// Never to be evicted while the plan holds.
    pub pinned: bool,
}

/// Priority base of pages behind the playhead.
pub const BEHIND: u64 = 1 << 40;
/// Priority base of pinned pages the window does not reach.
pub const PINNED_ONLY: u64 = 1 << 41;

/// Which pages of which sources the clips read in the window around `pos`
/// (the render position), most urgent first. Pure: the same inputs
/// give the same list, a page appears once with its most urgent priority.
pub fn plan(clips: &[PlanClip], pos: u64, w: &PlanWindow) -> Vec<PageNeed> {
    // (first song frame, end, frames before `first` in played time, kind)
    #[derive(Clone, Copy)]
    enum Kind {
        Ahead,
        Behind,
        Pinned,
    }
    let mut spans: Vec<(u64, u64, u64, Kind)> = Vec::new();

    // The frames the render reads next, unrolled through the loop.
    let (mut cur, mut left, mut until) = (pos, w.ahead, 0u64);
    for _ in 0..64 {
        if left == 0 {
            break;
        }
        match w.looping {
            Some((ls, le)) if le > ls && cur < le => {
                let end = cur.saturating_add(left).min(le);
                spans.push((cur, end, until, Kind::Ahead));
                until += end - cur;
                left -= end - cur;
                if end == le {
                    cur = ls;
                } else {
                    left = 0;
                }
            }
            _ => {
                spans.push((cur, cur.saturating_add(left), until, Kind::Ahead));
                left = 0;
            }
        }
    }
    if w.behind > 0 {
        spans.push((pos.saturating_sub(w.behind), pos, 0, Kind::Behind));
    }
    if w.pin > 0 {
        spans.push((0, w.pin, 0, Kind::Pinned));
        if let Some((ls, le)) = w.looping.filter(|&(ls, le)| le > ls) {
            spans.push((ls, ls.saturating_add(w.pin).min(le), 0, Kind::Pinned));
        }
    }

    let pf = w.page_frames.max(1) as u64;
    let mut found: BTreeMap<(u64, u32), PageNeed> = BTreeMap::new();
    for c in clips {
        let end = c.start.saturating_add(c.len);
        for &(lo, hi, until, kind) in &spans {
            let (a, b) = (lo.max(c.start), hi.min(end));
            if a >= b {
                continue;
            }
            let s0 = c.offset + (a - c.start);
            let s1 = (c.offset + (b - c.start)).min(c.frames);
            if s0 >= s1 {
                continue;
            }
            for p in s0 / pf..=(s1 - 1) / pf {
                let first = s0.max(p * pf); // the first source frame read in this page
                let last = s1.min((p + 1) * pf) - 1;
                let (priority, pinned) = match kind {
                    Kind::Ahead => (until + (a - lo) + (first - s0), false),
                    // The latest frame of this page the span reads, as far behind the playhead.
                    Kind::Behind => (BEHIND + (pos - (a + (last - s0))), false),
                    Kind::Pinned => (PINNED_ONLY + a + (first - s0), true),
                };
                let need = PageNeed { source: c.source, page: p as u32, priority, pinned };
                found
                    .entry((c.source, p as u32))
                    .and_modify(|n| {
                        n.priority = n.priority.min(need.priority);
                        n.pinned |= need.pinned;
                    })
                    .or_insert(need);
            }
        }
    }
    let mut out: Vec<PageNeed> = found.into_values().collect();
    out.sort_by_key(|n| (n.priority, n.source, n.page));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(ahead: u64, behind: u64, pin: u64, looping: Option<(u64, u64)>) -> PlanWindow {
        PlanWindow { ahead, behind, pin, looping, page_frames: 100 }
    }
    fn clip(source: u64, start: u64, offset: u64, len: u64, frames: u64) -> PlanClip {
        PlanClip { source, start, offset, len, frames }
    }
    fn pages(v: &[PageNeed]) -> Vec<(u64, u32)> {
        v.iter().map(|n| (n.source, n.page)).collect()
    }

    #[test]
    fn the_plan_lists_the_pages_ahead_in_reading_order() {
        let p = plan(&[clip(7, 0, 0, 1000, 1000)], 150, &win(300, 0, 0, None));
        assert_eq!(pages(&p), vec![(7, 1), (7, 2), (7, 3), (7, 4)]);
        assert_eq!(p[0].priority, 0);
        assert_eq!(p[1].priority, 50); // frame 200 is read 50 frames from now
        assert!(p.iter().all(|n| !n.pinned));
    }

    #[test]
    fn slip_and_a_signed_start_move_the_pages_with_the_read() {
        // The clip sits at song frame 500 and plays the source from frame 250.
        let p = plan(&[clip(1, 500, 250, 400, 2000)], 480, &win(100, 0, 0, None));
        assert_eq!(pages(&p), vec![(1, 2), (1, 3)]); // song 500..580 = source 250..330
        // The file starts before the song (the host folded that into offset > 0, start 0).
        let p = plan(&[clip(1, 0, 90, 400, 2000)], 0, &win(20, 0, 0, None));
        assert_eq!(pages(&p), vec![(1, 0), (1, 1)]); // source 90..110 straddles the page edge
    }

    #[test]
    fn nothing_is_asked_past_the_end_of_the_source_or_the_clip() {
        let p = plan(&[clip(1, 0, 0, 1000, 250)], 0, &win(1000, 0, 0, None));
        assert_eq!(pages(&p), vec![(1, 0), (1, 1), (1, 2)]);
        let p = plan(&[clip(1, 0, 0, 120, 2000)], 0, &win(1000, 0, 0, None));
        assert_eq!(pages(&p), vec![(1, 0), (1, 1)]);
    }

    #[test]
    fn the_window_wraps_through_a_loop_and_pins_the_loop_start() {
        let c = [clip(3, 0, 0, 10_000, 10_000)];
        let p = plan(&c, 850, &win(300, 0, 100, Some((100, 900))));
        // 850..900 then 100..350 (page 0 is pinned, the song start).
        let mut got = pages(&p);
        got.sort();
        assert_eq!(got, vec![(3, 0), (3, 1), (3, 2), (3, 3), (3, 8)]);
        let by = |page: u32| p.iter().find(|n| n.page == page).unwrap();
        assert_eq!(by(8).priority, 0);
        assert!(by(0).pinned && by(1).pinned); // song start 0..100, loop start 100..200
        assert!(!by(2).pinned);
        assert_eq!(by(2).priority, 50 + 100); // 50 frames to the wrap, then frame 200 is 100 in
        assert_eq!(by(1).priority, 50); // ahead beats pinned for the same page
        assert!(by(0).priority >= PINNED_ONLY);
    }

    #[test]
    fn behind_pages_come_after_every_page_ahead_and_before_the_pinned_only() {
        let p = plan(&[clip(1, 0, 0, 1000, 1000)], 500, &win(100, 100, 100, None));
        let order = pages(&p);
        assert_eq!(order, vec![(1, 5), (1, 4), (1, 0)]);
        assert!(p[1].priority >= BEHIND && p[1].priority < PINNED_ONLY);
    }

    #[test]
    fn a_page_two_clips_read_is_listed_once_with_the_better_priority() {
        let c = [clip(1, 0, 0, 1000, 1000), clip(1, 300, 0, 100, 1000)];
        let p = plan(&c, 0, &win(400, 0, 0, None));
        assert_eq!(p.iter().filter(|n| n.page == 0).count(), 1);
        assert_eq!(p.iter().find(|n| n.page == 0).unwrap().priority, 0);
        assert_eq!(p.len(), 4);
    }

    #[test]
    fn an_empty_window_asks_for_nothing() {
        assert!(plan(&[clip(1, 0, 0, 10, 10)], 0, &win(0, 0, 0, None)).is_empty());
        assert!(plan(&[], 0, &win(100, 100, 100, None)).is_empty());
    }

    #[test]
    fn a_short_loop_unrolls_without_running_away() {
        let p = plan(&[clip(1, 0, 0, 1000, 1000)], 0, &win(1_000_000, 0, 0, Some((0, 100))));
        assert_eq!(pages(&p), vec![(1, 0)]);
    }
}
