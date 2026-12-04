//! ⭐ Stage E126 — the keys of «Написать автору…» (обращение PKMF5W1G п. 5, решения 208.262 (8),
//! 208.263 (2)): Tab — the elements of the step, «Назад», «Далее», «Отмена» last, the buttons where
//! they stand (T-126-4).
//!
//! The pages are the ones of `letters::wizard_pages` in the description of the window
//! (`ui::windows::wizard::Page`); the keys go to a window of the shell made on this thread and never
//! shown, as in `tests\ui_fields.rs`.

use lang_switcher::letters::{self, Forward, Wizard};
use lang_switcher::settings::Language;
use lang_switcher::theme::ThemeSetting;
use lang_switcher::ui::host::{self, Content, Reply};
use lang_switcher::ui::scene::{Event, Window};
use lang_switcher::ui::windows::wizard::{self, Id, Page};
use std::sync::{Mutex, MutexGuard, PoisonError};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardState, SetKeyboardState, VK_SHIFT, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, IsWindow, MSG, PM_REMOVE, PeekMessageW, SendMessageW, WM_CLOSE, WM_KEYDOWN,
    WM_PAINT,
};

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
const LATER: [&str; 6] = [
    "wizard where",
    "wizard did",
    "wizard attach",
    "wizard preview",
    "wizard idea",
    "wizard translation",
];

/// The content of a test window: the description of the wizard and what the program's window does
/// with «Назад», «Далее» and «Отмена» (`wizard::Product::event`, which needs the program).
struct Walk {
    page: Page,
}

impl Content for Walk {
    type Id = Id;

    fn describe(&self) -> Window<Id> {
        self.page.describe()
    }

    fn event(&mut self, event: Event<Id>) -> Reply {
        let wizard = &mut self.page.wizard;
        match event {
            Event::Pressed(Id::Cancel) => return Reply::Close,
            Event::Pressed(Id::Back) => wizard.back(),
            // «Далее» moves the wizard in the guard; the thanks closes the window.
            Event::Pressed(Id::Next) if wizard.forward() == Forward::Close => return Reply::Close,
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

    fn focus_order(&self, order: Vec<Id>) -> Vec<Id> {
        self.page.focus_order(order)
    }
}

/// The windows of these tests open one at a time (the key state of a thread, `tests\ui_fields.rs`).
static ONE_WINDOW: Mutex<()> = Mutex::new(());

struct Open {
    hwnd: HWND,
    _turn: MutexGuard<'static, ()>,
}

impl Open {
    fn new(name: &str) -> Self {
        let turn = ONE_WINDOW.lock().unwrap_or_else(PoisonError::into_inner);
        let content = Walk {
            page: page_of(name),
        };
        let hwnd = host::create(content, None).expect("the window of the shell");
        let open = Self { hwnd, _turn: turn };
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
