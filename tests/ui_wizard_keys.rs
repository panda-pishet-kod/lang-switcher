//! ⭐ Stage E126 — the keys of «Написать автору…» (обращение PKMF5W1G пп. 4–5, решения 208.262 (7),
//! (8), 208.263 (2)): Esc on the second step and on — «Назад», what was typed kept while the window is
//! open (T-126-3); Tab — the elements of the step, «Назад», «Далее», «Отмена» last, the buttons where
//! they stand (T-126-4).
//!
//! The pages are the ones of `letters::wizard_pages` in the description of the window
//! (`ui::windows::wizard::Page`); the keys go to a window of the shell made on this thread and never
//! shown, as in `tests\ui_fields.rs`.

use lang_switcher::letters::report::{Attach, Draft, Facts, Field, Repeat, Trouble};
use lang_switcher::letters::{self, Answer, Forward, Step, Wizard};
use lang_switcher::settings::Language;
use lang_switcher::theme::ThemeSetting;
use lang_switcher::ui::host::{self, Content, Reply};
use lang_switcher::ui::scene::{Event, Window};
use lang_switcher::ui::windows::wizard::{self, Id, Page};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard, PoisonError};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardState, SetKeyboardState, VK_ESCAPE, VK_SHIFT, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, IsWindow, MSG, PM_REMOVE, PeekMessageW, SendMessageW, SetWindowTextW,
    WM_CLOSE, WM_KEYDOWN, WM_PAINT,
};
use windows::core::HSTRING;

/// The pages of the wizard by name.
fn wizard_of(name: &str) -> Wizard {
    letters::wizard_pages()
        .into_iter()
        .find(|(page, _)| *page == name)
        .map(|(_, wizard)| wizard)
        .unwrap_or_else(|| panic!("{name} is a page of the wizard"))
}

fn page_of(name: &str) -> Page {
    Page {
        wizard: wizard_of(name),
        language: Language::Ru,
        theme: ThemeSetting::Light,
    }
}

/// Every page of the road (not the thanks, not «Не удалось отправить») after the first.
const LATER: [&str; 8] = [
    "wizard where",
    "wizard did",
    "wizard attach",
    // Stage E125, T-125-6 (208.266, 208.281): «Сведения о сбое» first, the full journal off and on.
    "wizard attach crash",
    "wizard attach crash disk",
    "wizard preview",
    "wizard idea",
    "wizard translation",
];

// ---------------------------------------------------------------------------------------
// T-126-3 — Esc
// ---------------------------------------------------------------------------------------

/// **Esc on every step.** «Назад» from the second step on, the preview included; on the first step,
/// on the thanks and on «Не удалось отправить» (no «Назад» there) it closes the window, as before.
#[test]
fn esc_is_back_on_every_step_but_the_first() {
    for name in LATER {
        assert_eq!(page_of(name).escape(), Some(Id::Back), "{name}");
    }
    for name in ["wizard what", "wizard sent", "wizard failed"] {
        assert_eq!(page_of(name).escape(), None, "{name}");
    }
}

/// The content of a test window: the description of the wizard and what the program's window does
/// with «Назад», «Далее» and a field typed in (`wizard::Product::event`, which needs the program).
struct Walk {
    page: Page,
    events: Rc<RefCell<Vec<Event<Id>>>>,
}

impl Content for Walk {
    type Id = Id;

    fn describe(&self) -> Window<Id> {
        self.page.describe()
    }

    fn event(&mut self, event: Event<Id>) -> Reply {
        self.events.borrow_mut().push(event.clone());
        let wizard = &mut self.page.wizard;
        match event {
            Event::Pressed(Id::Cancel) => return Reply::Close,
            Event::Pressed(Id::Back) => wizard.back(),
            // «Далее» moves the wizard in the guard; the thanks closes the window.
            Event::Pressed(Id::Next) if wizard.forward() == Forward::Close => return Reply::Close,
            Event::Edited(Id::Program, value) => wizard.answer(Answer::Program, value),
            Event::Edited(Id::Proposal, value) => wizard.answer(Answer::Idea, value),
            _ => {}
        }
        Reply::Stay
    }

    fn title(&self) -> String {
        self.page.title()
    }

    fn language(&self) -> (String, bool) {
        self.page.language()
    }

    fn theme(&self) -> ThemeSetting {
        self.page.theme
    }

    fn escape(&self) -> Option<Id> {
        self.page.escape()
    }

    fn focus_order(&self, order: Vec<Id>) -> Vec<Id> {
        self.page.focus_order(order)
    }
}

/// The windows of these tests open one at a time (the key state of a thread, `tests\ui_fields.rs`).
static ONE_WINDOW: Mutex<()> = Mutex::new(());

struct Open {
    hwnd: HWND,
    events: Rc<RefCell<Vec<Event<Id>>>>,
    _turn: MutexGuard<'static, ()>,
}

impl Open {
    fn new(name: &str) -> Self {
        let events = Rc::new(RefCell::new(Vec::new()));
        let turn = ONE_WINDOW.lock().unwrap_or_else(PoisonError::into_inner);
        let content = Walk {
            page: page_of(name),
            events: events.clone(),
        };
        let hwnd = host::create(content, None).expect("the window of the shell");
        let open = Self {
            hwnd,
            events,
            _turn: turn,
        };
        send(open.hwnd, WM_PAINT, 0, 0);
        open
    }

    fn probe(&self) -> host::Probe {
        // A layout dropped by an event is made again by the next frame.
        send(self.hwnd, WM_PAINT, 0, 0);
        host::probe(self.hwnd).expect("a live host")
    }

    fn focus(&self) -> Option<String> {
        self.probe().focus
    }

    fn field(&self, name: &str) -> HWND {
        self.probe()
            .fields
            .into_iter()
            .find(|(field, _)| field == name)
            .map(|(_, hwnd)| hwnd)
            .unwrap_or_else(|| panic!("no field of Windows for {name}"))
    }

    /// A key where the keyboard is: in the focused field, else in the window.
    fn key(&self, key: u16) {
        let probe = self.probe();
        let target = probe
            .focus
            .and_then(|focus| probe.fields.into_iter().find(|(field, _)| *field == focus))
            .map_or(self.hwnd, |(_, hwnd)| hwnd);
        send(target, WM_KEYDOWN, usize::from(key), 0);
    }

    /// The same key with Shift as asked, for this thread only; whether Shift was still so once the
    /// key was taken (`tests\ui_fields.rs::Open::key_with_shift`).
    fn key_with_shift(&self, key: u16, shift: bool) -> bool {
        let mut state = [0_u8; 256];
        // SAFETY: the key state of this thread, into and out of a local of the size asked.
        unsafe {
            let _ = GetKeyboardState(&mut state);
            let saved = state;
            state[usize::from(VK_SHIFT.0)] = if shift { 0x80 } else { 0 };
            let _ = SetKeyboardState(&state);
            self.key(key);
            let held = GetKeyState(i32::from(VK_SHIFT.0)) < 0;
            let _ = SetKeyboardState(&saved);
            held == shift
        }
    }

    fn events(&self) -> Vec<Event<Id>> {
        self.events.borrow_mut().drain(..).collect()
    }

    fn pump(&self) {
        let mut message = MSG::default();
        // SAFETY: the message queue of this thread; each message goes to its window.
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            // SAFETY: a message just taken from the queue.
            unsafe { DispatchMessageW(&message) };
        }
    }

    fn alive(&self) -> bool {
        // SAFETY: a handle by value.
        unsafe { IsWindow(Some(self.hwnd)) }.as_bool()
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        if self.alive() {
            send(self.hwnd, WM_CLOSE, 0, 0);
            self.pump();
        }
    }
}

fn send(hwnd: HWND, message: u32, wparam: usize, lparam: isize) -> isize {
    // SAFETY: a window of this thread; the message goes straight to its procedure.
    unsafe { SendMessageW(hwnd, message, Some(WPARAM(wparam)), Some(LPARAM(lparam))) }.0
}

/// Tab until the focus is in the field `name`, at most twenty presses.
fn tab_to(open: &Open, name: &str) {
    for _ in 0..20 {
        if open.focus().as_deref() == Some(name) {
            return;
        }
        open.key(VK_TAB.0);
    }
    panic!("Tab did not reach {name}");
}

/// **Esc in a field of the second step** is «Назад»: the window stays, the first step shows, and what
/// was typed is there again after «Далее». On the first step Esc closes the window, as before.
#[test]
fn esc_in_a_field_goes_back_and_keeps_what_was_typed() {
    let open = Open::new("wizard where");
    tab_to(&open, "Program");
    let program = open.field("Program");
    // SAFETY: a field of this thread; the string lives across the call.
    let _ = unsafe { SetWindowTextW(program, &HSTRING::from("notepad.exe")) };
    let _ = open.events();

    open.key(VK_ESCAPE.0);
    open.pump();
    assert!(open.alive(), "Esc on the second step closed the window");
    assert_eq!(open.events(), [Event::Pressed(Id::Back)]);
    assert!(
        open.probe()
            .items
            .iter()
            .any(|(_, id, _)| id.as_deref() == Some("Wrong")),
        "the first step does not show after Esc"
    );

    // «Далее» again: the field holds what was typed.
    send(
        open.hwnd,
        WM_KEYDOWN,
        usize::from(windows::Win32::UI::Input::KeyboardAndMouse::VK_RETURN.0),
        0,
    );
    open.pump();
    let mut buffer = [0_u16; 64];
    // SAFETY: a field of this thread, into a local of the length given.
    let read = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowTextW(open.field("Program"), &mut buffer)
    };
    assert_eq!(
        String::from_utf16_lossy(&buffer[..usize::try_from(read).unwrap_or(0)]),
        "notepad.exe"
    );
    drop(open);

    let open = Open::new("wizard what");
    open.key(VK_ESCAPE.0);
    open.pump();
    assert!(
        !open.alive(),
        "Esc on the first step did not close the window"
    );
}

fn draft() -> Draft {
    Draft {
        trouble: Trouble::WrongResult,
        program: "notepad.exe".to_owned(),
        field: Field::Normal,
        layout: "English (United States)".to_owned(),
        hotkey: "Pause".to_owned(),
        expected: "привет".to_owned(),
        got: "ghbdtn".to_owned(),
        repeat: Repeat::Always,
        idea: String::new(),
        helps: String::new(),
        attach: Attach::default(),
        translation: None,
    }
}

fn facts() -> Facts {
    Facts {
        version: "2.0.0".to_owned(),
        windows: "Windows 11 Pro 26100".to_owned(),
        scale: "100 %".to_owned(),
        monitors: "1".to_owned(),
        layouts: "English (United States), Русский (Россия)".to_owned(),
        settings: "Pause".to_owned(),
        journal: String::new(),
        journal_entries: 0,
        crash: String::new(),
        journal_on_disk: false,
    }
}

/// The wizard on its last step, the preview.
fn at_the_preview() -> Wizard {
    let mut wizard = Wizard::with(draft(), facts(), Vec::new());
    while wizard.current() != Step::Preview {
        assert_eq!(wizard.forward(), Forward::Moved);
    }
    wizard
}

/// **What was typed in the appeal stays** through «Назад» (or Esc) and «Далее» while the answers it
/// was built of are the same; changed answers build it again — it must say them.
#[test]
fn the_appeal_typed_in_the_preview_survives_back_and_next() {
    let mut wizard = at_the_preview();
    let mine = format!("{}\nМоё дополнение.", wizard.appeal());
    wizard.edit_appeal(mine.clone());
    wizard.edit_contact("me@example.org".to_owned());
    let typed = wizard.appeal().to_owned();
    assert!(typed.contains("Моё дополнение."));

    wizard.back();
    assert_eq!(wizard.forward(), Forward::Moved);
    assert_eq!(wizard.current(), Step::Preview);
    assert_eq!(wizard.appeal(), typed, "the appeal typed was built again");
    assert_eq!(wizard.contact(), "me@example.org");

    // An answer changed under it: built again, with the contact.
    wizard.back();
    wizard.back();
    wizard.answer(Answer::Got, "ghbdtn rfr".to_owned());
    while wizard.current() != Step::Preview {
        assert_eq!(wizard.forward(), Forward::Moved);
    }
    assert!(!wizard.appeal().contains("Моё дополнение."));
    assert!(wizard.appeal().contains("ghbdtn rfr"));
    assert!(wizard.appeal().contains("me@example.org"));
}

// ---------------------------------------------------------------------------------------
// T-126-4 — Tab
// ---------------------------------------------------------------------------------------

/// The ring of Tab of an open page: Tab from the first element of the ring until it comes round.
fn ring(open: &Open) -> Vec<String> {
    let mut seen = Vec::new();
    for _ in 0..40 {
        open.key(VK_TAB.0);
        let focus = open.focus().expect("Tab gives the focus to an element");
        if seen.first() == Some(&focus) {
            return seen;
        }
        seen.push(focus);
    }
    panic!("the ring did not close in 40 presses: {seen:?}");
}

/// **Tab on every page**: the elements of the step top to bottom, then «Назад» (where it stands),
/// «Далее», and «Отмена» last; Shift+Tab — the same way back. The row of the window is described as
/// before — «Отмена» first, at its own edge: the buttons do not move.
#[test]
fn tab_goes_through_the_step_then_back_next_and_cancel_last() {
    for name in std::iter::once("wizard what")
        .chain(LATER)
        .chain(["wizard failed"])
    {
        let page = page_of(name);
        let buttons: Vec<String> = format!("{:?}", page.describe().buttons)
            .split("id: ")
            .skip(1)
            .map(|rest| rest.split(',').next().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(
            buttons.first().map(String::as_str),
            Some("Cancel"),
            "{name}: the row moved"
        );

        let open = Open::new(name);
        let ring = ring(&open);
        let tail: Vec<&str> = if buttons.iter().any(|id| id == "Back") {
            vec!["Back", "Next", "Cancel"]
        } else {
            vec!["Next", "Cancel"]
        };
        let at = ring.len() - tail.len();
        assert_eq!(ring[at..], tail[..], "{name}: {ring:?}");
        assert!(
            ring[..at].iter().all(|id| !buttons.contains(id)),
            "{name}: a button of the row before the step's elements end: {ring:?}"
        );

        // The ring came round to its first element; Shift+Tab from there goes to «Отмена», then
        // back along the ring.
        assert_eq!(open.focus().as_ref(), ring.first(), "{name}");
        let mut back = Vec::new();
        for _ in 0..ring.len() {
            assert!(
                open.key_with_shift(VK_TAB.0, true),
                "Windows changed Shift: no trial"
            );
            back.push(open.focus().unwrap_or_default());
        }
        let expected: Vec<String> = ring.iter().rev().cloned().collect();
        assert_eq!(back, expected, "{name}: Shift+Tab");
    }
}

/// The wizard's own pages, all of them, are walked above (no page left out by a rename).
#[test]
fn every_page_of_the_wizard_is_walked() {
    let all: Vec<&str> = letters::wizard_pages()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    for name in &all {
        assert!(
            *name == "wizard what"
                || *name == "wizard sent"
                || *name == "wizard failed"
                || LATER.contains(name),
            "{name} is not walked"
        );
    }
    // The thanks has «Закрыть» alone; nothing to order.
    assert!(wizard::ALL.contains(&Id::Cancel));
}
