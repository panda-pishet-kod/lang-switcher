//! The journal on the disk — **stage E125, tasks T-125-3 and T-125-4** (ТЗ Э125 п. 4–7, решения
//! 208.262 (2) and 208.264 (2)).
//!
//! # What it is
//!
//! The ring of the parent module stays exactly what it was: twenty-four kilobytes in the image, a
//! write path with no allocation, no lock and no input-output, callable from every thread. What is
//! new is that, **when `[diagnostics] log_enabled` is on**, the UI thread carries the entries the
//! ring has gathered since it last looked into `%APPDATA%\Lang_Switcher\diag.log`, one line each,
//! with the date and time of the machine in front:
//!
//! ```text
//! 2026-12-04 16:41:38.123  selection   clipboard restore skipped                      0x00000000
//! ```
//!
//! — in portions, on a timer of [`FLUSH_INTERVAL_MS`] and only when the ring holds something new;
//! at once when the machine goes to sleep or hibernates; and when the program leaves. So the file
//! outlives the process: a program that disappeared overnight leaves its last minute behind it,
//! and the next start says that the previous run did not end by its own road (the state file,
//! [`STATE_FILE_NAME`]).
//!
//! # How long it is kept — one file, cut
//!
//! The owner asked for a journal that «писался по итогу годами или месяцами» and then fixed the
//! horizon at a week (208.264 (2)): «данных в журнале за последнюю неделю более чем достаточно,
//! старше не нужны, те что старше недели нужно автоматически удалять». Of the two shapes the
//! ТЗ offered — a file per day or one file cut from its head — **one file** is taken: the person
//! attaches one file to a letter, the folder does not fill with dates, and «older than seven days»
//! is one comparison per line. The cut runs at start-up and once a day ([`TRIM_EVERY_MS`]).
//!
//! The insurance ceiling of [`CEILING_BYTES`] is for a storm — a failure in a loop that records a
//! line a millisecond. When an append would cross it the oldest lines go first, down to
//! [`TRIM_TO_BYTES`], so a storm costs one rewrite every few hundred kilobytes and not one per
//! append.
//!
//! # What a line may say — SEC-01, SEC-07, NFR-12
//!
//! The same four things an entry of the ring says (time, group, operation, code) and since this
//! stage a duration the program measured ([`super::Millis`]). Lines this module writes itself —
//! the start of a session, its end, the abnormal end of the previous one — carry the version of
//! the program, the build number of Windows and milliseconds. Nothing typed, no key code, no
//! name of a window or a program. The trace of a crash ([`crash_line`]) carries the place in
//! *this* program's source and the name of a thread of this program.
//!
//! # Threads — section 6.1
//!
//! Everything here that touches a file runs on the **UI thread**, with one named exception: the
//! trace of a crash, which is written from inside the handler of the crash on whichever thread
//! crashed, because the process is ending anyway and there is no thread left to hand it to
//! (the note to section 6.1 in SPEC).

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::FILETIME;
use windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;

use super::{Event, LOG_FILE_NAME, Millis};

/// Records older than this many days leave the file — решение 208.264 (2).
pub const KEEP_DAYS: i64 = 7;

/// One day in milliseconds.
pub const DAY_MS: i64 = 86_400_000;

/// The insurance ceiling of the file — ТЗ Э125 п. 5.
pub const CEILING_BYTES: usize = 2 * 1024 * 1024;

/// What a cut for the ceiling leaves: three quarters of it, so that a storm rewrites the file
/// once every half megabyte and not on every append.
pub const TRIM_TO_BYTES: usize = CEILING_BYTES / 4 * 3;

/// How often the UI thread looks for new entries — ТЗ Э125 п. 4, «не реже раза в минуту».
pub const FLUSH_INTERVAL_MS: u32 = 60_000;

/// The state file is rewritten every this many looks — ten minutes (ТЗ Э125 п. 6).
pub const ALIVE_EVERY_TICKS: u32 = 10;

/// How often the file is cut for age while the program runs — once a day.
pub const TRIM_EVERY_MS: i64 = DAY_MS;

/// The timer of [`FLUSH_INTERVAL_MS`] on the UI window. Distinct from every other timer of that
/// window (`watchdog::FOREGROUND_RECHECK_TIMER_ID` 3, `flags::LIST_CURSOR_TIMER_ID` 5).
pub const TIMER_ID: usize = 6;

/// The small file that says a run is alive: its start and its last sign of life.
pub const STATE_FILE_NAME: &str = "diag.state";

/// The shortest gap between two writes that a power message may cause — a forged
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
/// caller writes nothing rather than a wrong date).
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

/// `YYYY-MM-DD HH:MM:SS.mmm` — the head of every line.
pub fn stamp_text(at: LocalMs) -> String {
    let days = at.0.div_euclid(DAY_MS);
    let in_day = at.0.rem_euclid(DAY_MS);
    let (year, month, day) = civil_from_days(days);

    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}.{:03}",
        in_day / 3_600_000,
        in_day / 60_000 % 60,
        in_day / 1000 % 60,
        in_day % 1000
    )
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
/// the machine — see [`flush_to`] for how it is worked out.
pub fn event_line(at: LocalMs, event: &Event) -> String {
    let mut line = format!(
        "{}  {:<10}  {:<45}  0x{:08X}",
        stamp_text(at),
        event.kind().name(),
        event.operation.name(),
        event.code.raw()
    );

    if event.millis != Millis::NONE {
        line.push_str(&format!("  {} ms", event.millis.raw()));
    }

    line.push_str("\r\n");
    line
}

/// A line this module writes itself, in the group `journal`.
pub fn own_line(at: LocalMs, text: &str) -> String {
    format!("{}  {:<10}  {text}\r\n", stamp_text(at), "journal")
}

// ---------------------------------------------------------------------------------------
// The cut — a week and the ceiling
// ---------------------------------------------------------------------------------------

/// The text of the file after the cut, or `None` when nothing has to go.
///
/// A line older than [`KEEP_DAYS`] before `now` goes. A line with no moment at its head (a file
/// edited by hand, a line cut in half by a power failure) shares the fate of the line above it,
/// and at the head of the file — with nothing above it — it goes. Then, if what is left and the
/// `room` about to be appended would cross [`CEILING_BYTES`], lines go from the head until what is
/// left and the room fit into [`TRIM_TO_BYTES`].
pub fn trimmed(text: &str, now: LocalMs, room: usize) -> Option<String> {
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

    if kept.len() + room > CEILING_BYTES {
        let target = TRIM_TO_BYTES.saturating_sub(room);
        let cut = kept.len().saturating_sub(target);
        // The first whole line at or after the cut.
        let from = if cut == 0 {
            0
        } else {
            kept[cut - 1..]
                .find('\n')
                .map_or(kept.len(), |offset| cut + offset)
        };
        kept = kept[from..].to_owned();
    }

    (kept.len() != text.len()).then_some(kept)
}

/// Cuts the file at `path` — see [`trimmed`]. Answers whether it was rewritten. The rewrite goes
/// through a temporary file and a rename, as every replacing write of the parent module does.
pub fn trim_file(path: &Path, now: LocalMs, room: usize) -> io::Result<bool> {
    crate::sandbox::guard_path(path);
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let text = String::from_utf8_lossy(&bytes);

    let Some(kept) = trimmed(&text, now, room) else {
        return Ok(false);
    };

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

/// Appends `text` to the file, cutting it first if the append would cross the ceiling.
pub fn append(path: &Path, text: &str, now: LocalMs) -> io::Result<()> {
    if text.is_empty() {
        return Ok(());
    }
    crate::sandbox::guard_path(path);
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let length =
        fs::metadata(path).map_or(0, |meta| usize::try_from(meta.len()).unwrap_or(usize::MAX));
    if length.saturating_add(text.len()) > CEILING_BYTES {
        trim_file(path, now, text.len())?;
    }

    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(text.as_bytes())
}

// ---------------------------------------------------------------------------------------
// The flush — the ring into the file
// ---------------------------------------------------------------------------------------

/// The ordinal of the first entry of the ring not yet in the file. UI thread only.
static WRITTEN_UP_TO: AtomicU64 = AtomicU64::new(0);

/// Whether this session has opened the file ([`open_session`]) and not closed it.
static OPEN: AtomicBool = AtomicBool::new(false);

/// Looks since the state file was last rewritten.
static TICKS: AtomicU32 = AtomicU32::new(0);

/// When the file was last cut for age.
static LAST_TRIM: AtomicI64 = AtomicI64::new(i64::MIN);

/// When a power message last caused a write — [`SUSPEND_FLUSH_GAP_MS`].
static LAST_SUSPEND_FLUSH: AtomicI64 = AtomicI64::new(i64::MIN);

/// The moment this process started, by the clock of the machine — the zero of the ring moved
/// onto the calendar.
static START_LOCAL: AtomicI64 = AtomicI64::new(i64::MIN);

/// The lines of the entries the ring holds and the file does not, and the ordinal to continue
/// from. `now` and `now_elapsed` are one reading of the two clocks: an entry recorded `at_ms`
/// after the start of the ring happened `now_elapsed - at_ms` milliseconds before `now`.
///
/// The two clocks are read together at every flush and not once at start-up, so a sleep of the
/// machine between two flushes does not shift the entries after it (the ring's clock is
/// `QueryPerformanceCounter`, the file's is the calendar). The flush before a sleep is what keeps
/// the entries before it right — [`on_suspend`].
pub fn render_since(from: u64, now: LocalMs, now_elapsed: u32, events: &[Event]) -> (String, u64) {
    let mut text = String::new();
    let mut next = from;

    for event in events.iter().filter(|event| event.ordinal >= from) {
        if event.ordinal > next {
            // The ring turned over between two looks: more than its capacity in one interval.
            text.push_str(&own_line(
                now,
                &format!(
                    "entries lost before the next line: {}",
                    event.ordinal - next
                ),
            ));
        }
        let back = i64::from(now_elapsed.saturating_sub(event.at_ms));
        text.push_str(&event_line(LocalMs(now.0 - back), event));
        next = event.ordinal + 1;
    }

    (text, next)
}

/// Writes the entries the file does not hold yet. Answers the number of bytes written.
pub fn flush_to(path: &Path, now: LocalMs) -> io::Result<usize> {
    let from = WRITTEN_UP_TO.load(Ordering::Relaxed);
    if super::recorded() <= from {
        return Ok(0);
    }

    let (text, next) = render_since(from, now, super::elapsed_ms(), &super::snapshot());
    append(path, &text, now)?;
    WRITTEN_UP_TO.store(next, Ordering::Relaxed);

    Ok(text.len())
}

// ---------------------------------------------------------------------------------------
// The state file — «прошлый запуск закончился не штатно»
// ---------------------------------------------------------------------------------------

/// The text of the state file: the start of the run and its last sign of life.
pub fn state_text(start: LocalMs, alive: LocalMs) -> String {
    format!("start {}\r\nalive {}\r\n", start.0, alive.0)
}

/// The start and the last sign of life a state file holds, or `None`.
pub fn parse_state(text: &str) -> Option<(LocalMs, LocalMs)> {
    let mut start = None;
    let mut alive = None;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        match (
            parts.next(),
            parts.next().and_then(|n| n.parse::<i64>().ok()),
        ) {
            (Some("start"), Some(value)) => start = Some(LocalMs(value)),
            (Some("alive"), Some(value)) => alive = Some(LocalMs(value)),
            _ => {}
        }
    }
    Some((start?, alive?))
}

/// The line the next start writes when the previous run left its state file behind.
pub fn abnormal_end_line(now: LocalMs, start: LocalMs, alive: LocalMs) -> String {
    let ran = alive.0.saturating_sub(start.0).max(0);
    own_line(
        now,
        &format!(
            "previous run ended abnormally, ran {ran} ms; last sign of life {}",
            stamp_text(alive)
        ),
    )
}

/// Rewrites the state file whole (temporary file and rename).
fn write_state(folder: &Path, start: LocalMs, alive: LocalMs) -> io::Result<()> {
    let path = folder.join(STATE_FILE_NAME);
    crate::sandbox::guard_path(&path);
    fs::create_dir_all(folder)?;
    let temporary = super::temporary_path_for(&path);
    if let Err(error) = super::write_and_sync(&temporary, state_text(start, alive).as_bytes()) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    fs::rename(&temporary, &path).inspect_err(|_| {
        let _ = fs::remove_file(&temporary);
    })
}

// ---------------------------------------------------------------------------------------
// The session — what the UI thread calls
// ---------------------------------------------------------------------------------------

/// Whether this session has the file open.
pub fn is_open() -> bool {
    OPEN.load(Ordering::Relaxed)
}

/// Opens the file for this session: cuts it for age, says how the previous run ended if it left
/// its state behind, writes the start line and the entries the ring already holds, and writes the
/// state file. `version` and `build` are the version of the program and the build of Windows.
/// UI thread only; called when the journal is switched on — at start-up or on «Применить».
pub fn open_session(folder: &Path, version: &str, build: &str) -> io::Result<()> {
    let now = local_now().ok_or_else(|| io::Error::other("clock"))?;
    let path = folder.join(LOG_FILE_NAME);

    let start = START_LOCAL.load(Ordering::Relaxed);
    let start = if start == i64::MIN {
        let start = LocalMs(now.0 - i64::from(super::elapsed_ms()));
        START_LOCAL.store(start.0, Ordering::Relaxed);
        start
    } else {
        LocalMs(start)
    };

    trim_file(&path, now, 0)?;
    LAST_TRIM.store(now.0, Ordering::Relaxed);

    let mut head = String::new();
    if let Ok(text) = fs::read_to_string(folder.join(STATE_FILE_NAME))
        && let Some((was_start, was_alive)) = parse_state(&text)
    {
        head.push_str(&abnormal_end_line(start, was_start, was_alive));
    }
    // Both lines carry the moment the process started, so they stand in front of the entries the
    // ring gathered since then, in the order of the clock.
    head.push_str(&own_line(
        start,
        &format!("program started {version}, Windows {build}"),
    ));
    append(&path, &head, now)?;

    write_state(folder, start, now)?;
    OPEN.store(true, Ordering::Relaxed);
    TICKS.store(0, Ordering::Relaxed);
    flush_to(&path, now)?;

    Ok(())
}

/// One look of the timer: new entries into the file, every tenth look the state file, once a day
/// the cut for age. UI thread only.
pub fn tick(folder: &Path) -> io::Result<()> {
    if !is_open() {
        return Ok(());
    }
    let Some(now) = local_now() else {
        return Ok(());
    };
    let path = folder.join(LOG_FILE_NAME);

    if now.0.saturating_sub(LAST_TRIM.load(Ordering::Relaxed)) >= TRIM_EVERY_MS {
        trim_file(&path, now, 0)?;
        LAST_TRIM.store(now.0, Ordering::Relaxed);
    }

    flush_to(&path, now)?;

    if TICKS.fetch_add(1, Ordering::Relaxed) + 1 >= ALIVE_EVERY_TICKS {
        TICKS.store(0, Ordering::Relaxed);
        write_state(folder, LocalMs(START_LOCAL.load(Ordering::Relaxed)), now)?;
    }

    Ok(())
}

/// The machine is going to sleep or to hibernate: everything into the file now, and the state
/// file says the run was alive a moment ago. Answers whether it wrote (a second call within
/// [`SUSPEND_FLUSH_GAP_MS`] does not).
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

    flush_to(&folder.join(LOG_FILE_NAME), now)?;
    write_state(folder, LocalMs(START_LOCAL.load(Ordering::Relaxed)), now)?;

    Ok(true)
}

/// The program leaves by its own road: the last entries and the line of the end, and the state
/// file removed — the next start finds nothing to complain about. UI thread only.
pub fn close_session(folder: &Path) -> io::Result<()> {
    if !is_open() {
        return Ok(());
    }
    OPEN.store(false, Ordering::Relaxed);
    let now = local_now().ok_or_else(|| io::Error::other("clock"))?;
    let path = folder.join(LOG_FILE_NAME);

    flush_to(&path, now)?;
    append(&path, &own_line(now, "program exited normally"), now)?;
    let state = folder.join(STATE_FILE_NAME);
    crate::sandbox::guard_path(&state);
    match fs::remove_file(state) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// The journal was switched off while the program runs: the file stays as it is, the state file
/// goes, and nothing more is written. UI thread only.
pub fn stop_session(folder: &Path) {
    if !OPEN.swap(false, Ordering::Relaxed) {
        return;
    }
    let state = folder.join(STATE_FILE_NAME);
    crate::sandbox::guard_path(&state);
    let _ = fs::remove_file(state);
}

/// The trace of a crash, straight into the file — **the one write of this module that is not on
/// the UI thread** (the note to section 6.1): it runs inside the handler of a panic or of an
/// unhandled exception, on the thread that crashed, and the process ends right after it. Does
/// nothing unless this session has the file open. Every failure is swallowed — there is nobody
/// left to tell.
pub fn crash_line(folder: &Path, text: &str) {
    if !is_open() {
        return;
    }
    let Some(now) = local_now() else {
        return;
    };
    let path = folder.join(LOG_FILE_NAME);
    let mut lines = String::new();
    let from = WRITTEN_UP_TO.load(Ordering::Relaxed);
    let (entries, _) = render_since(from, now, super::elapsed_ms(), &super::snapshot());
    lines.push_str(&entries);
    lines.push_str(&own_line(now, text));
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(lines.as_bytes());
    }
}

/// The folder of the journal, as [`super::log_dir`] gives it.
pub fn folder() -> Option<PathBuf> {
    super::log_dir()
}

/// Appends every entry the ring holds to a file that is already a journal of the disk — the second
/// copy of FR-82 and the early exits of `app::run`: they must not replace the week the running copy
/// keeps, and they do not touch its state file.
pub fn append_ring(path: &Path) -> io::Result<()> {
    let now = local_now().ok_or_else(|| io::Error::other("clock"))?;
    let (text, _) = render_since(0, now, super::elapsed_ms(), &super::snapshot());
    append(path, &text, now)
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

/// How much of the file a letter to the author takes — **stage E125, task T-125-6** (ТЗ Э125 п. 8).
/// The site accepts a body of 256 KB (решение 199.7); the dump of the ring with its counters is up
/// to about 105 KB of it, JSON doubles the bytes of every line end, and the person's own words come
/// first — so the tail of the file gets 96 KB, about a thousand lines.
pub const LETTER_TAIL_BYTES: usize = 96 * 1024;

/// The tail of the file for the letter: the entries of the ring brought into the file first, then
/// at most `max_bytes` from its end, starting at the head of a whole line. `None` when the session
/// does not have the file open (the journal is off) or the file will not read. UI thread only.
pub fn tail_for_letter(folder: &Path, max_bytes: usize) -> Option<String> {
    if !is_open() {
        return None;
    }
    let path = folder.join(LOG_FILE_NAME);
    if let Some(now) = local_now() {
        let _ = flush_to(&path, now);
    }
    crate::sandbox::guard_path(&path);
    let bytes = fs::read(&path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    Some(tail_of(&text, max_bytes).to_owned())
}

/// At most `max_bytes` from the end of `text`, starting at the head of a whole line.
pub fn tail_of(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let cut = text.len() - max_bytes;
    match text[cut - 1..].find('\n') {
        Some(offset) if cut + offset < text.len() => &text[cut + offset..],
        _ => "",
    }
}
