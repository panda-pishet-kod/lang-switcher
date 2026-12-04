//! Integration tests for **stage E125, решение 208.275** — step 8 of FR-61 puts the user's
//! clipboard back when the application the `Ctrl+V` went to has read it (SPEC §10 №27), never
//! before the delay of section 7 and never after [`selection::PASTE_READ_CEILING`].
//!
//! * The wait itself, against applications played by the test with a clock of its own
//!   ([`selection::wait_for_paste_read`] through [`selection::PasteLooks`]): a fast reader, a slow
//!   one, a reader in two opens, a silent application, foreign readers, this program's own opens.
//! * On the machine's real clipboard (ignored: `--ignored --test-threads=1`): an application that
//!   reads 500 ms after the paste gets the conversion and the user's clipboard comes back after it
//!   — the imitation of the instrument of the stage; and an application that never reads gets the
//!   clipboard back by the ceiling (FR-64 is not weakened).

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use lang_switcher::selection::{
    self, PASTE_READ_CEILING, PASTE_READ_NAP, PASTE_READ_QUIET, PasteLooks, PasteRead, ProbeAnswer,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::DataExchange::{CloseClipboard, OpenClipboard};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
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

/// Opens of the clipboard by the milliseconds: `(from, to, window, process)`, and a clock that
/// moves by [`PASTE_READ_NAP`] at every nap.
struct Played {
    opens: Vec<(u64, u64, usize, u32)>,
    now: Duration,
}

impl PasteLooks for Played {
    fn opener(&mut self) -> Option<(usize, u32)> {
        let ms = u64::try_from(self.now.as_millis()).unwrap_or(u64::MAX);
        self.opens
            .iter()
            .find(|(from, to, _, _)| (*from..*to).contains(&ms))
            .map(|&(_, _, window, process)| (window, process))
    }

    fn elapsed(&mut self) -> Duration {
        self.now
    }

    fn nap(&mut self) {
        self.now += PASTE_READ_NAP;
    }
}

/// Plays `opens` against the wait with the delay of section 7 at its default, 200 ms. Answers
/// how it ended and when.
fn play(opens: &[(u64, u64, usize, u32)]) -> (PasteRead, u64) {
    let mut looks = Played {
        opens: opens.to_vec(),
        now: Duration::ZERO,
    };
    let read = selection::wait_for_paste_read(
        &mut looks,
        READER,
        OWN,
        Duration::from_millis(200),
        PASTE_READ_CEILING,
    );
    (
        read,
        u64::try_from(looks.now.as_millis()).unwrap_or(u64::MAX),
    )
}

const QUIET: u64 = PASTE_READ_QUIET.as_millis() as u64;
const CEILING: u64 = PASTE_READ_CEILING.as_millis() as u64;

/// **The case of Opera** (stage E125, the witness): the read comes 500 ms after the paste. Before
/// this stage step 8 restored at 200 ms, before the read; now it waits for the read and its quiet.
#[test]
fn a_slow_reader_is_waited_for() {
    let (read, at) = play(&[(500, 508, 0x99, READER)]);
    assert_eq!(read, PasteRead::Seen);
    assert_eq!(at, 508 + QUIET, "restored {at} ms after the paste");
}

/// A fast application — Notepad — reads at once: nothing changes for it, the snapshot goes back
/// at the delay of section 7 as before this stage.
#[test]
fn a_fast_reader_changes_nothing() {
    let (read, at) = play(&[(30, 31, 0x99, READER)]);
    assert_eq!((read, at), (PasteRead::Seen, 200));
}

/// Chromium reads the list of formats and then the text: the second open inside the quiet keeps
/// the snapshot away.
#[test]
fn a_read_in_two_opens_is_waited_for_whole() {
    let (read, at) = play(&[(400, 405, 0x99, READER), (450, 458, 0x99, READER)]);
    assert_eq!((read, at), (PasteRead::Seen, 458 + QUIET));
}

/// **FR-64 is not weakened:** an application that never reads gets its user's clipboard back by
/// the ceiling — and so does one whose read the looks miss.
#[test]
fn a_silent_application_gets_the_clipboard_back_by_the_ceiling() {
    assert_eq!(play(&[]), (PasteRead::Ceiling, CEILING));
}

/// The history of the clipboard, the service of a virtual machine and this program's own window
/// read the conversion too; none of them is the paste.
#[test]
fn foreign_readers_and_own_opens_do_not_count() {
    let (read, at) = play(&[
        (10, 15, 0x55, HISTORY),
        (300, 304, OWN, READER),
        (600, 605, 0x66, HISTORY),
    ]);
    assert_eq!((read, at), (PasteRead::Ceiling, CEILING));
}

/// A read still open at the ceiling does not hold the snapshot back past it.
#[test]
fn the_ceiling_is_the_ceiling() {
    let (read, at) = play(&[(1400, 3000, 0x99, READER)]);
    assert_eq!((read, at), (PasteRead::Ceiling, CEILING));
}

// ---------------------------------------------------------------------------------------
// On the machine's real clipboard
// ---------------------------------------------------------------------------------------

static CLIPBOARD: Mutex<()> = Mutex::new(());

fn serialised() -> MutexGuard<'static, ()> {
    CLIPBOARD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A message-only window of the predefined `STATIC` class, destroyed with the value — the
/// pattern of `tests\selection.rs`.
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

/// Writes the user's text, takes the snapshot step 1 would, writes the conversion step 6 would,
/// and starts an application that reads the clipboard `after` the paste (or never). Runs step 8
/// with `restore`, and answers what the application read and how long step 8 took.
fn a_paste(
    after: Option<Duration>,
    restore: impl FnOnce(HWND, &selection::Snapshot) -> Duration,
) -> (Option<String>, Duration, Option<String>) {
    let owner = TestWindow::create();
    let keep = selection::snapshot(owner.0).expect("the machine's clipboard, to put back");

    selection::write_unicode_text(owner.0, "the user's clipboard").expect("the user's text");
    let snapshot = selection::snapshot(owner.0).expect("step 1");
    selection::write_unicode_text(owner.0, "the conversion").expect("step 6");

    let application = after.map(|after| {
        std::thread::spawn(move || {
            let window = TestWindow::create();
            std::thread::sleep(after);
            // The read of a browser holds the clipboard open for 5 to 10 ms (the witness of stage E125,
            // Opera 141): 8 ms here, then the text is read.
            // SAFETY: a window of this thread; the clipboard is closed below if it was opened.
            if unsafe { OpenClipboard(Some(window.0)) }.is_ok() {
                std::thread::sleep(Duration::from_millis(8));
                // SAFETY: this thread opened the clipboard just above.
                let _ = unsafe { CloseClipboard() };
            }
            selection::read_unicode_text(window.0)
                .ok()
                .flatten()
                .map(|text| text.to_string())
        })
    });

    let took = restore(owner.0, &snapshot);
    let read =
        application.map(|thread| thread.join().expect("the application").unwrap_or_default());
    let now = selection::read_unicode_text(owner.0)
        .ok()
        .flatten()
        .map(|text| text.to_string());

    let _ = selection::restore(owner.0, &keep);
    (read, took, now)
}

/// **The imitation of the stage — red before решение 208.275.** An application that reads 500 ms
/// after the paste — the busy page of Opera — gets the conversion, and the user's clipboard is
/// back after it. Before this stage step 8 was [`selection::restore_after`] with the 200 ms of
/// section 7, and the application read «the user's clipboard» (the breakage experiment of the
/// stage puts the old door back and watches this fail).
#[test]
#[ignore = "writes to the machine's clipboard; run with --ignored --test-threads=1"]
fn an_application_that_reads_late_gets_the_conversion() {
    let _serialised = serialised();
    let delay = Duration::from_millis(200);
    let (read, took, now) = a_paste(Some(Duration::from_millis(500)), |owner, snapshot| {
        let started = Instant::now();
        selection::restore_after_paste(
            owner,
            snapshot,
            delay,
            ProbeAnswer::NONE,
            std::process::id(),
        )
        .expect("step 8");
        started.elapsed()
    });

    assert_eq!(
        read.as_deref(),
        Some("the conversion"),
        "the paste read the old clipboard"
    );
    assert_eq!(
        now.as_deref(),
        Some("the user's clipboard"),
        "FR-64: the clipboard is back"
    );
    assert!(took >= Duration::from_millis(500), "step 8 took {took:?}");
    assert!(took < PASTE_READ_CEILING, "the read was not seen: {took:?}");
}

/// **FR-64 is not weakened** (решение 208.275): an application that never reads — the paste went
/// nowhere, or its read was missed — gets the user's clipboard back by the ceiling.
#[test]
#[ignore = "writes to the machine's clipboard; run with --ignored --test-threads=1"]
fn a_silent_application_gets_the_clipboard_back_on_the_machine() {
    let _serialised = serialised();
    let (_, took, now) = a_paste(None, |owner, snapshot| {
        let started = Instant::now();
        selection::restore_after_paste(
            owner,
            snapshot,
            Duration::from_millis(200),
            ProbeAnswer::NONE,
            std::process::id(),
        )
        .expect("step 8");
        started.elapsed()
    });

    assert_eq!(now.as_deref(), Some("the user's clipboard"));
    assert!(
        took >= PASTE_READ_CEILING && took < PASTE_READ_CEILING + Duration::from_millis(300),
        "step 8 took {took:?}"
    );
}
