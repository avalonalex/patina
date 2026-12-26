//! What each collection cost and why it ran (#648, `PRD/GC_PRD.md` §15):
//! the reason and phase times of every collection, the pause and MMU
//! figures `(gc-stats)` reports, [K16]'s two high-water marks with their
//! sites, the time from a collection being posted to the safe point that
//! runs it, and the `PATINA_GC_LOG` CSV.
//!
//! None of it changes what a collection does. The allocation path gains
//! nothing: the posting time is read where the pending flag first rises,
//! once per collection cycle, and K16's counts are differences of the byte
//! counter #606 added, taken at a deferral window's two ends.
//!
//! [K16]: https://github.com/avalonalex/patina/blob/main/PRD/GC_PRD.md#k16

use std::collections::VecDeque;
use std::panic::Location;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The process's time origin, for the log's monotonic start times: when
/// its first heap was made.
pub(crate) fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

/// Why a collection ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectReason {
    /// The adaptive byte trigger (#606).
    Bytes,
    /// The poll count of `PATINA_GC_STRESS` (allocations until 5e.4, #1057),
    /// or a census build's nursery.
    Stress,
    /// `PATINA_GC_ZEAL=entry`: a collection at every safe point.
    Zeal,
    /// Descriptor pressure (#607).
    Descriptors,
    /// The heap grew near its limit before the byte trigger (5e.7, #1057;
    /// `heap/limit.rs`).
    Limit,
    /// A collection a call asked for where collection was deferred, which
    /// waited for the next safe point that may collect (`Heap::defer_collection`).
    Posted,
    /// At the call that asked for it: `(gc)`, or an open that ran out of
    /// descriptors (`Step::Collect`, #639), or a library read that did
    /// (`collect_for_loader`, #783).
    Call,
    /// A program about to wait (5e.6, #1057; `heap/idle.rs`).
    Idle,
}

impl CollectReason {
    /// The name the log and `(gc-stats)` use.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bytes => "bytes",
            Self::Stress => "stress",
            Self::Zeal => "zeal",
            Self::Descriptors => "descriptors",
            Self::Limit => "limit",
            Self::Posted => "posted",
            Self::Call => "call",
            Self::Idle => "idle",
        }
    }
}

// `PhaseTimes` moved to `patina-gc` with `GcStats`, which holds it (5a.3,
// #1053); its path here is kept.
pub use patina_gc::stats::{PauseWork, PhaseTimes};

/// The most a posted collection may wait, in bytes allocated since the post,
/// before a return on the VM runs it, which is otherwise no poll site
/// (#1205, `docs/GC_DESIGN.md` §7): K16's line for a small heap. Collecting
/// on every return would trace a deep stack again at each threshold.
pub const WAIT_BOUND: usize = 64 << 20;

/// One collection, as the log writes it.
#[derive(Debug, Clone)]
pub(crate) struct CollectionRecord {
    /// When it started, since [`epoch`].
    pub start: Duration,
    pub reason: CollectReason,
    pub phases: PhaseTimes,
    /// The heap's collection count after it: 1 for the first.
    pub number: u64,
    /// Bytes charged since the collection before.
    pub allocated: u64,
    /// L after it, and the bytes of the dead objects it freed; external
    /// bytes given back, the frame account's among them, are not in it.
    pub live: usize,
    pub freed: u64,
    /// The external bytes the holders have charged, the figure L was set
    /// from. Without the frame account's, which L holds from the marking's
    /// count and `Heap::external_bytes` adds (5c.11, #1055).
    pub external: usize,
    /// The objects it found live, of every kind.
    pub live_objects: usize,
    /// What it did in its pause (5e.5, #1057).
    pub work: PauseWork,
    /// From the collection being posted to its start, in bytes and in time;
    /// zero for one that ran at its call.
    pub wait_bytes: u64,
    pub wait: Duration,
}

/// The windows of the minimum mutator utilisation, in milliseconds.
pub const MMU_WINDOWS_MS: [u64; 7] = [1, 2, 5, 10, 20, 50, 100];

/// The minimum mutator utilisation (Cheng and Blelloch): for each window
/// length, the smallest fraction of any window of that length left to the
/// program, over every non-mutator interval so far (Larceny's
/// `gc_mmu_log.c`).
///
/// The worst window of a length either ends where an interval ends or
/// starts where one starts, so those are the only ones evaluated: a window
/// ending at an interval's end when that interval is recorded, and a window
/// starting at an interval's start once time has passed its far end, at a
/// later interval. The intervals a pending window still needs are kept in a
/// ring, which a window's length bounds, each with the time of all before
/// it: a window is two searches of the ring and no walk, which at 2,500
/// collections in 0.7 s, two intervals each, was a fifth of the program's
/// instructions (`io-string`; 5e.5, #1057).
#[derive(Debug, Clone)]
pub struct Mmu {
    /// In order, no two overlapping.
    intervals: VecDeque<Interval>,
    /// Per window: the starts not yet evaluated, oldest first.
    pending_starts: [VecDeque<Duration>; MMU_WINDOWS_MS.len()],
    /// Per window: the smallest utilisation seen, 1.0 before any interval.
    minimum: [f64; MMU_WINDOWS_MS.len()],
}

/// An interval of a [`Mmu`]'s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Interval {
    start: Duration,
    end: Duration,
    /// The time of every interval before this one.
    before: Duration,
}

impl Default for Mmu {
    fn default() -> Self {
        Self {
            intervals: VecDeque::new(),
            pending_starts: Default::default(),
            minimum: [1.0; MMU_WINDOWS_MS.len()],
        }
    }
}

impl Mmu {
    /// Record a non-mutator interval, `[start, end]`, later than every one
    /// recorded: what of it an earlier one covers is not counted again.
    pub fn record(&mut self, start: Duration, end: Duration) {
        let (past, before) = (self.intervals.back()).map_or_else(Default::default, |last| {
            (last.end, last.before + (last.end - last.start))
        });
        let start = start.max(past);
        let end = end.max(start);
        self.intervals.push_back(Interval { start, end, before });
        for (slot, &ms) in MMU_WINDOWS_MS.iter().enumerate() {
            let window = Duration::from_millis(ms);
            // The window ending here, once there has been a whole window
            // of time before it: an earlier one would start before the
            // process did, and is left to the windows starting at starts.
            if end >= window {
                let utilisation = self.utilisation(end - window, window);
                self.note(slot, utilisation);
            }
            // Windows starting at earlier intervals' starts, now wholly past.
            while let Some(&from) = self.pending_starts[slot].front() {
                if from + window > end {
                    break;
                }
                self.pending_starts[slot].pop_front();
                let utilisation = self.utilisation(from, window);
                self.note(slot, utilisation);
            }
            self.pending_starts[slot].push_back(start);
        }
        // What no window can reach any more: an interval ending before the
        // oldest pending start, less the longest window.
        let longest = Duration::from_millis(MMU_WINDOWS_MS[MMU_WINDOWS_MS.len() - 1]);
        let horizon = self
            .pending_starts
            .iter()
            .filter_map(|starts| starts.front().copied())
            .min()
            .unwrap_or(end)
            .min(end.saturating_sub(longest));
        while self
            .intervals
            .front()
            .is_some_and(|interval| interval.end < horizon)
        {
            self.intervals.pop_front();
        }
    }

    fn note(&mut self, slot: usize, utilisation: f64) {
        if utilisation < self.minimum[slot] {
            self.minimum[slot] = utilisation;
        }
    }

    /// The fraction of `[from, from + window]` outside every interval.
    fn utilisation(&self, from: Duration, window: Duration) -> f64 {
        let busy = self.busy_before(from + window) - self.busy_before(from);
        1.0 - busy.as_secs_f64() / window.as_secs_f64()
    }

    /// The time of every interval before `time`, of one that holds it what
    /// comes before. The intervals no longer in the ring ended before any
    /// `time` asked for.
    fn busy_before(&self, time: Duration) -> Duration {
        let begun = (self.intervals).partition_point(|interval| interval.start < time);
        match begun.checked_sub(1) {
            Some(last) => {
                let last = self.intervals[last];
                last.before + (last.end.min(time) - last.start)
            }
            None => (self.intervals.front()).map_or(Duration::ZERO, |first| first.before),
        }
    }

    /// The interval recorded last.
    #[cfg(test)]
    pub fn last(&self) -> Option<(Duration, Duration)> {
        self.intervals.back().map(|last| (last.start, last.end))
    }

    /// How many intervals the ring holds.
    #[cfg(test)]
    pub fn intervals(&self) -> usize {
        self.intervals.len()
    }

    /// The MMU at a window of `ms` milliseconds, one of
    /// [`MMU_WINDOWS_MS`]: 1.0 before any interval. A window starting at
    /// the latest intervals' starts counts once a later interval passes its
    /// far end.
    pub fn at(&self, ms: u64) -> Option<f64> {
        let slot = MMU_WINDOWS_MS.iter().position(|&w| w == ms)?;
        Some(self.minimum[slot].max(0.0))
    }
}

/// A high-water mark with the site that set it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HighWater {
    pub bytes: u64,
    pub site: Option<&'static Location<'static>>,
}

impl HighWater {
    fn note(&mut self, bytes: u64, site: Option<&'static Location<'static>>) {
        if bytes > self.bytes {
            self.bytes = bytes;
            self.site = site;
        }
    }
}

/// A heap's record of its collections and its deferral windows.
#[derive(Debug, Default)]
pub(crate) struct Telemetry {
    pub last_pause: Duration,
    pub last_work: PauseWork,
    pub pause_max: Duration,
    pub pause_total: Duration,
    pub mmu: Mmu,
    /// K16: the most bytes allocated between a collection being posted and
    /// the safe point that ran it, with the deferral window that held it.
    pub wait: HighWater,
    /// The longest time from a collection being posted to its start (C12).
    pub wait_time_max: Duration,
    /// K16: the most bytes allocated inside one deferral window — while a
    /// guard other than the running loop's own was alive — with the guard
    /// that opened it.
    pub deferral: HighWater,
    /// The deferral window open now: the bytes allocated when it opened,
    /// and the guard that opened it.
    pub window: Option<(u64, &'static Location<'static>)>,
    /// A collection whose backend has not yet reported its work after it
    /// (`GcController::finish_collection`).
    pub unfinished: Option<CollectionRecord>,
    /// This heap's number in the log.
    pub heap_id: u64,
}

impl Telemetry {
    pub fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_HEAP: AtomicU64 = AtomicU64::new(1);
        // The log's times count from the first heap the process makes.
        epoch();
        Self {
            heap_id: NEXT_HEAP.fetch_add(1, Ordering::Relaxed),
            ..Self::default()
        }
    }

    /// A deferral window opened, with `allocated` bytes charged so far.
    pub fn open_window(&mut self, allocated: u64, site: &'static Location<'static>) {
        self.window = Some((allocated, site));
    }

    /// The window open closed, with `allocated` bytes charged so far.
    pub fn close_window(&mut self, allocated: u64) {
        if let Some((opened, site)) = self.window.take() {
            self.deferral
                .note(allocated.saturating_sub(opened), Some(site));
        }
    }

    /// Note a collection's wait for its safe point.
    pub fn note_wait(
        &mut self,
        bytes: u64,
        time: Duration,
        site: Option<&'static Location<'static>>,
    ) {
        self.wait.note(bytes, site);
        self.wait_time_max = self.wait_time_max.max(time);
    }

    /// A collection's pause is complete: count it, and log it.
    pub fn finish(&mut self, record: CollectionRecord) {
        let pause = record.phases.total();
        self.last_pause = pause;
        self.last_work = record.work;
        self.pause_max = self.pause_max.max(pause);
        self.pause_total += pause;
        self.mmu.record(record.start, record.start + pause);
        gc_log::write(self.heap_id, &record);
    }
}

/// `PATINA_GC_LOG=<path>`: one CSV line per collection, for every heap in
/// the process. The header names the columns; `docs/TEST_ORGANIZATION.md`
/// documents them. The file is opened once, at the first collection, and
/// each line is written whole under a lock, so heaps on other threads
/// interleave by line.
mod gc_log {
    use super::CollectionRecord;
    use std::io::Write;
    use std::sync::{Mutex, OnceLock};

    pub(super) const HEADER: &str = "heap,number,start_us,reason,pause_us,roots_us,mark_us,\
        weak_us,sweep_us,after_us,wait_us,wait_bytes,allocated_bytes,live_bytes,\
        freed_bytes,external_bytes,live_objects,marked_bytes,root_words,pause_blocks";

    fn log() -> Option<&'static Mutex<std::fs::File>> {
        static LOG: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();
        LOG.get_or_init(|| {
            let path = std::env::var("PATINA_GC_LOG")
                .ok()
                .filter(|v| !v.is_empty() && v != "0")?;
            match std::fs::File::create(&path) {
                Ok(mut file) => {
                    // A diagnostic: a failed write loses lines, which only
                    // a reader of the log notices.
                    let _ = writeln!(file, "{HEADER}");
                    Some(Mutex::new(file))
                }
                Err(e) => {
                    eprintln!("patina: PATINA_GC_LOG={path}: {e}");
                    None
                }
            }
        })
        .as_ref()
    }

    pub(super) fn line(heap: u64, r: &CollectionRecord) -> String {
        let us = |d: std::time::Duration| d.as_micros();
        let p = &r.phases;
        format!(
            "{heap},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            r.number,
            us(r.start),
            r.reason.as_str(),
            us(p.total()),
            us(p.roots),
            us(p.mark),
            us(p.weak),
            us(p.sweep),
            us(p.after),
            us(r.wait),
            r.wait_bytes,
            r.allocated,
            r.live,
            r.freed,
            r.external,
            r.live_objects,
            r.work.marked_bytes,
            r.work.root_words,
            r.work.blocks,
        )
    }

    pub(super) fn write(heap: u64, record: &CollectionRecord) {
        if let Some(log) = log() {
            let line = line(heap, record);
            let mut file = log.lock().unwrap_or_else(|e| e.into_inner());
            let _ = writeln!(file, "{line}");
        }
    }
}

/// The process's resident size in bytes: its physical footprint on macOS,
/// its resident set on Linux. `None` where neither can be read.
pub fn resident_bytes() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
        // SAFETY: `proc_pid_rusage` fills a `rusage_info_v2` for the flavor
        // `RUSAGE_INFO_V2`, through the pointer it is given.
        let rc = unsafe {
            libc::proc_pid_rusage(
                std::process::id() as libc::c_int,
                libc::RUSAGE_INFO_V2,
                info.as_mut_ptr().cast::<libc::rusage_info_t>(),
            )
        };
        if rc != 0 {
            return None;
        }
        // SAFETY: filled by the successful call above.
        Some(unsafe { info.assume_init() }.ri_phys_footprint)
    }
    #[cfg(target_os = "linux")]
    {
        let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
        let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
        // SAFETY: `sysconf` reads a configuration value.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        u64::try_from(page).ok().map(|page| pages * page)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

/// The CPU time the process has used, user and system, in microseconds.
/// `None` where it cannot be read.
pub fn cpu_micros() -> Option<u64> {
    #[cfg(unix)]
    {
        let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
        // SAFETY: `getrusage` fills a `rusage` through the pointer.
        if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
            return None;
        }
        // SAFETY: filled by the successful call above.
        let usage = unsafe { usage.assume_init() };
        let micros = |t: libc::timeval| {
            u64::try_from(t.tv_sec).unwrap_or(0) * 1_000_000 + u64::try_from(t.tv_usec).unwrap_or(0)
        };
        Some(micros(usage.ru_utime) + micros(usage.ru_stime))
    }
    #[cfg(not(unix))]
    {
        None
    }
}

impl super::Heap {
    /// The first [`NoGcScope`](crate::NoGcScope) opened, at `site`: a
    /// nested entry's or a holder's.
    pub(super) fn open_deferral_window(&self, site: &'static Location<'static>) {
        let allocated = self.bytes_allocated();
        (self.telemetry).with_mut(|telemetry| telemetry.open_window(allocated, site));
        let counts = &self.account.shared;
        counts.open_window.set(Some(site));
        // A collection already pending waits on this window now.
        if counts.mutator.gc_posted() && counts.wait_site.get().is_none() {
            counts.wait_site.set(Some(site));
        }
    }

    /// The last `NoGcScope` closed.
    pub(super) fn close_deferral_window(&self) {
        let allocated = self.bytes_allocated();
        (self.telemetry).with_mut(|telemetry| telemetry.close_window(allocated));
        self.account.shared.open_window.set(None);
    }

    /// Whether the collection posted has waited past [`WAIT_BOUND`], or the
    /// heap is into the reserve of its limit (5e.9), so that a VM return
    /// runs it (#1205). The first is read from what the refills have
    /// charged, which runs ahead of the bytes allocated by the room the
    /// buffers have: true that much early, never late.
    pub fn collection_overdue(&self) -> bool {
        let counts = &self.account.shared;
        counts.posted.get().is_some_and(|(at, _)| {
            counts.since_gc.get().saturating_sub(at) >= WAIT_BOUND || self.near_limit()
        })
    }

    /// A collection starts at `now`: how long it waited since it was
    /// posted, in bytes and in time, noted in K16's first high-water mark
    /// and the time to safepoint. Zero for one nothing posted, which runs
    /// at the call that asked for it.
    pub(crate) fn take_collection_wait(&self, now: Instant) -> (u64, Duration) {
        let counts = &self.account.shared;
        let site = counts.wait_site.take();
        let Some((since_gc, posted_at)) = counts.posted.take() else {
            return (0, Duration::ZERO);
        };
        let bytes = self.bytes_since_gc().saturating_sub(since_gc) as u64;
        let time = now.saturating_duration_since(posted_at);
        (self.telemetry).with_mut(|telemetry| telemetry.note_wait(bytes, time, site));
        (bytes, time)
    }

    /// A collection's record, which the backend completes with
    /// [`GcController::finish_collection`](crate::GcController::finish_collection).
    /// One it never completed is counted now, without its backend's part,
    /// its L as the sweep set it.
    pub(crate) fn record_collection(&self, record: CollectionRecord) {
        self.close_unfinished_record();
        (self.telemetry).with_mut(|telemetry| telemetry.unfinished = Some(record));
    }

    /// Count a collection whose backend never completed its record, without
    /// the backend's part and with its L as the sweep set it: when the next
    /// collection's record takes its place, and at a teardown, whose sweep
    /// records nothing.
    pub(crate) fn close_unfinished_record(&self) {
        self.telemetry.with_mut(|telemetry| {
            if let Some(unfinished) = telemetry.unfinished.take() {
                telemetry.finish(unfinished);
            }
        });
    }

    /// The drain after the collection just run took `time` (#785): part of
    /// its `after`, to which [`Heap::finish_record`] adds the backend's.
    pub(crate) fn note_finalized(&self, time: Duration) {
        self.telemetry.with_mut(|telemetry| {
            if let Some(record) = telemetry.unfinished.as_mut() {
                record.phases.after += time;
            }
        });
    }

    /// The backend has done its work after the collection just run, which
    /// took `after` (the VM's code release; zero on the tree-walker): count
    /// the collection's pause, its finalizers' time included (#785), and log
    /// it (#648). Crate-private: a backend finishes a collection through
    /// [`GcController::finish_collection`](crate::GcController::finish_collection),
    /// which settles the account first ([`Heap::settle_live_bytes`]), so
    /// that none completes a record whose L its own work has made stale.
    pub(crate) fn finish_record(&self, after: Duration) {
        self.telemetry.with_mut(|telemetry| {
            if let Some(mut record) = telemetry.unfinished.take() {
                record.phases.after += after;
                telemetry.finish(record);
            }
        });
    }

    /// The last collection's pause, the work after it included: the drain's
    /// and the backend's (#785).
    pub fn last_pause(&self) -> Duration {
        self.telemetry.with(|telemetry| telemetry.last_pause)
    }

    /// What the last collection did in its pause (5e.5, #1057).
    pub fn last_work(&self) -> PauseWork {
        self.telemetry.with(|telemetry| telemetry.last_work)
    }

    /// The longest pause so far.
    pub fn pause_max(&self) -> Duration {
        self.telemetry.with(|telemetry| telemetry.pause_max)
    }

    /// Every pause so far.
    pub fn pause_total(&self) -> Duration {
        self.telemetry.with(|telemetry| telemetry.pause_total)
    }

    /// The minimum mutator utilisation at a window of `ms` milliseconds,
    /// one of [`MMU_WINDOWS_MS`].
    pub fn mmu(&self, ms: u64) -> Option<f64> {
        self.telemetry.with(|telemetry| telemetry.mmu.at(ms))
    }

    /// K16's first high-water mark: the most bytes allocated between a
    /// collection being posted and the safe point that ran it, and the
    /// deferral window that held it, if one did.
    pub fn wait_high_water(&self) -> HighWater {
        self.telemetry.with(|telemetry| telemetry.wait)
    }

    /// The longest time from a collection being posted to its start.
    pub fn wait_time_max(&self) -> Duration {
        self.telemetry.with(|telemetry| telemetry.wait_time_max)
    }

    /// K16's second high-water mark: the most bytes allocated inside one
    /// deferral window, and the guard that opened it.
    pub fn deferral_high_water(&self) -> HighWater {
        self.telemetry.with(|telemetry| telemetry.deferral)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// The MMU of a timeline worked by hand: pauses of 2 ms at 10, 20 and
    /// 30 ms, and one of 6 ms at 100 ms.
    #[test]
    fn mmu_follows_the_definition() {
        let mut mmu = Mmu::default();
        assert_eq!(mmu.at(10), Some(1.0));
        for (start, length) in [(10, 2), (20, 2), (30, 2), (100, 6), (300, 1)] {
            mmu.record(ms(start), ms(start + length));
        }
        // A window no longer than a pause can lie inside the 6 ms one.
        assert_eq!(mmu.at(1), Some(0.0));
        assert_eq!(mmu.at(5), Some(0.0));
        // 10 ms: at worst 6 ms of the 100 ms pause and none of the others.
        assert!((mmu.at(10).unwrap() - 0.4).abs() < 1e-9, "{:?}", mmu.at(10));
        // 20 ms: [100, 120] holds 6 ms, and [10, 30] or [12, 32] 4 ms.
        assert!((mmu.at(20).unwrap() - 0.7).abs() < 1e-9, "{:?}", mmu.at(20));
        // 50 ms: [10, 60] holds all three short pauses, 6 ms; [100, 150]
        // holds 6 ms as well.
        assert!(
            (mmu.at(50).unwrap() - 0.88).abs() < 1e-9,
            "{:?}",
            mmu.at(50)
        );
        // 100 ms: [10, 110] holds 2 + 2 + 2 + 6 = 12 ms.
        assert!(
            (mmu.at(100).unwrap() - 0.88).abs() < 1e-9,
            "{:?}",
            mmu.at(100)
        );
        assert_eq!(mmu.at(3), None);
    }

    /// Against the definition, interval by interval, on a timeline with
    /// intervals of no length, ones that touch and ones that overlap.
    #[test]
    fn the_mmu_is_the_least_of_every_window_s() {
        let mut mmu = Mmu::default();
        let mut all: Vec<(Duration, Duration)> = Vec::new();
        let (mut at, mut seed) = (0u64, 1u64);
        let mut next = |below: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 33) % below
        };
        // Times in quarters of a millisecond, on which every window's ends
        // fall too.
        let quarters = |n: u64| Duration::from_micros(250 * n);
        let defined = |all: &[(Duration, Duration)], from: Duration, window: Duration| {
            let busy = |&(start, end): &(Duration, Duration)| {
                end.min(from + window).saturating_sub(start.max(from))
            };
            let busy: Duration = all.iter().map(busy).sum();
            1.0 - busy.as_secs_f64() / window.as_secs_f64()
        };
        for _ in 0..400 {
            let start = at + next(4) * next(20);
            let end = start + next(3) * next(12);
            // One in four begins before the last ended.
            let early = start.saturating_sub(if next(4) == 0 { 2 } else { 0 });
            mmu.record(quarters(early), quarters(end));
            all.push((quarters(early.max(at)), quarters(end)));
            at = end.max(early.max(at));
            // The ring still answers for the windows that end now.
            for window in MMU_WINDOWS_MS.map(ms) {
                if let Some(from) = quarters(at).checked_sub(window) {
                    let read = mmu.utilisation(from, window);
                    assert!((read - defined(&all, from, window)).abs() < 1e-9);
                }
            }
        }
        for window_ms in MMU_WINDOWS_MS {
            let window = ms(window_ms);
            let least = (0..at)
                .map(quarters)
                .take_while(|&from| from + window <= quarters(at))
                .map(|from| defined(&all, from, window))
                .fold(1.0, f64::min);
            let read = mmu.at(window_ms).unwrap();
            assert!(
                (read - least).abs() < 1e-9,
                "{window_ms} ms: {read}, {least}"
            );
            assert!(least < 1.0 && (window_ms < 20 || least > 0.0));
        }
        assert!(mmu.intervals() < 400, "the ring let some go");
    }

    /// The ring keeps no more than its windows can reach.
    #[test]
    fn the_mmu_ring_is_bounded_by_its_longest_window() {
        let mut mmu = Mmu::default();
        for i in 0..10_000u64 {
            mmu.record(ms(i * 10), ms(i * 10 + 1));
        }
        assert!(mmu.intervals.len() <= 25, "{}", mmu.intervals.len());
        assert!((mmu.at(10).unwrap() - 0.9).abs() < 1e-9);
    }

    #[test]
    fn the_log_line_has_a_field_for_every_column() {
        let record = CollectionRecord {
            start: ms(5),
            reason: CollectReason::Bytes,
            phases: PhaseTimes {
                roots: ms(1),
                mark: ms(2),
                weak: ms(3),
                sweep: ms(4),
                after: ms(5),
            },
            number: 1,
            allocated: 100,
            live: 50,
            freed: 40,
            external: 10,
            live_objects: 0,
            work: PauseWork {
                marked_bytes: 48,
                root_words: 6,
                blocks: 2,
            },
            wait_bytes: 7,
            wait: ms(1),
        };
        let line = gc_log::line(3, &record);
        assert_eq!(
            line.split(',').count(),
            gc_log::HEADER.split(',').count(),
            "{line}"
        );
        assert!(line.starts_with("3,1,5000,bytes,15000,1000,2000,3000,4000,5000,1000,7,"));
    }

    #[test]
    fn the_process_reports_its_resident_size_and_cpu_time() {
        if cfg!(any(target_os = "macos", target_os = "linux")) {
            assert!(resident_bytes().is_some_and(|b| b > 0));
            assert!(cpu_micros().is_some());
        }
    }
}
