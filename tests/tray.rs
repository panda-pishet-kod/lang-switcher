//! Integration tests for the `tray` module, task T-01-4.
//!
//! The menu is inspected in two halves since task T-11-10 put its entries on
//! `MF_OWNERDRAW`. What Windows still knows is read back out of Windows with
//! `GetMenuItemCount`, `GetMenuState`, `GetMenuItemID` and `GetMenuItemInfoW`, exactly as
//! an outside observer would: the entry count, the rules, the owner-draw flag, the check
//! mark, and the `itemData` that SEC-05 requires to be a command number and never a
//! pointer. The labels are the half Windows no longer holds — an owner-drawn entry has no
//! string inside the menu — so they are read from the builder's own record,
//! [`Menu::items`], which is the very structure the drawing paints from. Both halves are
//! compared against literals written out here rather than against the crate's own
//! constants: a test that imported `tray::LABEL_EXIT` and then asserted that the menu
//! contains `tray::LABEL_EXIT` would pass whatever the label said.
//!
//! **No tray of this file goes to the shell but on purpose** (208.236 п. 6). [`TestWindow`]
//! keeps the thread of its test out of it ([`tray::keep_this_thread_out_of_the_shell`]): every
//! `Shell_NotifyIconW` of the tray answers success inside the process, so the counts and the
//! flags of `Tray` read as with the shell up, and nothing is added to the notification area —
//! where each folder of a target and each hash of a test image used to leave a row of its own
//! (208.226). The three tests about the shell itself go to the real one and are `#[ignore]`d,
//! for the step `--ignored`; [`the_trays_of_these_tests_never_reach_the_shell`] and
//! [`the_build_that_ships_always_goes_to_the_shell`] guard the two sides of the arrangement.
//! Nothing here writes into the real `%APPDATA%\Lang_Switcher`: every tray is installed
//! with [`Tray::install_at`] pointing at a directory under `%TEMP%` that removes itself.

use std::cell::{Cell, RefCell};
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use lang_switcher::buffer::{self, Recorder, Stroke};
use lang_switcher::diag;
use lang_switcher::hook::{self, Edge, KeyEvent};
use lang_switcher::settings::{self, CONFIG_FILE_NAME, DialogSession, Language, TrayIcon};
// Task T-14-3: the drawing library the menu paints with moved out of `settings` into its
// owner, `theme` (§6.2) — the whole point being that the tray no longer goes to the
// configuration module for pixels.
use lang_switcher::theme::{self, ThemeSetting};
use lang_switcher::tray::{self, Attachment, Menu, MenuEntry, Pending, Reaction, Tray};
use lang_switcher::watchdog::{self, WM_APP_WIPE};

use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, FreeLibrary, HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT,
    WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, DIB_RGB_COLORS, DeleteObject, GetDC,
    GetDIBits, GetMonitorInfoW, LOGFONTW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    ReleaseDC,
};
use windows::Win32::System::LibraryLoader::{
    FindResourceW, GetModuleHandleW, LOAD_LIBRARY_AS_DATAFILE, LoadLibraryExW, LoadResource,
    LockResource, SizeofResource,
};

use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyIcon, DestroyWindow, GetIconInfo, GetSystemMetrics, HICON, ICONINFO,
    IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, NONCLIENTMETRICSW, RT_GROUP_ICON, RT_VERSION,
    SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, SPI_GETNONCLIENTMETRICS,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW, WM_APP, WM_CONTEXTMENU,
    WM_ENDSESSION, WM_QUERYENDSESSION, WM_SETTINGCHANGE, WM_THEMECHANGED, WS_EX_TOOLWINDOW,
    WS_POPUP,
};
use windows::core::{Error as WinError, PCWSTR, w};

// ---------------------------------------------------------------------------------------
// FR-91, read back from Windows
// ---------------------------------------------------------------------------------------

/// The third argument of [`Menu::build`] in the ordinary state of the program — task T-13-9.
///
/// `hook::fail_safe()`, which is what the product hands in from `tray::show_menu`.
/// It is false in every test but the ones that are about FR-99, and it is a name rather than a
/// bare `false` so that a reader of any of the menu tests below can see which of the three
/// booleans is which.
const NOT_FAIL_SAFE: bool = false;

/// The same argument in the state FR-99 leaves behind — the fourth consecutive panic inside
/// the hook callback has disarmed buffering and the flag is up for the rest of the process.
const FAIL_SAFE: bool = true;

/// The fourth argument of [`Menu::build`] in the ordinary state of the program — task T-13-14.
///
/// `settings::dialog_is_open()`, which is what the product hands in from `tray::show_menu`.
/// False in every test but the ones about the modal dialog of FR-92, and a name rather than a
/// bare `false` for the same reason its neighbour above is one — four booleans in a row is
/// three too many to tell apart by position.
const NO_DIALOG: bool = false;

/// The fifth argument of [`Menu::build`] in the ordinary state of the program — task T-43-4.
///
/// `settings::about_is_open()`, which the product hands in from `tray::show_menu` beside the
/// fourth. False in every test but the ones about the «О программе» window of FR-92а, and a
/// name for the reason its neighbours are names — five booleans in a row are unreadable by
/// position.
const NO_ABOUT: bool = false;

/// The same argument while an «О программе» window is on the screen.
const ABOUT_UP: bool = true;

/// The sixth argument of [`Menu::build`] in the ordinary state of the program — task Т-32-4,
/// FR-101 (the fifth until task T-43-4 put `about_open` in front of it).
///
/// What the letters of the author have to say in the menu, which for a program with no feed
/// read behind it is nothing at all: no unread news and no newer version. The menu then has
/// exactly the [`MENU_ENTRY_COUNT`] entries of FR-91, and the tests below are about those.
const NOTHING_PENDING: Pending = Pending {
    whats_new: None,
    unread: false,
    update: None,
};

/// The same argument while the modal settings dialog of FR-92 is on the screen.
const DIALOG_UP: bool = true;

/// The menu of FR-91 as its block prints, top to bottom. `None` is one of the two rules.
///
/// Written out here on purpose. These seven lines are the requirement; the module's own
/// resources are the implementation, and a test must not check one against itself.
const FR_91: [Option<&str>; 9] = [
    Some("Приостановить"),
    None,
    Some("Раскладки…"),
    Some("Настройки…"),
    Some("Запускать при входе в систему"),
    None,
    // FR-91's addition, task Т-32-4, решение 101 п. 9 — the permanent entry stands **above**
    // «О программе», which is where the accepted mock-up puts it.
    Some("Написать автору…"),
    Some("О программе"),
    Some("Выход"),
];

/// The same seven lines with the program suspended — the first line of FR-91 is a pair and
/// this is its other word.
const FR_91_SUSPENDED: [Option<&str>; 9] = [
    Some("Возобновить"),
    None,
    Some("Раскладки…"),
    Some("Настройки…"),
    Some("Запускать при входе в систему"),
    None,
    Some("Написать автору…"),
    Some("О программе"),
    Some("Выход"),
];

/// The same seven lines with processing switched off after the panics of FR-99 — task T-34-5,
/// finding Н84: the first line is greyed and says why, and nothing else moves.
const FR_91_DISARMED: [Option<&str>; 9] = [
    Some("Возобновить — нужен перезапуск"),
    None,
    Some("Раскладки…"),
    Some("Настройки…"),
    Some("Запускать при входе в систему"),
    None,
    Some("Написать автору…"),
    Some("О программе"),
    Some("Выход"),
];

/// The same seven lines in the other locale of FR-94 — task T-08-2.
///
/// ⚠ The **composition** is identical and only the words move: five commands and the same two
/// rules in the same places. A translation that quietly dropped or added an entry would be a
/// different menu, and FR-91 fixes the menu.
const FR_91_ENGLISH: [Option<&str>; 9] = [
    Some("Suspend"),
    None,
    Some("Layouts…"),
    Some("Settings…"),
    Some("Start when I sign in"),
    None,
    Some("Write to the author…"),
    Some("About"),
    Some("Exit"),
];

/// Serialises the tests that publish an interface locale — it is process-wide, and the tests of
/// one binary run on parallel threads.
///
/// ⚠ **Since task Т-31-1 the family is larger than it looks.** «Применить» now publishes the
/// locale too ([`tray::adopt_ui_language`]), so every test that calls `tray::apply_settings_via`
/// belongs here as well — including the four of task T-13-24, whose configurations carry
/// `language = "en"` and would otherwise move the locale under a neighbour reading a menu.
static LOCALE: Mutex<()> = Mutex::new(());

/// Takes the turn of [`LOCALE`], ignoring poisoning — the same medicine, and for the same
/// reason, as [`toggle_turn`] below.
///
/// Separate from [`product_strings`] because the two askings differ: a test reading labels
/// needs the string tables of the built binary *and* a published locale, while a test that
/// merely applies a configuration needs only not to collide with it.
fn locale_turn() -> MutexGuard<'static, ()> {
    LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Serialises every test that moves the state through [`Tray::toggle_state`] — task **Т-13-7**.
///
/// ⚠ **Since that task the method has a process-wide side effect**: suspending the program asks
/// the input thread for the wipe of row 9 of the FR-10 table, and the ask is counted in
/// `watchdog::counters().wipe_requests`. `the_pause_from_the_tray_asks_for_the_wipe_of_row_nine`
/// reads that counter as a delta, and the tests of one binary run on parallel threads — so a
/// neighbour toggling at the same moment would be adding to the number this one is measuring.
/// The same medicine `LOCALE` above already is, for the same disease.
///
/// Held by every test that calls `toggle_state`, whether or not it cares about the counter: a
/// lock only one side takes is not a lock.
///
/// ⭐ **And by every test that applies a configuration — debt Э92-Б-1, stage Э96.**
/// `tray::apply_settings_via` ends in `app::publish_configuration`, which hands `general.enabled`
/// to `hook::set_active` — process-wide, and **disarmed until the first publication** of a test
/// process (`hook::DEFAULT_ACTIVE` is `false`). So the first «Применить» of the binary flips
/// `hook::is_active` from `false` to `true` once, and
/// `a_forged_fail_safe_message_leaves_no_configuration_behind`, which reads the flag before and
/// after its own work, went red whenever that flip fell between its two readings: 1 run of 7 in
/// a battery of Э92, 2 of 3 000 direct runs under contention here — and 100 of 100 with the window
/// between the readings widened to 40 ms, 0 of 100 once the six tests that publish took this turn
/// (`scratchpad-E96\race-tray-probe-widened-*.log`). Taken **after** `LOCALE`, like every pair in
/// this file.
static TOGGLE: Mutex<()> = Mutex::new(());

/// Takes the turn of [`TOGGLE`], ignoring poisoning: a panic in one test must fail that test and
/// not turn its neighbour into a second failure with an unrelated message.
fn toggle_turn() -> MutexGuard<'static, ()> {
    TOGGLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The mapping [`product_strings`] hands out, loaded once and never unmapped.
static SHARED_IMAGE: OnceLock<usize> = OnceLock::new();

/// Points `settings` at the string tables of the built binary and publishes `language`.
///
/// ⚠ Without the redirection every label would come back empty: `embed-resource` links `app.rc`
/// into the **binary** targets of the crate, so this test executable has no resource section of
/// its own — section 4.4 of STATE.md, the same barrier the icons above are loaded around. What
/// the menu is checked against is therefore the table that ships.
fn product_strings(language: settings::Language) -> MutexGuard<'static, ()> {
    let guard = locale_turn();

    let raw = *SHARED_IMAGE.get_or_init(|| ProductImage::load().0 as usize);

    settings::set_resource_module(HMODULE(std::ptr::without_provenance_mut(raw)));
    settings::set_ui_language(language);

    guard
}

/// The menu of FR-91 entry for entry: which lines are rules, and the labels of the commands, in
/// order, against the literals of the block. Read out of the menu's own record of its lines —
/// the record the menu of the shell is described from.
fn assert_menu_is(menu: &Menu, block: &[Option<&str>; 9]) {
    assert_eq!(
        block.len(),
        usize::try_from(tray::MENU_ENTRY_COUNT).expect("the count fits in a usize"),
        "FR-91 lists six commands and two rules, which is eight entries — «Написать автору…» \
         arrived with task Т-32-4"
    );
    assert_eq!(
        item_count(menu),
        tray::MENU_ENTRY_COUNT,
        "and the menu holds exactly those eight"
    );

    for (position, expected) in block.iter().enumerate() {
        let entry = &menu.entries()[position];

        println!("{position}: {entry:?}");

        match (expected, entry) {
            (Some(text), MenuEntry::Item(item)) => assert_eq!(
                item.label, *text,
                "entry {position} of FR-91 reads differently"
            ),
            (None, MenuEntry::Rule) => {}
            (Some(_), MenuEntry::Rule) => panic!("entry {position} of FR-91 is a command"),
            (None, MenuEntry::Item(_)) => panic!("entry {position} of FR-91 is a rule"),
        }
    }

    let commands: Vec<u32> = menu.items().iter().map(|item| item.command).collect();
    let in_entries: Vec<u32> = menu
        .entries()
        .iter()
        .filter_map(|entry| match entry {
            MenuEntry::Item(item) => Some(item.command),
            MenuEntry::Rule => None,
        })
        .collect();
    assert_eq!(
        commands, in_entries,
        "the commands and the lines of the menu are one record"
    );
}

#[test]
fn the_menu_is_the_block_of_fr_91_entry_for_entry() {
    let _locale = product_strings(settings::Language::Ru);
    let menu = Menu::build(
        true,
        true,
        NOT_FAIL_SAFE,
        NO_DIALOG,
        NO_ABOUT,
        &NOTHING_PENDING,
    );

    assert_menu_is(&menu, &FR_91);
}

#[test]
fn the_menu_of_fr_91_is_the_same_menu_in_english() {
    // **Criterion 12 of T-08-2.** FR-94 translates the labels; FR-91 fixes what the menu
    // *is*, and the second must survive the first — same seven entries, same two rules,
    // same places.
    let _locale = product_strings(settings::Language::En);
    let menu = Menu::build(
        true,
        true,
        NOT_FAIL_SAFE,
        NO_DIALOG,
        NO_ABOUT,
        &NOTHING_PENDING,
    );

    assert_menu_is(&menu, &FR_91_ENGLISH);

    // The suspended state moves the same entry in this locale as in the other one.
    let suspended = Menu::build(
        false,
        true,
        NOT_FAIL_SAFE,
        NO_DIALOG,
        NO_ABOUT,
        &NOTHING_PENDING,
    );
    assert_eq!(suspended.items()[0].label, "Resume");

    settings::set_ui_language(settings::Language::Ru);
}

#[test]
fn the_first_entry_follows_the_state() {
    let _locale = product_strings(settings::Language::Ru);
    let active = Menu::build(
        true,
        true,
        NOT_FAIL_SAFE,
        NO_DIALOG,
        NO_ABOUT,
        &NOTHING_PENDING,
    );
    let suspended = Menu::build(
        false,
        true,
        NOT_FAIL_SAFE,
        NO_DIALOG,
        NO_ABOUT,
        &NOTHING_PENDING,
    );

    assert_eq!(active.items()[0].label, "Приостановить");
    assert_eq!(suspended.items()[0].label, "Возобновить");

    // Only the first entry moves. Everything below it — labels, commands and check marks
    // alike — is the same menu.
    assert_eq!(
        active.items()[1..],
        suspended.items()[1..],
        "no entry below the first may depend on the state"
    );

    // And the suspended menu is the block of FR-91 word for word — the canon the disarmed
    // menu of task T-34-5 departs from in exactly one label.
    assert_menu_is(&suspended, &FR_91_SUSPENDED);
}

/// **Task T-34-5, finding Н84 — the red «before».** With processing switched off after the
/// panics of FR-99 the first entry is greyed (`resume_is_refused`) and, until this task, said
/// «Возобновить» exactly like the entry that works — a grey word with no reason. The tray has
/// no tooltips (measured for the stage: not one `TTM_` in `src\tray.rs`), so the label is the
/// only carrier of the reason, and it has to differ while still reading as «Возобновить».
#[test]
fn the_greyed_resume_entry_says_why_it_is_grey() {
    let _locale = product_strings(settings::Language::Ru);

    let plain = Menu::build(
        false,
        true,
        NOT_FAIL_SAFE,
        NO_DIALOG,
        NO_ABOUT,
        &NOTHING_PENDING,
    );
    let refused = Menu::build(
        false,
        true,
        FAIL_SAFE,
        NO_DIALOG,
        NO_ABOUT,
        &NOTHING_PENDING,
    );

    let plain_label = &plain.items()[0].label;
    let refused_label = &refused.items()[0].label;
    println!("available: «{plain_label}», greyed: «{refused_label}»");

    assert_ne!(
        refused_label, plain_label,
        "the greyed entry must say why it is grey"
    );
    assert!(
        refused_label.starts_with("Возобновить"),
        "it still has to read as «Возобновить»: «{refused_label}»"
    );
    assert_eq!(
        plain.items()[1..],
        refused.items()[1..],
        "no entry below the first may depend on fail-safe"
    );
}

// ---------------------------------------------------------------------------------------
// Task T-13-9, point (б) — FR-99 refuses the resumption of FR-90
//
// The audit of 2026-08-24 found `FAIL_SAFE` raised once and reset nowhere, so a user who
// chose «Возобновить» after the fail-safe got `enabled = true`, the "активна" icon and
// `set_active(true)` over processing that was dead until the process restarted — against the
// signalling FR-99 names («сигнализирует состояние иконкой в трее») and the two
// distinguishable states of FR-90.
//
// ⚠ **What these tests can and cannot reach.** `hook::fail_safe()` has exactly one writer in
// the program — the fourth consecutive panic inside the hook callback, which only the system
// can call — so no test binary can raise it. That is why the rule is
// `tray::resume_is_refused(enabled, fail_safe)`, a function of its two arguments in the shape
// `hook::classify` already has and for the reason that module states: every row of it is
// reachable from here. The menu is measured the same way, with the flag handed in.
// ---------------------------------------------------------------------------------------

/// **The rule itself, all four rows.** One direction and one state, and nothing else.
#[test]
fn the_resumption_is_refused_in_exactly_one_of_the_four_states() {
    for (enabled, fail_safe, expected) in [
        // The ordinary program, armed or suspended: both directions are the user's.
        (true, NOT_FAIL_SAFE, false),
        (false, NOT_FAIL_SAFE, false),
        // FR-99 has disarmed the program and it is still showing "активна" — the transition
        // itself is a `toggle_state`, sent after the flag is already up, and refusing it
        // would leave the icon lying from the other side.
        (true, FAIL_SAFE, false),
        // The state the audit is about: disarmed, the icon honest, and the resumption asked
        // for. This is the one that is refused.
        (false, FAIL_SAFE, true),
    ] {
        let refused = tray::resume_is_refused(enabled, fail_safe);

        println!("enabled={enabled} fail_safe={fail_safe} -> refused={refused}");

        assert_eq!(
            refused, expected,
            "resume_is_refused({enabled}, {fail_safe})"
        );
    }
}

/// **The refusal has a name of its own in the journal, and it is not `UNLISTED`.**
///
/// `Operation::from_name` is a *narrowing*: a name that is not a row of the closed table of
/// `src\diag.rs` becomes `Operation::UNLISTED` and the text is dropped on the floor. That is
/// what keeps a caller from putting anything of the user's into the ring — and it is also why a
/// row that was never added would leave this event nameless and indistinguishable from every
/// other unlisted one. So the round trip is asserted here rather than taken on trust.
///
/// SEC-01, SEC-07: what is asserted is that the row exists and which group it belongs to. The
/// name itself carries no value of any kind — not the state of the configuration, not the count
/// of panics, nothing typed — and there is no field beside it that could.
#[test]
fn the_refused_resumption_has_a_row_of_its_own_in_the_vocabulary_of_diag() {
    let operation = diag::Operation::from_name("resume refused in fail-safe");

    println!(
        "«resume refused in fail-safe» -> name={:?} kind={:?} ({})",
        operation.name(),
        operation.kind(),
        operation.kind().name()
    );

    assert_ne!(
        operation,
        diag::Operation::UNLISTED,
        "the row of task T-13-9 is missing from `src\\diag.rs`: the event would reach the ring \
         nameless and keep none of its text"
    );
    assert_eq!(
        operation.name(),
        "resume refused in fail-safe",
        "and it maps back to its own row rather than to somebody else's"
    );
    assert_eq!(
        operation.kind(),
        diag::Kind::Tray,
        "the icon and the menu of FR-90 and FR-91 are the tray's"
    );

    // The unlisted answer is what this would be without the row — kept beside it so that the
    // assertion above cannot quietly become vacuous.
    let absent = diag::Operation::from_name("resume refused in fail-safe (not a row)");

    println!("a name that is not a row -> {:?}", absent.name());

    assert_eq!(absent, diag::Operation::UNLISTED);
    assert_eq!(absent.name(), "(unlisted)");
}

/// **The rule is where `general.enabled` moves, and it is the first thing there.**
///
/// Swept over the source, and for the reason two other tests of this suite already sweep it
/// (`the_ink_of_a_menu_entry_does_not_depend_on_the_cursor` here, and
/// `the_capslock_seed_is_outside_the_callback` in `tests\hook.rs`): the live path cannot be
/// entered from a test binary. `Tray::toggle_state` consults `hook::fail_safe()`, whose one
/// writer is the fourth consecutive panic inside a callback the system alone calls, so the
/// refusing branch cannot be *run* from here however the tray is driven. What can be checked
/// is that the guard is in the one method that writes the field, that it stands before the
/// write rather than after it, and that it is the shared rule and not a second copy of it.
#[test]
fn the_guard_of_fr99_stands_at_the_top_of_the_method_that_moves_the_state() {
    let source = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("tray.rs"),
    )
    .expect("src\\tray.rs must be readable")
    // The canonical checkout of this repository is CRLF (`.gitattributes`: `eol=crlf`), so a
    // needle written with `\n` has to be matched against a text that holds `\n`. The reason is
    // written out at `the_capslock_seed_is_outside_the_callback` in `tests\hook.rs`, which was
    // red on every fresh worktree until task T-13-9 for exactly this.
    .replace("\r\n", "\n");

    let at = source
        .find("pub fn toggle_state(&mut self) {")
        .expect("Tray::toggle_state must be in this file");
    let body = &source[at..];
    let end = body
        .find("\n    }")
        .expect("a method closes with its brace");
    let body = &body[..end];

    println!("--- Tray::toggle_state ---\n{body}");

    let guard = body
        .find("resume_is_refused")
        .expect("toggle_state must consult the rule of task T-13-9");
    let write = body
        .find("self.config.general.enabled =")
        .expect("toggle_state must be the place `general.enabled` moves");

    assert!(
        guard < write,
        "the refusal must come before the change, not after it"
    );
    assert!(
        body.contains("crate::hook::fail_safe()"),
        "and it must be asked of the flag FR-99 raises, not of anything the caller passes"
    );

    // One rule, one definition. `Menu::build` reads the same function; a second copy of the
    // condition is how two answers to the same question start to differ.
    let definitions = source.matches("pub fn resume_is_refused(").count();

    assert_eq!(definitions, 1, "the rule is defined exactly once");

    // The refusal is not a silence: one event goes into the ring, inside the refusing branch
    // and therefore before the `return`, and it is the row the test above proves exists.
    let event = body
        .find("diag::record(")
        .expect("the refusal must leave an event in the journal");
    let name = body
        .find("RESUME_REFUSED_IN_FAIL_SAFE")
        .expect("and it must be the named row, not a string built here");

    assert!(
        guard < event && event < write,
        "the event belongs inside the refusing branch — after the rule and before the change \
         the branch never reaches"
    );
    assert!(
        event < name,
        "the name is the argument of that call and not a mention somewhere else"
    );

    // The literal behind that name is the one `src\diag.rs` carries, written out here so that
    // the two cannot drift apart without this failing.
    assert!(
        source
            .contains("const RESUME_REFUSED_IN_FAIL_SAFE: &str = \"resume refused in fail-safe\";"),
        "the journal name of the refusal must be the row of the closed table"
    );

    // SEC-01, SEC-07: the event carries no code of its own. `OsCode` has no constructor that
    // takes a number, and this is an event of the program rather than a failed Win32 call.
    assert!(
        body.contains("diag::OsCode::NONE"),
        "the refusal reports no error code"
    );
}

/// **Criterion 7 of task T-13-9.** With the flag up, «Возобновить» is in the menu, greyed, and
/// cannot be chosen — so the icon cannot go back to "активна" through the menu at all.
///
/// `MF_DISABLED` is the half that decides: `TrackPopupMenuEx` answers zero for a disabled
/// entry instead of returning `CMD_TOGGLE`, so `dispatch_command` never runs and
/// `Tray::toggle_state` — which refuses the same move a second time — is never even reached.
/// `MF_GRAYED` is the half the user sees, and the drawing of FR-92а pairs it with the
/// palette's `text_muted`.
#[test]
fn a_disarmed_program_greys_the_resumption_and_cannot_be_asked_for_it() {
    let _locale = product_strings(settings::Language::Ru);
    let menu = Menu::build(
        false,
        true,
        FAIL_SAFE,
        NO_DIALOG,
        NO_ABOUT,
        &NOTHING_PENDING,
    );

    println!(
        "entry 0: label={:?} enabled={} grayed={} disabled={}",
        menu.items()[0].label,
        menu.items()[0].enabled,
        is_grayed(&menu, 0),
        is_disabled(&menu, 0)
    );

    // Task T-34-5, finding Н84: the greyed entry still reads as «Возобновить» and, since that
    // task, says why it is grey — the tray has no tooltips, so the label carries the reason.
    assert!(
        menu.items()[0].label.starts_with("Возобновить"),
        "the entry stays in the menu and stays readable — a line that vanished would say \
         nothing at all: {:?}",
        menu.items()[0].label
    );
    assert_eq!(
        menu.items()[0].label,
        "Возобновить — нужен перезапуск",
        "and it says why it is grey (task T-34-5)"
    );
    assert!(is_grayed(&menu, 0), "and it is drawn unavailable");
    assert!(
        is_disabled(&menu, 0),
        "and `TrackPopupMenuEx` can never return CMD_TOGGLE for it"
    );
    assert!(
        !menu.items()[0].enabled,
        "the builder's own record, which is what the drawing picks its ink by"
    );

    // Nothing below the first entry moves: FR-99 takes away the resumption and not the
    // settings, the autostart, the about box or the way out.
    for position in [2u32, 3, 5, 6] {
        assert!(
            !is_grayed(&menu, position) && !is_disabled(&menu, position),
            "entry {position} of FR-91 must stay available"
        );
    }

    for item in &menu.items()[1..] {
        assert!(item.enabled, "{:?} must stay available", item.label);
    }

    // And the block of FR-91 is still the block of FR-91 — seven entries, five commands, two
    // rules, the same words but the first, which says why it is grey (task T-34-5). Greying is
    // not a second menu.
    assert_menu_is(&menu, &FR_91_DISARMED);
}

/// The other two states leave the first entry exactly as it was before this task.
#[test]
fn nothing_is_greyed_while_fr99_is_not_holding_and_nothing_when_it_suspends() {
    let _locale = product_strings(settings::Language::Ru);

    // The ordinary suspended program: «Возобновить» is the user's to choose.
    let ordinary = Menu::build(
        false,
        true,
        NOT_FAIL_SAFE,
        NO_DIALOG,
        NO_ABOUT,
        &NOTHING_PENDING,
    );

    assert_eq!(ordinary.items()[0].label, "Возобновить");
    assert!(ordinary.items()[0].enabled);
    assert!(!is_grayed(&ordinary, 0));
    assert!(!is_disabled(&ordinary, 0));

    // FR-99 has just disarmed an armed program. The move it is about to make is the
    // suspension, and that one must stay available or the icon never becomes honest.
    let suspending = Menu::build(true, true, FAIL_SAFE, NO_DIALOG, NO_ABOUT, &NOTHING_PENDING);

    assert_eq!(suspending.items()[0].label, "Приостановить");
    assert!(suspending.items()[0].enabled);
    assert!(!is_grayed(&suspending, 0));
    assert!(!is_disabled(&suspending, 0));
}

// ---------------------------------------------------------------------------------------
// Task T-13-14 — the tray against the open dialog
//
// The audit of 2026-08-24 found the menu of FR-91 fully alive while the modal dialog of
// FR-92 is on the screen: `settings::show_dialog` guards only against a second copy of the
// window, so «Приостановить» and «Запускать при входе в систему» went on editing the live
// configuration while the dialog was editing a copy of it — and «Применить» put the copy
// back whole, silently undoing them. Section 6.3 gives the configuration one owner.
//
// The answer has two halves and both are measured here: `Menu::build` greys the two entries
// (read back out of Windows with `GetMenuState`, not out of the builder's record), and
// `tray::dispatch_command` refuses the two commands (measured by the value in memory and by
// the bytes in the folder, not by an intention read out of the source).
//
// ⚠ **The `%APPDATA%` rule of this file holds here too, and one more beside it.** Every tray
// below is attached with `tray::attach_at` on a `TestDir` under `%TEMP%`. And **no test here
// ever dispatches `CMD_AUTOSTART` with the gate down**: that command reaches
// `settings::set_autostart`, which writes — or deletes — the real
// `HKCU\…\CurrentVersion\Run` value of whoever is running the tests (FR-93). The refused
// direction is safe by construction, because the whole point is that nothing happens; the
// allowed direction is checked on the entry and on the rule, never by firing it.
// ---------------------------------------------------------------------------------------

/// The menu positions of the two entries the open dialog takes away because they edit the
/// configuration — the FR-91 block read top to bottom, rules included: «Приостановить»,
/// «Запускать при входе в систему».
const LOCKED_POSITIONS: [u32; 2] = [0, 4];

/// The two **doors** — «Настройки…» and «О программе» — which either modal window takes away
/// since task T-43-4 (finding С21): a modal window opened over another is the finding.
const DOOR_POSITIONS: [u32; 2] = [3, 7];

/// The entries no window takes away: «Раскладки…» (T-128-5), «Написать автору…» and «Выход».
///
/// ⚠ Until task T-43-4 this constant read `[2, 5, 6]` and its comment «Настройки…», «О
/// программе», «Выход» — a comment left behind by task Т-32-4, which put «Написать автору…» at
/// position 5 and pushed «Выход» to 7, where nothing looked at it.
const LIVE_POSITIONS: [u32; 3] = [2, 6, 8];

/// **Criterion 6 of task T-13-14 — the view**, widened by task T-43-4. Built with the dialog up,
/// the menu carries `MF_GRAYED` on the two entries that edit the configuration and on the two
/// doors, and on no other.
///
/// Read with `GetMenuState`, which is what Windows itself holds and what accessibility reads,
/// rather than trusting the code that built the menu. The builder's own record is checked
/// beside it and not instead of it: the drawing of task T-11-10 picks its ink by that field,
/// so a greyed entry that the record called available would come up in the wrong colour.
#[test]
fn an_open_dialog_greys_the_two_entries_that_edit_the_configuration() {
    let _locale = product_strings(settings::Language::Ru);
    let menu = Menu::build(
        true,
        true,
        NOT_FAIL_SAFE,
        DIALOG_UP,
        NO_ABOUT,
        &NOTHING_PENDING,
    );

    for position in LOCKED_POSITIONS {
        println!(
            "entry {position}: grayed={} disabled={}",
            is_grayed(&menu, position),
            is_disabled(&menu, position)
        );

        assert!(
            is_grayed(&menu, position),
            "entry {position} of FR-91 edits the configuration and must be drawn unavailable \
             while the dialog of FR-92 is editing it too"
        );
        assert!(
            is_disabled(&menu, position),
            "and `TrackPopupMenuEx` must never return its command"
        );
    }

    for position in DOOR_POSITIONS {
        println!(
            "door {position}: grayed={} disabled={}",
            is_grayed(&menu, position),
            is_disabled(&menu, position)
        );

        assert!(
            is_grayed(&menu, position) && is_disabled(&menu, position),
            "entry {position} of FR-91 opens a modal window of its own, and one modal window \
             over another is finding С21 — task T-43-4"
        );
    }

    for position in LIVE_POSITIONS {
        println!(
            "entry {position}: grayed={} disabled={}",
            is_grayed(&menu, position),
            is_disabled(&menu, position)
        );

        assert!(
            !is_grayed(&menu, position) && !is_disabled(&menu, position),
            "entry {position} of FR-91 changes no configuration and opens no modal window, so it \
             must stay available — a program that could not be closed while a window is up \
             would be worse than the finding"
        );
    }

    // The builder's record, which is what the drawing picks its ink by. The seven commands in
    // menu order: toggle, layouts (T-128-5, opens no window of the program), settings, autostart,
    // write, about, exit — «Написать автору…» arrived
    // with task Т-32-4 and changes no configuration, so it stays available like «Выход».
    let record: Vec<bool> = menu.items().iter().map(|item| item.enabled).collect();

    println!("builder's record of availability: {record:?}");

    assert_eq!(
        record,
        vec![false, true, false, false, true, false, true],
        "the record and Windows must say the same thing about every entry"
    );

    // And the block of FR-91 is still the block of FR-91. Greying is not a second menu — the
    // same seven entries, the same five commands, the same two rules, the same words.
    assert_menu_is(&menu, &FR_91);
}

/// The other side of the same coin, and the two rules composing rather than arguing.
///
/// With the dialog closed nothing this task added is greyed at all, and the entry FR-99 takes
/// away is still taken away — task T-13-9's rule and this one are read with an `&&`, so the
/// first entry needs **both** to be silent to be available.
#[test]
fn a_closed_dialog_greys_nothing_and_the_two_rules_add_up() {
    let _locale = product_strings(settings::Language::Ru);

    let ordinary = Menu::build(
        true,
        true,
        NOT_FAIL_SAFE,
        NO_DIALOG,
        NO_ABOUT,
        &NOTHING_PENDING,
    );

    for position in LOCKED_POSITIONS
        .iter()
        .chain(DOOR_POSITIONS.iter())
        .chain(LIVE_POSITIONS.iter())
    {
        assert!(
            !is_grayed(&ordinary, *position) && !is_disabled(&ordinary, *position),
            "with no dialog on the screen every entry of FR-91 is the user's to choose"
        );
    }

    // Both rules at once: FR-99 has disarmed a suspended program **and** the dialog is up.
    let both = Menu::build(
        false,
        true,
        FAIL_SAFE,
        DIALOG_UP,
        NO_ABOUT,
        &NOTHING_PENDING,
    );

    println!(
        "fail-safe and dialog together: entry 0 grayed={} entry 3 grayed={}",
        is_grayed(&both, 0),
        is_grayed(&both, 3)
    );

    for position in LOCKED_POSITIONS {
        assert!(
            is_grayed(&both, position) && is_disabled(&both, position),
            "two reasons to take an entry away are not two answers: entry {position} is gone"
        );
    }

    // The rule itself, driven directly on every row of its table — task T-43-4 gave it a third
    // column, the «О программе» window, and two commands that either window locks.
    for (command, dialog_open, about_open, expected) in [
        (tray::CMD_TOGGLE, true, false, true),
        (tray::CMD_AUTOSTART, true, false, true),
        (tray::CMD_SETTINGS, true, false, true),
        (tray::CMD_ABOUT, true, false, true),
        (tray::CMD_WRITE, true, false, false),
        (tray::CMD_EXIT, true, false, false),
        (tray::CMD_TOGGLE, false, true, false),
        (tray::CMD_AUTOSTART, false, true, false),
        (tray::CMD_SETTINGS, false, true, true),
        (tray::CMD_ABOUT, false, true, true),
        (tray::CMD_WRITE, false, true, false),
        (tray::CMD_EXIT, false, true, false),
        (tray::CMD_SETTINGS, true, true, true),
        (tray::CMD_ABOUT, true, true, true),
        (tray::CMD_EXIT, true, true, false),
        (tray::CMD_TOGGLE, false, false, false),
        (tray::CMD_AUTOSTART, false, false, false),
        (tray::CMD_SETTINGS, false, false, false),
        (tray::CMD_ABOUT, false, false, false),
    ] {
        let locked = tray::dialog_locks_command(command, dialog_open, about_open);

        println!("dialog_locks_command({command:#06x}, {dialog_open}, {about_open}) -> {locked}");

        assert_eq!(
            locked, expected,
            "dialog_locks_command({command:#06x}, {dialog_open}, {about_open})"
        );
    }
}

/// **Task T-43-4, finding С21 — the view from the other window.** Built with an «О программе»
/// window up, the menu greys the two doors and nothing else.
///
/// The window had no latch against a second copy of itself, and the menu comes up under any
/// modal loop of this thread: «О программе» opened over itself, and «Настройки…» opened over
/// it. What is measured is the same pair of halves task T-13-14 measured for the dialog —
/// `GetMenuState` out of Windows and the builder's record beside it — first on the argument,
/// then on the very guard the product takes, so the flag the menu is built from is the flag the
/// window really raises.
///
/// ⚠ **No door is fired here.** A refused `CMD_ABOUT` does nothing, but on a tree where the rule
/// did not name it the same call would open a real modal window and block the test on the
/// screen; the refusal is measured on the rule and on the entry, and the entry half of the lock
/// is measured without a window in `tests\settings.rs`
/// (`a_second_about_window_turns_round_at_the_door_before_anything_is_made`).
#[test]
fn an_open_about_window_greys_both_doors_and_nothing_else() {
    let _locale = product_strings(settings::Language::Ru);

    let menu = Menu::build(
        true,
        true,
        NOT_FAIL_SAFE,
        NO_DIALOG,
        ABOUT_UP,
        &NOTHING_PENDING,
    );

    for position in DOOR_POSITIONS {
        println!(
            "door {position} with «О программе» up: grayed={} disabled={}",
            is_grayed(&menu, position),
            is_disabled(&menu, position)
        );

        assert!(
            is_grayed(&menu, position) && is_disabled(&menu, position),
            "entry {position} opens a modal window, and with «О программе» already up that is \
             one modal window over another — finding С21"
        );
    }

    for position in LOCKED_POSITIONS.iter().chain(LIVE_POSITIONS.iter()) {
        assert!(
            !is_grayed(&menu, *position) && !is_disabled(&menu, *position),
            "entry {position}: «О программе» edits no configuration, so it takes nothing away \
             but the two doors"
        );
    }

    let record: Vec<bool> = menu.items().iter().map(|item| item.enabled).collect();

    println!("builder's record with «О программе» up: {record:?}");

    assert_eq!(
        record,
        vec![true, true, false, true, true, false, true],
        "the record and Windows must say the same thing about every entry"
    );

    assert_menu_is(&menu, &FR_91);

    // The same, on the guard the product takes — and the doors come back with its drop.
    {
        let _open = settings::AboutSession::open();
        settings::AboutSession::record(HWND(0x1357 as *mut core::ffi::c_void));

        assert!(
            settings::about_is_open(),
            "the record is what the menu reads"
        );

        let while_up = Menu::build(
            true,
            true,
            NOT_FAIL_SAFE,
            settings::dialog_is_open(),
            settings::about_is_open(),
            &NOTHING_PENDING,
        );

        for position in DOOR_POSITIONS {
            assert!(
                is_grayed(&while_up, position) && is_disabled(&while_up, position),
                "door {position} is grey while the guard of the window lives"
            );
        }
    }

    assert!(!settings::about_is_open(), "the guard clears the record");

    let after = Menu::build(
        true,
        true,
        NOT_FAIL_SAFE,
        settings::dialog_is_open(),
        settings::about_is_open(),
        &NOTHING_PENDING,
    );

    assert!(
        after.items().iter().all(|item| item.enabled),
        "and with the window gone every entry is the user's again: {:?}",
        after
            .items()
            .iter()
            .map(|item| item.enabled)
            .collect::<Vec<_>>()
    );
}

/// **Criterion 5 of task T-13-14 — the ban.** With the flag up, the two commands change
/// nothing in memory and write nothing to the disk.
///
/// Measured the way the finding was: the value the tray holds, the names in the folder, and —
/// for the autostart half — the `Run` value the registry holds. `Tray::install_at` reads and
/// never writes, so `config.toml` does not exist when the commands arrive and a save of any
/// kind would make it appear. The `dispatch_command` at the end is the positive control: it
/// shows that a write really would have been seen.
#[test]
fn an_open_dialog_takes_the_two_configuration_commands_away_from_the_handler() {
    // Task T-55-1a: the positive control at the foot of this test suspends the program through
    // `CMD_TOGGLE`, and suspending asks for the wipe of row 9 — the counter [`TOGGLE`] guards.
    let _turn = toggle_turn();
    let window = TestWindow::new();
    let home = TestDir::new("dialog-gate");
    let _attached = attach_ui(&window, &home);

    let enabled_before = live(Tray::enabled);
    let autostart_before = live(Tray::autostart);
    // Read, never written — FR-93. This is the third place a `CMD_AUTOSTART` would land, and
    // it is the one that does not belong to this test suite at all.
    let registry_before = settings::autostart_value();

    assert!(
        enabled_before,
        "section 7 has `general.enabled` default to true"
    );
    assert_eq!(
        home.entries(),
        Vec::<String>::new(),
        "attaching the tray reads the configuration and writes nothing"
    );
    assert!(
        !settings::dialog_is_open(),
        "and this thread has no settings dialog yet"
    );

    let dialog = DialogSession::open();

    assert!(
        settings::dialog_is_open(),
        "the guard `show_dialog` has always used is what raises the flag"
    );

    for _ in 0..50 {
        tray::dispatch_command(window.handle, tray::CMD_TOGGLE);
        tray::dispatch_command(window.handle, tray::CMD_AUTOSTART);
    }

    println!(
        "after 50 of each command with the dialog up: entries={:?} enabled={} autostart={} \
         registry={:?}",
        home.entries(),
        live(Tray::enabled),
        live(Tray::autostart),
        settings::autostart_value()
    );

    assert_eq!(
        home.entries(),
        Vec::<String>::new(),
        "a refused command writes no file — not the configuration, not a quarantine copy, \
         not a temporary of an unfinished write"
    );
    assert_eq!(
        live(Tray::enabled),
        enabled_before,
        "and moves nothing in memory: `general.enabled` is where it was"
    );
    assert_eq!(
        live(Tray::autostart),
        autostart_before,
        "nor `general.autostart`"
    );
    assert_eq!(
        settings::autostart_value(),
        registry_before,
        "FR-93: and the `Run` key of the person running this test is untouched"
    );

    // The positive control, on the one command that is safe to fire: the same folder, watched
    // the same way, does see a write once the dialog is gone.
    drop(dialog);

    tray::dispatch_command(window.handle, tray::CMD_TOGGLE);

    println!(
        "after one command with the dialog closed: entries={:?} enabled={}",
        home.entries(),
        live(Tray::enabled)
    );

    assert_eq!(home.entries(), vec![CONFIG_FILE_NAME.to_owned()]);
    assert!(!live(Tray::enabled));
    assert!(
        fs::read_to_string(home.config())
            .expect("the file must be readable")
            .contains("enabled = false")
    );
}

/// **Criterion 7 of task T-13-14 — the return.** Closing the dialog gives back both the view
/// and the ban.
///
/// The guard is the one `show_dialog` itself uses, so this measures the very mechanism the
/// product leaves the dialog by — including the way out through a panic, which is what the
/// `Drop` is for.
///
/// ⚠ **Why `CMD_AUTOSTART` is not fired here.** The entry and the rule are checked; the
/// command is not. Firing it with the gate open would reach `settings::set_autostart`, which
/// writes the running executable's path into `HKCU\…\CurrentVersion\Run` — or deletes the
/// value that is there — and that value belongs to whoever is running the tests, not to this
/// suite. The two commands share one door and one rule (`dialog_locks_command`, one `if` in
/// front of the whole table), so the door opening for `CMD_TOGGLE` is the door opening.
#[test]
fn closing_the_dialog_gives_both_entries_back() {
    let _locale = product_strings(settings::Language::Ru);
    // Task T-55-1a: the same command with the dialog closed suspends the program, and suspending
    // asks for the wipe of row 9 — see [`TOGGLE`]. Taken after `LOCALE`, and no test in this file
    // takes the two the other way round, so the pair cannot deadlock.
    let _turn = toggle_turn();
    let window = TestWindow::new();
    let home = TestDir::new("dialog-return");
    let _attached = attach_ui(&window, &home);

    let dialog = DialogSession::open();

    let while_up = Menu::build(
        true,
        true,
        NOT_FAIL_SAFE,
        settings::dialog_is_open(),
        settings::about_is_open(),
        &NOTHING_PENDING,
    );

    for position in LOCKED_POSITIONS.iter().chain(DOOR_POSITIONS.iter()) {
        assert!(
            is_grayed(&while_up, *position) && is_disabled(&while_up, *position),
            "entry {position} is greyed while the dialog is up"
        );
    }

    tray::dispatch_command(window.handle, tray::CMD_TOGGLE);

    assert!(live(Tray::enabled), "and the command is refused");
    assert_eq!(home.entries(), Vec::<String>::new(), "and writes nothing");

    drop(dialog);

    assert!(
        !settings::dialog_is_open(),
        "the guard lowers the flag on the way out, whatever the way is"
    );

    let after = Menu::build(
        true,
        true,
        NOT_FAIL_SAFE,
        settings::dialog_is_open(),
        settings::about_is_open(),
        &NOTHING_PENDING,
    );

    for position in LOCKED_POSITIONS {
        println!(
            "entry {position} after the dialog closed: grayed={} disabled={}",
            is_grayed(&after, position),
            is_disabled(&after, position)
        );

        assert!(
            !is_grayed(&after, position) && !is_disabled(&after, position),
            "entry {position} is the user's again"
        );
    }

    assert!(
        after.items().iter().all(|item| item.enabled),
        "and the builder's record agrees, entry for entry"
    );

    // The ban is gone with the greying, and this is the fact rather than the intention: the
    // same call that did nothing above now moves the state and writes the file.
    tray::dispatch_command(window.handle, tray::CMD_TOGGLE);

    println!(
        "after the same command with the dialog closed: enabled={} entries={:?}",
        live(Tray::enabled),
        home.entries()
    );

    assert!(!live(Tray::enabled), "«Приостановить» works again");
    assert_eq!(home.entries(), vec![CONFIG_FILE_NAME.to_owned()]);
    assert!(
        fs::read_to_string(home.config())
            .expect("the file must be readable")
            .contains("enabled = false")
    );

    // The autostart half of the same door, checked on the rule and on the entry rather than
    // by firing it — see the note above this test. The two doors of task T-43-4 likewise: a
    // settings dialog or an «О программе» window fired from a test would be a real modal window.
    for command in [tray::CMD_AUTOSTART, tray::CMD_SETTINGS, tray::CMD_ABOUT] {
        assert!(!tray::dialog_locks_command(
            command,
            settings::dialog_is_open(),
            settings::about_is_open()
        ));
    }
}

/// **Criterion 8 of task T-13-14 — the scenario of the finding.** The same three steps, walked
/// twice: once the way the code walked them before this task, and once through the door the
/// user actually walks through.
///
/// Act I is the audit's scenario reproduced exactly. Step 2 of it is written as
/// `with_tray(Tray::toggle_state)` because that single statement **was** the whole of the
/// `CMD_TOGGLE` arm of `dispatch_command` before this task: nothing stood in front of it. The
/// numbers it prints are the finding — `enabled` goes to `false` and the file says so, and
/// «Применить» puts it back to `true` from a copy taken before the user ever touched the tray.
///
/// Act II is the same three steps through `dispatch_command`. The divergence never opens: what
/// the tray holds equals what the dialog will apply, at every point, however many times the
/// command arrives.
///
/// Act III is the one the requirement is really about — a suspension the user *did* make, made
/// while no dialog was open, surviving «Применить» intact.
#[test]
fn the_lost_update_of_the_audit_is_not_reproducible_any_more() {
    // Task Т-13-7: `toggle_state` moves a process-wide counter now. See [`TOGGLE`].
    let _turn = toggle_turn();
    let window = TestWindow::new();
    let home = TestDir::new("lost-update");
    let _attached = attach_ui(&window, &home);

    // ----- Act I: the finding, as the code performed it -----

    // «Настройки…»: `open_settings` copies the configuration out of the tray and
    // `show_dialog` raises the flag. Both, in that order, as the product does it.
    let dialog = DialogSession::open();
    let snapshot = live(|tray| tray.config().clone());

    assert!(snapshot.general.enabled, "the copy the dialog will edit");

    // The `CMD_TOGGLE` arm of `dispatch_command` as it read before this task.
    let _ = tray::with_tray(Tray::toggle_state);

    let after_old_toggle = live(Tray::enabled);
    let file_after_old_toggle =
        fs::read_to_string(home.config()).expect("the old road wrote the file");

    // «Применить»: `apply_settings` hands the snapshot back and `replace_config` puts it in
    // whole — the line the audit quoted.
    live_mut(|tray| tray.replace_config(snapshot.clone()));

    let after_old_apply = live(Tray::enabled);
    let file_after_old_apply = fs::read_to_string(home.config()).expect("and rewrote it");

    println!(
        "act I — snapshot.enabled={} | after the toggle: enabled={} file has «enabled = false»={} \
         | after «Применить»: enabled={} file has «enabled = true»={}",
        snapshot.general.enabled,
        after_old_toggle,
        file_after_old_toggle.contains("enabled = false"),
        after_old_apply,
        file_after_old_apply.contains("enabled = true")
    );

    assert!(!after_old_toggle, "the user's suspension took effect…");
    assert!(file_after_old_toggle.contains("enabled = false"));
    assert!(
        after_old_apply,
        "…and «Применить» undid it from a copy taken before it happened — the finding"
    );
    assert!(file_after_old_apply.contains("enabled = true"));

    // ----- Act II: the same three steps through the handler -----

    assert!(
        settings::dialog_is_open(),
        "the dialog of act I is still on the screen"
    );

    for _ in 0..10 {
        tray::dispatch_command(window.handle, tray::CMD_TOGGLE);

        assert_eq!(
            live(Tray::enabled),
            snapshot.general.enabled,
            "what the tray holds never parts from what the dialog will apply"
        );
    }

    live_mut(|tray| tray.replace_config(snapshot.clone()));

    let after_new_apply = live(Tray::enabled);

    println!(
        "act II — after 10 commands and «Применить»: enabled={after_new_apply} (snapshot said {})",
        snapshot.general.enabled
    );

    assert_eq!(
        after_new_apply, snapshot.general.enabled,
        "nothing was lost because nothing diverged"
    );

    // ----- Act III: a suspension that was really made, and survives -----

    drop(dialog);

    tray::dispatch_command(window.handle, tray::CMD_TOGGLE);

    assert!(!live(Tray::enabled), "the user suspends, with no dialog up");

    // Now the dialog opens on the suspended program, the user clicks the tray a few times —
    // and «Применить».
    let dialog = DialogSession::open();
    let snapshot = live(|tray| tray.config().clone());

    assert!(!snapshot.general.enabled, "the copy carries the suspension");

    for _ in 0..10 {
        tray::dispatch_command(window.handle, tray::CMD_TOGGLE);
        tray::dispatch_command(window.handle, tray::CMD_AUTOSTART);
    }

    live_mut(|tray| tray.replace_config(snapshot.clone()));

    let file = fs::read_to_string(home.config()).expect("the file must be readable");

    println!(
        "act III — after «Применить»: enabled={} file has «enabled = false»={}",
        live(Tray::enabled),
        file.contains("enabled = false")
    );

    assert!(
        !live(Tray::enabled),
        "the suspension is still there — this is the line that would have read `true` before"
    );
    assert!(file.contains("enabled = false"), "and the file agrees");

    drop(dialog);
}

/// **The gate is one door in front of the whole table, and it reads the shared rule.**
///
/// Swept over the source for the reason the neighbouring sweeps state: what a test can drive
/// is the behaviour, and what it cannot drive is the *shape*. The behaviour above proves the
/// two commands are refused; this proves they are refused by one `if` standing before the
/// `match` rather than by two checks inside two arms, which is what keeps an arm added later
/// from walking round the lock.
///
/// ⭐ Task T-43-4 (finding С21) added the two doors to the rule and found a road that walked
/// round the door altogether: the double click on the icon called `open_settings` itself. The
/// last two assertions are about that road — no arm opens the settings dialog but the one
/// behind the gate.
///
/// Insensitive to line endings by construction — `.gitattributes` declares `* text=auto
/// eol=crlf`, so a fresh worktree holds this file in CRLF while the index holds LF, and a
/// needle written with `\n` has to be matched against a text normalised to `\n`.
#[test]
fn the_lock_is_one_door_in_front_of_the_table_and_the_rule_is_defined_once() {
    let source = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("tray.rs"),
    )
    .expect("src\\tray.rs must be readable")
    .replace("\r\n", "\n");

    assert_eq!(
        source.matches("pub fn dialog_locks_command(").count(),
        1,
        "one rule, one definition — a second copy is how two answers to one question start \
         to differ"
    );
    assert!(
        source.contains("CMD_TOGGLE | CMD_AUTOSTART => dialog_open,"),
        "and the rule names the two commands of FR-91 that edit the configuration, and locks \
         them by the settings dialog alone"
    );
    // Task T-43-4, finding С21: the two doors, locked by either window.
    assert!(
        source.contains("CMD_SETTINGS | CMD_ABOUT => dialog_open || about_open,"),
        "and the two doors — «Настройки…» and «О программе» — by either modal window"
    );

    let at = source
        .find("pub fn dispatch_command(hwnd: HWND, command: u32) {")
        .expect("dispatch_command must be in this file");
    let body = &source[at..];
    let end = body.find("\n}").expect("a function closes with its brace");
    let body = &body[..end];

    println!("--- dispatch_command ---\n{body}");

    let gate = body
        .find("dialog_locks_command(command, dialog_open, about_open)")
        .expect("the handler must consult the rule of tasks T-13-14 and T-43-4");

    assert!(
        body.contains("let dialog_open = settings::dialog_is_open();")
            && body.contains("let about_open = settings::about_is_open();"),
        "and hand it both windows, read from the two records and from nothing else"
    );
    let table = body
        .find("match command {")
        .expect("the handler dispatches on the command");

    assert!(
        gate < table,
        "the lock stands in front of the whole table, not inside two of its arms"
    );
    assert_eq!(
        body.matches("dialog_locks_command").count(),
        1,
        "and it is asked exactly once — one door"
    );

    // The other half of the same rule: the menu asks it for both entries, and asks this very
    // function rather than a condition of its own.
    // `Menu::build` hands the language of the interface to `Menu::build_in`, which is the body.
    let at = source
        .find("    pub fn build_in(")
        .expect("Menu::build_in must be in this file");
    let build = &source[at..];
    let end = build
        .find("\n    }")
        .expect("a method closes with its brace");
    let build = &build[..end];

    for name in CMD_NAMES_OF_THE_RULE {
        assert!(
            build.contains(&format!(
                "dialog_locks_command({name}, dialog_open, about_open)"
            )),
            "the greying is the same rule asked for the same four entries — {name} is not asked"
        );
    }
    assert!(
        build.contains("!resume_is_refused(enabled, fail_safe)"),
        "and it composes with task T-13-9's rule instead of replacing it"
    );

    // Task T-43-4: every road into a command goes through the door. The double click on the
    // icon opened the settings dialog past it — `open_settings` called from the arm itself —
    // so a window the menu refused over «О программе» came up by the other road.
    let end = source
        .find("\n#[cfg(test)]\nmod tests {")
        .expect("src\\tray.rs must carry its unit tests at the end");
    let product = &source[..end];
    let at = product
        .find("Reaction::ShowSettings => {")
        .expect("handle_ui_message must answer the double click");
    let arm = &product[at..];
    let end = arm
        .find("\n        }")
        .expect("the arm closes with its brace");
    let arm = &arm[..end];

    println!("--- the double click ---\n{arm}");

    assert!(
        arm.contains("dispatch_command(hwnd, CMD_SETTINGS);") && !arm.contains("open_settings("),
        "the double click must ask for the settings through dispatch_command, not open them itself"
    );
    assert_eq!(
        product.matches("open_settings(hwnd)").count(),
        1,
        "and the settings dialog is opened from exactly one place — the arm behind the door"
    );
}

/// The four commands [`tray::dialog_locks_command`] names, as they are spelt in `src\tray.rs`
/// — the needles of the sweep above.
const CMD_NAMES_OF_THE_RULE: [&str; 4] =
    ["CMD_TOGGLE", "CMD_SETTINGS", "CMD_AUTOSTART", "CMD_ABOUT"];

#[test]
fn the_autostart_entry_shows_the_check_mark_of_the_configuration() {
    let _locale = product_strings(settings::Language::Ru);
    let on = Menu::build(
        true,
        true,
        NOT_FAIL_SAFE,
        NO_DIALOG,
        NO_ABOUT,
        &NOTHING_PENDING,
    );
    let off = Menu::build(
        true,
        false,
        NOT_FAIL_SAFE,
        NO_DIALOG,
        NO_ABOUT,
        &NOTHING_PENDING,
    );

    assert!(
        is_checked(&on, 4),
        "`general.autostart` = true must show a check mark"
    );
    assert!(
        !is_checked(&off, 4),
        "`general.autostart` = false must not show one"
    );

    // The builder's record agrees with what Windows shows. Not a duplicate of the above:
    // the drawing of T-11-10 paints the mark from this very field, so the two must never
    // part ways.
    assert!(on.items()[3].checked, "the record behind the drawn mark");
    assert!(!off.items()[3].checked);

    // The check mark is the only difference: FR-93 is task T-08-1's, and this task must not
    // have grown a second way of showing the same thing.
    assert_eq!(on.items()[3].label, off.items()[3].label);
}

// ---------------------------------------------------------------------------------------
// Task T-13-20 — `WM_SETTINGCHANGE` does not dereference a pointer nobody needs
//
// The audit of 2026-08-24 found the arm calling the reader on **every** such message: up to
// 64 UTF-16 units read from the address in `lParam` after one null check. `WM_SETTINGCHANGE`
// is posted and is therefore not marshalled, so that address is whatever the sender wrote —
// a forgery from a process of our own integrity level, or the merely wrong number a
// third-party program is known to broadcast — and reading it is a read of an arbitrary
// address. Meanwhile the only consumer of the answer left on its first line whenever no
// window of FR-92а was up, so the read was usually for nothing.
//
// ⚠ **What is measured where.** The counter that says «читателя не звали» lives beside the
// reader in `src\tray.rs`, and so do the four tests that read it: publishing a function that
// dereferences a pointer out of a window message, so that an integration test could reach it,
// would widen exactly the surface SEC-05 narrows. What is measured here is the published
// half — the rule as a function of its arguments, the real `Tray::handle_message` fed a
// pointer to nothing, and the shape of the arm in the source.
// ---------------------------------------------------------------------------------------

/// **Criterion 5 of task T-13-20, on the product's own road.** A real tray, a real
/// `Tray::handle_message`, a real `WM_SETTINGCHANGE` — and an `lParam` that is a pointer to
/// nothing.
///
/// The number is in the null partition: Windows reserves the first 64 KiB of every process's
/// address space and maps nothing there ever, so it cannot alias a page of this test or of
/// anybody, and a read of it is an access violation and nothing subtler. **That this test
/// finishes at all is the assertion.** A build that let execution through to the reader would
/// not fail a line below — it would take the whole test executable down, and `cargo test`
/// would report the target as failed rather than this one case.
///
/// Both halves of the gate are exercised: nobody on the screen first, then a window up with
/// the theme fixed by hand — the second is the state criterion 7 names, and it has to refuse
/// before the dereference too and not merely afterwards.
#[test]
fn a_setting_change_naming_a_pointer_to_nothing_is_survived() {
    let window = TestWindow::new();
    let home = TestDir::new("settingchange_gate");
    let mut tray = install(&window, &home);

    // Deliberately unreadable, deliberately harmless: see the doc comment above.
    let nowhere = LPARAM(0x2A2A);

    assert!(
        !settings::dialog_is_open(),
        "no settings dialog on this thread"
    );
    assert!(
        !settings::about_is_open(),
        "and no «О программе» window either"
    );
    assert_eq!(
        tray.config().general.theme,
        ThemeSetting::System,
        "section 7 has `[general].theme` default to `system` — so it is the *other* half of \
         the gate that must refuse this first message"
    );

    let reaction = tray.handle_message(WM_SETTINGCHANGE, WPARAM(0), nowhere);

    println!("WM_SETTINGCHANGE with nobody to tell -> {reaction:?}");

    assert_eq!(
        reaction,
        Reaction::Ignored,
        "the broadcast goes on to DefWindowProcW exactly as it did before this task"
    );

    // And now the other half. A window *is* up, but the theme is fixed by hand, so the
    // system's switch has no say and the string is still not worth its risk.
    let mut fixed = tray.config().clone();
    fixed.general.theme = ThemeSetting::Dark;
    tray.replace_config(fixed);

    let dialog = DialogSession::open();

    assert!(settings::dialog_is_open(), "a window is up for this half");

    let reaction = tray.handle_message(WM_SETTINGCHANGE, WPARAM(0), nowhere);

    println!("WM_SETTINGCHANGE under a hand-fixed theme -> {reaction:?}");

    assert_eq!(reaction, Reaction::Ignored, "and this one is ignored too");

    // ⭐⭐ **Task T-41-2, criterion (в) of finding В2 — the half this test never dared drive.**
    //
    // The gate wide open: a window of FR-92а is up **and** the theme is `system`. Until this
    // task that state plus a pointer to nothing was an access violation and the end of the
    // process — no panic hook, the keyboard hook left installed, the icon left in the tray,
    // the configuration unsaved — so the two halves above were the most a test could ask for.
    // Premise П4 of stage Э41 measured it rather than assuming it: the same call took the test
    // binary down with `STATUS_ACCESS_VIOLATION`, journal
    // `scratchpad-E41\premise-P4-crash.log`.
    //
    // Now the pointer goes nowhere: the arm does not pass it on and nothing reads it. **That
    // this test finishes is the assertion.**
    let mut system = tray.config().clone();
    system.general.theme = ThemeSetting::System;
    tray.replace_config(system);

    assert!(settings::dialog_is_open(), "the window is still up");
    assert_eq!(
        tray.config().general.theme,
        ThemeSetting::System,
        "and now the other half of the gate is open too — this is the state that used to be \
         fatal"
    );

    let reaction = tray.handle_message(WM_SETTINGCHANGE, WPARAM(0), nowhere);

    println!("WM_SETTINGCHANGE with the gate wide open -> {reaction:?}");

    assert_eq!(
        reaction,
        Reaction::Ignored,
        "the broadcast is ignored here as well, and the process is still alive to say so"
    );

    drop(dialog);
}

/// **The order of the checks is the repair — swept over the source, because no test can drive
/// an order.**
///
/// Three claims, and each of them is the task's own terms of reference:
///
/// * the arm hands the reading to one function, [`on_setting_change`], with the theme copied
///   out of the tray on the way in — so the decision has one home and not two;
/// * inside it the gate stands **before** `setting_change_name`, and the gate names *both*
///   windows of FR-92а. Written the other way round — read the string, then decide — the
///   function would be the finding again with a comment on top;
/// * `setting_change_name` has exactly that one caller in the whole module.
///
/// ⭐ **Task Т-22-9, finding м12 of the audit of 2026-09-01 — the last configuration event that
/// left no trace now leaves one, and the `TODO` that stood for it is gone.**
///
/// # Why this test reads the source
///
/// The call site is inside `Tray::save_config`, and a `Tray` needs a live window, a shell to add
/// an icon to and a `%APPDATA%` of its own; the unit tests in `src\tray.rs` drive the journalling
/// itself — the mapping of the error onto a code, and a real refusal of the real writer reaching
/// the ring — but they call the helper, not the save. What is left to check is that the save
/// **calls** it, and that is a property of the shape of one function, which is also what a
/// reviewer checks. `the_cheap_checks_stand_in_front_of_the_pointer_and_name_both_windows` below
/// reads the source for the same reason and in the same way.
///
/// # What is asserted
///
/// That the write's failure branch names the journalling helper and the row, and that neither the
/// `TODO(T-06-4)` that stood there for six stages nor the `let _ = error` beside it is left in the
/// product half of the module. The `TODO` is checked over the **whole** file: a debt that is paid
/// must not survive as a comment saying it is not.
///
/// Insensitive to line endings by construction, for the reason the test below gives.
#[test]
fn the_refused_configuration_write_is_journalled_and_the_todo_is_gone() {
    let whole = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("tray.rs"),
    )
    .expect("src\\tray.rs must be readable")
    .replace("\r\n", "\n");

    assert!(
        !whole.contains("TODO(T-06-4)"),
        "Т-22-9: the debt is paid, and the comment claiming it is not may not outlive it"
    );

    // The product half. The module's own unit tests name the helper too, and counting their
    // calls beside the product's would measure the suite instead of the program.
    let at = whole
        .find("\n#[cfg(test)]\nmod tests {")
        .expect("the unit-test module must be at the foot of this file");
    let source = &whole[..at];

    let save = source
        .find("fn save_config(&mut self)")
        .map(|start| &source[start..])
        .expect("src\\tray.rs must define Tray::save_config");
    let save = &save[..save
        .find("\n    }\n")
        .expect("a method closes at four spaces and a brace")];

    assert!(
        save.contains("note_configuration_failure(CONFIG_WRITE_FAILED, &error)"),
        "Т-22-9: a save that the file refused is the one configuration event of the six that \
         used to leave nothing behind"
    );
    assert!(
        !save.contains("let _ = error"),
        "and the line that dropped it is gone rather than kept beside the new one"
    );
}

/// The work area — the screen less the task bar — of the monitor the point `(x, y)` lands on.
///
/// Asked of Windows here in the test, and not of the product: what is being checked is a
/// **property** of the point the tray answers with — «она лежит на рабочем столе» — and a check
/// that recomputed the product's own formula would agree with it whatever it said (урок Э53а).
fn work_area_around(x: i32, y: i32) -> RECT {
    // SAFETY: both calls read system tables and keep nothing of ours. `MONITOR_DEFAULTTONEAREST`
    // is documented to answer a monitor for **every** point, including one far off every screen,
    // so the handle below is always a real one.
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };

    let mut info = MONITORINFO {
        cbSize: u32::try_from(size_of::<MONITORINFO>()).expect("the struct fits in a u32"),
        ..Default::default()
    };

    // SAFETY: the handle came from the call above; `info` is a live local whose `cbSize` the
    // call reads first, as it documents.
    assert!(
        unsafe { GetMonitorInfoW(monitor, &raw mut info) }.as_bool(),
        "the system must be able to describe the monitor nearest ({x}, {y})"
    );

    info.rcWork
}

/// The two screen coordinates packed into `wParam` the way the shell packs them under
/// `NOTIFYICON_VERSION_4` — the low word is x, the high word is y, both signed.
fn packed_point(x: i32, y: i32) -> WPARAM {
    let word = |value: i32, name: &str| {
        usize::from(u16::from_le_bytes(
            i16::try_from(value)
                .unwrap_or_else(|_| panic!("the test's own {name} fits in a word"))
                .to_le_bytes(),
        ))
    };

    let low = word(x, "x");
    let high = word(y, "y");

    WPARAM(low | (high << 16))
}

/// **Task T-41-3, finding Н44 — the table of the three rules the menu's point is chosen by.**
///
/// All three are pure, because the awkward cases are not the middle of the screen: they are the
/// edges, the far negative numbers a forged message names, `i32::MAX`, and a rectangle a display
/// driver answered nonsense with.
///
/// ⛔ **A fourth table stood here on `e73` — the gate of the foreground.** It was fed two ticks
/// and answered whether the program might pull itself to the front. Task T-73-3 (decision 134в)
/// took that gate out of the product: the live acceptance of `e73` recorded sixteen refusals of
/// the owner's own clicks and not one failure of the call the gate was guarding. What remains of
/// task T-41-3 is the three rules above, and they are the half that mattered — a forged point is
/// still pulled back onto the desktop.
#[test]
fn the_point_the_menu_opens_at_follows_its_three_rules() {
    // A work area with a task bar at the bottom, of the shape this machine really has.
    let area = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1032,
    };

    for (point, expected, what) in [
        ((900, 500), (900, 500), "inside, and not moved by a pixel"),
        ((0, 0), (0, 0), "the very corner is inside"),
        ((1920, 1032), (1920, 1032), "and so is the far one"),
        ((-1, 500), (0, 500), "one pixel past the left edge"),
        ((1921, 500), (1920, 500), "one past the right"),
        ((900, -1), (900, 0), "one above the top"),
        (
            (900, 1033),
            (900, 1032),
            "one below the work area — the task bar",
        ),
        (
            (-30_000, -30_000),
            (0, 0),
            "the forgery the acceptance names",
        ),
        (
            (i32::MAX, i32::MAX),
            (1920, 1032),
            "and the largest number there is",
        ),
        (
            (i32::MIN, i32::MIN),
            (0, 0),
            "and the smallest, which is not -i32::MAX",
        ),
    ] {
        let answer = tray::clamp_to_work_area(point, area);

        println!("{point:?} -> {answer:?} ({what})");

        assert_eq!(answer, expected, "{what}");
    }

    // A rectangle whose right edge is left of its left: the point is left alone rather than the
    // process ended. `i32::clamp` panics when `min > max`, and this is the guard against it.
    let degenerate = RECT {
        left: 100,
        top: 100,
        right: -100,
        bottom: -100,
    };

    assert_eq!(
        tray::clamp_to_work_area((7, 9), degenerate),
        (7, 9),
        "a rectangle that makes no sense must leave the point alone, not end the program"
    );

    // Whose point wins.
    assert_eq!(
        tray::menu_point_of((10, 20), Some((30, 40)), false),
        (30, 40),
        "a showing from the mouse follows the cursor and ignores what the message said"
    );
    assert_eq!(
        tray::menu_point_of((10, 20), None, false),
        (10, 20),
        "unless the system will not say where the cursor is — NFR-13"
    );
    assert_eq!(
        tray::menu_point_of((10, 20), Some((30, 40)), true),
        (10, 20),
        "a showing from the keyboard follows the icon, because the cursor may be anywhere"
    );

    // ⛔ A fourth table stood here on `e73` — the gate of the foreground, fed the tick of the
    // message and the tick of the last input. Task T-73-3 (decision 134в) took that gate out of
    // the product after the live acceptance recorded sixteen refusals of the owner's own clicks,
    // so there is no rule of ours left to table: the foreground is asked for and Windows is the
    // one that refuses. `the_menu_takes_the_foreground_without_asking` below asks the question
    // that remains — that the call is made, and that neither gate stands in front of it.
}

/// Whether a body of `show_menu` asks Windows for the foreground **without a gate of its own** —
/// the predicate of the sweep below, task **T-73-3**.
///
/// Three names and no indentation, for the reason the guard above gave: a sweep written against a
/// literal line of code breaks when a neighbour moves (lesson Э50). The call must be there, and
/// neither of the two gates this stage tried may stand in front of it.
fn show_menu_takes_the_foreground_unconditionally(body: &str) -> bool {
    body.contains("SetForegroundWindow(hwnd)")
        && !body.contains("may_take_the_foreground")
        && !body.contains("note_foreground_refused")
}

/// **Task T-73-3, backlog line Э71-Б-1, decision 134в — the menu asks Windows for the foreground
/// and lets Windows be the one to refuse.**
///
/// The live acceptance of `e73` failed: the repaired, symmetric gate still refused sixteen
/// showings out of the owner's own clicks, and the dump carried **no** `SetForegroundWindow` at
/// all — the call was never reached. Decision 134в, by the owner's word, takes the gate out and
/// returns to the shape of `e63` and everything before it.
///
/// ⭐ **Why this is not a weakening dressed up as a repair.** Windows already enforces exactly the
/// rule the gate was imitating, and enforces it better: `SetForegroundWindow` refuses a process
/// that has no right to the foreground, and the system knows **which process received the input**,
/// which two ticks of a millisecond counter cannot know at all. The gate's own documentation
/// admitted the hole — a forged message sent while the person types in another program passed it —
/// and that is precisely the case the system's rule catches, because the typing went elsewhere.
/// The other half of task T-41-3 stays whole: a forged point is still pulled back onto the desktop
/// (`a_forged_menu_point_is_pulled_back_onto_the_desktop` below), and SEC-05 still allows one
/// showing at a time.
///
/// The refusal remains observable: `SetForegroundWindow` has had its own row in the journal since
/// task T-08-2, and a failure of the call is reported under it.
#[test]
fn the_menu_takes_the_foreground_without_asking() {
    // Since task T-120-15 the menu is a window of the shell: the tray opens it by
    // `tray_menu::open`, which makes it by `host::open_menu`, and that is where the foreground is
    // asked for — with no gate of the program in front of the call.
    let read = |path: &[&str]| -> String {
        let mut file = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        for part in path {
            file.push(part);
        }
        fs::read_to_string(&file)
            .unwrap_or_else(|_| panic!("{} must be readable", file.display()))
            .replace("\r\n", "\n")
    };
    let body_of = |source: &str, head: &str| -> String {
        let at = source
            .find(head)
            .unwrap_or_else(|| panic!("«{head}» must be in its file"));
        let rest = &source[at..];
        let end = rest.find("\n}").expect("a function closes with its brace");
        rest[..end].to_owned()
    };

    let menu = read(&["src", "ui", "windows", "tray_menu.rs"]);
    let host = read(&["src", "ui", "host.rs"]);
    let open = body_of(&menu, "pub fn open(owner: HWND, at: POINT, keyboard: bool)");
    let shown = body_of(&host, "pub fn open_menu<C: Content + 'static>(");

    println!("--- tray_menu::open ---\n{open}\n--- host::open_menu ---\n{shown}");

    assert!(
        open.contains("host::open_menu(product, Some(owner), at, keyboard)"),
        "the product opens the menu by host::open_menu"
    );
    assert!(
        show_menu_takes_the_foreground_unconditionally(&shown),
        "and host::open_menu asks Windows for the foreground with no gate of ours — decision 134в"
    );

    // Контроль прибора: the shape of e73 — a gate in front of the call — is refused.
    let gated = shown.replace(
        "SetForegroundWindow(hwnd)",
        "if may_take_the_foreground() { SetForegroundWindow(hwnd) }",
    );
    assert!(
        !show_menu_takes_the_foreground_unconditionally(&gated),
        "the control: a gated call must be refused"
    );
}

/// **Task T-41-3, finding Н44 — a forged menu point does not put the menu off the desktop.**
///
/// The icon's menu is opened by a message, and until this task the point came straight out of
/// its `wParam` with no look at who sent it. Any process at this integrity level could post one
/// with any coordinates at all: the menu unrolled in the middle of nowhere, and the program
/// pulled itself to the front to do it.
///
/// The road here is the product's own — a real tray, a real `Tray::handle_message`, the real
/// `WM_APP_TRAY` of `NOTIFYICON_VERSION_4` — and the forgery is the one the acceptance names,
/// `(-30000, -30000)`. **This is an honest red on the base commit**: there the answer is that
/// very pair, which is off every screen this machine has.
///
/// ⚠ The assertion is a *property* — «точка лежит в рабочей области своего монитора» — asked of
/// Windows and not of the product. A test that clamped the point itself and compared would agree
/// with the product whatever the product did.
#[test]
fn a_forged_menu_point_is_pulled_back_onto_the_desktop() {
    let window = TestWindow::new();
    let home = TestDir::new("menu_point_forged");
    let mut tray = install(&window, &home);

    let asked = (-30_000, -30_000);
    let reaction = tray.handle_message(
        WM_APP + 2,
        packed_point(asked.0, asked.1),
        LPARAM(WM_CONTEXTMENU as isize),
    );

    println!("forged WM_CONTEXTMENU at {asked:?} -> {reaction:?}");

    let Reaction::ShowMenu { x, y, .. } = reaction else {
        panic!("the icon's context menu is what this message asks for, not {reaction:?}");
    };

    let area = work_area_around(x, y);

    println!("the answer ({x}, {y}); the work area around it {area:?}");

    assert_ne!(
        (x, y),
        asked,
        "the point of a forged message must not be taken as it stands"
    );
    assert!(
        (area.left..=area.right).contains(&x) && (area.top..=area.bottom).contains(&y),
        "and it must land on the desktop — ({x}, {y}) against {area:?}"
    );
}

/// **Task T-41-2, finding В2 — `tray.rs` dereferences nothing that arrives on a message.**
///
/// Until this stage the test in this place asserted an **order**: that the cheap local checks
/// of task T-13-20 stood in front of the pointer read, and that the reader had exactly one
/// caller. That was the best a narrowing could be held to. The audit of 2026-09-04 asked for
/// the question to be closed rather than narrowed a third time, so what is held to now is the
/// stronger sentence, and it needs no order at all: **the read is not in the file.**
///
/// Three claims:
///
/// * the arm of `handle_message` hands the theme to `on_setting_change` and hands it nothing
///   else — `lparam` is not passed on;
/// * `on_setting_change` hands `settings::on_system_theme_message` the program's own
///   `IMMERSIVE_COLOR_SET`, the same way the neighbouring `WM_THEMECHANGED` arm always has;
/// * and the product half of the file contains no `as *const u16` and no `read_unaligned` at
///   all — the two spellings the removed reader used.
///
/// ⚠ **The third claim is not hypothetical, and it was measured on the base rather than
/// assumed:** the same cut and the same two needles over `7455732` answer `1` and `1`, both of
/// them inside the removed reader, and over this tree `0` and `0`. That measurement is the
/// positive control of the instrument — a sweep that cannot find what it looks for is not a
/// sweep — and its journal is `scratchpad-E41\red-T-41-2-sweep.log`.
///
/// Insensitive to line endings by construction — `.gitattributes` declares `* text=auto
/// eol=crlf`, so a fresh worktree holds this file in CRLF while the index holds LF, and a
/// needle written with `\n` has to be matched against a text normalised to `\n`.
#[test]
fn nothing_of_a_window_message_is_dereferenced_in_the_tray() {
    let source = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("tray.rs"),
    )
    .expect("src\\tray.rs must be readable")
    .replace("\r\n", "\n");

    // The product half of the file. The module's own unit tests drive the arm too, and their
    // text beside the product's would measure the suite instead of the program.
    let at = source
        .find("\n#[cfg(test)]\nmod tests {")
        .expect("the unit-test module must be at the foot of this file");
    let source = &source[..at];

    // The theme arm of `handle_message` (since stage Э120 it only follows the taskbar — the
    // windows of the shell follow the theme on their own): it takes nothing of the message.
    let arm = source
        .find("WM_SETTINGCHANGE | WM_THEMECHANGED => {")
        .expect("the two theme messages share one arm of handle_message");
    let body = &source[arm..];
    let end = body
        .find("\n            }")
        .expect("an arm closes with its brace");
    let body = &body[..end];

    println!("--- the theme arm ---\n{body}");

    assert!(
        body.contains("self.follow_taskbar_theme();")
            && !body.contains("lparam")
            && !body.contains("wparam"),
        "the arm follows the taskbar and does not so much as name the message"
    );

    // The claim of the whole file, and the one the finding asks for. Both spellings, because
    // the removed reader used both on the same line of work: `lparam.0 as *const u16` and then
    // `read_unaligned` over it.
    for needle in ["as *const u16", "read_unaligned"] {
        let count = source.matches(needle).count();

        println!("«{needle}» in the product half of src\\tray.rs: {count}");

        assert_eq!(
            count, 0,
            "«{needle}» is how the pointer of a window message used to be read here, and after \
             finding В2 there is no such read in this file"
        );
    }
}

// ---------------------------------------------------------------------------------------
// FR-92а, task T-11-21 — the menu drawn as the mock-up draws it
// ---------------------------------------------------------------------------------------

#[test]
fn the_entries_are_drawn_in_the_face_this_program_names_for_itself() {
    // **Criterion 10 of T-11-21.** The entries are measured and drawn in `lfMenuFont` of
    // `SPI_GETNONCLIENTMETRICS` put through `theme::smoothed_logfont` — one field
    // changed, the quality, and not a byte else. The metrics therefore do not move: that
    // was measured by task T-11-20 on the dialog's own face and is held by two tests of
    // `tests\settings.rs`; what is checked here is that the menu really does ask for it.
    let system = menu_logfont();
    let ours = tray::menu_item_logfont().expect("SPI_GETNONCLIENTMETRICS must answer");

    println!(
        "lfMenuFont: height={} weight={} charset={:?} quality={:?} -> quality={:?}",
        system.lfHeight, system.lfWeight, system.lfCharSet, system.lfQuality, ours.lfQuality
    );

    // ⚠ ClearType since решение 88 and grey coverage before it — see `theme::smoothed_logfont`
    // for why the mode moved. The tray menu rides along by construction: it goes through the
    // one function that names a mode, which is the whole point of there being only one.
    assert_eq!(
        ours.lfQuality, CLEARTYPE_QUALITY,
        "the face of the menu asks for the smoothing this program names for itself"
    );
    assert_ne!(
        system.lfQuality, ours.lfQuality,
        "and that is a change: the system's own menu face leaves the mode to the machine"
    );

    // Everything else is the system's, field for field — the same type face at the same
    // size and weight, so nothing a person sees moves by a pixel.
    assert_eq!(
        (
            ours.lfHeight,
            ours.lfWidth,
            ours.lfEscapement,
            ours.lfOrientation,
            ours.lfWeight,
        ),
        (
            system.lfHeight,
            system.lfWidth,
            system.lfEscapement,
            system.lfOrientation,
            system.lfWeight,
        )
    );
    assert_eq!(
        (
            ours.lfItalic,
            ours.lfUnderline,
            ours.lfStrikeOut,
            ours.lfCharSet,
            ours.lfOutPrecision,
            ours.lfClipPrecision,
            ours.lfPitchAndFamily,
        ),
        (
            system.lfItalic,
            system.lfUnderline,
            system.lfStrikeOut,
            system.lfCharSet,
            system.lfOutPrecision,
            system.lfClipPrecision,
            system.lfPitchAndFamily,
        )
    );
    assert_eq!(
        ours.lfFaceName, system.lfFaceName,
        "the type face itself is the system's"
    );
}

/// `lfMenuFont` of `SPI_GETNONCLIENTMETRICS`, read here rather than through the crate — the
/// face the system says a menu is set in, which is what the crate's answer is compared with.
fn menu_logfont() -> LOGFONTW {
    let mut metrics = NONCLIENTMETRICSW {
        cbSize: u32::try_from(size_of::<NONCLIENTMETRICSW>()).expect("the size fits in a u32"),
        ..Default::default()
    };

    // SAFETY: `metrics` is a live local of this frame whose `cbSize` describes it, which is
    // what the call checks before writing into the pointer; the pointer is not kept, and the
    // zero update-flags ask for no broadcast.
    unsafe {
        SystemParametersInfoW(
            SPI_GETNONCLIENTMETRICS,
            metrics.cbSize,
            Some((&raw mut metrics).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .expect("SPI_GETNONCLIENTMETRICS must answer");

    metrics.lfMenuFont
}

// ---------------------------------------------------------------------------------------
// FR-90, FR-81, FR-83 — the tray itself
// ---------------------------------------------------------------------------------------

#[test]
fn the_icon_is_loaded_at_the_size_the_system_asks_for() {
    let window = TestWindow::new();
    let home = TestDir::new("icon_size");
    let tray = install(&window, &home);

    // SAFETY: `GetSystemMetrics` reads a system-wide value and touches no memory of ours.
    let expected = unsafe { (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON)) };

    println!("SM_CXSMICON={} SM_CYSMICON={}", expected.0, expected.1);
    println!("icon requested at {:?}", tray.icon_size());

    assert_eq!(
        tray.icon_size(),
        expected,
        "FR-90: the size comes from SM_CXSMICON and is not hard-wired"
    );
}

// ---------------------------------------------------------------------------------------
// FR-90, task T-86-2 — the tray follows the theme of the taskbar
// ---------------------------------------------------------------------------------------

/// The colour bitmap of an icon as 32 bpp top-down pixels — `GetIconInfo` + `GetDIBits`, the
/// reader `tools\verify-icons.ps1` uses for the same question since task T-85-2. The two
/// bitmaps `GetIconInfo` creates are deleted here; the icon itself stays the caller's.
fn icon_pixels(icon: HICON, size: (i32, i32)) -> Vec<u32> {
    let (width, height) = size;
    let mut info = ICONINFO::default();

    // SAFETY: `icon` is a live handle of this process; `info` is a live local the call fills.
    unsafe { GetIconInfo(icon, &raw mut info) }.expect("GetIconInfo answers for a live icon");

    let mut block = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: u32::try_from(size_of::<BITMAPINFOHEADER>()).expect("forty bytes"),
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = vec![0u32; usize::try_from(width * height).expect("a positive area")];

    // SAFETY: the screen DC is taken and released on this thread; `hbmColor` is the live
    // bitmap `GetIconInfo` made a moment ago; `pixels` holds `width × height` values of 32
    // bits, which is exactly what a top-down read of `height` lines at 32 bpp writes.
    let dc = unsafe { GetDC(None) };
    let lines = unsafe {
        GetDIBits(
            dc,
            info.hbmColor,
            0,
            u32::try_from(height).expect("a positive height"),
            Some(pixels.as_mut_ptr().cast()),
            &raw mut block,
            DIB_RGB_COLORS,
        )
    };

    // SAFETY: the DC and the two bitmaps were made above and are released exactly once.
    unsafe {
        ReleaseDC(None, dc);
        let _ = DeleteObject(info.hbmColor.into());
        let _ = DeleteObject(info.hbmMask.into());
    }

    assert_eq!(lines, height, "GetDIBits must read every line of the icon");

    pixels
}

/// How many pixels of two pictures differ — alpha anywhere, colour where alpha is 255: the
/// rule of `tools\verify-icons.ps1`, because the bitmap `LoadImageW` builds is premultiplied
/// at its anti-aliased edge and the colour there is not comparable.
fn pixel_difference(a: &[u32], b: &[u32]) -> usize {
    assert_eq!(a.len(), b.len(), "pictures of one size");

    a.iter()
        .zip(b)
        .filter(|(x, y)| {
            let (ax, ay) = (*x >> 24, *y >> 24);

            ax != ay || (ax == 255 && (*x & 0x00FF_FFFF) != (*y & 0x00FF_FFFF))
        })
        .count()
}

/// The frame of resource `id` of the product image at `size`, as pixels — loaded the way the
/// tray loads it (`LoadImageW`, `IMAGE_ICON`, `LR_DEFAULTCOLOR`) and destroyed here.
fn resource_pixels(product: &ProductImage, id: u16, size: (i32, i32)) -> Vec<u32> {
    // SAFETY: the image is mapped for the life of `product`; the name is an integer identifier
    // in `MAKEINTRESOURCE` form, dereferenced by nobody; the handle is destroyed below, once.
    let handle = unsafe {
        LoadImageW(
            Some(product.instance()),
            PCWSTR(std::ptr::without_provenance(usize::from(id))),
            IMAGE_ICON,
            size.0,
            size.1,
            LR_DEFAULTCOLOR,
        )
    }
    .unwrap_or_else(|error| panic!("resource {id} must load at {size:?}: {error}"));
    let icon = HICON(handle.0);
    let pixels = icon_pixels(icon, size);

    // SAFETY: `icon` came from the `LoadImageW` above without `LR_SHARED`.
    unsafe { DestroyIcon(icon) }.expect("the icon is destroyed once");

    pixels
}

/// **Task T-86-2, guard (1): the rule of the eight icons, all eight rows.**
///
/// Three questions — is the program working, is a letter unread, is the taskbar light — and
/// the resource each answer lands on, written out as the numbers of `app.rc` and not read back
/// out of the crate. The light half is the table `state_icon` has answered since task Т-32-4;
/// the dark half is this task: the same four states out of the darkbar set 105…108.
///
/// ⚠ The red «до» is measured: the same eight rows against the old rule inside the new
/// signature — the taskbar ignored — fail on the four dark rows,
/// `scratchpad-E86\red-before-T-86-2-table-and-record.log`.
#[test]
fn the_state_icon_is_a_rule_of_three_answers_and_a_dark_taskbar_moves_it_to_the_darkbar_set() {
    for (enabled, unread, taskbar_light, expected) in [
        (true, false, true, 101u16),
        (false, false, true, 102),
        (true, true, true, 103),
        (false, true, true, 104),
        (true, false, false, 105),
        (false, false, false, 106),
        (true, true, false, 107),
        (false, true, false, 108),
    ] {
        let choice = tray::state_icon_for(enabled, unread, taskbar_light);

        println!(
            "enabled={enabled} unread={unread} taskbar_light={taskbar_light} -> {choice:?} = \
             resource {}",
            choice.resource()
        );

        assert_eq!(
            choice.resource(),
            expected,
            "state_icon_for({enabled}, {unread}, {taskbar_light})"
        );
    }
}

/// **Task T-86-2, guard (3): the icon in the record follows the taskbar's theme — pixel for
/// pixel, against the frame the product's own resources carry.**
///
/// A real tray on a real window, icons out of the shipped binary. The answer is read out of
/// the record itself — `Tray::record_icon`, the `hIcon` the shell is handed — and compared with
/// `LoadImageW` of the resource the rule names, by the reader of `tools\verify-icons.ps1`:
/// alpha everywhere, colour where alpha is 255. First the control: the two «active» frames
/// must differ at this size, or nothing below could fail.
///
/// * (а) the machine's own answer: on a dark taskbar the record carries the darkbar icon, on a
///   light one the main icon — whatever this machine says;
/// * (б) both answers, driven through the seam the message arms use
///   (`follow_taskbar_theme_with`), working and suspended: dark → 105 / 106, light → 101 / 102;
/// * (в) the same answer twice costs no `NIM_MODIFY` — `modify_calls` stands still — and a
///   changed one costs exactly one;
/// * (г) `[general].theme` of the program, `Light`, `Dark` or `System`, moves nothing here.
///
/// ⚠ The red «до» is measured with the old rule inside the new signature (the taskbar
/// ignored): on this machine (a dark taskbar) the record carried 101 where 105 is asserted —
/// `scratchpad-E86\red-before-T-86-2-table-and-record.log`.
#[test]
fn the_record_icon_follows_the_taskbar_theme_pixel_for_pixel() {
    // (б) below pauses and resumes the program, and a pause asks the input thread for the wipe
    // of FR-10 row 9 through a process-wide counter — so this test takes the turn every test
    // that toggles takes, or it would move the count under `the_pause_from_the_tray_asks_for_
    // the_wipe_of_row_nine` (seen once: «left: 1, right: 0» at its resumption).
    let _turn = toggle_turn();
    let window = TestWindow::new();
    let home = TestDir::new("darkbar_record");
    let mut tray = install(&window, &home);
    let product = ProductImage::open();
    let size = tray.icon_size();
    let machine = theme::taskbar_is_light();

    assert_eq!(
        tray.taskbar_is_light(),
        machine,
        "the tray read the taskbar switch at install"
    );

    let control = pixel_difference(
        &resource_pixels(&product, 101, size),
        &resource_pixels(&product, 105, size),
    );

    println!(
        "size {size:?}; the two «active» frames differ by {control} px; machine: light = {machine}"
    );

    assert!(
        control > 0,
        "101 and 105 must differ at this size, or the comparison cannot fail"
    );

    // (а) Whatever the machine says: the record is the icon of the set the taskbar names.
    let (own, other) = if machine {
        (101u16, 105u16)
    } else {
        (105, 101)
    };
    let record = icon_pixels(tray.record_icon(), size);

    println!(
        "record vs {own}: {} px; record vs {other}: {} px",
        pixel_difference(&record, &resource_pixels(&product, own, size)),
        pixel_difference(&record, &resource_pixels(&product, other, size))
    );

    assert_eq!(
        pixel_difference(&record, &resource_pixels(&product, own, size)),
        0,
        "the record carries the icon of the set the taskbar theme names"
    );

    // (б) Both answers through the seam, in both states of the program.
    for light in [false, true] {
        tray.follow_taskbar_theme_with(light);
        assert_eq!(tray.taskbar_is_light(), light, "the answer is held");

        let expected = if light { 101 } else { 105 };
        let record = icon_pixels(tray.record_icon(), size);

        assert_eq!(
            pixel_difference(&record, &resource_pixels(&product, expected, size)),
            0,
            "taskbar light = {light}, working: the record is resource {expected}"
        );

        tray.toggle_state();
        assert!(!tray.enabled(), "suspended now");

        let expected = if light { 102 } else { 106 };
        let record = icon_pixels(tray.record_icon(), size);

        assert_eq!(
            pixel_difference(&record, &resource_pixels(&product, expected, size)),
            0,
            "taskbar light = {light}, suspended: the record is resource {expected}"
        );

        tray.toggle_state();
        assert!(tray.enabled(), "working again");
    }

    // (в) The same answer costs nothing; a changed one costs exactly one update.
    tray.follow_taskbar_theme_with(machine);
    let before = tray.modify_calls();

    tray.follow_taskbar_theme_with(machine);
    assert_eq!(
        tray.modify_calls(),
        before,
        "the same answer twice costs no NIM_MODIFY"
    );

    tray.follow_taskbar_theme_with(!machine);
    assert_eq!(
        tray.modify_calls(),
        before + 1,
        "a changed answer costs exactly one NIM_MODIFY"
    );

    tray.follow_taskbar_theme_with(machine);
    assert_eq!(tray.modify_calls(), before + 2, "and back costs one more");

    // (г) The theme of the program's own windows has no say.
    let own_pixels = resource_pixels(&product, own, size);

    for setting in [
        ThemeSetting::Light,
        ThemeSetting::Dark,
        ThemeSetting::System,
    ] {
        let mut config = tray.config().clone();
        config.general.theme = setting;
        tray.replace_config(config);

        let record = icon_pixels(tray.record_icon(), size);

        assert_eq!(
            pixel_difference(&record, &own_pixels),
            0,
            "[general].theme = {setting:?} moves no icon: the taskbar is the only third question"
        );
    }
}

/// **Task T-86-2, guard (4), the behavioural half: both message arms reach the taskbar switch
/// and the update — outside the gate of task T-13-20.**
///
/// The tray's field is pushed to the opposite of what the machine says (through the seam, one
/// `NIM_MODIFY`), and then the product's own `Tray::handle_message` is fed a real
/// `WM_SETTINGCHANGE` with an `lParam` that names nothing — the pointer of the T-13-20 tests
/// above. If the arm re-reads the switch, the field comes back to the machine's answer and
/// exactly one more `NIM_MODIFY` goes out; a second message finds the answer unchanged and
/// costs nothing. Then the same for `WM_THEMECHANGED`.
///
/// The gate of T-13-20 is shut on both halves while this runs — no window of FR-92а is up and
/// `[general].theme` is fixed to `Dark` — so an arm that followed the taskbar only through
/// `on_setting_change` would never get there. That is the claim «вне ворот», measured.
///
/// ⚠ The red «до» is measured before the arms were wired: the field stayed at the pushed
/// value and `modify_calls` stood still — `scratchpad-E86\red-before-T-86-2-arms.log`. The
/// mutant — the call taken out of the `WM_SETTINGCHANGE` arm again — is
/// `scratchpad-E86\mutant-T-86-2.log`.
#[test]
fn both_theme_arms_follow_the_taskbar_switch_outside_the_gate_of_t_13_20() {
    let window = TestWindow::new();
    let home = TestDir::new("darkbar_arms");
    let mut tray = install(&window, &home);
    let machine = theme::taskbar_is_light();
    let nowhere = LPARAM(0x2A2A);

    // The gate of T-13-20, shut on both halves.
    assert!(
        !settings::dialog_is_open() && !settings::about_is_open(),
        "no window of FR-92а on this thread"
    );

    let mut fixed = tray.config().clone();
    fixed.general.theme = ThemeSetting::Dark;
    tray.replace_config(fixed);

    for (name, message) in [
        ("WM_SETTINGCHANGE", WM_SETTINGCHANGE),
        ("WM_THEMECHANGED", WM_THEMECHANGED),
    ] {
        tray.follow_taskbar_theme_with(!machine);
        assert_eq!(
            tray.taskbar_is_light(),
            !machine,
            "pushed to the opposite of the machine's answer"
        );
        let before = tray.modify_calls();

        let reaction = tray.handle_message(message, WPARAM(0), nowhere);

        println!(
            "{name}: reaction {reaction:?}; taskbar light {} (machine {machine}); NIM_MODIFY \
             {before} -> {}",
            tray.taskbar_is_light(),
            tray.modify_calls()
        );

        assert_eq!(
            reaction,
            Reaction::Ignored,
            "{name} goes on to DefWindowProcW as before"
        );
        assert_eq!(
            tray.taskbar_is_light(),
            machine,
            "{name}: the arm re-read the switch and the field came back"
        );
        assert_eq!(
            tray.modify_calls(),
            before + 1,
            "{name}: one NIM_MODIFY for the changed answer"
        );

        let reaction = tray.handle_message(message, WPARAM(0), nowhere);

        assert_eq!(reaction, Reaction::Ignored);
        assert_eq!(tray.taskbar_is_light(), machine);
        assert_eq!(
            tray.modify_calls(),
            before + 1,
            "{name}: the same answer again costs nothing"
        );
    }
}

/// **Задача Т-33а-1, находка глазом пользователя: «размытая иконка в уведомлении».**
///
/// Причина, измеренная приборами `значок-резкость.ps1` и `красное-до-1-значок.log`: шар
/// уведомления оболочка рисует размером `SM_CXICON` (32 px при 96 DPI), а `announce` отдавал ей
/// значок области уведомлений — `SM_CXSMICON`, 16 px. Растянуть 16 в 32 без потери резкости
/// нельзя, и это арифметика, а не мнение.
///
/// Тест держит обе половины лечения: величина берётся у системы, а не написана числом, и она
/// не меньше малой — иначе «большой значок» перестал бы быть большим и никто бы не заметил.
#[test]
fn the_balloon_icon_is_the_large_metric_and_not_the_small_one() {
    // SAFETY: `GetSystemMetrics` reads a system-wide value and touches no memory of ours.
    let expected = unsafe { (GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CYICON)) };

    println!("SM_CXICON={} SM_CYICON={}", expected.0, expected.1);
    println!("large_icon_size()={:?}", tray::large_icon_size(None));
    println!("small_icon_size()={:?}", tray::small_icon_size(None));

    // ⚠ `None` — «без окна», то есть по экранному DC. Задача T-42-11 (находка 124б.2) сделала
    // обе мерки зависимыми от DPI МОНИТОРА, на котором стоит окно, — потому что в процессе
    // PerMonitorV2 `GetSystemMetrics` отвечает за 96 DPI, чем бы монитор ни был. Здесь окна
    // нет, оба ответа получены на одном и том же DPI, и потому сравнение с самой метрикой
    // по-прежнему законно: это тот же 96, что у `GetSystemMetrics` выше.
    assert_eq!(
        tray::large_icon_size(None),
        expected,
        "Т-33а-1: размер значка шара идёт от SM_CXICON и не написан числом"
    );

    assert!(
        tray::large_icon_size(None).0 > tray::small_icon_size(None).0,
        "Т-33а-1: большой значок обязан быть больше малого — иначе лечения нет"
    );
}

/// **Та же задача, вторая половина: чем именно `announce` просит большой значок.**
///
/// `NIIF_USER` без `NIIF_LARGE_ICON` означает «возьми `hIcon` записи», а это и есть малый
/// значок трея. Оба имени обязаны стоять рядом в `announce`, и `hBalloonIcon` обязан
/// заполняться — без него флаг просит несуществующее и оболочка снова берёт малый.
///
/// Нечувствителен к концам строк по той же причине, что и соседи.
#[test]
fn the_balloon_asks_for_the_large_icon_by_name() {
    let source = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("tray.rs"),
    )
    .expect("src\\tray.rs must be readable")
    .replace("\r\n", "\n");

    let announce = source
        .split_once("fn announce(&mut self, title: &str, body: &str) {")
        .expect("announce must be there")
        .1
        .split_once("\n    /// ")
        .map_or_else(String::new, |(body, _)| body.to_owned());

    println!("длина тела announce: {} знаков", announce.len());

    for needle in ["NIIF_LARGE_ICON", "hBalloonIcon", "NIIF_USER"] {
        assert!(
            announce.contains(needle),
            "Т-33а-1: `{needle}` обязан стоять в `announce` — без него шар снова берёт малый \
             значок"
        );
    }

    // NFR-13: отказ загрузки большого значка не должен отменять само уведомление.
    assert!(
        announce.contains("None => NIIF_USER"),
        "NFR-13: без большого значка уведомление уходит как прежде, а не молчит"
    );

    // И набор либо целиком есть, либо целиком отсутствует — иначе шар показал бы «активна»
    // большим значком, а «пауза» малым.
    assert_eq!(
        source.matches("struct BalloonIcons {").count(),
        1,
        "набор больших значков — один тип, и он один"
    );
}

/// The calls of this thread since `before` that went to the shell itself: some when the thread
/// goes to it, none when it is kept out — so that a test of the real shell cannot pass without
/// reaching it, and one kept out cannot reach it unseen (208.236 п. 6).
fn assert_the_road_of_the_shell(before: u32) {
    let calls = tray::shell_calls_on_this_thread() - before;
    let out = tray::this_thread_is_out_of_the_shell();

    println!("out of the shell: {out}; calls that reached it: {calls}");

    if out {
        assert_eq!(calls, 0, "a thread kept out of the shell must not reach it");
    } else {
        assert!(calls > 0, "a thread on the shell must really reach it");
    }
}

/// **The icon reaches the notification area** — the real shell, and so `#[ignore]`d: it leaves a
/// row under «Другие значки области уведомлений» for the path of this image (208.236 п. 6).
#[test]
#[ignore = "goes to the real shell and leaves a row of the notification area; run with --ignored"]
fn the_icon_reaches_the_notification_area() {
    let window = TestWindow::new();
    tray::keep_this_thread_out_of_the_shell(false);
    let home = TestDir::new("add");
    let before = tray::shell_calls_on_this_thread();
    let tray = install(&window, &home);

    println!(
        "NIM_ADD calls={} icon present={}",
        tray.add_calls(),
        tray.icon_present()
    );

    assert_eq!(
        tray.add_calls(),
        1,
        "installation issues exactly one NIM_ADD"
    );
    assert!(
        !tray::this_thread_is_out_of_the_shell(),
        "this test is about the shell itself"
    );
    assert_the_road_of_the_shell(before);
    assert!(
        tray.icon_present(),
        "Shell_NotifyIcon(NIM_ADD) must have succeeded with the shell running"
    );
}

/// FR-81: `TaskbarCreated` puts the icon back. Kept out of the shell in both batteries — the
/// reaction and the counts are the tray's — and on the real one under `--ignored`, where the
/// shell has to take the icon a second time (208.236 п. 6).
#[test]
fn taskbar_created_adds_the_icon_a_second_time() {
    taskbar_created_adds_the_icon_a_second_time_on(false);
}

/// [`taskbar_created_adds_the_icon_a_second_time`] on the real shell.
#[test]
#[ignore = "goes to the real shell and leaves a row of the notification area; run with --ignored"]
fn taskbar_created_adds_the_icon_a_second_time_on_the_real_shell() {
    taskbar_created_adds_the_icon_a_second_time_on(true);
}

fn taskbar_created_adds_the_icon_a_second_time_on(real_shell: bool) {
    let window = TestWindow::new();
    tray::keep_this_thread_out_of_the_shell(!real_shell);
    let home = TestDir::new("taskbar_created");
    let before = tray::shell_calls_on_this_thread();
    let mut tray = install(&window, &home);

    let message = tray.taskbar_created_message();
    assert_ne!(message, 0, "RegisterWindowMessageW must have succeeded");
    assert_eq!(tray.add_calls(), 1);

    // FR-81: this is the message the shell broadcasts when it restarts.
    let reaction = tray.handle_message(message, WPARAM(0), LPARAM(0));

    println!(
        "TaskbarCreated = {message}, reaction {reaction:?}, NIM_ADD calls now {}",
        tray.add_calls()
    );

    assert_eq!(reaction, Reaction::Handled(LRESULT(0)));
    assert_eq!(tray.add_calls(), 2, "FR-81: the icon is added again");
    assert!(
        tray.icon_present(),
        "and it is back in the notification area"
    );
    assert_the_road_of_the_shell(before);
}

// ---------------------------------------------------------------------------------------
// FR-83, FR-90, FR-101 — a refused update must not silence the icon. Finding Н22, task T-41-6
// ---------------------------------------------------------------------------------------

/// **Finding Н22, task T-41-6 (б) — the removal of FR-83 goes out whatever the flag says.**
///
/// `remove_icon` used to ask `icon_present` and leave if it said no. The flag can say no while
/// the shell still holds an icon — a refused `NIM_MODIFY` used to clear it, and a refused
/// `NIM_ADD` clears it still — and then the icon stayed in the notification area as a dead
/// thing the person could only get rid of by logging out.
///
/// The road here is the product's own and takes no mutation at all: FR-83 removes the icon and
/// clears the flag, and then FR-81's `TaskbarCreated` asks for the icon to be put back, which
/// goes through `readd_icon` → `remove_icon` → `add_icon`. With the flag down, that middle step
/// is exactly the one that used to be skipped.
///
/// ⚠ The red of this test was shown by **mutation**, because the counter it reads is new: the
/// early return was put back into `remove_icon` for one run, which gave `delete_calls` 1 where
/// 2 is asserted. Journal `scratchpad-E41\red-T-41-6-delete.log`; the mutation was removed
/// again.
///
/// Kept out of the shell in both batteries, like every tray of this file; on the real one under
/// `--ignored`, where the second delete is refused by the shell and must cost nothing
/// (208.236 п. 6).
#[test]
fn the_icon_is_removed_even_when_the_flag_says_there_is_nothing_to_remove() {
    the_icon_is_removed_even_when_the_flag_says_there_is_nothing_to_remove_on(false);
}

/// [`the_icon_is_removed_even_when_the_flag_says_there_is_nothing_to_remove`] on the real shell.
#[test]
#[ignore = "goes to the real shell and leaves a row of the notification area; run with --ignored"]
fn the_icon_is_removed_even_when_the_flag_says_there_is_nothing_to_remove_on_the_real_shell() {
    the_icon_is_removed_even_when_the_flag_says_there_is_nothing_to_remove_on(true);
}

fn the_icon_is_removed_even_when_the_flag_says_there_is_nothing_to_remove_on(real_shell: bool) {
    let window = TestWindow::new();
    tray::keep_this_thread_out_of_the_shell(!real_shell);
    let home = TestDir::new("icon_delete_unconditional");
    let before = tray::shell_calls_on_this_thread();
    let mut tray = install(&window, &home);

    assert!(
        tray.icon_present(),
        "the shell is up, so the icon went in — this test is about what happens after"
    );
    assert_eq!(tray.delete_calls(), 0, "and nothing has been removed yet");

    // FR-83: the cleanup. One removal, and the flag goes down with it.
    tray.shut_down();

    assert_eq!(tray.delete_calls(), 1, "FR-83 takes the icon off");
    assert!(!tray.icon_present(), "and the flag says it is gone");

    // FR-81: the shell says it has restarted. The flag is down, and the removal must go out
    // all the same — on the base commit this is where the dead icon was left behind.
    let message = tray.taskbar_created_message();
    assert_ne!(message, 0, "RegisterWindowMessageW must have succeeded");

    let reaction = tray.handle_message(message, WPARAM(0), LPARAM(0));

    println!(
        "TaskbarCreated with the flag down -> {reaction:?}; NIM_DELETE {} NIM_ADD {}",
        tray.delete_calls(),
        tray.add_calls()
    );

    assert_eq!(reaction, Reaction::Handled(LRESULT(0)));
    assert_eq!(
        tray.delete_calls(),
        2,
        "the removal goes out whatever the flag says — finding Н22"
    );

    // And the other half of the risk the task was given: an unconditional `NIM_DELETE` must not
    // break the re-add of FR-81. A delete of an icon that is not there fails, and a failure
    // there is NFR-13 and nothing more.
    assert_eq!(tray.add_calls(), 2, "FR-81 still puts the icon back");
    assert!(
        tray.icon_present(),
        "and it is really back — the extra delete cost nothing"
    );
    assert_the_road_of_the_shell(before);
}

/// **208.236 п. 6 — no tray of these tests reaches the shell.** A tray installed the way this
/// file installs one goes through every call of the notification area — `NIM_ADD` and
/// `NIM_SETVERSION` at installation, `NIM_MODIFY` of a pause, the delete-and-add of FR-81 and the
/// `NIM_DELETE` of FR-83 — and not one of them leaves the process. Before this, every run of the
/// file added a row under «Другие значки области уведомлений» for the path of its image
/// (208.226): 27 of them on the machine of the owner.
///
/// In the build that ships a request to stay out is not heard, and the trays of this file go to
/// the shell as before: there the test has nothing to guard — its other side is
/// [`the_build_that_ships_always_goes_to_the_shell`].
#[test]
#[cfg_attr(
    not(any(debug_assertions, feature = "testing")),
    ignore = "the build that ships goes to the shell: the_build_that_ships_always_goes_to_the_shell"
)]
fn the_trays_of_these_tests_never_reach_the_shell() {
    let window = TestWindow::new();
    let home = TestDir::new("out_of_the_shell");
    let before = tray::shell_calls_on_this_thread();
    let mut tray = install(&window, &home);

    tray.toggle_state();
    let message = tray.taskbar_created_message();
    let _ = tray.handle_message(message, WPARAM(0), LPARAM(0));
    tray.shut_down();

    println!(
        "NIM_ADD {}, NIM_MODIFY {}, NIM_DELETE {}; reached the shell {}",
        tray.add_calls(),
        tray.modify_calls(),
        tray.delete_calls(),
        tray::shell_calls_on_this_thread() - before
    );

    // The guard cannot pass on a tray that called nothing.
    assert_eq!(tray.add_calls(), 2, "installation and FR-81 add the icon");
    assert!(tray.modify_calls() >= 1, "the pause updates the icon");
    assert_eq!(tray.delete_calls(), 2, "FR-81 and FR-83 remove it");

    assert!(
        tray::this_thread_is_out_of_the_shell(),
        "the window of these tests keeps its thread out of the shell"
    );
    assert_eq!(
        tray::shell_calls_on_this_thread() - before,
        0,
        "a tray of these tests reached the shell — a row of the notification area for this image"
    );
}

/// **208.236 п. 6 — the build that ships always goes to the shell.** The rule of
/// [`tray::shell_may_be_left_out`] in all four builds: only `--release` without `testing` says no
/// — the one that reaches people, whose icon must be in the notification area whatever asked
/// otherwise. Then this very build, on a thread of its own: one that never asked is never out —
/// the threads of the program never ask — and one that asked is out exactly where the rule lets
/// it be.
#[test]
fn the_build_that_ships_always_goes_to_the_shell() {
    assert!(
        !tray::shell_may_be_left_out(false, false),
        "the build that ships (--release, no `testing`) must always go to the shell"
    );
    assert!(
        tray::shell_may_be_left_out(true, false),
        "the plain battery (debug) keeps its trays out"
    );
    assert!(
        tray::shell_may_be_left_out(true, true),
        "the battery of `testing` (debug) keeps its trays out"
    );
    assert!(
        tray::shell_may_be_left_out(false, true),
        "a build of `testing` with --release may keep them out"
    );

    let (fresh, asked) = std::thread::spawn(|| {
        let fresh = tray::this_thread_is_out_of_the_shell();
        tray::keep_this_thread_out_of_the_shell(true);
        (fresh, tray::this_thread_is_out_of_the_shell())
    })
    .join()
    .expect("the thread of the check");

    println!("a fresh thread out of the shell: {fresh}; after asking: {asked}");

    assert!(!fresh, "a thread that did not ask goes to the shell");
    assert_eq!(
        asked,
        tray::shell_may_be_left_out(cfg!(debug_assertions), cfg!(feature = "testing")),
        "a thread that asked is out exactly where the rule of this build lets it be"
    );
}

/// **Finding Н22, task T-41-6 (а) and (в) — a refused update does not clear the flag, and the
/// letters of FR-101 do not go silent with it.**
///
/// Swept over the source, because the shell cannot be made to refuse a `NIM_MODIFY` on a
/// machine where it is running, and a test that cannot reach the branch cannot speak for it.
/// What the sweep asserts is the shape of the three functions the finding names, and the shape
/// is the whole of the repair.
///
/// ⚠ **The positive control is measured, not assumed.** The same three claims over `7455732` —
/// the commit this stage began at — all three fail: the failure branch of `refresh_icon` carries
/// `self.icon_present = false`, and `remove_icon` opens with the early return. Journal
/// `scratchpad-E41\red-T-41-6-sweep.log`.
///
/// ⚠ A **behavioural** run behind a mutation is in the report as well: with the `NIM_MODIFY` of
/// `refresh_icon` forced to fail, the next `refresh_state_icon` still issues one and `announce`
/// still hands the shell a balloon — `scratchpad-E41\red-T-41-6-mutation.log`.
#[test]
fn a_refused_update_leaves_the_icon_and_the_letters_alone() {
    let source = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("tray.rs"),
    )
    .expect("src\\tray.rs must be readable")
    .replace("\r\n", "\n");

    let end = source
        .find("\n#[cfg(test)]\nmod tests {")
        .expect("src\\tray.rs must carry its unit tests at the end");
    let product = &source[..end];

    let body_of = |signature: &str| {
        let at = product
            .find(signature)
            .unwrap_or_else(|| panic!("{signature} must be in src\\tray.rs"));
        let rest = &product[at..];
        let stop = rest
            .find("\n    }")
            .expect("a method closes with a brace of its own");

        rest[..stop].to_owned()
    };

    // (а) The failure branch of the update counts and reports, and leaves the flag alone.
    let refresh = body_of("fn refresh_icon(&mut self) {");

    println!("--- refresh_icon ---\n{refresh}");

    assert!(
        refresh.contains("Shell_NotifyIconW(NIM_MODIFY"),
        "the sweep is reading the wrong function"
    );
    assert!(
        !refresh.contains("self.icon_present = false"),
        "a refused update must not clear the flag — that one line was three defects at once"
    );
    assert!(
        refresh.contains("self.modify_failures += 1"),
        "it is counted instead, which is what finding Н22 asks for"
    );
    assert!(
        refresh.contains("report_non_critical(\"Shell_NotifyIconW(NIM_MODIFY)\""),
        "and the line in the journal stays — NFR-13"
    );

    // (б) The removal asks nothing before it acts.
    let remove = body_of("fn remove_icon(&mut self) {");

    println!("--- remove_icon ---\n{remove}");

    assert!(
        remove.contains("Shell_NotifyIconW(NIM_DELETE"),
        "the sweep is reading the wrong function"
    );
    assert!(
        !remove.contains("if !self.icon_present"),
        "FR-83 removes the icon unconditionally — the flag is not evidence about the shell"
    );

    // (в) The balloon of FR-101 still guards on the flag, and that is right — what changed is
    // that a refused update no longer moves the flag.
    let announce = body_of("fn announce(&mut self, title: &str, body: &str) {");

    assert!(
        announce.contains("if !self.icon_present"),
        "no icon, no balloon: the shell has nowhere to put one"
    );
    assert!(
        announce.contains("self.announce_calls += 1"),
        "and the attempt is counted, so that «письма молчат» is a number and not an impression"
    );

    // The flag is written in exactly two places now, and both of them are about **adding**.
    let writes = product.matches("self.icon_present = ").count();

    println!("places that write icon_present: {writes}");

    assert_eq!(
        writes, 3,
        "two in `add_icon` — the refusal and the success — and one in `remove_icon`, which is \
         the only honest answer the flag has left: «удалось ли добавить значок»"
    );
}

#[test]
fn switching_the_state_reaches_the_icon_and_the_file() {
    // Task Т-13-7: `toggle_state` moves a process-wide counter now. See [`TOGGLE`].
    let _turn = toggle_turn();
    let window = TestWindow::new();
    let home = TestDir::new("toggle");
    let mut tray = install(&window, &home);

    assert!(
        tray.enabled(),
        "section 7 has `general.enabled` default to true"
    );

    tray.toggle_state();

    assert!(!tray.enabled());
    let after_first = fs::read_to_string(home.config()).expect("the file must have been written");
    println!("--- after the first switch ---\n{after_first}");
    assert!(after_first.contains("enabled = false"));

    tray.toggle_state();

    assert!(tray.enabled());
    let after_second = fs::read_to_string(home.config()).expect("the file must still be there");
    assert!(after_second.contains("enabled = true"));

    // The state that was written is the state that comes back.
    let (config, outcome) = settings::read_or_default(&home.config());
    assert!(outcome.is_ok());
    assert!(config.general.enabled);
}

/// ⭐ **Row 9 of the FR-10 table — «Приостановка программы пользователем … полный сброс +
/// обнуление памяти», task Т-13-7.**
///
/// # What was wrong
///
/// The row had no implementation. `Tray::toggle_state` changed the icon and the configuration,
/// `hook::set_active` was a single atomic store, and `buffer::reset` was called from
/// `app::park_buffer` and from nowhere else in the whole product — the audit of 2026-08-24,
/// direction *tests*. The coverage hole hid it: `tests\buffer.rs` claimed this row in a comment
/// and drove `recorder.reset()` by hand.
///
/// ⚠ **What the verdict of that finding narrows, and this test says out loud.** For this row the
/// wire is a **second** guarantee and not the only one: every real road to the menu entry crosses
/// a flush of its own — the tray icon is clicked with a mouse button (Raw Input, FR-13) or
/// reached with `Win+B`, the arrows and `Enter` (boundary keys of rows 1 and 3) — so the ring is
/// in practice already empty when the state moves, and a suspended program records nothing into
/// it either. For row 8, the session lock, nothing of the sort covers it and the wire is the
/// whole of the repair; that half is `tests\watchdog.rs`. This test is about the letter of FR-10
/// being met on purpose rather than by the side effect of somebody else's mechanism.
///
/// # Why the route is driven in two legs
///
/// The reason `the_session_lock_wipes_the_ring_and_the_unlock_does_not` gives at length: the ask
/// travels to the input thread by `PostMessageW`, and a test binary has no input window for it to
/// land at, so the send side is read as a count (`Counters::wipe_requests`) and the receive side
/// is then driven directly at the input window. Both halves of criterion 6 are here — the ring is
/// empty **and** the backing array is zeroed.
#[test]
fn the_pause_from_the_tray_asks_for_the_wipe_of_row_nine() {
    let _turn = toggle_turn();
    let window = TestWindow::new();
    let home = TestDir::new("pause-wipe");
    let mut tray = install(&window, &home);

    // `INPUT_WINDOW` — the cell `watchdog::is_input_window` reads, so that the far leg can be
    // driven. ⚠ No `WM_TIMER` and no `WM_APP_REHOOK` is sent while it is published: either would
    // reach `reinstall_hook` and install a live `WH_KEYBOARD_LL` hook in this process.
    let liveness =
        watchdog::start_liveness_timer(window.handle).expect("the liveness timer must start");

    buffer::install_recorder(Recorder::with_capacity(16));

    for time in [20_000, 20_001, 20_002] {
        press_into_the_buffer(time);
    }

    assert_eq!(buffer::len(), 3, "a half-typed word is in the ring");
    assert_eq!(
        non_zero_slots(),
        Some(3),
        "the positive control of SEC-02: the slots really do hold something now"
    );

    assert!(
        tray.enabled(),
        "section 7 has `general.enabled` default to true"
    );

    // ----- The user suspends the program -----
    let before_pause = watchdog::counters().wipe_requests;

    tray.toggle_state();

    assert!(!tray.enabled(), "FR-90: the program is suspended");
    assert_eq!(
        watchdog::counters().wipe_requests - before_pause,
        1,
        "FR-10 row 9: the pause asks the input thread for the wipe"
    );
    assert_eq!(
        buffer::len(),
        3,
        "the UI thread emptied nothing itself — the ring belongs to another thread"
    );

    // ----- The input thread answers -----
    assert_eq!(
        watchdog::handle_watchdog_message(window.handle, WM_APP_WIPE, WPARAM(0)),
        Some(LRESULT(0))
    );

    assert_eq!(buffer::len(), 0, "полный сброс");
    assert_eq!(
        non_zero_slots(),
        Some(0),
        "обнуление памяти — SEC-02, read off the backing array and not off the length"
    );

    // ----- Resuming is not a row of the table -----
    //
    // The mirror of `hook::set_active`, which asks for a fresh `CapsLock` on the opposite edge
    // (task T-13-4). FR-10 names «приостановка» and not its undoing, and there is nothing left in
    // the ring for a resumption to protect anyway.
    for time in [21_000, 21_001] {
        press_into_the_buffer(time);
    }

    let before_resume = watchdog::counters().wipe_requests;

    tray.toggle_state();

    assert!(tray.enabled(), "FR-90: the program is armed again");
    assert_eq!(
        watchdog::counters().wipe_requests - before_resume,
        0,
        "the resumption is not a flush rule and must not throw a word away"
    );
    assert_eq!(
        buffer::len(),
        2,
        "and what was typed while it was suspended is still there"
    );

    assert!(!hook::is_installed(), "no test here installs a hook");

    buffer::uninstall();
    drop(liveness);
}

/// One keystroke stamped `time` into the typing buffer of this thread — task Т-13-7.
///
/// The shape `tests\watchdog.rs` and `tests\buffer.rs` already use; `0x41` is `A`, an ordinary
/// character key, so the stroke is stored rather than treated as a flush of rows 1, 3 or 4.
fn press_into_the_buffer(time: u32) {
    buffer::record(KeyEvent {
        vk: 0x41,
        edge: Edge::Down,
        extra_info: 0,
        scan: 0x1E,
        flags: 0,
        time,
    });
}

/// How many slots of the backing array of this thread's buffer are not zero — task Т-13-7.
///
/// The SEC-02 reading of `tests\buffer.rs`, «явно перезаписывается нулями, а не просто помечается
/// пустым»: the whole array is examined, the free slots outside the live window included, so a
/// ring that was merely marked empty would fail here.
fn non_zero_slots() -> Option<usize> {
    buffer::with(|recorder| {
        recorder
            .slots()
            .iter()
            .filter(|slot| **slot != Stroke::ZEROED)
            .count()
    })
}

/// **Criterion 5 of task T-13-9, the half that is about the file.** A forged
/// `WM_APP_FAIL_SAFE` creates no configuration.
///
/// The audit's finding was not that the program could be suspended — it was that being
/// suspended by a stranger's message **wrote `general.enabled = false` to the disk**, because
/// the only way the tray offers to the "приостановлена" icon is `Tray::toggle_state` and that
/// method saves. So the measurement here is the directory, not an intention: `Tray::install_at`
/// reads and never writes, so `config.toml` does not exist when the message arrives, and a
/// write of any kind would make it appear.
///
/// ⚠ **What this measures and what it does not.** `tray::with_tray` answers `None` on every
/// thread that has no tray of its own, and a test thread is one of those, so the arm could not
/// have reached *this* tray even without the gate — the gate's own effect is measured in
/// `tests\hook.rs`, on `hook::is_active`, which is the half that was never thread-bound. What
/// this test adds is the fact the audit asked for, measured the way the task asks for it: after
/// a hundred forged messages the folder is still empty. The `toggle_state` at the end is the
/// positive control — it shows that a write really would have been seen.
#[test]
fn a_forged_fail_safe_message_leaves_no_configuration_behind() {
    // Task Т-13-7: `toggle_state` moves a process-wide counter now. See [`TOGGLE`].
    let _turn = toggle_turn();
    let window = TestWindow::new();
    let home = TestDir::new("forged-fail-safe");
    let mut tray = install(&window, &home);

    assert!(
        !hook::fail_safe(),
        "no callback of this process has panicked four times running, so the flag is down — \
         which is the state a forgery arrives in"
    );
    assert!(tray.enabled(), "and the icon says «активна»");
    assert_eq!(
        home.entries(),
        Vec::<String>::new(),
        "installing the tray reads the configuration and writes nothing"
    );

    let active_before = hook::is_active();

    for _ in 0..100 {
        let answered = hook::handle_input_message(hook::WM_APP_FAIL_SAFE, WPARAM(0), LPARAM(0));

        assert_eq!(
            answered,
            Some(LRESULT(0)),
            "the message stays one of ours: the list of `handle_input_message` is closed and \
             explicit (SEC-05), and a gate that refused it would hand it to DefWindowProcW"
        );
    }

    println!(
        "after 100 forged WM_APP_FAIL_SAFE: entries={:?} enabled={} hook::is_active={}",
        home.entries(),
        tray.enabled(),
        hook::is_active()
    );

    assert_eq!(
        home.entries(),
        Vec::<String>::new(),
        "SEC-05: a forged message must not write the configuration"
    );
    assert!(tray.enabled(), "and must not move the icon");
    assert_eq!(
        hook::is_active(),
        active_before,
        "and must not disarm the hook"
    );

    // The positive control: the same folder, watched the same way, does see a write.
    tray.toggle_state();

    println!("after one genuine toggle: entries={:?}", home.entries());

    assert_eq!(home.entries(), vec![CONFIG_FILE_NAME.to_owned()]);
    assert!(
        fs::read_to_string(home.config())
            .expect("the file must be readable")
            .contains("enabled = false")
    );
}

// ---------------------------------------------------------------------------------------
// Task T-13-6 — the tray acts on the outcome of the read
//
// The audit of 2026-08-24 found `install_at` writing «let _ = outcome;» and `save_config`
// writing the file unconditionally underneath it, so a configuration this build could not
// read, or one a newer build wrote, was replaced by defaults at the first toggle or at the
// shutdown FR-83 guarantees. These three tests are the three answers.
//
// ⚠ Every one of them installs the tray with `Tray::install_at` on a `TestDir` under `%TEMP%`,
// as every test in this file does. `Tray::install` — the one entry point that calls
// `settings::default_config_path`, and through it `%APPDATA%` — is never called from here.
// ---------------------------------------------------------------------------------------

/// **Acceptance point 5.** A malformed file is kept, byte for byte, before anything is written
/// over it.
///
/// The comparison is of bytes and not of length on purpose. Section 7 leaves the file editable
/// by hand and FR-92 gives `[buffer] capacity` no field in the dialog, so editing it by hand is
/// the only way to set one — which means the file holds a person's typing, comments and line
/// endings included. A copy that re-rendered "the part that parsed" would be the very loss this
/// answers: the sections below the stray bracket are exactly the ones the parser never reached.
#[test]
fn a_malformed_configuration_is_kept_before_anything_is_written_over_it() {
    // Task Т-13-7: `toggle_state` moves a process-wide counter now. See [`TOGGLE`].
    let _turn = toggle_turn();
    let window = TestWindow::new();
    let home = TestDir::new("malformed");

    // CRLF, a comment in Russian, a value in Russian, and a whole section the parser stops
    // before ever seeing. Nothing here survives a "write back what we understood".
    let original = "schema_version = 2\r\n\
                    # не трогать\r\n\
                    \r\n\
                    [general\r\n\
                    enabled = = true\r\n\
                    \r\n\
                    [exclusions]\r\n\
                    processes = [\"мой-редактор.exe\"]\r\n";
    fs::write(home.config(), original).expect("the malformed file must be writable");

    let mut tray = install(&window, &home);

    // The unreadable file is still untouched: reading decides nothing, saving does.
    assert_eq!(home.entries(), [CONFIG_FILE_NAME]);
    assert!(
        tray.enabled(),
        "the defaults of section 7 came back, which is what keeps the program running"
    );

    tray.toggle_state();

    let aside = settings::quarantine_path_for(&home.config());
    let kept = fs::read(&aside).expect("the malformed file must have been kept");

    println!(
        "{} bytes written by hand, {} bytes kept in {}",
        original.len(),
        kept.len(),
        aside.display()
    );

    assert_eq!(
        kept,
        original.as_bytes(),
        "the kept copy is not byte for byte what the person had"
    );

    // And a valid new configuration is beside it, carrying the switch that was just made.
    let (config, outcome) = settings::read_or_default(&home.config());
    assert!(
        outcome.is_ok(),
        "the new file must parse: {:?}",
        outcome.err()
    );
    assert!(
        !config.general.enabled,
        "FR-90: the switch reached the file"
    );
    assert_eq!(config.schema_version, settings::CURRENT_SCHEMA_VERSION);

    // Two files and no litter — the temporary of the atomic write is gone.
    assert_eq!(home.entries(), ["config.toml", "config.toml.bad"]);
}

/// **Acceptance point 6.** A file from a newer build is not written to once, and that includes
/// the shutdown of FR-83.
///
/// All four ways to a save are driven here — `toggle_state`, `set_autostart`, `replace_config`
/// and `shut_down` — because a ban that holds on three of them is not a ban. The state still
/// changes; it changes in memory, which is what a session on a file this build must not damage
/// looks like from the inside.
#[test]
fn a_configuration_from_a_newer_build_is_not_written_to_once() {
    // Task Т-13-7: `toggle_state` moves a process-wide counter now. See [`TOGGLE`].
    let _turn = toggle_turn();
    let window = TestWindow::new();
    let home = TestDir::new("from_future");

    let original = "schema_version = 99\r\n\
                    \r\n\
                    [general]\r\n\
                    enabled = false\r\n\
                    \r\n\
                    [something_added_in_schema_99]\r\n\
                    setting = \"kept\"\r\n";
    fs::write(home.config(), original).expect("the newer file must be writable");

    let before = fs::read(home.config()).expect("the newer file must be readable");
    let mut tray = install(&window, &home);

    assert!(
        !tray.enabled(),
        "the file was read: `enabled = false` came out of it"
    );

    // 1 of 4 — FR-90, «Приостановить».
    tray.toggle_state();
    assert!(
        tray.enabled(),
        "the state lives in memory and still changes"
    );
    assert_eq!(
        fs::read(home.config()).expect("the file must still be there"),
        before,
        "toggle_state wrote to a file it must not write to"
    );

    // 2 of 4 — FR-93, the check mark of the menu.
    tray.set_autostart(false);
    assert!(!tray.autostart());
    assert_eq!(
        fs::read(home.config()).expect("the file must still be there"),
        before,
        "set_autostart wrote to a file it must not write to"
    );

    // 3 of 4 — FR-92, «Применить» in the settings dialog.
    let mut replacement = tray.config().clone();
    replacement.buffer.capacity = 1024;
    replacement.general.language = settings::Language::En;
    tray.replace_config(replacement);
    assert_eq!(tray.config().buffer.capacity, 1024);
    assert_eq!(
        fs::read(home.config()).expect("the file must still be there"),
        before,
        "replace_config wrote to a file it must not write to"
    );

    // 4 of 4 — FR-83, the one path every exit of the program goes through.
    tray.shut_down();
    let after = fs::read(home.config()).expect("the file must still be there");

    println!(
        "{} bytes before the session, {} after it",
        before.len(),
        after.len()
    );

    assert_eq!(
        after, before,
        "FR-83 saved the configuration over a file it was required not to damage"
    );

    // Nothing was created beside it either: no `.bad`, no temporary of a half-finished write.
    assert_eq!(home.entries(), [CONFIG_FILE_NAME]);
}

/// **Acceptance point 7.** A readable file behaves exactly as it did before.
///
/// The two tests above change what happens to a file this build cannot use. This one is the
/// statement that they changed nothing else: an ordinary configuration is read, written back
/// on a toggle, keeps the fields the dialog never touches, and no copy is made of anything.
#[test]
fn a_readable_configuration_is_written_back_exactly_as_before() {
    // Task Т-13-7: `toggle_state` moves a process-wide counter now. See [`TOGGLE`].
    let _turn = toggle_turn();
    let window = TestWindow::new();
    let home = TestDir::new("readable");

    // `[buffer] capacity` is the field FR-92 gives no control for — the reason a person edits
    // this file by hand at all — so it is the right one to follow through a save.
    let original = "schema_version = 2\n\
                    \n\
                    [general]\n\
                    enabled = true\n\
                    \n\
                    [buffer]\n\
                    capacity = 512\n";
    fs::write(home.config(), original).expect("the configuration file must be writable");

    let mut tray = install(&window, &home);
    assert!(tray.enabled());
    assert_eq!(tray.config().buffer.capacity, 512);

    tray.toggle_state();

    let (config, outcome) = settings::read_or_default(&home.config());
    assert!(outcome.is_ok(), "the file must parse: {:?}", outcome.err());
    assert!(!config.general.enabled, "the switch reached the file");
    assert_eq!(
        config.buffer.capacity, 512,
        "a field the dialog does not show must survive a save"
    );

    assert_eq!(
        home.entries(),
        [CONFIG_FILE_NAME],
        "a readable file is not copied anywhere"
    );
}

/// **Т-29-2, сторож — перевёрнут задачей T-55-4 (Н27): «ОК» writes a configuration that changed,
/// and leaves an unchanged one where it is.**
///
/// Три сообщения о том, что смена языка «не доходит до диска» (вопросы 83.3 и 94.4, находка
/// м-Э29-1) all had the same shape: the file untouched, byte for byte and to the millisecond.
/// The obvious cause would have been a «write only when it changed» rule somewhere on the road
/// from the dialog to [`settings::write_to`], and task Т-29-2 kept such a rule out with this test —
/// the reports turned out to be readings of a broken instrument, and the stand of Э29 measured all
/// 296 «откуда → куда» cases writing the file.
///
/// **Task T-55-4 brought exactly such a rule in, on purpose** — finding Н27: a file printed afresh
/// from memory on every exit loses a person's comments at the first start. So the test holds both
/// halves of the new truth. The first half is the one Т-29-2 existed for, and it is unchanged: a
/// language the person picked **does** reach the file. The second is turned round: the file is
/// replaced by something else behind the tray's back, «ОК» is pressed on a dialog where nothing
/// changed, and the text put there stays — the tray compares with what it last knew the file to
/// hold, and nothing it holds differs from that.
///
/// ⚠ **The comparison is with what is on the disk, not with what was read at the start.** A tray
/// that compared with its first read would not save a person's way back: A → B → A would leave B
/// on the disk. The last half of this test is that way back, from a file the tray started on.
#[test]
fn a_changed_configuration_reaches_the_file_and_an_unchanged_one_leaves_it_alone() {
    let _turn = toggle_turn();
    let window = TestWindow::new();
    let home = TestDir::new("save-only-what-changed");

    // A current file, so that the tray starts on something it has read.
    settings::write_to(&home.config(), &settings::Config::default())
        .expect("the configuration must be writable");

    let mut tray = install(&window, &home);
    let first = tray.config().clone();

    // The first save: the language the person picked reaches the file.
    let mut chosen = first.clone();
    chosen.general.language = Language::De;
    tray.replace_config(chosen.clone());

    let written = fs::read_to_string(home.config()).expect("the file must be readable");
    assert!(
        written.contains("language = \"de\""),
        "the language of «ОК» must reach the file: {written}"
    );

    // Now the file says something else, and the tray does not know it.
    let meanwhile = "schema_version = 1\n\n[general]\nlanguage = \"en\"\nenabled = false\n";
    fs::write(home.config(), meanwhile).expect("the file must be writable");

    // The same configuration again — not a different one. This is «ОК» pressed on a dialog
    // where the person changed nothing.
    tray.replace_config(chosen.clone());

    assert_eq!(
        fs::read_to_string(home.config()).expect("the file must be readable"),
        meanwhile,
        "T-55-4: an unchanged configuration is not written — the text put there stays"
    );

    // The way back to what the tray read at the start. A tray that compared with its first read
    // would take this for «nothing changed» and leave the text above on the disk.
    tray.replace_config(first.clone());

    let (back, outcome) = settings::read_or_default(&home.config());

    assert!(outcome.is_ok(), "the file must parse: {:?}", outcome.err());
    assert_eq!(
        back.general.language, first.general.language,
        "the way back to the first choice is a change, and it reaches the file"
    );
    assert!(
        back.general.enabled,
        "and it was written whole, not patched field by field"
    );
    assert_eq!(
        back.schema_version,
        settings::CURRENT_SCHEMA_VERSION,
        "with the stamp of this build, not the one the intervening text carried"
    );

    assert_eq!(
        home.entries(),
        [CONFIG_FILE_NAME],
        "a readable file is written in place and copied nowhere"
    );
}

/// **Task T-55-4, finding Н27 — an unchanged configuration is left alone at shutdown.**
///
/// The file is printed afresh from memory whenever it is written — comments, the order of the
/// lines and the fields of a later schema do not survive a write — and until this task it was
/// written on **every** way out of the program, changed or not. Starting the product once was
/// enough to turn a file a person had commented into a machine's. Now the tray remembers what the
/// file holds and writes only when the configuration it lives by is different.
///
/// Both numbers are measured, because either alone cannot fail: a rewrite of an unchanged
/// configuration prints the very same bytes (premise П6 of the stage — 633 of 633, and a new time
/// on the file). The controls are the other two halves of the rule: a changed field is written,
/// and a file that needed a migration is written although nobody changed anything.
#[test]
fn an_unchanged_configuration_is_left_alone_at_shutdown() {
    let window = TestWindow::new();

    // A current file, printed by this very build — nothing in it asks for a migration.
    let home = TestDir::new("e55-unchanged");
    settings::write_to(&home.config(), &settings::Config::default())
        .expect("the configuration must be writable");

    let bytes_before = fs::read(home.config()).expect("the configuration must be readable");
    let time_before = fs::metadata(home.config())
        .and_then(|metadata| metadata.modified())
        .expect("the time of the file must be readable");

    // The clock of the file system ticks about every 15.6 ms, and a rewrite within the same tick
    // could honestly share the old time.
    std::thread::sleep(std::time::Duration::from_millis(100));

    drop(install(&window, &home));

    let bytes_after = fs::read(home.config()).expect("the configuration must still be there");
    let time_after = fs::metadata(home.config())
        .and_then(|metadata| metadata.modified())
        .expect("the time of the file must be readable");

    println!(
        "a start and an exit with nothing changed: bytes equal {}, time {time_before:?} -> \
         {time_after:?}",
        bytes_after == bytes_before
    );

    assert_eq!(
        bytes_after, bytes_before,
        "Н27: the bytes of an unchanged configuration are the ones on the disk"
    );
    assert_eq!(
        time_after, time_before,
        "Н27: and the file was not written at all — not even its time moved"
    );
    assert_eq!(
        home.entries(),
        [CONFIG_FILE_NAME],
        "and nothing was left beside it"
    );

    // The control: one field changed, and the file is written.
    let mut tray = install(&window, &home);
    let mut changed = tray.config().clone();
    changed.buffer.capacity = 1024;
    tray.replace_config(changed);
    drop(tray);

    let (read, _) = settings::read_or_default(&home.config());

    assert_eq!(
        read.buffer.capacity, 1024,
        "a changed field reaches the file"
    );

    // The control: a file that needed a migration is written although nobody changed anything —
    // otherwise the migration would never reach the disk.
    let old = TestDir::new("e55-unchanged-migrated");
    fs::write(
        old.config(),
        "schema_version = 2\r\n\r\n[general]\r\nenabled = true\r\n",
    )
    .expect("the old file must be writable");

    drop(install(&window, &old));

    let (migrated, outcome) = settings::read_or_default(&old.config());

    assert_eq!(
        outcome.ok(),
        Some(settings::ReadOutcome::Current),
        "the migration reached the disk: the file reads as current now"
    );
    assert_eq!(migrated.schema_version, settings::CURRENT_SCHEMA_VERSION);
}

/// **Task T-55-5 through the tray: the sweep runs where the configuration is read.** A temporary an
/// interrupted write left beside the file is gone once the tray is up; the kept copy of an
/// unreadable file beside it stays.
#[test]
fn the_start_of_the_tray_sweeps_an_abandoned_temporary() {
    let window = TestWindow::new();
    let home = TestDir::new("e55-sweep");
    current_file_saying(&home, true);

    fs::write(
        home.config().with_file_name("config.toml.31337.tmp"),
        "half of a write",
    )
    .expect("the temporary must be writable");
    fs::write(settings::quarantine_path_for(&home.config()), "kept")
        .expect("the kept copy must be writable");

    let tray = install(&window, &home);
    let entries = home.entries();

    drop(tray);

    println!("after the start: {entries:?}");

    assert_eq!(
        entries,
        ["config.toml", "config.toml.bad"],
        "Т8: the temporary is swept at the start, and the kept copy stays"
    );
}

/// **Task T-55-6 through the tray — a file that cannot be read is left alone for the session.** The
/// tray starts on a `config.toml` held open by another program: the policy is `NotRead`, the
/// journal says so under a name of its own, and neither a change of a setting nor the shutdown of
/// FR-83 writes or moves anything — no `.bad`, and the bytes are still the person's.
#[test]
fn a_tray_on_a_file_that_cannot_be_read_writes_nothing_and_moves_nothing() {
    use std::os::windows::fs::OpenOptionsExt;

    const NOT_READ: &str = "configuration file not read";

    let window = TestWindow::new();
    let home = TestDir::new("e55-not-read");
    current_file_saying(&home, false);
    let before = fs::read(home.config()).expect("the configuration must be readable");

    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(home.config())
        .expect("the configuration must open");

    let notes_before = diag::render().matches(NOT_READ).count();
    let mut tray = install(&window, &home);
    let notes_after = diag::render().matches(NOT_READ).count();
    let policy = tray.save_policy();

    // A change of a setting — the defaults came back with `autostart = true` — and then FR-83.
    tray.set_autostart(false);
    drop(tray);

    drop(held);

    println!(
        "a tray on a held file: {policy:?}, journal lines {notes_before} -> {notes_after}, \
         entries {:?}",
        home.entries()
    );

    assert_eq!(
        policy,
        settings::SavePolicy::NotRead,
        "решение 120.1: the tray lives on a file that could not be read, not on a damaged one"
    );
    assert_eq!(
        notes_after,
        notes_before + 1,
        "and the journal names it, once"
    );
    assert_eq!(
        fs::read(home.config()).expect("the configuration must still be there"),
        before,
        "neither the change nor the shutdown wrote anything"
    );
    assert_eq!(
        home.entries(),
        [CONFIG_FILE_NAME],
        "and nothing was moved aside"
    );
}

/// **Task T-55-7 through the tray — one bad number is one line of the journal, and the rest of the
/// file is the program's.** The file carries a hotkey a person chose and a capacity of `-1`: the
/// tray lives by `F9` and by the default capacity, the policy is `Allowed` rather than quarantine,
/// the journal says once that a field was read as its default, and the file is not rewritten — the
/// person's typo stays where the person can see it (task T-55-4).
#[test]
fn a_tray_on_a_file_with_one_bad_number_keeps_everything_else() {
    const DEFAULTED: &str = "configuration field read as its default";

    let window = TestWindow::new();
    let home = TestDir::new("e55-soft");

    fs::write(
        home.config(),
        format!(
            "schema_version = {}\r\n\r\n[hotkey]\r\nkey = \"F9\"\r\n\r\n[buffer]\r\ncapacity = -1\r\n",
            settings::CURRENT_SCHEMA_VERSION
        ),
    )
    .expect("the configuration must be writable");
    let before = fs::read(home.config()).expect("the configuration must be readable");

    let notes_before = diag::render().matches(DEFAULTED).count();
    let tray = install(&window, &home);
    let notes_after = diag::render().matches(DEFAULTED).count();

    let policy = tray.save_policy();
    let key = tray.config().hotkey.key.clone();
    let capacity = tray.config().buffer.capacity;

    drop(tray);

    println!(
        "one bad number: {policy:?}, key {key}, capacity {capacity}, journal lines {notes_before} \
         -> {notes_after}"
    );

    assert_eq!(
        policy,
        settings::SavePolicy::Allowed,
        "решение 120.2: a file with one bad number is not damage"
    );
    assert_eq!(key, "F9", "and everything else in it is the program's");
    assert_eq!(
        capacity, 256,
        "the bad number is the default of its own field"
    );
    assert_eq!(
        notes_after,
        notes_before + 1,
        "and the journal says so, once"
    );
    assert_eq!(
        fs::read(home.config()).expect("the configuration must still be there"),
        before,
        "and the file is not rewritten: the typo stays where the person can see it"
    );
}

/// **Task T-55-9, finding Н67 — with no `%APPDATA%` the tray lives by the configuration of a first
/// run.** Nothing was read, which is exactly the first run `Config::for_a_first_run` exists for;
/// until this task the tray took the bare defaults and their hard `ru`.
///
/// ⚠ On a machine whose Windows is Russian the behavioural half cannot fail — the system answers
/// `ru`, the very default of section 7 — so the half that can is the source: the `None` arm of the
/// read in `Tray::install_at` names `Config::for_a_first_run()`.
#[test]
fn a_tray_with_no_appdata_lives_by_the_configuration_of_a_first_run() {
    let window = TestWindow::new();
    let product = ProductImage::open();
    let tray = Tray::install_at(window.handle, product.instance(), None)
        .expect("the tray must install: the icons are in the product binary's resources");

    let lives_by = tray.config().clone();

    drop(tray);

    assert_eq!(
        lives_by,
        settings::Config::for_a_first_run(),
        "Н67: nothing was read, so this is a first run"
    );

    let source = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("tray.rs"),
    )
    .expect("src\\tray.rs must be readable")
    .replace("\r\n", "\n");

    let at = source
        .find("SavePolicy::Allowed, None),")
        .expect("the `None` arm of the read must be in src\\tray.rs");
    let start = source[..at].rfind('\n').map_or(0, |line| line + 1);
    let arm = &source[start..at];

    assert!(
        arm.contains("Config::for_a_first_run()"),
        "Н67: the `None` arm must build the configuration of a first run: {arm}"
    );
}

// ---------------------------------------------------------------------------------------
// Task T-13-24 — «Применить» does not write an autostart the registry refused
//
// The audit of 2026-08-24 read the comment standing over the FR-93 half of `apply_settings`
// — «FR-93 first: if the registry refuses, the file is not made to claim otherwise» — and
// then the line under it: there was no early return and nothing in its place, so
// `Tray::replace_config` saved the very `general.autostart` the `Run` key had just refused.
// The file, the check mark of FR-91 and the dialog of FR-92 then all claimed an autostart the
// system does not have.
//
// The repair is **one field stepping back, not the operation being given up**: «Применить»
// carries everything the user changed in the dialog, and a refusal from the registry says
// nothing about the hotkey, the layouts or the exclusions. Both halves of that sentence are
// measured below, in one test, by the bytes in the folder.
//
// ⚠ **The registry is a seam here and never the real key.** `settings::set_autostart` writes —
// or deletes — the `HKCU\…\CurrentVersion\Run` value of whoever is running the tests (FR-93),
// which is why `tests\tray.rs` has never fired `CMD_AUTOSTART` with the gate open (task
// T-13-14 says so in its own block above). The refusing branch is nevertheless the whole
// point of this task, so `tray::apply_settings_via` takes the registry write as an argument
// and these tests hand in a closure. Every one of them reads `settings::autostart_value()`
// before and after and asserts the machine's own value never moved.
//
// The `%APPDATA%` rule of this file holds as everywhere: every tray is attached with
// `tray::attach_at` on a `TestDir` under `%TEMP%`.
//
// ⚠ `general.enabled` is deliberately left alone by all four tests. `app::publish_configuration`
// hands it to `hook::set_active`, which is process-wide, and the tests of this binary run on
// parallel threads — `a_forged_fail_safe_message_leaves_no_configuration_behind` reads
// `hook::is_active()` before and after its own work. Changing anything else is free; changing
// that one field would be reaching across into another test.
//
// ⛔ **Leaving the field alone was not enough — debt Э92-Б-1, stage Э96.** A test process starts
// with the hook disarmed (`hook::DEFAULT_ACTIVE` is `false`), so the first publication flips the
// flag even when the field says what it always says. Every test here that publishes takes
// [`TOGGLE`] for that reason; see the note at the lock.
// ---------------------------------------------------------------------------------------

/// The configuration the user is supposed to have produced in the dialog: the autostart turned
/// the other way round, and four unrelated settings changed with it.
///
/// The four are chosen to land in four different sections of section 7 and to be visible in the
/// file as text, so that "everything else survived" is read out of the bytes rather than
/// inferred.
fn dialog_produced(from: &settings::Config, autostart: bool) -> settings::Config {
    let mut asked = from.clone();

    asked.general.autostart = autostart;
    asked.general.language = settings::Language::En;
    asked.hotkey.key = "F9".to_owned();
    asked.replacement.inter_event_delay_ms = 7;
    asked.exclusions.processes = vec!["мой-редактор.exe".to_owned()];

    asked
}

/// Asserts that the four unrelated changes of [`dialog_produced`] are all in `text`.
fn assert_the_other_changes_are_in(text: &str) {
    for needle in [
        "language = \"en\"",
        "key = \"F9\"",
        "inter_event_delay_ms = 7",
        "мой-редактор.exe",
    ] {
        assert!(
            text.contains(needle),
            "a refusal from the registry says nothing about the rest of the dialog: `{needle}` \
             must be in the file"
        );
    }
}

/// **Criterion 5 of task T-13-24, and both of its facts in one test.** The registry refuses,
/// and the file that is written carries the **previous** `general.autostart` together with
/// **every other** change the user made.
///
/// Measured by the content of `config.toml` — the text, and then the same text read back
/// through the product's own reader — because the finding was about what the file claims and
/// an intention read out of the source would not have caught it.
#[test]
fn a_refused_run_key_keeps_the_autostart_of_the_file_and_stores_every_other_change() {
    // Task Т-31-1: `dialog_produced` asks for `language = "en"`, and «Применить» now publishes
    // the locale — see [`LOCALE`].
    let _locale = locale_turn();
    // Debt Э92-Б-1: «Применить» publishes `general.enabled` too — see [`TOGGLE`].
    let _turn = toggle_turn();
    let window = TestWindow::new();
    let home = TestDir::new("registry-refused");
    let _attached = attach_ui(&window, &home);

    // The `Run` value of whoever is running this, read and never written — FR-93.
    let registry_before = settings::autostart_value();

    let in_force = live(Tray::autostart);

    assert!(
        in_force,
        "section 7 has `general.autostart` default to true, and no file was read"
    );
    assert_eq!(
        home.entries(),
        Vec::<String>::new(),
        "attaching the tray reads the configuration and writes nothing"
    );

    // The user turned the autostart off and changed four other things beside it.
    let asked = dialog_produced(&live(|tray| tray.config().clone()), !in_force);

    assert!(
        asked.general.enabled,
        "`general.enabled` stays where it is — see the note at the head of this block"
    );

    let handed = Cell::new(None);

    tray::apply_settings_via(&asked, |wanted| {
        handed.set(Some(wanted));
        Err(WinError::from(ERROR_ACCESS_DENIED))
    });

    assert_eq!(
        handed.get(),
        Some(!in_force),
        "FR-93 is attempted first and with the value the user asked for — the file steps back \
         only because the registry said no, not instead of asking it"
    );

    let text = fs::read_to_string(home.config()).expect("the configuration must have been saved");

    println!("--- config.toml after a refused Run key ---\n{text}");

    // Fact one: the refused field did not reach the file.
    assert!(
        text.contains("autostart = true"),
        "the file must carry the autostart that is really in force"
    );
    assert!(
        !text.contains("autostart = false"),
        "and must not carry the one the registry refused — this is the finding"
    );

    // Fact two: everything else did.
    assert_the_other_changes_are_in(&text);

    // The same two facts through the product's own reader, so that they are facts about the
    // configuration and not about a substring.
    let (stored, outcome) = settings::read_or_default(&home.config());

    assert!(outcome.is_ok(), "the file must parse: {:?}", outcome.err());
    assert_eq!(
        stored.general.autostart, in_force,
        "the refused field is the one the file already had"
    );
    assert_eq!(stored.general.language, settings::Language::En);
    assert_eq!(stored.hotkey.key, "F9");
    assert_eq!(stored.replacement.inter_event_delay_ms, 7);
    assert_eq!(stored.exclusions.processes, vec!["мой-редактор.exe"]);

    // Memory agrees with the file, so the check mark of FR-91 shows what is true.
    assert_eq!(
        live(Tray::autostart),
        in_force,
        "the tray holds the value the file holds"
    );
    assert_eq!(live(|tray| tray.config().hotkey.key.clone()), "F9");

    // No litter, and the real registry was never asked anything.
    assert_eq!(home.entries(), vec![CONFIG_FILE_NAME.to_owned()]);
    assert_eq!(
        settings::autostart_value(),
        registry_before,
        "FR-93: the `Run` key of the person running this test is untouched"
    );
}

/// **Criterion 6 of task T-13-24.** The registry accepts, and everything is saved exactly as it
/// was before this task — the autostart included.
///
/// The positive control of the test above: it shows that the file really does follow the check
/// box when there is nothing to step back from, so the assertion up there is about the refusal
/// and not about a value that could never have been written anyway.
#[test]
fn an_accepted_run_key_stores_the_autostart_the_user_asked_for() {
    // Task Т-31-1 — see [`LOCALE`].
    let _locale = locale_turn();
    // Debt Э92-Б-1 — see [`TOGGLE`].
    let _turn = toggle_turn();
    let window = TestWindow::new();
    let home = TestDir::new("registry-accepted");
    let _attached = attach_ui(&window, &home);

    let registry_before = settings::autostart_value();
    let in_force = live(Tray::autostart);

    assert!(in_force);

    let asked = dialog_produced(&live(|tray| tray.config().clone()), !in_force);
    let handed = Cell::new(None);

    tray::apply_settings_via(&asked, |wanted| {
        handed.set(Some(wanted));
        Ok(())
    });

    assert_eq!(handed.get(), Some(!in_force));

    let text = fs::read_to_string(home.config()).expect("the configuration must have been saved");

    println!("--- config.toml after an accepted Run key ---\n{text}");

    assert!(
        text.contains("autostart = false"),
        "an accepted write is the ordinary road, and the file follows the check box down it"
    );
    assert_the_other_changes_are_in(&text);

    assert_eq!(
        live(Tray::autostart),
        !in_force,
        "and the check mark of FR-91 follows it too"
    );

    assert_eq!(home.entries(), vec![CONFIG_FILE_NAME.to_owned()]);
    assert_eq!(
        settings::autostart_value(),
        registry_before,
        "FR-93: still nothing of the real `Run` key was touched — the seam is the whole of it"
    );
}

/// **Criterion 7 of task T-13-24.** The disagreement stays visible: the dialog goes on reading
/// the registry for itself.
///
/// The audit's own caveat, and it is existing behaviour this task must not break. The state
/// line of the dialog is formatted from [`settings::autostart_value`] — the registry — while
/// the check box is drawn from `general.autostart` — the file. They are read from two places on
/// purpose, so that a value somebody removed by hand is visible rather than merely wrong. After
/// a refused apply the two are exactly as independent as they were: the file was corrected, and
/// the registry answer the dialog prints is the machine's own and did not move.
#[test]
fn a_refused_apply_leaves_the_two_readings_of_fr93_independent() {
    // Task Т-31-1 — see [`LOCALE`].
    let _locale = locale_turn();
    // Debt Э92-Б-1 — see [`TOGGLE`].
    let _turn = toggle_turn();
    let window = TestWindow::new();
    let home = TestDir::new("registry-disagreement");
    let _attached = attach_ui(&window, &home);

    let registry_before = settings::autostart_value();
    let registered_before = settings::autostart_registered();
    let in_force = live(Tray::autostart);

    let asked = dialog_produced(&live(|tray| tray.config().clone()), !in_force);

    tray::apply_settings_via(&asked, |_| Err(WinError::from(ERROR_ACCESS_DENIED)));

    println!(
        "after a refused apply: file/check-box autostart={} registry={:?} registered={}",
        live(Tray::autostart),
        settings::autostart_value(),
        settings::autostart_registered()
    );

    assert_eq!(
        settings::autostart_value(),
        registry_before,
        "the source the dialog's state line is formatted from is the registry, and this task \
         does not write to it"
    );
    assert_eq!(
        settings::autostart_registered(),
        registered_before,
        "nor does it change the answer that line prints"
    );

    // Two readings, two sources. The check box of the dialog and the check mark of FR-91 are
    // drawn from the configuration; the state line is formatted from the registry. This apply
    // corrected the first and asked nothing of the second, and the file the user is left with
    // says what the system says rather than what the check box was clicked to.
    assert_eq!(live(Tray::autostart), in_force);
    assert_eq!(
        fs::read_to_string(home.config())
            .expect("the configuration must have been saved")
            .contains("autostart = true"),
        in_force,
        "the file follows what is in force, and the dialog goes on showing the registry beside \
         it — the disagreement is visible rather than hidden"
    );
}

/// **The two mechanisms decide different questions — task T-13-24 against task T-13-6.**
///
/// This task decides **what** is stored; [`Tray::save_config`] decides **whether** the file may
/// be written at all. Driven together on the one configuration where the second says no: a file
/// from a newer schema, which puts the session into `SavePolicy::Forbidden` for good.
///
/// Neither shadows the other. The file is not touched — that is T-13-6's answer and it is
/// unchanged — and the configuration in memory carries the previous autostart with every other
/// change of the dialog, which is this task's answer and it is reached all the same.
#[test]
fn the_step_back_and_the_save_policy_of_t_13_6_answer_different_questions() {
    // Task Т-31-1 — see [`LOCALE`].
    let _locale = locale_turn();
    // Debt Э92-Б-1 — see [`TOGGLE`].
    let _turn = toggle_turn();
    let window = TestWindow::new();
    let home = TestDir::new("refused-and-forbidden");

    // Schema 99: `read_or_default` answers `FromNewerSchema`, and nothing may be written this
    // session — not by a toggle, not by an apply, not by the shutdown of FR-83.
    let original = "schema_version = 99\r\n\
                    \r\n\
                    [general]\r\n\
                    enabled = true\r\n\
                    autostart = true\r\n\
                    \r\n\
                    [something_added_in_schema_99]\r\n\
                    setting = \"kept\"\r\n";
    fs::write(home.config(), original).expect("the newer file must be writable");

    let before = fs::read(home.config()).expect("the newer file must be readable");
    let attached = attach_ui(&window, &home);

    let registry_before = settings::autostart_value();
    let in_force = live(Tray::autostart);

    assert!(
        in_force,
        "the file was read: `autostart = true` came out of it"
    );

    let asked = dialog_produced(&live(|tray| tray.config().clone()), !in_force);

    // Task T-55-2, решение 120.4 (ж): under `Forbidden` the registry is not asked at all. The
    // closure still answers `Err`, as it did when this test was written for task T-13-24, and now
    // it also counts — so that "not asked" is a number rather than an absence of evidence.
    let registry_asked = Cell::new(0u32);
    // Counted rather than looked for: the ring is the process's, and a neighbour may have left the
    // same name in it already.
    let notes_before = diag::render()
        .matches("autostart change suppressed")
        .count();

    tray::apply_settings_via(&asked, |_| {
        registry_asked.set(registry_asked.get() + 1);
        Err(WinError::from(ERROR_ACCESS_DENIED))
    });

    println!(
        "under SavePolicy::Forbidden: registry asked {} times, entries={:?} autostart={} hotkey={}",
        registry_asked.get(),
        home.entries(),
        live(Tray::autostart),
        live(|tray| tray.config().hotkey.key.clone())
    );

    assert_eq!(
        registry_asked.get(),
        0,
        "решение 120.4 (ж), task T-55-2: a session on a file from a newer schema asks the `Run` key \
         nothing, so the autostart below stays where it was without a refusal to step back from"
    );
    assert_eq!(
        diag::render()
            .matches("autostart change suppressed")
            .count(),
        notes_before + 1,
        "and «Применить» says so in the journal: the dialog asked for a change of autostart that \
         the program withheld"
    );

    // T-13-6's answer, unchanged.
    assert_eq!(
        fs::read(home.config()).expect("the file must still be there"),
        before,
        "«Применить» wrote to a file this build was told not to write to"
    );
    assert_eq!(
        home.entries(),
        vec![CONFIG_FILE_NAME.to_owned()],
        "and left no `.bad` and no temporary of a half-finished write beside it"
    );

    // This task's answer, reached all the same — in memory, which is where a session on a file
    // this build must not damage keeps its state.
    assert_eq!(
        live(Tray::autostart),
        in_force,
        "the refused field stepped back in memory too — the check mark of FR-91 does not lie \
         merely because the file is off limits"
    );
    assert_eq!(live(|tray| tray.config().hotkey.key.clone()), "F9");
    assert_eq!(
        live(|tray| tray.config().general.language),
        settings::Language::En
    );

    assert_eq!(settings::autostart_value(), registry_before);

    // The shutdown of FR-83 is still forbidden to write, and the tray is taken out here rather
    // than at the end of the scope so that the assertion below is about that and not about the
    // order the locals are dropped in.
    drop(attached);

    assert_eq!(
        fs::read(home.config()).expect("the file must still be there"),
        before,
        "FR-83 saved the configuration over a file it was required not to damage"
    );
}

/// **Criterion 8 of task T-13-24 — the comment and the code say the same thing.**
///
/// Swept over the source for the reason the two neighbouring sweeps of this file state: what a
/// test can drive is the behaviour, and what it cannot drive is the *shape*. The behaviour is
/// measured three tests up; this is the statement that the promise is still written where the
/// code keeps it, that the read of the value that steps back happens before the write that
/// would destroy it, and that exactly one field steps back.
///
/// Insensitive to line endings by construction — `.gitattributes` declares `* text=auto
/// eol=crlf`, so a fresh worktree holds this file in CRLF while the index holds LF.
#[test]
fn the_promise_over_the_registry_write_is_kept_by_the_code_under_it() {
    let source = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("tray.rs"),
    )
    .expect("src\\tray.rs must be readable")
    .replace("\r\n", "\n");

    let at = source
        .find("pub fn apply_settings_via(")
        .expect("apply_settings_via must be in this file");
    let body = &source[at..];
    let end = body.find("\n}").expect("a function closes with its brace");
    let body = &body[..end];

    println!("--- apply_settings_via ---\n{body}");

    // The promise, word for word as the audit quoted it.
    let promise = body
        .find("// FR-93 first: if the registry refuses, the file is not made to claim otherwise.")
        .expect("the promise of FR-93 must still stand over the registry write");
    let read = body
        .find("let in_force = with_tray(")
        .expect("the value that steps back must be read out of the tray");
    let refusal = body
        .find("if let Err(error) = write_run_key(")
        .expect("the registry answer must be examined — NFR-13");
    let step_back = body
        .find("stored.general.autostart = in_force;")
        .expect("and a refusal must put the previous value back");
    let save = body
        .find("tray.replace_config(stored")
        .expect("what is saved must be the corrected configuration and not the argument");

    assert!(
        read < refusal,
        "the previous value is read before anything is written, because `replace_config` is \
         what overwrites it"
    );
    assert!(
        promise < refusal && refusal < step_back && step_back < save,
        "the promise stands over the refusal, the step back is inside it, and the save comes \
         after both"
    );

    // One field, and the operation is not abandoned. This is what the repair is.
    assert_eq!(
        body.matches("stored.general.").count(),
        1,
        "exactly one field of the configuration steps back"
    );
    assert!(
        !body.contains("return"),
        "and the rest of the dialog is not thrown away with it — a bare `return` here would \
         lose the hotkey, the layouts and the exclusions the same «Применить» carries"
    );

    // The twin does return, and that is not a contradiction: its whole operation is the one
    // field, so skipping the field and giving up the operation are the same act. Since task
    // T-55-2 the twin's body is the seam `toggle_autostart_via`, and the menu entry hands it the
    // real registry write — both halves are read here.
    let at = source
        .find("pub fn toggle_autostart_via(")
        .expect("toggle_autostart_via must be in this file");
    let twin = &source[at..];
    let end = twin.find("\n}").expect("a function closes with its brace");
    let twin = &twin[..end];

    assert!(
        twin.contains("app::report_non_critical(\"RegSetValueExW\", &error);")
            && twin.contains("return;"),
        "the twin of FR-93 keeps the rule the way it always has"
    );

    let at = source
        .find("fn toggle_autostart() {")
        .expect("toggle_autostart must be in this file");
    let door = &source[at..];
    let end = door.find("\n}").expect("a function closes with its brace");

    assert!(
        door[..end].contains("toggle_autostart_via(settings::set_autostart)"),
        "the check mark of FR-91 must hand in `settings::set_autostart`, the one function that \
         writes the `Run` key of FR-93"
    );

    // And the product itself goes through the seam with the real registry write in its hand —
    // the seam is a way in for the tests, never a way round FR-93 for «Применить».
    let at = source
        .find("fn apply_settings_in_force(config: &Config) {")
        .expect("apply_settings_in_force must be in this file");
    let entry = &source[at..];
    let end = entry.find("\n}").expect("a function closes with its brace");
    let entry = &entry[..end];

    println!("--- apply_settings ---\n{entry}");

    assert!(
        entry.contains("apply_settings_via(config, settings::set_autostart)"),
        "«Применить» must hand in `settings::set_autostart`, which is the one function that \
         writes the `Run` key of FR-93"
    );
}

// ---------------------------------------------------------------------------------------
// Task T-55-1, решение 120.4 — autostart for real: every start makes the `Run` key agree with
// the configuration
// ---------------------------------------------------------------------------------------
//
// ⚠ **The registry is a seam here too, and never the real key** — the rule of the T-13-24 block
// above. `tray::attach_at_via` takes the guard of (е), the reading of the value and its write as
// arguments; every test below hands in closures that count what they were asked, and the first
// one reads `settings::autostart_value()` before and after to show the machine's own value never
// moved. The product goes through `tray::attach_at`, which hands in the real three — the last test
// of the block reads that out of the source.

/// What the start-up reconciliation asked of a registry that was handed in — task T-55-1.
#[derive(Default)]
struct RunKeyAsked {
    /// How many times the value was read.
    reads: Cell<u32>,
    /// Every write, in order, with the state it asked for.
    writes: RefCell<Vec<bool>>,
}

/// Attaches a tray through the seam of решение 120.4 (б): a registry that holds `value`, answers
/// every write with success — or with `ERROR_ACCESS_DENIED` when `refuse` — and counts.
fn attach_with_run_key(
    window: &TestWindow,
    config_path: Option<PathBuf>,
    may_register: bool,
    value: Option<String>,
    refuse: bool,
    asked: &RunKeyAsked,
) -> Attachment {
    let product = ProductImage::open();

    tray::attach_at_via(
        window.handle,
        product.instance(),
        config_path,
        may_register,
        || {
            asked.reads.set(asked.reads.get() + 1);
            value
        },
        |wanted| {
            asked.writes.borrow_mut().push(wanted);

            if refuse {
                Err(WinError::from(ERROR_ACCESS_DENIED))
            } else {
                Ok(())
            }
        },
    )
    .expect("the tray must attach: the icons are in the product binary's resources")
}

/// A current file of section 7 that says `autostart = {autostart}` and nothing else.
fn current_file_saying(home: &TestDir, autostart: bool) {
    fs::write(
        home.config(),
        format!(
            "schema_version = {}\r\n\r\n[general]\r\nautostart = {autostart}\r\n",
            settings::CURRENT_SCHEMA_VERSION
        ),
    )
    .expect("the configuration must be writable");
}

/// **Решение 120.4 (б), the first red of task T-55-1.** A configuration that says `true` meets a
/// `Run` key with no value of ours, and after the start the value is there — written once, with
/// `true`, and named in the journal.
///
/// Before this task the start asked the registry nothing: the default of section 7 was a check mark
/// and nothing more, and the value appeared only when somebody pressed «Применить».
#[test]
fn a_start_on_true_writes_the_run_key_value_that_is_missing() {
    let _locale = locale_turn();
    let window = TestWindow::new();
    let home = TestDir::new("e55-start-writes");
    let asked = RunKeyAsked::default();
    let registry_before = settings::autostart_value();

    let attached = attach_with_run_key(&window, Some(home.config()), true, None, false, &asked);

    assert!(
        live(Tray::autostart),
        "a first run carries the default of section 7, `general.autostart = true`"
    );
    assert_eq!(
        *asked.writes.borrow(),
        vec![true],
        "решение 120.4 (б): the missing value is written at the start, exactly once"
    );
    assert!(
        diag::render().contains("autostart registered at start"),
        "and the action is a line of the journal"
    );

    drop(attached);

    assert_eq!(
        settings::autostart_value(),
        registry_before,
        "the seam is the whole of it — the real `Run` key of whoever runs this is untouched"
    );
}

/// **Решение 120.4 (е), the second red of task T-55-1.** A build that may not register itself asks
/// the registry nothing — not a read, not a write — even on `true` with no value there. The
/// control is the same start with the guard open: one read and one write.
#[test]
fn a_build_that_may_not_register_itself_asks_the_registry_nothing() {
    let _locale = locale_turn();
    let window = TestWindow::new();
    let home = TestDir::new("e55-guard");
    current_file_saying(&home, true);

    let closed = RunKeyAsked::default();
    drop(attach_with_run_key(
        &window,
        Some(home.config()),
        false,
        None,
        false,
        &closed,
    ));

    let open = RunKeyAsked::default();
    drop(attach_with_run_key(
        &window,
        Some(home.config()),
        true,
        None,
        false,
        &open,
    ));

    println!(
        "guard closed: reads={} writes={:?}; guard open: reads={} writes={:?}",
        closed.reads.get(),
        closed.writes.borrow(),
        open.reads.get(),
        open.writes.borrow()
    );

    assert_eq!(
        (closed.reads.get(), closed.writes.borrow().len()),
        (0, 0),
        "решение 120.4 (е): a build that is not the installed product never reaches the registry"
    );
    assert_eq!(
        (open.reads.get(), open.writes.borrow().clone()),
        (1, vec![true]),
        "the control: with the guard open the same start reads once and writes the missing value"
    );
}

/// **Решение 120.4 (ж) and task T-55-2 — one rule, one test: the `Run` key follows only a
/// configuration a person stands behind.**
///
/// At the start that is a file read whole, or no file at all — a first run (`SavePolicy::Allowed`).
/// A file this build could not parse (`QuarantineFirst`), a file held open that could not be read
/// at all (`NotRead`, task T-55-6), a file from a newer schema (`Forbidden`) and a session with no
/// `%APPDATA%` put the program on configurations nobody chose, and the registry is asked nothing.
/// The controls are the file read whole and the first run: exactly one write each. Every case says
/// `autostart = true` to a registry with no value, so a write is always what agreement would call
/// for, and its absence can only be the rule.
///
/// On request — «Применить» and the check mark of FR-91, task T-55-2 — the person's choice is
/// followed unless the file may not be written this session at all (`Forbidden`, `NotRead`).
#[test]
fn the_run_key_follows_only_a_configuration_a_person_stands_behind() {
    let _locale = locale_turn();
    // Debt Э92-Б-1: «Применить» publishes `general.enabled` too — see [`TOGGLE`].
    let _turn = toggle_turn();
    let window = TestWindow::new();

    let current = format!(
        "schema_version = {}\r\n\r\n[general]\r\nautostart = true\r\n",
        settings::CURRENT_SCHEMA_VERSION
    );
    let unreadable = format!(
        "schema_version = {}\r\n\r\n[general\r\nautostart = true\r\n",
        settings::CURRENT_SCHEMA_VERSION
    );
    let newer = "schema_version = 99\r\n\r\n[general]\r\nautostart = true\r\n".to_owned();

    // (name, file text, whether another program holds the file open, whether there is a path at
    // all, expected: (reads at the start, writes at the start, registry calls of «Применить»,
    // registry calls of the check mark of FR-91))
    let cases = [
        (
            "a file read whole — Allowed",
            Some(&current),
            false,
            true,
            (1, vec![true], 1, 1),
        ),
        (
            "no file, a first run — Allowed",
            None,
            false,
            true,
            (1, vec![true], 1, 1),
        ),
        (
            "a file this build could not parse — QuarantineFirst",
            Some(&unreadable),
            false,
            true,
            (0, vec![], 1, 1),
        ),
        (
            "a file held open that could not be read — NotRead",
            Some(&current),
            true,
            true,
            (0, vec![], 0, 0),
        ),
        (
            "a file from a newer schema — Forbidden",
            Some(&newer),
            false,
            true,
            (0, vec![], 0, 0),
        ),
        ("no %APPDATA% at all", None, false, false, (0, vec![], 1, 1)),
    ];

    let mut wrong = Vec::new();

    for (index, (name, text, held, has_path, expected)) in cases.into_iter().enumerate() {
        use std::os::windows::fs::OpenOptionsExt;

        let home = TestDir::new(&format!("e55-rule-{index}"));

        if let Some(text) = text {
            fs::write(home.config(), text).expect("the configuration must be writable");
        }

        // Another program holding the file with no sharing at all — task T-55-6. Declared after
        // `home`, so it lets go of the file before the directory is removed.
        let _held = held.then(|| {
            fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(home.config())
                .expect("the configuration must open")
        });

        let asked = RunKeyAsked::default();
        let path = has_path.then(|| home.config());

        // The start.
        let attached = attach_with_run_key(&window, path, true, None, false, &asked);

        // On request, through both doors, each asking for a change so that a write is always
        // what the person wants and its absence can only be the rule. `general.enabled` is left
        // alone — see the note at the head of the T-13-24 block.
        let applied = Cell::new(0u32);
        let mut dialog = live(|tray| tray.config().clone());
        dialog.general.autostart = !dialog.general.autostart;

        tray::apply_settings_via(&dialog, |_| {
            applied.set(applied.get() + 1);
            Ok(())
        });

        let toggled = Cell::new(0u32);

        tray::toggle_autostart_via(|_| {
            toggled.set(toggled.get() + 1);
            Ok(())
        });

        drop(attached);

        let answered = (
            asked.reads.get(),
            asked.writes.borrow().clone(),
            applied.get(),
            toggled.get(),
        );

        println!(
            "{name}: start reads={} writes={:?}; «Применить» asked {}; the check mark asked {}",
            answered.0, answered.1, answered.2, answered.3
        );

        if answered != expected {
            wrong.push(format!(
                "{name}: expected {expected:?}, answered {answered:?}"
            ));
        }
    }

    assert!(wrong.is_empty(), "решение 120.4 (ж): {wrong:?}");
}

/// **Task T-55-2 — the second door.** The check mark of FR-91 on a session that lives on a file
/// from a newer schema asks the `Run` key nothing: the check mark stays where it was, the file is
/// not touched, and the refusal is a line of the journal rather than silence. The control is the
/// same click on a file read whole — exactly one call, and the check mark follows it.
///
/// The journal is read as a count of the one name before and after the click, not as «the dump
/// contains it»: the ring is the process's, and a neighbour of this binary could have left the
/// name there already.
#[test]
fn the_check_mark_of_fr_91_on_a_newer_file_asks_the_registry_nothing_and_says_so() {
    const SUPPRESSED: &str = "autostart change suppressed";

    let _locale = locale_turn();
    let window = TestWindow::new();

    // A file from a newer schema — `SavePolicy::Forbidden`.
    let newer = TestDir::new("e55-toggle-forbidden");
    fs::write(
        newer.config(),
        "schema_version = 99\r\n\r\n[general]\r\nautostart = true\r\n",
    )
    .expect("the newer file must be writable");
    let before = fs::read(newer.config()).expect("the newer file must be readable");

    let attached = attach_ui(&window, &newer);

    assert_eq!(
        live(Tray::save_policy),
        settings::SavePolicy::Forbidden,
        "the precondition: a file from a newer schema"
    );

    let notes_before = diag::render().matches(SUPPRESSED).count();
    let asked = Cell::new(0u32);

    tray::toggle_autostart_via(|_| {
        asked.set(asked.get() + 1);
        Ok(())
    });

    let notes_after = diag::render().matches(SUPPRESSED).count();

    println!(
        "under Forbidden: registry asked {} times, check mark {}, journal lines {notes_before} -> \
         {notes_after}",
        asked.get(),
        live(Tray::autostart)
    );

    assert_eq!(
        asked.get(),
        0,
        "решение 120.4 (ж): on a file from a newer schema the check mark asks the registry nothing"
    );
    assert!(
        live(Tray::autostart),
        "and the check mark stays where it was"
    );
    assert_eq!(
        notes_after,
        notes_before + 1,
        "and the refusal is one line of the journal, not silence"
    );

    drop(attached);

    assert_eq!(
        fs::read(newer.config()).expect("the newer file must still be there"),
        before,
        "T-13-6: the file is not touched"
    );

    // The control: a file read whole — `SavePolicy::Allowed`.
    let current = TestDir::new("e55-toggle-allowed");
    current_file_saying(&current, true);

    let attached = attach_ui(&window, &current);
    let asked = Cell::new(0u32);
    let wanted = Cell::new(None);

    tray::toggle_autostart_via(|state| {
        asked.set(asked.get() + 1);
        wanted.set(Some(state));
        Ok(())
    });

    assert_eq!(
        (asked.get(), wanted.get()),
        (1, Some(false)),
        "the control: on a file read whole the click reaches the registry exactly once, turning \
         autostart off"
    );
    assert!(!live(Tray::autostart), "and the check mark follows it");

    drop(attached);
}

/// **Task T-55-3 through the tray: a save over a read-only file lands, and the journal names the
/// cleared attribute.** `Tray::set_autostart` is the file half of FR-93 and asks the registry
/// nothing, so the save is driven with no seam at all. The journal is read as a count of the one
/// name, which no other test of this binary produces.
#[test]
fn a_save_over_a_read_only_configuration_lands_and_names_the_cleared_attribute() {
    const CLEARED: &str = "configuration read-only attribute cleared";

    let window = TestWindow::new();
    let home = TestDir::new("e55-read-only");
    current_file_saying(&home, true);

    let mut permissions = fs::metadata(home.config())
        .expect("the configuration must be there")
        .permissions();
    permissions.set_readonly(true);
    fs::set_permissions(home.config(), permissions).expect("the attribute must be settable");

    let mut tray = install(&window, &home);
    let notes_before = diag::render().matches(CLEARED).count();

    tray.set_autostart(false);

    let notes_after = diag::render().matches(CLEARED).count();
    let text = fs::read_to_string(home.config()).expect("the configuration must be readable");
    let read_only = fs::metadata(home.config())
        .expect("the configuration must be there")
        .permissions()
        .readonly();

    println!(
        "a save over a read-only file: read_only now {read_only}, journal lines {notes_before} -> \
         {notes_after}, autostart = false in the file: {}",
        text.contains("autostart = false")
    );

    // Leave the directory removable whatever the assertions below say.
    if read_only {
        let mut permissions = fs::metadata(home.config())
            .expect("the configuration must be there")
            .permissions();
        // Windows: this clears `FILE_ATTRIBUTE_READONLY` and touches no mode bits.
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        let _ = fs::set_permissions(home.config(), permissions);
    }

    drop(tray);

    assert!(
        text.contains("autostart = false"),
        "Н26: the save must land on a read-only configuration"
    );
    assert_eq!(
        notes_after,
        notes_before + 1,
        "and the journal names the cleared attribute, once"
    );
    assert!(!read_only, "the attribute is left cleared");
}

/// **Решение 120.4 (б), the other direction.** A configuration that says `false` meets a value of
/// ours in the `Run` key, and the value is removed; with no value there, nothing is written at all.
#[test]
fn a_start_on_false_removes_the_value_and_leaves_an_absent_one_alone() {
    let _locale = locale_turn();
    let window = TestWindow::new();
    let home = TestDir::new("e55-start-removes");
    current_file_saying(&home, false);

    let present = RunKeyAsked::default();
    drop(attach_with_run_key(
        &window,
        Some(home.config()),
        true,
        settings::autostart_command(),
        false,
        &present,
    ));

    let absent = RunKeyAsked::default();
    drop(attach_with_run_key(
        &window,
        Some(home.config()),
        true,
        None,
        false,
        &absent,
    ));

    assert_eq!(
        *present.writes.borrow(),
        vec![false],
        "решение 120.4 (б): `false` with a value there removes it, exactly once"
    );
    assert!(
        diag::render().contains("autostart removed at start"),
        "and the action is a line of the journal"
    );
    assert_eq!(
        (absent.reads.get(), absent.writes.borrow().len()),
        (1, 0),
        "no value is already what `false` asks for: read once, nothing written"
    );
}

/// **Agreement is left alone — and a value that points somewhere else is not agreement.** A value
/// equal to the command this image would write is not written again; a value under our name that
/// names another image — a build that once registered itself from a development folder, an older
/// install — is replaced, because a `Run` value that starts something else is not autostart of
/// this program.
#[test]
fn a_start_in_agreement_writes_nothing_and_a_value_naming_another_image_is_rewritten() {
    let _locale = locale_turn();
    let window = TestWindow::new();
    let home = TestDir::new("e55-start-agreement");
    current_file_saying(&home, true);

    let agreeing = RunKeyAsked::default();
    drop(attach_with_run_key(
        &window,
        Some(home.config()),
        true,
        settings::autostart_command(),
        false,
        &agreeing,
    ));

    let foreign = RunKeyAsked::default();
    drop(attach_with_run_key(
        &window,
        Some(home.config()),
        true,
        Some(r#""C:\Builds\LangSwitcher\target\debug\LangSwitcher.exe""#.to_owned()),
        false,
        &foreign,
    ));

    assert_eq!(
        (agreeing.reads.get(), agreeing.writes.borrow().len()),
        (1, 0),
        "a value that already starts this image is read and left alone"
    );
    assert_eq!(
        *foreign.writes.borrow(),
        vec![true],
        "a value naming another image is written over with this one"
    );
}

/// **A refusal at the start changes nothing in memory.** Nobody asked for anything at this moment:
/// the file says what the person chose, and it stays the source of truth (решение 120.4 (а)). The
/// write was attempted; the configuration, the check mark of FR-91 and the file keep `true`, and
/// the next start tries again.
#[test]
fn a_refused_run_key_at_the_start_leaves_the_configuration_as_the_file_has_it() {
    let _locale = locale_turn();
    let window = TestWindow::new();
    let home = TestDir::new("e55-start-refused");
    current_file_saying(&home, true);

    let asked = RunKeyAsked::default();
    let attached = attach_with_run_key(&window, Some(home.config()), true, None, true, &asked);

    assert_eq!(
        *asked.writes.borrow(),
        vec![true],
        "the write was attempted"
    );
    assert!(
        live(Tray::autostart),
        "and nothing stepped back — the configuration is still what the file says"
    );

    drop(attached);

    let (stored, outcome) = settings::read_or_default(&home.config());

    assert!(outcome.is_ok(), "the file must parse: {:?}", outcome.err());
    assert!(
        stored.general.autostart,
        "the file still says what the person chose"
    );
}

/// **The start of the product hands the guard and the real registry to the seam, and the seam
/// reconciles** — task T-55-1. Swept over the source for the reason the sweep above gives: the
/// behaviour is measured through the seam, and what no test can drive is that the product goes
/// through it with the real three in its hand.
#[test]
fn the_start_of_the_product_hands_the_guard_and_the_real_registry_to_the_seam() {
    let source = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("tray.rs"),
    )
    .expect("src\\tray.rs must be readable")
    .replace("\r\n", "\n");

    let body_of = |signature: &str| -> String {
        let at = source
            .find(signature)
            .unwrap_or_else(|| panic!("{signature} must be in src\\tray.rs"));
        let body = &source[at..];
        let end = body.find("\n}").expect("a function closes with its brace");

        body[..end].to_owned()
    };

    let entry = body_of("pub fn attach_at(");

    for needle in [
        "settings::this_build_may_register_autostart()",
        "settings::autostart_value",
        "settings::set_autostart",
    ] {
        assert!(
            entry.contains(needle),
            "`attach_at` — the start of the product — must hand in {needle}"
        );
    }

    assert!(
        body_of("pub fn attach_at_via(").contains("reconcile_autostart("),
        "the seam must make the `Run` key agree with the configuration at every start"
    );
}

// ---------------------------------------------------------------------------------------
// FR-94, task Т-31-1 — the interface language of the running process
// ---------------------------------------------------------------------------------------
//
// Решение 99: the language chosen in the settings window takes effect **without a restart**.
// The one place it is published in a running process is [`tray::adopt_ui_language`], and the
// two callers of it are the start-up of `app` and «Применить» — one body, not two.
//
// ⚠ Every test in this block takes the turn of `LOCALE`: publishing a locale is process-wide
// and the tests of one binary run on parallel threads. So do the four tests of task T-13-24
// above, since this task made «Применить» publish the language as well.

/// **Criterion 3 of task Т-31-1.** A configuration accepted by «Применить» publishes its
/// `general.language` into the running process, and the very next menu is built in it.
///
/// The menu is the reader chosen deliberately: посылка П1 of the mandate says `Menu::build`
/// takes its labels out of the string table of the locale in force at the moment of building,
/// and this is the test that says it is so *after an apply* and not only at start-up.
#[test]
fn applying_a_configuration_publishes_its_language_into_the_running_process() {
    let _locale = product_strings(Language::Ru);
    // Debt Э92-Б-1: «Применить» publishes `general.enabled` too — see [`TOGGLE`].
    let _turn = toggle_turn();

    let window = TestWindow::new();
    let home = TestDir::new("live-language");
    let _attached = attach_ui(&window, &home);

    assert_eq!(
        settings::ui_language(),
        Language::Ru,
        "the locale this test starts from"
    );

    let mut asked = live(|tray| tray.config().clone());
    asked.general.language = Language::De;

    // The registry answers yes: FR-93 is not what this test is about, and a real write into
    // `HKCU\…\Run` belongs to whoever is running the tests.
    tray::apply_settings_via(&asked, |_| Ok(()));

    assert_eq!(
        settings::ui_language(),
        Language::De,
        "«Применить» must publish the language of the configuration it accepted — решение 99"
    );

    let menu = Menu::build(
        true,
        true,
        NOT_FAIL_SAFE,
        NO_DIALOG,
        NO_ABOUT,
        &NOTHING_PENDING,
    );
    let labels: Vec<&str> = menu
        .items()
        .iter()
        .map(|item| item.label.as_str())
        .collect();

    println!("--- menu after «Применить» with language = de ---\n{labels:?}");

    assert_eq!(
        labels,
        [
            "Anhalten",
            // T-128-5: «Раскладки…» stands in English till the wave of translation.
            "Layouts…",
            "Einstellungen…",
            "Beim Anmelden starten",
            // Task Т-32-4: the permanent entry of FR-91's addition follows the locale like
            // every other line of the menu.
            "An den Autor schreiben…",
            "Über",
            "Beenden",
        ],
        "the menu built after the apply carries the labels of the new locale"
    );

    // Criterion 3 of task Т-31-1, third half — the tooltip of the icon follows too. It is a
    // string of the locale only since task Т-31-4, which is why the assertion lives here and
    // not in the commit that published the language: on that tree both words were Russian
    // literals whatever the locale said.
    let tip = tray::icon_tip(live(Tray::enabled));

    println!("--- tooltip after «Применить» with language = de ---\n{tip}");

    assert!(
        tip.starts_with("Lang Switcher — "),
        "the name of the product is not translated — decision on question 7"
    );
    assert!(
        !tip.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c)),
        "the tooltip must have left Russian with the rest of the interface: «{tip}»"
    );
    assert_eq!(tip, "Lang Switcher — aktiv");

    // Back to where the rest of this binary expects to find the process.
    settings::set_ui_language(Language::Ru);
}

/// **Criterion 1 of task Т-31-1 — one body, not two.**
///
/// The mandate allows the start-up publication to stay where it is *or* to go through the same
/// function, and requires that there not be two of them. This sweep says which of the two the
/// repair chose and holds it there: `settings::set_ui_language` is called from exactly one
/// place in `src\`, and that place is [`tray::adopt_ui_language`].
///
/// ⚠ Э22's trap — a sweep that finds its own needle. It reads `src\` only; the needles are
/// written here, in `tests\`, and this file is never among the files read.
#[test]
fn the_language_of_the_running_process_is_published_from_exactly_one_place() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");

    let mut callers = Vec::new();

    for entry in fs::read_dir(&src).expect("src\\ must be readable") {
        let path = entry.expect("a directory entry").path();

        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }

        let text = fs::read_to_string(&path)
            .expect("a source file must be readable")
            .replace("\r\n", "\n");

        // The definition itself lives in `settings.rs` and is not a call.
        for line in text.lines() {
            let line = line.trim();

            if line.starts_with("//") || line.starts_with("///") {
                continue;
            }

            if line.contains("set_ui_language(") && !line.contains("pub fn set_ui_language") {
                callers.push(format!(
                    "{}: {line}",
                    path.file_name().expect("a file name").to_string_lossy()
                ));
            }
        }
    }

    println!("--- calls of set_ui_language in src\\ ---\n{callers:#?}");

    assert_eq!(
        callers.len(),
        1,
        "решение 99 gives the running process one publication of the interface locale; a \
         second call is a second answer to «на каком языке программа»"
    );
    assert!(
        callers[0].starts_with("tray.rs:"),
        "and it lives in `tray::adopt_ui_language`, which is what both the start-up and \
         «Применить» go through"
    );

    let tray_source = fs::read_to_string(src.join("tray.rs"))
        .expect("src\\tray.rs must be readable")
        .replace("\r\n", "\n");

    let at = tray_source
        .find("pub fn adopt_ui_language()")
        .expect("adopt_ui_language must be in this file");
    let body = &tray_source[at..];
    let end = body.find("\n}").expect("a function closes with its brace");
    let body = &body[..end];

    println!("--- adopt_ui_language ---\n{body}");

    assert!(
        body.contains("settings::set_ui_language("),
        "the one body publishes the locale"
    );
    assert!(
        body.contains("refresh_icon()"),
        "…and brings the tooltip of the icon with it — NIM_MODIFY, решение 99.2"
    );

    let app_source = fs::read_to_string(src.join("app.rs"))
        .expect("src\\app.rs must be readable")
        .replace("\r\n", "\n");

    assert!(
        app_source.contains("crate::tray::adopt_ui_language()"),
        "the start-up publication goes through the same body"
    );

    let at = tray_source
        .find("pub fn apply_settings_via(")
        .expect("apply_settings_via must be in this file");
    let apply = &tray_source[at..];
    let end = apply.find("\n}").expect("a function closes with its brace");

    assert!(
        apply[..end].contains("adopt_ui_language()"),
        "and so does «Применить», after the configuration has been stored and written"
    );
}

// ---------------------------------------------------------------------------------------
// FR-90, решение 99.2, task Т-31-4 — the tooltip of the icon
// ---------------------------------------------------------------------------------------

/// The fourteen locales, and the script each of them must be written in.
///
/// The alphabets are ranges rather than names because that is what can be measured: a
/// translation that quietly stayed Russian, or came back as question marks, is caught by asking
/// which block its characters live in. The same instrument Э28 built for the string tables,
/// pointed at the one string those sweeps could not see.
const TIP_LOCALES: [(&str, Language, char, char); 14] = [
    ("ru", Language::Ru, '\u{0400}', '\u{04FF}'),
    ("en", Language::En, '\u{0041}', '\u{024F}'),
    ("uk", Language::Uk, '\u{0400}', '\u{04FF}'),
    ("de", Language::De, '\u{0041}', '\u{024F}'),
    ("fr", Language::Fr, '\u{0041}', '\u{024F}'),
    ("es", Language::Es, '\u{0041}', '\u{024F}'),
    ("pt", Language::Pt, '\u{0041}', '\u{024F}'),
    ("it", Language::It, '\u{0041}', '\u{024F}'),
    ("pl", Language::Pl, '\u{0041}', '\u{024F}'),
    ("cs", Language::Cs, '\u{0041}', '\u{024F}'),
    ("tr", Language::Tr, '\u{0041}', '\u{024F}'),
    ("el", Language::El, '\u{0370}', '\u{03FF}'),
    ("he", Language::He, '\u{0590}', '\u{05FF}'),
    ("ar", Language::Ar, '\u{0600}', '\u{06FF}'),
];

/// **Criteria of task Т-31-4.** The tooltip carries `APP_NAME` untranslated, a state word in the
/// script of the locale, and fits the field `write_tip` copies into.
///
/// Красное «до» this test was written against: the tooltip of `he` — of every locale — held the
/// Russian literals «активна» / «приостановлена», hard-wired in `tray.rs` past the string tables
/// (`scratchpad-Э31\красное-до-4-подсказка.log`).
#[test]
fn the_tooltip_of_the_icon_is_written_in_the_locale_of_the_interface() {
    let _locale = product_strings(Language::Ru);

    // ⚠ The field of `NOTIFYICONDATAW` holds 128 UTF-16 units including the terminator, so
    // `write_tip` copies at most 127 — посылка П5 of the mandate, measured on the drafted
    // strings before they were written (`scratchpad-Э31\посылки-п5.log`, longest 30).
    const LIMIT: usize = 127;

    let mut longest = 0;
    let mut measured = 0;

    for (tag, language, first, last) in TIP_LOCALES {
        settings::set_ui_language(language);

        for enabled in [true, false] {
            let tip = tray::icon_tip(enabled);
            let units = tip.encode_utf16().count();

            measured += 1;
            longest = longest.max(units);

            println!("{tag} / enabled = {enabled}: «{tip}» — {units} UTF-16 units");

            let state = tip.strip_prefix("Lang Switcher — ").unwrap_or_else(|| {
                panic!("{tag}: the tooltip must be «Lang Switcher — состояние»")
            });

            assert!(
                !state.trim().is_empty(),
                "{tag}: the state word must not be empty — an absent string row comes back blank"
            );
            assert!(
                state.chars().any(|c| (first..=last).contains(&c)),
                "{tag}: «{state}» carries no character of the script this locale is written in \
                 — a translation that stayed in another language, or came back as question marks"
            );

            // The красное of the mandate, said in the direction it was said: no locale but the
            // two Cyrillic ones may hold Cyrillic.
            if !matches!(tag, "ru" | "uk") {
                assert!(
                    !state
                        .chars()
                        .any(|c| ('\u{0400}'..='\u{04FF}').contains(&c)),
                    "{tag}: «{state}» holds Cyrillic — this is the defect решение 99.2 names, \
                     the tooltip hard-wired in Russian past the string tables"
                );
            }

            assert!(
                units <= LIMIT,
                "{tag}: {units} UTF-16 units against the {LIMIT} `write_tip` copies — the \
                 tooltip would be cut"
            );
        }
    }

    println!("--- {measured} tooltips measured, longest {longest} of {LIMIT} units ---");

    assert_eq!(
        measured,
        TIP_LOCALES.len() * 2,
        "fourteen locales in two states — «no defects» out of no readings is the cheapest lie"
    );

    // The two states really differ. Without this, one string used for both would pass every
    // assertion above.
    for (tag, language, _, _) in TIP_LOCALES {
        settings::set_ui_language(language);

        assert_ne!(
            tray::icon_tip(true),
            tray::icon_tip(false),
            "{tag}: «активна» and «приостановлена» are two words, not one"
        );
    }

    settings::set_ui_language(Language::Ru);
}

#[test]
fn the_session_may_not_be_held_up_and_ends_in_the_cleanup() {
    let window = TestWindow::new();
    let home = TestDir::new("endsession");
    let mut tray = install(&window, &home);

    // FR-83: `WM_QUERYENDSESSION` answers TRUE. A program has no business refusing.
    let query = tray.handle_message(WM_QUERYENDSESSION, WPARAM(0), LPARAM(0));
    println!("WM_QUERYENDSESSION -> {query:?}");
    assert_eq!(query, Reaction::Handled(LRESULT(1)));

    assert!(
        tray.icon_present(),
        "nothing is cleaned up on the query alone"
    );
    assert!(
        !home.config().exists(),
        "and nothing is written on the query alone either"
    );

    // FR-83: `WM_ENDSESSION` with TRUE really is the end.
    let end = tray.handle_message(WM_ENDSESSION, WPARAM(1), LPARAM(0));
    println!("WM_ENDSESSION(TRUE) -> {end:?}");
    assert_eq!(end, Reaction::Handled(LRESULT(0)));

    assert!(!tray.icon_present(), "FR-83: the icon is removed");
    assert!(home.config().exists(), "FR-83: the configuration is saved");
}

#[test]
fn a_cancelled_session_end_changes_nothing() {
    let window = TestWindow::new();
    let home = TestDir::new("endsession_false");
    let mut tray = install(&window, &home);

    let end = tray.handle_message(WM_ENDSESSION, WPARAM(0), LPARAM(0));

    assert_eq!(end, Reaction::Handled(LRESULT(0)));
    assert!(tray.icon_present(), "the session was not ending after all");
    assert!(!home.config().exists());
}

#[test]
fn dropping_the_tray_runs_the_same_cleanup_as_the_session_end() {
    let home = TestDir::new("drop");

    {
        let window = TestWindow::new();
        let tray = install(&window, &home);
        assert!(tray.icon_present());
        assert!(!home.config().exists());
    }

    // This is acceptance point 16 in one assertion: the exit through the menu and the exit
    // through the FR-97 timeout both end in `Attachment::drop`, which drops the `Tray`,
    // which runs `Tray::shut_down` — the same function `WM_ENDSESSION` calls directly.
    assert!(
        home.config().exists(),
        "the cleanup path of FR-83 runs when the tray is dropped"
    );
}

#[test]
fn the_cleanup_of_fr_83_runs_once_however_often_it_is_asked_for() {
    let window = TestWindow::new();
    let home = TestDir::new("idempotent");
    let mut tray = install(&window, &home);

    tray.shut_down();
    let first = fs::read_to_string(home.config()).expect("the file must exist");

    // Deleting the file and asking again proves the second call did nothing rather than
    // merely doing the same thing twice.
    fs::remove_file(home.config()).expect("the file must be removable");

    tray.shut_down();
    tray.handle_message(WM_ENDSESSION, WPARAM(1), LPARAM(0));

    assert!(
        !home.config().exists(),
        "the cleanup must not run a second time"
    );
    assert!(first.contains("enabled = true"));
}

#[test]
fn messages_the_tray_does_not_know_are_left_to_the_default_procedure() {
    let window = TestWindow::new();
    let home = TestDir::new("sec05");
    let mut tray = install(&window, &home);

    // SEC-05: everything outside the explicit list is `Ignored`, which is what makes
    // `app::window_proc` hand it to `DefWindowProcW` unchanged. `WM_CLOSE`, the one message
    // `app` suppresses itself, must not be claimed here either.
    for message in [0x0000u32, 0x0010, 0x0002, 0x0111, 0x0100, 0x8000] {
        assert_eq!(
            tray.handle_message(message, WPARAM(0), LPARAM(0)),
            Reaction::Ignored,
            "message {message:#06x} is not the tray's"
        );
    }
}

// ---------------------------------------------------------------------------------------
// The about window — a MessageBoxW until task T-11-11 made it the dialog IDD_ABOUT
// ---------------------------------------------------------------------------------------

// ---------------------------------------------------------------------------------------
// FR-90, task T-86-2 — the darkbar set ships in the product resources
// ---------------------------------------------------------------------------------------

/// The nineteen frames every icon of `res\` carries — `$SIZES` of `tools\make-icons.ps1`,
/// written out here so that the test does not read the list back out of the thing it checks.
const ICON_FRAMES: [u32; 19] = [
    16, 20, 24, 28, 30, 32, 36, 40, 45, 48, 54, 56, 60, 63, 64, 72, 80, 96, 256,
];

/// **Task T-86-2, guard (2): the product image carries the darkbar set — `RT_GROUP_ICON`
/// 105…108, nineteen entries each, of exactly the sizes of `$SIZES`.**
///
/// Read out of the bytes `rc.exe` really produced, through `ProductImage`, the way the version
/// resource is read below: a missing `ICON` line in `app.rc` costs nothing at build time —
/// `embed-resource` links whatever the script says — and would fail at the first `LoadImageW`
/// of a dark taskbar, which no test on a light machine would ever reach.
///
/// The main set is walked too, so the same reader that says «есть» for 105 is seen saying it
/// for 101 with the same nineteen sizes. The red «до» of this test is measured, not assumed:
/// on the product image of the base `bc7c456` resource 105 is absent and `ProductImage::resource`
/// stops at «resource 105 must be present» — `scratchpad-E86\red-before-T-86-2-resources.log`.
#[test]
fn the_darkbar_set_ships_in_the_product_resources_with_all_nineteen_frames() {
    let product = ProductImage::open();

    for id in [101u16, 102, 103, 104, 105, 106, 107, 108] {
        let bytes = product.resource(RT_GROUP_ICON, id);

        // GRPICONDIR: idReserved, idType, idCount — then GRPICONDIRENTRY × idCount, 14 bytes
        // each: bWidth, bHeight, bColorCount, bReserved, wPlanes, wBitCount, dwBytesInRes,
        // nId. 256 is stored as a zero byte, as in the directory of the `.ico` itself.
        assert!(
            bytes.len() >= 6,
            "RT_GROUP_ICON {id} is too short: {} bytes",
            bytes.len()
        );
        assert_eq!(
            u16::from_le_bytes([bytes[2], bytes[3]]),
            1,
            "RT_GROUP_ICON {id}: the type is icon"
        );
        let count = usize::from(u16::from_le_bytes([bytes[4], bytes[5]]));
        assert_eq!(
            bytes.len(),
            6 + 14 * count,
            "RT_GROUP_ICON {id}: {count} entries of 14 bytes"
        );

        let mut sizes: Vec<u32> = (0..count)
            .map(|i| match u32::from(bytes[6 + 14 * i]) {
                0 => 256,
                width => width,
            })
            .collect();
        sizes.sort_unstable();

        println!("RT_GROUP_ICON {id}: {count} frames {sizes:?}");

        assert_eq!(
            sizes, ICON_FRAMES,
            "RT_GROUP_ICON {id} must carry exactly the nineteen frames of the generator"
        );
    }
}

#[test]
fn the_version_of_the_about_box_comes_out_of_the_version_resource() {
    // The about window shows what `VERSIONINFO` says, not what `Cargo.toml` says — since
    // task T-11-11 the number travels `file_version` → `settings::show_about_dialog` →
    // the version line, but the reading is the same reading. The offset of
    // `VS_FIXEDFILEINFO` inside the resource is the one thing in that path that can be wrong
    // without any Win32 call failing, so it is checked against the bytes `rc.exe` really
    // produced rather than against a buffer built to match the code.
    let product = ProductImage::open();
    let bytes = product.resource(RT_VERSION, 1);

    let version = tray::parse_fixed_file_version(&bytes);

    println!(
        "RT_VERSION #1 is {} bytes; FILEVERSION = {version:?}",
        bytes.len()
    );

    // ⭐ **The number moves with every delivery.** Решение 8 fixed `0.1.0` as the *starting*
    // version and it stood, unmoved, for thirty-two deliveries; the rule of 2026-09-03 made
    // MINOR the number of the delivery tag, up to `e104` = `0.104.0.0`. ⭐⭐ **Решения 192.1 и
    // 192.3 (stage Э105):** from `e105` the version is an ordinary `X.Y.Z` (`1.0.0`: X for a big
    // change, Y for new abilities, Z for repairs), the **fourth field is always 0**, and the
    // number of the delivery is an internal mark only (the tag, the records) — `e105` is
    // `1.0.0.0`, `e106` (stage Э106: new abilities — the statistics of three more languages,
    // the list of languages) is `1.1.0.0`, `e107` (stage Э107: the appeal sent from the wizard,
    // the statistics of six more languages) is `1.2.0.0`, `e108` (stage Э108: the interface in the
    // thirty languages of group A) is `1.3.0.0`, `e109` (stage Э109: the twenty-two of
    // group B) is `1.4.0.0`, `e110` (stage E110: fixes — the level of the right `Ctrl`, chains of
    // dead keys, Блокнот) is `1.4.1.0`, `e111` (stage E111: fixes — quotation marks, Блокнот, the pair) is
    // `1.4.2.0`, `e113` (stage E113: the bare grave key and the pages of the site in uk, ar, fa, th; `e112` did not go out) is `1.4.4.0`, `e114` (stage E114: the hotkey without a word switches the layout, the password field of WinForms and of the browsers, the pages of the site in nineteen languages, the Greek wizard) is `1.5.0.0`, `e115` (stage E115: the request to switch the layout goes to the window with the focus, error O-1) is `1.5.1.0`, `e116` (stage E116: the button of the wizard, silence in an excluded program, the late verdict, the first stroke re-checks the window, the helper of the installer and PowerShell 7, the pages of the site in sv and sk) is `1.6.0.0`, `e118` (stage E118: the settings window does not blink on «Задать», «Применить» grey while nothing changed, Ctrl+A and Tab in the wizard; `e117` shipped no build) is `1.6.1.0`. `Cargo.toml` is the one source and
    // `tools\verify-version.ps1` holds the ten places to it — this assertion is the reader of the
    // bytes `rc.exe` really produced, and the one the instrument cannot see: it is raised **by
    // hand**, and that is what makes it the honest red before a version bump.
    // Stage E119 (the flag of the layout, the window «Обновлено») is `1.8.0.0` on the branch
    // `release/1.8.0`: 1.7.0 does not go out on its own (решения 208.143, 208.144).
    // Stage E121 (the author's cards) is `1.9.0.0` on the branch `release/1.9.0`, together with
    // the fixes of 1.8.1: 1.8.1 does not go out on its own (решения 208.245, 208.247).
    // Release 2.0.0 (stages E124-E128, the translation wave, the ceiling of 208.285) is `2.0.0.0` on
    // the branch `release/2.0.0`.
    assert_eq!(
        version,
        Some((2, 0, 0, 0)),
        "app.rc must declare FILEVERSION 2,0,0,0 — version 2.0.0, the fourth field always 0 (решение 192.3)"
    );

    // The test binary itself carries no resources, so the about window of *this* process
    // has no version to show — `file_version` says so instead of failing, and the dialog
    // shows the absence as a dash.
    assert_eq!(tray::file_version(), None);
}

/// The windows of the shell (`ui::host`, classes `LangSwitcher.Shell` and `.Popup`) this thread
/// has, top-level.
#[cfg(feature = "testing")]
fn shell_windows_of_this_thread() -> Vec<HWND> {
    use windows::Win32::Foundation::TRUE;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, GetClassNameW};
    use windows::core::BOOL;

    unsafe extern "system" fn one(hwnd: HWND, found: LPARAM) -> BOOL {
        let mut name = [0_u16; 64];
        // SAFETY: a window Windows enumerates and a buffer of this frame.
        let length = unsafe { GetClassNameW(hwnd, &mut name) };
        let class = String::from_utf16_lossy(&name[..usize::try_from(length).unwrap_or(0)]);
        if class.starts_with("LangSwitcher.Shell") {
            // SAFETY: the pointer `shell_windows_of_this_thread` passed, alive across the call.
            unsafe { &mut *(found.0 as *mut Vec<HWND>) }.push(hwnd);
        }
        TRUE
    }

    let mut found: Vec<HWND> = Vec::new();
    // SAFETY: the callback reads the vector of this frame only during the call.
    let _ = unsafe {
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(one),
            LPARAM(std::ptr::from_mut(&mut found) as isize),
        )
    };
    found
}

/// **FR-92а, task T-120-13 — the red before.** The command of the menu «О программе» opens the
/// window of the shell, and the template of the old window (`IDD_ABOUT`, `RT_DIALOG` 201) is not
/// in the file that ships. A second command while it is up makes no second window, and the record
/// the menu is locked by goes with the window.
///
/// The window is made as the product makes it and left hidden (`about::testing`): nothing shows
/// on the screen of the machine the tests run on.
#[cfg(feature = "testing")]
#[test]
fn the_about_command_opens_the_window_of_the_shell_and_no_template_ships() {
    use lang_switcher::ui::windows::about;
    use windows::Win32::UI::WindowsAndMessaging::RT_DIALOG;

    let window = TestWindow::new();
    let home = TestDir::new("about-shell");
    let _ui = attach_ui(&window, &home);

    assert!(
        !settings::about_is_open(),
        "no «О программе» on this thread yet"
    );

    about::testing::hidden_while(|| tray::dispatch_command(window.handle, tray::CMD_ABOUT));
    let first = shell_windows_of_this_thread();
    let recorded = settings::open_window();
    // The owner and the button on the task bar: the program's window owns it, as it owned the
    // old one, and the window asks for a button of its own — its owner is a tool window and has
    // none to lend.
    let (owner, extended) = first.first().map_or((None, 0), |&hwnd| {
        use windows::Win32::UI::WindowsAndMessaging::{
            GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW,
        };
        // SAFETY: a live window of this thread; plain reads.
        unsafe {
            (
                GetWindow(hwnd, GW_OWNER).ok(),
                GetWindowLongPtrW(hwnd, GWL_EXSTYLE),
            )
        }
    });

    about::testing::hidden_while(|| tray::dispatch_command(window.handle, tray::CMD_ABOUT));
    let second = shell_windows_of_this_thread();

    let product = ProductImage::open();
    let template = product.has(RT_DIALOG, 201);

    println!(
        "after the command: {} window(s) of the shell, recorded {recorded:?}; after a second \
         one: {}; RT_DIALOG 201 in the product: {template}",
        first.len(),
        second.len()
    );

    for &hwnd in &second {
        // SAFETY: windows of this thread, each destroyed once.
        let _ = unsafe { DestroyWindow(hwnd) };
    }

    assert_eq!(
        first.len(),
        1,
        "the command «О программе» must open one window of the shell"
    );
    assert_eq!(
        recorded,
        first.first().copied(),
        "and the record the menu is locked by names it"
    );
    assert_eq!(
        owner,
        Some(window.handle),
        "the program's window owns «О программе»"
    );
    assert!(
        extended & 0x0004_0000 != 0 && extended & 0x0000_0080 == 0,
        "and the window asks the task bar for a button of its own (WS_EX_APPWINDOW, not \
         WS_EX_TOOLWINDOW): extended style {extended:#010x}"
    );
    assert_eq!(
        second, first,
        "a second command while it is up makes nothing"
    );
    assert!(
        !settings::about_is_open(),
        "the record goes with the window"
    );
    assert!(
        !template,
        "the template of the old window, RT_DIALOG 201, must be gone from the product"
    );
}

/// **Task T-120-15 — the red before.** The menu of the icon is a window of the shell
/// (`ui::windows::tray_menu`): `show_menu` opens it, and no line of the code of `tray.rs` calls
/// `TrackPopupMenuEx` any more. The name is looked for in the code, not in the text: the head of
/// `tray.rs` and the documentation of its functions name it in prose, and a sweep of the text would
/// answer for the comments.
#[test]
fn the_menu_is_a_window_of_the_shell_and_no_code_calls_track_popup_menu() {
    let source = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("tray.rs"),
    )
    .expect("src\\tray.rs must be readable")
    .replace("\r\n", "\n");
    let code: Vec<&str> = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect();

    let calls: Vec<&&str> = code
        .iter()
        .filter(|line| line.contains("TrackPopupMenuEx"))
        .collect();
    let opens = code
        .iter()
        .any(|line| line.contains("crate::ui::windows::tray_menu::open("));

    println!("code lines naming TrackPopupMenuEx: {calls:#?}; the shell menu is opened: {opens}");

    assert!(
        calls.is_empty(),
        "the menu must not be Windows' own any more: {calls:#?}"
    );
    assert!(opens, "`show_menu` must open the menu of the shell");
}

/// Clicks the element `id` of the window of the shell `hwnd`, at the middle of where the layout put
/// it — the press of a person's mouse, through the host.
#[cfg(feature = "testing")]
fn click_the_element(hwnd: HWND, id: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_PAINT,
    };

    // A hidden window has drawn no frame and laid nothing out yet: one frame, as the core's own
    // tests of the host draw it.
    // SAFETY: a message to a live window of this thread.
    unsafe { SendMessageW(hwnd, WM_PAINT, None, None) };
    let Some(probe) = lang_switcher::ui::host::probe(hwnd) else {
        return false;
    };
    let Some((_, _, rect)) = probe
        .items
        .iter()
        .find(|(_, item, _)| item.as_deref() == Some(id))
    else {
        return false;
    };
    let (x, y) = (
        (rect.x + rect.w / 2.0) as i32,
        (rect.y + rect.h / 2.0) as i32,
    );
    let point = LPARAM(((y & 0xFFFF) << 16 | (x & 0xFFFF)) as isize);
    for message in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
        // SAFETY: a press to a live window of this thread.
        unsafe { SendMessageW(hwnd, message, Some(WPARAM(1)), Some(point)) };
    }
    true
}

/// **Task T-120-20 — the red before.** A click on the switch «Звуковой отклик» of the window of
/// the settings changes the setting in force — in the tray and in the file — with no other button
/// pressed: the window applies at once.
#[cfg(feature = "testing")]
#[test]
fn a_click_on_the_sound_switch_changes_the_setting_in_force_at_once() {
    use lang_switcher::ui::windows::settings as window_of_settings;

    let window = TestWindow::new();
    let home = TestDir::new("settings-sound");
    let _locale = locale_turn();
    let _toggle = toggle_turn();
    let _ui = attach_ui(&window, &home);
    let before = live(|tray| tray.config().feedback.sound);

    window_of_settings::testing::hidden_while(|| {
        tray::dispatch_command(window.handle, tray::CMD_SETTINGS);
    });
    let opened = settings::open_window();
    let clicked = opened.is_some_and(|hwnd| click_the_element(hwnd, "Sound"));
    let in_force = live(|tray| tray.config().feedback.sound);
    let on_disk = settings::read_or_default(&home.config()).0.feedback.sound;
    if let Some(hwnd) = opened {
        // SAFETY: a window of this thread.
        let _ = unsafe { DestroyWindow(hwnd) };
    }

    println!(
        "window {opened:?}, clicked {clicked}; sound {before} → in force {in_force}, on disk {on_disk}"
    );

    assert!(
        opened.is_some(),
        "«Настройки…» opens the window of the shell"
    );
    assert!(
        clicked,
        "and its switch «Звуковой отклик» is there to click"
    );
    assert_ne!(
        in_force, before,
        "the click changes the setting in force at once"
    );
    assert_eq!(on_disk, in_force, "and the file holds it");
}

// ---------------------------------------------------------------------------------------
// The menu of the icon on the shell — task T-120-15
// ---------------------------------------------------------------------------------------
//
// The menu is made as the product makes it and left hidden (`tray_menu::testing`): nothing shows
// on the screen of the machine the tests run on. The test window is a `STATIC`, whose procedure
// does not hand messages to the tray, so what the menu posts to the program's window is taken off
// the queue here and given to `tray::handle_ui_message` by hand.

/// The callback of the icon: `event` in the low word of `lParam`, the point in `wParam`.
#[cfg(feature = "testing")]
fn press_the_icon(event: u32) {
    use lang_switcher::ui::windows::tray_menu;

    const WM_APP_TRAY: u32 = WM_APP + 2;
    tray_menu::testing::hidden_while(|| {
        tray::handle_ui_message(
            WM_APP_TRAY,
            packed_point(1800, 1000),
            LPARAM(event as isize),
        )
    });
}

/// Lets the menu `menu` handle what is queued for it — the close it posted to itself.
#[cfg(feature = "testing")]
fn pump_the_menu(menu: HWND) {
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW};

    let mut message = MSG::default();
    for _ in 0..50 {
        // SAFETY: the queue of this thread, read for one window of it.
        if !unsafe { PeekMessageW(&mut message, Some(menu), 0, 0, PM_REMOVE) }.as_bool() {
            break;
        }
        // SAFETY: a message just taken off this thread's queue.
        unsafe { DispatchMessageW(&message) };
    }
}

/// Takes the «command chosen» the menu posted to `owner` off the queue, and says whether there was
/// one.
#[cfg(feature = "testing")]
fn take_the_chosen(owner: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{MSG, PM_REMOVE, PeekMessageW};

    let mut message = MSG::default();
    // SAFETY: the queue of this thread, read for one message of one window.
    unsafe {
        PeekMessageW(
            &mut message,
            Some(owner),
            tray::WM_APP_MENU_CHOSEN,
            tray::WM_APP_MENU_CHOSEN,
            PM_REMOVE,
        )
    }
    .as_bool()
}

/// **The menu is a window of the shell; a second press on the icon closes it and opens nothing;**
/// the press that has just closed it opens nothing either, and a press after that opens it again.
#[cfg(feature = "testing")]
#[test]
fn a_second_press_on_the_icon_closes_the_menu_and_a_later_one_opens_it_again() {
    let window = TestWindow::new();
    let home = TestDir::new("menu-press");
    let _ui = attach_ui(&window, &home);

    press_the_icon(WM_CONTEXTMENU);
    let menu = tray::open_menu_window();
    let first = shell_windows_of_this_thread();

    press_the_icon(WM_CONTEXTMENU);
    if let Some(menu) = menu {
        pump_the_menu(menu);
    }
    let after_second = (
        tray::open_menu_window(),
        shell_windows_of_this_thread().len(),
    );

    press_the_icon(WM_CONTEXTMENU);
    let at_once = shell_windows_of_this_thread().len();

    std::thread::sleep(tray::MENU_REPRESS + std::time::Duration::from_millis(100));
    press_the_icon(WM_CONTEXTMENU);
    let later = shell_windows_of_this_thread();

    println!(
        "menu {menu:?}, windows {first:?}; after the second press {after_second:?}; a press at \
         once: {at_once}; later: {later:?}"
    );
    for hwnd in later.iter().chain(first.iter()) {
        // SAFETY: windows of this thread; a gone one refuses.
        let _ = unsafe { DestroyWindow(*hwnd) };
    }

    assert_eq!(first.len(), 1, "the press opens one menu of the shell");
    assert_eq!(menu, first.first().copied(), "and the tray records it");
    assert_eq!(after_second, (None, 0), "the second press closes it");
    assert_eq!(
        at_once, 0,
        "the press that has just closed it opens nothing"
    );
    assert_eq!(later.len(), 1, "a press after that opens it again");
}

/// **Esc closes the menu, and nothing is chosen.**
#[cfg(feature = "testing")]
#[test]
fn esc_closes_the_menu_and_runs_nothing() {
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_KEYDOWN};

    let window = TestWindow::new();
    let home = TestDir::new("menu-esc");
    let _ui = attach_ui(&window, &home);

    press_the_icon(WM_CONTEXTMENU);
    let menu = tray::open_menu_window().expect("the press opens the menu");
    // SAFETY: a key to a live window of this thread.
    unsafe {
        SendMessageW(
            menu,
            WM_KEYDOWN,
            Some(WPARAM(usize::from(VK_ESCAPE.0))),
            None,
        )
    };
    pump_the_menu(menu);

    let chosen = take_the_chosen(window.handle);
    println!("after Esc: {:?}, chosen {chosen}", tray::open_menu_window());

    assert_eq!(tray::open_menu_window(), None, "Esc closes the menu");
    assert!(
        shell_windows_of_this_thread().is_empty(),
        "and the window is gone"
    );
    assert!(!chosen, "and nothing runs");
}

/// **Finding of the stand of T-120-15: a press on the icon right after Esc opens the menu again.**
/// Esc is no press on the icon, so the guard of the second press (`tray::MENU_REPRESS`) has nothing
/// to swallow; it swallowed the press all the same, and the stand lost two checks of the menu.
#[cfg(feature = "testing")]
#[test]
fn a_press_on_the_icon_right_after_esc_opens_the_menu_again() {
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_KEYDOWN};

    let window = TestWindow::new();
    let home = TestDir::new("menu-esc-again");
    let _ui = attach_ui(&window, &home);

    press_the_icon(WM_CONTEXTMENU);
    let menu = tray::open_menu_window().expect("the press opens the menu");
    // SAFETY: a key to a live window of this thread.
    unsafe {
        SendMessageW(
            menu,
            WM_KEYDOWN,
            Some(WPARAM(usize::from(VK_ESCAPE.0))),
            None,
        )
    };
    pump_the_menu(menu);
    let closed = tray::open_menu_window();

    press_the_icon(WM_CONTEXTMENU);
    let again = shell_windows_of_this_thread();
    println!("after Esc: {closed:?}; a press at once: {again:?}");
    for hwnd in &again {
        // SAFETY: windows of this thread.
        let _ = unsafe { DestroyWindow(*hwnd) };
    }

    assert_eq!(closed, None, "Esc closes the menu");
    assert_eq!(
        again.len(),
        1,
        "and a press on the icon at once opens it again"
    );
}

/// **Losing the foreground closes the menu** — a click beside it, Win, Alt+Tab: the menu must not
/// stay hanging (the lesson of Э73).
#[cfg(feature = "testing")]
#[test]
fn losing_the_foreground_closes_the_menu() {
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WA_INACTIVE, WM_ACTIVATE};

    let window = TestWindow::new();
    let home = TestDir::new("menu-focus");
    let _ui = attach_ui(&window, &home);

    press_the_icon(WM_CONTEXTMENU);
    let menu = tray::open_menu_window().expect("the press opens the menu");
    // SAFETY: a message to a live window of this thread.
    unsafe { SendMessageW(menu, WM_ACTIVATE, Some(WPARAM(WA_INACTIVE as usize)), None) };
    pump_the_menu(menu);

    // Read before the windows of a failed run are cleaned away: the cleaning clears the record.
    let left = shell_windows_of_this_thread();
    let recorded = tray::open_menu_window();
    let chosen = take_the_chosen(window.handle);
    println!("after losing the foreground: {recorded:?}, windows {left:?}");
    for hwnd in &left {
        // SAFETY: windows of this thread.
        let _ = unsafe { DestroyWindow(*hwnd) };
    }

    assert_eq!(recorded, None, "the menu goes with the foreground");
    assert!(left.is_empty(), "and its window is gone");
    assert!(!chosen, "and nothing runs");
}

/// **A chosen item runs its command once the menu is gone** — the order of the menu of Windows:
/// «Приостановить» chosen by the keys, the menu closes, the command arrives after it.
#[cfg(feature = "testing")]
#[test]
fn a_chosen_item_runs_its_command_once_the_menu_is_gone() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_RETURN};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_KEYDOWN};

    let window = TestWindow::new();
    let home = TestDir::new("menu-choice");
    let _ui = attach_ui(&window, &home);
    let before = live(Tray::enabled);

    press_the_icon(WM_CONTEXTMENU);
    let menu = tray::open_menu_window().expect("the press opens the menu");
    for key in [VK_DOWN, VK_RETURN] {
        // SAFETY: a key to a live window of this thread.
        unsafe { SendMessageW(menu, WM_KEYDOWN, Some(WPARAM(usize::from(key.0))), None) };
    }
    let unchanged_while_up = live(Tray::enabled);
    pump_the_menu(menu);
    let gone = tray::open_menu_window().is_none() && shell_windows_of_this_thread().is_empty();
    let chosen = take_the_chosen(window.handle);
    if chosen {
        tray::handle_ui_message(tray::WM_APP_MENU_CHOSEN, WPARAM(0), LPARAM(0));
    }
    let after = live(Tray::enabled);

    println!(
        "enabled {before} → while the menu goes {unchanged_while_up} → after {after}; gone {gone}, \
         chosen {chosen}"
    );

    assert_eq!(
        unchanged_while_up, before,
        "nothing runs while the menu is up"
    );
    assert!(gone, "the choice closes the menu");
    assert!(chosen, "and the command is posted to the program's window");
    assert_ne!(after, before, "«Приостановить» ran once the menu was gone");
}

/// **Opened from the keyboard — Enter or Space on the icon — the first item is marked.**
#[cfg(feature = "testing")]
#[test]
fn the_menu_opened_from_the_keyboard_marks_its_first_item() {
    const NIN_KEYSELECT: u32 = 0x0401;

    let window = TestWindow::new();
    let home = TestDir::new("menu-keys");
    let _ui = attach_ui(&window, &home);

    press_the_icon(NIN_KEYSELECT);
    let menu = tray::open_menu_window().expect("the keys open the menu");
    let focus = lang_switcher::ui::host::probe(menu).and_then(|probe| probe.focus);
    println!("the menu opened from the keyboard marks {focus:?}");
    // SAFETY: a window of this thread.
    let _ = unsafe { DestroyWindow(menu) };

    assert_eq!(focus.as_deref(), Some("Toggle"), "the first item is marked");
}

/// Prints the menu of the icon into `LANGSW_UI_MENU_DIR` for C3: its five states (plain, with the
/// letters, suspended, needing a restart, with the settings window up), in Russian and in Hebrew
/// (mirrored), both themes, 100 and 150 %. Drawn into memory by the code that draws the window.
#[cfg(feature = "testing")]
#[test]
fn print_the_menu_of_the_icon() {
    use lang_switcher::ui::canvas::{Canvas, Mode};
    use lang_switcher::ui::elements::{self, Look, State};
    use lang_switcher::ui::layout::{client_size, lay_out, menu_width};
    use lang_switcher::ui::text::{Direction, Text};
    use lang_switcher::ui::tokens::{Color, Theme};
    use lang_switcher::ui::windows::tray_menu;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

    let Some(folder) = std::env::var_os("LANGSW_UI_MENU_DIR") else {
        return;
    };
    // SAFETY: the apartment of this test's thread, for the whole test (`Art` outlives each canvas).
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let mut art = lang_switcher::ui::art::Art::new();
    let folder = std::path::Path::new(&folder);
    std::fs::create_dir_all(folder).expect("the folder of the pictures");
    let _strings = product_strings(Language::Ru);

    // C3 of stage E128: the widest menu of every language beside Russian and Hebrew.
    let widest = Language::shipped()
        .max_by(|a, b| {
            let width = |language: Language| {
                let direction = if language.is_rtl() {
                    Direction::RightToLeft
                } else {
                    Direction::LeftToRight
                };
                let text = Text::new(language.tag(), direction).expect("the text of the language");
                let (_, window) = tray_menu::states(language)
                    .into_iter()
                    .next()
                    .expect("the plain menu");
                menu_width(&window, &text)
            };
            width(*a).total_cmp(&width(*b))
        })
        .expect("a language");
    println!("the widest menu: {}", widest.tag());

    for language in [Language::Ru, widest, Language::He] {
        let rtl = language.is_rtl();
        let direction = if rtl {
            Direction::RightToLeft
        } else {
            Direction::LeftToRight
        };
        let text = Text::new(language.tag(), direction).expect("the text of the language");
        for (name, window) in tray_menu::states(language) {
            let width = menu_width(&window, &text);
            let first = lay_out(&window, client_size(width, 200.0), 1.0, rtl, &text);
            let size = client_size(width, 200.0 + first.shortfall.h);
            let layout = lay_out(&window, size, 1.0, rtl, &text);
            for theme in [Theme::Light, Theme::Dark] {
                for scale in [1.0_f32, 1.25, 1.5] {
                    let look = Look {
                        theme,
                        rtl,
                        b: layout.b,
                        h: size.h,
                        text: &text,
                    };
                    let mut canvas =
                        Canvas::in_memory(size.w, size.h, scale, Mode::Direct2D).expect("a canvas");
                    canvas.frame_with(Some(&mut art), |painter| {
                        painter.clear(Color::Bg.get(theme));
                        for item in &layout.items {
                            let state = if item.id.is_some_and(|id| window.disabled.contains(&id)) {
                                State::DISABLED
                            } else {
                                State::NORMAL
                            };
                            elements::draw(painter, &look, &item.part, item.rect, state);
                        }
                    });
                    let file = folder.join(format!(
                        "{name}-{}-{}-{}.png",
                        language.tag(),
                        if theme == Theme::Dark {
                            "dark"
                        } else {
                            "light"
                        },
                        (scale * 100.0) as u32
                    ));
                    canvas.save_png(&file).expect("the picture is written");
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------------------

/// A hidden top-level window of the same shape as the UI window of section 6.1.
///
/// The class is the system's `STATIC` rather than one of ours: `app` registers its class
/// inside `run()`, which a test cannot call, and the tray does not care what class the
/// window it is installed on has — only that the window is alive and belongs to this thread.
struct TestWindow {
    handle: HWND,
}

impl TestWindow {
    fn new() -> Self {
        // 208.236 п. 6: every tray of this file is installed on one of these windows, and so the
        // window keeps its thread out of the shell — no row under «Другие значки области
        // уведомлений» for a folder of a target and a hash of a test image (208.226). The few
        // tests about the shell itself send the thread back to it after the window is made.
        tray::keep_this_thread_out_of_the_shell(true);

        // SAFETY: `None` asks for the handle of the running executable, which cannot be
        // unloaded under us.
        let module = unsafe { GetModuleHandleW(PCWSTR::null()) }.expect("the module handle");

        // SAFETY: `STATIC` is a system window class that always exists; the window name is
        // null, which asks for no title. No `lpParam` is passed, so the `WM_CREATE` the call
        // delivers carries no pointer of ours. The handle is destroyed exactly once, in
        // `Drop`, on this same thread — which is what `DestroyWindow` requires.
        let handle = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(HINSTANCE(module.0)),
                None,
            )
        }
        .expect("a hidden window must be creatable");

        Self { handle }
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        // SAFETY: `handle` came from a successful `CreateWindowExW` on this thread and is
        // destroyed exactly once — this type is neither `Copy` nor `Clone`.
        let _ = unsafe { DestroyWindow(self.handle) };
    }
}

/// The shipped `LangSwitcher.exe`, opened as a data file so its resources can be read.
///
/// This exists because of a real property of the build, not for convenience: `embed-resource`
/// links `app.rc` into the **binary** targets of the crate, so `LangSwitcher.exe` carries the
/// icons and the version block while the integration-test executables carry no resource
/// section at all — `LoadImageW` on this process fails with `0x80070714`, "the specified
/// image file does not contain a resource section". The icons under test are the ones that
/// ship, so the tests load them out of the file that ships.
struct ProductImage {
    module: HMODULE,
}

impl ProductImage {
    fn open() -> Self {
        Self {
            module: Self::load(),
        }
    }

    /// Maps the shipped binary for resource reading.
    fn load() -> HMODULE {
        // `cargo test` puts the test executables in `<target>\debug\deps` and the binary
        // target one level up.
        let exe = std::env::current_exe()
            .expect("the test executable must have a path")
            .parent()
            .and_then(std::path::Path::parent)
            .expect("the test executable lives in <target>\\debug\\deps")
            .join("LangSwitcher.exe");

        assert!(
            exe.is_file(),
            "the product binary must be built alongside the tests: {}",
            exe.display()
        );

        let path: Vec<u16> = exe
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        // SAFETY: `path` is a NUL-terminated UTF-16 buffer owned by this frame and not moved
        // or dropped until the call returns. `None` for the reserved file handle is what the
        // signature demands. `LOAD_LIBRARY_AS_DATAFILE` maps the image for resource reading
        // only: no entry point runs, nothing is relocated and no dependency is loaded, which
        // is what makes it safe to open a binary that would refuse to execute here. The
        // handle is freed exactly once, in `Drop` — or never, for the one mapping
        // `product_strings` keeps alive for the whole run.
        unsafe { LoadLibraryExW(PCWSTR(path.as_ptr()), None, LOAD_LIBRARY_AS_DATAFILE) }
            .expect("the product binary must be openable as a data file")
    }

    /// The module handle as an `HINSTANCE`, for `LoadImageW`.
    fn instance(&self) -> HINSTANCE {
        HINSTANCE(self.module.0)
    }

    /// Whether the product binary carries a resource of this type and numeric identifier.
    #[cfg(feature = "testing")]
    fn has(&self, kind: PCWSTR, id: u16) -> bool {
        let name = PCWSTR(std::ptr::without_provenance(usize::from(id)));

        // SAFETY: as in `resource`: integer identifiers, a module loaded for this value's life.
        !unsafe { FindResourceW(Some(self.module), name, kind) }
            .0
            .is_null()
    }

    /// A copy of one resource of the product binary, by type and numeric identifier.
    fn resource(&self, kind: PCWSTR, id: u16) -> Vec<u8> {
        let name = PCWSTR(std::ptr::without_provenance(usize::from(id)));

        // SAFETY: `self.module` is loaded for the lifetime of this value. Both "strings" are
        // integer identifiers in the `MAKEINTRESOURCE` form — a value below 65536 carried in
        // the pointer — so nothing is dereferenced as a string.
        let found = unsafe { FindResourceW(Some(self.module), name, kind) };
        assert!(!found.0.is_null(), "resource {id} must be present");

        // SAFETY: `self.module` and `found` are the pair just established.
        let size = unsafe { SizeofResource(Some(self.module), found) };

        // SAFETY: the same pair.
        let block = unsafe { LoadResource(Some(self.module), found) }.expect("resource loads");

        // SAFETY: `block` came from the `LoadResource` directly above.
        let start = unsafe { LockResource(block) };
        assert!(
            !start.is_null() && size > 0,
            "resource {id} must be readable"
        );

        // SAFETY: `start` points at `size` bytes of read-only resource data inside the
        // mapping of `self.module`, which is alive for the whole of this call. The bytes are
        // copied out before the borrow ends, so nothing of the module escapes.
        unsafe { std::slice::from_raw_parts(start.cast::<u8>(), size as usize).to_vec() }
    }
}

impl Drop for ProductImage {
    fn drop(&mut self) {
        // SAFETY: `module` came from a successful `LoadLibraryExW` and is freed exactly once
        // — this type is neither `Copy` nor `Clone`. Every slice taken from it has already
        // been copied into a `Vec`, and the icons loaded from it are handles of their own,
        // independent of the mapping.
        let _ = unsafe { FreeLibrary(self.module) };
    }
}

/// Installs a tray on `window`, with the icons from the product binary and the configuration
/// in `home`.
///
/// The product image is closed as soon as the icons have been loaded: `LoadImageW` without
/// `LR_SHARED` creates icon objects of their own, which do not refer back to the mapping the
/// bits came from.
fn install(window: &TestWindow, home: &TestDir) -> Tray {
    let product = ProductImage::open();

    Tray::install_at(window.handle, product.instance(), Some(home.config()))
        .expect("the tray must install: the icons are in the product binary's resources")
}

/// The same, put where [`tray::with_tray`] can find it — task T-13-14.
///
/// [`install`] hands back a `Tray` the test owns, which is enough for everything that drives
/// the type directly, and not enough for `tray::dispatch_command`: that function reaches the
/// tray of the calling thread through the module's own thread-local and through nothing else,
/// so a test that means to measure the handler has to put a tray in that slot. The
/// configuration still lives under `%TEMP%`, exactly as everywhere else in this file.
///
/// The returned [`Attachment`] takes the tray back out on drop, running the cleanup of FR-83 —
/// which is also the last write into `home`, so it must be dropped before the directory is.
/// Declaring `window`, then `home`, then this, in that order, is what arranges it.
fn attach_ui(window: &TestWindow, home: &TestDir) -> Attachment {
    let product = ProductImage::open();

    // Finding of task T-120-20: the window of the settings puts every change in force at once, and
    // the product's road writes the `Run` key — on the machine the tests run on, with the path of
    // the test image. Every test that attaches a tray writes it here instead.
    #[cfg(feature = "testing")]
    tray::testing::write_run_key_with(record_run_key);

    tray::attach_at(window.handle, product.instance(), Some(home.config()))
        .expect("the tray must attach: the icons are in the product binary's resources")
}

/// Reads something off the tray this thread has attached.
fn live<R>(f: impl FnOnce(&Tray) -> R) -> R {
    tray::with_tray(|tray| f(tray)).expect("this thread has a tray attached by `attach_ui`")
}

/// Changes something on it — «Применить» is the only caller, and it is the one step of the
/// audit's scenario that has no menu command behind it.
fn live_mut<R>(f: impl FnOnce(&mut Tray) -> R) -> R {
    tray::with_tray(f).expect("this thread has a tray attached by `attach_ui`")
}

/// A directory under `%TEMP%` that removes itself, panic or no panic.
///
/// Same shape as the one in `tests\settings.rs`, and written out for the same reason: there
/// is no temporary-directory crate in the dependency list of section 3.2 of SPEC.
struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lang_switcher_t014_{}_{}_{label}",
            std::process::id(),
            unique
        ));
        fs::create_dir_all(&path).expect("the temporary directory must be creatable");
        Self { path }
    }

    /// Path of `config.toml` inside this directory. The file is not created.
    fn config(&self) -> PathBuf {
        self.path.join(CONFIG_FILE_NAME)
    }

    /// Names of everything currently in the directory, sorted — task T-13-6.
    ///
    /// The same helper `tests\settings.rs` has, and it is here for the same reason: what a save
    /// left behind is as much a fact as what it wrote, and a stray `config.toml.bad` or a
    /// temporary of an unfinished atomic write is only visible by listing the folder.
    fn entries(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.path)
            .expect("the temporary directory must be readable")
            .map(|entry| {
                entry
                    .expect("the directory entry must be readable")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// The lines of the menu.
fn item_count(menu: &Menu) -> i32 {
    i32::try_from(menu.entries().len()).expect("a menu is short")
}

/// The line at `position`.
fn entry_at(menu: &Menu, position: u32) -> &MenuEntry {
    &menu.entries()[usize::try_from(position).expect("a position fits in a usize")]
}

fn is_checked(menu: &Menu, position: u32) -> bool {
    matches!(entry_at(menu, position), MenuEntry::Item(item) if item.checked)
}

/// Unavailable: drawn as unavailable and answering no press.
fn is_grayed(menu: &Menu, position: u32) -> bool {
    matches!(entry_at(menu, position), MenuEntry::Item(item) if !item.enabled)
}

/// The same fact as [`is_grayed`]: one record decides both the look and the press.
fn is_disabled(menu: &Menu, position: u32) -> bool {
    is_grayed(menu, position)
}
// =========================================================================================
// FR-90б — the flag of the layout, task T-119-2
// =========================================================================================

/// **Task T-119-2, FR-90б — the flag is the icon only while the check box is on, and with it off
/// the program is 1.6.1.** With `general.tray_flag` off (the default) a reading of the layout
/// leaves nothing behind and the record carries the icon of FR-90; on, the record carries the
/// flag of the layout handed in and follows the next one; off again, the very icon of FR-90 is
/// back and the flag is gone from memory.
///
/// Red before (on `46673be`): the tray has no flag at all — `flag_on`, `show_flag_of` and
/// `flag_layout` do not exist.
#[test]
fn the_flag_is_the_icon_only_while_the_check_box_is_on() {
    use lang_switcher::layouts::LayoutId;

    let _flag = flag_tests();

    let window = TestWindow::new();
    let product = ProductImage::open();
    let mut tray = Tray::install_at(window.handle, product.instance(), None)
        .expect("the tray must install: the icons are in the product binary's resources");

    let english = LayoutId::from_raw(0x0409_0409);
    let russian = LayoutId::from_raw(0x0419_0419);

    assert!(!tray.flag_on(), "off by default — section 7");
    let plain = tray.shown_icon();

    tray.show_flag_of(Some(english));
    assert_eq!(
        tray.flag_layout(),
        None,
        "with the flag off nothing of it exists"
    );
    assert_eq!(
        tray.shown_icon(),
        plain,
        "and the icon is the icon of FR-90"
    );

    let mut on = tray.config().clone();
    on.general.tray_icon = TrayIcon::Flag;
    tray.replace_config(on);
    tray.show_flag_of(Some(english));

    assert_eq!(
        tray.flag_layout(),
        Some(english),
        "the flag shows the layout handed in"
    );
    assert_ne!(tray.shown_icon(), plain, "and the record carries the flag");

    tray.show_flag_of(Some(russian));
    assert_eq!(
        tray.flag_layout(),
        Some(russian),
        "and follows the next one"
    );

    tray.show_flag_of(None);
    assert_eq!(
        tray.flag_layout(),
        Some(russian),
        "a blind reading keeps the layout last known"
    );

    let mut off = tray.config().clone();
    off.general.tray_icon = TrayIcon::Plain;
    tray.replace_config(off);

    assert_eq!(
        tray.flag_layout(),
        None,
        "off again: the flag is gone from memory"
    );
    assert_eq!(tray.shown_icon(), plain, "and the icon of FR-90 is back");
}

/// **Task T-119-2 — the tooltip of the flag names the layout first and the program under it.**
#[test]
fn the_tooltip_of_the_flag_names_the_layout_and_then_the_program() {
    use lang_switcher::layouts::LayoutId;

    let _guard = product_strings(Language::Ru);
    let tip = tray::flag_tip(LayoutId::from_raw(0x0409_0409), true);
    let (first, second) = tip.split_once('\n').expect("two lines");

    println!("{tip:?}");
    assert!(
        first.contains("English"),
        "the language of the layout in its own words: {first}"
    );
    assert_eq!(
        second,
        tray::icon_tip(true),
        "and the tooltip of FR-90 under it"
    );
}

/// **Task T-128-1, the guard of stage E128 — after the update the icon is the icon 1.9.0 showed.**
/// The file of 1.9.0 — the check box `tray_flag` and no `tray_icon` — read by the tray itself, the
/// road of an update: `true` is the flag of the layout, the very face 1.9.0 drew for it
/// (`flags::face_of`); `false` is the icon of FR-90, with nothing of the flag in memory and no
/// subscription to the list.
///
/// Red before (on `df30cf3`): `Tray::shown_face` and `TrayIcon` do not exist, the test does not
/// build; what it catches is shown by the experiments of the report (`ITOG-E128.md`).
#[test]
fn after_the_update_a_file_of_1_9_0_shows_the_icon_1_9_0_showed() {
    use lang_switcher::flags::{self, Face};
    use lang_switcher::layouts::LayoutId;

    let _flag = flag_tests();
    let english = LayoutId::from_raw(0x0409_0409);

    for on in [true, false] {
        let window = TestWindow::new();
        let home = TestDir::new(if on {
            "e128-guard-flag"
        } else {
            "e128-guard-plain"
        });
        // The file 1.9.0 writes, key for key — its schema is 10.
        let original = format!(
            "schema_version = 10\n\
             \n\
             [general]\n\
             enabled = true\n\
             autostart = false\n\
             language = \"ru\"\n\
             theme = \"system\"\n\
             tray_flag = {on}\n"
        );
        fs::write(home.config(), &original).expect("the file of 1.9.0 must be writable");

        let mut tray = install(&window, &home);
        // ⚠ With the flag on, the install reads the layout of the window in front of the machine the
        // tests run on: what the tray shows before the reading handed in below is that machine's.
        let plain = tray.shown_icon();
        tray.show_flag_of(Some(english));

        if on {
            assert_eq!(tray.config().general.tray_icon, TrayIcon::Flag);
            assert!(tray.flag_on(), "the check box of 1.9.0 on is the flag");
            assert_eq!(
                tray.shown_face(),
                Some(flags::face_of(english)),
                "the face 1.9.0 drew for the layout"
            );
            assert!(
                matches!(tray.shown_face(), Some(Face::Flag(_))),
                "a flag, not the letters"
            );
        } else {
            assert_eq!(tray.config().general.tray_icon, TrayIcon::Plain);
            assert!(!tray.flag_on(), "the check box off is the plain icon");
            assert_eq!(tray.flag_layout(), None, "nothing of the flag exists");
            assert_eq!(tray.shown_face(), None);
            assert_eq!(tray.shown_icon(), plain, "the icon of FR-90");
            assert!(!tray.watches_the_list(), "and no subscription at rest");
        }

        assert_eq!(
            fs::read_to_string(home.config()).expect("the file must still be readable"),
            original,
            "an update that only reads the file leaves it as 1.9.0 wrote it"
        );
    }
}

/// **Task T-128-2 — the choice «Буквы» is the plate of the letters of the layout, a country with a
/// flag included, and it follows the layout as the flag does.** From the flag to the letters and
/// back the record is drawn anew in the same update; the subscription is the flag's.
///
/// Red before (on `df30cf3`): `TrayIcon::Letters` does not exist, the test does not build.
#[test]
fn the_letters_are_the_icon_while_the_letters_are_chosen() {
    use lang_switcher::flags::Face;
    use lang_switcher::layouts::LayoutId;

    let _flag = flag_tests();

    let window = TestWindow::new();
    let product = ProductImage::open();
    let mut tray = Tray::install_at(window.handle, product.instance(), None)
        .expect("the tray must install: the icons are in the product binary's resources");

    let english = LayoutId::from_raw(0x0409_0409);
    let russian = LayoutId::from_raw(0x0419_0419);
    let plain = tray.shown_icon();

    let mut letters = tray.config().clone();
    letters.general.tray_icon = TrayIcon::Letters;
    tray.replace_config(letters);
    tray.show_flag_of(Some(english));

    assert!(tray.flag_on(), "the letters follow the layout");
    assert!(tray.watches_the_list(), "with the subscription of the flag");
    assert_eq!(tray.shown_face(), Some(Face::Letters("EN".to_owned())));
    assert_ne!(tray.shown_icon(), plain, "the record carries the letters");

    tray.show_flag_of(Some(russian));
    assert_eq!(
        tray.shown_face(),
        Some(Face::Letters("RU".to_owned())),
        "and follow the next one"
    );

    let mut flag = tray.config().clone();
    flag.general.tray_icon = TrayIcon::Flag;
    tray.replace_config(flag);
    assert!(
        matches!(tray.shown_face(), Some(Face::Flag(_))),
        "the flag in the same update: {:?}",
        tray.shown_face()
    );

    // ⚠ `replace_config` reads the layout of the window in front of the machine the tests run on; the
    // reading handed in after it is what the test knows.
    let mut back = tray.config().clone();
    back.general.tray_icon = TrayIcon::Letters;
    tray.replace_config(back);
    assert!(
        matches!(tray.shown_face(), Some(Face::Letters(_))),
        "the letters in the same update: {:?}",
        tray.shown_face()
    );
    tray.show_flag_of(Some(russian));
    assert_eq!(tray.shown_face(), Some(Face::Letters("RU".to_owned())));

    let mut off = tray.config().clone();
    off.general.tray_icon = TrayIcon::Plain;
    tray.replace_config(off);
    assert_eq!(tray.shown_face(), None);
    assert_eq!(tray.shown_icon(), plain, "the icon of FR-90 is back");
    assert!(!tray.watches_the_list(), "and the subscription is gone");
}

/// **Task T-119-4 — the subscription to the list of layouts and the switch of the posts live
/// exactly while the check box is on.** Off by default: `flags::is_on` says no and no subscription
/// is held; on: both; off again: neither.
/// One test of the flag at a time: [`lang_switcher::flags::is_on`] is one switch for the process.
fn flag_tests() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn the_watch_of_the_flag_lives_exactly_while_the_check_box_is_on() {
    let _flag = flag_tests();
    let window = TestWindow::new();
    let product = ProductImage::open();
    let mut tray = Tray::install_at(window.handle, product.instance(), None)
        .expect("the tray must install: the icons are in the product binary's resources");

    assert!(
        !lang_switcher::flags::is_on(),
        "off: the posts are switched off"
    );
    assert!(!tray.watches_the_list(), "off: no subscription");

    let mut on = tray.config().clone();
    on.general.tray_icon = TrayIcon::Flag;
    tray.replace_config(on);

    assert!(
        lang_switcher::flags::is_on(),
        "on: the posts are switched on"
    );
    assert!(
        tray.watches_the_list(),
        "on: the list of layouts of explorer is watched"
    );

    let mut off = tray.config().clone();
    off.general.tray_icon = TrayIcon::Plain;
    tray.replace_config(off);

    assert!(!lang_switcher::flags::is_on(), "off again");
    assert!(!tray.watches_the_list(), "and the subscription is gone");
}

/// **Task T-119-3, решение 208.88: a left click on the icon opens the list of layouts of Windows**
/// — «как если бы нажали по стандартному значку rus/eng». ⭐ **Task T-128-5, решение 208.262 (6):
/// whatever the icon** — plain, flag or letters. The right click, the menu key and Shift+F10
/// (`WM_CONTEXTMENU`) keep the menu of FR-91, and so do Enter and Space (`NIN_KEYSELECT`) — the
/// one way to the menu from the keyboard.
///
/// Red before (on `df30cf3`): with the flag off the left click was the menu (1.6.1) — the plain
/// icon's arm below fails there.
#[test]
fn a_click_on_the_icon_opens_the_list_whatever_the_icon_and_the_right_click_the_menu() {
    let _flag = flag_tests();
    let window = TestWindow::new();
    let product = ProductImage::open();
    let mut tray = Tray::install_at(window.handle, product.instance(), None)
        .expect("the tray must install: the icons are in the product binary's resources");
    let left = LPARAM(0x0400); // NIN_SELECT
    let keys = LPARAM(0x0401); // NIN_KEYSELECT
    let right = LPARAM(WM_CONTEXTMENU as isize);
    let at = packed_point(100, 100);

    for icon in [TrayIcon::Plain, TrayIcon::Flag, TrayIcon::Letters] {
        let mut config = tray.config().clone();
        config.general.tray_icon = icon;
        tray.replace_config(config);

        let reaction = tray.handle_message(WM_APP + 2, at, left);
        assert!(
            matches!(reaction, Reaction::OpenList),
            "{icon:?}: the left click opens the list of layouts — not {reaction:?}"
        );

        let reaction = tray.handle_message(WM_APP + 2, at, right);
        assert!(
            matches!(reaction, Reaction::ShowMenu { .. }),
            "{icon:?}: the right click is the menu — not {reaction:?}"
        );

        let reaction = tray.handle_message(WM_APP + 2, at, keys);
        assert!(
            matches!(
                reaction,
                Reaction::ShowMenu {
                    from_the_keyboard: true,
                    ..
                }
            ),
            "{icon:?}: Enter and Space are the menu — not {reaction:?}"
        );
    }

    let mut off = tray.config().clone();
    off.general.tray_icon = TrayIcon::Plain;
    tray.replace_config(off);
}

/// **Task T-128-5 — a list opened with the plain icon holds the subscription to the list closing
/// for its own time, and gives it back with the session.** At rest the plain icon holds nothing
/// (the program of 1.9.0 with the flag off); a session of a list takes the subscription and tells
/// the watcher a list is asked for; its end — however it ends — gives both back. With the flag the
/// subscription is the flag's and stays.
#[cfg(feature = "testing")]
#[test]
fn a_list_of_the_plain_icon_holds_the_subscription_for_its_own_time() {
    let _flag = flag_tests();
    let window = TestWindow::new();
    let home = TestDir::new("e128-list-session");
    let _ui = attach_ui(&window, &home);

    assert!(!live(Tray::watches_the_list), "plain at rest: nothing held");
    assert!(!lang_switcher::flags::list_asked());

    live_mut(tray::testing::begin_list_session);
    assert!(live(Tray::list_is_in_session), "the session is open");
    assert!(live(Tray::watches_the_list), "with the subscription");
    assert!(lang_switcher::flags::list_asked(), "and the watcher told");

    live_mut(Tray::end_list_session);
    assert!(!live(Tray::list_is_in_session));
    assert!(
        !live(Tray::watches_the_list),
        "the subscription went with it"
    );
    assert!(!lang_switcher::flags::list_asked(), "and the watcher told");

    // With the flag the subscription is the flag's: the end of a session leaves it.
    let mut flag = live(|tray| tray.config().clone());
    flag.general.tray_icon = TrayIcon::Flag;
    live_mut(|tray| tray.replace_config(flag));
    live_mut(tray::testing::begin_list_session);
    live_mut(Tray::end_list_session);
    assert!(
        live(Tray::watches_the_list),
        "the flag's subscription stays"
    );

    let mut plain = live(|tray| tray.config().clone());
    plain.general.tray_icon = TrayIcon::Plain;
    live_mut(|tray| tray.replace_config(plain));
    assert!(!live(Tray::watches_the_list));
}

/// **FR-82 since 1.8.0 — task T-119-14, решение 208.148: a second start asks the running copy to
/// open its settings, and tells the person «уже работает» only when the request did not reach it.**
/// A bench that silences the notification (a debug copy beside the person's own program) asks for
/// nothing at all: the person's program must not get a settings window from a test.
#[test]
fn a_second_start_asks_the_running_copy_before_it_tells_the_person() {
    use lang_switcher::app::second_start_tells_the_person;

    let asked = Cell::new(0);

    assert!(
        !second_start_tells_the_person(false, || {
            asked.set(asked.get() + 1);
            true
        }),
        "the request reached the running copy: no notification"
    );
    assert_eq!(asked.get(), 1, "and the running copy was asked once");

    assert!(
        second_start_tells_the_person(false, || {
            asked.set(asked.get() + 1);
            false
        }),
        "the request did not reach it (no window, a refusal, another integrity level): the \
         notification of FR-82, as before"
    );
    assert_eq!(asked.get(), 2);

    assert!(
        !second_start_tells_the_person(true, || {
            asked.set(asked.get() + 1);
            true
        }),
        "a bench: no notification"
    );
    assert_eq!(asked.get(), 2, "and nothing asked of the running copy");
}

/// **The one-shot timers of the UI window do not share an identifier** (tasks T-119-3, T-119-4,
/// T-119-14): the re-readings of the flag, the three of a list opened by a click on the flag, the
/// settings a second start brings forward — and the letters' tick, `2`.
#[test]
fn the_timers_of_the_ui_window_are_distinct() {
    let mut ids: Vec<usize> = lang_switcher::flags::REREAD_TIMERS.to_vec();
    ids.extend(lang_switcher::flags::LIST_TIMERS);
    ids.push(tray::SECOND_START_TIMER);

    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();

    assert_eq!(sorted.len(), ids.len(), "two timers of one window: {ids:?}");
    assert!(!ids.contains(&2), "2 is the letters' tick");
}

#[cfg(feature = "testing")]
thread_local! {
    /// What the product last asked of the `Run` key on this thread — the stand-in of
    /// [`attach_ui`]; none — it asked nothing.
    static RUN_KEY_ASKED: Cell<Option<bool>> = const { Cell::new(None) };
}

/// The writer of the `Run` key every test that attaches a tray hands in: it writes nothing and
/// remembers what was asked.
#[cfg(feature = "testing")]
fn record_run_key(on: bool) -> windows::core::Result<()> {
    RUN_KEY_ASKED.with(|asked| asked.set(Some(on)));
    Ok(())
}

/// What the product last asked of the `Run` key on this thread.
#[cfg(feature = "testing")]
fn run_key_asked() -> Option<bool> {
    RUN_KEY_ASKED.with(Cell::get)
}

// ---------------------------------------------------------------------------------------
// The window of the settings on the shell — task T-120-20
// ---------------------------------------------------------------------------------------
//
// The content of the window is spoken to as the shell speaks to it — `Content::event`. Where a
// setting is checked, the window stands over the tray this thread attached and puts its changes in
// force the product's way (`tray::apply_settings_now`): what is read is the setting in force — the
// tray's configuration, the file, and what the thread of the input reads — and not the look.
// Where the window's own behaviour is checked (the capture, the counts, the refused write), its
// changes are only recorded.

#[cfg(feature = "testing")]
mod window_of_the_settings {
    use super::*;
    use lang_switcher::settings::Config;
    use lang_switcher::ui::host::Content;
    use lang_switcher::ui::scene::Event;
    use lang_switcher::ui::windows::settings::{Id, Section, Settings};
    use std::rc::Rc;
    use std::time::Duration;

    /// `VK_F9`, `VK_ESCAPE`, `VK_SHIFT`, `VK_CONTROL`.
    const F9: u16 = 0x78;
    const ESCAPE: u16 = 0x1B;
    const SHIFT: u16 = 0x10;
    const CONTROL: u16 = 0x11;

    /// The window over the tray of this thread, putting its changes in force the product's way.
    fn over_the_tray() -> Settings {
        let config = tray::config_now().expect("a tray is attached");
        let language = config.general.language.in_force();
        Settings::new(
            config,
            language,
            Box::new(|config| tray::apply_settings_now(config).unwrap_or(false)),
        )
    }

    /// A window over the default configuration in Russian whose changes are only recorded; the
    /// file takes them while `answers` says so, one answer per change asked.
    fn recorded(answers: &[bool]) -> (Settings, Rc<RefCell<Vec<Config>>>) {
        let applied = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&applied);
        let answers = answers.to_vec();
        let window = Settings::with_session(
            Config::default(),
            Language::Ru,
            Vec::new(),
            Box::new(move |config| {
                let mut log = log.borrow_mut();
                log.push(config.clone());
                answers.get(log.len() - 1).copied().unwrap_or(true)
            }),
        );
        (window, applied)
    }

    /// Every word and value the window shows now.
    fn shown(window: &Settings) -> String {
        format!("{:?}", window.describe())
    }

    /// A string of the window in Russian.
    fn ru(id: u16) -> String {
        settings::text_in(Language::Ru, id)
    }

    /// One setting changed in the window: in force in the tray, in the file, and where the thread
    /// of the input reads it. The tray starts from the default configuration changed by `start`,
    /// written to the file, and everything is put back afterwards.
    fn goes_in_force<T: PartialEq + std::fmt::Debug>(
        label: &str,
        start: impl FnOnce(&mut Config),
        act: impl FnOnce(&mut Settings, &Config),
        read: impl Fn(&Config) -> T,
        read_by_input: impl Fn() -> T,
    ) {
        let window = TestWindow::new();
        let home = TestDir::new(label);
        let mut first = Config::default();
        start(&mut first);
        settings::write_to(&home.config(), &first).expect("the first file is written");
        let _locale = locale_turn();
        let _toggle = toggle_turn();
        let _ui = attach_ui(&window, &home);
        let before = live(|tray| tray.config().clone());
        let mut settings_window = over_the_tray();

        act(&mut settings_window, &before);

        let in_force = live(|tray| read(tray.config()));
        let on_disk = read(&settings::read_or_default(&home.config()).0);
        let input = read_by_input();
        let shows = read(&settings_window.config);
        tray::apply_settings_now(&before);

        println!(
            "{label}: {:?} → in force {in_force:?}, on disk {on_disk:?}, input {input:?}, window \
             {shows:?}",
            read(&before)
        );
        assert_ne!(
            in_force,
            read(&before),
            "{label}: the change made in the window is in force at once, no other button pressed"
        );
        assert_eq!(on_disk, in_force, "{label}: the file holds it");
        assert_eq!(input, in_force, "{label}: the thread of the input reads it");
        assert_eq!(
            shows, in_force,
            "{label}: and the window shows what is in force"
        );
    }

    #[test]
    fn autostart_goes_in_force_and_to_the_run_key() {
        goes_in_force(
            "t20-autostart",
            |_| {},
            |window, before| {
                window.event(Event::Toggled(Id::Autostart, !before.general.autostart));
            },
            |config| config.general.autostart,
            || run_key_asked().expect("the change asks the `Run` key of FR-93"),
        );
    }

    #[test]
    fn the_sound_goes_in_force() {
        goes_in_force(
            "t20-sound",
            |_| {},
            |window, before| {
                window.event(Event::Toggled(Id::Sound, !before.feedback.sound));
            },
            |config| config.feedback.sound,
            lang_switcher::app::sound_enabled,
        );
    }

    #[test]
    fn the_selected_text_goes_in_force() {
        goes_in_force(
            "t20-selection",
            |_| {},
            |window, before| {
                window.event(Event::Toggled(Id::Selection, !before.selection.enabled));
            },
            |config| config.selection.enabled,
            || live(|tray| lang_switcher::selection::is_enabled(&tray.config().selection)),
        );
    }

    /// From on to off: turning it on brings the hint of T-119-5 up by the notification area, a
    /// window on the screen of the machine the tests run on.
    #[test]
    fn the_flag_of_the_layout_goes_in_force() {
        let _flag = flag_tests();
        goes_in_force(
            "t20-flag",
            |config| config.general.tray_icon = TrayIcon::Flag,
            |window, _| {
                // T-128-3: «Обычный», the first segment of the choice «Значок в трее».
                window.event(Event::Selected(Id::TrayIcon, 0));
            },
            |config| config.general.tray_icon == TrayIcon::Flag,
            || live(Tray::flag_on),
        );
    }

    /// T-128-3: the choice of the tray icon in force at once — from the letters to the flag (both follow
    /// the layout, so no hint of T-119-5 comes up on the screen of the machine the tests run on).
    #[test]
    fn the_choice_of_the_tray_icon_goes_in_force() {
        let _flag = flag_tests();
        goes_in_force(
            "e128-choice",
            |config| config.general.tray_icon = TrayIcon::Letters,
            |window, _| {
                // «Флаг», the second segment of «Значок в трее».
                window.event(Event::Selected(Id::TrayIcon, 1));
            },
            |config| config.general.tray_icon,
            || live(|tray| tray.config().general.tray_icon),
        );
    }

    /// The switch of the window and the switch of «От автора» are one setting: what the window
    /// turned off is what «От автора» reads (T-120-17) — `[letters] release_window`, the window
    /// «Обновлено» (решение 208.119); this test read the feed, and so held Д6 in place.
    #[test]
    fn the_news_go_in_force_for_both_switches() {
        goes_in_force(
            "t20-release-window",
            |_| {},
            |window, before| {
                window.event(Event::Toggled(Id::Updates, !before.letters.release_window));
            },
            |config| config.letters.release_window,
            || lang_switcher::letters::state_now().release_window,
        );
    }

    #[test]
    fn the_journal_goes_in_force() {
        goes_in_force(
            "t20-log",
            |_| {},
            |window, before| {
                window.event(Event::Toggled(Id::Log, !before.diagnostics.log_enabled));
            },
            |config| config.diagnostics.log_enabled,
            diag::log_enabled,
        );
    }

    #[test]
    fn the_language_goes_in_force() {
        let session = lang_switcher::layouts::enumerate().unwrap_or_default();
        let order = settings::language_order_on_this_machine(&session);
        goes_in_force(
            "t20-language",
            |_| {},
            |window, before| {
                let now = before.general.language.in_force();
                let other = order
                    .languages
                    .iter()
                    .position(|language| *language != now)
                    .expect("more than one language");
                window.event(Event::Selected(Id::Language, other));
            },
            |config| config.general.language.in_force(),
            settings::ui_language,
        );
    }

    #[test]
    fn the_theme_goes_in_force() {
        goes_in_force(
            "t20-theme",
            |_| {},
            |window, before| {
                let dark = settings::theme_combo_index(ThemeSetting::Dark);
                let light = settings::theme_combo_index(ThemeSetting::Light);
                let index = if before.general.theme == ThemeSetting::Dark {
                    light
                } else {
                    dark
                };
                window.event(Event::Selected(Id::Theme, index));
            },
            |config| config.general.theme,
            || {
                tray::config_now()
                    .expect("a tray is attached")
                    .general
                    .theme
            },
        );
    }

    /// A key taken by the capture is put in force once the capture is over.
    #[test]
    fn the_hotkey_goes_in_force() {
        goes_in_force(
            "t20-hotkey",
            |_| {},
            |window, _| {
                window.event(Event::Pressed(Id::HotkeySet));
                window.event(Event::KeyDown {
                    id: Id::Hotkey,
                    vk: F9,
                });
            },
            |config| config.hotkey.binding(),
            || Some(hook::hotkey()),
        );
    }

    #[test]
    fn the_mode_of_the_layouts_goes_in_force() {
        goes_in_force(
            "t20-mode",
            |_| {},
            |window, before| {
                let cycle = before.layouts.mode == settings::LayoutMode::Pair;
                window.event(Event::Selected(Id::Mode, usize::from(cycle)));
            },
            |config| lang_switcher::layouts::Configured::from_settings(&config.layouts),
            lang_switcher::layouts::published,
        );
    }

    /// The second layout of the pair, where the machine has two layouts at least.
    #[test]
    fn the_pair_goes_in_force() {
        let session = lang_switcher::layouts::enumerate().unwrap_or_default();
        if session.len() < 2 {
            println!("SKIP: {} layout(s) on this machine", session.len());
            return;
        }
        goes_in_force(
            "t20-pair",
            |_| {},
            |window, before| {
                let other = (0..session.len())
                    .find(|index| {
                        settings::spec_text(session[*index], &session) != before.layouts.pair_target
                    })
                    .expect("another layout");
                window.event(Event::Selected(Id::PairTarget, other));
            },
            |config| lang_switcher::layouts::Configured::from_settings(&config.layouts),
            lang_switcher::layouts::published,
        );
    }

    #[test]
    fn an_exclusion_added_goes_in_force() {
        const NAME: &str = "t120-probe.exe";
        goes_in_force(
            "t20-exclusion-add",
            |_| {},
            |window, _| {
                window.event(Event::Edited(Id::ExclusionName, NAME.to_owned()));
                window.event(Event::Pressed(Id::Add));
            },
            |config| config.exclusions.processes.iter().any(|name| name == NAME),
            || lang_switcher::guard::is_excluded_name(NAME),
        );
    }

    #[test]
    fn an_exclusion_removed_goes_in_force() {
        const NAME: &str = "t120-probe.exe";
        goes_in_force(
            "t20-exclusion-remove",
            |config| config.exclusions.processes = vec![NAME.to_owned()],
            |window, _| {
                window.event(Event::RowChecked(Id::Exclusions, 0, true));
                window.event(Event::Pressed(Id::Remove));
            },
            |config| config.exclusions.processes.iter().any(|name| name == NAME),
            || lang_switcher::guard::is_excluded_name(NAME),
        );
    }

    /// A file that refuses the write: the note at the top of the section, the switch back, the
    /// setting in force as it was — and the note gone after the next write that succeeds.
    #[test]
    fn a_refused_write_steps_the_change_back_and_says_so() {
        let _strings = product_strings(Language::Ru);
        let (mut window, applied) = recorded(&[false, true, true]);
        let sound = window.config.feedback.sound;
        let note = ru(settings::IDS_SETTINGS_NOT_SAVED);

        window.event(Event::Toggled(Id::Sound, !sound));
        let refused = shown(&window);
        let asked = applied.borrow().len();
        let back = window.config.feedback.sound;
        window.event(Event::Toggled(
            Id::Selection,
            !window.config.selection.enabled,
        ));
        let after = shown(&window);

        println!("asked {asked}; sound {sound} → {back}");
        assert_eq!(back, sound, "the switch went back");
        assert_eq!(
            asked, 2,
            "the change asked, and the configuration in force put back in its place"
        );
        assert_eq!(
            applied.borrow()[1].feedback.sound,
            sound,
            "what was put back is the setting as it was"
        );
        assert!(
            refused.contains(&note),
            "the note says the change was not saved"
        );
        assert!(
            !after.contains(&note),
            "and goes after the next write that succeeds"
        );
    }

    /// The capture: the hotkey is suspended while it lives, nothing is put in force in it, and the
    /// key taken is put in force after the hotkey came back — C6 of the sheet.
    #[test]
    fn a_key_taken_is_put_in_force_after_the_capture_ends() {
        let _strings = product_strings(Language::Ru);
        let _toggle = toggle_turn();
        let (mut window, applied) = recorded(&[]);
        window.section = Section::Hotkey;
        let before = hook::hotkey();

        window.event(Event::Pressed(Id::HotkeySet));
        let suspended = hook::hotkey();
        let prompt = shown(&window).contains(&ru(settings::IDS_CAPTURE_PROMPT));
        let during = applied.borrow().len();
        window.event(Event::KeyDown {
            id: Id::Hotkey,
            vk: F9,
        });
        let after = hook::hotkey();

        println!("hotkey {before:?} → in the capture {suspended:?} → after {after:?}");
        assert!(prompt, "the field invites the key");
        assert_eq!(
            suspended.0, 0,
            "the hotkey is suspended in the capture (FR-02)"
        );
        assert_eq!(during, 0, "nothing is put in force while it is");
        assert!(!window.capturing(), "the press ends the capture");
        assert_eq!(
            after, before,
            "the session gave the callback its hotkey back"
        );
        assert_eq!(
            applied
                .borrow()
                .last()
                .and_then(|config| config.hotkey.binding()),
            Some((F9, 0)),
            "and the key taken was put in force"
        );
    }

    #[test]
    fn escape_cancels_the_capture_and_changes_nothing() {
        let _strings = product_strings(Language::Ru);
        let _toggle = toggle_turn();
        let (mut window, applied) = recorded(&[]);
        window.section = Section::Hotkey;
        let before = hook::hotkey();
        let name = settings::effective_hotkey_name(&window.config.hotkey);

        window.event(Event::Pressed(Id::HotkeySet));
        window.event(Event::KeyDown {
            id: Id::Hotkey,
            vk: ESCAPE,
        });

        assert!(!window.capturing(), "Esc ends the capture");
        assert!(applied.borrow().is_empty(), "and puts nothing in force");
        assert_eq!(hook::hotkey(), before, "the hotkey is back");
        assert!(
            shown(&window).contains(&name),
            "the field shows the key it had"
        );
    }

    #[test]
    fn a_modifier_alone_is_refused_and_the_capture_waits() {
        let _strings = product_strings(Language::Ru);
        let _toggle = toggle_turn();
        let (mut window, applied) = recorded(&[]);
        window.section = Section::Hotkey;
        let refusals = settings::capture_refusals();

        window.event(Event::Pressed(Id::HotkeySet));
        window.event(Event::KeyDown {
            id: Id::Hotkey,
            vk: CONTROL,
        });
        // Решение 208.237 п. 2: while the `Ctrl` is down it may begin the tap of `Ctrl+Alt` — the
        // refusal is said on its release.
        assert!(
            !shown(&window).contains(&ru(settings::IDS_CAPTURE_MODIFIER)),
            "nothing is refused while it may be a tap"
        );
        window.event(Event::KeyUp {
            id: Id::Hotkey,
            vk: CONTROL,
        });

        assert!(
            window.capturing(),
            "a refusal is «not that one», the capture stays"
        );
        assert!(
            shown(&window).contains(&ru(settings::IDS_CAPTURE_MODIFIER)),
            "and the line under the field says why"
        );
        assert!(applied.borrow().is_empty(), "nothing is put in force");
        assert!(
            settings::capture_refusals() > refusals,
            "the refusal is counted (T-71-3)"
        );
        window.event(Event::Pressed(Id::HotkeySet));
        assert!(!window.capturing(), "«Отмена» ends it");
    }

    #[test]
    fn two_shifts_are_the_double_press() {
        let _strings = product_strings(Language::Ru);
        let _toggle = toggle_turn();
        let (mut window, applied) = recorded(&[]);
        window.section = Section::Hotkey;

        window.event(Event::Pressed(Id::HotkeySet));
        for _ in 0..2 {
            window.event(Event::KeyDown {
                id: Id::Hotkey,
                vk: SHIFT,
            });
            window.event(Event::KeyUp {
                id: Id::Hotkey,
                vk: SHIFT,
            });
        }

        assert!(!window.capturing(), "the second tap ends the capture");
        assert!(
            applied
                .borrow()
                .last()
                .is_some_and(|config| config.hotkey.is_double_tap()),
            "with the double press of Shift taken"
        );
        assert!(
            shown(&window).contains(&ru(settings::IDS_CAPTURE_DOUBLE_NOTE)),
            "and said once under the field"
        );
    }

    /// The moments 3 and 4 of 157.18: «Shift…» while the pair is open, the invitation again once the
    /// timer of the pair ends it; the line «Ещё раз Shift…» stays.
    #[test]
    fn a_pair_the_second_shift_never_came_to_ends_on_the_timer() {
        let _strings = product_strings(Language::Ru);
        let _toggle = toggle_turn();
        let (mut window, _) = recorded(&[]);
        window.section = Section::Hotkey;
        let again = ru(settings::IDS_CAPTURE_SHIFT_AGAIN);

        window.event(Event::Pressed(Id::HotkeySet));
        let at_rest = window.timer();
        window.event(Event::KeyDown {
            id: Id::Hotkey,
            vk: SHIFT,
        });
        window.event(Event::KeyUp {
            id: Id::Hotkey,
            vk: SHIFT,
        });
        let open = shown(&window);
        let ticking = window.timer();
        window.hurry(Duration::from_millis(hook::DOUBLE_TAP_MS.into()));
        window.event(Event::Timer);
        let over = shown(&window);

        println!(
            "timer at rest {at_rest:?}, in the pair {ticking:?}, after {:?}",
            window.timer()
        );
        assert_eq!(at_rest, None, "nothing ticks in a capture with no pair");
        assert!(
            open.contains("Shift…") && open.contains(&again),
            "«Shift…» in the pair"
        );
        assert!(
            ticking.is_some_and(|ms| ms <= hook::DOUBLE_TAP_MS),
            "the timer of the pair runs"
        );
        assert!(
            window.capturing(),
            "the end of the pair is not the end of the capture"
        );
        assert!(
            !over.contains("Shift…"),
            "the field says the invitation again"
        );
        assert!(over.contains(&again), "the line stays till the next press");
        assert_eq!(window.timer(), None, "and the timer is dead");
    }

    #[test]
    fn the_capture_ends_when_the_field_loses_the_keyboard() {
        let _toggle = toggle_turn();
        let (mut window, applied) = recorded(&[]);
        let before = hook::hotkey();

        window.event(Event::Pressed(Id::HotkeySet));
        window.event(Event::FocusLost {
            id: Id::Hotkey,
            to: Some(Id::HotkeySet),
        });
        let to_the_button = window.capturing();
        window.event(Event::FocusLost {
            id: Id::Hotkey,
            to: None,
        });
        let away = window.capturing();
        window.event(Event::Pressed(Id::HotkeySet));
        window.event(Event::Selected(Id::Sections, 0));

        assert!(
            to_the_button,
            "the keyboard going to «Отмена» keeps the capture"
        );
        assert!(!away, "going anywhere else ends it");
        assert!(
            !window.capturing(),
            "and so does anything else done in the window"
        );
        assert!(applied.borrow().is_empty(), "nothing put in force");
        assert_eq!(hook::hotkey(), before, "the hotkey back");
    }

    /// «Выбрать окно программы»: the seconds counted on the button, then the program of the window
    /// in front is taken — added, already listed, or not picked, and the line under the button says
    /// which.
    #[test]
    fn the_pick_counts_the_seconds_and_then_takes_the_window_in_front() {
        let _strings = product_strings(Language::Ru);
        let (mut window, _) = recorded(&[]);
        window.section = Section::Exclusions;
        let count = |seconds: u32| {
            ru(settings::IDS_EXCLUSION_PICK_COUNT).replace("{0}", &seconds.to_string())
        };
        let said = [
            settings::IDS_EXCLUSION_ADDED,
            settings::IDS_EXCLUSION_ALREADY,
            settings::IDS_EXCLUSION_NOT_PICKED,
        ]
        .map(|id| ru(id).split("{0}").next().unwrap_or_default().to_owned());

        window.event(Event::Pressed(Id::Pick));
        let five = shown(&window).contains(&count(5));
        let first = window.timer();
        window.hurry(Duration::from_secs(1));
        window.event(Event::Timer);
        let four = shown(&window).contains(&count(4));
        window.hurry(Duration::from_secs(5));
        window.event(Event::Timer);
        let over = shown(&window);

        println!("first period {first:?}; then {:?}", window.timer());
        assert!(five, "the count begins at five seconds");
        assert!(
            first.is_some_and(|ms| ms <= 1_000),
            "and looks again within a second"
        );
        assert!(four, "a second later it says four");
        assert!(
            over.contains(&ru(settings::IDS_EXCLUSION_PICK)),
            "the button is back"
        );
        assert!(
            said.iter().any(|words| over.contains(words.as_str())),
            "and the line under it says what was found"
        );
        assert_eq!(window.timer(), None, "nothing ticks after it");
    }

    #[test]
    fn a_second_press_stops_the_pick() {
        let _strings = product_strings(Language::Ru);
        let (mut window, applied) = recorded(&[]);
        window.section = Section::Exclusions;

        window.event(Event::Pressed(Id::Pick));
        window.event(Event::Pressed(Id::Pick));

        assert_eq!(window.timer(), None, "the count is stopped");
        assert!(shown(&window).contains(&ru(settings::IDS_EXCLUSION_PICK)));
        assert!(applied.borrow().is_empty(), "and nothing is taken");
    }

    /// «Журнал сохранён» stands on the button for `JOURNAL_SAVED_MS`; a failure says so and needs no
    /// timer.
    #[test]
    fn a_saved_journal_says_so_for_two_seconds() {
        let _strings = product_strings(Language::Ru);
        let (mut window, _) = recorded(&[]);
        window.section = Section::Diagnostics;
        window.saving_the_journal_with(|| true);

        window.event(Event::Pressed(Id::SaveJournal));
        let saved = shown(&window).contains(&ru(settings::IDS_LOG_SAVED));
        let period = window.timer();
        window.hurry(Duration::from_millis(settings::JOURNAL_SAVED_MS.into()));
        window.event(Event::Timer);
        let after = shown(&window);

        window.saving_the_journal_with(|| false);
        window.event(Event::Pressed(Id::SaveJournal));
        let failed = shown(&window).contains(&ru(settings::IDS_LOG_SAVE_FAILED));

        assert!(saved, "the button says the journal was saved");
        assert!(
            period.is_some_and(|ms| ms <= settings::JOURNAL_SAVED_MS),
            "for two seconds"
        );
        assert!(
            !after.contains(&ru(settings::IDS_LOG_SAVED)),
            "and then it is gone"
        );
        assert!(
            after.contains(&ru(settings::IDS_LOG_SAVE)),
            "the button is back"
        );
        assert!(failed, "a failure says so");
        assert_eq!(window.timer(), None, "and needs no timer");
    }

    /// At rest nothing ticks (NFR-10); the badge «новое» by «Флаг раскладки в трее»; the picture in
    /// the panel.
    #[test]
    fn the_window_at_rest() {
        let _strings = product_strings(Language::Ru);
        let (window, _) = recorded(&[]);
        let described = window.describe();
        let words = format!("{described:?}");

        assert_eq!(window.timer(), None, "nothing ticks at rest");
        assert!(
            words.contains(&format!("badge: Some({:?})", ru(settings::IDS_NEW_BADGE))),
            "the badge «новое» stands by a toggle"
        );
        // The scene of its own (208.163, AUDIT-180 Н1), not the panda of «О программе», and the name
        // and the address under the sections (Н2).
        assert_eq!(
            described.art,
            Some(lang_switcher::ui::scene::Art::Settings),
            "and the scene of the settings is in the panel"
        );
        assert_eq!(
            described.brand.as_ref().map(|brand| brand.name.as_str()),
            Some("Panda Koder"),
            "and the name of the author under the sections"
        );
    }

    // ---------------------------------------------------------------------------------------
    // Решение 208.228 — «Одна клавиша | Две клавиши», the second key and the warning about Ctrl
    // ---------------------------------------------------------------------------------------

    /// `VK_PAUSE`, `VK_SCROLL`, `VK_RCONTROL`.
    const PAUSE: u16 = 0x13;
    const SCROLL: u16 = 0x91;
    const RCONTROL: u16 = 0xA3;

    /// **The segment puts the mode in force and back; the second key is kept** — the moments
    /// «Одна клавиша» and «Две клавиши, не задана» of the mock-up: the field says «Не задана» as a
    /// hint, the subtitle says what each key does, no capture is armed.
    #[test]
    fn the_segment_of_the_mode_puts_two_keys_in_force_and_back() {
        let _strings = product_strings(Language::Ru);
        let _toggle = toggle_turn();
        let (mut window, applied) = recorded(&[]);
        window.section = Section::Hotkey;

        let one = shown(&window);
        assert!(
            one.contains("HotkeyMode"),
            "the segment stands in the section"
        );
        assert!(!one.contains("SwitchKey"), "one key: no second field");
        assert!(one.contains(&ru(settings::IDS_SECTION_HOTKEY_SUB)));

        window.event(Event::Selected(Id::HotkeyMode, 1));
        let two = shown(&window);
        assert_eq!(
            applied
                .borrow()
                .last()
                .map(|config| config.switch_hotkey.enabled),
            Some(true),
            "«Две клавиши» is in force at once"
        );
        assert!(!window.capturing(), "and arms no capture");
        assert!(two.contains("SwitchKey"), "the second field is there");
        assert!(two.contains(&format!("hint: {:?}", ru(settings::IDS_SWITCH_KEY_NONE))));
        assert!(two.contains(&ru(settings::IDS_SECTION_HOTKEY_SUB_TWO)));
        assert!(two.contains(&ru(settings::IDS_HOTKEY_FIX_LABEL)));
        assert!(two.contains(&ru(settings::IDS_HOTKEY_SWITCH_LABEL)));
        // 208.234 (А): with two keys the line of the ways under the first field stands aside at
        // rest; with one key it is there, and under the second field its own line stays.
        let ways = ru(settings::IDS_HOTKEY_HINT);
        assert!(one.contains(&ways), "one key: the line of the ways");
        assert!(
            !two.contains(&ways),
            "two keys: no line of the ways at rest"
        );
        assert!(two.contains(&ru(settings::IDS_SWITCH_KEY_HINT)));
        window.event(Event::Pressed(Id::HotkeySet));
        assert!(
            shown(&window).contains(&ru(settings::IDS_CAPTURE_HINT)),
            "two keys: the capture of the first key keeps its line"
        );
        window.event(Event::KeyDown {
            id: Id::Hotkey,
            vk: ESCAPE,
        });

        window.config.switch_hotkey.key = "ScrollLock".to_owned();
        window.event(Event::Selected(Id::HotkeyMode, 0));
        let back = applied.borrow().last().cloned().expect("a change");
        assert!(!back.switch_hotkey.enabled, "«Одна клавиша»");
        assert_eq!(
            back.switch_hotkey.key, "ScrollLock",
            "the second key is kept"
        );
    }

    /// **«Состояние» names both keys on one line** — 208.234: «Клавиша: Pause · Переключение
    /// раскладки: ScrollLock»; with one key the line is the first key's alone.
    #[test]
    fn the_state_names_both_keys_on_one_line() {
        let _strings = product_strings(Language::Ru);
        let (mut window, _) = recorded(&[]);
        window.section = Section::Diagnostics;
        window.showing_program(lang_switcher::ui::windows::settings::Program::default());
        let first = ru(settings::IDS_STATUS_HOTKEY).replace("{0}", "Pause");
        let second = ru(settings::IDS_STATUS_SWITCH_KEY).replace("{0}", "ScrollLock");

        let one = shown(&window);
        assert!(
            one.contains(&format!("{first:?}")),
            "one key: the line alone"
        );

        window.config.switch_hotkey.enabled = true;
        window.config.switch_hotkey.key = "ScrollLock".to_owned();
        let two = shown(&window);
        assert!(
            two.contains(&format!("{:?}", format!("{first} · {second}"))),
            "two keys: one line, the second key after the first"
        );
    }

    /// **The capture of the second key**: both keys suspended, the key of the first refused with
    /// «уже исправляет», the next key taken into `[switch_hotkey]` — the moments «Захват»,
    /// «Конфликт», «Обе заданы».
    #[test]
    fn the_second_key_is_captured_and_the_first_ones_refused() {
        let _strings = product_strings(Language::Ru);
        let _toggle = toggle_turn();
        let (mut window, applied) = recorded(&[]);
        window.section = Section::Hotkey;
        window.config.switch_hotkey.enabled = true;
        let before = hook::hotkeys();

        window.event(Event::Pressed(Id::SwitchKeySet));
        assert!(window.capturing());
        assert_eq!(hook::hotkeys(), ((0, 0), (0, 0)), "both keys are suspended");

        window.event(Event::KeyDown {
            id: Id::SwitchKey,
            vk: PAUSE,
        });
        assert!(window.capturing(), "the refusal leaves the capture armed");
        assert!(shown(&window).contains(&ru(settings::IDS_CAPTURE_TAKEN_FIX)));

        window.event(Event::KeyDown {
            id: Id::SwitchKey,
            vk: SCROLL,
        });
        assert!(!window.capturing());
        assert_eq!(hook::hotkeys(), before, "the capture gave both back");
        let taken = applied
            .borrow()
            .last()
            .cloned()
            .expect("the key went in force");
        assert_eq!(taken.switch_binding(), Some((SCROLL, 0)));
        assert_eq!(
            taken.hotkey,
            settings::Hotkey::default(),
            "the first key untouched"
        );
        assert!(shown(&window).contains("ScrollLock"));
    }

    /// ⭐ **No single `Ctrl` with one key, and none for the fixing key** (208.231). In the mode of
    /// one key the capture refuses a lone `Ctrl` with the line of a modifier and asks no warning,
    /// and «Задать» of the second key — which is not on the screen — arms nothing; in the mode of two
    /// keys the capture of «Исправить набранное» does the same.
    #[test]
    fn a_lone_ctrl_is_refused_for_the_fixing_key_and_with_one_key() {
        let _strings = product_strings(Language::Ru);
        let _toggle = toggle_turn();

        for two in [false, true] {
            let (mut window, applied) = recorded(&[]);
            window.section = Section::Hotkey;
            window.config.switch_hotkey.enabled = two;

            window.event(Event::Pressed(Id::HotkeySet));
            window.event(Event::KeyDown {
                id: Id::Hotkey,
                vk: RCONTROL,
            });
            window.event(Event::KeyUp {
                id: Id::Hotkey,
                vk: RCONTROL,
            });
            let shown_now = shown(&window);
            assert!(window.capturing(), "two={two}: the capture waits on");
            assert!(
                shown_now.contains(&ru(settings::IDS_CAPTURE_MODIFIER)),
                "two={two}: the refusal of a modifier on its own, as before"
            );
            assert!(
                !shown_now.contains("CtrlWarnSet"),
                "two={two}: no warning for the fixing key"
            );
            assert!(applied.borrow().is_empty(), "two={two}: nothing set");

            if !two {
                window.event(Event::KeyDown {
                    id: Id::Hotkey,
                    vk: ESCAPE,
                });
                window.event(Event::Pressed(Id::SwitchKeySet));
                assert!(
                    !window.capturing(),
                    "one key: the second key has no capture"
                );
                window.event(Event::Pressed(Id::CtrlWarnSet));
                assert!(applied.borrow().is_empty(), "one key: nothing is set");
            }
        }
    }

    /// **A lone `Ctrl` asks first** (В-4): the warning with its two buttons; «Выбрать другую
    /// клавишу» arms the capture again and changes nothing, «Всё равно установить» sets the tap
    /// of the side that was tapped.
    #[test]
    fn a_lone_ctrl_shows_the_warning_and_the_person_chooses() {
        let _strings = product_strings(Language::Ru);
        let _toggle = toggle_turn();
        let (mut window, applied) = recorded(&[]);
        window.section = Section::Hotkey;
        window.config.switch_hotkey.enabled = true;

        let tap = |window: &mut Settings| {
            window.event(Event::Pressed(Id::SwitchKeySet));
            window.event(Event::KeyDown {
                id: Id::SwitchKey,
                vk: RCONTROL,
            });
            window.event(Event::KeyUp {
                id: Id::SwitchKey,
                vk: RCONTROL,
            });
        };

        tap(&mut window);
        let warned = shown(&window);
        assert!(
            !window.capturing(),
            "the capture ends — the hotkeys come back"
        );
        assert!(warned.contains(&ru(settings::IDS_CTRL_WARN_TITLE)));
        assert!(warned.contains(&ru(settings::IDS_CTRL_WARN_TEXT)));
        assert!(warned.contains("CtrlWarnSet") && warned.contains("CtrlWarnOther"));
        assert!(
            applied.borrow().is_empty(),
            "nothing is set before the choice"
        );

        window.event(Event::Pressed(Id::CtrlWarnOther));
        assert!(
            window.capturing(),
            "«Выбрать другую клавишу» — the capture again"
        );
        assert!(!shown(&window).contains("CtrlWarnSet"), "the warning went");
        assert!(applied.borrow().is_empty());
        window.event(Event::Pressed(Id::SwitchKeySet));

        tap(&mut window);
        window.event(Event::Pressed(Id::CtrlWarnSet));
        let set = applied
            .borrow()
            .last()
            .cloned()
            .expect("«Всё равно установить»");
        assert_eq!(set.switch_hotkey.key, "RightCtrl");
        assert_eq!(set.switch_hotkey.trigger, settings::TRIGGER_TAP);
        assert!(set.switch_hotkey.enabled);
        assert_eq!(set.switch_binding(), Some((RCONTROL, hook::SINGLE_TAP)));
        let after = shown(&window);
        assert!(!after.contains("CtrlWarnSet"), "the warning went");
        assert!(
            after.contains(&ru(settings::IDS_KEY_RIGHT_CTRL)),
            "«Правый Ctrl»"
        );
    }

    // ---------------------------------------------------------------------------------------
    // Решение 208.237 — Windows, the tap of `Ctrl+Alt`, `Pause`
    // ---------------------------------------------------------------------------------------

    /// `VK_LCONTROL`, `VK_LMENU`.
    const LCONTROL: u16 = 0xA2;
    const LMENU: u16 = 0xA4;

    /// ⭐ **The tap of `Ctrl+Alt` asks first, for either key** (208.237 п. 2, В-3 «как у одиночного
    /// Ctrl»): the capture ends, the warning with its title, its text and the two buttons stands under
    /// the field of the key captured — the segment and the other group step aside; «Выбрать другую
    /// клавишу» arms the same capture again, «Всё равно установить» sets the tap, and its text stays
    /// under the field as the grey note. The first key with one key, the second with two.
    #[test]
    fn a_tap_of_ctrl_and_alt_asks_first_for_either_key() {
        let _strings = product_strings(Language::Ru);
        let _toggle = toggle_turn();

        for (two, set_button, field) in [
            (false, Id::HotkeySet, Id::Hotkey),
            (true, Id::HotkeySet, Id::Hotkey),
            (true, Id::SwitchKeySet, Id::SwitchKey),
        ] {
            let (mut window, applied) = recorded(&[]);
            window.section = Section::Hotkey;
            window.config.switch_hotkey.enabled = two;
            let tap = |window: &mut Settings| {
                window.event(Event::Pressed(set_button));
                for (down, vk) in [
                    (true, LCONTROL),
                    (true, LMENU),
                    (false, LMENU),
                    (false, LCONTROL),
                ] {
                    window.event(if down {
                        Event::KeyDown { id: field, vk }
                    } else {
                        Event::KeyUp { id: field, vk }
                    });
                }
            };

            tap(&mut window);
            let warned = shown(&window);
            assert!(!window.capturing(), "{field:?}: the capture ends");
            assert!(
                warned.contains(&ru(settings::IDS_CTRLALT_WARN_TITLE)),
                "{field:?}"
            );
            assert!(
                warned.contains(&ru(settings::IDS_CTRLALT_WARN_TEXT)),
                "{field:?}"
            );
            assert!(warned.contains("CtrlWarnSet") && warned.contains("CtrlWarnOther"));
            assert!(
                warned.contains("Ctrl + Alt"),
                "{field:?}: the candidate in the field"
            );
            assert!(
                !warned.contains("HotkeyMode"),
                "{field:?}: the segment steps aside"
            );
            let other = if field == Id::Hotkey {
                "SwitchKeySet"
            } else {
                "HotkeySet"
            };
            assert!(
                !warned.contains(other),
                "{field:?}: the other group steps aside"
            );
            assert!(
                applied.borrow().is_empty(),
                "{field:?}: nothing before the choice"
            );

            window.event(Event::Pressed(Id::CtrlWarnOther));
            assert!(window.capturing(), "{field:?}: «Выбрать другую клавишу»");
            assert!(
                !shown(&window).contains("CtrlWarnSet"),
                "{field:?}: the warning went"
            );
            assert!(applied.borrow().is_empty());
            window.event(Event::Pressed(set_button));
            assert!(!window.capturing(), "{field:?}: the same capture was armed");

            tap(&mut window);
            window.event(Event::Pressed(Id::CtrlWarnSet));
            let set = applied
                .borrow()
                .last()
                .cloned()
                .expect("«Всё равно установить»");
            let after = shown(&window);
            assert!(
                !after.contains("CtrlWarnSet"),
                "{field:?}: the warning went"
            );
            assert!(after.contains("Ctrl + Alt"), "{field:?}: the key in force");
            assert!(
                after.contains(&ru(settings::IDS_CTRLALT_WARN_TEXT)),
                "{field:?}: the grey note of 208.235"
            );
            if field == Id::Hotkey {
                assert_eq!(set.hotkey, settings::Hotkey::ctrl_alt_tap());
                assert_eq!(set.switch_binding(), None);
            } else {
                assert_eq!(set.switch_binding(), Some(hook::CTRL_ALT_TAP));
                assert_eq!(set.hotkey, settings::Hotkey::default());
            }
        }
    }

    /// ⭐ **The grey note of a key Windows gives a language, and the line for a keyboard with no
    /// `Pause`** (208.237 пп. 1, 4): `Ctrl+Shift+1` set while Windows switches to a language with it —
    /// the note under the field; `Pause` with one key — the line under the line of the ways, which
    /// with two keys stands aside with it, and goes with another key.
    #[test]
    fn the_note_of_windows_and_the_line_for_no_pause() {
        let _strings = product_strings(Language::Ru);
        let (mut window, _) = recorded(&[]);
        window.section = Section::Hotkey;

        let no_pause = ru(settings::IDS_HOTKEY_NO_PAUSE);
        assert!(shown(&window).contains(&no_pause), "Pause with one key");
        window.config.switch_hotkey.enabled = true;
        assert!(
            !shown(&window).contains(&no_pause),
            "two keys: it stands aside"
        );
        window.config.switch_hotkey.enabled = false;
        window.config.hotkey = settings::Hotkey::from_binding(0x7B, 0).expect("F12");
        assert!(!shown(&window).contains(&no_pause), "another key");

        let ctrl_shift_1 = (0x31, hook::MOD_CTRL | hook::MOD_SHIFT);
        window.config.hotkey =
            settings::Hotkey::from_binding(ctrl_shift_1.0, ctrl_shift_1.1).expect("Ctrl+Shift+1");
        let windows = ru(settings::IDS_NOTE_WINDOWS_KEY);
        assert!(
            !shown(&window).contains(&windows),
            "Windows does not use it"
        );
        window.windows_keys = vec![ctrl_shift_1];
        assert!(shown(&window).contains(&windows), "the first key");

        window.config.hotkey = settings::Hotkey::default();
        window.config.switch_hotkey = settings::SwitchHotkey {
            enabled: true,
            ..settings::SwitchHotkey::default()
        }
        .with_key(settings::Hotkey::from_binding(ctrl_shift_1.0, ctrl_shift_1.1).expect("again"));
        assert!(shown(&window).contains(&windows), "the second key");
    }

    /// ⭐ **Решение 208.235** — the lists of the settings scroll: the list of the cycle and the list
    /// of «Исключения» show from the row the wheel, the keys or the thumb of the bar moved them to.
    /// Until this they showed from the first row whatever the bar said.
    #[test]
    fn the_lists_of_the_settings_keep_where_they_were_scrolled() {
        let mut config = Config::default();
        config.exclusions.processes = (0..20).map(|n| format!("game{n:02}.exe")).collect();
        let mut window =
            Settings::with_session(config, Language::Ru, Vec::new(), Box::new(|_| true));
        let first_of = |window: &Settings, list: &str| {
            let shown = shown(window);
            let at = shown
                .find(&format!("List {{ id: {list},"))
                .unwrap_or_else(|| panic!("no list {list}: {shown}"));
            let rest = &shown[at..];
            let first = rest.find("first: ").expect("the first row") + "first: ".len();
            rest[first..]
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .and_then(|number| number.parse::<usize>().ok())
                .expect("a number")
        };

        window.section = Section::Exclusions;
        assert_eq!(first_of(&window, "Exclusions"), 0);
        window.event(Event::Scrolled(Id::Exclusions, 7));
        assert_eq!(first_of(&window, "Exclusions"), 7, "«Исключения»");

        window.section = Section::Layouts;
        window.config.layouts.mode = lang_switcher::settings::LayoutMode::Cycle;
        assert_eq!(first_of(&window, "Cycle"), 0);
        window.event(Event::Scrolled(Id::Cycle, 2));
        assert_eq!(first_of(&window, "Cycle"), 2, "the list of the cycle");
    }

    /// ⭐ **Решение 208.235.** After «Всё равно установить» the text of the warning stays under the
    /// field, small and grey, with no title and no buttons — and when the settings open again; «Удалить»
    /// beside «Задать» takes the second key back to «Не задана», the mode kept, the note gone. With
    /// nothing set «Удалить» is unavailable, and so it is in a capture and while the warning waits.
    #[test]
    fn the_tap_keeps_a_grey_note_and_the_second_key_is_removed() {
        let _strings = product_strings(Language::Ru);
        let _toggle = toggle_turn();
        let (mut window, applied) = recorded(&[]);
        window.section = Section::Hotkey;
        window.config.switch_hotkey.enabled = true;
        let off = |window: &Settings| window.describe().disabled.contains(&Id::SwitchKeyRemove);
        assert!(
            shown(&window).contains("SwitchKeyRemove"),
            "«Удалить» is there"
        );
        assert!(off(&window), "nothing to remove");

        window.event(Event::Pressed(Id::SwitchKeySet));
        assert!(off(&window), "in a capture");
        window.event(Event::KeyDown {
            id: Id::SwitchKey,
            vk: RCONTROL,
        });
        window.event(Event::KeyUp {
            id: Id::SwitchKey,
            vk: RCONTROL,
        });
        assert!(off(&window), "while the warning waits");
        window.event(Event::Pressed(Id::CtrlWarnSet));

        let note = format!("Text(Small, {:?})", ru(settings::IDS_CTRL_WARN_TEXT));
        let after = shown(&window);
        assert!(
            after.contains(&note),
            "no grey note after the choice: {after}"
        );
        assert!(
            !after.contains(&ru(settings::IDS_CTRL_WARN_TITLE)),
            "the title went"
        );
        assert!(!after.contains("CtrlWarnSet"), "the buttons went");
        assert!(!off(&window), "a key to remove");

        // The settings open again on the file as it was written.
        let set = applied.borrow().last().cloned().expect("the tap set");
        let mut again = Settings::with_session(set, Language::Ru, Vec::new(), Box::new(|_| true));
        again.section = Section::Hotkey;
        assert!(
            shown(&again).contains(&note),
            "the note is gone on opening again"
        );

        let changes = applied.borrow().len();
        window.event(Event::Pressed(Id::SwitchKeyRemove));
        assert_eq!(
            applied.borrow().len(),
            changes + 1,
            "«Удалить» changed nothing"
        );
        let removed = applied
            .borrow()
            .last()
            .cloned()
            .expect("«Удалить» changed the file");
        assert!(removed.switch_hotkey.enabled, "the mode stays");
        assert_eq!(removed.switch_hotkey.key, "");
        assert!(!removed.two_keys());
        let after = shown(&window);
        assert!(!after.contains(&note), "the note stayed after «Удалить»");
        assert!(
            after.contains(&ru(settings::IDS_SWITCH_KEY_NONE)),
            "«Не задана»"
        );
        assert!(off(&window), "nothing left to remove");
    }
}

/// Presses the `index`-th part whose printed form begins with `part` that the layout of `hwnd` placed — the sections of the
/// window of the settings share one identifier, so they are told apart by their order.
#[cfg(feature = "testing")]
fn click_the_part(hwnd: HWND, part: &str, index: usize) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_PAINT,
    };

    // SAFETY: a message to a live window of this thread.
    unsafe { SendMessageW(hwnd, WM_PAINT, None, None) };
    let Some(probe) = lang_switcher::ui::host::probe(hwnd) else {
        return false;
    };
    let Some((_, _, rect)) = probe
        .items
        .iter()
        .filter(|(kind, _, _)| kind.starts_with(part))
        .nth(index)
    else {
        return false;
    };
    let (x, y) = (
        (rect.x + rect.w / 2.0) as i32,
        (rect.y + rect.h / 2.0) as i32,
    );
    let point = LPARAM(((y & 0xFFFF) << 16 | (x & 0xFFFF)) as isize);
    for message in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
        // SAFETY: a press to a live window of this thread.
        unsafe { SendMessageW(hwnd, message, Some(WPARAM(1)), Some(point)) };
    }
    true
}

/// **T-120-21 Б, C6 (а): «Подробности для автора» in the window of the settings opens the small
/// window of the details, owned by the window of the settings.** The press goes through the product's
/// own content, as a person's click does.
#[cfg(feature = "testing")]
#[test]
fn the_details_button_opens_their_window_over_the_settings() {
    use lang_switcher::ui::windows::settings as window_of_settings;
    use windows::Win32::UI::WindowsAndMessaging::{GW_OWNER, GetWindow};

    let window = TestWindow::new();
    let home = TestDir::new("settings-details");
    let _locale = locale_turn();
    let _toggle = toggle_turn();
    let _ui = attach_ui(&window, &home);

    window_of_settings::testing::hidden_while(|| {
        tray::dispatch_command(window.handle, tray::CMD_SETTINGS);
    });
    let opened = settings::open_window();
    // «Диагностика»: the last of the six sections (208.263: «Дополнительные клавиши» after «Горячие клавиши»).
    let section = opened.is_some_and(|hwnd| click_the_part(hwnd, "Section {", 5));
    let before = shell_windows_of_this_thread();
    let pressed = opened.is_some_and(|hwnd| {
        window_of_settings::testing::hidden_while(|| click_the_element(hwnd, "Details"))
    });
    let after = shell_windows_of_this_thread();
    let details: Vec<HWND> = after
        .iter()
        .filter(|hwnd| !before.contains(hwnd))
        .copied()
        .collect();
    // SAFETY: windows of this thread.
    let owner = details
        .first()
        .and_then(|hwnd| unsafe { GetWindow(*hwnd, GW_OWNER) }.ok());
    println!(
        "settings {opened:?}; section {section}, pressed {pressed}; new windows {details:?}, owner {owner:?}"
    );
    for hwnd in details.iter().chain(opened.iter()) {
        // SAFETY: windows of this thread; a gone one refuses.
        let _ = unsafe { DestroyWindow(*hwnd) };
    }

    assert!(opened.is_some(), "«Настройки…» opens the window");
    assert!(
        section && pressed,
        "«Диагностика» and its button are there to press"
    );
    assert_eq!(
        details.len(),
        1,
        "the press opens one window of the details"
    );
    assert_eq!(owner, opened, "owned by the window of the settings");
}

/// Whether the switch `id` the layout of `hwnd` placed is on; none — no such switch.
#[cfg(feature = "testing")]
fn switch_of(hwnd: HWND, id: &str) -> Option<bool> {
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_PAINT};

    // SAFETY: a message to a live window of this thread.
    unsafe { SendMessageW(hwnd, WM_PAINT, None, None) };
    let probe = lang_switcher::ui::host::probe(hwnd)?;
    // The row of the switch carries its identifier too: the track is the part `Toggle`.
    probe
        .items
        .iter()
        .find(|(part, item, _)| item.as_deref() == Some(id) && part.starts_with("Toggle"))
        .map(|(part, _, _)| part.contains("on: true"))
}

/// **Д6 (the stand of 21.11, Windows 10) — «Сообщать об обновлениях программы» is one setting in
/// both windows**, `[letters] release_window`: «Общие» of the settings hold «та же настройка, что
/// в „От автора“» (T-120-20, решение 208.119). The window of the settings wrote `[letters] feed`,
/// and on the stand «От автора» showed the switch off while «Общие» showed it on.
///
/// A file with the feed on and the window «Обновлено» off: both windows show the switch off. A
/// click in «Общие» is seen in «От автора» opened after it, a click there — in «Общие», still open;
/// the feed is never moved. And a change made in «Общие» after «От автора» wrote does not bring
/// back the copy the window of the settings took at its opening.
#[cfg(feature = "testing")]
#[test]
fn the_switch_of_updates_is_one_setting_in_the_settings_and_in_from_the_author() {
    use lang_switcher::letters;
    use lang_switcher::ui::windows::settings as window_of_settings;
    use windows::Win32::Foundation::HMODULE;

    let window = TestWindow::new();
    let home = TestDir::new("updates-switch");
    fs::write(
        home.config(),
        format!(
            "schema_version = {}\r\n\r\n[letters]\r\nfeed = true\r\nrelease_window = false\r\n",
            settings::CURRENT_SCHEMA_VERSION
        ),
    )
    .expect("the configuration file must be writable");
    let _locale = locale_turn();
    let _toggle = toggle_turn();
    let _ui = attach_ui(&window, &home);
    let in_force = || {
        let letters = letters::state_now();
        (letters.release_window, letters.feed)
    };
    let open_author =
        || letters::testing::open_author_hidden(window.handle, HMODULE::default(), "1.8.0");

    window_of_settings::testing::hidden_while(|| {
        tray::dispatch_command(window.handle, tray::CMD_SETTINGS);
    });
    let opened = settings::open_window();
    let author = open_author();
    let at_opening = (
        opened.and_then(|hwnd| switch_of(hwnd, "Updates")),
        author.and_then(|hwnd| switch_of(hwnd, "Switch")),
    );

    let in_settings = opened.is_some_and(|hwnd| click_the_element(hwnd, "Updates"));
    let after_settings = in_force();
    if let Some(hwnd) = author {
        // SAFETY: a window of this thread.
        let _ = unsafe { DestroyWindow(hwnd) };
    }
    let author = open_author();
    let author_sees = author.and_then(|hwnd| switch_of(hwnd, "Switch"));

    let in_author = author.is_some_and(|hwnd| click_the_element(hwnd, "Switch"));
    let after_author = in_force();
    let sound = opened.is_some_and(|hwnd| click_the_element(hwnd, "Sound"));
    let after_sound = in_force();
    let settings_sees = opened.and_then(|hwnd| switch_of(hwnd, "Updates"));
    println!(
        "settings {opened:?}, author {author:?}; at the opening {at_opening:?}; a click in «Общие» \
         {in_settings} → {after_settings:?}, «От автора» sees {author_sees:?}; a click there \
         {in_author} → {after_author:?}; «Звуковой отклик» {sound} → {after_sound:?}, «Общие» see \
         {settings_sees:?}"
    );
    for hwnd in author.iter().chain(opened.iter()) {
        // SAFETY: windows of this thread; a gone one refuses.
        let _ = unsafe { DestroyWindow(*hwnd) };
    }

    assert!(opened.is_some() && author.is_some(), "both windows open");
    assert_eq!(
        at_opening,
        (Some(false), Some(false)),
        "the window «Обновлено» off, the feed on: the switch is off in both windows"
    );
    assert!(
        in_settings && in_author && sound,
        "the switches are there to press"
    );
    assert_eq!(
        after_settings,
        (true, true),
        "the click in «Общие» turns on the window «Обновлено», and not the feed"
    );
    assert_eq!(author_sees, Some(true), "«От автора» sees it");
    assert_eq!(
        after_author,
        (false, true),
        "the click in «От автора» turns it off"
    );
    assert_eq!(
        after_sound,
        (false, true),
        "a change in «Общие» keeps what «От автора» wrote"
    );
    assert_eq!(settings_sees, Some(false), "and «Общие» see it");
}

/// **T-120-22 Б — the red before.** With the interface in German, «Общие» of the window of the
/// settings holds the button «Нашли ошибку в переводе?», and its press opens the wizard on the
/// page of the idea marked with the language: the two fields ask what it says now and how it should,
/// and one «Далее» on, the appeal begins with the mark and the code `de`. The press goes through the
/// product's own content and the wizard's own, as a person's clicks do.
#[cfg(feature = "testing")]
#[test]
fn the_translation_button_of_the_general_section_opens_the_wizard_marked_with_the_language() {
    use lang_switcher::letters;
    use lang_switcher::ui::host::probe;
    use lang_switcher::ui::windows::settings as window_of_settings;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_PAINT};

    // A hidden window draws no frame and lays nothing out until it is asked: one frame before
    // every reading, as `click_the_element` draws one before its press.
    let painted_probe = |hwnd: HWND| {
        // SAFETY: a message to a live window of this thread.
        unsafe { SendMessageW(hwnd, WM_PAINT, None, None) };
        probe(hwnd)
    };

    let window = TestWindow::new();
    let home = TestDir::new("settings-translation");
    fs::write(
        home.config(),
        "schema_version = 1\n\n[general]\nlanguage = \"de\"\n",
    )
    .expect("the configuration file must be writable");
    let _locale = product_strings(Language::De);
    let _toggle = toggle_turn();
    let _ui = attach_ui(&window, &home);

    window_of_settings::testing::hidden_while(|| {
        tray::dispatch_command(window.handle, tray::CMD_SETTINGS);
    });
    let opened = settings::open_window();
    let button = opened
        .and_then(painted_probe)
        .and_then(|probe| {
            probe
                .items
                .into_iter()
                .find(|(_, id, _)| id.as_deref() == Some("Translation"))
        })
        .map(|(part, _, _)| part);
    let pressed = opened.is_some_and(|hwnd| {
        letters::testing::hidden_while(|| click_the_element(hwnd, "Translation"))
    });
    let wizard = letters::wizard_window();
    let page: Vec<String> = wizard
        .and_then(painted_probe)
        .map(|probe| probe.items.into_iter().map(|(part, _, _)| part).collect())
        .unwrap_or_default();
    let moved = wizard
        .is_some_and(|hwnd| letters::testing::hidden_while(|| click_the_element(hwnd, "Next")));
    let appeal = wizard
        .and_then(painted_probe)
        .and_then(|probe| probe.fields.into_iter().find(|(id, _)| id == "Appeal"))
        .map(|(_, field)| {
            let mut buffer = [0u16; 4096];
            // SAFETY: a field of a live window of this thread, read into a buffer of this frame.
            let length = unsafe { GetWindowTextW(field, &mut buffer) };
            String::from_utf16_lossy(&buffer[..usize::try_from(length).unwrap_or(0)])
        });
    for hwnd in wizard.iter().chain(opened.iter()) {
        // SAFETY: windows of this thread; a gone one refuses.
        let _ = unsafe { DestroyWindow(*hwnd) };
    }
    let first_line = appeal
        .as_deref()
        .and_then(|text| text.lines().next())
        .map(str::to_owned);
    let de = |id| settings::text_in(Language::De, id);
    let label = |id| format!("{:?}", de(id));
    println!(
        "settings {opened:?}; button {button:?}, pressed {pressed}; wizard {wizard:?}, moved {moved}; first line {first_line:?}"
    );
    settings::set_ui_language(Language::Ru);

    assert!(opened.is_some(), "«Настройки…» opens the window");
    assert!(
        button.as_deref().is_some_and(|part| part.contains("Normal")
            && part.contains(&label(settings::IDS_TRANSLATION_REPORT))),
        "«Общие» in German holds the button «Нашли ошибку в переводе?»: {button:?}"
    );
    assert!(pressed && wizard.is_some(), "its press opens the wizard");
    // ⚠ Контроль: the labels of the idea and of the translation differ in German, or the checks
    // below prove nothing.
    assert_ne!(
        de(settings::IDS_WIZARD_IDEA_WHAT),
        de(settings::IDS_WIZARD_TRANSLATION_NOW)
    );
    for (id, shown) in [
        (settings::IDS_WIZARD_TRANSLATION_NOW, true),
        (settings::IDS_WIZARD_TRANSLATION_RIGHT, true),
        (settings::IDS_WIZARD_IDEA_WHAT, false),
        (settings::IDS_WIZARD_IDEA_HELPS, false),
    ] {
        assert_eq!(
            page.iter().any(|part| part.contains(&label(id))),
            shown,
            "the page the wizard opens on: {:?} {}",
            de(id),
            if shown { "is there" } else { "is not" }
        );
    }
    assert!(moved, "«Далее» of the page is there to press");
    assert_eq!(
        first_line,
        Some(de(settings::IDS_WIZARD_TRANSLATION_LINE).replace("{0}", "de")),
        "the appeal begins with the mark and the code of the language"
    );
}
