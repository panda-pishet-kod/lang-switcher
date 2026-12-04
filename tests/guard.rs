//! Integration checks of module `guard` — password-field detection, FR-70 to FR-73, SEC-06.
//!
//! Task **T-06-1**.
//!
//! # What is checked here and what is not
//!
//! The decisions of module `guard` are functions of their arguments wherever they could be made
//! ones, and those are driven by the unit tests inside `src\guard.rs`. What needs a **live
//! window** is here, and it is exactly level 2 of FR-72: a real control created with
//! `ES_PASSWORD`, asked the question FR-72 says to ask, through the call FR-72 says to use, with
//! the timeout FR-72 writes.
//!
//! ⚠ **No password is ever typed, in this file or anywhere else in the project.** The window
//! below is created empty, asked for the *mask character it paints* — a property of the control,
//! identical for every password box in the world — and destroyed. Nothing is typed into it and
//! its contents are never read; there is no call here that could return them (SEC-01, SEC-07).
//!
//! What is **not** here:
//!
//! * level 1 — it needs a credential process, and section 10 limitation 1 puts `LogonUI.exe` and
//!   `consent.exe` on the secure desktop, where this program never runs. The name comparison is a
//!   pure function and is driven in `src\guard.rs`;
//! * level 3 — `IUIAutomation::GetFocusedElement` answers about whatever has the keyboard focus
//!   **on the whole desktop**, so a test asserting on it would be asserting on what the machine
//!   happened to be doing. It is verified on the running program and by the bench of §11.5,
//!   position 14;
//! * the wiring of the gate into the input thread — it lives in `src\app.rs`, needs the three
//!   threads and a hook, and is verified on the running program.
//!
//! The last group of checks reads the sources of `src\` as text. That is not a stylistic
//! preference: acceptance points 9 and 17 of the task are stated as sweeps over `src\` — "UI
//! Automation is not called from the hook callback", "`SendMessage` is used nowhere" — and a
//! sweep somebody runs by hand once is a sweep that stops being true on the next commit.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use lang_switcher::guard::{self, Field};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, ES_PASSWORD, WINDOW_EX_STYLE, WINDOW_STYLE, WS_POPUP,
};
use windows::core::w;

/// Serialises the tests that write the **process-global** state of module `guard` — the published
/// field, the counters, the pending-probe flag and the exclusion table.
///
/// `cargo test` runs the tests of a binary in parallel, and every one of those is one location
/// for the whole process. The three tests below that write any of them take this first; the rest
/// of the file reads sources and asserts on pure functions and needs nothing.
///
/// The same device, and the same reason, as `MIRROR` in `tests\control.rs`. Task **T-06-3** added
/// it when it added a third writer: two of the three were already sharing the pending-probe flag
/// without saying so.
static GLOBAL_STATE: Mutex<()> = Mutex::new(());

// ---------------------------------------------------------------------------------------
// A control of our own — the only password field this project ever creates
// ---------------------------------------------------------------------------------------

/// A live `EDIT` control owned by this test, destroyed when the value is dropped.
///
/// Created as a `WS_POPUP` with no parent and never shown: the class is what level 2 looks at
/// and the style bit is what it asks about, and neither needs the control to be visible, to have
/// a parent or to have the focus. Nothing is typed into it — see the module note.
struct Editor(HWND);

impl Editor {
    /// Creates one, with `ES_PASSWORD` or without it.
    fn new(password: bool) -> Self {
        let style = if password {
            WINDOW_STYLE(WS_POPUP.0 | ES_PASSWORD as u32)
        } else {
            WS_POPUP
        };

        // SAFETY: `EDIT` is a system class registered for every process, so the `'static`
        // literal names a class that exists without this test registering anything. The window
        // name is null — the documented way to ask for no text — and no `lpParam` is passed, so
        // nothing of ours is handed to a window procedure. `None` for the parent, the menu and
        // the instance are all documented values for a popup created by the calling process. The
        // handle is checked below.
        let handle = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                None,
                style,
                0,
                0,
                120,
                24,
                None,
                None,
                None,
                None,
            )
        }
        .expect("an EDIT control of our own must be creatable");

        assert!(!handle.is_invalid(), "the control has a handle");

        Self(handle)
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        // SAFETY: `self.0` came from a successful `CreateWindowExW` above and is destroyed
        // exactly once — this type is neither `Copy` nor `Clone`. `DestroyWindow` requires the
        // calling thread to be the one that created the window, and it is: the value never
        // leaves the test body that made it.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// **Level 2 of FR-72 against a real `ES_PASSWORD` control.**
///
/// Three separate claims, and each of them is a line of the requirement:
///
/// * the class of such a control is the `Edit` FR-72 names, so level 2 applies to it at all;
/// * `SendMessageTimeout(EM_GETPASSWORDCHAR)` answers, and answers **non-zero**;
/// * a non-zero answer is the verdict `Password`, which is «буферизация отключена».
#[test]
fn a_real_es_password_control_is_recognised_by_level_two() {
    let editor = Editor::new(true);

    let class = guard::class_name(editor.0);
    assert!(
        guard::class_is_edit(&class),
        "an ES_PASSWORD control is of the class FR-72 names, and this one is {class:?}"
    );

    let mask = guard::password_char(editor.0);
    assert!(
        mask.is_some(),
        "a control of this process answers inside the fifty milliseconds of FR-72"
    );
    assert_ne!(
        mask,
        Some(0),
        "FR-72: an ES_PASSWORD control paints a mask character"
    );

    assert_eq!(
        guard::field_for_password_char(mask),
        Some(Field::Password),
        "FR-72 level 2: «ненулевой результат → буферизация отключена»"
    );
    assert!(!guard::buffering_allowed_for(Field::Password), "FR-70");
}

/// The same control **without** the style bit, so that the check above is measuring the bit and
/// not merely the fact that an `EDIT` exists.
///
/// A plain editor is not a verdict of its own — FR-72 names no level that concludes "ordinary"
/// before level 3 — but it must not be mistaken for a password field, which is what this pins.
#[test]
fn a_plain_edit_control_paints_no_mask() {
    let editor = Editor::new(false);

    assert!(guard::class_is_edit(&guard::class_name(editor.0)));

    assert_eq!(
        guard::password_char(editor.0),
        Some(0),
        "a control without ES_PASSWORD has no mask character"
    );
    assert_eq!(
        guard::field_for_password_char(guard::password_char(editor.0)),
        Some(Field::Ordinary)
    );
}

/// A window that is not an `Edit` at all never reaches level 2 — the class test is what stops
/// `EM_GETPASSWORDCHAR` from being sent to a control that has no idea what it means.
#[test]
fn a_window_that_is_not_an_edit_does_not_reach_level_two() {
    // SAFETY: `STATIC` is a system class registered for every process; every argument is the same
    // documented shape as in `Editor::new`, which the safety note there covers.
    let handle = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            None,
            WS_POPUP,
            0,
            0,
            120,
            24,
            None,
            None,
            None,
            None,
        )
    }
    .expect("a STATIC control must be creatable");

    let class = guard::class_name(handle);
    assert!(
        !guard::class_is_edit(&class),
        "a STATIC is not an Edit, and this one reports {class:?}"
    );

    // SAFETY: the handle came from the successful call above, is destroyed once, and this is the
    // thread that created it.
    let _ = unsafe { DestroyWindow(handle) };
}

// ---------------------------------------------------------------------------------------
// The published state — FR-71's interval and FR-73's default
// ---------------------------------------------------------------------------------------

/// **The FR-73 fall-back when there is nobody to answer.**
///
/// A test process has no watcher thread and therefore no watcher window, so
/// [`guard::note_focus_moved`] cannot hand the probe anywhere. Leaving the state at `Pending`
/// then would be a program that never buffers again; FR-73 says what an undeterminable field
/// means, and this is that path.
///
/// ⚠ This test writes process-global state — the published field and the counters — so it is the
/// only one in this file that does, and everything it asserts it asserts about values it set
/// itself in the same body.
#[test]
fn a_focus_change_with_no_watcher_thread_ends_in_the_fr73_default() {
    let _serialised = GLOBAL_STATE.lock().unwrap_or_else(PoisonError::into_inner);

    let before = guard::counters();

    guard::note_focus_moved_for(None);

    assert_eq!(
        guard::field(),
        Field::Undetermined,
        "FR-73: with nobody able to determine the field, buffering is on"
    );
    assert!(guard::buffering_allowed());
    assert!(
        !guard::password_field(),
        "SEC-04a: the flag is 0 when this is not a password field"
    );

    let after = guard::counters();
    assert_eq!(after.focus_changes, before.focus_changes + 1);
    assert_eq!(
        after.undetermined_verdicts,
        before.undetermined_verdicts + 1,
        "the FR-73 verdict is counted as one"
    );
    assert_eq!(
        after.probes, before.probes,
        "no probe ran: there was no thread to run it on"
    );
}

/// SEC-05: a probe nobody asked for does nothing.
///
/// [`guard::WM_APP_PROBE`] can be posted to this program's watcher window by any process at the
/// same integrity level. What that buys the sender is this: `false`, and not one Win32 call.
#[test]
fn a_probe_that_was_not_asked_for_does_nothing() {
    let _serialised = GLOBAL_STATE.lock().unwrap_or_else(PoisonError::into_inner);

    assert!(
        !guard::run_pending_probe(),
        "nothing is pending in a test process, so the forged message finds nothing"
    );
}

/// ⭐ **Task Т-22-2 — the race of finding №13, staged.**
///
/// `request_probe` used to read the flag before the post and write it back after, so a request
/// the other caller had made **and had accepted** in between was overwritten by a value that
/// predated both: the probe was cancelled, `Pending` stayed published, and buffering stayed off
/// until the next focus change. The comment above the function promised the opposite in as many
/// words.
///
/// # Why this is staged and not raced
///
/// The window is two instructions wide and belongs to two threads a test process does not have —
/// section 6.1 puts the configuration on the UI thread and the focus on the input one. Waiting for
/// it would be a test that is green because it lost. The interleaving is raised on purpose
/// instead, through `guard::stage` — feature `testing`, absent from the Release configuration —
/// at exactly the instruction it can happen at.
///
/// The failing half comes free: a test process has no watcher window, so every request made here
/// finds its post refused, which is the path the undo lives on.
///
/// # What is asserted, and what is deliberately not run
///
/// That a probe is **still wanted** afterwards. Not that the counter reads exactly one: when the
/// exchange finds the counter moved it declines to undo at all, so the refused caller's own step
/// is left standing beside the accepted one. That is deliberate and invisible — the only reader
/// of the counter is `run_pending_probe`, which asks "did anybody want a probe" and takes the
/// whole thing to nought in one swap, so one and two are the same answer.
///
/// The probe itself is **not** run: entering `run_pending_probe` is entering the three levels of
/// FR-72 against whatever window the machine happens to have in the foreground, which is a state
/// of the room and not of the code — the header of this file says why level 3 is out of scope
/// here. The property under test is the protocol, and the protocol is the counter.
///
/// ⚠ Writes the process-global probe counter; takes [`GLOBAL_STATE`] like the two tests above.
#[cfg(feature = "testing")]
#[test]
fn a_refused_probe_request_does_not_cancel_one_that_was_accepted() {
    use lang_switcher::guard::stage;

    let _serialised = GLOBAL_STATE.lock().unwrap_or_else(PoisonError::into_inner);

    stage::clear_probe_requests();

    assert_eq!(
        stage::probe_requests(),
        0,
        "the baseline both callers start from: nobody is waiting"
    );

    // The other caller's request lands between this one's refused post and its undo — the one
    // ordering that used to lose.
    stage::arm_one_accepted_request_under_the_next_refusal();

    guard::note_focus_moved_for(None);

    let standing = stage::probe_requests();

    assert!(
        standing > 0,
        "Т-22-2: a refused request must not cancel the accepted one; the counter says {standing}"
    );

    // The other half of the same rule, and the one the old code did get right: with nobody
    // underneath it, a request nobody can deliver leaves nothing behind. SEC-05 — a request left
    // waiting for nobody is a request a forged `WM_APP_PROBE` could spend.
    stage::clear_probe_requests();

    guard::note_focus_moved_for(None);

    assert_eq!(
        stage::probe_requests(),
        0,
        "SEC-05: a refused request with nobody underneath it takes itself back"
    );

    stage::clear_probe_requests();
}

/// **FR-14 — the probe is asked for and the state is left where it is**, task Т-48-2,
/// question **111.1**.
///
/// `note_focus_moved_keeping_buffer` is what `app::window_proc` answers a focus event the user's
/// own typing provoked with. Everything about the probe is the road
/// [`guard::note_focus_moved`] takes — a new generation, a request to the watcher thread, and
/// FR-73's default when there is nobody to ask — and the one difference is the difference the
/// user sees: [`Field::Pending`] is not published, so `buffering_allowed` goes on answering
/// `true` and the word in the buffer is still there when the hotkey arrives.
///
/// ⚠ **What this cannot stage, and where the other half is checked.** In a test process there is
/// no watcher window, so the request is refused and FR-73 answers `Undetermined` before the call
/// returns — the same wall `a_focus_change_with_no_watcher_thread_ends_in_the_fr73_default` runs
/// into, and the reason `Field::Pending` cannot be observed here in either function. So what is
/// asserted is what is observable: the counter moved, the request was made and taken back, and
/// the published state is one that records. That the exemption is refused outright in `Pending`
/// and `Password` is `tests\watchdog.rs`, where the gate itself lives
/// (`the_typing_rule_acts_only_while_recording_is_allowed`, decision П-4).
///
/// ⚠ This test writes process-global state, like the FR-73 test above, and asserts only about
/// values it set itself in the same body.
#[test]
fn a_focus_change_caused_by_typing_asks_for_the_probe_and_keeps_the_buffer() {
    let _serialised = GLOBAL_STATE.lock().unwrap_or_else(PoisonError::into_inner);

    let before = guard::counters();

    guard::note_focus_moved_keeping_buffer_for(None);

    assert!(
        guard::buffering_allowed(),
        "FR-14: the buffer is kept, which is the whole of what the rule buys the user"
    );
    assert_ne!(
        guard::field(),
        Field::Pending,
        "FR-14: the state is not moved to «ответа ещё нет»"
    );
    assert!(
        !guard::password_field(),
        "SEC-04a: the flag is 0 when this is not a password field"
    );

    // ⭐ **The probe *was* asked for, and this is how that is observable here.** `Undetermined`
    // is published by exactly one path — the `!request_probe()` arm — so reading it back is
    // reading that the request was made and refused for want of a watcher window. It is the
    // half of FR-71 that FR-14 keeps whole, and SEC-06 rests on it: the verdict comes back by
    // the ordinary road and a `Password` still empties the buffer in
    // `app::apply_buffering_gate`.
    assert_eq!(
        guard::field(),
        Field::Undetermined,
        "the probe was requested; with nobody to answer, FR-73 decides"
    );

    let after = guard::counters();
    assert_eq!(
        after.focus_changes,
        before.focus_changes + 1,
        "the focus change is counted, exempt or not"
    );

    #[cfg(feature = "testing")]
    {
        use lang_switcher::guard::stage;

        assert_eq!(
            stage::probe_requests(),
            0,
            "SEC-05: a refused request with nobody underneath it takes itself back"
        );

        stage::clear_probe_requests();
    }
}

// ---------------------------------------------------------------------------------------
// Stage E123 — a classic console window is answered without the probe
// ---------------------------------------------------------------------------------------

/// **A classic console window gets its verdict at once** — stage E123 (2026-11-26, решение
/// 208.254, вариант (а) контролёра).
///
/// The window is this test's own, of class `ConsoleWindowClass` registered by this process, and
/// message-only (`HWND_MESSAGE`): it has a class like any window, can never come to the front and is
/// on nobody's screen. The verdict is read through the real `GetClassNameW` and the real name of
/// this process, exactly as the input thread reads them for the console in front.
mod classic_console {
    use std::sync::{OnceLock, PoisonError};

    use lang_switcher::guard::{self, Field};

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_MESSAGE, RegisterClassW,
        WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSW,
    };
    use windows::core::{PCWSTR, w};

    use super::GLOBAL_STATE;

    /// The plainest possible window procedure.
    ///
    /// # Safety
    ///
    /// Called by the system with the arguments of a live window's message, which are exactly what
    /// `DefWindowProcW` takes.
    unsafe extern "system" fn plain_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    /// Registers `class` once per process — a class name is per process, and two tests asking for
    /// it must not fail on the second registration.
    fn registered(class: PCWSTR, once: &'static OnceLock<()>) {
        once.get_or_init(|| {
            // SAFETY: `None` asks for the handle of the running executable — the documented use.
            let instance = unsafe { GetModuleHandleW(None) }.expect("GetModuleHandleW");

            let description = WNDCLASSW {
                lpfnWndProc: Some(plain_proc),
                hInstance: instance.into(),
                lpszClassName: class,
                ..Default::default()
            };

            // SAFETY: `description` is a live, fully initialised `WNDCLASSW` whose two pointers —
            // the window procedure and the static class name — outlive the call and the class.
            // NFR-13: a zero atom is the documented failure and is examined.
            let atom = unsafe { RegisterClassW(&description) };
            assert_ne!(
                atom,
                0,
                "RegisterClassW: {}",
                std::io::Error::last_os_error()
            );
        });
    }

    /// A message-only window of `class`, destroyed when the value is dropped.
    struct Window(HWND);

    impl Window {
        fn of(class: PCWSTR, once: &'static OnceLock<()>) -> Self {
            registered(class, once);

            // SAFETY: `None` asks for the handle of the running executable — the documented use.
            let instance = unsafe { GetModuleHandleW(None) }.expect("GetModuleHandleW");

            // SAFETY: the class name is the one registered above; `HWND_MESSAGE` as the parent asks
            // for a message-only window; every other argument is a plain value or a null option.
            // NFR-13: the `Result` is examined.
            let handle = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    class,
                    PCWSTR::null(),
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
            .expect("a message-only window of our own class");

            Self(handle)
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            // SAFETY: `self.0` came from a successful `CreateWindowExW` on this thread and is
            // destroyed exactly once — this type is neither `Copy` nor `Clone`.
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }

    static CONSOLE_CLASS: OnceLock<()> = OnceLock::new();
    static TERMINAL_CLASS: OnceLock<()> = OnceLock::new();
    static OTHER_CLASS: OnceLock<()> = OnceLock::new();

    fn console() -> Window {
        Window::of(w!("ConsoleWindowClass"), &CONSOLE_CLASS)
    }

    fn terminal() -> Window {
        Window::of(w!("CASCADIA_HOSTING_WINDOW_CLASS"), &TERMINAL_CLASS)
    }

    static PROGMAN_CLASS: OnceLock<()> = OnceLock::new();
    static WORKERW_CLASS: OnceLock<()> = OnceLock::new();

    fn progman() -> Window {
        Window::of(w!("Progman"), &PROGMAN_CLASS)
    }

    fn workerw() -> Window {
        Window::of(w!("WorkerW"), &WORKERW_CLASS)
    }

    fn other() -> Window {
        Window::of(w!("LangSwE123NotAConsole"), &OTHER_CLASS)
    }

    /// The name of this process, as FR-84 compares it.
    fn own_name() -> String {
        std::env::current_exe()
            .expect("a running test binary has a path")
            .file_name()
            .and_then(|name| name.to_str())
            .expect("and a name")
            .to_owned()
    }

    /// ⭐ **The verdict is there at once, and no probe ran** — on both roads of a focus change.
    ///
    /// Measured before (stage E123, `Test_VM`, `Test_VM10`): the probe of a console that had just
    /// come to the front answered 210–700 ms late, and the word typed in between was lost. A test
    /// process has no watcher thread, so the probe road ends in FR-73's `Undetermined` here — and
    /// that is what tells the two roads apart: `Ordinary` can come from nowhere but the class.
    #[test]
    fn a_classic_console_window_is_answered_at_once_and_not_probed() {
        let _serialised = GLOBAL_STATE.lock().unwrap_or_else(PoisonError::into_inner);

        // Section 7's default: nothing excluded.
        assert_eq!(guard::publish_exclusions(&[]), 0);

        let console = console();
        let before = guard::counters();

        guard::note_focus_moved_for(Some(console.0));

        assert_eq!(
            guard::field(),
            Field::Ordinary,
            "E123: a classic console window is an ordinary field the moment it has the focus"
        );
        assert!(
            guard::buffering_allowed(),
            "and its strokes are recorded at once"
        );
        assert!(!guard::excluded());

        let after = guard::counters();
        assert_eq!(after.focus_changes, before.focus_changes + 1);
        assert_eq!(after.ordinary_verdicts, before.ordinary_verdicts + 1);
        assert_eq!(
            after.probes, before.probes,
            "the probe of FR-72 did not run"
        );

        // The road of FR-14 — a focus event of the user's own typing — answers the same.
        guard::note_focus_moved_keeping_buffer_for(Some(console.0));

        assert_eq!(guard::field(), Field::Ordinary);
        assert_eq!(guard::counters().probes, before.probes);

        // Control: a window of any other class takes the probe road, which in a test process ends
        // in FR-73 — the class, and not the window being ours, is what decided above.
        let other = other();

        guard::note_focus_moved_for(Some(other.0));

        assert_eq!(
            guard::field(),
            Field::Undetermined,
            "a window that is not a classic console is probed, as before"
        );
    }

    /// **FR-84 is answered on the console as it is everywhere** — the exclusion of the process
    /// behind the console window stands without the probe (the shared body `verdict_by_process`).
    #[test]
    fn an_excluded_program_in_a_classic_console_stays_excluded() {
        let _serialised = GLOBAL_STATE.lock().unwrap_or_else(PoisonError::into_inner);

        let console = console();

        assert_eq!(guard::publish_exclusions(&[own_name()]), 1);

        guard::note_focus_moved_for(Some(console.0));

        let excluded = guard::excluded();
        let field = guard::field();
        let buffering = guard::buffering_allowed();

        // Section 7's default put back before anything is asserted — process-global state.
        assert_eq!(guard::publish_exclusions(&[]), 0);

        assert!(
            excluded,
            "FR-84: the excluded program behind the console is excluded"
        );
        assert_eq!(
            field,
            Field::Undetermined,
            "FR-84 ends the verdict as the probe ends it"
        );
        assert!(
            !buffering,
            "FR-84: nothing is recorded in an excluded program"
        );
    }

    /// **Windows Terminal is answered the same way** — the second console host class of FR-42а
    /// (stage E123, word of the controller after the measurement: at a password prompt in Windows
    /// Terminal the probe of UI Automation answered `ordinary` every time, so it protects nothing
    /// there, and a terminal just opened lost ≈ 0.4 s of strokes to it).
    #[test]
    fn a_windows_terminal_window_is_answered_at_once_and_not_probed() {
        let _serialised = GLOBAL_STATE.lock().unwrap_or_else(PoisonError::into_inner);

        assert_eq!(guard::publish_exclusions(&[]), 0);

        let terminal = terminal();
        let before = guard::counters();

        guard::note_focus_moved_for(Some(terminal.0));

        assert_eq!(
            guard::field(),
            Field::Ordinary,
            "E123: a Windows Terminal window is an ordinary field the moment it has the focus"
        );
        assert!(guard::buffering_allowed());

        let after = guard::counters();
        assert_eq!(after.ordinary_verdicts, before.ordinary_verdicts + 1);
        assert_eq!(
            after.probes, before.probes,
            "the probe of FR-72 did not run"
        );
    }

    /// **The desktop of explorer is answered at once too** — stage E123, variant (б1) of the
    /// controller. Between the Run box closing and a console it starts coming to the front, the
    /// desktop holds the focus for a moment; its probe of UI Automation held the watcher thread for
    /// ≈ 100–350 ms, and the events of the console's window waited behind it (sampled, `Test_VM`).
    /// The desktop has no password field to protect, so it needs no probe; both of its top-level
    /// classes — `Progman`, and `WorkerW` that stands in for it behind a slideshow wallpaper.
    #[test]
    fn the_desktop_of_explorer_is_answered_at_once_and_not_probed() {
        let _serialised = GLOBAL_STATE.lock().unwrap_or_else(PoisonError::into_inner);

        assert_eq!(guard::publish_exclusions(&[]), 0);

        for desktop in [progman(), workerw()] {
            let before = guard::counters();

            guard::note_focus_moved_for(Some(desktop.0));

            assert_eq!(
                guard::field(),
                Field::Ordinary,
                "E123 (б1): the desktop is an ordinary field the moment it has the focus"
            );

            let after = guard::counters();
            assert_eq!(after.ordinary_verdicts, before.ordinary_verdicts + 1);
            assert_eq!(
                after.probes, before.probes,
                "the probe of FR-72 did not run"
            );
        }
    }
}

/// **«Отказано» и «нечего делать» — разные вещи, и FR-100 их различает** — task Т-49-2.
///
/// The third tone of FR-100 sounds where this program **would not act**, and nowhere else. All
/// eight combinations, because the distinction that matters is not the obvious one: three of the
/// four states switch buffering **off**, and only one of those three is a refusal.
#[test]
fn a_refusal_is_a_password_field_or_an_exclusion_and_nothing_else() {
    // FR-70 and FR-84 — the two the user named: «такие случаи как ввод пароля».
    assert!(guard::refuses_in(Field::Password, false));
    assert!(
        guard::refuses_in(Field::Ordinary, true),
        "FR-84: an excluded process"
    );
    assert!(guard::refuses_in(Field::Password, true));

    // ⚠ **`Pending` is the one that catches people out.** Buffering is off there, exactly as it
    // is in a password field — and it is not a refusal: «ответа ещё нет» is not knowing, and a
    // program that sounded «отказано» while its own probe was still running would be saying
    // something it has not established. The press changed nothing, which is `Press::Idle`.
    assert!(
        !guard::buffering_allowed_for(Field::Pending),
        "the premise: buffering really is off in Pending too"
    );
    assert!(
        !guard::refuses_in(Field::Pending, false),
        "…and it is still not a refusal"
    );

    // FR-73 says an undeterminable field is one this program records in, so nothing is refused.
    assert!(!guard::refuses_in(Field::Undetermined, false));
    assert!(!guard::refuses_in(Field::Ordinary, false));

    // The exclusion overrides every field state, which is what makes it the first term.
    for field in [
        Field::Pending,
        Field::Ordinary,
        Field::Password,
        Field::Undetermined,
    ] {
        assert!(
            guard::refuses_in(field, true),
            "{field:?}: FR-84 refuses whatever the field turns out to be"
        );
    }
}

/// The four states and the two answers, as the rest of the program sees them.
#[test]
fn the_flag_of_sec04a_is_one_bit_and_follows_the_state() {
    // The pure rule, for all four states at once. The live flag is asserted against the state
    // the test above establishes; asserting it here as well would be asserting on the order two
    // tests happened to run in.
    assert!(!guard::buffering_allowed_for(Field::Password));
    assert!(!guard::buffering_allowed_for(Field::Pending));
    assert!(guard::buffering_allowed_for(Field::Ordinary));
    assert!(guard::buffering_allowed_for(Field::Undetermined));
}

/// The budget of the interval is a number, and it is the sum of the bounds the three levels are
/// given rather than a wish.
///
/// ⚠ **An equality and not «≤ 2000», task T-13-12.** The inequality this test used to carry was
/// true of the constant before the correction (1050) and true of it after (1550), and true of any
/// other wrong value in between — it could not tell the documented width of the [`Field::Pending`]
/// window from the width the calls actually have. What is asserted now is the arithmetic itself:
/// the number, and the four terms it is the sum of.
#[test]
fn the_pending_interval_is_bounded_by_the_budgets_of_the_levels() {
    assert_eq!(guard::PASSWORD_CHAR_TIMEOUT_MS, 50, "FR-72 writes fifty");

    // FR-73 is unreachable without a bound on level 3, and the interval in which nothing is
    // buffered has to stay a small number of seconds — a user who typed for longer than that
    // without the buffer following would notice. Both are properties of constants, so they are
    // checked where a constant is checked: at compile time.
    const _: () = assert!(guard::UIA_TIMEOUT_MS > 0);
    const _: () = assert!(guard::PROBE_BUDGET_MS == 1_550);

    // The sum, term by term, as `is_password_element` and `automation` actually spend it: fifty
    // for level 2's `SendMessageTimeout`, one `SetConnectionTimeout` for reaching the provider,
    // and one `SetTransactionTimeout` for **each** of the two cross-process calls level 3 makes —
    // `GetFocusedElement` and `CurrentIsPassword`.
    assert_eq!(
        guard::PROBE_BUDGET_MS,
        guard::PASSWORD_CHAR_TIMEOUT_MS + 3 * guard::UIA_TIMEOUT_MS,
        "the connection is one budget and each of level 3's two transactions is another"
    );

    assert_eq!(
        guard::PROBE_BUDGET_MS,
        1_550,
        "50 + 500 + 500 + 500; it read 1050 until task T-13-12 counted the second transaction"
    );
}

// ---------------------------------------------------------------------------------------
// The sweeps of acceptance points 9 and 17 — over the sources, every time
// ---------------------------------------------------------------------------------------

/// One source file, read as text **with its line endings normalised to `\n`**.
///
/// # ⚠ Why every read in this file goes through here — task **T-13-12**, addendum
///
/// `.gitattributes` holds this tree in CRLF (`* text=auto eol=crlf`), and `cargo fmt` in its
/// **writing** mode takes the `\r` back out of whatever it reformats. One and the same file is
/// therefore `\r\n` after a fresh checkout and `\n` after a format, and any sweep whose needle
/// contains a newline answers differently on the two — one thing for whoever just ran `cargo fmt`
/// and another for whoever checks the work out.
///
/// That is not hypothetical in this project. `tests\hook.rs` **carried** a sweep that looked for
/// `"\n}\n"` and **was red** on the canonical tree for exactly this reason; the sweep in
/// `the_winevent_callback_names_nothing_of_module_guard_and_the_probe_has_one_dispatch_site`
/// below **was green** for exactly this reason, which is worse — a red sweep is visible, and a
/// sweep that has silently stopped bounding what it reads is not.
///
/// ⚠ **Past tense since task Т-22-10** (finding м17 of the audit of 2026-09-01): both of those
/// sweeps have been normalised — `tests\hook.rs` by task T-13-9, which says so in its own
/// documentation and in the past tense, and this file by the cure below. The paragraph is kept
/// because the reason it names is still the reason this function exists; what it may not do is go
/// on describing a red test that has been green for nine stages.
///
/// The cure is to normalise once, at the only place a source file is read, so that everything
/// downstream sees `\n` whatever is on the disk, and the line-ending style of the working tree
/// becomes cosmetic. Nothing else in this file changes meaning: [`code_lines_with`] already
/// trimmed the `\r` off each line, and line numbers are untouched — `\r\n` and `\n` are one line
/// either way.
fn read_normalised(path: &Path) -> String {
    let text = fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("{} must be readable: {error}", path.display()));

    text.replace("\r\n", "\n")
}

/// Every `.rs` file under `src\`, with its path.
fn sources() -> Vec<(PathBuf, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut out = Vec::new();

    for entry in fs::read_dir(&root).expect("src\\ must be readable") {
        let path = entry.expect("a readable directory entry").path();

        if path.extension().is_some_and(|extension| extension == "rs") {
            out.push((path.clone(), read_normalised(&path)));
        }
    }

    assert!(out.len() >= 12, "every module of section 6.2 was read");
    out
}

/// The file name of a path under `src\`, as the assertion messages spell it.
fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_owned()
}

/// One named module of `src\`, read as text — line endings normalised, see [`read_normalised`].
fn source_of(module: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join(module);

    read_normalised(&path)
}

/// Lines of `text` that contain `needle` and are not comment lines.
///
/// The whole point of these sweeps is to separate a **call** from a sentence about a call: this
/// file and `src\guard.rs` both discuss `SendMessage` and UI Automation at length, and a sweep
/// that counted prose would be a sweep nobody could keep green.
fn code_lines_with<'a>(text: &'a str, needle: &str) -> Vec<(usize, &'a str)> {
    text.lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line.trim()))
        .filter(|(_, line)| {
            !line.starts_with("//") && !line.starts_with("///") && !line.starts_with("//!")
        })
        .filter(|(_, line)| line.contains(needle))
        .collect()
}

/// **Acceptance point 9, as a test rather than as a grep somebody ran once.**
///
/// FR-71 calls UI Automation inside the hook «категорически запрещено». The callback lives in
/// `src\hook.rs`, and so does everything it calls that is not another module's public function,
/// so the check is: **not one UI Automation name occurs in `src\hook.rs` at all**, in code or in
/// prose, and every occurrence anywhere under `src\` is in `src\guard.rs`.
///
/// That is stronger than "the callback does not call it" and is what makes it checkable: a
/// future edit that put a UI Automation call anywhere on the hook's path would have to name one
/// of these symbols in `hook.rs` first.
///
/// ⭐ **Stage E119, tasks T-119-4 and T-119-3 (решения 208.142, 208.113, 208.164): the second owner
/// is module `flags`, and it is admitted by the thread it runs on.** The layout flag reads the name
/// of the input indicator of Windows (a console in front, where FR-52 is blind) and presses that
/// indicator on Windows 11 (a click on the flag) — UI Automation of explorer's taskbar, not of the
/// window the person types in, so nothing of FR-71's password question; and not in module guard,
/// whose product code may not read a name at all (`module_guard_formats_nothing_it_learned…`). What
/// FR-71 and §6.1 ask is kept: the hook never, the watcher thread only. So module `flags` reaches
/// UI Automation through exactly two doors, `answer_console` and `answer_list_open`, and each is
/// called once in the whole program — by the window procedure, behind `is_watcher_window(hwnd)`.
#[test]
fn no_ui_automation_name_occurs_anywhere_near_the_hook() {
    const UIA_NAMES: [&str; 6] = [
        "IUIAutomation",
        "CUIAutomation",
        "GetFocusedElement",
        "CurrentIsPassword",
        "UIA_IsPassword",
        "UIAutomationCore",
    ];
    const OWNERS: [&str; 2] = ["flags.rs", "guard.rs"];
    const FLAG_DOORS: [&str; 2] = [
        "crate::flags::answer_console()",
        "crate::flags::answer_list_open()",
    ];

    for (path, text) in sources() {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();

        for symbol in UIA_NAMES {
            let hits: Vec<usize> = text
                .lines()
                .enumerate()
                .filter(|(_, line)| line.contains(symbol))
                .map(|(index, _)| index + 1)
                .collect();

            if hits.is_empty() {
                continue;
            }

            assert!(
                OWNERS.contains(&name.as_str()),
                "FR-71: {symbol} occurs in src\\{name} at lines {hits:?}; UI Automation belongs to \
                 module guard (and, for the input indicator, module flags) on the watcher thread, \
                 and above all not to the hook"
            );
        }

        if name != "app.rs" {
            for door in FLAG_DOORS {
                let bare = door.trim_start_matches("crate::").trim_end_matches("()");

                assert!(
                    code_lines_with(&text, &format!("{bare}(")).is_empty(),
                    "src\\{name} calls {door}: the UI Automation of module flags is the watcher \
                     window's, called from app.rs and nowhere else"
                );
            }
        }
    }

    let app = source_of("app.rs");
    let lines: Vec<&str> = app.lines().collect();

    for door in FLAG_DOORS {
        let calls: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter(|(_, line)| {
                let line = line.trim();
                !line.starts_with("//") && line.contains(door)
            })
            .map(|(at, _)| at)
            .collect();

        assert_eq!(
            calls.len(),
            1,
            "src\\app.rs: {door} is called exactly once — by the watcher window"
        );

        let gate = lines[..calls[0]]
            .iter()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or(&"");

        assert!(
            gate.trim_start().starts_with("if ") && gate.contains("is_watcher_window(hwnd)"),
            "src\\app.rs: {door} stands behind is_watcher_window(hwnd) — the line above it is \
             {gate:?}"
        );
    }
}

/// **Acceptance point 17.** `SendMessageTimeout` is what FR-72 names, and a plain `SendMessage`
/// is what it forbids by implication: to a window whose thread is not pumping, `SendMessage`
/// blocks the caller for ever, and the caller here holds the `WinEvent` subscriptions of §6.1.
///
/// The sweep is over the whole of `src\` and not only over `guard.rs`, because the requirement is
/// about the program and not about one module.
#[test]
fn send_message_is_used_nowhere_and_the_timeout_is_the_fifty_of_fr72() {
    for (path, text) in sources() {
        for (line_number, line) in code_lines_with(&text, "SendMessage") {
            assert!(
                line.contains("SendMessageTimeout"),
                "FR-72: a bare SendMessage in {} at line {line_number}: {line}",
                path.display()
            );
        }
    }

    // And the one call that exists is made with the number FR-72 writes, taken from the constant
    // rather than spelled out at the call site.
    let guard_source = source_of("guard.rs");

    assert!(
        guard_source.contains("PASSWORD_CHAR_TIMEOUT_MS,"),
        "the timeout argument is the constant, so the two cannot drift apart"
    );
    assert_eq!(guard::PASSWORD_CHAR_TIMEOUT_MS, 50);
}

/// **Acceptance point 12.** The subscription of `EVENT_OBJECT_FOCUS` is the one task T-03-3 made,
/// and this task raised no second one: `SetWinEventHook` occurs in `src\watchdog.rs` — and, since
/// stage E119, in `src\flags.rs`, which subscribes nothing of focus.
///
/// ⭐ **Stage E119, task T-119-4, решение 208.142.** The layout flag of FR-90б learns that the
/// list of layouts at the clock closed (Windows 10 tells a choice by the mouse there by nothing
/// else) from a second subscription: `flags::ListWatch`, on the UI thread, only while the flag is
/// on, for the process `explorer` alone — SPEC §6.1 names it under the UI thread. It is admitted
/// here by what it subscribes, not by its file name: the range is `EVENT_OBJECT_DESTROY` …
/// `EVENT_OBJECT_HIDE`, and module `flags` names neither `EVENT_OBJECT_FOCUS` nor
/// `EVENT_SYSTEM_FOREGROUND` anywhere in its code. A focus subscription there, or a subscription
/// in a third module, fails this test.
#[test]
fn the_focus_subscription_is_still_the_only_one_in_the_program() {
    let mut owners = Vec::new();

    for (path, text) in sources() {
        if !code_lines_with(&text, "SetWinEventHook").is_empty() {
            owners.push(
                path.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default()
                    .to_owned(),
            );
        }
    }

    owners.sort();

    assert_eq!(
        owners,
        ["flags.rs", "watchdog.rs"],
        "the WinEvent subscriptions belong to module watchdog and, for the list of layouts, to \
         module flags — to no other"
    );

    let flags = source_of("flags.rs");

    for focus in ["EVENT_OBJECT_FOCUS", "EVENT_SYSTEM_FOREGROUND"] {
        assert!(
            code_lines_with(&flags, focus).is_empty(),
            "src\\flags.rs: {focus} — the focus and the foreground are module watchdog's \
             subscription, the flag's is the list of layouts only"
        );
    }

    let lines: Vec<&str> = flags.lines().map(str::trim).collect();
    let calls: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| !line.starts_with("//") && line.starts_with("SetWinEventHook("))
        .map(|(at, _)| at)
        .collect();

    assert_eq!(
        calls.len(),
        1,
        "src\\flags.rs: exactly one call of SetWinEventHook, the one of ListWatch"
    );

    let range = &lines[calls[0] + 1..calls[0] + 3];

    assert_eq!(
        range,
        ["EVENT_OBJECT_DESTROY,", "EVENT_OBJECT_HIDE,"],
        "src\\flags.rs: ListWatch subscribes the range EVENT_OBJECT_DESTROY … EVENT_OBJECT_HIDE \
         (the list of layouts closing) and nothing wider"
    );
}

/// **SEC-01, SEC-07 over the module that reads other programs' windows.** Nothing module `guard`
/// learns may become text that is stored: no journal line, no panic, no file.
///
/// The two things it *does* report through `app::report_non_critical` are operation **names** —
/// `'static` strings written here — and `diag::Operation::from_name` narrows even those onto a
/// closed table. What this pins is that no formatting macro anywhere in the module builds a
/// string out of something it read from another process.
#[test]
fn module_guard_formats_nothing_it_learned_about_another_program() {
    let text = source_of("guard.rs");

    // Everything below `mod tests` is test code and is allowed its assertion messages.
    //
    // The boundary is required rather than fallen back from — task **T-13-12**, addendum. This
    // is the nearest relative of the sweep over `win_event_proc` below and not a clone of it:
    // the needle carries no newline, so this one never depended on the line endings, and losing
    // the boundary would **widen** an absence check rather than empty it. It is still a boundary
    // silently lost, and this file no longer has one of those.
    let (product, _) = text
        .split_once("mod tests {")
        .expect("src\\guard.rs: no `mod tests {` — the product half cannot be bounded");

    for forbidden in [
        "format!",
        "println!",
        "eprintln!",
        "panic!",
        "write!",
        "writeln!",
        "unwrap()",
        "expect(",
        "dbg!",
        "WM_GETTEXT",
        "ValuePattern",
        "TextPattern",
        "CurrentName",
    ] {
        let hits = code_lines_with(product, forbidden);

        assert!(
            hits.is_empty(),
            "SEC-01/SEC-07/NFR-14: {forbidden} occurs in the product half of src\\guard.rs at \
             {hits:?}"
        );
    }
}

/// **NFR-14.** Every `unsafe` block in the module carries a `// SAFETY:` note above it.
#[test]
fn every_unsafe_in_module_guard_carries_a_safety_note() {
    let text = source_of("guard.rs");

    let lines: Vec<&str> = text.lines().collect();
    let mut blocks = 0;

    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim();

        if !trimmed.contains("unsafe {") || trimmed.starts_with("//") {
            continue;
        }

        blocks += 1;

        // The note is the nearest comment above the statement the block belongs to, so the search
        // walks up over the argument lines of a multi-line call.
        let noted = lines[..index]
            .iter()
            .rev()
            .take(12)
            .any(|above| above.trim_start().starts_with("// SAFETY:"));

        assert!(
            noted,
            "NFR-14: the unsafe block at src\\guard.rs line {} has no // SAFETY: note",
            index + 1
        );
    }

    assert!(
        blocks > 0,
        "the sweep found the unsafe blocks it was aimed at"
    );
}

// ---------------------------------------------------------------------------------------
// FR-84 — the process exclusion list (task T-06-3)
// ---------------------------------------------------------------------------------------

/// **Acceptance point 9, as a sweep rather than as a grep somebody ran once.**
///
/// The chain that answers "which process owns the foreground window" —
/// `GetForegroundWindow`, `GetWindowThreadProcessId`, `OpenProcess`,
/// `QueryFullProcessImageNameW` — does not fit in the hundred microseconds NFR-01 gives the
/// callback, and `OpenProcess` can be refused, which costs the same as a success. So the check is
/// the strongest checkable form of "not on the hook path": **not one of those names occurs in
/// `src\hook.rs` at all**, in code or in prose.
///
/// `GetGUIThreadInfo` rides along for the same reason: it is level 2's way of asking another
/// thread what has the focus, and it is another cross-thread call the callback must not make.
///
/// The reading of the *name* is narrower still and is asserted as such:
/// `QueryFullProcessImageNameW` occurs in `src\guard.rs` and in no other module of the program.
#[test]
fn no_call_that_reads_a_process_name_occurs_anywhere_near_the_hook() {
    const PROCESS_NAMES: [&str; 5] = [
        "GetForegroundWindow",
        "GetWindowThreadProcessId",
        "OpenProcess(",
        "QueryFullProcessImageNameW",
        "GetGUIThreadInfo",
    ];

    for (path, text) in sources() {
        let module = file_name(&path);

        for symbol in PROCESS_NAMES {
            let hits: Vec<usize> = text
                .lines()
                .enumerate()
                .filter(|(_, line)| line.contains(symbol))
                .map(|(index, _)| index + 1)
                .collect();

            if hits.is_empty() {
                continue;
            }

            assert_ne!(
                module, "hook.rs",
                "NFR-01: {symbol} occurs in src\\hook.rs at lines {hits:?}; determining the \
                 process is the watcher thread's work and never the callback's"
            );

            if symbol == "QueryFullProcessImageNameW" {
                assert_eq!(
                    module, "guard.rs",
                    "the name of a process is read in module guard and nowhere else; {symbol} \
                     occurs in src\\{module} at lines {hits:?}"
                );
            }
        }
    }
}

/// **Acceptance point 10, and it holds in a form stronger than the point asks for.**
///
/// The point is that the callback reads only an atomic flag. What is asserted is that the
/// callback reads **nothing of module `guard` whatever**: `src\hook.rs` names no item of it, so
/// there is no flag on the hook path to read, correctly or otherwise.
///
/// The flag is read one thread-hop away, by `app::apply_buffering_gate`, on the input thread's
/// message loop — which is where section 6.3 puts the reader — and what the gate does with it is
/// take the typing buffer away. A stroke in a password field or an excluded process therefore
/// meets the presence check `buffer::record` performs for every stroke on the machine and takes
/// its shorter arm: FR-70 and FR-84 cost the callback **less** than the ordinary case, not more.
#[test]
fn the_hook_callback_names_nothing_of_module_guard() {
    let hook = source_of("hook.rs");

    let hits = code_lines_with(&hook, "guard::");

    assert!(
        hits.is_empty(),
        "§6.3: src\\hook.rs reaches into module guard at {hits:?}; the flag is read by the input \
         thread's message loop and not by the callback"
    );

    // And the reader really is where this claims it is.
    let app = source_of("app.rs");

    assert!(
        !code_lines_with(&app, "guard::buffering_allowed()").is_empty(),
        "the gate on the input thread is what reads the published state"
    );
}

/// **Acceptance point 16 — FR-96 works in an excluded process, and it is a property of position.**
///
/// The emergency combination is handled at the top of `keyboard_hook_proc`, before `classify` is
/// reached and therefore before `buffer::record` exists as a possibility. Nothing of this task can
/// stand in front of it, because nothing of this task is in that file at all (see the test above),
/// and what FR-84 does — take the typing buffer away — happens below the return that FR-96 never
/// gets to.
///
/// So the check is on the order of the lines: within `keyboard_hook_proc`, the test of FR-96
/// precedes the decision, and no call into `buffer` or `guard` precedes either.
#[test]
fn the_emergency_combination_is_reached_before_any_logic_this_task_touches() {
    let hook = source_of("hook.rs");

    let callback = hook
        .split_once("unsafe extern \"system\" fn keyboard_hook_proc")
        .map(|(_, after)| after)
        .expect("src\\hook.rs must contain the callback of FR-01");

    let first = |needle: &str| {
        code_lines_with(callback, needle)
            .first()
            .map(|(line, _)| *line)
    };

    let emergency = first("is_emergency_key").expect("FR-96 is tested in the callback");
    let exit = first("emergency_exit()").expect("and acted on there");
    let decision = first("guarded_decision").expect("the ordinary decision follows it");

    assert!(
        emergency < exit && exit < decision,
        "FR-96: the emergency test is at {emergency}, the exit at {exit} and the decision at \
         {decision}; the combination is handled first, before any other logic of the callback"
    );

    for later in ["buffer::", "guard::", "classify("] {
        for (line, text) in code_lines_with(callback, later) {
            assert!(
                line > emergency,
                "FR-96: {text:?} at line {line} of the callback stands before the emergency test \
                 at {emergency}"
            );
        }
    }
}

/// **Acceptance points 12 and 19.** The heavy part is out of the `WinEvent` callback, and nothing
/// on the path that reads the exclusion list takes a lock.
///
/// Point 12 is the same sweep as the one for `SetWinEventHook` above, read from the other side:
/// module `guard` contains no `WinEvent` callback, so the heavy part cannot be in one. Where it
/// *is* — the watcher thread's message loop, reached through the `WM_APP_FLUSH` the subscription
/// of task T-03-3 already posts — is asserted by `app.rs` naming `run_pending_probe` on the
/// watcher window.
///
/// Point 19 is NFR-04 and section 6.3: the list is **published** into a table of atomics and
/// searched without a lock, so an update cannot block a reader and a reader cannot block the
/// program. A module that names no blocking primitive cannot put one on a read path.
#[test]
fn the_list_is_published_and_the_heavy_part_is_out_of_the_callback() {
    let guard_source = source_of("guard.rs");

    // Required rather than fallen back from — task **T-13-12**, addendum; see the same split in
    // `module_guard_formats_nothing_it_learned_about_another_program`.
    let (product, _) = guard_source
        .split_once("mod tests {")
        .expect("src\\guard.rs: no `mod tests {` — the product half cannot be bounded");

    for blocking in [
        "Mutex", "RwLock", "Condvar", "OnceLock", "LazyLock", ".lock(", "Barrier", "mpsc",
    ] {
        let hits = code_lines_with(product, blocking);

        assert!(
            hits.is_empty(),
            "NFR-04, §6.3: {blocking} occurs in the product half of src\\guard.rs at {hits:?}; the \
             exclusion list is published, not shared"
        );
    }

    // Nor does the module go to the file itself: §6.1 gives the configuration to the UI thread,
    // and what crosses to the watcher thread is a published value.
    for reader in ["fs::", "File::", "read_to_string", "settings::"] {
        let hits = code_lines_with(product, reader);

        assert!(
            hits.is_empty(),
            "§6.1: {reader} occurs in the product half of src\\guard.rs at {hits:?}"
        );
    }

    // And the module raises no subscription of its own — point 11 from this side.
    assert!(
        code_lines_with(product, "SetWinEventHook").is_empty(),
        "the subscription of EVENT_SYSTEM_FOREGROUND is the one task T-03-3 made"
    );

    // The heavy part runs on the watcher window, which is what puts it off both callbacks.
    let app = source_of("app.rs");

    let probe: Vec<(usize, &str)> = code_lines_with(&app, "run_pending_probe");

    assert!(
        !probe.is_empty(),
        "the probe is dispatched from the window procedure"
    );

    assert!(
        app.contains("crate::guard::WM_APP_PROBE && is_watcher_window(hwnd)"),
        "NFR-10, §6.1: the probe runs on the watcher window and on no other"
    );
}

/// **The probe is not in the `WinEvent` callback either, and it is dispatched from one place** —
/// task **T-06-1a**, and the third of the three places FR-71 and section 6.1 keep it out of.
///
/// Two tests already hold the other two: `the_hook_callback_names_nothing_of_module_guard` keeps
/// it out of the keyboard callback, and `the_list_is_published_and_the_heavy_part_is_out_of_the_
/// callback` asserts the dispatch line names the watcher window. What was never asserted is the
/// middle one — that `watchdog::win_event_proc`, which the system calls **synchronously from
/// inside the delivery of every focus event in the session**, does not reach module `guard`.
/// Tens of milliseconds of UI Automation there would be paid by whichever program raised the
/// event, not by this one.
///
/// The check is on the body of the callback and on the dispatch site together, because either
/// half alone can be satisfied while the property is false: a callback that names nothing of
/// `guard` still runs the probe if `app.rs` calls `run_pending_probe` from somewhere the watcher
/// window test does not cover, and one guarded dispatch line proves nothing if there is a second,
/// unguarded one.
#[test]
fn the_winevent_callback_names_nothing_of_module_guard_and_the_probe_has_one_dispatch_site() {
    let watchdog = source_of("watchdog.rs");

    let start = watchdog
        .find("unsafe extern \"system\" fn win_event_proc(")
        .expect("src\\watchdog.rs carries the WinEvent callback");

    // To the first brace that closes at column zero — the end of the function, and the end of
    // everything the system runs inside its own event delivery.
    let remainder = &watchdog[start..];

    // ⚠ **No silent fall-back — task T-13-12, addendum by the controller's direction.**
    //
    // This line used to read `.map_or(body, |end| …)`: "if the closing brace cannot be found,
    // sweep the rest of the file instead". The brace could not be found — the needle carries a
    // newline and the tree is CRLF (see `read_normalised`) — so the sweep below ran over the
    // whole tail of `src\watchdog.rs` and **passed**, because none of these names occurs as code
    // anywhere in that tail either. A green test asserting nothing about the callback is worse
    // than a red one: nobody comes to look at it.
    //
    // A boundary that cannot be found is a broken sweep, and a broken sweep must fail.
    let end = remainder.find("\n}\n").expect(
        "src\\watchdog.rs: no closing brace in the first column after win_event_proc, so the body \
         of the callback cannot be bounded — the sweep below would assert nothing",
    );

    let body = &remainder[..end + "\n}\n".len()];

    // And the cut really cut: a body that is the whole remainder is the degenerate case above
    // wearing a different mask, so it is asserted against rather than trusted.
    assert!(
        body.len() < remainder.len(),
        "the body of win_event_proc was bounded ({} bytes) rather than taken as the rest of the \
         file ({} bytes)",
        body.len(),
        remainder.len()
    );

    for name in [
        "guard::",
        "run_pending_probe",
        "note_focus_moved",
        "determine",
        "WM_APP_PROBE",
    ] {
        let hits = code_lines_with(body, name);

        assert!(
            hits.is_empty(),
            "FR-71, §6.1: {name} occurs in the body of win_event_proc at {hits:?}; the callback \
             the system drives holds up every source of focus events in the session"
        );
    }

    // One dispatch site, and it is the guarded one. `run_pending_probe` is the entry to the
    // three levels of FR-72, so counting its callers counts the ways the probe can start.
    for (path, text) in sources() {
        let name = file_name(&path);
        let hits = code_lines_with(&text, "run_pending_probe");

        match name.as_str() {
            "guard.rs" => {}
            "app.rs" => {
                assert_eq!(
                    hits.len(),
                    1,
                    "the probe is started from exactly one place in src\\app.rs, and it is {hits:?}"
                );

                let (line, _) = hits[0];
                let guard_is_above = text
                    .lines()
                    .skip(line.saturating_sub(3))
                    .take(3)
                    .any(|above| above.contains("is_watcher_window(hwnd)"));

                assert!(
                    guard_is_above,
                    "§6.1: the one dispatch of the probe stands under the watcher-window test"
                );
            }
            _ => assert!(
                hits.is_empty(),
                "run_pending_probe occurs in src\\{name} at {hits:?}; only the window procedure \
                 may start a probe"
            ),
        }
    }
}

/// **The live half of the name read, against a name that is known** — NFR-13.
///
/// `OpenProcess` and `QueryFullProcessImageNameW` are what level 1 of FR-72 and the whole of
/// FR-84 stand on, and until this task a `None` from them was invisible: it let the chain fall
/// through to levels 2 and 3, which is what a correct read of an ordinary process does as well.
/// FR-84 has no level to fall through to, so the read is checked here against the one process
/// whose name a test knows for certain — its own.
#[test]
fn the_live_process_name_read_answers_for_this_process() {
    let expected = std::env::current_exe()
        .ok()
        .and_then(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .map(str::to_owned)
        })
        .expect("a running test binary has a file name");

    let read = guard::process_file_name(std::process::id())
        .expect("NFR-13: this process can read its own image name");

    assert_eq!(
        guard::fold_process_name(&read),
        guard::fold_process_name(&expected),
        "the name Win32 reports for this process is the name of its own binary"
    );

    // And the value really is a bare name rather than the path it was cut out of.
    assert!(!read.contains('\\') && !read.contains('/'), "{read:?}");
}

/// **The exclusion list against this process's own name** — acceptance point 18, and acceptance
/// point 23 in the small.
///
/// The name is the one Windows would report for this very binary, taken from `current_exe`, so
/// what is checked is the real string and not a convenient one. Nothing is excluded before the
/// list names it, everything the list names is matched however it is spelled, and the default of
/// section 7 is put back at the end.
#[test]
fn the_published_list_recognises_this_process_by_its_own_name() {
    let _serialised = GLOBAL_STATE.lock().unwrap_or_else(PoisonError::into_inner);

    let exe = std::env::current_exe().expect("a running test binary has a path");

    let name = exe
        .file_name()
        .and_then(|name| name.to_str())
        .expect("and a name")
        .to_owned();

    // Section 7's default: `processes = []`, and nothing is excluded.
    assert_eq!(guard::publish_exclusions(&[]), 0);
    assert!(
        !guard::is_excluded_name(&name),
        "FR-84: the default list excludes nothing, this process included"
    );

    // The user writes the name in whatever case they please.
    assert_eq!(guard::publish_exclusions(&[name.to_uppercase()]), 1);

    for spelling in [name.clone(), name.to_uppercase(), name.to_lowercase()] {
        assert!(
            guard::is_excluded_name(&spelling),
            "FR-84: {spelling} is the name that was published, in another case"
        );
    }

    // Or writes the whole path, which FR-84 says is the same program: «имён процессов».
    let path = exe.to_string_lossy().into_owned();

    assert_eq!(guard::publish_exclusions(&[path]), 1);
    assert!(
        guard::is_excluded_name(&name),
        "FR-84: a configured path is compared by its last component"
    );

    // A neighbour of the same name plus something is a different program.
    let mut neighbour = name.clone();
    neighbour.push_str(".exe");

    assert!(!guard::is_excluded_name(&neighbour));
    assert!(!guard::is_excluded_name("notepad.exe"));

    // Section 7's default put back — this is process-global state and the rest of the run must see
    // the program as it starts.
    assert_eq!(guard::publish_exclusions(&[]), 0);
    assert!(!guard::is_excluded_name(&name));
    assert_eq!(
        guard::counters().exclusion_read_retries,
        0,
        "no search had to be repeated: nothing else in this process publishes"
    );
}

/// ⭐ **Task Т-22-8, finding м9 of the audit of 2026-09-01 — the two ceilings agree, and a name
/// the field accepts is never dropped by `guard`.**
///
/// The exclusion name field of the settings dialog limits what the user may type with
/// `EM_LIMITTEXT`, which counts **UTF-16 units**; [`guard::publish_exclusions`] refuses a name
/// over [`guard::MAX_EXCLUSION_NAME_BYTES`] **bytes of UTF-8** and does not truncate it. The two
/// numbers were chosen independently — sixty-four against a hundred and twenty-eight — on the
/// belief that a character costs at most two bytes. It costs three: every character from `U+0800`
/// to `U+FFFF` is one UTF-16 unit and three bytes, so forty-three of them passed the field, went
/// into the list, were written to `config.toml` and were dropped here, leaving nothing but a
/// number in `exclusions_refused`. The user saw the name in the list they had just applied, and
/// the program went on recording in the process they had excluded.
///
/// # Why the test is written from the field's side
///
/// Because the invariant is the field's promise, not `guard`'s: `guard` was always entitled to
/// refuse an over-long name, and the defect is a dialog that hands it one. So this fills the field
/// to its exact ceiling with the worst characters there are and asks `guard` — through its own
/// door, not through arithmetic — whether it kept the name.
///
/// ⚠ Writes the process-global exclusion table; takes [`GLOBAL_STATE`] and puts section 7's
/// default back, exactly as the test above does.
#[test]
fn a_name_the_exclusion_field_accepts_is_never_dropped_by_the_guard() {
    use lang_switcher::settings::EXCLUSION_NAME_CHARS;

    let _serialised = GLOBAL_STATE.lock().unwrap_or_else(PoisonError::into_inner);

    // The worst a UTF-16 unit can cost: a BMP character, one unit, three bytes of UTF-8. Not a
    // character outside the basic plane — four bytes, but **two** units, which is two per unit.
    let worst = '\u{0800}';

    assert_eq!(worst.len_utf8(), 3);
    assert_eq!(worst.encode_utf16(&mut [0u16; 2]).len(), 1);

    let full: String = std::iter::repeat_n(worst, EXCLUSION_NAME_CHARS).collect();

    assert_eq!(
        full.encode_utf16().count(),
        EXCLUSION_NAME_CHARS,
        "a full field, measured in the unit EM_LIMITTEXT counts"
    );

    assert_eq!(guard::publish_exclusions(&[]), 0);

    assert_eq!(
        guard::publish_exclusions(std::slice::from_ref(&full)),
        1,
        "Т-22-8: {} bytes is what a full field weighs, and the ceiling of guard is {}",
        full.len(),
        guard::MAX_EXCLUSION_NAME_BYTES
    );
    assert!(
        guard::is_excluded_name(&full),
        "and the name the user typed is the name that matches"
    );

    // One unit more than the field allows is the name that used to slip through it. `guard` still
    // refuses it — that half was never wrong — and now nothing can hand it one.
    let over: String = std::iter::repeat_n(worst, EXCLUSION_NAME_CHARS + 1).collect();

    assert!(over.len() > guard::MAX_EXCLUSION_NAME_BYTES);
    assert_eq!(
        guard::publish_exclusions(std::slice::from_ref(&over)),
        0,
        "guard refuses a name over its ceiling rather than truncating it"
    );
    assert!(!guard::is_excluded_name(&over));

    // Section 7's default put back — process-global state, and the rest of the run must see the
    // program as it starts.
    assert_eq!(guard::publish_exclusions(&[]), 0);
    assert!(!guard::is_excluded_name(&full));
}

// ---------------------------------------------------------------------------------------
// The key of SEC-04a — condition 2, a flag and not the content
// ---------------------------------------------------------------------------------------

/// **Acceptance point 22.** The channel carries `password_field`, it carries it as `0` or `1`,
/// and it carries nothing else that this task added.
#[cfg(feature = "testing")]
#[test]
fn the_channel_publishes_the_flag_and_not_the_field() {
    use lang_switcher::control;

    assert!(
        control::KEYS.contains(&"password_field"),
        "SEC-04a: the key SEC-06 is proved through is emitted"
    );

    let text = control::render(&control::snapshot());

    let line = text
        .lines()
        .find(|line| line.starts_with("password_field="))
        .expect("the key is on the wire");

    let value = line.split_once('=').expect("key=value").1;

    assert!(
        value == "0" || value == "1",
        "condition 2 of SEC-04a: a flag and not the content, and this is {value:?}"
    );

    assert!(
        text.is_ascii(),
        "no decoded character can be riding in the payload"
    );
}

// ---------------------------------------------------------------------------------------
// Task T-52-3 — FR-84 reaches the hotkey, and it reaches it through the gate
// ---------------------------------------------------------------------------------------

/// **The publication path of FR-84 for the hotkey, and it is the same path the buffer takes.**
///
/// FR-95 names «список исключений (FR-84)» as the remedy for an application that needs the
/// hotkey for itself, and task T-52-3 made the remedy real. What this pins is *where* the
/// verdict is read: the input thread's gate — the one function that already re-reads the
/// published state after every message — copies it into module `hook`'s own static, and the
/// callback goes on naming nothing of this module at all.
///
/// A source check rather than a behavioural one because the gate is private to `app` and runs
/// on a thread with a window, a hook and a typing buffer; the behaviour on the far side of the
/// hand-off is measured in `tests\hook.rs`, which drives `classify` directly.
#[test]
fn the_exclusion_verdict_reaches_the_hotkey_through_the_gate_on_the_input_thread() {
    let app = source_of("app.rs");

    let publications = code_lines_with(&app, "hook::set_hotkey_yields(");

    assert!(
        !publications.is_empty(),
        "FR-84: nothing publishes the exclusion verdict to the hotkey path"
    );

    assert!(
        publications
            .iter()
            .all(|(_, line)| line.contains("guard::excluded()")),
        "FR-84: the hotkey must yield on the exclusion and on nothing else, at {publications:?}"
    );

    // And it is published from the gate, which is the function section 6.3 puts on the input
    // thread's message loop beside the reader of the buffering flag.
    let gate = app
        .split("fn apply_buffering_gate()")
        .nth(1)
        .expect("the gate is still where the buffer is decided");
    let gate = gate
        .split("\n}")
        .next()
        .expect("the body of the gate is bounded");

    assert!(
        gate.contains("hook::set_hotkey_yields("),
        "FR-84: the verdict is published somewhere other than the gate"
    );

    // The contract of this module is unchanged by the addition: the callback still reaches into
    // it for nothing. `the_hook_callback_names_nothing_of_module_guard` above says so from the
    // other side; this says the new line did not become the exception.
    let hook = source_of("hook.rs");

    assert!(
        code_lines_with(&hook, "guard::").is_empty(),
        "§6.3: the hotkey's exclusion is a published flag, not a question asked in the callback"
    );
}

/// **A password field still suppresses the hotkey and still refuses** — FR-70, the pin task
/// T-52-3 needs most.
///
/// The two exemptions of FR-100's third tone are a password field and an excluded process, and
/// task T-52-3 changed what happens in **one** of them. In a password field the hotkey stays
/// ours: it is suppressed, the conversion is attempted, there is nothing to convert because the
/// buffer was never kept, and the user hears the dull thud that tells them the program decided
/// not to act. Giving the key to the application there would hand `Pause` to a login form for
/// no reason at all.
#[test]
fn a_password_field_does_not_give_the_hotkey_away() {
    // The premise: both states switch buffering off and both are refusals…
    assert!(!guard::buffering_allowed_for(Field::Password));
    assert!(guard::refuses_in(Field::Password, false));
    assert!(guard::refuses_in(Field::Ordinary, true));

    // …and only one of them is an exclusion. `excluded` is the second half of the published
    // word and is independent of the field: a password field in an ordinary process answers
    // `false`, which is what keeps the hotkey ours there.
    for field in [
        Field::Password,
        Field::Pending,
        Field::Ordinary,
        Field::Undetermined,
    ] {
        assert!(
            !guard::refuses_in(field, false) || field == Field::Password,
            "only a password field refuses without an exclusion"
        );
    }

    // The publication above binds the hotkey to `excluded()`, and nothing else in the word can
    // raise it — which is the whole of «в поле пароля глухой стук остаётся».
    let app = source_of("app.rs");

    assert!(
        code_lines_with(&app, "hook::set_hotkey_yields(")
            .iter()
            .all(|(_, line)| !line.contains("buffering_allowed") && !line.contains("field()")),
        "FR-70: the hotkey must not be given away on a password field"
    );
}

// =========================================================================================
// FR-82 — a held name is not by itself a second copy. Finding Н24, task T-41-5
// =========================================================================================

/// **Finding Н24, task T-41-5 — the table of four the verdict of FR-82 is decided by.**
///
/// «Один экземпляр на сеанс» stood on one fact: a named object either existed or did not. Any
/// program of this user could create an object of that name **first** — by design, or by the
/// far likelier accident of choosing the same string — and the real Lang Switcher would then
/// decide it was the second copy, say so, and leave. Worse, and this is what the finding is
/// named for: with the name held by an object of the wrong *type*, or with rights that refuse
/// us, the leaving was **silent**. The person saw a program that would not start, with no cause
/// on the screen and nothing on the disk.
///
/// A second fact closes it: a window of this program's **own class**, anywhere in the session.
/// The two together say which of the three things happened, and nothing about either fact comes
/// out of a message or a stranger's memory.
#[test]
fn a_held_name_is_a_second_copy_only_when_a_window_of_ours_answers() {
    use lang_switcher::app::{InstanceVerdict, instance_verdict};

    for (taken, window, expected, what) in [
        (
            false,
            false,
            InstanceVerdict::TheInstance,
            "the ordinary start: nobody had the name",
        ),
        (
            false,
            true,
            InstanceVerdict::TheInstance,
            "a free name settles it whatever else is on the screen",
        ),
        (
            true,
            true,
            InstanceVerdict::SecondCopy,
            "held, and a window of ours answers — FR-82 exactly as before",
        ),
        (
            true,
            false,
            InstanceVerdict::NameTakenByAStranger,
            "held, and nothing of ours anywhere — the name is somebody else's",
        ),
    ] {
        let verdict = instance_verdict(taken, window);

        println!("name taken {taken}, our window {window} -> {verdict:?} ({what})");

        assert_eq!(verdict, expected, "{what}");
    }
}

/// **The two halves of task T-41-5 that no table can drive, swept over `src\app.rs`.**
///
/// * the search for a window of ours stands **after** the name is asked for and **before** any
///   window of this process exists — so a hit can only be another copy, never this one;
/// * both early exits of `run` write the ring to the file before they return. Until this task
///   `diag::dump_on_shutdown` had exactly one caller — `thread_body(Role::Ui)` — and neither
///   early exit reaches a thread, so everything the ring held on those paths died in memory.
///   That is part (а) of the finding, and it is the half that could be paid at once.
#[test]
fn both_early_exits_of_the_program_write_the_journal_to_the_file() {
    let app = source_of("app.rs");

    let body_at = app
        .find("pub fn run() -> ExitCode {")
        .expect("`run` must be in app.rs");
    let body = &app[body_at..];
    let end = body
        .find("\n}\n")
        .expect("`run` closes with a brace of its own");
    let body = &body[..end];

    println!("--- run ---\n{body}");

    let acquire = body
        .find("SingleInstance::acquire()")
        .expect("the name is asked for in `run`");
    let search = body
        .find("a_window_of_ours_is_up()")
        .expect("and a window of ours is looked for in `run`");

    assert!(
        acquire < search,
        "the window is looked for **after** the name — before it there is nothing to decide"
    );
    assert!(
        !body.contains("run_as_first_instance(instance);\n    a_window_of_ours_is_up"),
        "and before this process has built a window of its own, so a hit is never itself"
    );

    // Both early exits write, and they write by **different** rules — решение 125а. The second
    // copy of FR-82 obeys the person's own setting; the refusal of `CreateMutexW` does not,
    // because on that path there is no window, no second copy and nothing else for the person
    // to read at all.
    assert_eq!(
        body.matches("flush_the_journal_of_an_early_exit();")
            .count(),
        1,
        "the second copy of FR-82 writes the ring on its way out, obeying the setting"
    );
    assert_eq!(
        body.matches("leave_the_cause_of_a_refused_start_on_the_disk();")
            .count(),
        1,
        "and a refused name writes it whatever the setting says — решение 125а, вариант 2"
    );

    // The ordinary flush obeys the person: it publishes what the file holds, then dumps.
    let body_of = |name: &str| {
        let at = app
            .find(name)
            .unwrap_or_else(|| panic!("{name} must be in app.rs"));
        let rest = &app[at..];
        let end = rest
            .find("\n}")
            .expect("a function closes with a brace of its own");

        rest[..end].to_owned()
    };

    let obedient = body_of("fn flush_the_journal_of_an_early_exit() {");

    assert!(
        obedient.contains("settings::read_from(&path)")
            && obedient.contains("crate::diag::set_log_enabled(config.diagnostics.log_enabled)")
            && obedient.contains("crate::diag::dump_on_shutdown()"),
        "the configuration has not been read on this path, so the person's own setting is read \
         and published here before the dump — otherwise the dump would always see the default, \
         off"
    );

    // And the exception publishes `true` instead of asking — one named exception, in one place.
    let exception = body_of("fn leave_the_cause_of_a_refused_start_on_the_disk() {");

    println!("--- the one exception ---\n{exception}");

    assert!(
        exception.contains("crate::diag::set_log_enabled(true)")
            && exception.contains("crate::diag::dump_on_shutdown()"),
        "решение 125а: a refused start leaves its cause on the disk whatever the setting says"
    );
    assert!(
        !exception.contains("read_from"),
        "and it does not ask the file anything — the point of it is that the answer is known"
    );
    assert_eq!(
        app.matches("crate::diag::set_log_enabled(true)").count(),
        1,
        "there is exactly one place in this program that overrides the journal switch"
    );
}

/// ⭐ **Task T-37-2, finding С24 — level 3 holds no borrow of its cell while a call leaves the
/// thread.**
///
/// # What was measured before the repair
///
/// The watcher thread is an STA. While it waits inside a UI Automation client call, Windows does
/// not deliver **posted** messages to its windows — and does deliver **sent** ones: premise П1 of
/// stage E37, `scratchpad-E37\posylki-p1-reentry*.log`, 0 re-entries out of 42 for a posted
/// `WM_APP+1` and 33 out of 42 for one sent with `SendNotifyMessageW`, against a provider that was
/// slow either on `WM_GETOBJECT` or on `IsPassword`. Any process at this integrity level can send
/// `WM_APP_PROBE` to the watcher window (SEC-05), so a probe that is pending while the first one
/// waits is entered a second time **inside** the first — and `is_password_element` held
/// `cell.borrow_mut()` across both of its calls, which on a second entry is not a refusal but a
/// panic. The same probe in the shape this test asks for: 33 re-entries, 0 conflicts.
///
/// # What is swept
///
/// The body of `is_password_element` names no borrow of the cell at all, and still makes both
/// calls; the borrow that remains is in `automation_client`, which makes neither. The cut is the
/// **product half** of the file, so the needles below cannot be found in the unit tests of the
/// module, and it is bounded at the item's closing brace, so it cannot run on into the next one.
///
/// ⚠ The control of the cut: both calls are found in the body taken.
#[test]
fn level_three_holds_no_borrow_of_its_cell_while_a_call_leaves_the_thread() {
    let source = source_of("guard.rs");
    let product = source
        .split_once("\n#[cfg(test)]\nmod tests {")
        .expect("src\\guard.rs ends in its own test module")
        .0;

    let body_of = |signature: &str| -> &str {
        let at = product
            .find(signature)
            .unwrap_or_else(|| panic!("src\\guard.rs must contain {signature:?}"));
        let rest = &product[at..];
        let end = rest
            .find("\n}\n")
            .expect("the item closes with a brace in column 0");
        &rest[..end]
    };

    let probe = body_of("fn is_password_element() -> Option<bool> {");

    assert!(
        !code_lines_with(probe, "GetFocusedElement()").is_empty()
            && !code_lines_with(probe, "CurrentIsPassword()").is_empty(),
        "control: both calls into another process must be in the body taken"
    );

    for borrow in ["AUTOMATION", "borrow_mut", "borrow()"] {
        let hits = code_lines_with(probe, borrow);

        assert!(
            hits.is_empty(),
            "С24: `is_password_element` holds its cell while its calls leave the thread — a \
             second probe entered inside the first panics on the borrow: {hits:?}"
        );
    }

    let client = body_of("fn automation_client() -> Option<IUIAutomation> {");

    assert!(
        !code_lines_with(client, "AUTOMATION.with").is_empty(),
        "the borrow lives in `automation_client`"
    );
    for call in ["GetFocusedElement", "CurrentIsPassword"] {
        assert!(
            code_lines_with(client, call).is_empty(),
            "С24: and nothing in `automation_client` calls another process ({call})"
        );
    }
}

/// ⭐ **Task T-37-3, finding С5 — a verdict is published for the control it was determined for,
/// and the order of the check is swept.**
///
/// The probe and the events that say the focus moved share the watcher thread. While a probe runs
/// the thread does not take its queue, so the generation that would turn the verdict away has not
/// been raised yet, and a verdict determined for a field the person has already left is published
/// as current — the typical `Tab` from a login to a password. The repair reads **which window and
/// which control** have the focus before `determine()` and again after it, and refuses to publish
/// when they differ; the generation check of task T-13-12 stays where it is, inside `publish`.
///
/// Swept here: the target is taken **before** the levels run, compared **after** them, the refusal
/// is counted in `MISMATCHED_VERDICTS`, and all of it happens **before** `publish(`. The staged half
/// — a probe whose focus moves while it runs — is
/// `a_verdict_is_not_published_for_a_control_the_focus_left_while_the_probe_ran` below.
///
/// ⚠ The control of the cut: `determine()` and `publish(` are found in the body taken.
#[test]
fn the_probe_compares_the_focus_before_and_after_it_runs_and_before_it_publishes() {
    let source = source_of("guard.rs");
    let product = source
        .split_once("\n#[cfg(test)]\nmod tests {")
        .expect("src\\guard.rs ends in its own test module")
        .0;

    let at = product
        .find("pub fn run_pending_probe() -> bool {")
        .expect("src\\guard.rs must contain `run_pending_probe`");
    let rest = &product[at..];
    let body = &rest[..rest
        .find("\n}\n")
        .expect("the item closes with a brace in column 0")];

    let position = |needle: &str| -> Option<usize> {
        body.lines()
            .scan(0usize, |offset, line| {
                let here = *offset;
                *offset += line.len() + 1;
                Some((here, line.trim()))
            })
            .filter(|(_, line)| !line.starts_with("//"))
            .find(|(_, line)| line.contains(needle))
            .map(|(here, _)| here)
    };

    let determine =
        position("let verdict = determine();").expect("control: the levels run in the body taken");
    let publish = position("publish(verdict, generation);")
        .expect("control: the verdict is published in the body taken");

    let before = position("let target = focus_target();");
    let after = position("if focus_moved_since(target) {");
    let counted = position("MISMATCHED_VERDICTS.fetch_add(1");

    assert!(
        before.is_some_and(|at| at < determine),
        "С5: which window and which control have the focus must be read BEFORE the levels run"
    );
    assert!(
        after.is_some_and(|at| determine < at && at < publish),
        "С5: and read again AFTER them, before the verdict is published"
    );
    assert!(
        counted.is_some_and(|at| after.is_some_and(|after| after < at) && at < publish),
        "С5: a verdict refused for another control is counted on its own, before the publication"
    );
}

/// ⭐ **Task T-37-3, finding С5, staged — a verdict is not published for a control the focus left
/// while the probe ran.**
///
/// # Why this is staged and not raced
///
/// The window is two hops between two threads, and one of them is the watcher thread of a product
/// this process is not. The interleaving is raised on purpose instead, through `guard::stage` —
/// feature `testing`, absent from the Release configuration — at exactly the instruction it can
/// happen at: after the levels have run and before the verdict is compared.
///
/// # What runs, and why it is safe to run here
///
/// `run_pending_probe` for real: the levels of FR-72 against whatever window is in front. This test
/// thread has no COM apartment, so level 3 cannot create its client and answers «no answer» at once
/// — no call into another process is made by it — and levels 1 and 2 read a process name and send
/// one bounded `EM_GETPASSWORDCHAR`. What the verdict **says** is not asserted; whether it was
/// **published** is, and that is read off the counters the publication moves.
///
/// # The positive control
///
/// The same probe with the focus left alone publishes its verdict and refuses nothing — so a flat
/// line in the staged run is a refusal and not a probe that publishes nothing anywhere.
///
/// ⚠ Its red is not a compile error: on the base the seam did not exist. It is shown by mutation —
/// the refusal removed from `run_pending_probe` — in `scratchpad-E37\t37-3-red-staged.log`.
#[cfg(feature = "testing")]
#[test]
fn a_verdict_is_not_published_for_a_control_the_focus_left_while_the_probe_ran() {
    use lang_switcher::guard::stage;

    fn published(counters: guard::Counters) -> u32 {
        counters.password_verdicts + counters.ordinary_verdicts + counters.undetermined_verdicts
    }

    let _serialised = GLOBAL_STATE.lock().unwrap_or_else(PoisonError::into_inner);

    stage::clear_probe_requests();

    // --- The positive control: the focus stays put, the verdict lands.
    stage::ask_for_a_probe();
    let before = guard::counters();

    assert!(
        guard::run_pending_probe(),
        "control: the probe that was asked for runs"
    );

    let after = guard::counters();

    assert_eq!(after.probes, before.probes + 1);
    assert_eq!(
        published(after),
        published(before) + 1,
        "control: a probe whose focus stayed where it was publishes its verdict"
    );
    assert_eq!(
        after.mismatched_verdicts, before.mismatched_verdicts,
        "control: and refuses nothing"
    );

    // --- The finding: the focus moves while the levels run.
    let field_before = guard::field();

    stage::ask_for_a_probe();
    stage::arm_focus_move_during_the_next_probe();

    let before = guard::counters();

    assert!(guard::run_pending_probe(), "the probe runs");

    let after = guard::counters();

    println!(
        "staged: probes {} -> {}, published {} -> {}, mismatched {} -> {}, stale {} -> {}",
        before.probes,
        after.probes,
        published(before),
        published(after),
        before.mismatched_verdicts,
        after.mismatched_verdicts,
        before.stale_verdicts,
        after.stale_verdicts
    );

    assert_eq!(after.probes, before.probes + 1, "the levels ran");
    assert_eq!(
        published(after),
        published(before),
        "С5: a verdict determined for a control the focus has left must not be published"
    );
    assert_eq!(
        after.mismatched_verdicts,
        before.mismatched_verdicts + 1,
        "С5: the refusal is counted on its own"
    );
    assert_eq!(
        after.stale_verdicts, before.stale_verdicts,
        "and it is not the generation's refusal — the generation did not move"
    );
    assert_eq!(
        guard::field(),
        field_before,
        "the state the refused verdict would have replaced stands"
    );

    stage::clear_probe_requests();
}

/// ⭐ **Task T-37-6, decision 126г, staged — a return to the desktop asks for a probe of the field
/// when a window is in front, and touches nothing else.**
///
/// The refusal of task T-37-3 leaves «no answer yet» when the secure desktop comes up while a probe
/// runs, and the return raises no event that reaches a probe. `request_probe_on_desktop_return`,
/// called by the input thread after the reinstallation a return causes, asks for one.
///
/// # What is staged, and why
///
/// Whether a window is in front: a test process sees whatever the person running it has in front,
/// and cannot bring the secure desktop up. `guard::stage` — feature `testing`, absent from the
/// Release configuration — gives one reading of each. The request is read off
/// `stage::probe_requests_made`: this process has no watcher window, so the post is refused and the
/// ticket taken back (task Т-22-2), and the count is the one trace the request leaves.
///
/// # The two halves
///
/// * **Nothing in front** — the direction to the secure desktop, or a desktop still switching.
///   Nothing is asked: a probe now would answer FR-73's `Undetermined`, buffering on, for a field
///   nobody is in, over the verdict of the field the user left.
/// * **A window in front** — the user's desktop is back. One probe is asked for and counted, and
///   no focus change is invented: the state stands until the verdict lands, as it does for the
///   probe at start-up (task T-37-1).
///
/// ⚠ Its red is not a compile error: the function was added first with the old logic — asking for
/// nothing — and the red run is `scratchpad-E37\t37-6-red.log`.
#[cfg(feature = "testing")]
#[test]
fn a_return_to_the_desktop_asks_for_a_probe_only_when_a_window_is_in_front() {
    use lang_switcher::guard::stage;

    let _serialised = GLOBAL_STATE.lock().unwrap_or_else(PoisonError::into_inner);

    stage::clear_probe_requests();

    let field_before = guard::field();

    // --- Nothing in front: nothing is asked.
    stage::arm_window_in_front_at_the_next_return(false);
    let before = guard::counters();

    assert!(
        !guard::request_probe_on_desktop_return(),
        "control: with nothing in front no request is made"
    );

    let after = guard::counters();

    assert_eq!(
        stage::probe_requests_made(),
        0,
        "control: with nothing in front no probe is asked for"
    );
    assert_eq!(
        after.desktop_return_probes, before.desktop_return_probes,
        "control: and none is counted"
    );

    // --- A window in front: one probe is asked for, and nothing else moves.
    stage::arm_window_in_front_at_the_next_return(true);
    let before = guard::counters();

    // The answer is `false` here whatever the logic: the post has no watcher window to reach.
    let _ = guard::request_probe_on_desktop_return();

    let after = guard::counters();

    println!(
        "staged: requests made {}, desktop_return_probes {} -> {}, focus_changes {} -> {}, left waiting {}",
        stage::probe_requests_made(),
        before.desktop_return_probes,
        after.desktop_return_probes,
        before.focus_changes,
        after.focus_changes,
        stage::probe_requests()
    );

    assert_eq!(
        stage::probe_requests_made(),
        1,
        "T-37-6: a return to the desktop with a window in front must ask for a probe of the field"
    );
    assert_eq!(
        after.desktop_return_probes,
        before.desktop_return_probes + 1,
        "T-37-6: and the dump must count it"
    );
    assert_eq!(
        after.focus_changes, before.focus_changes,
        "no focus change is invented — no generation is opened"
    );
    assert_eq!(
        guard::field(),
        field_before,
        "and no `Pending` is published: the state stands until the verdict lands"
    );
    assert_eq!(
        stage::probe_requests(),
        0,
        "a request nobody can hear is taken back rather than left for a forged message"
    );

    stage::clear_probe_requests();
}

// ---------------------------------------------------------------------------------------
// The program a person brings forward — FR-104 and FR-84 (task T-100-2, решения 172.20, 172.21)
// ---------------------------------------------------------------------------------------

/// The executable name of this test process, read the way module `guard` reads every name.
fn own_executable_name() -> String {
    guard::process_file_name(std::process::id()).expect("this process may read its own name")
}

/// The text of a top-level item of `source` — from `signature` to the closing brace at column
/// zero. The sources of this file are normalised to `\n` ([`read_normalised`]).
fn top_level_body<'a>(source: &'a str, signature: &str) -> &'a str {
    let start = source
        .find(signature)
        .unwrap_or_else(|| panic!("`{signature}` must be in the source"));
    let end = source[start..]
        .find("\n}\n")
        .map_or(source.len(), |at| start + at + 3);

    &source[start..end]
}

/// **Task T-100-2 — the one body of the capture skips its asker and names a foreign program.**
///
/// The capture is asked about windows whose answer is known without the screen: windows of this
/// test process, and the task bar of the shell (`Shell_TrayWnd`, a window of `explorer.exe`).
/// Nothing is brought forward and no input is made.
///
/// * the exclusions of FR-84 ask as [`guard::Asker::Process`]: a window of this process is no
///   answer — the settings window, the menu of the tray, a letter in front are «Окно не выбрано»;
/// * the wizard of FR-104 asks as [`guard::Asker::Window`]: its own window is no answer, and
///   another window of this process is one, exactly as it always was;
/// * a foreign window answers with the executable name of its process and its class — and there
///   is no third field in [`guard::Captured`] for a title to travel in.
///
/// ⚠ «Красное до» (приём Э20): the new signature over the wizard's logic, which skipped no window
/// for `Asker::Process`.
#[test]
fn the_capture_skips_its_asker_and_names_a_foreign_program() {
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    use windows::core::PCWSTR;

    let own = Editor::new(false);
    let other = Editor::new(false);

    let as_exclusions = guard::capture_window(own.0, guard::Asker::Process);
    println!("a window of this process, asked by the exclusions: {as_exclusions:?}");
    assert_eq!(
        as_exclusions, None,
        "T-100-2: a window of this program is no answer to the exclusions — «Окно не выбрано»"
    );

    assert_eq!(
        guard::capture_window(own.0, guard::Asker::Window(own.0)),
        None,
        "FR-104: the wizard's own window is no answer"
    );

    let as_wizard = guard::capture_window(own.0, guard::Asker::Window(other.0));
    assert!(
        as_wizard.as_ref().is_some_and(|found| {
            found.process.as_deref() == Some(own_executable_name().as_str())
                && guard::class_is_edit(&found.class)
        }),
        "FR-104: the wizard skips its own window and no other — {as_wizard:?}"
    );

    // SAFETY: a class name and a null title — the documented way to ask by class alone; the call
    // reads the window list of the desktop and keeps no pointer.
    let tray = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }
        .expect("the task bar of the shell must be up on the desktop this test runs at");
    let foreign = guard::capture_window(tray, guard::Asker::Process);
    println!("the task bar of the shell answers {foreign:?}");

    assert!(
        foreign.as_ref().is_some_and(|found| {
            found
                .process
                .as_deref()
                .is_some_and(|name| name.eq_ignore_ascii_case("explorer.exe"))
                && found.class == "Shell_TrayWnd"
        }),
        "a foreign window is named by its process and its class — {foreign:?}"
    );
}

/// **Решение 172.20 — the host of the Store frames is known by its executable name**, folded the
/// way FR-84 folds every name: case, a path in front, spaces around.
///
/// ⚠ «Красное до»: step one of the task knew no frame at all.
#[test]
fn the_host_of_the_store_frames_is_known_by_its_name() {
    for host in [
        "ApplicationFrameHost.exe",
        "applicationframehost.exe",
        r"C:\Windows\System32\ApplicationFrameHost.exe",
        "  APPLICATIONFRAMEHOST.EXE  ",
    ] {
        assert!(
            guard::is_frame_host(host),
            "172.20: «{host}» is the host of the Store frames"
        );
    }

    for other in [
        "CalculatorApp.exe",
        "explorer.exe",
        "ApplicationFrameHost.exe.bak",
        "ApplicationFrameHost",
        "",
    ] {
        assert!(
            !guard::is_frame_host(other),
            "«{other}» is not the host of the Store frames"
        );
    }
}

/// **Решение 172.20 — the verdict of FR-84 knows a Store program by the content of its frame.**
///
/// [`guard::program_is_excluded`] is the rule `determine` applies: the window's own process, and —
/// for a frame of the shared host, and for nothing else — the program inside it. So excluding
/// `CalculatorApp.exe` excludes the calculator; a list naming the host itself (typed by hand
/// before this stage) keeps excluding every frame it excluded; and the content is not even looked
/// for behind an ordinary window, which is what keeps the watcher thread's cost where it was.
///
/// ⚠ «Красное до»: step one of the task answered from the window's own process alone.
#[test]
fn the_verdict_of_fr84_knows_a_store_program_by_the_content_of_its_frame() {
    let _state = GLOBAL_STATE.lock().unwrap_or_else(PoisonError::into_inner);

    let host = "ApplicationFrameHost.exe";
    let calculator = || Some("CalculatorApp.exe".to_owned());
    let unknown = || None;
    let never = || -> Option<String> { panic!("the content of an ordinary window is looked for") };

    guard::publish_exclusions(&["CalculatorApp.exe".to_owned()]);

    assert!(
        guard::program_is_excluded(Some(host), calculator),
        "172.20: [CalculatorApp.exe] excludes the calculator in its frame"
    );
    assert!(
        !guard::program_is_excluded(Some(host), || Some("SystemSettings.exe".to_owned())),
        "…and not another Store program in a frame of the same host"
    );
    assert!(
        !guard::program_is_excluded(Some(host), unknown),
        "a frame whose program cannot be told is not excluded by the program's name"
    );
    assert!(
        guard::program_is_excluded(Some("CalculatorApp.exe"), never),
        "a window of the program itself is excluded without looking for a frame"
    );
    assert!(
        !guard::program_is_excluded(Some("notepad.exe"), never),
        "an ordinary window is answered from its own process, and nothing is looked for behind it"
    );
    assert!(
        !guard::program_is_excluded(None, never),
        "an unreadable name is «not excluded», as it always was"
    );

    guard::publish_exclusions(&[host.to_owned()]);

    assert!(
        guard::program_is_excluded(Some(host), calculator),
        "a list that names the host keeps excluding every frame of it"
    );

    guard::publish_exclusions(&[]);
}

/// **Task T-100-2 — the capture is one body, in module `guard`, and it reads no title; the
/// verdict of FR-84 asks the same rule.**
///
/// * the wizard of FR-104 no longer carries a chain of its own in `src\letters.rs` —
///   `GetWindowThreadProcessId`, `process_file_name`, `class_name` — and asks
///   `guard::capture_foreground` once;
/// * one number of seconds: `src\letters.rs` declares no `CAPTURE_SECONDS` of its own;
/// * the body in `guard` calls no reader of a window's title — FR-104;
/// * `determine` answers FR-84 through [`guard::program_is_excluded`], with the content of a frame
///   looked for by the same `frame_content_name` the capture uses — решение 172.20, one rule.
///
/// ⚠ Controls: the detector of a title reader finds one planted into the body, and the detector of
/// a chain finds the wizard's chain of `e99` planted back.
#[test]
fn the_capture_is_one_body_in_guard_and_reads_no_title() {
    const TITLE_READERS: [&str; 4] = [
        "GetWindowTextW",
        "GetWindowTextLengthW",
        "WM_GETTEXT",
        "InternalGetWindowText",
    ];
    const CHAIN: [&str; 3] = [
        "GetWindowThreadProcessId(",
        "process_file_name(",
        "class_name(",
    ];

    let reads_a_title = |text: &str| {
        TITLE_READERS
            .iter()
            .any(|reader| !code_lines_with(text, reader).is_empty())
    };
    let chain_in = |text: &str| -> Vec<String> {
        CHAIN
            .iter()
            .flat_map(|link| code_lines_with(text, link))
            .map(|(line, code)| format!("{line}: {code}"))
            .collect()
    };

    // The wizard first: the move out of it is the substance of the task.
    let letters = source_of("letters.rs");
    let left_behind = chain_in(&letters);
    assert!(
        left_behind.is_empty(),
        "T-100-2: src\\letters.rs carries a capture chain of its own: {left_behind:#?}"
    );
    assert_eq!(
        code_lines_with(&letters, "guard::capture_foreground(").len(),
        1,
        "the wizard asks the one body, once"
    );
    assert!(
        code_lines_with(&letters, "const CAPTURE_SECONDS").is_empty(),
        "one number of seconds — guard::CAPTURE_SECONDS"
    );

    let guard_source = source_of("guard.rs");
    let body = [
        top_level_body(&guard_source, "pub fn capture_window("),
        top_level_body(&guard_source, "fn frame_content_name("),
    ]
    .concat();
    assert!(
        !reads_a_title(&body),
        "FR-104: the capture reads no title:\n{body}"
    );
    assert!(
        !code_lines_with(&body, "frame_content_name(window)").is_empty(),
        "172.20: the capture asks for the content of a frame"
    );

    // Stage E123: `determine` answers FR-84 through `verdict_by_process`, the body it shares with
    // the verdict of a classic console window — so the rule is asked there, and `determine` asks
    // that body.
    let determine = top_level_body(&guard_source, "fn determine(");
    let by_process = top_level_body(&guard_source, "fn verdict_by_process(");
    assert!(
        !code_lines_with(determine, "verdict_by_process(window, process.as_deref())").is_empty(),
        "E123: determine answers FR-84 and level 1 through the shared body"
    );
    assert!(
        !code_lines_with(by_process, "program_is_excluded(").is_empty()
            && !code_lines_with(by_process, "frame_content_name(window)").is_empty(),
        "172.20: determine answers FR-84 through the one rule and the one look into a frame"
    );

    // Controls.
    let planted =
        format!("{body}\n    let _ = unsafe {{ GetWindowTextW(window, &mut buffer) }};\n");
    assert!(
        reads_a_title(&planted),
        "the detector does not see a title reader — it cannot fail"
    );
    let chain_of_e99 = "    let class = crate::guard::class_name(front);\n    \
                        unsafe { GetWindowThreadProcessId(front, Some(&mut pid)) };\n    \
                        crate::guard::process_file_name(pid).unwrap_or_default()\n";
    assert_eq!(
        chain_in(chain_of_e99).len(),
        3,
        "the detector does not see the chain of e99 — it cannot fail"
    );
}

// ---------------------------------------------------------------------------------------
// ⭐ Stage E126 — the windows of this program get their verdict without levels 2 and 3
// ---------------------------------------------------------------------------------------

/// **The guard of stage E126** (word of the controller, 2026-12-04): the verdict without UI
/// Automation is for the windows of this process only; a window of any other process goes the levels
/// of FR-72 exactly as on `df30cf3`. The rule — a window gone (zeros) is not ours, another process is
/// not ours — and the function on real windows: one this test makes, and the window of the desktop of
/// the shell, which is another process's.
#[test]
fn only_a_window_of_this_process_is_answered_without_the_levels() {
    let own = std::process::id();
    assert!(guard::is_own_window(7, own, own));
    for (thread, pid) in [(7, own + 1), (7, 4), (0, own), (7, 0)] {
        assert!(
            !guard::is_own_window(thread, pid, own),
            "thread {thread}, process {pid}"
        );
    }

    // SAFETY: a popup of the system class of a field, owned by this thread, never shown.
    let mine = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("EDIT"),
            w!(""),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            None,
            None,
        )
    }
    .expect("a window of this process");
    assert!(guard::answers_own_window(mine), "a window of this process");
    // SAFETY: the window made above, of this thread.
    let _ = unsafe { DestroyWindow(mine) };

    // SAFETY: takes no arguments; the desktop of the shell is explorer's window (another process).
    let shell = unsafe { windows::Win32::UI::WindowsAndMessaging::GetShellWindow() };
    if !shell.is_invalid() {
        assert!(
            !guard::answers_own_window(shell),
            "the desktop of the shell is another process's window"
        );
    }
    assert!(
        !guard::answers_own_window(HWND::default()),
        "no window is not ours"
    );
}
