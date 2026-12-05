//! The full journal on the disk — **stage E125, task T-125-3** (решения 208.262 (2), 208.265,
//! ТЗ Э125 п. 6–9).
//!
//! # What it is
//!
//! The ring of the parent module stays exactly what it was: twenty-four kilobytes in the image, a
//! write path with no allocation, no lock and no input-output, callable from every thread. What is
//! new is that, **when «Вести журнал» (`[diagnostics] log_enabled`) is on** — off by default — the
//! UI thread carries the entries the ring has gathered since it last looked into
//! `%APPDATA%\Lang_Switcher\diag.log`, one line each, with the date and time of the machine in
//! front:
//!
//! ```text
//! 2026-12-04 16:41:38.123  selection   press: copied, pasted, clipboard restored      0x00000000  41 ms
//! ```
//!
//! — every [`FLUSH_INTERVAL_MS`], and only when the ring holds something new (an idle program
//! touches no disk); at once and synced (`FlushFileBuffers`) when the machine goes to sleep or
//! hibernates, when the program leaves and in the handler of a crash. Off — this module writes
//! nothing at all, and its files do not exist (the guard of the stage); what is kept always is
//! the black box (`blackbox.rs`).
//!
//! # How much — two parts, a week
//!
//! Two files of at most [`PART_BYTES`]: the current one and the one before it
//! ([`PREVIOUS_FILE_NAME`]). When an append would take the current one over its size, the one
//! before goes, the current one becomes it, and a new one starts — so the journal never holds
//! more than [`LIMIT_BYTES`] (512 KB). Lines older than [`KEEP_DAYS`] days leave both at the start
//! and once a day ([`TRIM_EVERY_MS`]).
//!
//! Between the ring and the file stands the guard against a loop ([`super::limit`]): the fold, the
//! rate of an operation and the storm. The limit of the two parts does not rely on it.
//!
//! # What a line may say — SEC-01, SEC-07, NFR-12
//!
//! The four things an entry of the ring says (time, group, operation, code), the milliseconds
//! `diag` measured itself ([`super::Span`]) and what the guard adds: «×N» and the moment of the
//! last of a run, how many lines the rate held back. Lines this module writes itself — the start
//! of a session, its end, the abnormal end of the previous run, a storm — carry the version of the
//! program, the build of Windows, names of operations and numbers. Nothing typed, no key code, no
//! name of a window or a program.
//!
//! # Threads — section 6.1
//!
//! Everything here that touches a file runs on the **UI thread**, with one named exception: the
//! trace of a crash ([`crash_line`]), written from inside the handler of the crash on whichever
//! thread crashed, because the process is ending anyway (the note to section 6.1 in SPEC).

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::FILETIME;
use windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;

use super::limit::{Limiter, Out};
use super::{Event, LOG_FILE_NAME, Millis};

/// Records older than this many days leave the files — решение 208.264 (2), 208.265.
pub const KEEP_DAYS: i64 = 7;

/// One day in milliseconds.
pub const DAY_MS: i64 = 86_400_000;

/// The most one part of the journal holds — решение 208.265: «2 × 256 КБ».
pub const PART_BYTES: usize = 256 * 1024;

/// The most the journal holds, both parts together.
pub const LIMIT_BYTES: usize = 2 * PART_BYTES;

/// The part before the current one.
pub const PREVIOUS_FILE_NAME: &str = "diag.old.log";

/// How often the UI thread looks for new entries — «раз в 30–60 с при новых записях».
pub const FLUSH_INTERVAL_MS: u32 = 30_000;

/// How often the files are cut for age while the program runs — once a day.
pub const TRIM_EVERY_MS: i64 = DAY_MS;

/// The timer of [`FLUSH_INTERVAL_MS`] on the UI window — distinct from every timer of that window
/// (`watchdog` 1–3, `app::LATE_VERDICT_TIMER_ID` 4, `flags` 5, `own_field` 40, the black box 51).
pub const TIMER_ID: usize = 50;

/// The shortest gap between two flushes a power message may cause — a forged
/// `WM_POWERBROADCAST` (SEC-05) must not turn into a write per message.
pub const SUSPEND_FLUSH_GAP_MS: i64 = 5_000;

// ---------------------------------------------------------------------------------------
// The clock of the machine
// ---------------------------------------------------------------------------------------

/// A moment by the calendar of this machine: milliseconds since 1970-01-01 00:00:00 **local**.
///
/// Local and not UTC because the person reading the file lives by the clock of the machine, and
/// the dump of the ring (`journal.taken_at`) already speaks local time. A public field, because a
/// test of the week has to put the clock wherever it likes (ТЗ Э125, T-125-3: «часы подменяются в
/// тесте»); nothing of it reaches the ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LocalMs(pub i64);

/// Between 1601-01-01 and 1970-01-01, in units of a hundred nanoseconds.
const FILETIME_UNIX_100NS: u64 = 116_444_736_000_000_000;

/// The moment now, by the calendar of this machine. `None` when a clock refused (NFR-13: the
/// caller writes nothing rather than a wrong date). Allocates nothing — the handler of a crash
/// calls it.
pub fn local_now() -> Option<LocalMs> {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    let utc = u64::try_from(since.as_nanos() / 100)
        .ok()?
        .checked_add(FILETIME_UNIX_100NS)?;
    let utc = FILETIME {
        dwLowDateTime: utc as u32,
        dwHighDateTime: (utc >> 32) as u32,
    };
    let mut local = FILETIME::default();

    // SAFETY: both pointers are locals of this frame and live for the call; the call reads the
    // first and writes the second and keeps neither.
    unsafe { FileTimeToLocalFileTime(&utc, &mut local) }.ok()?;

    let local = (u64::from(local.dwHighDateTime) << 32) | u64::from(local.dwLowDateTime);
    let ms =
        i64::try_from(local / 10_000).ok()? - i64::try_from(FILETIME_UNIX_100NS / 10_000).ok()?;

    Some(LocalMs(ms))
}

/// Days since 1970-01-01 of a civil date — the algorithm of H. Hinnant, «chrono-compatible
/// low-level date algorithms».
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let month = i64::from(month);
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;

    era * 146_097 + doe - 719_468
}

/// The civil date of a day number — the inverse of [`days_from_civil`].
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);

    (year, month, day)
}

/// `YYYY-MM-DD HH:MM:SS.mmm` of a moment, displayed without allocation — the black box writes it
/// from the handler of a crash.
#[derive(Clone, Copy, Debug)]
pub struct Stamp(pub LocalMs);

impl fmt::Display for Stamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let days = self.0.0.div_euclid(DAY_MS);
        let in_day = self.0.0.rem_euclid(DAY_MS);
        let (year, month, day) = civil_from_days(days);

        write!(
            f,
            "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}.{:03}",
            in_day / 3_600_000,
            in_day / 60_000 % 60,
            in_day / 1000 % 60,
            in_day % 1000
        )
    }
}

/// `YYYY-MM-DD HH:MM:SS.mmm` — the head of every line.
pub fn stamp_text(at: LocalMs) -> String {
    Stamp(at).to_string()
}

/// The moment at the head of a line, or `None` when the line has none.
pub fn parse_stamp(line: &str) -> Option<LocalMs> {
    let head = line.get(..23)?;
    let bytes = head.as_bytes();
    let separators = [
        (4, b'-'),
        (7, b'-'),
        (10, b' '),
        (13, b':'),
        (16, b':'),
        (19, b'.'),
    ];

    if separators.iter().any(|&(at, byte)| bytes[at] != byte) {
        return None;
    }

    let number = |range: std::ops::Range<usize>| -> Option<i64> {
        let text = head.get(range)?;
        if text.bytes().all(|b| b.is_ascii_digit()) {
            text.parse().ok()
        } else {
            None
        }
    };

    let year = number(0..4)?;
    let month = u32::try_from(number(5..7)?)
        .ok()
        .filter(|m| (1..=12).contains(m))?;
    let day = u32::try_from(number(8..10)?)
        .ok()
        .filter(|d| (1..=31).contains(d))?;
    let ms = number(11..13)? * 3_600_000
        + number(14..16)? * 60_000
        + number(17..19)? * 1000
        + number(20..23)?;

    Some(LocalMs(days_from_civil(year, month, day) * DAY_MS + ms))
}

// ---------------------------------------------------------------------------------------
// Lines
// ---------------------------------------------------------------------------------------

/// One entry of the ring as a line of the file. `at` is the moment of the entry by the clock of
/// the machine — see [`render`] for how it is worked out.
pub fn event_line(at: LocalMs, event: &Event) -> String {
    folded_line(at, event, 1, at, 0)
}

/// One line of what the guard let through: an entry, or a run of `count` equal entries whose last
/// came at `last`, and the lines of its operation the rate held back before it.
pub fn folded_line(
    at: LocalMs,
    event: &Event,
    count: u32,
    last: LocalMs,
    held_back: u32,
) -> String {
    let mut line = format!(
        "{}  {:<10}  {:<45}  0x{:08X}",
        Stamp(at),
        event.kind().name(),
        event.operation.name(),
        event.code.raw()
    );

    if event.millis != Millis::NONE {
        line.push_str(&format!("  {} ms", event.millis.raw()));
    }
    if count > 1 {
        line.push_str(&format!("  ×{count}, {}–{}", Stamp(at), Stamp(last)));
    }
    if held_back > 0 {
        line.push_str(&format!("  (held back before: {held_back})"));
    }

    line.push_str("\r\n");
    line
}

/// A line this module writes itself, in the group `journal`.
pub fn own_line(at: LocalMs, text: &str) -> String {
    format!("{}  {:<10}  {text}\r\n", Stamp(at), "journal")
}

// ---------------------------------------------------------------------------------------
// A week, and two parts
// ---------------------------------------------------------------------------------------

/// The text of a part after the cut for age, or `None` when nothing has to go.
///
/// A line older than [`KEEP_DAYS`] before `now` goes. A line with no moment at its head (a file
/// edited by hand, a line cut in half by a power failure) shares the fate of the line above it,
/// and at the head of the file — with nothing above it — it goes.
pub fn trimmed(text: &str, now: LocalMs) -> Option<String> {
    let oldest = LocalMs(now.0 - KEEP_DAYS * DAY_MS);
    let mut kept = String::with_capacity(text.len());
    let mut keep_previous = false;

    for line in text.split_inclusive('\n') {
        let keep = match parse_stamp(line) {
            Some(at) => at >= oldest,
            None => keep_previous,
        };
        keep_previous = keep;
        if keep {
            kept.push_str(line);
        }
    }

    (kept.len() != text.len()).then_some(kept)
}

/// Cuts the part at `path` for age — see [`trimmed`]; a part left empty is removed. Answers
/// whether it was rewritten. The rewrite goes through a temporary file and a rename, as every
/// replacing write of the parent module does.
pub fn trim_file(path: &Path, now: LocalMs) -> io::Result<bool> {
    crate::sandbox::guard_path(path);
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let text = String::from_utf8_lossy(&bytes);

    let Some(kept) = trimmed(&text, now) else {
        return Ok(false);
    };
    if kept.is_empty() {
        fs::remove_file(path)?;
        return Ok(true);
    }

    let temporary = super::temporary_path_for(path);
    if let Err(error) = super::write_and_sync(&temporary, kept.as_bytes()) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }

    Ok(true)
}

/// Cuts both parts in `folder` for age.
pub fn trim_folder(folder: &Path, now: LocalMs) -> io::Result<()> {
    trim_file(&folder.join(PREVIOUS_FILE_NAME), now)?;
    trim_file(&folder.join(LOG_FILE_NAME), now)?;
    Ok(())
}

/// Appends `text` to the current part in `folder`. When the part would grow over [`PART_BYTES`],
/// the part before goes, the current one takes its name and the text starts a new one; a text
/// longer than a part keeps only its last [`PART_BYTES`]. `sync` asks for `FlushFileBuffers`
/// before the answer — before a sleep, at the end, in a crash.
pub fn append(folder: &Path, text: &str, sync: bool) -> io::Result<()> {
    if text.is_empty() {
        return Ok(());
    }
    let path = folder.join(LOG_FILE_NAME);
    crate::sandbox::guard_path(&path);
    fs::create_dir_all(folder)?;

    let text = tail_of(text, PART_BYTES);
    let length =
        fs::metadata(&path).map_or(0, |meta| usize::try_from(meta.len()).unwrap_or(usize::MAX));
    if length > 0 && length.saturating_add(text.len()) > PART_BYTES {
        let previous = folder.join(PREVIOUS_FILE_NAME);
        crate::sandbox::guard_path(&previous);
        match fs::remove_file(&previous) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        fs::rename(&path, &previous)?;
    }

    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    file.write_all(text.as_bytes())?;
    if sync {
        file.sync_data()?;
    }
    Ok(())
}

/// The bytes both parts in `folder` hold together.
pub fn folder_bytes(folder: &Path) -> u64 {
    [LOG_FILE_NAME, PREVIOUS_FILE_NAME]
        .iter()
        .filter_map(|name| fs::metadata(folder.join(name)).ok())
        .map(|meta| meta.len())
        .sum()
}

// ---------------------------------------------------------------------------------------
// The flush — the ring through the guard into the file
// ---------------------------------------------------------------------------------------

/// The ordinal of the first entry of the ring not yet in the file. UI thread only.
static WRITTEN_UP_TO: AtomicU64 = AtomicU64::new(0);

/// Whether this session has opened the journal ([`open_session`]) and not closed it.
static OPEN: AtomicBool = AtomicBool::new(false);

/// When the files were last cut for age.
static LAST_TRIM: AtomicI64 = AtomicI64::new(i64::MIN);

/// When a power message last caused a flush — [`SUSPEND_FLUSH_GAP_MS`].
static LAST_SUSPEND_FLUSH: AtomicI64 = AtomicI64::new(i64::MIN);

/// Whether this process has written «previous run ended abnormally» already.
static ABNORMAL_SAID: AtomicBool = AtomicBool::new(false);

/// The guard of this session. UI thread; the handler of a crash takes it with `try_lock` only.
static LIMITER: Mutex<Option<Limiter>> = Mutex::new(None);

/// How a flush ends what the guard holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flush {
    /// The look of the timer: the run under way is written; a storm ends only after its silence.
    Look,
    /// Before a sleep, at the end, in a crash: everything held is written.
    Last,
}

/// The lines of the entries the ring holds and the file does not, through `limiter`, and the
/// ordinal to continue from. `now` and `now_elapsed` are one reading of the two clocks: an entry
/// recorded `at_ms` after the start of the ring happened `now_elapsed - at_ms` milliseconds before
/// `now`.
///
/// The two clocks are read together at every flush and not once at start-up, so a sleep of the
/// machine between two flushes does not shift the entries after it (the ring's clock is
/// `QueryPerformanceCounter`, the file's is the calendar). The flush before a sleep is what keeps
/// the entries before it right — [`on_suspend`].
pub fn render(
    from: u64,
    now: LocalMs,
    now_elapsed: u32,
    events: &[Event],
    limiter: &mut Limiter,
    flush: Flush,
) -> (String, u64) {
    let local = |at_ms: u32| LocalMs(now.0 - i64::from(now_elapsed.saturating_sub(at_ms)));
    let mut text = String::new();
    let mut next = from;
    let mut out = Vec::new();

    let write_out = |out: &mut Vec<Out>, text: &mut String| {
        for item in out.drain(..) {
            match item {
                Out::Line {
                    first,
                    count,
                    last_at,
                    held_back,
                } => text.push_str(&folded_line(
                    local(first.at_ms),
                    &first,
                    count,
                    local(last_at),
                    held_back,
                )),
                Out::Storm {
                    operation,
                    suppressed,
                    first_at,
                    last_at,
                } => text.push_str(&own_line(
                    local(last_at),
                    &format!(
                        "storm, operation {}, suppressed {suppressed}, {}–{}",
                        operation.name(),
                        Stamp(local(first_at)),
                        Stamp(local(last_at))
                    ),
                )),
            }
        }
    };

    for event in events.iter().filter(|event| event.ordinal >= from) {
        if event.ordinal > next {
            // The ring turned over between two looks: more than its capacity in one interval.
            write_out(&mut out, &mut text);
            text.push_str(&own_line(
                local(event.at_ms),
                &format!(
                    "entries lost before the next line: {}",
                    event.ordinal - next
                ),
            ));
        }
        limiter.push(*event, &mut out);
        write_out(&mut out, &mut text);
        next = event.ordinal + 1;
    }

    match flush {
        Flush::Look => limiter.flush(now_elapsed, &mut out),
        Flush::Last => limiter.finish(&mut out),
    }
    write_out(&mut out, &mut text);

    (text, next)
}

/// Brings the file up to the ring. Answers the number of bytes written. UI thread.
fn flush_to(folder: &Path, now: LocalMs, flush: Flush, sync: bool) -> io::Result<usize> {
    let from = WRITTEN_UP_TO.load(Ordering::Relaxed);
    let mut guard = LIMITER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let limiter = guard.get_or_insert_with(Limiter::new);
    let events = if super::recorded() > from {
        super::snapshot()
    } else {
        Vec::new()
    };

    let (text, next) = render(from, now, super::elapsed_ms(), &events, limiter, flush);
    drop(guard);
    append(folder, &text, sync)?;
    WRITTEN_UP_TO.store(next, Ordering::Relaxed);

    Ok(text.len())
}

// ---------------------------------------------------------------------------------------
// The session — what the UI thread calls
// ---------------------------------------------------------------------------------------

/// Whether this session has the journal open.
pub fn is_open() -> bool {
    OPEN.load(Ordering::Relaxed)
}

/// The line the journal writes when the black box found that the previous run ended abnormally.
pub fn abnormal_end_line(
    now: LocalMs,
    ran_ms: i64,
    alive: Option<LocalMs>,
    crashed: bool,
) -> String {
    own_line(
        now,
        &format!(
            "previous run ended abnormally, ran {ran_ms} ms; last sign of life {}{}",
            alive.map_or_else(|| "?".to_owned(), stamp_text),
            if crashed {
                "; crash trace in the black box"
            } else {
                ""
            }
        ),
    )
}

/// Opens the journal for this session: cuts the files for age, says how the previous run ended
/// if the black box found it abnormal (once per process), writes the start line and the entries
/// the ring already holds. `version` and `build` are the version of the program and the build of
/// Windows. UI thread only; called when the journal is switched on — at start-up or on
/// «Применить».
pub fn open_session(folder: &Path, version: &str, build: &str) -> io::Result<()> {
    let now = local_now().ok_or_else(|| io::Error::other("clock"))?;
    let start = LocalMs(now.0 - i64::from(super::elapsed_ms()));

    trim_folder(folder, now)?;
    LAST_TRIM.store(now.0, Ordering::Relaxed);

    let mut head = String::new();
    let opened = super::blackbox::last_opened();
    if opened.abnormal && !ABNORMAL_SAID.swap(true, Ordering::Relaxed) {
        head.push_str(&abnormal_end_line(
            start,
            opened.ran_ms,
            opened.alive,
            opened.crashed,
        ));
    }
    // The line carries the moment the process started, so it stands in front of the entries the
    // ring gathered since then, in the order of the clock.
    head.push_str(&own_line(
        start,
        &format!("program started {version}, Windows {build}"),
    ));
    append(folder, &head, false)?;

    *LIMITER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Limiter::new());
    OPEN.store(true, Ordering::Relaxed);
    flush_to(folder, now, Flush::Look, false)?;

    Ok(())
}

/// One look of the timer: new entries into the file, once a day the cut for age. UI thread only.
pub fn tick(folder: &Path) -> io::Result<()> {
    if !is_open() {
        return Ok(());
    }
    let Some(now) = local_now() else {
        return Ok(());
    };

    if now.0.saturating_sub(LAST_TRIM.load(Ordering::Relaxed)) >= TRIM_EVERY_MS {
        trim_folder(folder, now)?;
        LAST_TRIM.store(now.0, Ordering::Relaxed);
    }

    flush_to(folder, now, Flush::Look, false)?;
    Ok(())
}

/// The machine is going to sleep or to hibernate: everything into the file now, synced. Answers
/// whether it wrote (a second call within [`SUSPEND_FLUSH_GAP_MS`] does not).
pub fn on_suspend(folder: &Path) -> io::Result<bool> {
    if !is_open() {
        return Ok(false);
    }
    let Some(now) = local_now() else {
        return Ok(false);
    };
    if now
        .0
        .saturating_sub(LAST_SUSPEND_FLUSH.load(Ordering::Relaxed))
        < SUSPEND_FLUSH_GAP_MS
    {
        return Ok(false);
    }
    LAST_SUSPEND_FLUSH.store(now.0, Ordering::Relaxed);

    flush_to(folder, now, Flush::Last, true)?;
    Ok(true)
}

/// The program leaves by its own road — «Выход» or the end of the Windows session: the last
/// entries and the line of the end, synced. UI thread only.
pub fn close_session(folder: &Path) -> io::Result<()> {
    if !OPEN.swap(false, Ordering::Relaxed) {
        return Ok(());
    }
    let now = local_now().ok_or_else(|| io::Error::other("clock"))?;

    flush_to(folder, now, Flush::Last, false)?;
    append(folder, &own_line(now, "program exited normally"), true)?;
    *LIMITER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    Ok(())
}

/// The journal was switched off while the program runs: the files stay as they are and nothing
/// more is written. UI thread only.
pub fn stop_session() {
    if OPEN.swap(false, Ordering::Relaxed) {
        *LIMITER
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
}

/// The trace of a crash, straight into the file and synced — **the one write of this module that
/// is not on the UI thread** (the note to section 6.1): it runs inside the handler of a panic or
/// of an unhandled exception, on the thread that crashed, and the process ends right after it.
/// Does nothing unless the journal is open. The black box has the trace already — it is written
/// first and allocates nothing; this allocates, and is paid for only with the journal on. Every
/// failure is swallowed — there is nobody left to tell.
pub fn crash_line(folder: &Path, text: &str) {
    if !is_open() {
        return;
    }
    let Some(now) = local_now() else {
        return;
    };
    let from = WRITTEN_UP_TO.load(Ordering::Relaxed);
    // `try_lock`: the crash may have interrupted the UI thread in the middle of a flush.
    let mut lines = match LIMITER.try_lock() {
        Ok(mut guard) => {
            let limiter = guard.get_or_insert_with(Limiter::new);
            render(
                from,
                now,
                super::elapsed_ms(),
                &super::snapshot(),
                limiter,
                Flush::Last,
            )
            .0
        }
        Err(_) => String::new(),
    };
    lines.push_str(&own_line(now, text));
    let _ = append(folder, &lines, true);
}

/// The folder of the journal, as [`super::log_dir`] gives it.
pub fn folder() -> Option<PathBuf> {
    super::log_dir()
}

/// Appends every entry the ring holds to a journal of the disk that exists already — the second
/// copy of FR-82 and the early exits of `app::run`: they must not replace what the running copy
/// keeps. Through a guard of its own.
pub fn append_ring(path: &Path) -> io::Result<()> {
    let now = local_now().ok_or_else(|| io::Error::other("clock"))?;
    let folder = path.parent().unwrap_or_else(|| Path::new(""));
    let (text, _) = render(
        0,
        now,
        super::elapsed_ms(),
        &super::snapshot(),
        &mut Limiter::new(),
        Flush::Last,
    );
    append(folder, &text, false)
}

/// Whether the file at `path` is a journal of the disk: its first line starts with a moment.
pub fn is_disk_journal(path: &Path) -> bool {
    use std::io::Read as _;
    let mut head = [0u8; 32];
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let read = file.read(&mut head).unwrap_or(0);
    std::str::from_utf8(&head[..read.min(23)])
        .ok()
        .and_then(parse_stamp)
        .is_some()
}

/// How much of the journal a letter to the author takes — **stage E125, task T-125-6** (ТЗ Э125
/// п. 11). The site accepts a body of 256 KB (решение 199.7); the dump of the ring with its
/// counters is up to about 105 KB of it, JSON doubles the bytes of every line end, and the
/// person's own words come first — so the tail of the journal gets 96 KB, about a thousand lines.
pub const LETTER_TAIL_BYTES: usize = 96 * 1024;

/// The tail of the journal for the letter: the entries of the ring brought into the file first,
/// then at most `max_bytes` from the end of the two parts, starting at the head of a whole line.
/// `None` when the journal is off or will not read. UI thread only.
pub fn tail_for_letter(folder: &Path, max_bytes: usize) -> Option<String> {
    if !is_open() {
        return None;
    }
    if let Some(now) = local_now() {
        let _ = flush_to(folder, now, Flush::Look, false);
    }
    let mut text = String::new();
    for name in [PREVIOUS_FILE_NAME, LOG_FILE_NAME] {
        let path = folder.join(name);
        crate::sandbox::guard_path(&path);
        if let Ok(bytes) = fs::read(&path) {
            text.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    if text.is_empty() {
        return None;
    }
    Some(tail_of(&text, max_bytes).to_owned())
}

/// At most `max_bytes` from the end of `text`, starting at the head of a whole line.
pub fn tail_of(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let cut = text.len() - max_bytes;
    // By bytes: the cut may fall inside a character («×», «–»); the `\n` found is ASCII, so the
    // byte after it is the head of one.
    match text.as_bytes()[cut - 1..]
        .iter()
        .position(|&byte| byte == b'\n')
    {
        Some(offset) if cut + offset < text.len() => &text[cut + offset..],
        _ => "",
    }
}
