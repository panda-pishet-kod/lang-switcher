//! Integration tests for **stage E125, решения 208.275 и 208.278** — step 8 of FR-61 puts the
//! user's clipboard back when the application the `Ctrl+V` went to has read it (SPEC §10 №27),
//! never before the delay of section 7 and never after [`selection::PASTE_READ_CEILING`]; step 6
//! promises the text, and the read of the paste asking for it is the signal.
//!
//! * The wait itself, against applications played by the test with a clock of its own
//!   ([`selection::wait_for_paste_read`] through [`selection::PasteLooks`]): a fast reader, a slow
//!   one, a read shorter than a nap, a look at the formats before the read, a silent application,
//!   a read for another process, this program's own read.
//! * On the machine's real clipboard (ignored: `--ignored --test-threads=1`), with the owner of
//!   step 6 a window whose procedure answers the clipboard as the UI window does: the read of
//!   Chromium is heard (red on `bb19402`), a late reader gets the conversion, a read for another
//!   process leaves step 8 to the ceiling, a silent application gets the clipboard back by the
//!   ceiling (FR-64), and a copy of the user's during the wait stays (П-5).

use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use lang_switcher::selection::{
    self, PASTE_READ_CEILING, PASTE_READ_NAP, PASTE_READ_QUIET, PasteLooks, PasteRead, ProbeAnswer,
};
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_MESSAGE, RegisterClassW, WINDOW_EX_STYLE,
    WINDOW_STYLE, WNDCLASSW,
};
use windows::core::w;

// ---------------------------------------------------------------------------------------
// The wait, played by the test
// ---------------------------------------------------------------------------------------

/// The application the paste went to.
const READER: u32 = 4242;
/// Another process that reads every change — the history of the clipboard.
const HISTORY: u32 = 777;
/// The window of this program.
const OWN: usize = 0x10;
/// The window of the application.
const APP: usize = 0x99;

/// An application played against the wait: its opens of the clipboard by the milliseconds,
/// `(from, to, window, process)`; the read that asked for the promised text, `(at, window,
/// process)`; and a clock that moves by [`PASTE_READ_NAP`] at every nap.
struct Played {
    opens: Vec<(u64, u64, usize, u32)>,
    asked: Option<(u64, usize, u32)>,
    now: Duration,
}

impl Played {
    fn ms(&self) -> u64 {
        u64::try_from(self.now.as_millis()).unwrap_or(u64::MAX)
    }
}

impl PasteLooks for Played {
    fn opener(&mut self) -> Option<(usize, u32)> {
        let ms = self.ms();
        self.opens
            .iter()
            .find(|(from, to, _, _)| (*from..*to).contains(&ms))
            .map(|&(_, _, window, process)| (window, process))
    }

    fn rendered_for(&mut self) -> Option<(usize, u32)> {
        let ms = self.ms();
        self.asked
            .filter(|&(at, _, _)| at <= ms)
            .map(|(_, window, process)| (window, process))
    }

    fn elapsed(&mut self) -> Duration {
        self.now
    }

    fn nap(&mut self) {
        self.now += PASTE_READ_NAP;
    }
}

/// Plays an application against the wait with the delay of section 7 at its default, 200 ms.
/// Answers how it ended and when.
fn play(opens: &[(u64, u64, usize, u32)], asked: Option<(u64, usize, u32)>) -> (PasteRead, u64) {
    let mut looks = Played {
        opens: opens.to_vec(),
        asked,
        now: Duration::ZERO,
    };
    let read = selection::wait_for_paste_read(
        &mut looks,
        &[READER],
        OWN,
        Duration::from_millis(200),
        PASTE_READ_CEILING,
    );
    (read, looks.ms())
}

const QUIET: u64 = PASTE_READ_QUIET.as_millis() as u64;
const CEILING: u64 = PASTE_READ_CEILING.as_millis() as u64;

/// **The case of Opera** (stage E125, the witness): the read comes 500 ms after the paste. Before
/// this stage step 8 restored at 200 ms, before the read; now it waits for the read and its quiet.
#[test]
fn a_slow_reader_is_waited_for() {
    let (read, at) = play(&[(500, 508, APP, READER)], Some((500, APP, READER)));
    assert_eq!(read, PasteRead::Seen);
    assert_eq!(at, 508 + QUIET, "restored {at} ms after the paste");
}

/// **The read of Chromium — red on the looks of 208.275, решение 208.278.** One open of a
/// microsecond, shorter than a nap: the looks never see it open, the read asking for the text is
/// the only trace — and it is enough. On `bb19402` this was the ceiling.
#[test]
fn a_read_shorter_than_a_nap_is_heard() {
    let (read, at) = play(&[], Some((500, APP, READER)));
    assert_eq!((read, at), (PasteRead::Seen, 500 + QUIET));
}

/// A fast application — Notepad — reads at once: nothing changes for it, the snapshot goes back
/// at the delay of section 7 as before this stage.
#[test]
fn a_fast_reader_changes_nothing() {
    let (read, at) = play(&[(30, 31, APP, READER)], Some((30, APP, READER)));
    assert_eq!((read, at), (PasteRead::Seen, 200));
}

/// **Chromium looks at the list of formats first and reads the text later** — 250 ms later on a
/// busy page. On the looks of 208.275 the first open released the snapshot at 500 ms, before the
/// read; an open that does not ask for the text releases nothing now.
#[test]
fn a_look_at_the_formats_is_not_the_read() {
    let (read, at) = play(
        &[(400, 405, APP, READER), (650, 658, APP, READER)],
        Some((650, APP, READER)),
    );
    assert_eq!((read, at), (PasteRead::Seen, 658 + QUIET));
}

/// **FR-64 is not weakened:** an application that never reads gets its user's clipboard back by
/// the ceiling — and so does one that only looks.
#[test]
fn a_silent_application_gets_the_clipboard_back_by_the_ceiling() {
    assert_eq!(play(&[], None), (PasteRead::Ceiling, CEILING));
    assert_eq!(
        play(&[(300, 304, APP, READER)], None),
        (PasteRead::Ceiling, CEILING)
    );
}

/// **The condition of the controller (решение 208.278): the signal comes from the process of the
/// window in front and from nobody else.** The history of the clipboard asked first — the text is
/// on the clipboard, the read of the paste cannot be told, and the snapshot goes back at the
/// ceiling, as before this stage.
#[test]
fn a_read_for_another_process_leaves_it_to_the_ceiling() {
    let (read, at) = play(
        &[(10, 15, 0x55, HISTORY), (600, 605, APP, READER)],
        Some((10, 0x55, HISTORY)),
    );
    assert_eq!((read, at), (PasteRead::Elsewhere, CEILING));
}

/// **Решение 208.281 — who is given the promised text** while step 8 waits: the processes the
/// paste went to, this program's own window, a reader nobody can name; nobody else. After step 8,
/// anybody.
#[test]
fn the_text_is_given_to_the_paste_and_to_nobody_else() {
    let readers = selection::Readers::of(&[READER, 0x55]);
    let waiting = Some(readers.as_slice());
    assert!(selection::may_render(Some((APP, READER)), OWN, waiting));
    assert!(
        selection::may_render(Some((0x77, 0x55)), OWN, waiting),
        "a child window's process"
    );
    assert!(
        selection::may_render(Some((OWN, 1)), OWN, waiting),
        "this program's window"
    );
    assert!(
        selection::may_render(None, OWN, waiting),
        "a clipboard opened without a window"
    );
    assert!(
        !selection::may_render(Some((0x66, HISTORY)), OWN, waiting),
        "the history"
    );
    assert!(
        selection::may_render(Some((0x66, HISTORY)), OWN, None),
        "after step 8"
    );
    assert_eq!(selection::Readers::of(&[1, 1, 0, 2]).as_slice(), &[1, 2]);
}

/// **Решение 208.282 — an app of the sandbox** (Sticky Notes on the stand: 0 of 5 under 208.281,
/// 5 of 5 with the text given to anybody): the clipboard service reads and writes for it, so when
/// any process the paste goes to — the frame or the process of its `CoreWindow` — is sandboxed,
/// the text is given to anybody; otherwise to the paste only. Nobody in front — anybody, as before.
#[test]
fn the_text_of_a_sandboxed_app_is_given_to_anybody() {
    const FRAME: u32 = 0x11;
    const CORE: u32 = 0x22;
    let store = selection::Readers::of(&[FRAME, CORE]);
    let sandboxed = |process: u32| process == CORE;
    assert_eq!(
        selection::given_to(store, sandboxed),
        None,
        "the CoreWindow is sandboxed"
    );
    let browser = selection::Readers::of(&[READER]);
    assert_eq!(
        selection::given_to(browser, sandboxed),
        Some(browser),
        "a program out of the sandbox: the paste only (208.281)"
    );
    assert_eq!(
        selection::given_to(selection::Readers::default(), |_| false),
        None,
        "no window in front"
    );
}

/// The test of the token itself: this test is no app of the Store, and a process nobody may look
/// at (none — pid 0 of the idle process, refused) counts as not sandboxed.
#[test]
fn a_desktop_process_is_not_sandboxed() {
    assert!(!selection::is_sandboxed(std::process::id()));
    assert!(!selection::is_sandboxed(0));
}

/// This program's own window asking for its own text is not the paste either.
#[test]
fn an_own_read_does_not_count() {
    let (read, at) = play(&[(300, 304, OWN, READER)], Some((300, OWN, READER)));
    assert_eq!((read, at), (PasteRead::Ceiling, CEILING));
}

/// A read still open at the ceiling does not hold the snapshot back past it.
#[test]
fn the_ceiling_is_the_ceiling() {
    let asked = CEILING - 100;
    let (read, at) = play(
        &[(asked, CEILING + 1500, APP, READER)],
        Some((asked, APP, READER)),
    );
    assert_eq!((read, at), (PasteRead::Ceiling, CEILING));
}

/// **Решение 208.285 — the ceiling is 1.0 s, not 1.5 s** (red on 1500). A browser reads the text
/// without a window — Opera and Edge on the stand of stage E125, §1в — so the read of the paste
/// cannot be told, and the snapshot goes back at the ceiling; until then the user's own `Ctrl+V`
/// pastes the conversion. The latest read of Opera on a busy page measured there came 845 ms after
/// the paste: it is still before the ceiling — the reader got the text, the wait ended
/// [`PasteRead::Elsewhere`], not [`PasteRead::Ceiling`] — and the snapshot is back at 1000 ms.
#[test]
fn the_latest_read_of_opera_comes_before_a_ceiling_of_one_second() {
    // A reader without a window: the UI window records it as window 0 of process 0.
    let (read, at) = play(&[], Some((845, 0, 0)));
    assert_eq!(
        (read, at),
        (PasteRead::Elsewhere, 1000),
        "решение 208.285: the ceiling is 1000 ms and the read of Opera at 845 ms comes before it"
    );
    assert_eq!(PASTE_READ_CEILING, Duration::from_millis(1000));
}

// ---------------------------------------------------------------------------------------
// On the machine's real clipboard
// ---------------------------------------------------------------------------------------

static CLIPBOARD: Mutex<()> = Mutex::new(());

fn serialised() -> MutexGuard<'static, ()> {
    CLIPBOARD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A message-only window of the predefined `STATIC` class, destroyed with the value — the
/// pattern of `tests\selection.rs`. The window of an application that reads.
struct TestWindow(HWND);

impl TestWindow {
    fn create() -> Self {
        // SAFETY: `STATIC` is a predefined class; the parent `HWND_MESSAGE` asks for a
        // message-only window; nothing of ours reaches the class's window procedure.
        let handle = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("langsw-paste-read-test"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }
        .expect("a message-only window of the STATIC class");
        Self(handle)
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        // SAFETY: a handle of a successful `CreateWindowExW` on this thread, destroyed once.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// The procedure of the owner of step 6: the clipboard's three questions go to `selection`, as
/// `app::window_proc` hands them over at the UI window (решение 208.278); the rest is the default.
///
/// # Safety
///
/// Called by the system with the arguments of a live window's message.
unsafe extern "system" fn owner_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(answer) = selection::handle_render_message(hwnd, message, wparam) {
        return answer;
    }
    // SAFETY: the arguments of the message, as the system passed them.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// The window step 6 writes from and step 8 restores from — the UI window of the program, played
/// by a message-only window of a class of this test whose procedure is [`owner_proc`].
struct Owner(HWND);

impl Owner {
    fn create() -> Self {
        static CLASS: OnceLock<()> = OnceLock::new();
        let class = w!("langsw-paste-read-owner");
        CLASS.get_or_init(|| {
            // SAFETY: `None` asks for the handle of the running executable — the documented use.
            let instance = unsafe { GetModuleHandleW(None) }.expect("GetModuleHandleW");
            let description = WNDCLASSW {
                lpfnWndProc: Some(owner_proc),
                hInstance: instance.into(),
                lpszClassName: class,
                ..Default::default()
            };
            // SAFETY: a live, fully initialised `WNDCLASSW` whose procedure and static class name
            // outlive the class. A zero atom is the documented failure and is examined.
            let atom = unsafe { RegisterClassW(&raw const description) };
            assert_ne!(atom, 0, "RegisterClassW");
        });
        // SAFETY: `None` asks for the handle of the running executable — the documented use.
        let instance = unsafe { GetModuleHandleW(None) }.expect("GetModuleHandleW");
        // SAFETY: the class registered above; `HWND_MESSAGE` asks for a message-only window.
        let handle = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                w!("langsw-paste-read-owner"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance.into()),
                None,
            )
        }
        .expect("a message-only window of the class of the owner");
        Self(handle)
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        // SAFETY: a handle of a successful `CreateWindowExW` on this thread, destroyed once.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// What an application does at the paste.
#[derive(Clone, Copy)]
enum App {
    /// Reads nothing — the paste went nowhere.
    Silent,
    /// Reads the text the way Chromium does — one open, the text, the close: a microsecond,
    /// shorter than a nap of step 8 (the witness of stage E125: Opera and Edge, «paste read not
    /// seen», 48 of 50) — and **the moment step 6 lets the clipboard go**, so that it is the
    /// first: a machine may have a program that reads every change (on the machine of this
    /// project, `msrdc.exe` of WSLg), and a read for another process is a different case
    /// (`a_read_by_another_process_leaves_step_eight_to_the_ceiling`).
    ReadsAtOnce,
    /// Reads the text `after` the paste the way Chromium does: one open, the text, the close — a
    /// microsecond, shorter than a nap of step 8 (the witness of stage E125: Opera and Edge, «paste
    /// read not seen», 48 of 50).
    Reads { after: Duration },
    /// Opens the clipboard for 8 ms to look at it, and then reads the text in a second open.
    LooksThenReads { after: Duration },
    /// The user copies something of their own `after` the paste — a write of another process.
    Copies { after: Duration },
}

/// What one paste came to.
struct Pasted {
    /// The text the application read, if it read.
    read: Option<String>,
    /// How long step 8 took.
    took: Duration,
    /// The clipboard after step 8.
    now: Option<String>,
    /// Whether this program still holds the text of step 6 after step 8.
    held: bool,
    /// The process the text was handed over to, and its name, if anybody asked.
    reader: Option<(u32, String)>,
}

/// The user's text this test puts on the clipboard before step 1.
const USERS: &str = "the user's clipboard";
/// The conversion of step 6.
const CONVERSION: &str = "the conversion";
/// What the user copies during the wait.
const NEW_COPY: &str = "the user's new copy";

/// Writes [`NEW_COPY`] the way another program does: not through this program, unmarked (FR-63).
fn copy_as_another_program(window: HWND) {
    let units: Vec<u16> = NEW_COPY.encode_utf16().chain(Some(0)).collect();
    let bytes = units.len() * 2;
    // SAFETY: a movable block of `bytes` bytes; examined.
    let block = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) }.expect("GlobalAlloc");
    // SAFETY: the block just allocated; the pointer is examined.
    let target = unsafe { GlobalLock(block) }.cast::<u16>();
    assert!(!target.is_null(), "GlobalLock");
    // SAFETY: `target` points at `bytes` bytes of the block, `units` is that long.
    unsafe {
        core::ptr::copy_nonoverlapping(units.as_ptr(), target, units.len());
        let _ = GlobalUnlock(block);
    }
    // SAFETY: a window of this thread; every open below is closed.
    unsafe {
        OpenClipboard(Some(window)).expect("OpenClipboard of the other program");
        EmptyClipboard().expect("EmptyClipboard of the other program");
        SetClipboardData(u32::from(CF_UNICODETEXT_U16), Some(HANDLE(block.0)))
            .expect("SetClipboardData of the other program");
        let _ = CloseClipboard();
    }
}

/// `CF_UNICODETEXT`, thirteen.
const CF_UNICODETEXT_U16: u16 = 13;

/// [`App::ReadsAtOnce`]: waits for the clipboard to leave `baseline`, takes it the moment it is
/// let go — a tight loop, no naps between the tries — and reads the text in that one open.
fn read_at_once(window: HWND, baseline: u32) -> Option<String> {
    let deadline = Instant::now() + Duration::from_secs(2);
    while selection::sequence_number() == baseline {
        if Instant::now() > deadline {
            return None;
        }
        std::thread::yield_now();
    }
    // SAFETY: a window of this thread; the clipboard is closed below once it is open.
    while unsafe { OpenClipboard(Some(window)) }.is_err() {
        if Instant::now() > deadline {
            return None;
        }
        std::hint::spin_loop();
    }
    // SAFETY: the clipboard is open by this thread; the block is the clipboard's, locked and
    // unlocked here and read within its size.
    let text = unsafe { GetClipboardData(u32::from(CF_UNICODETEXT_U16)) }
        .ok()
        .and_then(|handle| unsafe {
            let block = HGLOBAL(handle.0);
            let units = GlobalLock(block).cast::<u16>();
            if units.is_null() {
                return None;
            }
            let all = core::slice::from_raw_parts(units, GlobalSize(block) / 2);
            let end = all.iter().position(|&unit| unit == 0).unwrap_or(all.len());
            let text = String::from_utf16_lossy(&all[..end]);
            let _ = GlobalUnlock(block);
            Some(text)
        });
    // SAFETY: this thread opened the clipboard above.
    let _ = unsafe { CloseClipboard() };
    text
}

/// Writes the user's text, takes the snapshot of step 1, makes the write of step 6 from the
/// window of the program, starts `app`, and runs step 8 with the process `reader` as the one the
/// `Ctrl+V` went to.
fn a_paste(app: App, reader: u32) -> Pasted {
    let readers = selection::Readers::of(&[reader]);
    let owner = Owner::create();
    let keep = selection::snapshot(owner.0).expect("the machine's clipboard, to put back");

    selection::write_unicode_text(owner.0, USERS).expect("the user's text");
    let snapshot = selection::snapshot(owner.0).expect("step 1");
    let baseline = selection::sequence_number();

    // The application is up before step 6, so that one that reads at once can be the first.
    let application = std::thread::spawn(move || {
        let window = TestWindow::create();
        match app {
            App::Silent => None,
            App::ReadsAtOnce => read_at_once(window.0, baseline),
            App::Reads { after } => {
                std::thread::sleep(after);
                selection::read_unicode_text(window.0)
                    .ok()
                    .flatten()
                    .map(|text| text.to_string())
            }
            App::LooksThenReads { after } => {
                std::thread::sleep(after);
                // SAFETY: a window of this thread; the clipboard is closed below if it was opened.
                if unsafe { OpenClipboard(Some(window.0)) }.is_ok() {
                    std::thread::sleep(Duration::from_millis(8));
                    // SAFETY: this thread opened the clipboard just above.
                    let _ = unsafe { CloseClipboard() };
                }
                std::thread::sleep(Duration::from_millis(40));
                selection::read_unicode_text(window.0)
                    .ok()
                    .flatten()
                    .map(|text| text.to_string())
            }
            App::Copies { after } => {
                std::thread::sleep(after);
                copy_as_another_program(window.0);
                None
            }
        }
    });

    selection::promise_unicode_text(owner.0, CONVERSION, Some(readers)).expect("step 6");

    let started = Instant::now();
    selection::restore_after_paste(
        owner.0,
        &snapshot,
        Duration::from_millis(200),
        ProbeAnswer::NONE,
        readers.as_slice(),
    )
    .expect("step 8");
    let took = started.elapsed();

    let read = application.join().expect("the application");
    let now = selection::read_unicode_text(owner.0)
        .ok()
        .flatten()
        .map(|text| text.to_string());
    let held = selection::promise_held();
    let reader = selection::rendered_for_process().map(|process| (process, process_name(process)));

    let _ = selection::restore(owner.0, &keep);
    Pasted {
        read,
        took,
        now,
        held,
        reader,
    }
}

/// **The red «before» of решение 208.278 — the read of Chromium.** The application reads the text
/// in one open of a microsecond ([`App::ReadsAtOnce`]). On `bb19402` step 8 looked for that open
/// with `GetOpenClipboardWindow` between naps of a millisecond and did not see it — the snapshot
/// went back at the ceiling, 1.5 s (the scaffold of the stage, five pastes of five). Since 208.278
/// step 6 promises the text (`SetClipboardData` with no data), the read itself asks this program's
/// window for it (`WM_RENDERFORMAT`), and step 8 knows: the snapshot is back at the delay of
/// section 7, 200 ms.
#[test]
#[ignore = "writes to the machine's clipboard; run with --ignored --test-threads=1"]
fn a_read_as_short_as_chromiums_is_seen() {
    let _serialised = serialised();
    for round in 1..=5 {
        let pasted = a_paste(App::ReadsAtOnce, std::process::id());
        assert_eq!(
            pasted.read.as_deref(),
            Some(CONVERSION),
            "paste {round}: the application read the conversion"
        );
        assert_eq!(
            pasted.now.as_deref(),
            Some(USERS),
            "paste {round}: FR-64, the clipboard is back"
        );
        assert!(
            pasted.took >= Duration::from_millis(200) && pasted.took < PASTE_READ_CEILING,
            "paste {round}: the read was not seen — step 8 took {:?}, the text went to {:?} (this \
             test is {})",
            pasted.took,
            pasted.reader,
            std::process::id()
        );
        assert!(
            !pasted.held,
            "paste {round}: the text of step 6 is not kept"
        );
    }
}

/// **The imitation of the stage — red before решение 208.275.** An application that reads 500 ms
/// after the paste — the busy page of Opera — and looks at the clipboard first gets the
/// conversion, and the user's clipboard is back after the read, not after the look.
#[test]
#[ignore = "writes to the machine's clipboard; run with --ignored --test-threads=1"]
fn an_application_that_reads_late_gets_the_conversion() {
    let _serialised = serialised();
    let pasted = a_paste(
        App::LooksThenReads {
            after: Duration::from_millis(500),
        },
        std::process::id(),
    );

    assert_eq!(
        pasted.read.as_deref(),
        Some(CONVERSION),
        "the paste did not read the conversion"
    );
    assert_eq!(
        pasted.now.as_deref(),
        Some(USERS),
        "FR-64: the clipboard is back"
    );
    // Never before the read — the property of 208.275 — whoever asked for the text first.
    assert!(
        pasted.took >= Duration::from_millis(548),
        "step 8 put the clipboard back before the read: {:?}",
        pasted.took
    );
    // The moment of the read is heard when the read itself asked for the text; a program of the
    // machine that reads every change (`msrdc.exe` of WSLg here) may ask first, and then the
    // snapshot goes back at the ceiling — `a_read_by_another_process_leaves_step_eight_to_the_ceiling`.
    let heard = pasted
        .reader
        .as_ref()
        .is_some_and(|(process, _)| *process == std::process::id());
    let limit = if heard {
        PASTE_READ_CEILING
    } else {
        PASTE_READ_CEILING + Duration::from_millis(300)
    };
    assert!(
        pasted.took < limit,
        "step 8 took {:?}, the text went to {:?} (this test is {})",
        pasted.took,
        pasted.reader,
        std::process::id()
    );
    if !heard {
        eprintln!(
            "the text went to {:?} first: the read of this test was not the signal",
            pasted.reader
        );
    }
}

/// The name of the executable of `process`, as `tasklist` gives it — for a failure message.
fn process_name(process: u32) -> String {
    std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {process}"), "/FO", "CSV", "/NH"])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .unwrap_or_default()
}

/// **A read by a process the paste did not go to is refused** (решения 208.278, 208.281): the
/// history of the clipboard, a remote desktop, a clipboard manager. It gets no text; nobody of the
/// paste reads, and the snapshot goes back at the ceiling (FR-64); the text is not kept after.
#[test]
#[ignore = "writes to the machine's clipboard; run with --ignored --test-threads=1"]
fn a_read_by_another_process_is_refused() {
    let _serialised = serialised();
    // The paste went to process 4 — the system's, never this test's.
    let pasted = a_paste(
        App::Reads {
            after: Duration::from_millis(100),
        },
        4,
    );

    assert_eq!(
        pasted.read, None,
        "a process the paste did not go to got the text"
    );
    assert_eq!(pasted.reader, None, "nobody was given the text");
    assert_eq!(pasted.now.as_deref(), Some(USERS), "FR-64");
    assert!(!pasted.held, "the text of step 6 is not kept");
    assert!(
        pasted.took >= PASTE_READ_CEILING
            && pasted.took < PASTE_READ_CEILING + Duration::from_millis(300),
        "step 8 took {:?}",
        pasted.took
    );
}

/// **FR-64 is not weakened** (решения 208.275, 208.278): an application that never reads — the
/// paste went nowhere — gets the user's clipboard back by the ceiling, and this program keeps
/// nothing of the text of step 6.
#[test]
#[ignore = "writes to the machine's clipboard; run with --ignored --test-threads=1"]
fn a_silent_application_gets_the_clipboard_back_on_the_machine() {
    let _serialised = serialised();
    let pasted = a_paste(App::Silent, std::process::id());

    assert_eq!(pasted.now.as_deref(), Some(USERS));
    assert!(!pasted.held, "the text of step 6 is not kept");
    assert!(
        pasted.took >= PASTE_READ_CEILING
            && pasted.took < PASTE_READ_CEILING + Duration::from_millis(300),
        "step 8 took {:?}",
        pasted.took
    );
}

/// **П-5 is not weakened:** the user copies something during the wait — step 8 leaves it there,
/// and the text step 6 promised is dropped the moment the clipboard is emptied by another
/// program (`WM_DESTROYCLIPBOARD`), not at the next press.
#[test]
#[ignore = "writes to the machine's clipboard; run with --ignored --test-threads=1"]
fn a_copy_of_the_user_during_the_wait_stays() {
    let _serialised = serialised();
    let pasted = a_paste(
        App::Copies {
            after: Duration::from_millis(300),
        },
        std::process::id(),
    );

    assert_eq!(
        pasted.now.as_deref(),
        Some(NEW_COPY),
        "П-5: the user's copy stays"
    );
    assert!(
        !pasted.held,
        "the text of step 6 is dropped with the clipboard"
    );
}

/// **FR-64 against a reader that waits on this program** (решение 208.278): a program opens the
/// clipboard and asks for the promised text the moment step 8 opens the clipboard to put the
/// snapshot back. The reader waits for `WM_RENDERFORMAT` to be answered, and step 8 waits for the
/// reader to close: until the retries of FR-62 let sent messages through, the restore gave up after
/// its ten tries — `Busy` — and the user's clipboard was lost to the conversion.
#[test]
#[ignore = "writes to the machine's clipboard; run with --ignored --test-threads=1"]
fn a_reader_waiting_for_the_text_does_not_lock_step_eight_out() {
    let _serialised = serialised();
    let owner = Owner::create();
    let keep = selection::snapshot(owner.0).expect("the machine's clipboard, to put back");

    selection::write_unicode_text(owner.0, USERS).expect("the user's text");
    let snapshot = selection::snapshot(owner.0).expect("step 1");
    let baseline = selection::sequence_number();

    // The reader takes the clipboard the moment step 6 lets it go and asks for the text; this
    // thread does not let sent messages through before step 8 opens the clipboard itself.
    let reader = std::thread::spawn(move || {
        let window = TestWindow::create();
        read_at_once(window.0, baseline)
    });
    selection::promise_unicode_text(owner.0, CONVERSION, None).expect("step 6");
    std::thread::sleep(Duration::from_millis(50));

    let restored = selection::restore(owner.0, &snapshot);
    let read = reader.join().expect("the reader");
    let now = selection::read_unicode_text(owner.0)
        .ok()
        .flatten()
        .map(|text| text.to_string());
    let _ = selection::restore(owner.0, &keep);

    assert!(restored.is_ok(), "step 8 was locked out: {restored:?}");
    assert_eq!(read.as_deref(), Some(CONVERSION), "the reader got the text");
    assert_eq!(now.as_deref(), Some(USERS), "FR-64: the clipboard is back");
}

/// **The probe of решение 208.281 — a refused request leaves the promise alive.** A program the
/// paste did not go to asks for the text and gets nothing; then the text is given to anybody
/// (step 8 over) and a program asks again: the system asks this program's window once more
/// (`WM_RENDERFORMAT`), and the second reader gets the text. Were the promise dead after the
/// refusal, the paste after a refused clipboard service would read nothing.
#[test]
#[ignore = "writes to the machine's clipboard; run with --ignored --test-threads=1"]
fn a_refused_request_leaves_the_promise_for_the_next() {
    use std::sync::mpsc;

    let _serialised = serialised();
    let owner = Owner::create();
    let keep = selection::snapshot(owner.0).expect("the machine's clipboard, to put back");
    selection::write_unicode_text(owner.0, USERS).expect("the user's text");
    let baseline = selection::sequence_number();

    let (first_done, first_seen) = mpsc::channel();
    let (go, go_seen) = mpsc::channel::<()>();
    let reader = std::thread::spawn(move || {
        let window = TestWindow::create();
        let first = read_at_once(window.0, baseline);
        let _ = first_done.send(());
        let _ = go_seen.recv();
        let second = selection::read_unicode_text(window.0)
            .ok()
            .flatten()
            .map(|text| text.to_string());
        (first, second)
    });

    // The paste went to process 4 only — this test's reader is refused.
    selection::promise_unicode_text(owner.0, CONVERSION, Some(selection::Readers::of(&[4])))
        .expect("step 6");
    let pump_until = |seen: &mpsc::Receiver<()>| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while seen.try_recv().is_err() && Instant::now() < deadline {
            selection::let_sent_messages_through();
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    pump_until(&first_seen);
    let refused_held = selection::promise_held();

    selection::free_the_promise();
    let _ = go.send(());
    let (second_done, second_seen) = mpsc::channel();
    let waiter = std::thread::spawn(move || {
        let result = reader.join();
        let _ = second_done.send(());
        result
    });
    pump_until(&second_seen);
    let (first, second) = waiter.join().expect("the waiter").expect("the reader");
    let rendered = selection::rendered_for_process();
    let _ = selection::restore(owner.0, &keep);

    assert_eq!(first, None, "the refused reader got nothing");
    assert!(refused_held, "the promise outlives the refusal");
    assert_eq!(
        second.as_deref(),
        Some(CONVERSION),
        "the next reader was asked about again and got the text"
    );
    assert_eq!(rendered, Some(std::process::id()));
}
