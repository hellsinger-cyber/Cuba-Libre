//! Once per second on the existing presentation path. No new GPU queries,
//! timer thread or input history. Worker times and presentation counts are
//! totals since process start. Concurrent worker categories can overlap.
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use super::slow::{self, On};

pub(super) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::dlss_inputs::says("CUBA_V27_TRACE"))
}

#[derive(Default)]
pub(super) struct Series {
    start: Option<(Instant, u64)>,
    last_map: Option<bool>,
    data: Slice,
}

#[derive(Default)]
pub(super) struct Slice {
    elapsed: Duration,
    frames: u32,
    map_frames: u32,
    changes: u32,
    low_draw_frames: u32,
    draws: u64,
    over_50: u32,
    over_100: u32,
    longest: Duration,
    end_map: bool,
}

impl Series {
    pub(super) fn sample(&mut self, now: Instant, took: Duration, drawn: u64, map: bool) -> Option<Slice> {
        let Some((start, previous)) = self.start else {
            self.start = Some((now, drawn));
            self.last_map = Some(map);
            return None;
        };
        let s = &mut self.data;
        s.frames += 1;
        s.map_frames += u32::from(map);
        s.changes += u32::from(self.last_map.replace(map) != Some(map));
        let calls = drawn.saturating_sub(previous);
        s.draws += calls;
        s.low_draw_frames += u32::from(calls < super::frames::WORLD);
        s.over_50 += u32::from(took > Duration::from_millis(50));
        s.over_100 += u32::from(took > Duration::from_millis(100));
        s.longest = s.longest.max(took);
        s.elapsed = now.saturating_duration_since(start);
        s.end_map = map;
        self.start = Some((start, drawn));
        if s.elapsed < Duration::from_secs(1) { return None; }
        self.start = Some((now, drawn));
        Some(std::mem::take(s))
    }
}

impl Slice {
    pub(super) fn report(self) {
        use std::fmt::Write;
        let mut line = String::with_capacity(1152);
        let (shown, generated) = super::frames::output_totals();
        let _ = write!(line, " v27_trace=1 engine={} real={} us={} frames={} over50={} over100={} max_us={} draws={} low_draw={} map_frames={} map_edges={} end_map={} output_real={} output_fg={}",
            super::frames::now(), super::frames::so_far(), self.elapsed.as_micros(), self.frames, self.over_50, self.over_100,
            self.longest.as_micros(), self.draws, self.low_draw_frames, self.map_frames, self.changes, u8::from(self.end_map), shown, generated);
        let t = slow::sums();
        for (name, kind) in [
            ("pso",On::Programs),("texture",On::Textures),("making",On::Making),("mapping",On::Mapping),
            ("heap",On::Heaps),("buffers",On::Buffers),("pages",On::Pages),("lists",On::Lists),
            ("card",On::Card),("screen",On::Screen),("memory",On::Memory),("driver",On::Driver),
            ("compiled",On::Compiled),("stood",On::Stood),("report",On::Report),("targets",On::Targets),("window",On::Window),
        ] {
            let _ = write!(line, " sum_{name}_us={}", t[kind as usize] / 1000);
        }
        super::governor::trace(&mut line);
        if let Some(clock) = super::clock::running() { clock.trace(&mut line); }
        super::files_card::trace(&mut line);
        super::hooks::trace_resources(&mut line);
        tracing::info!("Cuba Libre 2.7{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn v27_trace_pulses_exclude_first_present_keep_map_edges_and_count_long_frames() {
        let mut s = Series::default();
        let t = Instant::now();
        let mut run = |ms, took, draws, map| s.sample(t + Duration::from_millis(ms), Duration::from_millis(took), draws, map);
        assert!(run(0, 0, 900, false).is_none());
        assert!(run(50, 50, 1900, true).is_none());
        assert!(run(150, 100, 1901, true).is_none());
        let p = run(1010, 860, 2901, false).unwrap();
        assert_eq!((p.frames, p.over_50, p.over_100, p.map_frames, p.changes), (3, 2, 1, 2, 2));
        assert_eq!((p.draws, p.low_draw_frames, p.longest.as_millis()), (2001, 1, 860));
        assert!(run(2009, 999, 3001, false).is_none());
        let p = run(2010, 1, 4101, false).unwrap();
        assert_eq!((p.frames, p.over_50, p.over_100, p.map_frames, p.changes, p.draws), (2,1,1,0,0,1200));
    }
}
