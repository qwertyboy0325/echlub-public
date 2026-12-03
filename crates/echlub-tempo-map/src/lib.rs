#![doc = include_str!("../README.md")]
//!
//! # How it works
//!
//! The musical clock: a tempo map that converts ticks (musical time) and
//! song frames (audio time) both ways, and a metre map that says where bars
//! and beats are.
//!
//! - Tempo is piecewise constant: a step changes the tempo at a tick, and
//!   the frame of every later tick follows from the steps before it
//!   (anchors are kept as fractional frames, so steps do not accumulate
//!   rounding). Linear ramps are not built: a ramp's frame positions need
//!   the integral of the tempo, and nothing here proves that sample-exact
//!   yet; a ramp can be approximated by many small steps.
//! - Tick `t` sounds at frame `round(anchor_frame + (t - anchor_tick) *
//!   frames_per_tick)`; with one segment from 0 that is exactly
//!   `round(t * frames_per_tick)`, the formula a constant-tempo host would
//!   use, so a constant-tempo song keeps every frame it had.
//! - Metre changes sit on bar starts. Bars are numbered from 0 across the
//!   whole map; quantize boundaries are counted from the bar starts.
//!
//! The clock is replaceable: an engine only reads a [`TempoMap`]. The
//! internal clock is the project's map. A shared clock (several players in
//! one session) supplies its own map: [`TempoMap::push_segment`] appends a
//! segment anchored at a frame, which can continue the tick position
//! smoothly at another tempo (drift correction) or jump forward (resync).
//! A clock that corrects drift often would want a cheaper path than
//! replacing the whole map (not built).

/// Ticks per quarter note when nothing else is said (the document's).
pub const DEFAULT_PPQ: u32 = 480;

/// One straight piece of the tempo map: from `frame` (fractional) on, tick
/// `tick + (f - frame) / fpt`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClockSeg {
    pub tick: f64,
    pub frame: f64,
    /// Frames per tick (the tempo).
    pub fpt: f64,
    /// The tempo as given (kept so it reads back exactly).
    pub bpm: f64,
}

/// A metre from bar start `tick` on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeterChange {
    pub tick: u64,
    pub num: u32,
    pub den: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct MeterAt {
    m: MeterChange,
    /// Bars before this metre starts.
    bar0: u64,
}

/// Launch quantization: when a launch or stop takes effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Quantize {
    /// Right away (the host still adds its scheduling margin).
    None,
    Sixteenth,
    Eighth,
    Quarter,
    Half,
    #[default]
    Bar,
    Bars2,
    Bars4,
    Bars8,
}

impl Quantize {
    pub const ALL: [Quantize; 9] = [Quantize::None, Quantize::Sixteenth, Quantize::Eighth, Quantize::Quarter, Quantize::Half, Quantize::Bar, Quantize::Bars2, Quantize::Bars4, Quantize::Bars8];
    /// Note-valued grids: their length in quarter notes / 16.
    fn sixteenths(self) -> Option<u64> {
        match self {
            Quantize::Sixteenth => Some(1),
            Quantize::Eighth => Some(2),
            Quantize::Quarter => Some(4),
            Quantize::Half => Some(8),
            _ => None,
        }
    }
    fn bars(self) -> Option<u64> {
        match self {
            Quantize::Bar => Some(1),
            Quantize::Bars2 => Some(2),
            Quantize::Bars4 => Some(4),
            Quantize::Bars8 => Some(8),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClockError {
    /// A tempo outside 1..=1000 BPM, or not finite.
    Tempo,
    /// A metre that is not n/1, n/2, n/4, n/8 or n/16 with 1 <= n <= 32.
    Meter,
    /// A metre change that is not on a bar start of the metre before it.
    NotOnBar,
    /// A segment that does not move forward in both frames and ticks.
    Backwards,
}

/// Tempo and metre over the whole song (see the module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct TempoMap {
    sample_rate: u32,
    ppq: u32,
    segs: Vec<ClockSeg>,
    meters: Vec<MeterAt>,
}

fn fpt_of(sample_rate: u32, bpm: f64, ppq: u32) -> f64 {
    // The same expression as the host's `Timing::frames_per_tick`.
    sample_rate as f64 * 60.0 / (bpm.max(1.0) * ppq.max(1) as f64)
}

impl TempoMap {
    /// One tempo and one metre for the whole song.
    pub fn constant(sample_rate: u32, ppq: u32, bpm: f64, num: u32, den: u32) -> Self {
        let ppq = ppq.max(4);
        let m = MeterChange { tick: 0, num: num.clamp(1, 32), den: if valid_den(den) { den } else { 4 } };
        TempoMap { sample_rate, ppq, segs: vec![ClockSeg { tick: 0.0, frame: 0.0, fpt: fpt_of(sample_rate, bpm, ppq), bpm }], meters: vec![MeterAt { m, bar0: 0 }] }
    }

    /// A map from its parts, as [`TempoMap::segments`] and
    /// [`TempoMap::meters`] read them (a codec's way back: the engine's
    /// own constructors and edits never need it). Checked as the edits
    /// check: at least one segment and one metre, the first metre at tick
    /// 0, frames and ticks not going backwards, valid tempos and metres,
    /// every metre change on a bar of the one before. The maps these
    /// accessors read give back an equal map.
    pub fn from_parts(sample_rate: u32, ppq: u32, segs: Vec<ClockSeg>, meters: Vec<MeterChange>) -> Result<TempoMap, ClockError> {
        if ppq < 4 || segs.is_empty() || meters.is_empty() || meters[0].tick != 0 {
            return Err(ClockError::Backwards);
        }
        for (i, s) in segs.iter().enumerate() {
            if !s.tick.is_finite() || !s.frame.is_finite() || !s.fpt.is_finite() || s.fpt <= 0.0 {
                return Err(ClockError::Backwards);
            }
            if !s.bpm.is_finite() || !(1.0..=1000.0).contains(&s.bpm) {
                return Err(ClockError::Tempo);
            }
            if i > 0 && (s.tick < segs[i - 1].tick || s.frame < segs[i - 1].frame) {
                return Err(ClockError::Backwards);
            }
        }
        let mut map = TempoMap { sample_rate, ppq, segs, meters: Vec::with_capacity(meters.len()) };
        for (i, m) in meters.iter().enumerate() {
            if !(1..=32).contains(&m.num) || !valid_den(m.den) {
                return Err(ClockError::Meter);
            }
            if i > 0 {
                let prev = meters[i - 1];
                if m.tick <= prev.tick || !(m.tick - prev.tick).is_multiple_of(map.bar_ticks_of(prev)) {
                    return Err(ClockError::NotOnBar);
                }
            }
            map.meters.push(MeterAt { m: *m, bar0: 0 });
        }
        map.recount();
        Ok(map)
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    pub fn ppq(&self) -> u32 {
        self.ppq
    }
    pub fn segments(&self) -> &[ClockSeg] {
        &self.segs
    }
    pub fn meters(&self) -> impl Iterator<Item = MeterChange> + '_ {
        self.meters.iter().map(|m| m.m)
    }

    /// Change the tempo at `tick` (later steps keep their ticks; their
    /// frames move). Replaces a step already at that tick.
    pub fn set_tempo_at(&mut self, tick: u64, bpm: f64) -> Result<(), ClockError> {
        if !bpm.is_finite() || !(1.0..=1000.0).contains(&bpm) {
            return Err(ClockError::Tempo);
        }
        let t = tick as f64;
        let fpt = fpt_of(self.sample_rate, bpm, self.ppq);
        let i = self.segs.partition_point(|s| s.tick < t);
        if i < self.segs.len() && self.segs[i].tick == t {
            self.segs[i].fpt = fpt;
            self.segs[i].bpm = bpm;
        } else {
            self.segs.insert(i, ClockSeg { tick: t, frame: 0.0, fpt, bpm });
        }
        self.reanchor();
        Ok(())
    }

    /// Tempo steps as (tick, BPM), first at tick 0.
    pub fn tempo_steps(&self) -> Vec<(f64, f64)> {
        self.segs.iter().map(|s| (s.tick, s.bpm)).collect()
    }

    /// Recompute every anchor frame from the ticks and tempos (continuous).
    fn reanchor(&mut self) {
        for i in 1..self.segs.len() {
            let p = self.segs[i - 1];
            self.segs[i].frame = p.frame + (self.segs[i].tick - p.tick) * p.fpt;
        }
    }

    /// A metre from bar start `tick` on (replacing one already there).
    pub fn set_meter_at(&mut self, tick: u64, num: u32, den: u32) -> Result<(), ClockError> {
        if !(1..=32).contains(&num) || !valid_den(den) {
            return Err(ClockError::Meter);
        }
        if tick > 0 && self.next_bar_start(tick as f64) != tick {
            return Err(ClockError::NotOnBar);
        }
        let m = MeterChange { tick, num, den };
        let i = self.meters.partition_point(|x| x.m.tick < tick);
        if i < self.meters.len() && self.meters[i].m.tick == tick {
            self.meters[i].m = m;
        } else {
            self.meters.insert(i, MeterAt { m, bar0: 0 });
        }
        // Later changes must still sit on bars: drop those that no longer do.
        let mut k = 1;
        while k < self.meters.len() {
            self.recount();
            let t = self.meters[k].m.tick;
            let prev = self.meters[k - 1];
            if !(t - prev.m.tick).is_multiple_of(self.bar_ticks_of(prev.m)) {
                self.meters.remove(k);
            } else {
                k += 1;
            }
        }
        self.recount();
        Ok(())
    }

    fn recount(&mut self) {
        for i in 1..self.meters.len() {
            let p = self.meters[i - 1];
            let bars = (self.meters[i].m.tick - p.m.tick) / self.bar_ticks_of(p.m);
            self.meters[i].bar0 = p.bar0 + bars;
        }
    }

    /// Append a segment anchored at a frame (an external clock): from
    /// `frame` on, tick `tick` at tempo `bpm`. It must not go back in
    /// frames or ticks; a tick ahead of where the map was is a jump
    /// forward (the ticks in between map to `frame`).
    pub fn push_segment(&mut self, frame: f64, tick: f64, bpm: f64) -> Result<(), ClockError> {
        if !bpm.is_finite() || !(1.0..=1000.0).contains(&bpm) {
            return Err(ClockError::Tempo);
        }
        let last = *self.segs.last().expect("a map has a segment");
        let here = last.tick + (frame - last.frame) / last.fpt;
        if frame <= last.frame || tick < here - 1e-6 {
            return Err(ClockError::Backwards);
        }
        self.segs.push(ClockSeg { tick, frame, fpt: fpt_of(self.sample_rate, bpm, self.ppq), bpm });
        Ok(())
    }

    /// The segment in force at tick `t` (by ticks).
    #[inline]
    fn seg_by_tick(&self, t: f64) -> usize {
        self.segs.partition_point(|s| s.tick <= t).saturating_sub(1)
    }
    #[inline]
    fn seg_by_frame(&self, f: f64) -> usize {
        self.segs.partition_point(|s| s.frame <= f).saturating_sub(1)
    }

    /// The frame tick `t` sounds on.
    #[inline]
    pub fn tick_to_frame(&self, t: f64) -> u64 {
        let i = self.seg_by_tick(t);
        let s = self.segs[i];
        let mut f = s.frame + (t - s.tick) * s.fpt;
        // Ticks skipped by a jump land on the jump's frame.
        if let Some(n) = self.segs.get(i + 1) {
            f = f.min(n.frame);
        }
        f.round().max(0.0) as u64
    }

    /// The frame tick `t` sounds on, signed: a tick before the song start
    /// (a take whose file begins before the song) lands on a negative
    /// frame at the first segment's tempo. For `t >= 0` it is
    /// [`Self::tick_to_frame`].
    #[inline]
    pub fn tick_to_frame_signed(&self, t: f64) -> i64 {
        let i = self.seg_by_tick(t);
        let s = self.segs[i];
        let mut f = s.frame + (t - s.tick) * s.fpt;
        if let Some(n) = self.segs.get(i + 1) {
            f = f.min(n.frame);
        }
        f.round() as i64
    }

    /// The (fractional) tick at song frame `f`.
    #[inline]
    pub fn frame_to_tick(&self, f: u64) -> f64 {
        let s = self.segs[self.seg_by_frame(f as f64)];
        s.tick + (f as f64 - s.frame) / s.fpt
    }

    /// The (fractional) tick at signed song frame `f`: before the song
    /// start the first segment's tempo goes on backwards.
    #[inline]
    pub fn frame_to_tick_signed(&self, f: i64) -> f64 {
        let s = self.segs[self.seg_by_frame(f as f64)];
        s.tick + (f as f64 - s.frame) / s.fpt
    }

    /// The segment in force on whole frame `f`: a segment takes over on
    /// its start frame rounded, the frame the engine splits its blocks at
    /// ([`Self::next_change_frame`]), so a block never starts on a change
    /// and reads the tempo before it.
    #[inline]
    fn seg_on_frame(&self, f: u64) -> usize {
        self.segs.partition_point(|s| s.frame.round() <= f as f64).saturating_sub(1)
    }

    /// Frames per tick in force at frame `f`.
    pub fn fpt_at_frame(&self, f: u64) -> f64 {
        self.segs[self.seg_on_frame(f)].fpt
    }

    /// Tempo in force at frame `f`.
    pub fn bpm_at_frame(&self, f: u64) -> f64 {
        self.segs[self.seg_on_frame(f)].bpm
    }

    /// The first frame after `f` where the tempo or the metre changes (a
    /// segment start or a metre's first bar line, as the frame it rounds
    /// to): the engine starts a new run there.
    pub fn next_change_frame(&self, f: u64) -> Option<u64> {
        let tempo = self.segs.get(self.seg_on_frame(f) + 1).map(|s| s.frame.round() as u64);
        let meter = self.meters.iter().map(|m| self.tick_to_frame(m.m.tick as f64)).find(|&mf| mf > f);
        match (tempo, meter) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// The metre in force on whole frame `f`: a metre takes over on the
    /// frame its first bar line rounds to (as a tempo change does), the
    /// frame [`Self::next_change_frame`] splits blocks at.
    fn meter_on_frame(&self, f: u64) -> MeterAt {
        let i = self.meters.partition_point(|m| self.tick_to_frame(m.m.tick as f64) <= f).saturating_sub(1);
        self.meters[i]
    }

    /// The transport event for song frame `pos` (see
    /// [`echlub_node::TransportInfo`]): tempo and metre in force there and
    /// their segment's anchors, the same for every frame of the segment.
    pub fn transport(&self, pos: u64, playing: bool, jumped_from: u64) -> echlub_node::TransportInfo {
        let s = self.segs[self.seg_on_frame(pos)];
        let m = self.meter_on_frame(pos);
        let q = self.ppq as f64;
        echlub_node::TransportInfo {
            pos,
            playing,
            jumped_from,
            tempo_bpm: s.bpm as f32,
            segment_frame: s.frame,
            segment_beat: s.tick / q,
            frames_per_beat: s.fpt * q,
            bar_anchor_beat: m.m.tick as f64 / q,
            bar_anchor_index: m.bar0 as i64,
            bar_len_beats: self.bar_ticks_of(m.m) as f64 / q,
            meter_num: m.m.num as u16,
            meter_den: m.m.den as u16,
        }
    }

    fn bar_ticks_of(&self, m: MeterChange) -> u64 {
        m.num as u64 * self.beat_ticks_of(m)
    }
    fn beat_ticks_of(&self, m: MeterChange) -> u64 {
        self.ppq as u64 * 4 / m.den as u64
    }

    fn meter_by_tick(&self, t: f64) -> MeterAt {
        let i = self.meters.partition_point(|m| m.m.tick as f64 <= t).saturating_sub(1);
        self.meters[i]
    }

    /// The metre in force at tick `t`.
    pub fn meter_at(&self, t: f64) -> MeterChange {
        self.meter_by_tick(t).m
    }

    /// Ticks in one bar / one beat at tick `t`.
    pub fn bar_ticks_at(&self, t: f64) -> u64 {
        self.bar_ticks_of(self.meter_at(t))
    }
    pub fn beat_ticks_at(&self, t: f64) -> u64 {
        self.beat_ticks_of(self.meter_at(t))
    }

    /// First tick of 0-based bar `bar`.
    pub fn bar_start(&self, bar: u64) -> u64 {
        let i = self.meters.partition_point(|m| m.bar0 <= bar).saturating_sub(1);
        let m = self.meters[i];
        m.m.tick + (bar - m.bar0) * self.bar_ticks_of(m.m)
    }

    /// 0-based bar, 0-based beat in it, and the ticks into that beat.
    pub fn bar_beat(&self, t: f64) -> (u64, u64, f64) {
        let t = t.max(0.0);
        let m = self.meter_by_tick(t);
        let into = t - m.m.tick as f64;
        let bt = self.bar_ticks_of(m.m) as f64;
        let bars = (into / bt).floor();
        let in_bar = into - bars * bt;
        let beat_t = self.beat_ticks_of(m.m) as f64;
        let beat = (in_bar / beat_t).floor();
        (m.bar0 + bars as u64, beat as u64, in_bar - beat * beat_t)
    }

    /// Fractional 0-based bar at tick `t` (for drawing).
    pub fn bar_f(&self, t: f64) -> f64 {
        let m = self.meter_by_tick(t.max(0.0));
        m.bar0 as f64 + (t.max(0.0) - m.m.tick as f64) / self.bar_ticks_of(m.m) as f64
    }

    /// The first bar start at or after `t`.
    pub fn next_bar_start(&self, t: f64) -> u64 {
        let (bar, beat, rest) = self.bar_beat(t);
        if beat == 0 && rest == 0.0 && t.fract() == 0.0 {
            return t as u64;
        }
        self.bar_start(bar + 1)
    }

    /// The first `q` boundary at or after tick `t` (bars counted from the
    /// song start, note grids from the bar they are in). `Quantize::None`
    /// gives `t` rounded up to a whole tick.
    pub fn next_boundary(&self, t: f64, q: Quantize) -> u64 {
        let t = t.max(0.0);
        if let Some(n) = q.bars() {
            let (bar, beat, rest) = self.bar_beat(t);
            let mut b = if beat == 0 && rest == 0.0 && t.fract() == 0.0 { bar } else { bar + 1 };
            b = b.div_ceil(n) * n;
            return self.bar_start(b);
        }
        if let Some(s) = q.sixteenths() {
            let g = self.ppq as u64 * s / 4;
            let m = self.meter_by_tick(t);
            let bar = self.bar_ticks_of(m.m);
            let into = t - m.m.tick as f64;
            let bar_at = m.m.tick + (into / bar as f64).floor() as u64 * bar;
            let k = ((t - bar_at as f64) / g as f64).ceil() as u64;
            let c = bar_at + k * g;
            // A grid step never crosses a bar start (odd metres).
            return c.min(self.next_bar_start(bar_at as f64 + 1.0));
        }
        t.ceil() as u64
    }
}

fn valid_den(d: u32) -> bool {
    matches!(d, 1 | 2 | 4 | 8 | 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 48_000;

    #[test]
    fn a_constant_map_matches_the_old_formula() {
        for bpm in [97.0, 120.0, 133.7] {
            let m = TempoMap::constant(SR, 480, bpm, 4, 4);
            let fpt = fpt_of(SR, bpm, 480);
            for t in [0u64, 1, 479, 480, 1920, 123_457, 10_000_000] {
                assert_eq!(m.tick_to_frame(t as f64), (t as f64 * fpt).round() as u64);
            }
        }
    }

    #[test]
    fn steps_move_later_frames_and_round_trip() {
        let mut m = TempoMap::constant(SR, 480, 120.0, 4, 4);
        m.set_tempo_at(1920, 60.0).unwrap(); // bar 1 at half speed
        m.set_tempo_at(3840, 133.7).unwrap();
        assert_eq!(m.tick_to_frame(1920.0), 96_000);
        assert_eq!(m.tick_to_frame(2400.0), 96_000 + 48_000);
        assert_eq!(m.tick_to_frame(3840.0), 96_000 + 192_000);
        for f in (0..2_000_000u64).step_by(7_919).chain([95_999, 96_000, 96_001, 287_999, 288_000, 288_001]) {
            assert_eq!(m.tick_to_frame(m.frame_to_tick(f)), f, "frame {f}");
        }
        assert_eq!(m.next_change_frame(0), Some(96_000));
        assert_eq!(m.next_change_frame(96_000), Some(288_000));
        assert_eq!(m.bpm_at_frame(100_000), 60.0);
    }

    /// The tempo in force at a frame changes exactly on the frame the
    /// engine splits its blocks at (the change's frame rounded), whatever
    /// the fraction of the exact change frame.
    #[test]
    fn the_tempo_changes_on_the_frame_the_blocks_split_at() {
        let mut m = TempoMap::constant(SR, 960, 97.0, 4, 4);
        let mut below_half = 0;
        for k in 1..40u64 {
            m.set_tempo_at(k * 3_841, if k % 2 == 0 { 97.0 } else { 133.7 + k as f64 }).unwrap();
        }
        let segs = m.segments().to_vec();
        for w in segs.windows(2) {
            let (a, b) = (w[0], w[1]);
            if b.frame.fract() > 0.0 && b.frame.fract() < 0.5 {
                below_half += 1;
            }
            let c = m.next_change_frame(a.frame.round() as u64).expect("a change");
            assert_eq!(c, b.frame.round() as u64);
            assert_eq!(m.bpm_at_frame(c), b.bpm, "at the change, frame {}", b.frame);
            assert_eq!(m.fpt_at_frame(c), b.fpt);
            assert_eq!(m.bpm_at_frame(c - 1), a.bpm, "before the change, frame {}", b.frame);
        }
        assert!(below_half > 5, "changes with a fraction below .5: {below_half}");
    }

    /// A metre change splits the blocks on its first bar line's frame,
    /// rounded as a tempo change's is, and the transport's metre switches
    /// exactly there; tempo and metre changes interleave.
    #[test]
    fn a_metre_change_splits_on_its_rounded_frame() {
        let mut m = TempoMap::constant(SR, 960, 97.0, 4, 4);
        m.set_tempo_at(1_000, 133.7).unwrap();
        let bar = 4 * 960u64;
        m.set_meter_at(3 * bar, 7, 8).unwrap();
        m.set_tempo_at(3 * bar + 5 * 480, 101.0).unwrap();
        let mf = m.tick_to_frame((3 * bar) as f64);
        let exact = m.segments()[1].frame + (3 * bar - 1_000) as f64 * m.segments()[1].fpt;
        assert_eq!(mf, exact.round() as u64);
        assert_ne!(exact.fract(), 0.0, "the bar line falls between frames here");
        let tempo1 = m.segments()[1].frame.round() as u64;
        assert_eq!(m.next_change_frame(0), Some(tempo1));
        assert_eq!(m.next_change_frame(tempo1), Some(mf), "the metre change splits");
        let after = m.next_change_frame(mf).unwrap();
        assert_eq!(after, m.segments()[2].frame.round() as u64);
        let (before, on) = (m.transport(mf - 1, true, u64::MAX), m.transport(mf, true, u64::MAX));
        assert_eq!((before.meter_num, before.meter_den, before.bar_len_beats), (4, 4, 4.0));
        assert_eq!((on.meter_num, on.meter_den, on.bar_len_beats), (7, 8, 3.5));
        assert_eq!((on.bar_anchor_index, on.bar_anchor_beat), (3, 12.0));
        // Inside one segment every frame gives the same anchors.
        for f in [mf, mf + 1, mf + 999, after - 1] {
            let t = m.transport(f, true, u64::MAX);
            assert_eq!((t.segment_frame, t.segment_beat, t.frames_per_beat, t.bar_anchor_beat), (on.segment_frame, on.segment_beat, on.frames_per_beat, on.bar_anchor_beat));
        }
    }

    #[test]
    fn metres_number_bars_and_quantize() {
        let mut m = TempoMap::constant(SR, 480, 120.0, 4, 4);
        m.set_meter_at(1920 * 2, 3, 4).unwrap(); // bars 0-1 in 4/4, then 3/4
        m.set_meter_at(1920 * 2 + 1440 * 2, 7, 8).unwrap();
        assert_eq!(m.set_meter_at(100, 3, 4), Err(ClockError::NotOnBar));
        assert_eq!(m.bar_start(2), 3840);
        assert_eq!(m.bar_start(3), 3840 + 1440);
        assert_eq!(m.bar_start(4), 6720);
        assert_eq!(m.bar_start(5), 6720 + 7 * 240);
        assert_eq!(m.bar_beat(3840.0 + 1440.0 + 480.0 + 10.0), (3, 1, 10.0));
        assert_eq!(m.next_boundary(3841.0, Quantize::Bar), 5280);
        assert_eq!(m.next_boundary(3840.0, Quantize::Bar), 3840);
        assert_eq!(m.next_boundary(1.0, Quantize::Bars4), m.bar_start(4));
        assert_eq!(m.next_boundary(3841.0, Quantize::Quarter), 4320);
        // 7/8: a half-note grid stops at the bar line.
        assert_eq!(m.next_boundary(6720.0 + 961.0, Quantize::Half), m.bar_start(5));
        assert_eq!(m.next_boundary(10.0, Quantize::Sixteenth), 120);
        assert_eq!(m.next_boundary(10.2, Quantize::None), 11);
    }

    #[test]
    fn an_external_clock_can_bend_and_jump_forward_only() {
        let mut m = TempoMap::constant(SR, 480, 120.0, 4, 4);
        // 1 s in (tick 960): tempo 121 smoothly.
        m.push_segment(48_000.0, 960.0, 121.0).unwrap();
        // 2 s in: jump ahead by 100 ticks.
        let here = 960.0 + 48_000.0 / fpt_of(SR, 121.0, 480);
        m.push_segment(96_000.0, here + 100.0, 121.0).unwrap();
        assert_eq!(m.tick_to_frame(here + 50.0), 96_000, "skipped ticks land on the jump");
        assert_eq!(m.tick_to_frame(here + 100.0), 96_000);
        assert!(m.push_segment(90_000.0, 5_000.0, 120.0).is_err());
        assert!(m.push_segment(100_000.0, 10.0, 120.0).is_err());
    }

    /// The signed conversions agree with the unsigned ones from tick 0 on,
    /// across tempo steps, and continue the first tempo backwards before
    /// the song start (a take whose file begins before it).
    #[test]
    fn signed_ticks_and_frames_continue_the_first_tempo_backwards() {
        let mut m = TempoMap::constant(SR, 480, 120.0, 4, 4);
        m.set_tempo_at(1_920, 60.0).unwrap();
        for t in [0.0, 0.4, 479.5, 1_919.0, 1_920.0, 5_000.25] {
            assert_eq!(m.tick_to_frame_signed(t), m.tick_to_frame(t) as i64, "{t}");
        }
        for f in [0u64, 1, 95_999, 96_000, 500_000] {
            assert_eq!(m.frame_to_tick_signed(f as i64), m.frame_to_tick(f), "{f}");
        }
        // 120 BPM, 480 ppq: 50 frames a tick.
        assert_eq!(m.tick_to_frame_signed(-2_304.0), -115_200);
        assert_eq!(m.frame_to_tick_signed(-115_200), -2_304.0);
        for f in [-1i64, -49, -50, -115_200, -230_401] {
            assert_eq!(m.tick_to_frame_signed(m.frame_to_tick_signed(f)), f, "{f}");
        }
    }
}
