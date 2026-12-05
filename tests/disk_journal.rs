//! Integration tests for **stage E125** — the black box, kept always, and the full journal on the
//! disk, kept on request (tasks T-125-3, T-125-4; решения 208.265, 208.266; ТЗ Э125 п. 4–10).
//!
//! What they hold, in the order of the ТЗ:
//!
//! * the guard of the stage — with the full journal off, the only file is the black box of at
//!   most 4 KB, whatever is asked of the module that writes the journal;
//! * the black box: at most 4 KB and it does not grow; the end of the run by its own road
//!   (`WM_ENDSESSION` included) is «running no»; a run that did not end so is «ended abnormally»
//!   at the next start, remembered for a week; the window — not more often than once a day;
//! * a week — lines older than seven days leave both parts, with the clock put where the test
//!   wants it (`LocalMs` is a number, `trimmed` takes «now» as an argument);
//! * the limit — two parts of 256 KB, never more than 512 KB together;
//! * the three layers against a loop — the fold, the rate, the storm — fed by the test;
//! * the instrument of a storm with the guard: lines a minute on the disk, the size of the files,
//!   the size of the box (`--nocapture` prints them);
//! * the new names are constants of the closed vocabulary (SEC-07), milliseconds are measured by
//!   `diag` itself, and recording one — or a mark of the box — does not allocate (NFR-03);
//! * a real panic and a real access violation, in child processes with the program's own hooks,
//!   leave their trace in the box (and the panic in the full journal), and the next start says the
//!   previous run ended abnormally.

use core::alloc::{GlobalAlloc, Layout};
use core::cell::Cell;
use std::alloc::System;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use lang_switcher::diag::blackbox::{self, Mark};
use lang_switcher::diag::disk::{
    self, DAY_MS, KEEP_DAYS, LIMIT_BYTES, LocalMs, PART_BYTES, PREVIOUS_FILE_NAME, own_line,
    parse_stamp, stamp_text, trimmed,
};
use lang_switcher::diag::limit::{self, Limiter, Out};
use lang_switcher::diag::{self, Event, Millis, Operation, OsCode, Span};

// ---------------------------------------------------------------------------------------
// A counting allocator — the pattern of `tests\buffer.rs`
// ---------------------------------------------------------------------------------------

struct CountingAllocator;

thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static EVENTS: Cell<usize> = const { Cell::new(0) };
}

impl CountingAllocator {
    fn note() {
        let _ = ARMED.try_with(|armed| {
            if armed.get() {
                let _ = EVENTS.try_with(|events| events.set(events.get() + 1));
            }
        });
    }
}

// SAFETY: every method forwards to the system allocator unchanged; the counter in front of the
// call touches only thread-locals of plain `Cell`s.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        Self::note();
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        Self::note();
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        Self::note();
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        Self::note();
        unsafe { System.alloc_zeroed(layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

fn allocations_during(action: impl FnOnce()) -> usize {
    EVENTS.with(|events| events.set(0));
    ARMED.with(|armed| armed.set(true));
    action();
    ARMED.with(|armed| armed.set(false));
    EVENTS.with(Cell::get)
}

// ---------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------

/// The box and the session of the journal are one per process: tests that open them go one at a
/// time.
static SESSION: Mutex<()> = Mutex::new(());

fn session() -> MutexGuard<'static, ()> {
    SESSION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A fresh folder under `%TEMP%` — never the person's `%APPDATA%` (the guard of `sandbox`).
fn a_folder(tag: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("ls-e125-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

/// 2026-12-04 12:00:00.000 local.
fn noon() -> LocalMs {
    LocalMs(disk::days_from_civil(2026, 12, 4) * DAY_MS + 12 * 3_600_000)
}

fn line_at(at: LocalMs, text: &str) -> String {
    own_line(at, text)
}

/// The names of the files in `folder`, sorted.
fn files_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// An entry of the ring as a test builds it.
fn an_event(ordinal: u64, at_ms: u32, name: &str) -> Event {
    Event {
        ordinal,
        at_ms,
        operation: Operation::from_name(name),
        code: OsCode::NONE,
        millis: Millis::NONE,
    }
}

// ---------------------------------------------------------------------------------------
// The guard of the stage — the full journal off: only the black box
// ---------------------------------------------------------------------------------------

/// **The guard of stage E125** (ТЗ Э125 раздел 3, «Сторож этапа»): with the full journal off — no
/// session opened, which is what `app::sync_disk_journal` does when `[diagnostics] log_enabled` is
/// false — every door of the module that writes it stays shut: the timer's look, the flush before
/// a sleep, the end of the session, its stop and the trace of a crash create nothing. The one file
/// in the folder is the black box, at most 4 KB.
#[test]
fn with_the_journal_off_the_only_file_is_the_black_box() {
    let _gate = session();
    let folder = a_folder("off");
    assert!(!disk::is_open(), "no test may leave the session open");

    // Something for the doors to write: with an empty ring a door that forgot to ask whether the
    // session is open would still create nothing, and the test would hold nothing (the first
    // breakage experiment of the stage, E5, passed through it for exactly that reason).
    diag::record(Operation::from_name(diag::POWER_SUSPEND), OsCode::NONE);

    disk::tick(&folder).expect("a look with the journal off must answer Ok");
    assert!(!disk::on_suspend(&folder).expect("the flush before a sleep must answer Ok"));
    disk::close_session(&folder).expect("closing a session that is not open must answer Ok");
    disk::stop_session();
    disk::crash_line(&folder, "panic at nowhere:0, thread none");
    diag::set_log_enabled(false);
    assert!(!diag::dump_on_shutdown_to(
        &folder.join(diag::LOG_FILE_NAME)
    ));
    assert!(
        !folder.exists(),
        "the journal is off and something was created at {}",
        folder.display()
    );

    // The black box is kept all the same.
    blackbox::open(&folder, 19045).expect("the black box");
    blackbox::note_and_write(Mark::Suspend).expect("a mark of power");
    blackbox::end().expect("the end");
    blackbox::forget();

    assert_eq!(files_in(&folder), vec![blackbox::FILE_NAME.to_owned()]);
    let size = std::fs::metadata(folder.join(blackbox::FILE_NAME))
        .expect("the box")
        .len();
    assert!(
        size <= blackbox::MAX_BYTES as u64,
        "the box is {size} bytes"
    );
    std::fs::remove_dir_all(&folder).expect("cleanup");
}

// ---------------------------------------------------------------------------------------
// The black box — решение 208.265 (1)
// ---------------------------------------------------------------------------------------

/// **T-125-3, «чёрный ящик не больше 4 КБ и не растёт».** A thousand marks of every kind and a
/// thousand signs of life: the file is rewritten whole, keeps the last [`blackbox::MARKS`] marks
/// and never passes 4 KB — and its size after the thousandth write is the size after the tenth.
#[test]
fn the_black_box_is_at_most_4_kb_and_does_not_grow() {
    let _gate = session();
    let folder = a_folder("box-size");
    blackbox::open(&folder, 19045).expect("the black box");
    let path = folder.join(blackbox::FILE_NAME);

    let mut sizes = Vec::new();
    for n in 0..1000 {
        blackbox::note(Mark::ALL[n % Mark::ALL.len()]);
        blackbox::alive().expect("the sign of life");
        sizes.push(std::fs::metadata(&path).expect("the box").len());
    }
    let text = std::fs::read_to_string(&path).expect("the box");
    blackbox::forget();

    let largest = sizes.iter().copied().max().unwrap_or(0);
    assert!(largest <= blackbox::MAX_BYTES as u64, "{largest} bytes");
    // The size moves with the lengths of the names of the marks it keeps, around one cycle of
    // them; the cycle a thousand writes on is the cycle at the start.
    let window = |from: usize| sizes[from..from + 100].iter().copied().max();
    assert_eq!(window(50), window(900), "the box grew");
    assert_eq!(
        text.lines()
            .filter(|line| line.starts_with("mark "))
            .count(),
        blackbox::MARKS
    );
    assert!(text.contains("running yes"), "{text}");
    std::fs::remove_dir_all(&folder).expect("cleanup");
}

/// The longest box there can be — every mark, a long trace of a crash, the window, and a
/// remembered abnormal end with its own trace and marks — still fits into 4 KB with room.
#[test]
fn the_longest_black_box_fits() {
    let _gate = session();
    let folder = a_folder("box-longest");
    std::fs::create_dir_all(&folder).expect("the folder");
    let long_trace = format!(
        "panic at {}:65535, thread {}",
        "src\\x".repeat(40),
        "t".repeat(60)
    );
    let mut old = String::from(
        "running yes\r\nstarted 2026-12-04 11:00:00.000\r\nalive 2026-12-04 11:59:00.000\r\n",
    );
    old.push_str(&format!("crash 2026-12-04 11:59:00.000 {long_trace}\r\n"));
    for mark in Mark::ALL
        .iter()
        .chain(Mark::ALL.iter())
        .take(blackbox::MARKS)
    {
        old.push_str(&format!("mark 2026-12-04 11:30:00.000 {}\r\n", mark.name()));
    }
    std::fs::write(folder.join(blackbox::FILE_NAME), old).expect("the old box");

    blackbox::open(&folder, 19045).expect("the black box");
    for mark in Mark::ALL.iter().chain(Mark::ALL.iter()) {
        blackbox::note(*mark);
    }
    blackbox::note_window_shown().expect("the window");
    let text = blackbox::current_text();
    blackbox::forget();

    let with_crash = text.len() + "crash 2026-12-04 12:00:00.000 \r\n".len() + long_trace.len();
    println!(
        "E125 instrument: the longest black box — {with_crash} bytes of {}",
        blackbox::MAX_BYTES
    );
    assert!(
        with_crash < blackbox::MAX_BYTES,
        "{with_crash} bytes:\n{text}"
    );
    assert!(text.contains("previous crash "), "{text}");
    std::fs::remove_dir_all(&folder).expect("cleanup");
}

/// **T-125-3, «WM_ENDSESSION — штатный выход».** The end by the program's own road writes
/// «running no», and the next start finds nothing abnormal. `app` calls [`blackbox::end`] for
/// `WM_ENDSESSION` at the UI window (`end_the_journal_with_the_session`, the source test of
/// `app`) and at the end of the UI thread.
#[test]
fn the_end_of_the_session_is_a_normal_end() {
    let _gate = session();
    let folder = a_folder("box-end");
    blackbox::open(&folder, 19045).expect("the black box");
    blackbox::end().expect("the end");
    let text = std::fs::read_to_string(folder.join(blackbox::FILE_NAME)).expect("the box");
    assert!(
        text.contains("running no"),
        "the end did not write running no:\n{text}"
    );

    let opened = blackbox::open(&folder, 19045).expect("the next start");
    blackbox::forget();
    assert!(
        !opened.abnormal,
        "a normal end was taken for an abnormal one"
    );
    assert!(!opened.show_window);
    std::fs::remove_dir_all(&folder).expect("cleanup");
}

/// A run that never wrote «running no» — killed, out of memory, lost in a hibernation — is «ended
/// abnormally» at the next start, with how long it ran; the box remembers it after that run ends
/// normally, for seven days and not one more.
#[test]
fn a_run_that_did_not_end_is_remembered_for_a_week() {
    let now = noon();
    let old = "running yes\r\nversion 1.9.0\r\nwindows 19045\r\nstarted 2026-12-04 08:00:00.000\r\n\
               alive 2026-12-04 10:00:00.000\r\nmark 2026-12-04 09:00:00.000 power suspend\r\n";

    let (opened, previous, shown) = blackbox::read_previous(old, now);
    assert!(opened.abnormal && opened.show_window && !opened.crashed);
    assert_eq!(opened.ran_ms, 2 * 3_600_000);
    assert_eq!(shown, None);
    assert!(previous.starts_with("previous ended abnormally, noticed 2026-12-04 12:00:00.000"));
    assert!(previous.contains("previous mark 2026-12-04 09:00:00.000 power suspend"));

    // The next run ended normally: its box keeps the previous lines.
    let clean = format!("running no\r\nstarted 2026-12-04 12:00:00.000\r\n{previous}");
    let six_days = LocalMs(now.0 + 6 * DAY_MS);
    let (opened, kept, _) = blackbox::read_previous(&clean, six_days);
    assert!(!opened.abnormal && !opened.show_window);
    assert_eq!(
        kept, previous,
        "the remembered end was lost within the week"
    );

    let eight_days = LocalMs(now.0 + 8 * DAY_MS);
    let (_, kept, _) = blackbox::read_previous(&clean, eight_days);
    assert!(
        kept.is_empty(),
        "the remembered end outlived the week: {kept}"
    );
}

/// **208.266, «не чаще раза в сутки».** A second abnormal end within a day of the window does not
/// show it again; a day later it does.
#[test]
fn the_window_shows_not_more_often_than_once_a_day() {
    let now = noon();
    let old = |shown: &str| {
        format!(
            "running yes\r\nstarted 2026-12-04 11:00:00.000\r\nalive 2026-12-04 11:30:00.000\r\nwindow {shown}\r\n"
        )
    };
    let (soon, _, _) = blackbox::read_previous(&old("2026-12-04 08:00:00.000"), now);
    assert!(soon.abnormal && !soon.show_window);
    let (later, _, _) = blackbox::read_previous(&old("2026-12-03 11:59:59.999"), now);
    assert!(later.abnormal && later.show_window);
}

// ---------------------------------------------------------------------------------------
// A week — решение 208.264 (2), 208.265
// ---------------------------------------------------------------------------------------

/// **T-125-3, «старше 7 дней удалено».** The clock is put at noon of 2026-12-04: a line of eight
/// days ago goes, a line of six days ago and a line of seven days ago to the millisecond stay, and
/// so does today's. The text the cut keeps is the text it was given, line for line.
#[test]
fn lines_older_than_a_week_leave_the_file() {
    let now = noon();
    let eight = line_at(LocalMs(now.0 - 8 * DAY_MS), "eight days ago");
    let seven = line_at(
        LocalMs(now.0 - KEEP_DAYS * DAY_MS),
        "seven days ago to the millisecond",
    );
    let six = line_at(LocalMs(now.0 - 6 * DAY_MS), "six days ago");
    let today = line_at(now, "today");
    let text = format!("{eight}{seven}{six}{today}");

    let kept = trimmed(&text, now).expect("the line of eight days ago must go");

    assert_eq!(kept, format!("{seven}{six}{today}"));
    assert!(
        trimmed(&kept, now).is_none(),
        "a second cut must find nothing to do"
    );
}

/// The same through the files: the cut at start-up rewrites the current part without the old
/// lines, removes a part before it that held nothing younger than a week, and leaves a fresh file
/// alone.
#[test]
fn the_cut_rewrites_both_parts_and_leaves_a_fresh_one_alone() {
    let folder = a_folder("week-file");
    std::fs::create_dir_all(&folder).expect("the folder");
    let path = folder.join(diag::LOG_FILE_NAME);
    let before = folder.join(PREVIOUS_FILE_NAME);
    let now = noon();
    let old = line_at(LocalMs(now.0 - 10 * DAY_MS), "ten days ago");
    let fresh = line_at(LocalMs(now.0 - DAY_MS), "yesterday");
    std::fs::write(&path, format!("{old}{fresh}")).expect("the file");
    std::fs::write(&before, old.repeat(3)).expect("the part before");

    disk::trim_folder(&folder, now).expect("the cut");
    assert_eq!(std::fs::read_to_string(&path).expect("the file"), fresh);
    assert!(!before.exists(), "a part with nothing of the week stayed");
    assert!(!disk::trim_file(&path, now).expect("the second cut"));

    std::fs::remove_dir_all(&folder).expect("cleanup");
}

/// The head of a line and the clock: a moment written is the moment read back, across the turn of
/// a year and a leap day; a line with no moment at its head is not taken for one.
#[test]
fn a_stamp_reads_back_as_the_moment_it_was_written() {
    for (y, m, d) in [(2026, 12, 31), (2027, 1, 1), (2028, 2, 29), (1999, 3, 1)] {
        let at = LocalMs(
            disk::days_from_civil(y, m, d) * DAY_MS + 23 * 3_600_000 + 59 * 60_000 + 59_999,
        );
        let text = stamp_text(at);
        assert_eq!(parse_stamp(&text), Some(at), "{text}");
        assert_eq!(
            disk::civil_from_days(disk::days_from_civil(y, m, d)),
            (y, m, d)
        );
    }
    assert_eq!(stamp_text(noon()), "2026-12-04 12:00:00.000");
    assert_eq!(parse_stamp("Lang Switcher diagnostic journal"), None);
    assert_eq!(parse_stamp("2026-13-04 12:00:00.000  journal"), None);
}

// ---------------------------------------------------------------------------------------
// The limit — 2 × 256 KB
// ---------------------------------------------------------------------------------------

/// **T-125-3, «предел 512 КБ».** Appends of today's lines far past the limit: the current part
/// never passes [`PART_BYTES`], the part before takes its place when it is full, and the two never
/// hold more than [`LIMIT_BYTES`]; the newest line is always at the end of the current part.
#[test]
fn two_parts_never_hold_more_than_512_kb() {
    let folder = a_folder("limit");
    let now = noon();
    let mut largest = 0;
    for n in 0..300 {
        let chunk: String = (0..40)
            .map(|k| line_at(now, &format!("storm line {n:05}-{k:02}")))
            .collect();
        disk::append(&folder, &chunk, false).expect("the append");
        largest = largest.max(disk::folder_bytes(&folder));
        let current = std::fs::metadata(folder.join(diag::LOG_FILE_NAME))
            .expect("the current part")
            .len();
        assert!(
            current <= PART_BYTES as u64,
            "the current part is {current}"
        );
    }
    let current = std::fs::read_to_string(folder.join(diag::LOG_FILE_NAME)).expect("the part");
    assert!(current.ends_with(&line_at(now, "storm line 00299-39")));
    assert!(folder.join(PREVIOUS_FILE_NAME).is_file(), "no part before");
    assert!(largest <= LIMIT_BYTES as u64, "{largest} bytes together");

    // A single text longer than a part keeps its tail, from the head of a line.
    let huge: String = (0..10_000)
        .map(|k| line_at(now, &format!("huge {k:05}")))
        .collect();
    disk::append(&folder, &huge, true).expect("the huge append");
    let current = std::fs::read_to_string(folder.join(diag::LOG_FILE_NAME)).expect("the part");
    assert!(current.len() <= PART_BYTES && parse_stamp(&current).is_some());
    assert!(disk::folder_bytes(&folder) <= LIMIT_BYTES as u64);
    std::fs::remove_dir_all(&folder).expect("cleanup");
}

// ---------------------------------------------------------------------------------------
// The three layers against a loop — ТЗ Э125 п. 7
// ---------------------------------------------------------------------------------------

/// **The fold.** A thousand equal entries in a row are one line «×1000, first–last»; a different
/// pair breaks the run.
#[test]
fn equal_entries_in_a_row_are_one_line() {
    let mut limiter = Limiter::new();
    let mut out = Vec::new();
    for n in 0..1000u32 {
        limiter.push(
            an_event(u64::from(n), 5000 + n, "SetWindowsHookExW (watchdog)"),
            &mut out,
        );
    }
    limiter.push(an_event(1000, 7000, diag::POWER_SUSPEND), &mut out);
    limiter.finish(&mut out);

    assert_eq!(out.len(), 2, "{out:?}");
    match out[0] {
        Out::Line {
            count,
            last_at,
            first,
            ..
        } => {
            assert_eq!((count, first.at_ms, last_at), (1000, 5000, 5999));
        }
        other @ Out::Storm { .. } => panic!("{other:?}"),
    }
    let (text, _) = disk::render(
        0,
        noon(),
        8000,
        &[
            an_event(0, 5000, "SetWindowsHookExW (watchdog)"),
            an_event(1, 5999, "SetWindowsHookExW (watchdog)"),
        ],
        &mut Limiter::new(),
        disk::Flush::Last,
    );
    assert!(
        text.contains("×2, 2026-12-04 11:59:57.000–2026-12-04 11:59:57.999"),
        "{text}"
    );
}

/// **The rate.** Two operations taking turns — no fold — a hundred times a second for a minute:
/// each writes twenty lines at once and then one a second, and the next line it writes says how
/// many were held back.
#[test]
fn an_operation_writes_twenty_at_once_and_then_one_a_second() {
    let mut limiter = Limiter::new();
    let mut out = Vec::new();
    let names = [diag::POWER_SUSPEND, diag::POWER_RESUME_AUTOMATIC];
    for n in 0..6000u32 {
        limiter.push(
            an_event(u64::from(n), n * 10, names[(n % 2) as usize]),
            &mut out,
        );
    }
    limiter.finish(&mut out);

    let lines_of = |name: &str| {
        out.iter()
            .filter(|item| matches!(item, Out::Line { first, .. } if first.operation == Operation::from_name(name)))
            .count()
    };
    // 20 at once, then one a second over the minute: about 20 + 59.
    for name in names {
        let lines = lines_of(name);
        assert!((75..=82).contains(&lines), "{name}: {lines} lines");
    }
    let held: u32 = out
        .iter()
        .map(|item| match item {
            Out::Line { held_back, .. } => *held_back,
            Out::Storm { .. } => 0,
        })
        .sum();
    assert!(held > 5000, "the rate held back {held}");
}

/// **The storm.** Three hundred operations, each a line a few times a minute — no fold, no rate —
/// for ten minutes, then silence: not more than [`limit::STORM_LINES`] lines in any minute, then
/// one line «storm, operation X, suppressed N» after [`limit::QUIET_MS`] of silence.
#[test]
fn a_storm_stops_the_disk_until_a_minute_of_silence() {
    let names: Vec<&str> = lang_switcher::diag::operation_names().take(300).collect();
    assert!(
        names.len() >= 100,
        "the vocabulary is too small for the test"
    );
    let mut limiter = Limiter::new();
    let mut out = Vec::new();
    let mut lines_at = Vec::new();
    for (ordinal, ms) in (0..600_000u32).step_by(50).enumerate() {
        let name = names[ordinal % names.len()];
        limiter.push(an_event(ordinal as u64, ms, name), &mut out);
        for item in out.drain(..) {
            if let Out::Line { first, .. } = item {
                lines_at.push(first.at_ms);
            } else {
                panic!("a storm line in the middle of the storm: {item:?}");
            }
        }
    }
    // Silence: the look of the timer a minute after the last entry ends the storm.
    limiter.flush(600_000 + limit::QUIET_MS, &mut out);

    let worst = lines_at
        .iter()
        .map(|&start| {
            lines_at
                .iter()
                .filter(|&&at| at >= start && at < start + 60_000)
                .count()
        })
        .max()
        .unwrap_or(0);
    assert!(worst <= limit::STORM_LINES, "{worst} lines in a minute");
    match out.as_slice() {
        [Out::Storm { suppressed, .. }] => {
            assert!(*suppressed > 10_000, "suppressed {suppressed}");
        }
        other => panic!("no storm line: {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------
// The instrument — the storm with the guard (208.265: «замер шквала повторить»)
// ---------------------------------------------------------------------------------------

/// **The instrument of T-125-3.** A failure loop through the whole pipeline — the ring's entries
/// rendered by [`disk::render`] through one guard and appended to the two parts every 30 s — for
/// two hours: forty operations in turn, a thousand entries a second, the ring's capacity per look.
/// Prints the most lines in a minute on the disk, the storm lines, the size of the files and of the
/// box. The assertions are the bounds of 208.265.
#[test]
fn the_instrument_of_a_storm_with_the_guard() {
    let _gate = session();
    let folder = a_folder("storm");
    let names: Vec<&str> = lang_switcher::diag::operation_names().take(40).collect();
    let now = noon();
    let mut limiter = Limiter::new();
    let mut written = 0u64;
    let mut per_minute = std::collections::BTreeMap::<i64, usize>::new();

    for look in 0..240u32 {
        let end = (look + 1) * 30_000;
        // What the ring holds at the look: its last CAPACITY entries of the interval.
        let first_ms = end - diag::CAPACITY as u32;
        let events: Vec<Event> = (first_ms..end)
            .map(|ms| an_event(u64::from(ms), ms, names[ms as usize % names.len()]))
            .collect();
        let from = events[0].ordinal;
        let (text, _) = disk::render(
            from,
            LocalMs(now.0 + i64::from(end)),
            end,
            &events,
            &mut limiter,
            disk::Flush::Look,
        );
        for line in text.lines() {
            if let Some(at) = parse_stamp(line) {
                *per_minute.entry(at.0.div_euclid(60_000)).or_default() += 1;
            }
        }
        written += text.len() as u64;
        disk::append(&folder, &text, false).expect("the append");
    }
    // The end of the session: what the guard still holds — the storm under way — is written.
    let (last, _) = disk::render(
        u64::from(240 * 30_000u32),
        LocalMs(now.0 + 240 * 30_000),
        240 * 30_000,
        &[],
        &mut limiter,
        disk::Flush::Last,
    );
    disk::append(&folder, &last, true).expect("the last append");
    let journal = std::fs::read_to_string(folder.join(diag::LOG_FILE_NAME)).unwrap_or_default();
    let storms = journal.matches("storm, operation ").count();
    let storm_line = journal
        .lines()
        .find(|line| line.contains("storm, operation "))
        .unwrap_or("")
        .to_owned();
    println!("E125 instrument: the storm line — {storm_line}");
    assert_eq!(storms, 1, "{journal}");
    let worst = per_minute.values().copied().max().unwrap_or(0);
    let bytes = disk::folder_bytes(&folder);

    blackbox::open(&folder, 19045).expect("the box");
    for mark in Mark::ALL {
        blackbox::note(mark);
    }
    blackbox::alive().expect("the box");
    let box_bytes = std::fs::metadata(folder.join(blackbox::FILE_NAME))
        .expect("the box")
        .len();
    blackbox::forget();

    println!(
        "E125 instrument: storm of 2 h (1000 entries/s, 40 operations) — at most {worst} lines a minute on the disk, \
         {storms} storm lines in the current part, {written} bytes rendered, files {bytes} bytes (limit {LIMIT_BYTES}); \
         black box {box_bytes} bytes"
    );
    assert!(worst <= limit::STORM_LINES + 2, "{worst} lines in a minute");
    assert!(bytes <= LIMIT_BYTES as u64);
    assert!(box_bytes <= blackbox::MAX_BYTES as u64);
    std::fs::remove_dir_all(&folder).expect("cleanup");
}

/// **The instrument of an ordinary day** (ТЗ Э125 п. 10, «строки в сутки»): 200 conversions of
/// which 50 through the selection, sleep and waking twice, a lock and an unlock twice, a start and
/// an exit. Typed conversions write nothing: the path of the typing buffer records only failures.
#[test]
fn the_instrument_of_an_ordinary_day() {
    let mut day = String::new();
    day.push_str(&own_line(noon(), "program started 2.0.0, Windows 19045"));
    let span = Span::begin();
    let press = Event {
        millis: span.end(),
        ..an_event(1, 1, lang_switcher::selection::PRESS_CONVERTED_RESTORED)
    };
    for _ in 0..50 {
        day.push_str(&disk::event_line(noon(), &press));
    }
    for _ in 0..2 {
        for name in [
            diag::POWER_SUSPEND,
            diag::POWER_RESUME_AUTOMATIC,
            diag::HOOK_REINSTALLED_POWER_RESUME,
            diag::SESSION_LOCKED,
            diag::SESSION_UNLOCKED,
            diag::HOOK_REINSTALLED_SESSION_CHANGE,
            diag::HOOK_REINSTALLED_SESSION_CHANGE,
        ] {
            day.push_str(&disk::event_line(noon(), &an_event(1, 1, name)));
        }
    }
    day.push_str(&own_line(noon(), "program exited normally"));
    let lines = day.lines().count();

    println!(
        "E125 instrument: ordinary day — {lines} lines, {} bytes; a week — {} bytes of {LIMIT_BYTES}",
        day.len(),
        day.len() * 7
    );
    assert!(lines < 100 && day.len() < 16 * 1024);
    assert!(
        day.len() * 7 < PART_BYTES,
        "an ordinary week must fit one part"
    );
}

// ---------------------------------------------------------------------------------------
// SEC-07 and NFR-03 — the new names and the write path
// ---------------------------------------------------------------------------------------

/// **T-125-4, the dictionary of SEC-07.** Every name stage E125 records through the ring is a
/// constant, and every one of them is a row of the closed vocabulary — none answers «unlisted»;
/// every mark of the black box is one of them.
#[test]
fn every_new_name_is_a_row_of_the_vocabulary() {
    use lang_switcher::selection as s;
    let names = [
        diag::POWER_SUSPEND,
        diag::POWER_RESUME_AUTOMATIC,
        diag::POWER_RESUME_BY_USER,
        diag::SESSION_LOCKED,
        diag::SESSION_UNLOCKED,
        diag::HOOK_REINSTALLED_DESKTOP_SWITCH,
        diag::HOOK_REINSTALLED_SESSION_CHANGE,
        diag::HOOK_REINSTALLED_POWER_RESUME,
        diag::HOOK_REINSTALLED_WAS_GONE,
        s::PRESS_CONVERTED_RESTORED,
        s::PRESS_CONVERTED_RESTORE_SKIPPED,
        s::PRESS_CONVERTED_RESTORE_FAILED,
        s::PRESS_NO_SELECTION,
        s::PRESS_REFUSED_CLIPBOARD,
        s::PRESS_REFUSED_NO_TEXT,
        s::PRESS_REFUSED_NO_DIRECTION,
        s::PRESS_REFUSED_NO_PLAN,
        s::PRESS_SYMBOLS_NONE,
        s::PRESS_CASE_NONE,
    ];
    for name in names {
        let operation = Operation::from_name(name);
        assert_ne!(
            operation,
            Operation::UNLISTED,
            "«{name}» is not in the vocabulary"
        );
        assert_eq!(operation.name(), name);
    }
    for mark in Mark::ALL {
        assert!(names.contains(&mark.name()), "{mark:?}");
    }
}

/// **T-125-4, NFR-03.** Recording an entry with milliseconds `diag` measured, and taking a mark of
/// the black box — what the input thread does when it puts the hook back — allocate nothing.
#[test]
fn recording_and_a_mark_of_the_box_do_not_allocate() {
    let _gate = session();
    let folder = a_folder("alloc");
    blackbox::open(&folder, 19045).expect("the box");
    let operation = Operation::from_name(lang_switcher::selection::PRESS_NO_SELECTION);

    let allocations = allocations_during(|| {
        for _ in 0..100 {
            let span = Span::begin();
            diag::record_ms(operation, OsCode::NONE, span.end());
            blackbox::note(Mark::HookWasGone);
        }
    });
    blackbox::forget();

    assert_eq!(
        allocations, 0,
        "the write path allocated {allocations} times"
    );
    std::fs::remove_dir_all(&folder).expect("cleanup");
}

// ---------------------------------------------------------------------------------------
// The breakage experiments — a real panic, a real exception, and the next start (T-125-4)
// ---------------------------------------------------------------------------------------

/// The variable that makes a child half run, and names the folder of its `%APPDATA%`.
const CHILD: &str = "LS_E125_CRASHING_RUN";

/// The folder of the program inside the `%APPDATA%` a child was given.
fn child_folder() -> Option<PathBuf> {
    std::env::var(CHILD)
        .ok()
        .map(|app_data| PathBuf::from(app_data).join("Lang_Switcher"))
}

/// Runs the ignored test `name` of this image in a process of its own with `%APPDATA%` under
/// `root`. Answers whether it succeeded.
fn run_child(name: &str, root: &Path) -> bool {
    std::process::Command::new(std::env::current_exe().expect("the test image"))
        .args(["--exact", name, "--include-ignored", "--test-threads", "1"])
        .env(CHILD, root)
        .env("APPDATA", root)
        .output()
        .expect("the child run")
        .status
        .success()
}

/// **The child half of the panic experiment**: the box open, the full journal on, **the
/// program's own panic hook** (`app::install_panic_hook`), and a panic whose message must not
/// reach a file.
#[test]
#[ignore = "the child half of a breakage experiment; run by its parent"]
fn a_crashing_run() {
    let Some(folder) = child_folder() else {
        return;
    };
    diag::init();
    blackbox::open(&folder, 19045).expect("the box");
    diag::set_log_enabled(true);
    disk::open_session(&folder, "9.9.9", "19045").expect("the session");
    lang_switcher::app::install_panic_hook();

    panic!("SECRET-MESSAGE-OF-THE-PANIC");
}

/// **T-125-4, the breakage experiment of the ТЗ:** «паника в тестовой сборке оставляет след и
/// отметку «не штатно» при следующем старте». The child process opens the box and the journal,
/// panics through the program's hook and dies; this process — the next start — finds the trace
/// (the place, the thread, **not the message**) in the box and in the journal, and the box says
/// the previous run ended abnormally.
#[test]
fn a_panic_leaves_its_trace_and_the_next_start_says_so() {
    let _gate = session();
    let root = a_folder("panic");
    std::fs::create_dir_all(&root).expect("the folder");
    let folder = root.join("Lang_Switcher");

    assert!(
        !run_child("a_crashing_run", &root),
        "the crashing run did not crash"
    );

    let the_box = std::fs::read_to_string(folder.join(blackbox::FILE_NAME)).expect("the box");
    let journal = std::fs::read_to_string(folder.join(diag::LOG_FILE_NAME)).expect("the journal");
    for (name, text) in [("box", &the_box), ("journal", &journal)] {
        assert!(
            text.contains("panic at tests"),
            "no trace in the {name}:\n{text}"
        );
        assert!(
            text.contains(", thread a_crashing_run"),
            "no thread in the {name}:\n{text}"
        );
        assert!(
            !text.contains("SECRET-MESSAGE"),
            "the message reached the {name}"
        );
    }
    assert!(the_box.contains("running yes"), "{the_box}");
    assert!(
        journal.contains("program started 9.9.9, Windows 19045"),
        "{journal}"
    );

    let opened = blackbox::open(&folder, 19045).expect("the next start");
    diag::set_log_enabled(true);
    disk::open_session(&folder, "9.9.9", "19045").expect("the next journal");
    disk::stop_session();
    let next = std::fs::read_to_string(folder.join(diag::LOG_FILE_NAME)).expect("the journal");
    blackbox::forget();

    assert!(
        opened.abnormal && opened.crashed && opened.show_window,
        "{opened:?}"
    );
    let remembered = std::fs::read_to_string(folder.join(blackbox::FILE_NAME)).expect("the box");
    assert!(
        remembered.contains("previous ended abnormally") && remembered.contains("previous crash "),
        "the box of the next run does not remember the crash:\n{remembered}"
    );
    assert!(
        next.contains("previous run ended abnormally, ran ")
            && next.contains("crash trace in the black box"),
        "the next start did not say it:\n{next}"
    );
    std::fs::remove_dir_all(&root).expect("cleanup");
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetErrorMode(mode: u32) -> u32;
}

/// **The child half of the exception experiment**: the box open and the full journal **off**,
/// the program's hooks — and an access violation nothing handles. The dialog of Windows Error
/// Reporting is switched off for this process (`SEM_NOGPFAULTERRORBOX`), so the test does not
/// wait for a person.
#[test]
#[ignore = "the child half of a breakage experiment; run by its parent"]
fn an_access_violation_run() {
    let Some(folder) = child_folder() else {
        return;
    };
    diag::init();
    blackbox::open(&folder, 19045).expect("the box");
    lang_switcher::app::install_panic_hook();
    // SAFETY: changes the error mode of this child process only.
    unsafe { SetErrorMode(0x0002 | 0x0001) };

    // SAFETY: none — the point of the experiment is the access violation.
    unsafe { core::ptr::null_mut::<u32>().write_volatile(0x125) };
}

/// **T-125-4, the exception of Windows**: «необработанное исключение — код и смещение в модуле».
/// The child dies of an access violation with the full journal off; its box holds the code
/// `0xC0000005` and the offset in the image, written by the filter without allocation, and there
/// is no other file.
#[test]
fn an_unhandled_exception_leaves_its_code_in_the_box() {
    let _gate = session();
    let root = a_folder("exception");
    std::fs::create_dir_all(&root).expect("the folder");
    let folder = root.join("Lang_Switcher");

    assert!(
        !run_child("an_access_violation_run", &root),
        "the run did not die"
    );

    let the_box = std::fs::read_to_string(folder.join(blackbox::FILE_NAME)).expect("the box");
    assert!(
        the_box.contains("unhandled exception 0xC0000005 at LangSwitcher.exe+0x"),
        "no trace of the exception:\n{the_box}"
    );
    assert_eq!(files_in(&folder), vec![blackbox::FILE_NAME.to_owned()]);
    std::fs::remove_dir_all(&root).expect("cleanup");
}

// ---------------------------------------------------------------------------------------
// The letter — T-125-6
// ---------------------------------------------------------------------------------------

/// **T-125-6.** The tail of the file for the letter starts at the head of a whole line and is no
/// longer than asked — also when the cut falls inside a character of two bytes; and its bound
/// leaves the body inside the 256 KB the site accepts (решение 199.7) with the dump of the ring
/// beside it (≈ 105 KB) and every line end doubled by JSON.
#[test]
fn the_tail_for_the_letter_is_whole_lines_and_fits_the_body() {
    let now = noon();
    let text: String = (0..3000)
        .map(|n| line_at(now, &format!("line {n:05} ×–")))
        .collect();

    for max in [10_000, 10_001, 10_002, 10_003] {
        let tail = disk::tail_of(&text, max);
        assert!(tail.len() <= max);
        assert!(
            parse_stamp(tail).is_some(),
            "the tail must start at the head of a line"
        );
        assert!(tail.ends_with(&line_at(now, "line 02999 ×–")));
    }
    assert_eq!(disk::tail_of("short\r\n", 10_000), "short\r\n");

    let lines = disk::LETTER_TAIL_BYTES / 60;
    let worst = 110 * 1024 + disk::LETTER_TAIL_BYTES + 2 * lines + 4 * 1024;
    assert!(worst < 256 * 1024, "the letter could reach {worst} bytes");
}
