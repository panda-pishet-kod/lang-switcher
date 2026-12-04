//! ⭐ Stage E126, task T-126-2 — a text field of this program takes the hotkey by a road of its own
//! (`own_field`, обращение VT82G5SH, решение 208.262 (3)): the word typed (the tail of the typing
//! buffer, FR-10) and the selection are converted in the field by the thread that owns it — the same
//! `convert`, the caret after the new text, a second press giving the word back (FR-33), and the
//! clipboard not touched at all.
//!
//! The model of the field is checked as functions of their arguments; the press as the input thread
//! makes it — out of a real typing buffer on this thread; the UI thread's half against a real `Edit`
//! of this thread, never shown, and the clipboard's sequence number around it.

use lang_switcher::buffer::{self, Recorder};
use lang_switcher::convert;
use lang_switcher::hook::{Edge, KeyEvent};
use lang_switcher::inject::{self, OwnTyped};
use lang_switcher::layouts::{Cycle, LayoutId, LayoutMap};
use lang_switcher::own_field::{self, Answer, Operation};
use lang_switcher::selection::Plan;
use std::time::Duration;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
use windows::Win32::UI::Controls::{EM_GETSEL, EM_SETSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, ES_AUTOHSCROLL, GetWindowTextW, SendMessageW, SetWindowTextW,
    WINDOW_EX_STYLE, WINDOW_STYLE, WS_OVERLAPPED,
};
use windows::core::{HSTRING, w};

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn text(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// The scan codes of `ghbdtn`.
const GHBDTN: [u16; 6] = [0x22, 0x23, 0x30, 0x20, 0x14, 0x31];

/// The RU/EN pair of FR-25 as a plan of the selection path (`tests\selection.rs::pair_plan`).
fn pair_plan(foreground: LayoutId) -> Plan {
    let maps: Vec<LayoutMap> = [convert::FALLBACK_US, convert::FALLBACK_RUSSIAN]
        .into_iter()
        .map(|id| convert::fallback_map(id).expect("the hardwired map of FR-25"))
        .collect();
    let cycle = Cycle::from_layouts(&[convert::FALLBACK_US, convert::FALLBACK_RUSSIAN])
        .expect("a cycle of the two layouts of FR-25");
    Plan::new(
        maps,
        cycle,
        foreground,
        Duration::from_millis(300),
        Duration::from_millis(200),
        0,
    )
}

/// A word as the press hands it over, `shown` on the screen and `to` in its place.
fn typed(shown: &str, to: &str) -> OwnTyped {
    OwnTyped {
        shown: units(shown),
        text: units(to),
        target: convert::FALLBACK_RUSSIAN,
        cycle_len: 2,
        strokes: shown.chars().count(),
    }
}

/// What the field holds after the decision for `operation` over `field` with `selection`: its text,
/// its caret and the answer.
fn after(operation: &Operation, field: &str, selection: (usize, usize)) -> (String, usize, Answer) {
    let before = units(field);
    let (change, answer) = own_field::decide(operation, &before, selection);
    match change {
        Some(change) => {
            let (out, caret) = own_field::replaced(&before, change.range, &change.with);
            (text(&out), caret, answer)
        }
        None => (field.to_owned(), selection.1, answer),
    }
}

// ---------------------------------------------------------------------------------------
// The model of the field
// ---------------------------------------------------------------------------------------

/// The tail: the word typed stands right left of the caret — at the end of the field or in its
/// middle — and only it is replaced; the caret stands after the new text.
#[test]
fn the_word_typed_left_of_the_caret_is_replaced_and_the_caret_follows_it() {
    let operation = Operation::Typed {
        field: 0,
        typed: typed("Lj,fdbnm", "Добавить"),
    };
    // At the end of the field.
    let (field, caret, answer) = after(&operation, "Что: Lj,fdbnm", (13, 13));
    assert_eq!(field, "Что: Добавить");
    assert_eq!(caret, 13);
    assert_eq!(
        answer,
        Answer::Typed {
            target: convert::FALLBACK_RUSSIAN,
            cycle_len: 2,
            strokes: 8
        }
    );
    // In the middle of the field: the text after the caret stays.
    let (field, caret, _) = after(&operation, "Lj,fdbnm и ещё", (8, 8));
    assert_eq!(field, "Добавить и ещё");
    assert_eq!(caret, 8);
}

/// The field must read what the press says is on the screen: another word left of the caret, a
/// caret moved off it, a field too short or a selection — nothing is changed, the press is refused.
#[test]
fn a_field_that_does_not_read_the_word_typed_is_not_changed() {
    let operation = Operation::Typed {
        field: 0,
        typed: typed("ghbdtn", "привет"),
    };
    for (field, selection) in [
        ("ghbdtx", (6, 6)),
        ("ghbdtn!", (7, 7)),
        ("dtn", (3, 3)),
        ("ghbdtn", (0, 6)),
        ("", (0, 0)),
    ] {
        let (out, _, answer) = after(&operation, field, selection);
        assert_eq!(answer, Answer::Refused, "{field:?} {selection:?}");
        assert_eq!(out, field, "{field:?} changed");
    }
}

/// The selection, either way round, is recoded by step 5 of FR-61 (`selection::recode_selection`,
/// one body with the eight steps): the words of the selection only, the target of the whole text
/// for the switch, the caret after the new text.
#[test]
fn the_selection_is_recoded_by_the_body_of_the_selection_path() {
    let operation = Operation::Selected {
        field: 0,
        plan: pair_plan(convert::FALLBACK_US),
    };
    let (field, caret, answer) = after(&operation, "Что: Lj,fdbnm ghbdtn!", (5, 20));
    assert_eq!(field, "Что: Добавить привет!");
    assert_eq!(caret, 20);
    assert_eq!(
        answer,
        Answer::Converted {
            target: convert::FALLBACK_RUSSIAN
        }
    );
    // Selected from the right end to the left: the same.
    let (field, _, _) = after(&operation, "Что: Lj,fdbnm ghbdtn!", (20, 5));
    assert_eq!(field, "Что: Добавить привет!");
    // And back: the Russian selected goes to US.
    let (field, _, answer) = after(&operation, "привет", (0, 6));
    assert_eq!(field, "ghbdtn");
    assert_eq!(
        answer,
        Answer::Converted {
            target: convert::FALLBACK_US
        }
    );
}

/// No selection: the press goes back to the buffer path (the switch of FR-60), as from the selection
/// path; the field is not changed. A selection of no script is what the selection path makes of it
/// too: carried as it is, the layout switched by the tie-break of step 5.
#[test]
fn no_selection_hands_the_press_back() {
    let operation = Operation::Selected {
        field: 0,
        plan: pair_plan(convert::FALLBACK_US),
    };
    assert_eq!(
        after(&operation, "ghbdtn", (6, 6)),
        ("ghbdtn".to_owned(), 6, Answer::HandBack)
    );
    assert_eq!(after(&operation, "", (0, 0)).2, Answer::HandBack);
    let (field, _, answer) = after(&operation, "12 345", (0, 6));
    assert_eq!(field, "12 345");
    assert_eq!(
        answer,
        Answer::Converted {
            target: convert::FALLBACK_RUSSIAN
        }
    );
}

// ---------------------------------------------------------------------------------------
// The guard of the stage — the windows of other programs go the roads of 1.9.0
// ---------------------------------------------------------------------------------------

/// **The guard of the stage.** The road is taken only in a text field of this program's UI thread:
/// a window of another thread (every other program), a field read-only (a field of a key) or of a
/// password, a control that is no field, no UI thread — all go the roads of 1.9.0.
#[test]
fn only_a_text_field_of_this_programs_ui_thread_takes_the_road() {
    const UI: u32 = 4_242;
    let read_only = 0x0800_isize; // ES_READONLY
    let password = 0x0020_isize; // ES_PASSWORD
    assert!(own_field::takes(UI, UI, "Edit", 0));
    assert!(own_field::takes(
        UI, UI, "EDIT", 0x0004 /* ES_MULTILINE */
    ));
    for (front, ui, class, style) in [
        (UI + 1, UI, "Edit", 0),
        (UI, UI + 1, "Edit", 0),
        (0, 0, "Edit", 0),
        (UI, UI, "Edit", read_only),
        (UI, UI, "Edit", password),
        (UI, UI, "Button", 0),
        (UI, UI, "LangSwitcher.Shell", 0),
    ] {
        assert!(
            !own_field::takes(front, ui, class, style),
            "{front} {ui} {class} {style:#x}"
        );
    }
}

/// With no field of this program in front — a test process has no UI window at all — the press
/// hands nothing over: the buffer and FR-32 stay as they were for the roads below it.
#[test]
fn without_a_field_of_this_program_in_front_nothing_is_handed_over() {
    let _turn = buffer_with_ghbdtn();
    let state = || buffer::with(|r| (r.len(), r.cycle_position(), r.in_conversion()));
    let before = state();
    assert!(own_field::in_front().is_none());
    assert!(!own_field::press());
    assert_eq!(state(), before);
    assert_eq!(
        own_field::finish(),
        None,
        "nothing was handed over, nothing comes back"
    );
    buffer::uninstall();
}

// ---------------------------------------------------------------------------------------
// The press, out of a real typing buffer — the same `convert`, and FR-33
// ---------------------------------------------------------------------------------------

/// ⭐ Stage E127: the circle of the fourth key over a selection is one per process, and a stroke a
/// typing buffer records closes it (`selection::close_case_circle`): the tests of this file that record
/// strokes or go round that circle take turns.
fn turn() -> std::sync::MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    TURN.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A typing buffer on this thread with the hardwired FR-25 cache, recording under US, and the six
/// strokes of `ghbdtn` in it — with the turn of [`turn`] (stage E127), held while the guard lives.
fn buffer_with_ghbdtn() -> std::sync::MutexGuard<'static, ()> {
    let turn = turn();
    buffer::install_recorder(Recorder::with_capacity(64));
    buffer::with(|recorder| {
        recorder.set_cache(convert::fallback_cache());
        recorder.set_active_layout(convert::FALLBACK_US);
    });
    for &scan in &GHBDTN {
        buffer::record(KeyEvent {
            vk: 0,
            edge: Edge::Down,
            extra_info: 0,
            scan,
            flags: 0,
            time: 0,
        });
    }
    turn
}

/// **FR-33 in a field of this program.** The first press renders the strokes into Russian over the
/// word as typed; once the field took it (`note_own_field_press`) the second press renders the same
/// strokes back over the Russian — `ghbdtn`, the word typed, code unit for code unit.
#[test]
fn a_second_press_gives_the_word_back() {
    let _turn = buffer_with_ghbdtn();
    let mut field = "Что: ghbdtn".to_owned();

    let first = inject::own_field_press().expect("six strokes under US");
    assert_eq!(text(&first.shown), "ghbdtn");
    assert_eq!(text(&first.text), "привет");
    assert_eq!(first.target, convert::FALLBACK_RUSSIAN);
    let (cycle_len, strokes) = (first.cycle_len, first.strokes);
    let caret = field.encode_utf16().count();
    let (out, caret, answer) = after(
        &Operation::Typed {
            field: 0,
            typed: first,
        },
        &field,
        (caret, caret),
    );
    assert!(matches!(answer, Answer::Typed { .. }), "{answer:?}");
    field = out;
    assert_eq!(field, "Что: привет");
    assert!(inject::note_own_field_press(cycle_len, strokes));

    let second = inject::own_field_press().expect("the run is still in the buffer (FR-32)");
    assert_eq!(text(&second.shown), "привет");
    assert_eq!(text(&second.text), "ghbdtn");
    assert_eq!(second.target, convert::FALLBACK_US);
    let (out, caret, _) = after(
        &Operation::Typed {
            field: 0,
            typed: second,
        },
        &field,
        (caret, caret),
    );
    assert_eq!(out, "Что: ghbdtn");
    assert_eq!(caret, 11);

    buffer::uninstall();
}

/// A run that changed between the press and the field's answer — a key typed in between — is not
/// noted: FR-32 does not move over strokes the press did not convert.
#[test]
fn a_run_that_grew_is_not_noted() {
    let _turn = buffer_with_ghbdtn();
    let press = inject::own_field_press().expect("six strokes under US");
    buffer::record(KeyEvent {
        vk: 0,
        edge: Edge::Down,
        extra_info: 0,
        scan: 0x1E,
        flags: 0,
        time: 0,
    });
    assert!(!inject::note_own_field_press(
        press.cycle_len,
        press.strokes
    ));
    buffer::uninstall();
}

// ---------------------------------------------------------------------------------------
// The UI thread's half against a real field — and the clipboard
// ---------------------------------------------------------------------------------------

/// A field of Windows on this thread, never shown, with the keyboard focus of this thread.
struct Field(HWND);

impl Field {
    fn new(value: &str) -> Self {
        // SAFETY: the system class of a field, a window of this thread; the strings live across.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("EDIT"),
                &HSTRING::from(value),
                // A line field of the shell scrolls its text (`ui::field`); without it the field
                // takes no more than its width.
                WINDOW_STYLE(WS_OVERLAPPED.0 | ES_AUTOHSCROLL as u32),
                0,
                0,
                200,
                30,
                None,
                None,
                None,
                None,
            )
        }
        .expect("a field of Windows");
        // SAFETY: a window of this thread.
        let _ = unsafe { SetFocus(Some(hwnd)) };
        Self(hwnd)
    }

    fn select(&self, start: usize, end: usize) {
        // SAFETY: a field of this thread; numbers.
        unsafe {
            SendMessageW(
                self.0,
                EM_SETSEL,
                Some(WPARAM(start)),
                Some(LPARAM(end as isize)),
            )
        };
    }

    fn text(&self) -> String {
        let mut buffer = [0_u16; 256];
        // SAFETY: a field of this thread; a live local of the size passed.
        let read = unsafe { GetWindowTextW(self.0, &mut buffer) };
        String::from_utf16_lossy(&buffer[..usize::try_from(read).unwrap_or(0)])
    }

    fn selection(&self) -> (u32, u32) {
        let (mut start, mut end) = (0_u32, 0_u32);
        // SAFETY: a field of this thread; two live locals of the type the message writes.
        unsafe {
            SendMessageW(
                self.0,
                EM_GETSEL,
                Some(WPARAM((&raw mut start) as usize)),
                Some(LPARAM((&raw mut end) as isize)),
            )
        };
        (start, end)
    }

    fn set(&self, value: &str) {
        // SAFETY: a field of this thread; the string lives across.
        let _ = unsafe { SetWindowTextW(self.0, &HSTRING::from(value)) };
    }
}

impl Drop for Field {
    fn drop(&mut self) {
        // SAFETY: a window of this thread.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// The clipboard's sequence number: any `EmptyClipboard` or `SetClipboardData` moves it.
fn clipboard_sequence() -> u32 {
    // SAFETY: takes no arguments.
    unsafe { GetClipboardSequenceNumber() }
}

/// `body` run with the clipboard watched; true when its sequence number did not move. Three tries:
/// another program may copy in the middle of one — it does not do so three times running.
fn clipboard_untouched(mut body: impl FnMut()) -> bool {
    for _ in 0..3 {
        let before = clipboard_sequence();
        body();
        if clipboard_sequence() == before {
            return true;
        }
    }
    false
}

/// **The red one of the task (Win11 «до», T-126-1): the field of the program is converted, the
/// word typed and the selection, with the clipboard not touched.** The UI thread's half
/// (`own_field::apply`) against a real `Edit`: the text, the caret after the new text and the undo
/// of the field are the field's own.
#[test]
fn the_field_is_converted_in_place_and_the_clipboard_is_not_touched() {
    let field = Field::new("");
    // SAFETY: a question about this thread's focus.
    assert_eq!(
        unsafe { GetFocus() },
        field.0,
        "the field has the keyboard of this thread"
    );
    let raw = field.0.0 as usize;

    // The word typed.
    let mut answer = None;
    assert!(
        clipboard_untouched(|| {
            field.set("Что: Lj,fdbnm");
            field.select(13, 13);
            answer = Some(own_field::apply(&Operation::Typed {
                field: raw,
                typed: typed("Lj,fdbnm", "Добавить"),
            }));
        }),
        "the clipboard moved"
    );
    assert!(matches!(answer, Some(Answer::Typed { .. })), "{answer:?}");
    assert_eq!(field.text(), "Что: Добавить");
    assert_eq!(field.selection(), (13, 13), "the caret after the new text");

    // The selection.
    assert!(
        clipboard_untouched(|| {
            field.set("Lj,fdbnm ghbdtn");
            field.select(0, 15);
            answer = Some(own_field::apply(&Operation::Selected {
                field: raw,
                plan: pair_plan(convert::FALLBACK_US),
            }));
        }),
        "the clipboard moved"
    );
    assert_eq!(
        answer,
        Some(Answer::Converted {
            target: convert::FALLBACK_RUSSIAN
        })
    );
    assert_eq!(field.text(), "Добавить привет");
    assert_eq!(field.selection(), (15, 15));

    // A field the focus is not in is not touched.
    let other = Field::new("ghbdtn");
    field.set("ghbdtn");
    field.select(6, 6);
    let refused = own_field::apply(&Operation::Typed {
        field: raw,
        typed: typed("ghbdtn", "привет"),
    });
    assert_eq!(refused, Answer::Refused);
    assert_eq!(field.text(), "ghbdtn");
    drop(other);
}

// ---------------------------------------------------------------------------------------
// ⭐ Stage E127 (ТЗ Э127 п. 9) — the third key and the fourth on the same road
// ---------------------------------------------------------------------------------------

use lang_switcher::own_field::ExtraPress;
use lang_switcher::selection::Extra;

/// **The word of an extra key** (`Operation::Word`): what the key would put on the screen by the
/// packet goes into the field — `shown` right left of the caret, replaced by `with`, the caret after
/// it; a field that does not read `shown` there is not touched.
#[test]
fn the_word_of_an_extra_key_is_put_in_the_field() {
    let word = |shown: &str, with: &str| Operation::Word {
        field: 0,
        shown: units(shown),
        with: units(with),
    };
    let (field, caret, answer) = after(&word("(c)", "©"), "Год (c)", (7, 7));
    assert_eq!((field.as_str(), caret, answer), ("Год ©", 5, Answer::Word));
    let (field, _, answer) = after(&word("hELLO", "HELLO"), "Say hELLO", (9, 9));
    assert_eq!((field.as_str(), answer), ("Say HELLO", Answer::Word));
    let (field, _, answer) = after(&word("hELLO", "HELLO"), "Say hELLO", (3, 3));
    assert_eq!(
        (field.as_str(), answer),
        ("Say hELLO", Answer::Refused),
        "the caret is not after the word"
    );
}

/// **The selection by the rule of an extra key** (`Operation::ExtraSelected`): every rule of the signs
/// (FR-105); a step of the circle of the case (FR-106) whose new text is to be selected back; nothing
/// selected, no rule, no case — not touched, the knock (never a hand-back).
#[test]
fn the_selection_of_the_field_by_the_rule_of_an_extra_key() {
    let _turn = turn();
    let symbols = Operation::ExtraSelected {
        field: 0,
        extra: Extra::Symbols,
    };
    let (field, caret, answer) = after(&symbols, "a (c) b 1/2", (0, 11));
    assert_eq!(
        (field.as_str(), caret, answer),
        ("a © b ½", 7, Answer::ExtraSelected { changed: true })
    );
    for (text, selection) in [("abc", (0, 3)), ("a (c)", (5, 5))] {
        assert_eq!(
            after(&symbols, text, selection),
            (
                text.to_owned(),
                selection.1,
                Answer::ExtraSelected { changed: false }
            ),
            "{text:?} {selection:?}"
        );
    }

    lang_switcher::selection::close_case_circle();
    let case = Operation::ExtraSelected {
        field: 0,
        extra: Extra::Case,
    };
    let before = units("x пРИВЕТ y");
    let (change, answer) = own_field::decide(&case, &before, (2, 8));
    let change = change.expect("a step of the circle");
    assert_eq!(answer, Answer::ExtraSelected { changed: true });
    assert_eq!(change.range, (2, 8));
    assert_eq!(text(&change.with), "ПРИВЕТ");
    assert!(change.select, "the new text is selected back (208.273)");
    drop(change);
    for text in ["12345", "שלום"] {
        let all = (0, text.encode_utf16().count());
        assert_eq!(
            after(&case, text, all).2,
            Answer::ExtraSelected { changed: false },
            "{text}: no case"
        );
    }
    lang_switcher::selection::close_case_circle();
}

/// **The press of an extra key with no field of this program in front** — a test process has no UI
/// window: the roads of every other window (`ExtraPress::NotHere`), nothing handed over.
#[test]
fn without_a_field_of_this_program_in_front_an_extra_key_goes_its_roads() {
    let _turn = buffer_with_ghbdtn();
    for extra in [Extra::Symbols, Extra::Case] {
        assert_eq!(own_field::press_extra(extra), ExtraPress::NotHere);
    }
    assert_eq!(own_field::finish(), None, "nothing was handed over");
    assert_eq!(buffer::with(|r| r.len()), Some(6), "the buffer as it was");
    buffer::uninstall();
}

/// **The word of the fourth key out of a real typing buffer — one body with the packet** (`inject::
/// case_word`): the word as on the screen, the next state, and — once the screen took it
/// (`AfterWord::remember`) — the circle kept at that state, so the next press goes on: ghbdtn → GHBDTN →
/// ghbdtn → Ghbdtn → ghbdtn. The step of the circle the stand alone used to catch (B11).
#[test]
fn the_word_of_the_fourth_key_goes_round_the_circle_out_of_the_typing_buffer() {
    let _turn = buffer_with_ghbdtn();
    let mut screen = "ghbdtn".to_owned();
    for next in ["GHBDTN", "ghbdtn", "Ghbdtn", "ghbdtn", "GHBDTN"] {
        let word = inject::case_word().expect("the word has case");
        assert_eq!(text(&word.shown), screen, "what stands on the screen");
        assert_eq!(text(&word.with), next);
        word.after.remember();
        assert!(buffer::is_empty(), "the ring flushed");
        assert!(buffer::has_case_circle(), "the circle kept");
        screen = next.to_owned();
    }
    buffer::uninstall();
    lang_switcher::selection::close_case_circle();
}

/// **The third key and the fourth in a real field of this program, the clipboard not touched** — the
/// UI thread's half (`own_field::apply`): the signs of the selection; the word of the fourth key; and
/// the circle of the case over the selection, four presses, the new text selected back each time and
/// the circle going on (208.273).
#[test]
fn the_extra_keys_change_a_real_field_in_place_and_the_clipboard_is_not_touched() {
    let _turn = turn();
    lang_switcher::selection::close_case_circle();
    let field = Field::new("");
    let raw = field.0.0 as usize;

    let mut answer = None;
    assert!(
        clipboard_untouched(|| {
            field.set("a (c) b 3/4");
            field.select(0, 11);
            answer = Some(own_field::apply(&Operation::ExtraSelected {
                field: raw,
                extra: Extra::Symbols,
            }));
        }),
        "the clipboard moved"
    );
    assert_eq!(answer, Some(Answer::ExtraSelected { changed: true }));
    assert_eq!(field.text(), "a © b ¾");
    assert_eq!(field.selection(), (7, 7), "the caret after the new text");

    field.set("Say hELLO");
    field.select(9, 9);
    let word = own_field::apply(&Operation::Word {
        field: raw,
        shown: units("hELLO"),
        with: units("HELLO"),
    });
    assert_eq!(word, Answer::Word);
    assert_eq!(field.text(), "Say HELLO");

    field.set("x пРИВЕТ");
    field.select(2, 8);
    for expected in ["x ПРИВЕТ", "x привет", "x Привет", "x пРИВЕТ"] {
        assert!(
            clipboard_untouched(|| {
                answer = Some(own_field::apply(&Operation::ExtraSelected {
                    field: raw,
                    extra: Extra::Case,
                }));
            }),
            "the clipboard moved"
        );
        assert_eq!(answer, Some(Answer::ExtraSelected { changed: true }));
        assert_eq!(field.text(), expected);
        assert_eq!(field.selection(), (2, 8), "{expected}: selected back");
    }
    lang_switcher::selection::close_case_circle();
}
