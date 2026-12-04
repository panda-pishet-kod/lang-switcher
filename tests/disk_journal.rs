//! Integration tests for **stage E125** — the journal kept on the disk (tasks T-125-3, T-125-4;
//! ТЗ Э125 п. 4–7).
//!
//! What they hold, in the order of the ТЗ:
//!
//! * the guard of the stage — a journal that is off creates no file and no folder, whatever is
//!   asked of the module that writes it;
//! * a week and no more — lines older than seven days leave the file, with the clock put where
//!   the test wants it (`LocalMs` is a number, `trimmed` takes «now» as an argument);
//! * the ceiling of two megabytes — a storm loses its oldest lines first;
//! * the instrument of lines and bytes a day (`--nocapture` prints them);
//! * the new names are constants of the closed vocabulary (SEC-07), and recording one with its
//!   milliseconds does not allocate (NFR-03 — the ring's promise for the input thread);
//! * a real panic, in a child process with the program's own panic hook, leaves its trace in the
//!   file, and the next start says the previous run ended abnormally.

use core::alloc::{GlobalAlloc, Layout};
use core::cell::Cell;
use std::alloc::System;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use lang_switcher::diag::disk::{
    self, CEILING_BYTES, DAY_MS, KEEP_DAYS, LocalMs, TRIM_TO_BYTES, own_line, parse_stamp,
    stamp_text, trimmed,
};
use lang_switcher::diag::{self, Event, Millis, Operation, OsCode};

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

/// The session of the disk journal is one per process: tests that open it go one at a time.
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

// ---------------------------------------------------------------------------------------
// The guard of the stage — off creates nothing
// ---------------------------------------------------------------------------------------

/// **The guard of stage E125** (ТЗ Э125 п. 3, «Сторож этапа»): with the journal off — no session
/// opened, which is what `app::sync_disk_journal` does when `[diagnostics] log_enabled` is false —
/// every door of the module that writes the file stays shut: the timer's look, the flush before a
/// sleep, the end of the session, its stop and the trace of a crash create nothing, not even the
/// folder. As at `df30cf3`, where the only file of the journal was the dump at exit with the
/// journal on.
#[test]
fn a_journal_that_is_off_creates_no_file_and_no_folder() {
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
    disk::stop_session(&folder);
    disk::crash_line(&folder, "panic at nowhere:0, thread none");

    diag::set_log_enabled(false);
    let target = folder.join(diag::LOG_FILE_NAME);
    assert!(!diag::dump_on_shutdown_to(&target));

    assert!(
        !folder.exists(),
        "the journal is off and something was created at {}",
        folder.display()
    );
}

// ---------------------------------------------------------------------------------------
// A week — решение 208.264 (2)
// ---------------------------------------------------------------------------------------

/// **T-125-3, «старше недели удалено».** The clock is put at noon of 2026-12-04: a line of eight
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

    let kept = trimmed(&text, now, 0).expect("the line of eight days ago must go");

    assert_eq!(kept, format!("{seven}{six}{today}"));
    assert!(
        trimmed(&kept, now, 0).is_none(),
        "a second cut must find nothing to do"
    );
}

/// The same through the file: the cut at start-up (`trim_file`) rewrites the file without the old
/// lines, and a file with nothing old is left untouched.
#[test]
fn the_cut_rewrites_the_file_and_leaves_a_fresh_one_alone() {
    let folder = a_folder("week-file");
    std::fs::create_dir_all(&folder).expect("the folder");
    let path = folder.join("diag.log");
    let now = noon();
    let old = line_at(LocalMs(now.0 - 10 * DAY_MS), "ten days ago");
    let fresh = line_at(LocalMs(now.0 - DAY_MS), "yesterday");
    std::fs::write(&path, format!("{old}{fresh}")).expect("the file");

    assert!(disk::trim_file(&path, now, 0).expect("the cut"));
    assert_eq!(std::fs::read_to_string(&path).expect("the file"), fresh);
    assert!(!disk::trim_file(&path, now, 0).expect("the second cut"));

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
// The ceiling — ТЗ Э125 п. 5
// ---------------------------------------------------------------------------------------

/// **T-125-3, the insurance ceiling.** A storm of today's lines over two megabytes: the cut keeps
/// the newest, at most three quarters of the ceiling with the room for the append, and starts at
/// the head of a whole line.
#[test]
fn a_storm_over_the_ceiling_loses_its_oldest_lines_first() {
    let now = noon();
    let mut text = String::new();
    let mut n = 0u32;
    while text.len() <= CEILING_BYTES + 100_000 {
        text.push_str(&line_at(
            LocalMs(now.0 - 3_600_000 + i64::from(n)),
            &format!("storm line {n:07}"),
        ));
        n += 1;
    }
    let room = 10_000;

    let kept = trimmed(&text, now, room).expect("over the ceiling the cut must happen");

    assert!(
        kept.len() + room <= TRIM_TO_BYTES,
        "kept {} with room {room}",
        kept.len()
    );
    assert!(
        parse_stamp(&kept).is_some(),
        "the kept text must start at the head of a line"
    );
    assert!(kept.ends_with(&line_at(
        LocalMs(now.0 - 3_600_000 + i64::from(n - 1)),
        &format!("storm line {:07}", n - 1)
    )));
    assert!(
        !kept.contains("storm line 0000000"),
        "the oldest line of the storm is still there"
    );
}

/// The same through `append`: a file at the ceiling gets the new lines and stays under it.
#[test]
fn an_append_over_the_ceiling_cuts_the_file_first() {
    let folder = a_folder("ceiling-file");
    std::fs::create_dir_all(&folder).expect("the folder");
    let path = folder.join("diag.log");
    let now = noon();
    let line = line_at(now, "storm");
    std::fs::write(&path, line.repeat(CEILING_BYTES / line.len())).expect("the file");

    disk::append(&path, &line_at(now, "the newest"), now).expect("the append");

    let after = std::fs::read_to_string(&path).expect("the file");
    assert!(
        after.len() <= TRIM_TO_BYTES,
        "{} bytes after the append",
        after.len()
    );
    assert!(after.ends_with(&line_at(now, "the newest")));

    std::fs::remove_dir_all(&folder).expect("cleanup");
}

// ---------------------------------------------------------------------------------------
// The instrument — lines and bytes a day (ТЗ Э125 п. 5)
// ---------------------------------------------------------------------------------------

/// A line of the ring as the file gets it.
fn a_line(name: &str, millis: bool) -> String {
    let started = std::time::Instant::now();
    let event = Event {
        ordinal: 1,
        at_ms: 1,
        operation: Operation::from_name(name),
        code: OsCode::NONE,
        millis: if millis {
            Millis::between(started, started + std::time::Duration::from_millis(37))
        } else {
            Millis::NONE
        },
    };
    disk::event_line(noon(), &event)
}

/// **The instrument of T-125-3** (ТЗ Э125 п. 5): lines and bytes a day — an ordinary day (200
/// conversions of which 50 through the selection, sleep and waking twice, a lock and an unlock
/// twice, a start and an exit) and a storm (a failure recorded every 10 ms all day, held by the
/// ceiling). Typed conversions write nothing: the path of the typing buffer records only failures.
/// Run with `--nocapture` to read the numbers; the assertions are the bounds the ТЗ implies.
#[test]
fn the_instrument_prints_lines_and_bytes_a_day() {
    let mut day = String::new();
    day.push_str(&own_line(noon(), "program started 2.0.0, Windows 19045"));
    for _ in 0..50 {
        day.push_str(&a_line(
            lang_switcher::selection::PRESS_CONVERTED_RESTORED,
            true,
        ));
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
            day.push_str(&a_line(name, false));
        }
    }
    day.push_str(&own_line(noon(), "program exited normally"));
    let day_lines = day.lines().count();

    // A storm: a failure recorded every 10 ms. The ring holds 1024 entries, the file gets them once
    // a minute, so at most 1024 lines and one «entries lost» line reach the disk a minute.
    let storm_line = a_line("SetWindowsHookExW (watchdog)", false);
    let storm_lines_a_minute = diag::CAPACITY + 1;
    let storm_lines_a_day = storm_lines_a_minute * 1440;
    let storm_bytes_a_day = storm_lines_a_day * storm_line.len();
    let kept_lines = CEILING_BYTES / storm_line.len();

    println!(
        "E125 instrument: ordinary day — {day_lines} lines, {} bytes; a week — {} bytes",
        day.len(),
        day.len() * 7
    );
    println!(
        "E125 instrument: storm (a failure every 10 ms; {storm_lines_a_minute} lines a minute reach the disk) — {storm_lines_a_day} lines, \
         {storm_bytes_a_day} bytes a day without the ceiling; with it at most {CEILING_BYTES} bytes, {kept_lines} lines, the last {} minutes",
        kept_lines / storm_lines_a_minute
    );

    assert!(
        day_lines < 100 && day.len() < 16 * 1024,
        "an ordinary day is {} lines, {} bytes",
        day_lines,
        day.len()
    );
    assert!(
        day.len() * 7 < TRIM_TO_BYTES,
        "an ordinary week must not reach the ceiling"
    );
}

// ---------------------------------------------------------------------------------------
// SEC-07 and NFR-03 — the new names and the write path
// ---------------------------------------------------------------------------------------

/// **T-125-4, the dictionary of SEC-07.** Every name stage E125 records through the ring is a
/// constant, and every one of them is a row of the closed vocabulary — none answers «unlisted».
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
}

/// **T-125-4, NFR-03.** Recording an entry with its milliseconds allocates nothing — the promise
/// the ring makes to the input thread holds for the new field too.
#[test]
fn recording_with_milliseconds_does_not_allocate() {
    let operation = Operation::from_name(lang_switcher::selection::PRESS_NO_SELECTION);
    let started = std::time::Instant::now();
    let millis = Millis::since(started);

    let allocations = allocations_during(|| {
        for _ in 0..100 {
            diag::record_ms(operation, OsCode::NONE, millis);
        }
    });

    assert_eq!(
        allocations, 0,
        "recording with milliseconds allocated {allocations} times"
    );
}

// ---------------------------------------------------------------------------------------
// The breakage experiment — a real panic and the next start (T-125-4)
// ---------------------------------------------------------------------------------------

/// The variable that makes [`a_crashing_run`] crash, and names the folder of its `%APPDATA%`.
const CHILD: &str = "LS_E125_CRASHING_RUN";

/// **The child half of the experiment** — run only by [`a_panic_leaves_its_trace_and_the_next_start_says_so`]
/// in a process of its own (`%APPDATA%` moved under `%TEMP%`): the journal on, the session open,
/// **the program's own panic hook** (`app::install_panic_hook`), and a panic whose message must not
/// reach the file.
#[test]
#[ignore = "the child half of the breakage experiment; run by its parent"]
fn a_crashing_run() {
    let Ok(app_data) = std::env::var(CHILD) else {
        return;
    };
    let folder = PathBuf::from(app_data).join("Lang_Switcher");
    diag::init();
    diag::set_log_enabled(true);
    disk::open_session(&folder, "9.9.9", "19045").expect("the session");
    lang_switcher::app::install_panic_hook();

    panic!("SECRET-MESSAGE-OF-THE-PANIC");
}

/// **T-125-4, the breakage experiment of the ТЗ:** «паника в тестовой сборке оставляет след и
/// отметку «не штатно» при следующем старте». The child process opens the journal, panics through
/// the program's hook and dies; this process — the next start — opens the same folder and finds
/// the trace (the place, the thread, **not the message**) and writes «previous run ended
/// abnormally».
#[test]
fn a_panic_leaves_its_trace_and_the_next_start_says_so() {
    let _gate = session();
    let root = a_folder("panic");
    std::fs::create_dir_all(&root).expect("the folder");
    let folder = root.join("Lang_Switcher");

    let child = std::process::Command::new(std::env::current_exe().expect("the test image"))
        .args(["--exact", "a_crashing_run", "--include-ignored"])
        .env(CHILD, &root)
        .env("APPDATA", &root)
        .output()
        .expect("the child run");
    assert!(!child.status.success(), "the crashing run did not crash");

    let after_crash =
        std::fs::read_to_string(folder.join("diag.log")).expect("the journal of the crashed run");
    assert!(
        after_crash.contains("program started 9.9.9, Windows 19045"),
        "{after_crash}"
    );
    assert!(
        after_crash.contains("panic at tests"),
        "no trace of the panic:\n{after_crash}"
    );
    assert!(
        after_crash.contains(", thread a_crashing_run"),
        "the trace does not name the thread:\n{after_crash}"
    );
    assert!(
        !after_crash.contains("SECRET-MESSAGE"),
        "the message of the panic reached the file"
    );
    assert!(
        folder.join(disk::STATE_FILE_NAME).is_file(),
        "the crashed run left no state file"
    );

    disk::open_session(&folder, "9.9.9", "19045").expect("the next start");
    let next = std::fs::read_to_string(folder.join("diag.log")).expect("the journal");
    disk::stop_session(&folder);

    assert!(
        next.contains("previous run ended abnormally, ran "),
        "the next start did not say it:\n{next}"
    );
    std::fs::remove_dir_all(&root).expect("cleanup");
}

// ---------------------------------------------------------------------------------------
// The letter — T-125-6
// ---------------------------------------------------------------------------------------

/// **T-125-6.** The tail of the file for the letter starts at the head of a whole line and is no
/// longer than asked; and its bound leaves the body inside the 256 KB the site accepts (решение
/// 199.7) with the dump of the ring beside it (≈ 105 KB) and every line end doubled by JSON.
#[test]
fn the_tail_for_the_letter_is_whole_lines_and_fits_the_body() {
    let now = noon();
    let text: String = (0..3000)
        .map(|n| line_at(now, &format!("line {n:05}")))
        .collect();

    let tail = disk::tail_of(&text, 10_000);
    assert!(tail.len() <= 10_000);
    assert!(
        parse_stamp(tail).is_some(),
        "the tail must start at the head of a line"
    );
    assert!(tail.ends_with(&line_at(now, "line 02999")));
    assert_eq!(disk::tail_of("short\r\n", 10_000), "short\r\n");

    let lines = disk::LETTER_TAIL_BYTES / 60;
    let worst = 110 * 1024 + disk::LETTER_TAIL_BYTES + 2 * lines + 4 * 1024;
    assert!(worst < 256 * 1024, "the letter could reach {worst} bytes");
}
