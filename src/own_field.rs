//! ⭐ **Stage E126 — a text field of this program takes the hotkey by a road of its own**
//! (обращение VT82G5SH, решение 208.262 (3), ТЗ Э126 пп. 1–4, 7).
//!
//! In a window of another program the press goes one of two roads: the word typed is erased by
//! `Backspace` and typed again (FR-40), the selection is copied by `Ctrl+C`, recoded and pasted by
//! `Ctrl+V` through the clipboard (FR-61). In a field of this program neither works: the eight
//! steps of FR-61 run on the very thread that owns the field, which would wait for a copy of its own
//! window (finding С9 of the audit of 2026-09-04 — the seventh reason of FR-60 refuses it), and the
//! typing buffer of a window of this program is at the mercy of a verdict of FR-71 that its own
//! windows never ask for (stage E126, T-126-1: Win11 — not converted).
//!
//! So the field is put right **by the thread that owns it, in the field itself**:
//!
//! 1. **The input thread** ([`press`]) sees that the window in front is one of the UI thread's and
//!    that the focus is in a text field there ([`in_front`]) — two read-only questions to `user32`.
//!    A word in the typing buffer is rendered there, by the same `take_press` and `convert_strokes`
//!    a window of another program gets (`inject::own_field_press`); an empty buffer hands over the
//!    plan of the selection path instead (`selection::plan_for_press`). What it hands over goes into
//!    a slot, the UI thread is told by a post, and **nothing is waited for**.
//! 2. **The UI thread** ([`on_message`]) waits until the keys already in its queue have reached the
//!    field — a posted message overtakes input, and the word must be whole — and then reads the field:
//!    a selection is recoded by `selection::recode_selection` (step 5 of FR-61, one body); no
//!    selection and a word — the word left of the caret, which must read what the press says is on
//!    the screen, is replaced. The field is told by `EM_SETSEL` and `EM_REPLACESEL`, so the caret
//!    stands after the new text, as after the paste or the typing of the other road, and `Ctrl+Z` of
//!    the field gives the old text back. **The clipboard is not touched at all.** The answer goes
//!    back by a post.
//! 3. **The input thread** ([`finish`]) does what follows a replacement on the other roads: the last
//!    row of FR-10 and FR-32 (so that a second press gives the word back — FR-33), step 5 of FR-40 —
//!    the switch of the layout, after the field is right — and the tone of FR-100. A field with no
//!    selection and no word hands the press back to the buffer path (`WM_APP_BUFFER_PATH`) — the
//!    switch of FR-60 for a press over nothing, the knock of the mode of two keys — as the selection
//!    path does when it finds nothing.
//!
//! The second key («Переключить раскладку») is not touched: it never converts (решение 208.228).
//!
//! ⭐ **Stage E127 (ТЗ Э127 п. 9) — the third key, «Заменить знаки», and the fourth, «Сменить
//! регистр», take the same road** ([`press_extra`]): the word of the key (`inject::ExtraWord` — the
//! rule at the end of the typing or its way back, the next state of the circle of the case) is put in
//! the field the way the first key's is ([`Operation::Word`]); the selection of the field is changed by
//! the key's own rule ([`Operation::ExtraSelected`]) — every rule of the signs, or a step of the circle
//! of the case, after which the new text is selected back (`EM_SETSEL`, решение 208.273) so the next
//! press goes on with it. Neither switches the layout; nothing selected and nothing typed is the knock
//! of a refusal, not a hand-back.
//!
//! **SEC-01, SEC-02.** The copies of the user's text — the word, the field's text, the selection —
//! live in this module only between the press and its answer and are zeroed when dropped. **SEC-05.**
//! Both messages carry nothing; a forged one finds an empty slot and does nothing.

use crate::app::Press;
use crate::inject::OwnTyped;
use crate::layouts::LayoutId;
use crate::selection::Plan;
use crate::ui::field::tell;
use std::cell::Cell;
use std::sync::{Mutex, PoisonError};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Controls::{EM_GETSEL, EM_REPLACESEL, EM_SETSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    ES_PASSWORD, ES_READONLY, GWL_STYLE, GetForegroundWindow, GetQueueStatus, GetWindowLongPtrW,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, KillTimer, MSG, PM_NOREMOVE,
    PeekMessageW, QS_KEY, SetTimer, WM_APP, WM_CHAR, WM_DEADCHAR,
};

/// The press for a field of this program — posted by the input thread to the UI window.
/// `WM_APP + 40`: `+ 37` is the third key of stage E124, `+ 38` and `+ 39` are left to the stages of
/// 2.0.0 merged after this one.
pub const WM_APP_OWN_FIELD: u32 = WM_APP + 40;

/// The answer of the field — posted by the UI thread back to the input window.
pub const WM_APP_OWN_FIELD_DONE: u32 = WM_APP + 41;

/// The timer of the UI window that waits for the keys still in its queue — see [`on_message`].
pub const OWN_FIELD_TIMER_ID: usize = 40;

/// One wait of [`OWN_FIELD_TIMER_ID`], ms (the least `SetTimer` gives is 10).
const TICK_MS: u32 = 10;

/// How many waits at most before the field is read as it is: a person who goes on typing after the
/// press keeps the queue full, and the check of the word then decides ([`typed_range`]).
const MOST_TICKS: u32 = 20;

/// What the press hands over to the UI thread.
pub enum Operation {
    /// A word in the typing buffer, rendered on the input thread.
    Typed {
        /// The field the focus was in at the press, as a raw handle — compared, never dereferenced.
        field: usize,
        typed: OwnTyped,
    },
    /// No word: the selection of the field, if there is one, by the plan of the selection path.
    Selected { field: usize, plan: Plan },
    /// ⭐ **Stage E127 — the word of an extra key** (FR-105, FR-106): `shown` must stand right left of
    /// the caret, nothing selected; `with` goes in its place (`inject::ExtraWord`, made on the input
    /// thread, which keeps what follows until the answer — [`finish`]).
    Word {
        field: usize,
        shown: Vec<u16>,
        with: Vec<u16>,
    },
    /// ⭐ **Stage E127 — the selection of the field by the rule of an extra key**: every rule of the
    /// signs (FR-105), or a step of the circle of the case (FR-106, 208.273).
    ExtraSelected {
        field: usize,
        extra: crate::selection::Extra,
    },
}

impl Drop for Operation {
    /// SEC-02: the word of an extra key is the user's text.
    fn drop(&mut self) {
        if let Self::Word { shown, with, .. } = self {
            crate::buffer::zero_slice(shown);
            crate::buffer::zero_slice(with);
        }
    }
}

/// What the field did with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The word left of the caret was replaced.
    Typed {
        target: LayoutId,
        cycle_len: usize,
        strokes: usize,
    },
    /// The selection was replaced.
    Converted { target: LayoutId },
    /// No selection, or one with no direction (`Refusal::NoDirection` of the selection path): the
    /// press goes back to the buffer path, as from the selection path.
    HandBack,
    /// The field did not read what the press was about — the focus moved, the word left of the caret
    /// is not the one typed: nothing was changed.
    Refused,
    /// ⭐ Stage E127: the word of an extra key was replaced.
    Word,
    /// ⭐ Stage E127: the selection by the rule of an extra key — changed, or not (nothing selected, no
    /// rule in it, no case): the knock, never a hand-back.
    ExtraSelected { changed: bool },
}

/// The operation waiting for the UI thread.
static OPERATION: Mutex<Option<Operation>> = Mutex::new(None);

/// The answer waiting for the input thread.
static ANSWER: Mutex<Option<Answer>> = Mutex::new(None);

thread_local! {
    /// The waits [`on_message`] has made for the queue of the UI thread, this press.
    static TICKS: Cell<u32> = const { Cell::new(0) };
}

fn put_operation(operation: Operation) {
    *OPERATION.lock().unwrap_or_else(PoisonError::into_inner) = Some(operation);
}

fn take_operation() -> Option<Operation> {
    OPERATION
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
}

fn put_answer(answer: Answer) {
    *ANSWER.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
}

fn take_answer() -> Option<Answer> {
    ANSWER.lock().unwrap_or_else(PoisonError::into_inner).take()
}

// ---------------------------------------------------------------------------------------
// The model of the field — functions of their arguments
// ---------------------------------------------------------------------------------------

/// **Where the word typed stands** — FR-10, the tail of the typing buffer: `shown` must stand right
/// left of the caret, with nothing selected. The range in code units, or `None` when the field does
/// not read so.
pub fn typed_range(
    text: &[u16],
    selection: (usize, usize),
    shown: &[u16],
) -> Option<(usize, usize)> {
    let (start, end) = selection;
    if start != end || shown.is_empty() || end > text.len() || end < shown.len() {
        return None;
    }
    let from = end - shown.len();
    (text[from..end] == *shown).then_some((from, end))
}

/// **The selection of the field**, low end first; `None` when nothing is selected.
pub fn selected_range(text: &[u16], selection: (usize, usize)) -> Option<(usize, usize)> {
    let (start, end) = (selection.0.min(selection.1), selection.0.max(selection.1));
    (start != end && end <= text.len()).then_some((start, end))
}

/// **The field after the replacement** — what `EM_SETSEL(range)` and `EM_REPLACESEL(with)` make of
/// it: the text and the caret, which stands after what was put in, nothing selected.
pub fn replaced(text: &[u16], range: (usize, usize), with: &[u16]) -> (Vec<u16>, usize) {
    let mut out = Vec::with_capacity(text.len() - (range.1 - range.0) + with.len());
    out.extend_from_slice(&text[..range.0]);
    out.extend_from_slice(with);
    out.extend_from_slice(&text[range.1..]);
    (out, range.0 + with.len())
}

/// What the field is told: `range` of it, in code units, replaced by `with`.
pub struct Change {
    pub range: (usize, usize),
    pub with: Vec<u16>,
    /// ⭐ Stage E127 (208.273): the new text selected afterwards — the circle of the case goes on.
    pub select: bool,
    /// The step of the circle of the case to keep once the field took the text.
    circle: Option<crate::selection::CaseSelectionStep>,
}

impl Change {
    /// `range` replaced by `with`, the caret after it — the change of the first key.
    pub fn new(range: (usize, usize), with: Vec<u16>) -> Self {
        Self {
            range,
            with,
            select: false,
            circle: None,
        }
    }
}

impl Drop for Change {
    /// SEC-02: what goes into the field is the user's text.
    fn drop(&mut self) {
        crate::buffer::zero_slice(&mut self.with);
    }
}

/// **What the field gets for an operation** — the range to replace and what goes there, with the
/// answer it earns; the whole decision of the UI thread over the text and the selection it read.
/// No change with [`Answer::HandBack`] or [`Answer::Refused`]: nothing is changed.
pub fn decide(
    operation: &Operation,
    text: &[u16],
    selection: (usize, usize),
) -> (Option<Change>, Answer) {
    match operation {
        Operation::Typed { typed, .. } => match typed_range(text, selection, &typed.shown) {
            Some(range) => (
                Some(Change::new(range, typed.text.clone())),
                Answer::Typed {
                    target: typed.target,
                    cycle_len: typed.cycle_len,
                    strokes: typed.strokes,
                },
            ),
            None => (None, Answer::Refused),
        },
        Operation::Selected { plan, .. } => {
            let Some(range) = selected_range(text, selection) else {
                return (None, Answer::HandBack);
            };
            let Ok(mut selected) = String::from_utf16(&text[range.0..range.1]) else {
                return (None, Answer::Refused);
            };
            let recoded = crate::selection::recode_selection(&selected, plan);
            // SEC-02: the copy of the selection goes as zeroes. SAFETY: a run of NUL bytes is valid
            // UTF-8 and the length does not change — the shape `Drop for selection::Recoded` has.
            crate::buffer::zero_slice(unsafe { selected.as_mut_vec() }.as_mut_slice());
            match recoded {
                Some(recoded) => (
                    Some(Change::new(range, recoded.text().encode_utf16().collect())),
                    Answer::Converted {
                        target: recoded.target(),
                    },
                ),
                None => (None, Answer::HandBack),
            }
        }
        Operation::Word { shown, with, .. } => match typed_range(text, selection, shown) {
            Some(range) => (Some(Change::new(range, with.clone())), Answer::Word),
            None => (None, Answer::Refused),
        },
        Operation::ExtraSelected { extra, .. } => {
            let unchanged = (None, Answer::ExtraSelected { changed: false });
            let Some(range) = selected_range(text, selection) else {
                return unchanged;
            };
            let Ok(mut selected) = String::from_utf16(&text[range.0..range.1]) else {
                return (None, Answer::Refused);
            };
            let change = extra_change(*extra, range, &selected);
            crate::buffer::zero_string(&mut selected);
            match change {
                Some(change) => (Some(change), Answer::ExtraSelected { changed: true }),
                None => unchanged,
            }
        }
    }
}

/// ⭐ **The selection `selected` of the field at `range`, by the rule of an extra key** — stage E127:
/// every rule of the signs (FR-105, `symbols::replace_all`), or a step of the circle of the case
/// (FR-106, `selection::case_selection_step` — one body with the eight steps), whose text is selected
/// back once in. `None` — no rule, no case: the field is not touched.
fn extra_change(
    extra: crate::selection::Extra,
    range: (usize, usize),
    selected: &str,
) -> Option<Change> {
    match extra {
        crate::selection::Extra::Symbols => {
            let mut replaced = crate::symbols::replace_all(selected)?;
            let change = Change::new(range, replaced.encode_utf16().collect());
            crate::buffer::zero_string(&mut replaced);
            Some(change)
        }
        crate::selection::Extra::Case => {
            let step = crate::selection::case_selection_step(selected)?;
            let mut change = Change::new(range, step.changed.encode_utf16().collect());
            change.select = true;
            change.circle = Some(step);
            Some(change)
        }
    }
}

// ---------------------------------------------------------------------------------------
// The input thread
// ---------------------------------------------------------------------------------------

/// **The text field of this program with the focus, when a window of this program is in front** —
/// `None` otherwise. A window of the UI thread (the one [`crate::app::ui_window_raw`] belongs to) in
/// front, the focus of that thread in an `Edit` that can be typed in: not read-only (a field of a key
/// shows the key, T-120-20) and not a password field (this program has none; asked all the same).
///
/// Read-only `user32` questions on the input thread — the class of cost of the sixth and seventh
/// reasons of FR-60 — and no message to the field: the input thread waits for nobody.
pub fn in_front() -> Option<HWND> {
    let ui = crate::app::ui_window_raw();
    if ui == 0 {
        return None;
    }
    // SAFETY: takes no arguments and returns a handle by value; a null one is examined below.
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.is_invalid() {
        return None;
    }
    // SAFETY: handles by value; `None` asks for the thread alone. A window gone answers zero.
    let (front, own) = unsafe {
        (
            GetWindowThreadProcessId(foreground, None),
            GetWindowThreadProcessId(HWND(ui as *mut _), None),
        )
    };
    if !takes(front, own, "Edit", 0) {
        return None;
    }
    let field = crate::guard::focused_control(foreground)?;
    if field == foreground {
        return None;
    }
    // SAFETY: a handle by value; the style is a number.
    let style = unsafe { GetWindowLongPtrW(field, GWL_STYLE) };
    takes(front, own, &crate::guard::class_name(field), style).then_some(field)
}

/// **The rule of [`in_front`] as a function of what it reads** — the guard of the stage: the road is
/// taken only when the window in front belongs to the UI thread of this program (`front` = `ui`, not
/// zero) and the focus there is an `Edit` (`class`, as `guard::class_is_edit` reads it) that is
/// neither read-only nor a password field (`style`). Every window of another program goes the roads
/// of 1.9.0 untouched.
pub fn takes(front: u32, ui: u32, class: &str, style: isize) -> bool {
    front != 0
        && front == ui
        && crate::guard::class_is_edit(class)
        && style & ((ES_READONLY | ES_PASSWORD) as isize) == 0
}

/// **The press, when a text field of this program has the focus** — the input thread's half of the
/// road. Answers whether the press was handed over; `false` leaves it to the roads every other window
/// takes (no field in front, a word the model cannot render, `[selection] enabled = false` with no
/// word, no plan, no UI window).
pub fn press() -> bool {
    let Some(field) = in_front() else {
        return false;
    };
    let field = field.0 as usize;
    let operation = if crate::buffer::is_empty() {
        // FR-65: the selection is converted only while the path of the selection is on.
        if !crate::selection::path_enabled() {
            return false;
        }
        let Some(plan) = crate::selection::plan_for_press() else {
            return false;
        };
        Operation::Selected { field, plan }
    } else {
        let Some(typed) = crate::inject::own_field_press() else {
            return false;
        };
        Operation::Typed { field, typed }
    };
    put_operation(operation);
    if !crate::app::post_to_ui_thread(WM_APP_OWN_FIELD) {
        // No UI window: the program is starting or leaving. Taken back, as the selection path does.
        let _ = take_operation();
        return false;
    }
    true
}

/// ⭐ **Where a press of an extra key went** — stage E127, [`press_extra`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtraPress {
    /// Not a text field of this program in front: the roads of every other window.
    NotHere,
    /// Handed to the UI thread; the answer comes by [`WM_APP_OWN_FIELD_DONE`].
    Handed,
    /// A field of this program, and the word the key would change has no rule, no case: the knock of a
    /// refusal at once, nothing handed over.
    Refused,
}

thread_local! {
    /// ⭐ What the typing buffer keeps once the field took the word of an extra key — the way back of
    /// the third key, the circle of the fourth (stage E127); on the input thread, from [`press_extra`]
    /// to [`finish`].
    static AFTER: Cell<Option<crate::inject::AfterWord>> = const { Cell::new(None) };
}

/// The memory of [`AFTER`], taken — the copies it holds are the caller's to forget.
fn take_after() -> Option<crate::inject::AfterWord> {
    AFTER.take()
}

/// ⭐ **A press of an extra key, when a text field of this program has the focus** — stage E127 (ТЗ Э127
/// п. 9): the third key (`Extra::Symbols`) or the fourth (`Extra::Case`). The input thread's half, as
/// [`press`]: a word waits (the typing, the way back of the third key, the circle of the fourth) — the
/// key's word is made by the body of the packet (`inject::replace_word`, `inject::case_word`) and handed
/// over to be put in the field; nothing typed — the selection of the field, by the key's rule
/// (`[selection] enabled = false` — the roads of every window, which knock).
pub fn press_extra(extra: crate::selection::Extra) -> ExtraPress {
    let Some(field) = in_front() else {
        return ExtraPress::NotHere;
    };
    let field = field.0 as usize;
    let word_waits = !crate::buffer::is_empty()
        || match extra {
            crate::selection::Extra::Symbols => crate::buffer::has_symbol_undo(),
            crate::selection::Extra::Case => crate::buffer::has_case_circle(),
        };
    let operation = if word_waits {
        let word = match extra {
            crate::selection::Extra::Symbols => crate::inject::replace_word(),
            crate::selection::Extra::Case => crate::inject::case_word(),
        };
        let Some(mut word) = word else {
            return ExtraPress::Refused;
        };
        if let Some(mut stale) = AFTER.replace(Some(word.after)) {
            stale.forget();
        }
        Operation::Word {
            field,
            shown: core::mem::take(&mut word.shown),
            with: core::mem::take(&mut word.with),
        }
    } else {
        if !crate::selection::path_enabled() {
            return ExtraPress::NotHere;
        }
        Operation::ExtraSelected { field, extra }
    };
    put_operation(operation);
    if !crate::app::post_to_ui_thread(WM_APP_OWN_FIELD) {
        let _ = take_operation();
        if let Some(mut after) = take_after() {
            after.forget();
        }
        return ExtraPress::NotHere;
    }
    ExtraPress::Handed
}

/// **The answer of the field** — the input thread's last half: `Some` with the tone of FR-100 to
/// sound, `None` when there is nothing to sound here (no answer: a forged message; the press handed
/// back to the buffer path, which sounds it).
pub fn finish() -> Option<Press> {
    match take_answer()? {
        Answer::Typed {
            target,
            cycle_len,
            strokes,
        } => {
            // The last row of FR-10 and FR-32 (FR-33), then step 5 of FR-40 — after the field.
            let _ = crate::inject::note_own_field_press(cycle_len, strokes);
            let _ = crate::inject::switch_layout_in(&mut crate::switch::System, target);
            Some(Press::Replaced)
        }
        Answer::Converted { target } => {
            // Step 7 of FR-61.
            let _ = crate::inject::switch_layout_in(&mut crate::switch::System, target);
            Some(Press::Replaced)
        }
        Answer::HandBack => {
            let _ = crate::app::post_to_input_thread(crate::selection::WM_APP_BUFFER_PATH);
            None
        }
        Answer::Refused => {
            if let Some(mut after) = take_after() {
                after.forget();
            }
            Some(Press::Refused)
        }
        // ⭐ Stage E127: the word of an extra key is in — the typing buffer keeps what follows (the ring
        // flushed, the way back or the circle); no switch of the layout (FR-105, FR-106).
        Answer::Word => {
            if let Some(after) = take_after() {
                after.remember();
            }
            Some(Press::Replaced)
        }
        Answer::ExtraSelected { changed } => Some(if changed {
            Press::Replaced
        } else {
            Press::Refused
        }),
    }
}

// ---------------------------------------------------------------------------------------
// The UI thread
// ---------------------------------------------------------------------------------------

/// [`WM_APP_OWN_FIELD`] at the UI window: the field is put right now, or after the keys still in the
/// queue of this thread have reached it.
pub fn on_message(hwnd: HWND) {
    TICKS.set(0);
    run_or_wait(hwnd);
}

/// [`OWN_FIELD_TIMER_ID`] at the UI window.
pub fn on_tick(hwnd: HWND) {
    // SAFETY: the timer of this window, set by `run_or_wait`.
    let _ = unsafe { KillTimer(Some(hwnd), OWN_FIELD_TIMER_ID) };
    run_or_wait(hwnd);
}

/// ⚠ **The order is the whole of the danger.** The hook passed every key before the press to the
/// queue of this thread before it posted the press, but a posted message is taken before input, so
/// [`WM_APP_OWN_FIELD`] can arrive while the last keys of the word still wait in the queue — and
/// their characters (`WM_CHAR`, posted when a key is taken) after it. So: while keys or characters
/// wait, the field is read on a timer, which comes after both.
fn run_or_wait(hwnd: HWND) {
    let ticks = TICKS.get();
    if ticks < MOST_TICKS && input_waits() {
        TICKS.set(ticks + 1);
        // SAFETY: a timer of this thread's own window; the same id replaces, never doubles.
        if unsafe { SetTimer(Some(hwnd), OWN_FIELD_TIMER_ID, TICK_MS, None) } != 0 {
            return;
        }
    }
    let Some(operation) = take_operation() else {
        return;
    };
    put_answer(apply(&operation));
    drop(operation);
    if !crate::app::post_to_input_thread(WM_APP_OWN_FIELD_DONE) {
        // No input window: nobody to switch or sound; the answer is not left for a later message.
        let _ = take_answer();
    }
}

/// Whether keys, or the characters of keys already taken, wait in the queue of this thread.
fn input_waits() -> bool {
    // SAFETY: a question about this thread's queue; the high word is what is in it now.
    let status = unsafe { GetQueueStatus(QS_KEY) };
    if (status >> 16) & QS_KEY.0 != 0 {
        return true;
    }
    let mut message = MSG::default();
    // SAFETY: a look into this thread's queue; `PM_NOREMOVE` takes nothing out.
    unsafe { PeekMessageW(&raw mut message, None, WM_CHAR, WM_DEADCHAR, PM_NOREMOVE) }.as_bool()
}

/// **The operation on the field it names, on the thread that owns it** — the UI thread's half, with
/// no clipboard: the focus of this thread must still be in the field, which is read (`WM_GETTEXT`,
/// `EM_GETSEL`), decided over ([`decide`]) and told (`EM_SETSEL`, `EM_REPLACESEL`). Public for
/// `tests\own_field.rs`, which runs it against a real field.
pub fn apply(operation: &Operation) -> Answer {
    let field = match operation {
        Operation::Typed { field, .. }
        | Operation::Selected { field, .. }
        | Operation::Word { field, .. }
        | Operation::ExtraSelected { field, .. } => *field,
    };
    // SAFETY: a question about this thread's focus.
    let focus = unsafe { GetFocus() };
    if focus.0 as usize != field || field == 0 {
        // The focus left the field between the press and now: it is not the field the press was in.
        return Answer::Refused;
    }
    let mut text = text_of(focus);
    let Some(selection) = selection_of(focus) else {
        crate::buffer::zero_slice(&mut text);
        return Answer::Refused;
    };
    let (change, answer) = decide(operation, &text, selection);
    crate::buffer::zero_slice(&mut text);
    if let Some(mut change) = change {
        // Zeroed by its `Drop`.
        put(focus, change.range, &change.with);
        // ⭐ Stage E127 (208.273): the new text selected back, and the circle kept — the next press of
        // the fourth key finds it selected and goes on.
        if change.select {
            let end = change.range.0 + change.with.len();
            let _ = tell(focus, EM_SETSEL, change.range.0, end as isize);
        }
        if let Some(step) = change.circle.take() {
            step.keep();
        }
    }
    answer
}

/// The text of the field, in code units.
fn text_of(field: HWND) -> Vec<u16> {
    // SAFETY: a window of this thread.
    let length = unsafe { GetWindowTextLengthW(field) };
    let mut text = vec![0_u16; usize::try_from(length).unwrap_or(0) + 1];
    // SAFETY: the buffer is a live local of the length passed.
    let read = unsafe { GetWindowTextW(field, &mut text) };
    text.truncate(usize::try_from(read).unwrap_or(0));
    text
}

/// The selection of the field, in code units — the two 32-bit numbers of `EM_GETSEL`, not the 16 of
/// its answer. Every message to the field goes through `ui::field::tell` (FR-72: the timeout form).
fn selection_of(field: HWND) -> Option<(usize, usize)> {
    let (mut start, mut end) = (0_u32, 0_u32);
    // The two pointers are live locals of the type the message writes; the field is of this thread,
    // so the call is direct and returns before they go.
    let _ = tell(
        field,
        EM_GETSEL,
        (&raw mut start) as usize,
        (&raw mut end) as isize,
    );
    Some((usize::try_from(start).ok()?, usize::try_from(end).ok()?))
}

/// `range` of the field replaced by `with`: the field's own replacement, which it can undo.
fn put(field: HWND, range: (usize, usize), with: &[u16]) {
    let mut words = Vec::with_capacity(with.len() + 1);
    words.extend_from_slice(with);
    words.push(0);
    let _ = tell(field, EM_SETSEL, range.0, range.1 as isize);
    // A pointer to a live, terminated local, read by the field of this thread before the call returns.
    let _ = tell(field, EM_REPLACESEL, 1, words.as_ptr() as isize);
    crate::buffer::zero_slice(&mut words);
}
