//! The black box — **stage E125, task T-125-3** (решение 208.265 (1), ТЗ Э125 п. 5).
//!
//! # What it is
//!
//! One small file, `%APPDATA%\Lang_Switcher\` [`FILE_NAME`], kept **always and for everybody** —
//! the one file of the journal that does not wait for «Вести журнал». It is rewritten whole and
//! never grows: everything it may hold fits into [`MAX_BYTES`] (four kilobytes), and a line that
//! would not fit is not written.
//!
//! It answers one question the ring in memory cannot: **did the previous run end by its own road?**
//! The ring dies with the process; a program that disappeared overnight — killed, out of memory,
//! crashed, lost in a hibernation — left nothing behind until this stage. So the box holds:
//!
//! * «running»: the version, the build of Windows and the moment the run started;
//! * the last sign of life, renewed every [`ALIVE_EVERY_MS`] and at every event of power;
//! * the last [`MARKS`] of the marks — sleep, hibernation and waking, the hook put back and why;
//! * the trace of a crash: a panic — the place in the source and the name of the thread, **never
//!   the message** (it may carry what the program was working on); an exception nothing handled —
//!   its code and the offset in the module it happened in.
//!
//! The way out by the program's own road — «Выход», the end of the Windows session
//! (`WM_ENDSESSION`), the restart of an update — writes «running no» ([`end`]). At the next start a
//! box that still says «running yes» means **the previous run ended abnormally**; the box keeps
//! what it knew of that run for [`REMEMBER_DAYS`] days, the letter to the author takes it, and a
//! window in the corner says so — not more often than once in [`WINDOW_GAP_MS`] (решение 208.266).
//!
//! # What it never holds — SEC-01, SEC-07, NFR-12
//!
//! Names of this program's own events, moments, codes the system gave and a number of
//! milliseconds. Nothing typed, no key, no name of a window or of another program: a module of
//! somebody else in the process is «another module», for its name would be a program's.
//!
//! # Threads — section 6.1
//!
//! The file is written by the **UI thread** ([`open`], [`alive`], [`note_and_write`],
//! [`write_now`], [`end`], [`note_window_shown`]). A mark may be taken on any thread
//! ([`note`] — atomics only, no allocation, no lock, no input-output — so the input thread can say
//! that it put the hook back); the UI thread writes it when asked (`WM_APP + 50`).
//!
//! **The one exception is [`crash`]**: it runs inside the handler of a panic or of an unhandled
//! exception, on the thread that failed, and writes the file there, with `FlushFileBuffers`,
//! because the process is ending and there is no thread left to hand it to (the note to section 6.1
//! in SPEC). It allocates nothing and takes no lock that could be held: after an exception the
//! heap itself may be what failed.

use std::cell::UnsafeCell;
use std::fmt::{self, Write as _};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU16, AtomicU32, AtomicUsize, Ordering};

use super::disk::{DAY_MS, LocalMs, Stamp, local_now, parse_stamp};

/// The name of the file in the folder of the journal.
pub const FILE_NAME: &str = "blackbox.txt";

/// The most the file may hold — решение 208.265 (1).
pub const MAX_BYTES: usize = 4096;

/// How often the sign of life is renewed — «раз в 10–15 минут».
pub const ALIVE_EVERY_MS: u32 = 10 * 60_000;

/// The timer of [`ALIVE_EVERY_MS`] on the UI window — distinct from every timer of that window
/// (`watchdog` 1–3, `app::LATE_VERDICT_TIMER_ID` 4, `flags` 5, `own_field` 40, the full journal
/// 50).
pub const TIMER_ID: usize = 51;

/// How many marks the box keeps — the last ones.
pub const MARKS: usize = 8;

/// How long the box remembers an abnormal end — as long as the full journal keeps a line.
pub const REMEMBER_DAYS: i64 = 7;

/// The window after an abnormal end shows not more often than this — «не чаще раза в сутки».
pub const WINDOW_GAP_MS: i64 = DAY_MS;

/// The shortest gap between two writes a power message may cause — a forged `WM_POWERBROADCAST`
/// (SEC-05) must not turn into a write per message.
pub const POWER_WRITE_GAP_MS: i64 = 5_000;

/// The head line of the file.
const HEAD: &str = "Lang Switcher black box: at most 4 KB, rewritten whole; names, moments and codes only, no key and no text";

// ---------------------------------------------------------------------------------------
// Marks
// ---------------------------------------------------------------------------------------

/// What the box remembers of the life of the machine around the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum Mark {
    /// `PBT_APMSUSPEND` — the machine goes to sleep or hibernates.
    Suspend = 1,
    /// `PBT_APMRESUMEAUTOMATIC` — the machine came back.
    ResumeAutomatic = 2,
    /// `PBT_APMRESUMESUSPEND` — the machine came back by a person's hand.
    ResumeByUser = 3,
    /// The watchdog put the hook back after `EVENT_SYSTEM_DESKTOPSWITCH`.
    HookDesktopSwitch = 4,
    /// The watchdog put the hook back after a change of the session.
    HookSessionChange = 5,
    /// The watchdog put the hook back after the machine woke.
    HookPowerResume = 6,
    /// The routine tick of the watchdog found the hook gone and put it back.
    HookWasGone = 7,
}

impl Mark {
    /// Every mark, in the order of their numbers.
    pub const ALL: [Self; 7] = [
        Self::Suspend,
        Self::ResumeAutomatic,
        Self::ResumeByUser,
        Self::HookDesktopSwitch,
        Self::HookSessionChange,
        Self::HookPowerResume,
        Self::HookWasGone,
    ];

    /// The name the box writes — the name of the same event in the ring.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Suspend => super::POWER_SUSPEND,
            Self::ResumeAutomatic => super::POWER_RESUME_AUTOMATIC,
            Self::ResumeByUser => super::POWER_RESUME_BY_USER,
            Self::HookDesktopSwitch => super::HOOK_REINSTALLED_DESKTOP_SWITCH,
            Self::HookSessionChange => super::HOOK_REINSTALLED_SESSION_CHANGE,
            Self::HookPowerResume => super::HOOK_REINSTALLED_POWER_RESUME,
            Self::HookWasGone => super::HOOK_REINSTALLED_WAS_GONE,
        }
    }

    fn from_raw(raw: u16) -> Option<Self> {
        Self::ALL.into_iter().find(|mark| *mark as u16 == raw)
    }
}

// ---------------------------------------------------------------------------------------
// The state of this run — atomics, readable from the handler of a crash
// ---------------------------------------------------------------------------------------

/// The longest path of the file the box keeps, in UTF-16 units with the terminating zero.
const PATH_UNITS: usize = 520;

/// The path of the file, zero-terminated, for [`crash`] — which may not allocate to build one.
static PATH: [AtomicU16; PATH_UNITS] = [const { AtomicU16::new(0) }; PATH_UNITS];
/// The units of [`PATH`] in use, the zero included; zero while no box is open.
static PATH_LEN: AtomicUsize = AtomicUsize::new(0);

/// Whether this run has the box open.
static OPEN: AtomicBool = AtomicBool::new(false);
/// Whether this run has written the trace of a crash: [`end`] must not then say «running no».
static CRASHED: AtomicBool = AtomicBool::new(false);
/// The start of this run, by the clock of the machine.
static START: AtomicI64 = AtomicI64::new(0);
/// The last sign of life.
static ALIVE: AtomicI64 = AtomicI64::new(0);
/// The build number of Windows.
static BUILD: AtomicU32 = AtomicU32::new(0);
/// When the window after an abnormal end was last shown, or `i64::MIN`.
static WINDOW_SHOWN: AtomicI64 = AtomicI64::new(i64::MIN);
/// When a power message last caused a write.
static LAST_POWER_WRITE: AtomicI64 = AtomicI64::new(i64::MIN);

/// The marks: moments and kinds, a ring of [`MARKS`].
static MARK_AT: [AtomicI64; MARKS] = [const { AtomicI64::new(0) }; MARKS];
static MARK_WHAT: [AtomicU16; MARKS] = [const { AtomicU16::new(0) }; MARKS];
/// Marks ever taken in this run.
static MARK_COUNT: AtomicU32 = AtomicU32::new(0);

/// What the box knows of a run that ended abnormally, as the lines the file carries — set by
/// [`open`] on the UI thread. [`crash`] reads it with `try_lock` only.
static PREVIOUS: Mutex<String> = Mutex::new(String::new());

/// What [`open`] learned — for the full journal, which says it too, and for the window.
static OPENED: Mutex<Opened> = Mutex::new(Opened {
    abnormal: false,
    crashed: false,
    ran_ms: 0,
    started: None,
    alive: None,
    show_window: false,
});

/// What the start of this run learned from the box of the previous one.
pub fn last_opened() -> Opened {
    OPENED
        .lock()
        .map_or_else(|poisoned| *poisoned.into_inner(), |opened| *opened)
}

// ---------------------------------------------------------------------------------------
// Text without allocation
// ---------------------------------------------------------------------------------------

/// The text of the file, at most [`MAX_BYTES`], in a fixed buffer.
pub struct Text {
    bytes: [u8; MAX_BYTES],
    len: usize,
}

impl Text {
    const fn new() -> Self {
        Self {
            bytes: [0; MAX_BYTES],
            len: 0,
        }
    }

    /// The bytes written.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    /// The text written — always whole lines of UTF-8.
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(self.as_bytes()).unwrap_or("")
    }

    /// Appends one line and its `\r\n`, or nothing at all when the whole line will not fit.
    fn line(&mut self, args: fmt::Arguments<'_>) -> bool {
        let mark = self.len;
        let mut writer = Writer { text: self };
        if writer.write_fmt(args).is_ok() && writer.write_str("\r\n").is_ok() {
            true
        } else {
            self.len = mark;
            false
        }
    }
}

struct Writer<'a> {
    text: &'a mut Text,
}

impl fmt::Write for Writer<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let end = self.text.len + s.len();
        if end > MAX_BYTES {
            return Err(fmt::Error);
        }
        self.text.bytes[self.text.len..end].copy_from_slice(s.as_bytes());
        self.text.len = end;
        Ok(())
    }
}

/// The text of the box for this run. `crash` is the trace, when there is one; `running` is what
/// the line «running» says.
fn render(text: &mut Text, running: bool, crash: Option<(LocalMs, fmt::Arguments<'_>)>) {
    text.len = 0;
    text.line(format_args!("{HEAD}"));
    text.line(format_args!("version {}", env!("CARGO_PKG_VERSION")));
    text.line(format_args!("windows {}", BUILD.load(Ordering::Relaxed)));
    text.line(format_args!(
        "started {}",
        Stamp(LocalMs(START.load(Ordering::Relaxed)))
    ));
    text.line(format_args!(
        "alive {}",
        Stamp(LocalMs(ALIVE.load(Ordering::Relaxed)))
    ));
    text.line(format_args!(
        "running {}",
        if running { "yes" } else { "no" }
    ));

    let count = MARK_COUNT.load(Ordering::Acquire);
    let first = count.saturating_sub(MARKS as u32);
    for ordinal in first..count {
        let slot = ordinal as usize % MARKS;
        let Some(mark) = Mark::from_raw(MARK_WHAT[slot].load(Ordering::Acquire)) else {
            continue;
        };
        let at = LocalMs(MARK_AT[slot].load(Ordering::Relaxed));
        text.line(format_args!("mark {} {}", Stamp(at), mark.name()));
    }

    if let Some((at, trace)) = crash {
        text.line(format_args!("crash {} {trace}", Stamp(at)));
    }

    let shown = WINDOW_SHOWN.load(Ordering::Relaxed);
    if shown != i64::MIN {
        text.line(format_args!("window {}", Stamp(LocalMs(shown))));
    }

    // `try_lock`: the handler of a crash on the UI thread may have interrupted the one place that
    // holds the lock, and must not wait for itself.
    if let Ok(previous) = PREVIOUS.try_lock() {
        for line in previous.lines() {
            text.line(format_args!("{line}"));
        }
    }
}

// ---------------------------------------------------------------------------------------
// The box of the previous run
// ---------------------------------------------------------------------------------------

/// What the start learned from the box the previous run left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Opened {
    /// The previous run ended abnormally — learned **at this start**.
    pub abnormal: bool,
    /// It left the trace of a crash.
    pub crashed: bool,
    /// How long it ran, start to its last sign of life.
    pub ran_ms: i64,
    /// Its start and its last sign of life.
    pub started: Option<LocalMs>,
    /// Its last sign of life.
    pub alive: Option<LocalMs>,
    /// The window in the corner is due: an abnormal end, and the window was not shown within
    /// [`WINDOW_GAP_MS`].
    pub show_window: bool,
}

/// The value after `key ` on the first line that starts with it.
fn value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        line.strip_prefix(key)
            .and_then(|rest| rest.strip_prefix(' '))
    })
}

/// Reads the box the previous run left: what it says about how that run ended, the «previous»
/// lines to keep, and when the window was last shown. A pure function of the text and «now», so a
/// test can put the clock anywhere.
pub fn read_previous(old: &str, now: LocalMs) -> (Opened, String, Option<LocalMs>) {
    let shown = value(old, "window").and_then(parse_stamp);
    let mut opened = Opened::default();

    if value(old, "running") == Some("yes") {
        let started = value(old, "started").and_then(parse_stamp);
        let alive = value(old, "alive").and_then(parse_stamp);
        let ran = match (started, alive) {
            (Some(started), Some(alive)) => alive.0.saturating_sub(started.0).max(0),
            _ => 0,
        };
        let crash = value(old, "crash");

        let mut previous = String::new();
        let _ = write!(
            previous,
            "previous ended abnormally, noticed {}; started {}; last sign of life {}; ran {ran} ms; version {}; windows {}\r\n",
            Stamp(now),
            started.map_or_else(|| "?".to_owned(), |at| Stamp(at).to_string()),
            alive.map_or_else(|| "?".to_owned(), |at| Stamp(at).to_string()),
            value(old, "version").unwrap_or("?"),
            value(old, "windows").unwrap_or("?"),
        );
        if let Some(crash) = crash {
            let _ = write!(previous, "previous crash {crash}\r\n");
        }
        for line in old.lines().filter(|line| line.starts_with("mark ")) {
            let _ = write!(previous, "previous {line}\r\n");
        }

        let due = shown.is_none_or(|shown| now.0.saturating_sub(shown.0) >= WINDOW_GAP_MS);
        opened = Opened {
            abnormal: true,
            crashed: crash.is_some(),
            ran_ms: ran,
            started,
            alive,
            show_window: due,
        };
        return (opened, previous, shown);
    }

    // A clean end: the remembered abnormal end of an earlier run stays for [`REMEMBER_DAYS`].
    let noticed = value(old, "previous ended abnormally, noticed")
        .and_then(|rest| parse_stamp(rest.split(';').next().unwrap_or("")));
    let previous = match noticed {
        Some(at) if now.0.saturating_sub(at.0) < REMEMBER_DAYS * DAY_MS => old
            .lines()
            .filter(|line| line.starts_with("previous "))
            .map(|line| format!("{line}\r\n"))
            .collect(),
        _ => String::new(),
    };
    opened.crashed = previous.contains("\r\nprevious crash ");

    (opened, previous, shown)
}

// ---------------------------------------------------------------------------------------
// The file
// ---------------------------------------------------------------------------------------

/// The path of the box, as [`open`] stored it.
fn path() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt as _;
    let len = PATH_LEN.load(Ordering::Acquire);
    if len < 2 {
        return None;
    }
    let units: Vec<u16> = PATH[..len - 1]
        .iter()
        .map(|unit| unit.load(Ordering::Relaxed))
        .collect();
    Some(PathBuf::from(std::ffi::OsString::from_wide(&units)))
}

/// Stores the path for [`crash`]. `false` when it is too long to keep — the box is then not kept.
fn store_path(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt as _;
    let units: Vec<u16> = path.as_os_str().encode_wide().collect();
    if units.len() + 1 > PATH_UNITS || units.contains(&0) {
        return false;
    }
    PATH_LEN.store(0, Ordering::Release);
    for (slot, unit) in PATH.iter().zip(units.iter().copied().chain([0])) {
        slot.store(unit, Ordering::Relaxed);
    }
    PATH_LEN.store(units.len() + 1, Ordering::Release);
    true
}

/// Rewrites the file whole: a temporary file, synced, and a rename. UI thread only. After a crash
/// it writes nothing — the crash wrote the last word of this run, and a sign of life rewritten
/// over it would take the trace away.
fn write_file(running: bool) -> io::Result<()> {
    if CRASHED.load(Ordering::Relaxed) {
        return Ok(());
    }
    let Some(path) = path() else {
        return Ok(());
    };
    crate::sandbox::guard_path(&path);
    let mut text = Text::new();
    render(&mut text, running, None);
    let temporary = super::temporary_path_for(&path);
    if let Err(error) = super::write_and_sync(&temporary, text.as_bytes()) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    fs::rename(&temporary, &path).inspect_err(|_| {
        let _ = fs::remove_file(&temporary);
    })
}

// ---------------------------------------------------------------------------------------
// The run — what the program calls
// ---------------------------------------------------------------------------------------

/// Whether this run has the box open.
pub fn is_open() -> bool {
    OPEN.load(Ordering::Relaxed)
}

/// Opens the box of this run in `folder`: reads what the previous run left, keeps what it knew of
/// an abnormal end, and writes «running yes». `build` is the build number of Windows. UI thread
/// only, once, at the start of the first copy of the program.
pub fn open(folder: &Path, build: u32) -> io::Result<Opened> {
    let now = local_now().ok_or_else(|| io::Error::other("clock"))?;
    let file = folder.join(FILE_NAME);
    crate::sandbox::guard_path(&file);

    let old = fs::read(&file)
        .map(|bytes| String::from_utf8_lossy(&bytes[..bytes.len().min(4 * MAX_BYTES)]).into_owned())
        .unwrap_or_default();
    let (opened, previous, shown) = read_previous(&old, now);

    if !store_path(&file) {
        return Err(io::Error::other("the path of the black box is too long"));
    }
    *PREVIOUS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = previous;
    *OPENED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = opened;
    START.store(now.0 - i64::from(super::elapsed_ms()), Ordering::Relaxed);
    ALIVE.store(now.0, Ordering::Relaxed);
    BUILD.store(build, Ordering::Relaxed);
    WINDOW_SHOWN.store(shown.map_or(i64::MIN, |at| at.0), Ordering::Relaxed);
    MARK_COUNT.store(0, Ordering::Release);
    CRASHED.store(false, Ordering::Relaxed);
    LAST_POWER_WRITE.store(i64::MIN, Ordering::Relaxed);

    fs::create_dir_all(folder)?;
    OPEN.store(true, Ordering::Relaxed);
    write_file(true)?;

    Ok(opened)
}

/// Takes a mark — **any thread**: atomics only, no allocation, no lock, no input-output. The file
/// learns it at the next write ([`write_now`], asked for by `WM_APP + 50`).
pub fn note(mark: Mark) {
    if !is_open() {
        return;
    }
    let at = local_now().map_or(0, |now| now.0);
    let ordinal = MARK_COUNT.fetch_add(1, Ordering::AcqRel);
    let slot = ordinal as usize % MARKS;
    MARK_AT[slot].store(at, Ordering::Relaxed);
    MARK_WHAT[slot].store(mark as u16, Ordering::Release);
    if at != 0 {
        ALIVE.fetch_max(at, Ordering::Relaxed);
    }
}

/// Takes a mark of power and writes the file — UI thread (`WM_POWERBROADCAST`). A second write
/// within [`POWER_WRITE_GAP_MS`] waits for the next one (SEC-05). Answers whether it wrote.
pub fn note_and_write(mark: Mark) -> io::Result<bool> {
    if !is_open() {
        return Ok(false);
    }
    note(mark);
    let now = local_now().map_or(0, |now| now.0);
    if now.saturating_sub(LAST_POWER_WRITE.load(Ordering::Relaxed)) < POWER_WRITE_GAP_MS {
        return Ok(false);
    }
    LAST_POWER_WRITE.store(now, Ordering::Relaxed);
    write_file(true)?;
    Ok(true)
}

/// Writes the marks taken on other threads — UI thread, `WM_APP + 50`.
pub fn write_now() -> io::Result<()> {
    if !is_open() {
        return Ok(());
    }
    write_file(true)
}

/// The sign of life — UI thread, the timer of [`ALIVE_EVERY_MS`].
pub fn alive() -> io::Result<()> {
    if !is_open() {
        return Ok(());
    }
    if let Some(now) = local_now() {
        ALIVE.fetch_max(now.0, Ordering::Relaxed);
    }
    write_file(true)
}

/// The window after an abnormal end was shown now — UI thread.
pub fn note_window_shown() -> io::Result<()> {
    if !is_open() {
        return Ok(());
    }
    if let Some(now) = local_now() {
        WINDOW_SHOWN.store(now.0, Ordering::Relaxed);
    }
    write_file(true)
}

/// The run ends by its own road — «Выход», `WM_ENDSESSION`, the restart of an update: «running
/// no». After a crash nothing is written: the crash already said how this run ends. UI thread.
pub fn end() -> io::Result<()> {
    if !OPEN.swap(false, Ordering::Relaxed) || CRASHED.load(Ordering::Relaxed) {
        return Ok(());
    }
    if let Some(now) = local_now() {
        ALIVE.fetch_max(now.0, Ordering::Relaxed);
    }
    // `OPEN` is down already, so no mark lands after this write.
    write_file(false)
}

/// Whether the box remembers an abnormal end — of the previous run or of one within
/// [`REMEMBER_DAYS`]. The item «Сведения о сбое» of «Что приложить?» exists only then.
pub fn remembers_abnormal_end() -> bool {
    PREVIOUS.lock().is_ok_and(|previous| !previous.is_empty())
}

/// The text of the box for the letter to the author — only when it remembers an abnormal end
/// (ТЗ Э125 п. 11). UI thread.
pub fn text_for_letter() -> Option<String> {
    if !is_open() || !remembers_abnormal_end() {
        return None;
    }
    let mut text = Text::new();
    render(&mut text, true, None);
    Some(text.as_str().replace("\r\n", "\n"))
}

/// The box of this run as it stands — for the tests and the instrument of the stage.
pub fn current_text() -> String {
    let mut text = Text::new();
    render(&mut text, true, None);
    text.as_str().to_owned()
}

/// Closes the box without a word — the tests, which open many boxes in one process.
#[doc(hidden)]
pub fn forget() {
    OPEN.store(false, Ordering::Relaxed);
    PATH_LEN.store(0, Ordering::Release);
    CRASHED.store(false, Ordering::Relaxed);
    if let Ok(mut previous) = PREVIOUS.lock() {
        previous.clear();
    }
    if let Ok(mut opened) = OPENED.lock() {
        *opened = Opened::default();
    }
}

// ---------------------------------------------------------------------------------------
// The crash — any thread, no allocation
// ---------------------------------------------------------------------------------------

/// The buffer of [`crash`]: a static, not a frame — a stack overflow leaves no room for four
/// kilobytes on the stack. Taken by [`CRASH_TAKEN`]; a second crash while the first writes does
/// nothing.
struct CrashBuffer(UnsafeCell<Text>);

// SAFETY: the one `&mut` to the inside is made only by the thread that won `CRASH_TAKEN`, and the
// flag is never released.
unsafe impl Sync for CrashBuffer {}

static CRASH_BUFFER: CrashBuffer = CrashBuffer(UnsafeCell::new(Text::new()));
static CRASH_TAKEN: AtomicBool = AtomicBool::new(false);

#[link(name = "kernel32")]
unsafe extern "system" {
    // Declared by hand, as `SetUnhandledExceptionFilter` of `app` is: a failure of the wrappers of
    // the crate builds an error value, and the handler of a crash must build nothing.
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *const core::ffi::c_void,
        disposition: u32,
        flags: u32,
        template: isize,
    ) -> isize;
    fn WriteFile(
        file: isize,
        buffer: *const u8,
        length: u32,
        written: *mut u32,
        overlapped: *mut core::ffi::c_void,
    ) -> i32;
    fn FlushFileBuffers(file: isize) -> i32;
    fn CloseHandle(handle: isize) -> i32;
}

/// `GENERIC_WRITE`.
const GENERIC_WRITE: u32 = 0x4000_0000;
/// `FILE_SHARE_READ`.
const FILE_SHARE_READ: u32 = 0x0000_0001;
/// `CREATE_ALWAYS`.
const CREATE_ALWAYS: u32 = 2;
/// `FILE_ATTRIBUTE_NORMAL`.
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
/// `INVALID_HANDLE_VALUE`.
const INVALID_HANDLE_VALUE: isize = -1;

/// The trace of a crash, written into the box at once and synced — **any thread, no allocation,
/// no lock waited for** (the note to section 6.1). `trace` is what the line says after the moment:
/// `panic at src\x.rs:12, thread main` or `unhandled exception 0xC0000005 at LangSwitcher.exe+0x1A2B`.
/// Every failure is swallowed — there is nobody left to tell. The first crash wins; a second one
/// on another thread while the first writes does nothing.
pub fn crash(trace: fmt::Arguments<'_>) {
    if !is_open() || CRASH_TAKEN.swap(true, Ordering::AcqRel) {
        return;
    }
    CRASHED.store(true, Ordering::Relaxed);

    let len = PATH_LEN.load(Ordering::Acquire);
    if len < 2 {
        return;
    }
    let mut name = [0u16; PATH_UNITS];
    for (unit, slot) in name.iter_mut().zip(PATH[..len].iter()) {
        *unit = slot.load(Ordering::Relaxed);
    }

    // SAFETY: `CRASH_TAKEN` was won above and is never given back, so this is the only reference.
    let text = unsafe { &mut *CRASH_BUFFER.0.get() };
    let now = local_now().unwrap_or(LocalMs(0));
    if now.0 != 0 {
        ALIVE.fetch_max(now.0, Ordering::Relaxed);
    }
    render(text, true, Some((now, trace)));

    // SAFETY: `name` is zero-terminated and lives for the call; the handle is checked, used and
    // closed in this frame; the buffer and its length are of one slice.
    unsafe {
        let file = CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ,
            core::ptr::null(),
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            0,
        );
        if file == INVALID_HANDLE_VALUE || file == 0 {
            return;
        }
        let bytes = text.as_bytes();
        let mut written = 0u32;
        let _ = WriteFile(
            file,
            bytes.as_ptr(),
            bytes.len() as u32,
            &mut written,
            core::ptr::null_mut(),
        );
        let _ = FlushFileBuffers(file);
        let _ = CloseHandle(file);
    }
}

// ---------------------------------------------------------------------------------------
// The module of an address — for the trace of an exception, no allocation
// ---------------------------------------------------------------------------------------

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut isize) -> i32;
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn GetModuleFileNameW(module: isize, buffer: *mut u16, size: u32) -> u32;
}

/// `GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT`.
const FROM_ADDRESS_NO_REFERENCE: u32 = 0x4 | 0x2;

/// How the trace names the module an address lies in — this program, a module of Windows by its
/// file name, or «another module» (the name of somebody else's module would be a program's,
/// SEC-07). Displayed without allocation.
pub struct ModuleName {
    units: [u16; 260],
    len: usize,
    kind: ModuleKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ModuleKind {
    Own,
    Windows,
    Other,
    None,
}

impl fmt::Display for ModuleName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            ModuleKind::Own => f.write_str("LangSwitcher.exe"),
            ModuleKind::Other => f.write_str("another module"),
            ModuleKind::None => f.write_str("no module"),
            ModuleKind::Windows => {
                let units = &self.units[..self.len];
                let start = units
                    .iter()
                    .rposition(|&unit| unit == u16::from(b'\\'))
                    .map_or(0, |at| at + 1);
                for c in char::decode_utf16(units[start..].iter().copied()) {
                    f.write_char(c.unwrap_or(char::REPLACEMENT_CHARACTER))?;
                }
                Ok(())
            }
        }
    }
}

/// Whether `units` contains `needle` (ASCII, lower case) ignoring the case of ASCII letters.
fn contains_ascii_folded(units: &[u16], needle: &str) -> bool {
    let needle = needle.as_bytes();
    units.windows(needle.len()).any(|window| {
        window.iter().zip(needle).all(|(&unit, &byte)| {
            let folded = if (u16::from(b'A')..=u16::from(b'Z')).contains(&unit) {
                unit + 32
            } else {
                unit
            };
            folded == u16::from(byte)
        })
    })
}

/// The module `address` lies in and the offset into it — no allocation.
pub fn module_of(address: usize) -> (ModuleName, usize) {
    let mut name = ModuleName {
        units: [0; 260],
        len: 0,
        kind: ModuleKind::None,
    };
    let mut module = 0isize;
    // SAFETY: with FROM_ADDRESS the second argument is an address, not a name; UNCHANGED_REFCOUNT
    // takes no reference that would have to be released.
    let found = unsafe {
        GetModuleHandleExW(
            FROM_ADDRESS_NO_REFERENCE,
            address as *const u16,
            &mut module,
        )
    };
    if found == 0 || module == 0 {
        return (name, address);
    }
    let offset = address.wrapping_sub(module as usize);

    // SAFETY: a null name is this process's own image.
    if unsafe { GetModuleHandleW(core::ptr::null()) } == module {
        name.kind = ModuleKind::Own;
        return (name, offset);
    }

    // SAFETY: a live module of this process and a buffer of this frame of the stated length.
    let len = unsafe { GetModuleFileNameW(module, name.units.as_mut_ptr(), 260) } as usize;
    name.len = len.min(260);
    let units = &name.units[..name.len];
    name.kind = if contains_ascii_folded(units, "\\windows\\system32\\")
        || contains_ascii_folded(units, "\\windows\\syswow64\\")
    {
        ModuleKind::Windows
    } else {
        ModuleKind::Other
    };
    (name, offset)
}
