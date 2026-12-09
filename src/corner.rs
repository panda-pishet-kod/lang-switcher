//! **The window in the corner** — task T-119-6 (решения 208.90–208.94, 208.119, 208.141): one window
//! by the notification area for the hint of the flag (T-119-5), «Обновлено» and, in the next stage,
//! the announcement of a letter.
//!
//! # On the shell (T-120-14)
//!
//! What the window says and when — [`Content`], the hint, «Обновлено», «Что нового в X…» — is this
//! module's, E119's behaviour unchanged. How it looks is the shell's: the description of
//! `ui::windows::corner` (the sizes of the passport, the mirror by the language of the program) in
//! a popup of the shell (`ui::host::open_popup`) — no caption, above the windows, not taking the
//! focus, by the notification area (`TrayNotifyWnd` of the taskbar), not «the lower right corner».
//! The drawing of E119 (GDI) went with T-120-14, and its tests of the look with it.

use crate::layouts::LayoutId;
use windows::Win32::Foundation::{HWND, RECT};

// -----------------------------------------------------------------------------------------
// What the window says
// -----------------------------------------------------------------------------------------

/// What a button of the window does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Closes the window.
    Close,
    /// Opens an address of the program's own pages (through `settings::open_in_the_shell`) and
    /// closes the window.
    Open(&'static str),
    /// Opens an address and **leaves the window up** — the main button of the hint of the flag
    /// (Z10, решение 208.209) and «Как скрыть РУС/ENG» (T-128-4): the hint waits for «Понятно» or
    /// the ✕ (208.267); the person goes to the settings of Windows with it still in sight.
    Show(&'static str),
}

/// What a press on an element of the window does — [`on_press`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// Nothing; the window stays.
    Stay,
    /// The address opens and the window stays.
    Open(&'static str),
    /// The action is done and the window ends this way.
    End(Action, EndBy),
}

/// What a press on `id` does in a window that says `content` — the one rule the window follows,
/// pure so that a test reads it (Z10): the ✕ ends the window; a button ends it with its action,
/// but for [`Action::Show`], which opens its address and leaves the window up; the link opens its
/// address; the rest does nothing here.
pub fn on_press(content: &Content, id: crate::ui::windows::corner::Id) -> Press {
    use crate::ui::windows::corner::Id;

    let button = |action: Action, by: EndBy| match action {
        Action::Show(address) => Press::Open(address),
        action => Press::End(action, by),
    };

    match id {
        Id::Close => Press::End(Action::Close, EndBy::Close),
        Id::Main => button(content.main.1, EndBy::Main),
        Id::Second => content
            .second
            .as_ref()
            .map_or(Press::Stay, |(_, action)| button(*action, EndBy::Second)),
        Id::Third => content
            .third
            .as_ref()
            .map_or(Press::Stay, |(_, action)| button(*action, EndBy::Second)),
        Id::Link => content
            .link
            .as_ref()
            .map_or(Press::Stay, |(_, address)| Press::Open(address)),
        _ => Press::Stay,
    }
}

/// What the window in the corner says — the parts in the order of the mock-up. The words are the
/// caller's, read from the string tables.
#[derive(Clone, Debug, PartialEq)]
pub struct Content {
    /// What the window is about — the end of the header «LANG SWITCHER · …», written in capitals.
    pub about: String,
    /// The title.
    pub title: String,
    /// The text, up to three lines.
    pub text: String,
    /// A second paragraph under the text, if any — the line of the hint about the indicator of
    /// Windows (T-128-4).
    pub note: Option<String>,
    /// The link under the text and its address, if any.
    pub link: Option<(String, &'static str)>,
    /// The main button — on the right, filled, two shares of the width.
    pub main: (String, Action),
    /// The second button — on the left, framed, one share; none for a window of one button.
    pub second: Option<(String, Action)>,
    /// A third button, framed — «Как скрыть РУС/ENG» of the hint (T-128-4). With it the three stand
    /// one under another, as the mock-up 208.263 has them: the main, this one, the second.
    pub third: Option<(String, Action)>,
    /// The picture under the buttons — the animation of the flag (T-119-6).
    pub picture: bool,
    /// The label of the check box at the bottom, if any.
    pub check: Option<String>,
}

impl Content {
    /// The text of the window — for the description of the shell, which names no `text` (the
    /// guard of the window descriptions, rule 2).
    pub fn words(&self) -> &str {
        &self.text
    }
}

/// How the window ended — what its caller is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct End {
    /// Which way: the main button, the second, the ✕ or `Esc`.
    pub by: EndBy,
    /// Whether the check box was ticked when it ended.
    pub checked: bool,
}

/// The way a window in the corner ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndBy {
    /// The main button.
    Main,
    /// The second button.
    Second,
    /// The ✕ or `Esc`.
    Close,
}

// -----------------------------------------------------------------------------------------
// The picture — the animation of the flag, drawn by code with the person's own layouts
// -----------------------------------------------------------------------------------------

/// The length of one round of the animation, ms (the mock-up: 5,6 s).
pub const ROUND_MS: u32 = 5600;

/// What the picture shows at a moment of its round — the mock-up's timing: the flag of the first
/// layout; from 1,0 s the plate «Alt + Shift» and at 1,4 s the flag of the second; from 2,3 s the
/// cursor goes to the flag, from 2,8 s the list is open, from 3,5 s the first row is hovered, at
/// 4,2 s the list closes on the first layout again. Pure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Which of the two layouts the flag shows: 0 or 1.
    pub flag: usize,
    /// The plate of the keys is up.
    pub plate: bool,
    /// The cursor: none, or its share of the way to the flag in thousandths.
    pub cursor: Option<i32>,
    /// The list is open.
    pub list: bool,
    /// The first row of the list is hovered.
    pub hover: bool,
}

/// [`Frame`] at `ms` into the round. Pure.
pub fn frame(ms: u32) -> Frame {
    let t = ms % ROUND_MS;

    Frame {
        flag: usize::from((1400..4200).contains(&t)),
        plate: (1000..1900).contains(&t),
        cursor: (2300..4300).contains(&t).then(|| {
            let travel = i32::try_from((t - 2300).min(500)).unwrap_or(500);
            travel * 2
        }),
        list: (2800..4200).contains(&t),
        hover: (3500..4200).contains(&t),
    }
}

/// The two layouts the picture shows — the one in force first and the next of the session; one
/// layout alone shows itself twice.
pub fn picture_layouts(session: &[LayoutId], current: LayoutId) -> (LayoutId, LayoutId) {
    let first = if session.contains(&current) {
        current
    } else {
        session.first().copied().unwrap_or(current)
    };
    let second = session
        .iter()
        .copied()
        .find(|layout| *layout != first)
        .unwrap_or(first);

    (first, second)
}

fn notification_area() -> Option<RECT> {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW, GetWindowRect};
    use windows::core::w;

    // SAFETY: constant class names; a null answer is checked.
    let taskbar = unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.ok()?;
    // SAFETY: as above.
    let area =
        unsafe { FindWindowExW(Some(taskbar), None, w!("TrayNotifyWnd"), None) }.unwrap_or(taskbar);
    let mut rect = RECT::default();

    // SAFETY: a window handle by value and a local rectangle.
    unsafe { GetWindowRect(area, &mut rect) }.ok()?;
    Some(rect)
}

// -----------------------------------------------------------------------------------------
// The window — a popup of the shell (T-120-14)
// -----------------------------------------------------------------------------------------

/// The window on the screen — one at a time, on the UI thread: its handle, whom to tell, the box.
struct Shown {
    hwnd: HWND,
    /// It is the hint of the tray icon ([`show_icon_hint`]): a new choice of «Буквы» replaces it, the
    /// choice «Обычный» or «Флаг» takes it away (Э130).
    hint: bool,
    on_end: fn(End),
    checked: std::cell::Cell<bool>,
}

thread_local! {
    static SHOWN: std::cell::RefCell<Option<Shown>> = const { std::cell::RefCell::new(None) };
}

/// Whether a window in the corner is on the screen.
pub fn is_shown() -> bool {
    SHOWN.with(|shown| {
        shown.borrow().as_ref().is_some_and(|state| {
            // SAFETY: a handle by value; a window gone with the program's other windows answers no.
            unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(state.hwnd)) }.as_bool()
        })
    })
}

/// What the window says, as the shell shows it, and what it tells its caller.
struct CornerWindow {
    content: Content,
    checked: bool,
    language: crate::settings::Language,
    /// When the window came: the clock of its picture.
    started: std::time::Instant,
    /// The person's two layouts the picture shows.
    layouts: (LayoutId, LayoutId),
    /// The interface of Windows reads right to left: the picture is turned.
    icons_left: bool,
}

impl CornerWindow {
    /// The picture of the taskbar at this moment of its round.
    fn picture(&self) -> crate::ui::scene::Taskbar {
        let ms =
            u32::try_from(self.started.elapsed().as_millis() % u128::from(ROUND_MS)).unwrap_or(0);
        let now = frame(ms);
        let (one, two) = self.layouts;
        crate::ui::scene::Taskbar {
            layouts: [one, two],
            codes: [
                crate::flags::language_code(one),
                crate::flags::language_code(two),
            ],
            shown: now.flag,
            plate: now.plate,
            cursor: now.cursor.map(|share| share as f32 / 1000.0),
            list: now.list,
            hover: now.hover,
            icons_left: self.icons_left,
        }
    }
}

impl crate::ui::host::Content for CornerWindow {
    type Id = crate::ui::windows::corner::Id;

    fn describe(&self) -> crate::ui::scene::Window<Self::Id> {
        let picture = self.content.picture.then(|| self.picture());
        crate::ui::windows::corner::describe(&self.content, self.checked, picture)
    }

    fn event(&mut self, event: crate::ui::scene::Event<Self::Id>) -> crate::ui::host::Reply {
        use crate::ui::host::Reply;
        use crate::ui::scene::Event;
        use crate::ui::windows::corner::Id;

        match event {
            // Z10: one rule for every press, `on_press`, which a test reads.
            Event::Pressed(id) => match on_press(&self.content, id) {
                Press::Stay => Reply::Stay,
                Press::Open(address) => {
                    let _ = crate::settings::open_in_the_shell(address);
                    Reply::Stay
                }
                Press::End(action, by) => {
                    act(action, by);
                    Reply::Close
                }
            },
            Event::Toggled(Id::Check, on) => {
                self.checked = on;
                SHOWN.with(|shown| {
                    if let Some(state) = shown.borrow().as_ref() {
                        state.checked.set(on);
                    }
                });
                Reply::Stay
            }
            _ => Reply::Stay,
        }
    }

    fn title(&self) -> String {
        crate::APP_NAME.to_owned()
    }

    fn language(&self) -> (String, bool) {
        (self.language.tag().to_owned(), self.language.is_rtl())
    }

    /// The theme of the system, as the window in the corner of E119 took it.
    fn theme(&self) -> crate::theme::ThemeSetting {
        crate::theme::ThemeSetting::System
    }

    fn escape(&self) -> Option<Self::Id> {
        Some(crate::ui::windows::corner::Id::Close)
    }
}

/// Shows `content` in the corner by the notification area — a popup of the shell: no caption,
/// above the windows, not taking the focus — with the notification sound when `sound`. Answers
/// false when one is already shown or Windows refused the window; `on_end` is told how it ended.
pub fn show(content: Content, sound: bool, on_end: fn(End)) -> bool {
    show_as(content, sound, on_end, false)
}

/// [`show`], marking the window as the hint of the tray icon when `hint`.
fn show_as(content: Content, sound: bool, on_end: fn(End), hint: bool) -> bool {
    if is_shown() {
        return false;
    }
    let session = crate::layouts::enumerate().unwrap_or_default();
    let window = CornerWindow {
        content,
        checked: false,
        language: crate::settings::ui_language(),
        started: std::time::Instant::now(),
        layouts: picture_layouts(&session, crate::switch::read().layout),
        icons_left: crate::ui::host::windows_reads_right_to_left(),
    };
    let Ok(hwnd) = crate::ui::host::open_popup(window, notification_area()) else {
        return false;
    };
    SHOWN.with(|shown| {
        *shown.borrow_mut() = Some(Shown {
            hwnd,
            hint,
            on_end,
            checked: std::cell::Cell::new(false),
        });
    });
    if sound {
        play_notification_sound();
    }
    true
}

fn play_notification_sound() {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};

    // SAFETY: a constant NUL-terminated alias; asynchronous, nothing of this frame is kept.
    let _ = unsafe {
        PlaySoundW(
            windows::core::w!("Notification.Default"),
            None,
            SND_ALIAS | SND_ASYNC | SND_NODEFAULT,
        )
    };
}

/// Ends the window: it goes, its state goes, and its caller is told — outside the borrow.
/// Ends the window: its state goes, the window is asked to close, and its caller is told — once.
fn end(by: EndBy) {
    let Some(state) = take_shown() else {
        return;
    };
    (state.on_end)(End {
        by,
        checked: state.checked.get(),
    });
}

/// The state of the window in the corner taken, and the window asked to close; none when no window
/// is up. Once taken, a later press or `WM_CLOSE` of the window finds nothing to end.
fn take_shown() -> Option<Shown> {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

    let state = SHOWN.with(|shown| shown.borrow_mut().take())?;
    // SAFETY: a message to a window of this thread; one already gone ignores it.
    let _ = unsafe { PostMessageW(Some(state.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    Some(state)
}

/// Takes the window in the corner away **without telling its caller** — nobody pressed anything:
/// what it announced is on the screen by now (Z17 of the stand of 208.207, решение 208.210: the knock
/// of a letter goes when its letter opens, and is not taken for «Через неделю»).
pub fn withdraw() {
    let _ = take_shown();
}

/// Does what a button asks.
fn act(action: Action, by: EndBy) {
    if let Action::Open(address) = action {
        let _ = crate::settings::open_in_the_shell(address);
    }

    end(by);
}

// -----------------------------------------------------------------------------------------
// «Обновлено» — the block of the last important release, and when its window comes
// -----------------------------------------------------------------------------------------

/// The block «the last important release» — **exactly one in the build** (T-119-6): its version and
/// whether it has the picture. Its words are strings under permanent names (`IDS_RELEASE_*`, no
/// version in a name); «Как пользоваться» is the page about the flag in the person's language
/// (Z12 of AUDIT-180, `links::flag_url`). An
/// important release replaces the block; a minor one leaves it (the order of a release).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Release {
    /// The version of the release.
    pub version: &'static str,
    /// Whether its window has the animation of the flag.
    pub picture: bool,
}

/// The block of this build.
pub const LAST_IMPORTANT: Release = Release {
    version: "1.8.0",
    picture: true,
};

/// Whether the start after an update owes the window «Обновлено» — T-119-6: the version updated
/// from (`previous`, the version last seen) is not empty — not the first install, which has
/// «Привет» — and older than the block's, and the block is not newer than the build. Pure.
pub fn release_is_due(previous: &str, build: &str, block: &str) -> bool {
    !previous.is_empty()
        && crate::letters::version_is_newer(block, previous)
        && !crate::letters::version_is_newer(block, build)
}

/// The UI window's timer that waits for the quiet moment of «Обновлено» — once a second while a
/// window is due, gone the moment it is shown.
pub const QUIET_TIMER: usize = 31;
const QUIET_MS: u32 = 1000;

// 32 was the timer that took the hint of the flag away once the flag stood on the taskbar — gone with
// T-128-4 (208.267): the hint waits for «Понятно» or the ✕.

/// The seconds without a key or the mouse the window «Обновлено» waits for (T-119-6).
pub const QUIET_SECONDS: u32 = 5;

/// At the start of the program (the UI thread, the tray up, before the first tick of the letters,
/// which moves the version seen): the start after an update writes the day of it
/// (`[letters] updated_on`, T-119-7); if the release is important, the window is written as due
/// (`[letters] release_due`); a window due from before — the program stopped before its quiet moment
/// came — stays due; then the UI window waits for the quiet moment, once a second. With «Больше не
/// показывать окна обновлений» no window. Answers the version updated from, when this start is one.
pub fn plan_release_window(owner: HWND) -> Option<String> {
    use windows::Win32::UI::WindowsAndMessaging::SetTimer;

    let state = crate::letters::state_now();
    let build = crate::letters::version_string();
    let updated = crate::letters::was_updated(&state, &build);
    let previous = updated.then(|| state.last_seen_version.clone());

    if updated {
        let today = crate::letters::today();
        crate::letters::update_state(|letters| letters.updated_on = today);
    }

    if !state.release_window {
        return previous;
    }

    let mut owed = state.clone();
    let due = owe_release_window(&mut owed, &build);

    if owed.release_due != state.release_due || owed.last_seen_version != state.last_seen_version {
        crate::letters::update_state(move |letters| {
            letters.release_due = owed.release_due;
            letters.last_seen_version = owed.last_seen_version;
        });
    }

    if due {
        // SAFETY: the live UI window and an identifier of this module; replaced if it exists.
        let _ = unsafe { SetTimer(Some(owner), QUIET_TIMER, QUIET_MS, None) };
    }

    previous
}

/// ⭐ **Whether this start owes the window «Обновлено», and what that writes** — the pure body of
/// [`plan_release_window`]. A start after an important update writes the window as due **and moves
/// the version seen to this build at once**: until the stand of 2026-11-20 the version seen moved only
/// at the first tick of the letters, ninety seconds on, and a second start before it owed the window a
/// second time. A window due from before — the program stopped before its quiet moment — stays due.
pub fn owe_release_window(letters: &mut crate::settings::Letters, build: &str) -> bool {
    if !letters.release_window {
        return false;
    }

    if crate::letters::was_updated(letters, build)
        && release_is_due(&letters.last_seen_version, build, LAST_IMPORTANT.version)
    {
        letters.release_due = letters.last_seen_version.clone();
        letters.last_seen_version = build.to_owned();
        return true;
    }

    !letters.release_due.is_empty()
}

/// [`QUIET_TIMER`]: the window «Обновлено» comes when the moment is quiet — five seconds without a
/// key or the mouse, and Windows takes notifications (not «Не беспокоить», not a full-screen
/// program — `letters::moment_is_quiet_for`). Shown, it is no longer due — once, whatever comes of
/// it. Called from the timer's message: the clock of the quiet is that message's.
pub fn quiet_tick(owner: HWND, sound: bool) {
    use windows::Win32::UI::WindowsAndMessaging::KillTimer;

    let state = crate::letters::state_now();
    let stop = || {
        // SAFETY: the timer of the live UI window.
        let _ = unsafe { KillTimer(Some(owner), QUIET_TIMER) };
    };

    if state.release_due.is_empty() || !state.release_window {
        stop();
        return;
    }

    if is_shown() || !crate::letters::moment_is_quiet_for(QUIET_SECONDS) {
        return;
    }

    if show(release_content(&state.release_due), sound, release_ended) {
        crate::letters::update_state(|letters| letters.release_due.clear());
        stop();
    }
}

/// What the window «Обновлено» says — the block of the release in the language of the interface;
/// `previous` — the version updated from («Было Y»).
pub fn release_content(previous: &str) -> Content {
    release_content_in(crate::settings::ui_language(), previous)
}

/// A string of `language` with `{0}`, `{1}`… filled — `settings::format_text` in a language
/// named (the instrument of fitting goes over all of them).
fn filled(language: crate::settings::Language, id: u16, arguments: &[&str]) -> String {
    let mut filled = crate::settings::text_in(language, id);
    for (index, argument) in arguments.iter().enumerate() {
        filled = filled.replace(&format!("{{{index}}}"), argument);
    }
    filled
}

/// [`release_content`] in `language`.
pub fn release_content_in(language: crate::settings::Language, previous: &str) -> Content {
    use crate::settings;

    let text = |id| settings::text_in(language, id);
    let build = crate::letters::version_string();

    Content {
        about: text(settings::IDS_CORNER_UPDATE),
        title: filled(language, settings::IDS_RELEASE_TITLE, &[&build]),
        text: filled(language, settings::IDS_RELEASE_TEXT, &[previous]),
        note: None,
        link: Some((
            text(settings::IDS_RELEASE_CHANGES),
            crate::letters::links::changelog_url(language),
        )),
        // The main button is the passport's — on the right and wider (§10 (4)): «Как пользоваться»,
        // the action of the window; «Понятно» the second, as in the hint of the flag.
        // Z12 of AUDIT-180 (решение 208.209): the page «Как пользоваться: флаг раскладки», not the
        // page of the program.
        main: (
            text(settings::IDS_RELEASE_HOWTO),
            Action::Open(crate::letters::links::flag_url(language)),
        ),
        second: Some((text(settings::IDS_CORNER_OK), Action::Close)),
        third: None,
        picture: LAST_IMPORTANT.picture,
        check: Some(text(settings::IDS_RELEASE_NEVER)),
    }
}

/// The window «Обновлено» ended: the check box ticked turns the windows of updates off — the same
/// setting as the switch of «От автора» (T-119-10).
fn release_ended(end: End) {
    if end.checked {
        crate::letters::update_state(|letters| letters.release_window = false);
    }
}

// -----------------------------------------------------------------------------------------
// The window after an abnormal end — stage E125, task T-125-6 (решения 208.265 (2), 208.266)
// -----------------------------------------------------------------------------------------

/// The UI window's timer that waits for the quiet moment of the window after an abnormal end — once
/// a second while it is due, gone the moment it is shown. Beside the timers of the journal (50, 51).
pub const CRASH_TIMER: usize = 52;

thread_local! {
    /// The window the wizard opens on when «Написать автору…» of the window after an abnormal end
    /// is pressed — the UI window that showed it ([`crash_tick`]); the end of a window in the corner
    /// is told by a plain `fn`, which carries nothing.
    static CRASH_OWNER: std::cell::Cell<Option<HWND>> = const { std::cell::Cell::new(None) };
}

/// At the start of the program (the UI thread, the tray up): when the black box of the previous run
/// says it ended abnormally and the window was not shown within a day
/// ([`crate::diag::blackbox::Opened::show_window`]), the UI window waits for the quiet moment, once a
/// second — as «Обновлено» does ([`plan_release_window`]). A restart or shutdown of Windows is not
/// an abnormal end: `WM_ENDSESSION` closes the box as the program's own exit does.
pub fn plan_crash_window(owner: HWND) {
    use windows::Win32::UI::WindowsAndMessaging::SetTimer;

    if crash_window_is_due(crate::diag::blackbox::last_opened()) {
        // SAFETY: the live UI window and an identifier of this module; replaced if it exists.
        let _ = unsafe { SetTimer(Some(owner), CRASH_TIMER, QUIET_MS, None) };
    }
}

/// Whether the start that opened the box `opened` owes the window after an abnormal end — pure, for
/// the tests: only the box decides (an abnormal end, not shown within a day).
pub const fn crash_window_is_due(opened: crate::diag::blackbox::Opened) -> bool {
    opened.abnormal && opened.show_window
}

/// [`CRASH_TIMER`]: the window after an abnormal end comes when the moment is quiet — the quiet of
/// «Обновлено» ([`QUIET_SECONDS`], `letters::moment_is_quiet_for`) — and no other window stands in
/// the corner. Shown, the box writes that it was shown ([`crate::diag::blackbox::note_window_shown`]):
/// not again within a day, whatever comes of it.
pub fn crash_tick(owner: HWND, sound: bool) {
    use windows::Win32::UI::WindowsAndMessaging::KillTimer;

    let stop = || {
        // SAFETY: the timer of the live UI window.
        let _ = unsafe { KillTimer(Some(owner), CRASH_TIMER) };
    };

    if !crash_window_is_due(crate::diag::blackbox::last_opened()) {
        stop();
        return;
    }

    if is_shown() || !crate::letters::moment_is_quiet_for(QUIET_SECONDS) {
        return;
    }

    CRASH_OWNER.with(|slot| slot.set(Some(owner)));
    if show(crash_content(), sound, crash_ended) {
        if let Err(error) = crate::diag::blackbox::note_window_shown() {
            crate::diag::record_write_refused(&error);
        }
        stop();
    }
}

/// What the window after an abnormal end says, in the language of the interface.
pub fn crash_content() -> Content {
    crash_content_in(crate::settings::ui_language())
}

/// [`crash_content`] in `language` — the texts of section 2 of the TZ of E125 (208.266): «Написать
/// автору…» the main button, «Не сейчас» the second; no link, no picture, no check box.
pub fn crash_content_in(language: crate::settings::Language) -> Content {
    use crate::settings;

    let text = |id| settings::text_in(language, id);

    Content {
        about: text(settings::IDS_CORNER_CRASH),
        title: text(settings::IDS_CRASH_TITLE),
        text: text(settings::IDS_CRASH_TEXT),
        note: None,
        link: None,
        // The window closes, and `crash_ended` opens the wizard: its first card «Программа сделала
        // не то» is the one it opens on, and «Сведения о сбое» starts ticked.
        main: (text(settings::IDS_WRITE_TO_AUTHOR), Action::Close),
        second: Some((text(settings::IDS_CRASH_NOT_NOW), Action::Close)),
        third: None,
        picture: false,
        check: None,
    }
}

/// The window after an abnormal end ended: «Написать автору…» opens the wizard (FR-104) on the UI
/// window that showed it; «Не сейчас» and the ✕ only close it.
fn crash_ended(end: End) {
    if end.by == EndBy::Main
        && let Some(owner) = CRASH_OWNER.with(std::cell::Cell::get)
    {
        crate::letters::open_wizard(owner);
    }
}

// -----------------------------------------------------------------------------------------
// The hint of the tray icon — task T-119-5 (решения 208.88, 208.89 п. 6, 208.113, 208.141), the
// icon of the letters and «Как скрыть РУС/ENG» — task T-128-4 (решения 208.263, 208.267)
// -----------------------------------------------------------------------------------------

/// Which hint of the tray icon — T-128-4 (208.267): the Windows it stands on and whether the icon
/// stands on the taskbar already. **Only the letters have a hint since stage Э130** (решение 208.295):
/// the field of the icon it was about went with the hint of the flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HintOf {
    /// Windows 11 (its path of the settings, the page of the site for «Как скрыть РУС/ENG») or 10.
    pub eleven: bool,
    /// The icon stands on the taskbar already, not under ^.
    pub on_bar: bool,
}

/// ⭐ **What a choice of the tray icon does to the hint** — stage Э130, решение 208.295.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HintOnChoice {
    /// The hint comes up ([`show_icon_hint`]); a hint of an earlier choice still up gives way to it.
    Show,
    /// A hint of an earlier choice still up goes ([`withdraw_icon_hint`]); no new one comes.
    Withdraw,
}

/// ⭐ **The hint comes only with «Буквы»** — stage Э130, решение 208.295 (it changes 208.267 of
/// T-128-4). The owner's word: «в настройках когда переключается на флаг всплывающее окно
/// предлагающее отключить индикатор языка лишнее, оно актуально только для букв». «Флаг» brings none
/// and, like «Обычный», takes away the hint of «Буквы» chosen before it — it would say what is no
/// longer so. Pure.
pub fn hint_on_choice(icon: crate::settings::TrayIcon) -> HintOnChoice {
    if icon == crate::settings::TrayIcon::Letters {
        HintOnChoice::Show
    } else {
        HintOnChoice::Withdraw
    }
}

/// What the hint of the letters says under ^ — [`icon_hint_content`] on the Windows the program
/// stands on.
pub fn hint_content() -> Content {
    hint_content_for(
        crate::settings::ui_language(),
        crate::letters::report::windows_is_eleven(),
    )
}

/// [`hint_content`] in `language` with the path of Windows 11 — what the instruments of the shell
/// measure.
pub fn hint_content_in(language: crate::settings::Language) -> Content {
    hint_content_for(language, true)
}

/// The text of the hint under ^ by the Windows it stands on — Z11, Б3 of AUDIT-180 (решение
/// 208.209): Windows 11 keeps the switch of the icon in «Персонализация → Панель задач → Другие
/// значки области уведомлений», a section folded until it is expanded; Windows 10 — behind
/// «Выберите значки, отображаемые в панели задач» of the same page. The words of the letters
/// («значок с буквами», T-128-4); the flag's words went with its hint (Э130). Pure.
pub const fn hint_text_id(eleven: bool) -> u16 {
    if eleven {
        crate::settings::IDS_HINT_TEXT_LETTERS
    } else {
        crate::settings::IDS_HINT_TEXT_LETTERS_10
    }
}

/// [`hint_content`] in `language` on Windows 11 (`eleven`) or on Windows 10.
pub fn hint_content_for(language: crate::settings::Language, eleven: bool) -> Content {
    icon_hint_content(
        language,
        HintOf {
            eleven,
            on_bar: false,
        },
    )
}

/// ⭐ **What the hint of the tray icon says** — T-119-5, T-128-4 (решения 208.209, 208.267); since
/// stage Э130 (решение 208.295) the hint of the letters alone.
///
/// The icon under ^: its title, the text of the Windows it stands on, the line about the indicator of
/// Windows under it, and three buttons one under another — «Открыть Параметры Windows» opens the page
/// of the taskbar, «Как скрыть РУС/ENG» the place where the indicator is hidden ([`hide_address`]),
/// «Понятно». The icon on the taskbar already: no word about pinning it and no «Открыть Параметры
/// Windows» — the line about the indicator is the text, «Как скрыть РУС/ENG» the main button,
/// «Понятно» the second (208.267: the same strings, none new).
///
/// Both buttons that open an address **leave the hint up** (Z10 — the owner's word: «должна
/// дождаться пока я нажму понятно или пункт будет выставлен»); since 208.267 it does not go by itself
/// when the icon comes onto the taskbar either — «Как скрыть РУС/ENG» must not go before it is seen —
/// only «Понятно» and the ✕ close it. Not a word about dragging the icon — the drag did not move it
/// (208.113 п. 7).
pub fn icon_hint_content(language: crate::settings::Language, of: HintOf) -> Content {
    use crate::settings;

    let text = |id| settings::text_in(language, id);
    let hide = (
        text(settings::IDS_HINT_HIDE),
        Action::Show(hide_address(language, of.eleven)),
    );
    let (words, note, main, third) = if of.on_bar {
        (text(settings::IDS_HINT_INDICATOR), None, hide, None)
    } else {
        (
            text(hint_text_id(of.eleven)),
            Some(text(settings::IDS_HINT_INDICATOR)),
            (
                text(settings::IDS_HINT_OPEN),
                Action::Show(TASKBAR_SETTINGS),
            ),
            Some(hide),
        )
    };
    Content {
        about: text(settings::IDS_CORNER_LETTERS),
        title: text(settings::IDS_HINT_TITLE_LETTERS),
        text: words,
        note,
        link: None,
        main,
        second: Some((text(settings::IDS_CORNER_OK), Action::Close)),
        third,
        picture: false,
        check: None,
    }
}

/// The page of the taskbar in the settings of Windows.
pub const TASKBAR_SETTINGS: &str = "ms-settings:taskbar";

/// Where Windows 10 hides its indicator of the language — the classic page «Системные значки», the
/// switch «Индикатор ввода» on it, no step between (208.267, the stand of C7).
pub const WIN10_HIDE: &str = r"shell:::{05d7b0f4-2121-4eff-bf6b-ed3f69b894d9}\SystemIcons";

/// What «Как скрыть РУС/ENG» opens — 208.267: on Windows 10 the page of Windows itself
/// ([`WIN10_HIDE`]); Windows 11 has no page a step or two from the switch, so the instruction of the
/// site in the language of the program (`links::hide_indicator_url`). The program changes nothing in
/// the system: the person hides the indicator, or not (208.89 п. 10). Pure.
pub fn hide_address(language: crate::settings::Language, eleven: bool) -> &'static str {
    if eleven {
        crate::letters::links::hide_indicator_url(language)
    } else {
        WIN10_HIDE
    }
}

/// ⭐ **The letters were chosen** (T-128-4, 208.267; since Э130, 208.295, the letters alone —
/// [`hint_on_choice`]): the hint comes up at every such choice, whether the icon stands under ^ or on
/// the taskbar already (it says the one or the other); a hint of an earlier choice still up gives way
/// to it. Answers whether it came.
pub fn show_icon_hint(owner: HWND, icon_id: u32) -> bool {
    withdraw_icon_hint();
    let of = HintOf {
        eleven: crate::letters::report::windows_is_eleven(),
        on_bar: flag_on_the_bar(owner, icon_id),
    };
    show_as(
        icon_hint_content(crate::settings::ui_language(), of),
        false,
        |_| {},
        true,
    )
}

/// The choice «Обычный» or «Флаг» ([`hint_on_choice`], Э130) takes the hint of an earlier choice away —
/// it would say what is no longer so. Any other window in the corner stays.
pub fn withdraw_icon_hint() {
    let hint_up = SHOWN.with(|shown| shown.borrow().as_ref().is_some_and(|state| state.hint));
    if hint_up {
        withdraw();
    }
}

/// Whether the flag stands on the taskbar rather than under ^ (T-119-5). Windows 11: the person's
/// choice `HKCU\Control Panel\NotifyIconSettings\<id>\IsPromoted` of the key whose
/// `ExecutablePath` is this program. Windows 10, which has no such keys: the icon's rectangle is
/// not empty and not inside ^ (the `Button` of `TrayNotifyWnd`).
pub fn flag_on_the_bar(owner: HWND, icon_id: u32) -> bool {
    if let Some(promoted) = promoted_in_settings() {
        return promoted;
    }

    let Some(icon) = icon_rect(owner, icon_id) else {
        return false;
    };

    if icon.right <= icon.left || icon.bottom <= icon.top {
        return false;
    }

    chevron_rect_10().is_none_or(|chevron| {
        !(icon.left >= chevron.left
            && icon.right <= chevron.right
            && icon.top >= chevron.top
            && icon.bottom <= chevron.bottom)
    })
}

/// The rectangle of an icon of this program's window (`Shell_NotifyIconGetRect`).
fn icon_rect(owner: HWND, icon_id: u32) -> Option<RECT> {
    use windows::Win32::UI::Shell::{NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect};

    let icon = NOTIFYICONIDENTIFIER {
        cbSize: u32::try_from(size_of::<NOTIFYICONIDENTIFIER>()).unwrap_or(0),
        hWnd: owner,
        uID: icon_id,
        ..Default::default()
    };

    // SAFETY: a live local whose `cbSize` describes it; the answer is a value.
    unsafe { Shell_NotifyIconGetRect(&icon) }.ok()
}

/// Windows 10: the ^ of the tray — the `Button` child of `TrayNotifyWnd`.
fn chevron_rect_10() -> Option<RECT> {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW, GetWindowRect};
    use windows::core::w;

    // SAFETY: constant class names; null answers are checked.
    let taskbar = unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.ok()?;
    // SAFETY: as above.
    let notify = unsafe { FindWindowExW(Some(taskbar), None, w!("TrayNotifyWnd"), None) }.ok()?;
    // SAFETY: as above.
    let button = unsafe { FindWindowExW(Some(notify), None, w!("Button"), None) }.ok()?;
    let mut rect = RECT::default();

    // SAFETY: a window handle by value and a local rectangle.
    unsafe { GetWindowRect(button, &mut rect) }.ok()?;
    Some(rect)
}

/// ⭐ **`ExecutablePath` of `NotifyIconSettings` as a path of this machine** — defect 2 of the stand
/// (2026-11-20): Windows 11 writes the head of the path as a known folder,
/// `{6D809377-6AF0-444B-8957-A3773F02200E}\Lang_Switcher\LangSwitcher.exe` for Program Files, and the
/// path compared letter for letter found no key — the hint of the flag never came. The head is opened
/// by `SHGetKnownFolderPath`; a path without such a head is the path, and a folder the system does not
/// know leaves it as written (it then matches nothing).
pub fn executable_path_of(written: &str) -> String {
    let written = written.trim_end_matches('\0');

    let Some((id, tail)) = written
        .strip_prefix('{')
        .and_then(|rest| rest.split_once('}'))
    else {
        return written.to_owned();
    };

    let Ok(id) = windows::core::GUID::try_from(id) else {
        return written.to_owned();
    };

    known_folder(&id).map_or_else(|| written.to_owned(), |head| format!("{head}{tail}"))
}

/// A known folder of the shell, by its GUID — `None` for one the system does not know.
fn known_folder(id: &windows::core::GUID) -> Option<String> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};

    // SAFETY: `id` is a GUID of the caller's; no token means «this process's».
    let path = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok()?;

    // SAFETY: the call answered a NUL-terminated string it allocated; read once, freed once below.
    let text = unsafe { path.to_string() }.ok();

    // SAFETY: frees exactly the string the call allocated, once.
    unsafe { CoTaskMemFree(Some(path.0.cast())) };

    text
}

/// Windows 11: `IsPromoted` of this program's key under `HKCU\Control Panel\NotifyIconSettings`;
/// `None` when the keys are not there (Windows 10) or none is this program's.
fn promoted_in_settings() -> Option<bool> {
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegCloseKey,
        RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
    };
    use windows::core::{PCWSTR, PWSTR, w};

    let me = std::env::current_exe().ok()?;
    let me = me.to_string_lossy().to_lowercase();
    let mut key = HKEY::default();

    // SAFETY: a constant NUL-terminated name and a live local; the key is closed below.
    if unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Control Panel\\NotifyIconSettings"),
            None,
            KEY_READ,
            &mut key,
        )
    }
    .is_err()
    {
        return None;
    }

    let mut found = None;

    for index in 0..512u32 {
        let mut name = [0u16; 64];
        let mut length = u32::try_from(name.len()).unwrap_or(0);

        // SAFETY: the open key; a live local of `length` units.
        let status = unsafe {
            RegEnumKeyExW(
                key,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut length,
                None,
                None,
                None,
                None,
            )
        };

        if status.is_err() {
            break;
        }

        let sub: Vec<u16> = name[..usize::try_from(length).unwrap_or(0)]
            .iter()
            .copied()
            .chain(Some(0))
            .collect();
        let mut path = [0u16; 520];
        let mut bytes = u32::try_from(size_of_val(&path)).unwrap_or(0);

        // SAFETY: the open key, NUL-terminated names, a live buffer of `bytes` bytes the call does
        // not write past.
        let read = unsafe {
            RegGetValueW(
                key,
                PCWSTR(sub.as_ptr()),
                w!("ExecutablePath"),
                RRF_RT_REG_SZ,
                None,
                Some(path.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };

        if read.is_err() {
            continue;
        }

        let units = usize::try_from(bytes).unwrap_or(0) / 2;
        let text = String::from_utf16_lossy(&path[..units.min(path.len())]);

        if executable_path_of(&text).to_lowercase() != me {
            continue;
        }

        let mut promoted = 0u32;
        let mut size = u32::try_from(size_of::<u32>()).unwrap_or(4);

        // SAFETY: as above, a DWORD into a local of its size.
        let read = unsafe {
            RegGetValueW(
                key,
                PCWSTR(sub.as_ptr()),
                w!("IsPromoted"),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut promoted).cast()),
                Some(&mut size),
            )
        };

        found = Some(read.is_ok() && promoted == 1);
        break;
    }

    // SAFETY: closes exactly the key opened above, once.
    let _ = unsafe { RegCloseKey(key) };

    found
}

// -----------------------------------------------------------------------------------------
// The entry «Что нового в X…» — task T-119-7 (решения 208.93 п. 5, 208.94 п. 5)
// -----------------------------------------------------------------------------------------

/// The days the entry stands after an update.
pub const WHATS_NEW_DAYS: i64 = 7;

/// Whether the entry «Что нового в X…» stands in the menu today — a week from the day of the last
/// update, **any** update, important or not. Pure.
pub fn whats_new_stands(
    updated_on: Option<crate::letters::Date>,
    today: Option<crate::letters::Date>,
) -> bool {
    match (updated_on, today) {
        (Some(updated), Some(today)) => {
            today >= updated && today < updated.plus_days(WHATS_NEW_DAYS)
        }
        _ => false,
    }
}

/// The entry was chosen: the window «Обновлено» once more if it has not been seen — it was due and
/// its quiet moment has not come — else the page of the changes on the site.
pub fn whats_new() {
    let state = crate::letters::state_now();

    if !state.release_due.is_empty()
        && !is_shown()
        && show(release_content(&state.release_due), false, release_ended)
    {
        crate::letters::update_state(|letters| letters.release_due.clear());
        return;
    }

    let _ = crate::settings::open_in_the_shell(crate::letters::links::changelog_url(
        crate::settings::ui_language(),
    ));
}
