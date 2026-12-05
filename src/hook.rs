//! Installing and removing the LL hook, the callback, filtering out the program's own
//! injected input, the hook watchdog.
//!
//! Responsibility taken from the module table in section 6.2 of SPEC.
//!
//! Requirements this module covers: FR-01 (one `WH_KEYBOARD_LL` hook on the input thread),
//! FR-02 (the hotkey is recognised inside the callback, never through `RegisterHotKey`),
//! FR-03 (own input filtered by the signature in `dwExtraInfo`), FR-08 (auto-repeat of the
//! hotkey suppressed), FR-95 (the hotkey is suppressed whenever the program is active),
//! FR-96 (the emergency combination), FR-99 (the fail-safe callback), and the hook-removal
//! half of FR-97, FR-98 and FR-83, whose other half lives in [`crate::app`] and
//! [`crate::tray`]. NFR-01 to NFR-05 are properties of [`keyboard_hook_proc`] and are argued
//! where that function is defined.
//! Moved out to match the backlog (decision R-17): FR-05, FR-06 (decoding through
//! `ToUnicodeEx`) and FR-13 to module `buffer`, tasks T-03-2 and T-03-3; FR-80 (the hook
//! watchdog) to module `watchdog`, task T-06-2.
//! Implemented by backlog tasks: T-03-1 (done), T-03-2a (done).
//!
//! # The shape of the callback
//!
//! [`keyboard_hook_proc`] is the most dangerous function in the program, for a reason that
//! is not obvious: when it takes longer than `LowLevelHooksTimeout` (`HKCU\Control Panel\Desktop`;
//! since Windows 10 1709 no more than 1000 ms, no default named) the system removes the hook
//! **silently, without telling anybody** — FR-80. A slow callback does not produce a slow
//! program, it produces a quietly dead one. That is why NFR-01 to NFR-05 are absolute here
//! and why the body is built out of three layers that can be read separately:
//!
//! 1. **FR-96, first and unconditional.** Two integer comparisons, and only if they match, a
//!    modifier query. Nothing precedes it that could fail or loop.
//! 2. **The decision, guarded.** [`classify`] is a function of a [`Mode`], a [`HotkeyState`]
//!    and a [`KeyEvent`] and of nothing else: no Win32, no globals, no allocation, and
//!    therefore fully covered by `tests\hook.rs`. It is not *pure* — since task T-03-2 it
//!    hands the stroke to [`crate::buffer::record`] at the one point where the stroke is the
//!    user's text, and that call writes the buffer of the calling thread. It is pure of Win32,
//!    of allocation and of anything that can block, which is what NFR-01 to NFR-05 ask for. In
//!    a build that unwinds it runs inside `catch_unwind`, which is FR-99.
//! 3. **The effects**, which are exactly three: one `PostMessageW` when the hotkey has been
//!    recognised, one `PostMessageW` when a modifier has been released and the keyboard layout
//!    is worth re-reading (FR-21, task T-03-3c), and `CallNextHookEx` when the stroke is not
//!    suppressed. Never more than one of the two posts on the same stroke: a modifier is not
//!    the hotkey.
//!
//! # How a recognised hotkey press leaves this module — the interface T-03-2 attaches to
//!
//! The callback does **not** convert anything. It posts [`WM_APP_HOTKEY`] to the input
//! thread's own message-only window and returns; the conversion then runs in
//! [`handle_input_message`], on the input thread, outside the callback. Section 6.1 requires
//! exactly that — "Выполнение `SendInput` (вне callback хука)" — and NFR-01 makes it
//! unavoidable: the callback has a hundred microseconds and the buffer path (NFR-09) has
//! thirty milliseconds, three hundred times as much.
//!
//! `PostMessageW` is the right primitive and not merely a convenient one: it queues and
//! returns, it never blocks, and it never dispatches, so it cannot deadlock against a thread
//! that is holding something (NFR-04). The message carries no parameters — a keystroke must
//! never travel in a window message (SEC-01, SEC-07); everything the conversion needs is in
//! the buffer T-03-2 owns.
//!
//! # Synchronisation — section 6.3
//!
//! There is no mutex, no lock and no channel anywhere in this module; section 6.3 forbids
//! them on the hook path outright. What crosses a thread boundary crosses it as an atomic:
//! the hook handle, the notification targets, the hotkey code, the "active" flag, the
//! fail-safe flag and the counters. What does **not** cross a thread boundary — the down/up
//! state of FR-08 — is a thread-local `Cell`, because it is written and read by the input
//! thread and by no other, which is what section 6.3 says of it.
//!
//! # SEC-01, SEC-07
//!
//! No key code and no character leaves this module. The counters are counters, the messages
//! carry zeroes, and the panic payload of FR-99 is dropped unread. This is the one place in
//! the program where a keystroke is physically in a variable next to code that could format
//! a string, and nothing here formats anything.

use std::cell::Cell;
use std::ffi::c_void;
use std::marker::PhantomData;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::thread::Thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, VK_APPS, VK_CAPITAL, VK_CONTROL, VK_DELETE, VK_END, VK_ESCAPE,
    VK_F1, VK_F12, VK_HOME, VK_INSERT, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_NEXT,
    VK_NUMLOCK, VK_OEM_3, VK_PAUSE, VK_PRIOR, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SCROLL,
    VK_SHIFT, VK_SNAPSHOT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, PostMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};
use windows::core::{Error as WinError, Result as WinResult};

// ---------------------------------------------------------------------------------------
// Public constants
// ---------------------------------------------------------------------------------------

/// The magic signature FR-03 filters on — the one and only definition of it.
///
/// Task T-04-1 puts this value into `KEYBDINPUT.dwExtraInfo` of every `INPUT` it sends, and
/// [`classify`] compares it against `KBDLLHOOKSTRUCT.dwExtraInfo`. The two must never drift
/// apart, which is why there is one constant and not two.
///
/// ⚠ **`LLKHF_INJECTED` is not used, and must never be**, in this module or anywhere else.
/// FR-03 forbids it in as many words, and the reason is not stylistic: the flag is set on
/// *every* programmatically generated stroke, including the on-screen keyboard, accessibility
/// tools and the autofill of a password manager. Filtering on it would silently break other
/// people's software. A signature we choose ourselves is set by nobody but us.
///
/// The value is not random: the low half spells `LSW` and a generation number, so that a
/// stray `dwExtraInfo` from another program colliding with it is not merely improbable but
/// recognisable in a debugger. Anything a third party sets tends to be small — a window
/// handle, a device index, a zero — and this is none of those.
pub const INJECTED_SIGNATURE: usize = 0x4C53_575F_494E_4A01;

/// Virtual-key code of the hotkey used until the UI thread publishes the configured one.
///
/// `Pause`, from section 7 of SPEC (`[hotkey] key = "Pause"`) and FR-92. It is a *default*
/// and not the setting itself: [`install`] must not read a file (NFR-08), so the hook starts
/// on this value and [`set_hotkey`] replaces it as soon as the UI thread has the
/// configuration in hand. See [`install`] for why that split exists.
pub const DEFAULT_HOTKEY_VK: u16 = VK_PAUSE.0;

/// Virtual-key code of the emergency combination of FR-96 — `Ctrl+Alt+Shift+F12`.
pub const EMERGENCY_VK: u16 = VK_F12.0;

/// `Ctrl` in the modifier set of a hotkey — **вопрос 157, task T-93-1**. Either key: the left and
/// the right `Ctrl` are one modifier here, as they are for FR-96.
pub const MOD_CTRL: u16 = 0x0001;

/// `Alt` in the modifier set of a hotkey, either key — task T-93-1. `AltGr` is the right `Alt`
/// with a `Ctrl` the keyboard adds itself, so it reads as both.
pub const MOD_ALT: u16 = 0x0002;

/// `Shift` in the modifier set of a hotkey, either key — task T-93-1.
pub const MOD_SHIFT: u16 = 0x0004;

/// `Win`, either key — **held, never assigned**, task T-93-1.
///
/// No hotkey carries it: the capture refuses it (`settings::Refusal::Reserved`) and section 7 has
/// no name for it. It exists for the other side of the comparison — the set the user is
/// *holding* — so that a `Win` held over `Ctrl+F12` makes a set no hotkey can equal, which is the
/// «ни при зажатом `Win`» of вопрос 157.
pub const MOD_WIN: u16 = 0x0008;

/// The modifiers `[hotkey] modifiers` of section 7 can name, by the names it names them with, **in
/// the one order the program writes and shows them** — `Ctrl`, `Alt`, `Shift` (task T-93-1,
/// вопрос 157). A closed set: [`modifiers_from_names`] answers `None` for any other name.
pub const HOTKEY_MODIFIERS: [(&str, u16); 3] =
    [("Ctrl", MOD_CTRL), ("Alt", MOD_ALT), ("Shift", MOD_SHIFT)];

/// **The double press of `Shift` — the flag in the word of the hotkey**, task T-95-1, вопрос 159.
///
/// Not a modifier: the way the hotkey is pressed. It rides the high half of [`HOTKEY`] beside the
/// modifier set — bit 15, where the set uses bits 0…3 — so that one store publishes the key, the set
/// and the way together ([`set_hotkey`]), and no reader matches a new way against an old key: the
/// shape task T-93-1 gave the modifiers. With the flag up, [`Mode::hotkey_double_tap`] is `true`, the
/// key of the word is `VK_SHIFT` and is never compared as a key — the hotkey is two taps of it.
///
/// A capture of the settings window publishes [`set_hotkey`] over the whole word, so the flag goes
/// down with the key for as long as a capture is armed and comes back with it (посылка П9).
pub const DOUBLE_TAP: u16 = 0x8000;

/// **One tap of a `Ctrl` — the flag in the word of the second hotkey**, «Переключить раскладку»
/// (решение 208.228, В-4: «только второй клавишей, только через предупреждение»).
///
/// The way the key is pressed, as [`DOUBLE_TAP`] is: bit 14 of the high half of the second word.
/// With the flag up the key of the word is `VK_LCONTROL` or `VK_RCONTROL` — the side the capture saw
/// tapped — and it is never compared as a key: the hotkey is a `Ctrl` that goes down and comes up
/// within [`DOUBLE_TAP_MS`] with nothing else pressed in between (the rule of a tap of [`Taps`]).
/// The fixing hotkey never carries a lone `Ctrl`: the capture refuses it there (примечание к FR-94,
/// 208.4), and `settings::Hotkey::binding` has no name for it.
///
/// ⭐ **And the tap of `Ctrl+Alt` — решение 208.237 п. 2**, either hotkey: [`CTRL_ALT_TAP`], the left
/// `Alt` with [`MOD_CTRL`] beside the flag.
pub const SINGLE_TAP: u16 = 0x4000;

/// ⭐ **The tap of `Ctrl+Alt` — решение 208.237 п. 2** («Обеим»): the word either hotkey carries for
/// it — the left `Alt` as the key, `Ctrl` as its set, and the flag [`SINGLE_TAP`].
///
/// Both keys go down together and come up within [`DOUBLE_TAP_MS`] of the first press, in any order,
/// with no key and no mouse button in between (the rule of [`Taps`], see [`tap_stroke`]). **Only the
/// left `Alt` counts** and either real `Ctrl`: the right `Alt` is `AltGr` on ru, pl, de…, which the
/// keyboard sends as a false left `Ctrl` (scan code [`ALTGR_CTRL_SCAN`]) and the right `Alt` — so
/// `AltGr` never makes the tap, on every layout alike. The strokes are never suppressed: the programs
/// see `Ctrl` and `Alt` as ever, and the moment both are down the input thread sends the menu mask
/// ([`Outcome::mask_menu`]), so that the release of `Alt` takes no window into its menu.
pub const CTRL_ALT_TAP: (u16, u16) = (VK_LMENU.0, MOD_CTRL | SINGLE_TAP);

/// The scan code `KBDLLHOOKSTRUCT` reports for **the false left `Ctrl` of `AltGr`** — the keyboard
/// driver of a layout with `AltGr` sends it before the right `Alt` (О-2, `reports\O2-STAND.md`). Not a
/// real `Ctrl`: it never begins the tap of [`CTRL_ALT_TAP`].
pub const ALTGR_CTRL_SCAN: u16 = 0x21D;

/// Whether a key and its set are the tap of `Ctrl+Alt` — [`CTRL_ALT_TAP`].
pub const fn is_ctrl_alt_tap(vk: u16, set: u16) -> bool {
    vk == CTRL_ALT_TAP.0 && set == CTRL_ALT_TAP.1
}

/// Message the callback posts to the input thread's window **when the two keys of the tap of
/// `Ctrl+Alt` are down together** (решение 208.237 п. 2): send the menu mask now, while `Alt` is
/// still held — the release would otherwise reach the window as a lone `Alt` and open its menu
/// (T-93-3). `WM_APP + 35`, the next free number of the program-wide row.
///
/// SEC-05: any process at the same integrity level can post this too, and what it buys is a press
/// and a release of `0x07`, a key no layout and no application gives a meaning. It carries nothing.
pub const WM_APP_MENU_MASK: u32 = WM_APP + 35;

/// **The window of the double press of `Shift`, in milliseconds** — task T-95-1, вопрос 159.
///
/// ⚠ **The owner's decision 157.16, not a measurement.** The count of taps over a day of typing was
/// cancelled — «выбрать какое-то умеренное значение и если будут поступать жалобы от пользователей
/// программы, тогда уже его корректировать» — and four hundred is the middle between three hundred
/// and the five hundred of the double click of Windows (`GetDoubleClickTime` on the owner's machine).
/// Complaints of users move it, by a release: there is no field for it in the window or in the file
/// (157.16).
///
/// One number for the three limits of [`Taps`]: a tap is held no longer than this, the second tap
/// begins no later than this after the first began, and the capture of the settings window waits
/// this long for the second.
pub const DOUBLE_TAP_MS: u32 = 400;

/// Message the callback posts to the input thread's window when the hotkey of FR-02 has been
/// recognised. **This is the interface task T-03-2 attaches to.**
///
/// `WM_APP + 3`: `WM_APP + 1` is the wake-up of [`crate::app`] and `WM_APP + 2` is the tray
/// callback of [`crate::tray`].
///
/// SEC-05: any process at the same integrity level can post this too, and the program is
/// built so that this buys the sender nothing privileged — the message starts a conversion of
/// text the user has already typed, using data the sender cannot see or influence, and it
/// carries no parameters that are read.
pub const WM_APP_HOTKEY: u32 = WM_APP + 3;

/// Message the callback posts to the input thread's window when **the second hotkey** —
/// «Переключить раскладку», `[switch_hotkey]` (решение 208.228) — has been recognised.
///
/// `WM_APP + 34`, the next free number of the program-wide row: `+ 33` is
/// `tray::WM_APP_MENU_CHOSEN`.
///
/// SEC-05: any process at the same integrity level can post this too, and what it buys is one
/// switch of the layout of the window in front to the next one of the program's own cycle — what
/// the system's `Alt+Shift` gives anybody. It reads no text, no selection and no clipboard, and it
/// carries no parameters that are read. The input window alone answers it (`app::window_proc`).
pub const WM_APP_SWITCH_KEY: u32 = WM_APP + 34;

/// ⭐ Message the callback posts to the input thread's window when it has recognised **the third
/// hotkey, «Заменить знаки»** — FR-105, stage E124 ([`REPLACE_HOTKEY`]).
///
/// `WM_APP + 37`, the next free number of the program-wide row: `+ 36` is [`WM_APP_RESEND`].
///
/// SEC-05: any process at the same integrity level can post this too, and what it buys is the
/// replacement of a rule at the end of what the person typed, or in what they selected — the same
/// reach `WM_APP_HOTKEY` has always given, over the person's own text and nothing else. It carries
/// no parameters that are read. The input window alone answers it (`app::window_proc`).
pub const WM_APP_REPLACE_KEY: u32 = WM_APP + 37;

/// ⭐ Message the callback posts to the input thread's window when it has recognised **the fourth
/// hotkey, «Сменить регистр»** — FR-106, stage E127 ([`CASE_HOTKEY`]).
///
/// `WM_APP + 70`, the first of the row the plan of 2.0.0 gives stage E127 (+70…+79): the stages of
/// the release run side by side, and each takes its numbers from its own row.
///
/// SEC-05: any process at the same integrity level can post this too, and what it buys is a change
/// of the case of the word the person typed last, or of what they selected — the reach of
/// `WM_APP_REPLACE_KEY`, over the person's own text and nothing else. It carries no parameters that
/// are read. The input window alone answers it (`app::window_proc`).
pub const WM_APP_CASE_KEY: u32 = WM_APP + 70;

/// ⭐ Message the callback posts to the input thread's window when **a `Shift` held back from a
/// remote-desktop viewer has to reach it after all** — stage Э122, решение 208.253 (see
/// [`HotkeyState::kept_shift`]).
///
/// `WM_APP + 36`, the next free number of the program-wide row: `+ 35` is [`WM_APP_MENU_MASK`].
///
/// The callback cannot send it itself: section 6.1 puts `SendInput` outside the callback, and
/// `SendInput` calls this process's own hook back. The keys travel in [`HotkeyState::resend`] — a
/// thread-local of the input thread, which is the thread of the callback — and never in the
/// message (SEC-01, SEC-07).
///
/// SEC-05: any process at the same integrity level can post this too, and what it buys is the
/// keys the callback itself held back a moment before, once: the slot is taken whole, and an empty
/// slot sends nothing.
pub const WM_APP_RESEND: u32 = WM_APP + 36;

/// Message the callback posts to the UI thread's window when FR-99 has disarmed buffering,
/// so that the tray icon can show the "приостановлена" state FR-99 asks for.
///
/// # SEC-05 — the justification this constant lacked until task T-13-9
///
/// Its neighbour [`WM_APP_HOTKEY`] has carried one since it was written, and every other
/// private message of the program is built the same way: `watchdog::WM_APP_REHOOK`,
/// `switch::WM_APP_SWITCH`, `guard::WM_APP_PROBE` and `selection::WM_APP_SELECTION` all check
/// something the sender cannot write, so **a forged message finds nothing pending and does
/// nothing**. This one had no such check, and the audit of 2026-08-24 measured what that
/// bought a sender: one `PostMessage(WM_APP + 4)` at a window found by the class name
/// `LangSwitcher.Hidden`, or through `FindWindowEx(HWND_MESSAGE)`, suspended the program —
/// and, because the only way the tray offers to the "приостановлена" icon is
/// `Tray::toggle_state`, wrote `general.enabled = false` into `config.toml`, so the suspension
/// outlived the restart. There was no compensating road to close instead: the `WM_COMMAND`
/// path to that same toggle was deliberately removed with `TPM_RETURNCMD` — the SEC-05
/// section of [`crate::tray`] says so — which left this message the one forgeable way to a
/// configuration write in the whole program. The handler is compiled into Release as well,
/// where every line of FR-99 is `cfg`-ed away and a *legitimate* sender therefore cannot
/// exist at all.
///
/// What the message is now gated on is `FAIL_SAFE`, an atomic with exactly one writer in the
/// program — the `swap(true, …)` of `count_callback_panic`, reached only by the fourth
/// consecutive panic inside the hook callback. Nothing outside this process can set it and
/// nothing inside it sets it for any other reason, so the message says no more than "look at
/// your own flag", and a sender who has not made this program panic four times running finds
/// the flag down and buys one atomic load. The gate is the first thing the arm in
/// [`handle_input_message`] does. `with_tray` answering `None` off the UI thread is a second
/// line and never was a substitute for this one: it does not cover the `set_active(false)`
/// that follows it, which is what silently disarmed the hook when the forgery was posted at
/// the input thread's own window.
///
/// The message still carries no parameters, and none are read (SEC-01, SEC-07).
pub const WM_APP_FAIL_SAFE: u32 = WM_APP + 4;

/// Message that asks the **input** thread to read the machine's `CapsLock` into the typing
/// buffer — point 3 of task T-13-4, the resumption of FR-90.
///
/// `WM_APP + 15`, the next free number of the program-wide row: `+ 1` is the wake-up of
/// [`crate::app`], `+ 2` the tray callback, `+ 3` and `+ 4` are the two above, `+ 5`
/// `app::WM_APP_CONFIGURED`, `+ 6` and `+ 7` `watchdog::WM_APP_FLUSH` and
/// `watchdog::WM_APP_LAYOUT`, `+ 8` `switch::WM_APP_SWITCH`, `+ 9` `watchdog::WM_APP_REHOOK`,
/// `+ 10` and `+ 11` the two of `guard`, `+ 12` and `+ 13` the two of `selection`, `+ 14`
/// `settings::WM_APP_SYSTEM_THEME`.
///
/// # Why a message and not a call — decision R-20
///
/// FR-90 is resumed by the UI thread: the tray owns `general.enabled` and `app::window_proc`
/// re-publishes it through [`set_active`] after every message it sees. The reading this message
/// asks for is `GetKeyState`, which answers from the **calling thread's** input state and is
/// therefore worth nothing on the UI thread. So the resumption travels the way every other
/// cross-thread fact in this program travels: **the message carries no data at all**, and the
/// value is read where it means something, on the input thread, by the arm in
/// [`handle_input_message`].
///
/// # SEC-05
///
/// A process at the same integrity level can post this, and what it buys is one `GetKeyState`
/// on our input thread and a tracker set to what the keyboard's own light is showing. There is
/// nothing to forge: the message has no parameters, and its whole effect is to replace this
/// program's belief with the system's truth — the sender cannot choose the value, and a flood of
/// them writes the same correct bit over and over. On a thread with no typing buffer — the UI
/// and watcher windows, which share this procedure — it does nothing whatever, because the
/// probe is called inside `buffer::with`.
pub const WM_APP_SEED_CAPS: u32 = WM_APP + 15;

/// How many panics in a row FR-99 tolerates before buffering is disarmed.
///
/// FR-99 says "более трёх раз подряд" — strictly more than three — so the *fourth*
/// consecutive panic is the one that trips the fail-safe, and the first three are absorbed
/// with the program carrying on unchanged. The counter is reset by every callback that
/// returns normally: "подряд" is consecutive, not cumulative.
pub const MAX_CONSECUTIVE_PANICS: u32 = 3;

/// Exit code the process is terminated with by the emergency combination of FR-96.
///
/// Distinct from [`crate::app::EXIT_ALREADY_RUNNING`] and from `ExitCode::FAILURE`, so that
/// the acceptance run can tell "the user pressed the panic button" apart from every other way
/// this process can end.
pub const EXIT_EMERGENCY: u32 = 3;

// ---------------------------------------------------------------------------------------
// The pure decision — the part `tests\hook.rs` can reach
// ---------------------------------------------------------------------------------------

/// Which way a key is travelling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// `WM_KEYDOWN` or `WM_SYSKEYDOWN`.
    Down,
    /// `WM_KEYUP` or `WM_SYSKEYUP`.
    Up,
}

/// What the callback must do with a stroke.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Hand it to `CallNextHookEx`; the application under the cursor sees it.
    Pass,
    /// Return a non-zero result; the stroke stops here and reaches nobody.
    Suppress,
}

/// The stroke, as much of `KBDLLHOOKSTRUCT` as this program has any use for.
///
/// Deliberately not `KBDLLHOOKSTRUCT`: that type can only be produced by the system, and a
/// decision that could only be tested by pressing a key on a live machine would not be tested
/// at all.
///
/// The first three fields are what [`classify`] decides on. The last three are the physical
/// half of the stroke, which the decision never reads and [`crate::buffer::record`] records:
/// task T-03-2 had to publish them through a thread-local because `tests\hook.rs` was outside
/// its file scope, and task T-03-2a made them fields, which is what they should have been.
/// One value, one nesting of `KeyEvent`, one call — the invariant "one publication, one
/// stroke" is now a property of the type rather than of the order of two calls in the most
/// dangerous function of the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    /// `KBDLLHOOKSTRUCT.vkCode`, which the documentation confines to 1..=254.
    pub vk: u16,
    /// Derived from the message, [`edge_of`].
    pub edge: Edge,
    /// `KBDLLHOOKSTRUCT.dwExtraInfo` — the field FR-03 is about.
    pub extra_info: usize,
    /// `KBDLLHOOKSTRUCT.scanCode` — the physical key of FR-04, which is what the buffer
    /// stores and what the conversion of FR-22 is driven by.
    pub scan: u16,
    /// `KBDLLHOOKSTRUCT.flags` — carries `LLKHF_EXTENDED` (FR-05), which names the key rather
    /// than modifying it, and `LLKHF_ALTDOWN`, which corroborates the tracked `Alt` of FR-10.
    pub flags: u32,
    /// `KBDLLHOOKSTRUCT.time` — the timestamp FR-12 resolves asynchronous flush races against.
    pub time: u32,
}

/// Everything about the program's own state that the decision depends on.
///
/// Passed in rather than read from the statics inside [`classify`], so that the decision is a
/// function of its arguments and every combination of the three flags is reachable from a
/// test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    /// `general.enabled` of section 7 — the "активна" of FR-90 and FR-95.
    pub active: bool,
    /// FR-99 has disarmed buffering; everything is passed through untouched.
    pub fail_safe: bool,
    /// Virtual-key code of the hotkey of FR-02.
    pub hotkey_vk: u16,
    /// **The modifiers the hotkey carries — task T-93-1, вопрос 157**: a set of [`MOD_CTRL`],
    /// [`MOD_ALT`] and [`MOD_SHIFT`], zero for a bare key.
    ///
    /// Published together with [`Self::hotkey_vk`] as one word ([`set_hotkey`]), so the two are
    /// never read from two different publications.
    pub hotkey_modifiers: u16,
    /// **The hotkey is the double press of `Shift` — task T-95-1, вопрос 159**: two taps of
    /// `Shift` within [`DOUBLE_TAP_MS`] start what a press of the hotkey starts, and no key is
    /// compared with [`Self::hotkey_vk`] at all — `Pause` is then an ordinary key.
    ///
    /// The flag [`DOUBLE_TAP`] of the same word as the key and its modifiers, so the three are
    /// never read from two different publications either.
    pub hotkey_double_tap: bool,
    /// ⭐ **The hotkey is the tap of `Ctrl+Alt` — решение 208.237 п. 2** ([`CTRL_ALT_TAP`]): the flag
    /// [`SINGLE_TAP`] of the same word, and like the double press no key is compared with
    /// [`Self::hotkey_vk`] — `Alt` and `Ctrl` stay the programs'.
    pub hotkey_tap: bool,
    /// **The foreground process is one the user excluded — FR-84**, task T-52-3.
    ///
    /// `true` means the hotkey is not ours here: it is passed to the application untouched and
    /// no conversion is started. FR-95 says the hotkey disappears while the program is active,
    /// and FR-84 is the exception FR-95 itself points at — «предусмотрен список исключений».
    ///
    /// ⚠ **A published value, not a question asked here.** The verdict is computed by the
    /// watcher thread and published as one word; the **input thread's message loop** copies it
    /// into this module through [`set_hotkey_yields`], and [`current_mode`] reads it in the row
    /// of the three loads beside it. The callback therefore reaches into module `guard` for
    /// nothing at all, which is the contract section 6.3 gives that module and which
    /// `tests\guard.rs` pins by reading this file.
    pub hotkey_yields: bool,
    /// ⭐ **The window in front is a remote-desktop viewer — AnyDesk or RustDesk** (stage Э122,
    /// решение 208.253; [`crate::inject::is_remote_viewer`]). There the second tap of the double
    /// press of `Shift` is held back ([`HotkeyState::kept_shift`]).
    ///
    /// A published value like [`Self::hotkey_yields`]: the input thread reads the class of the
    /// window in front on every layout probe — a change of window or focus, and the release of
    /// every modifier, the first tap among them — and stores it through [`set_viewer_in_front`].
    pub viewer_in_front: bool,
    /// **The second hotkey, «Переключить раскладку»** — `[switch_hotkey]`, решение 208.228;
    /// [`SwitchKey::NONE`] in the mode of one key and while no second key is set.
    ///
    /// Published in the same word as the first ([`set_hotkeys`]), so the two keys are never read
    /// from two different publications either.
    pub switch: SwitchKey,
    /// ⭐ **The third hotkey, «Заменить знаки»** — `[replace_hotkey]`, FR-105, stage E124; the shape
    /// of [`Self::switch`] — a key, a combination, the double press of `Shift`, the tap of `Ctrl+Alt`,
    /// never a lone `Ctrl`. [`SwitchKey::NONE`] while its switch is off — the default, and then the
    /// decision is the decision of 1.9.0 to the letter (the guard of the stage, `tests\replace_key.rs`).
    ///
    /// A word of its own ([`REPLACE_HOTKEY`]) beside the word of the two: the settings never move a
    /// main key from one key to another in one publication — the capture refuses a key another holds.
    pub replace: SwitchKey,
    /// ⭐ **The fourth hotkey, «Сменить регистр»** — `[case_hotkey]`, FR-106, stage E127; the shape of
    /// [`Self::replace`]. [`SwitchKey::NONE`] while its switch is off — the default, and then the
    /// decision is the decision of the base of the stage to the letter (the guard of the stage,
    /// `tests\case_key.rs`). A word of its own ([`CASE_HOTKEY`]), as the third's.
    pub case: SwitchKey,
}

/// **The second hotkey as the callback compares it** — «Переключить раскладку», решение 208.228.
///
/// The second half of the word [`HOTKEY`]: the key, its modifiers, and the way it is pressed — a
/// press ([`Self::is_pressed`]), the double press of `Shift` ([`DOUBLE_TAP`]) or one tap of a `Ctrl`
/// ([`SINGLE_TAP`]). A key of zero is no key: `KBDLLHOOKSTRUCT::vkCode` is in 1..=254.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SwitchKey {
    /// The virtual-key code; zero — no second key.
    pub vk: u16,
    /// The modifiers held with it — [`MOD_CTRL`], [`MOD_ALT`], [`MOD_SHIFT`]; zero for a bare key.
    pub modifiers: u16,
    /// The double press of `Shift` ([`DOUBLE_TAP`]).
    pub double_tap: bool,
    /// One tap of the `Ctrl` of [`Self::vk`] ([`SINGLE_TAP`]).
    pub tap: bool,
}

impl SwitchKey {
    /// No second key.
    pub const NONE: Self = Self {
        vk: 0,
        modifiers: 0,
        double_tap: false,
        tap: false,
    };

    /// The second hotkey a half of the word means — the key and its set with the flags in it.
    pub const fn from_word(vk: u16, set: u16) -> Self {
        Self {
            vk,
            modifiers: set & !(DOUBLE_TAP | SINGLE_TAP),
            double_tap: set & DOUBLE_TAP != 0,
            tap: set & SINGLE_TAP != 0,
        }
    }

    /// Whether there is a second key at all.
    pub const fn is_set(self) -> bool {
        self.vk != 0
    }

    /// Whether the second key is a key that is pressed — compared by its code, suppressed, with a
    /// state of its own (FR-08) — and not a way of tapping a modifier.
    pub const fn is_pressed(self) -> bool {
        self.vk != 0 && !self.double_tap && !self.tap
    }
}

/// The down/up state of the hotkey — FR-08, and nothing else.
///
/// Section 6.3 and NFR-04: this is written and read by the input thread and by no other
/// thread, so it needs neither a mutex nor an atomic, and the task specification says so in
/// as many words. It lives in a thread-local [`Cell`] in [`decide_here`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HotkeyState {
    /// Whether the hotkey is held down right now, as far as this program has seen.
    pub hotkey_down: bool,
    /// **Whether the press this hold began with was given to the application** — FR-84, task
    /// T-52-3.
    ///
    /// Decided once, on the first press, and read by every event of the same hold: the
    /// auto-repeats and the release. It exists because [`Mode::hotkey_yields`] can *change*
    /// between the press and the release — the user alt-tabs, or the watcher's answer for the
    /// new foreground window arrives in the middle of the keystroke — and an application must
    /// see a whole keystroke or none of it. A suppressed press whose release was let through
    /// leaves it holding a key it never saw go down; a passed press whose release was swallowed
    /// leaves it holding one for ever.
    pub hotkey_passed: bool,
    /// **Whether the press this hold began with was not the hotkey at all** — task T-93-1,
    /// вопрос 157: the key of a combination pressed with another set of modifiers held (`F12`
    /// alone, `Ctrl+Shift+F12` or `Win+Ctrl+F12` while the hotkey is `Ctrl+F12`).
    ///
    /// Such a hold is an ordinary keystroke from its press to its release — passed on and
    /// recorded like any other key — and it is decided once, on the press, for the reason
    /// [`Self::hotkey_passed`] is: the modifiers move during a hold (a `Ctrl` let go before `F12`,
    /// a `Ctrl` pressed while `F12` repeats), and an application must see a whole keystroke or
    /// none of it.
    pub hotkey_ordinary: bool,
    /// **The `Shift` held right now — task T-95-1**: the code the callback saw go down
    /// (`VK_LSHIFT`, `VK_RSHIFT`, or the neutral `VK_SHIFT` another program may send), zero when
    /// none is. What tells the auto-repeat of a held `Shift` from a new press: the system repeats a
    /// key as a run of presses with no release between them.
    ///
    /// Kept only while the hotkey is the double press, like the two fields below it.
    pub shift_held: u16,
    /// The taps of the double press made so far — [`Taps`], task T-95-1.
    pub taps: Taps,
    /// **The count of mouse buttons pressed when the pair began** — `watchdog::mouse_flushes`,
    /// FR-13, task T-95-1. Read again on every release that may end a tap: a button pressed
    /// anywhere between the first press and the second release — `Shift` + a click, the selection
    /// of text by mouse — leaves the number moved and the pair unmade.
    pub taps_mouse: u32,
    /// **The second hotkey held down — FR-08 for «Переключить раскладку»** (решение 208.228): the
    /// three fields of the first key, [`Self::hotkey_down`], [`Self::hotkey_passed`] and
    /// [`Self::hotkey_ordinary`], for a second key that is pressed. Each key holds its own.
    pub switch_down: bool,
    /// The fate of the press the second key's hold began with — [`Self::hotkey_passed`].
    pub switch_passed: bool,
    /// The second key pressed with another set — [`Self::hotkey_ordinary`].
    pub switch_ordinary: bool,
    /// ⭐ **The third hotkey held down — FR-08 for «Заменить знаки»** (FR-105): the three fields of
    /// the first key for a third key that is pressed. Each key holds its own.
    pub replace_down: bool,
    /// The fate of the press the third key's hold began with — [`Self::hotkey_passed`].
    pub replace_passed: bool,
    /// The third key pressed with another set — [`Self::hotkey_ordinary`].
    pub replace_ordinary: bool,
    /// ⭐ **The fourth hotkey held down — FR-08 for «Сменить регистр»** (FR-106): the three fields of
    /// the first key for a fourth key that is pressed.
    pub case_down: bool,
    /// The fate of the press the fourth key's hold began with — [`Self::hotkey_passed`].
    pub case_passed: bool,
    /// The fourth key pressed with another set — [`Self::hotkey_ordinary`].
    pub case_ordinary: bool,
    /// **The `Ctrl` held right now — the tap of [`SINGLE_TAP`]**: the code the callback saw go down,
    /// zero when none is. Kept only while the second key is a tap of `Ctrl`.
    pub ctrl_held: u16,
    /// The tap of `Ctrl` under way — [`Taps`], one tap and no pair.
    pub ctrl_taps: Taps,
    /// The count of mouse buttons pressed when the tap of `Ctrl` began — as [`Self::taps_mouse`]:
    /// `Ctrl` and a click is no tap.
    pub ctrl_mouse: u32,
    /// ⭐ **The tap of `Ctrl+Alt` under way** (решение 208.237 п. 2, [`CTRL_ALT_TAP`]): the code of the
    /// real `Ctrl` of it that is down, zero when none is.
    pub chord_ctrl: u16,
    /// The left `Alt` of the tap of `Ctrl+Alt` is down.
    pub chord_alt: bool,
    /// Both keys of the tap have been down together — a `Ctrl` alone or an `Alt` alone is no tap.
    pub chord_both: bool,
    /// The tap of `Ctrl+Alt` under way — [`Taps`], timed from its first press.
    pub chord_taps: Taps,
    /// The count of mouse buttons pressed when the tap of `Ctrl+Alt` began — as [`Self::taps_mouse`].
    pub chord_mouse: u32,
    /// ⭐ **The `Shift` held back from a remote-desktop viewer** — stage Э122, решение 208.253.
    ///
    /// With Lang Switcher on both computers, the double press of `Shift` typed into an AnyDesk or a
    /// RustDesk window reached both copies, and both converted the word. So in a viewer
    /// ([`Mode::viewer_in_front`]) the press that may be the **second tap** of a pair is not passed
    /// on: the remote computer gets the first tap only. What then happens to the held press:
    ///
    /// * it **comes up** — the double press, or a hold that was no tap: the release is not passed
    ///   on either, and the remote computer has seen nothing of this `Shift`;
    /// * **another key goes down** under it — a capital letter: the key is held back too, and both
    ///   go to the input thread to be sent in their order, `Shift` first ([`Self::resend`]);
    /// * it **repeats** after it can no longer be a tap: the repeat is passed on — the system and
    ///   the viewer take it for the press itself, and the release passes after it.
    ///
    /// Every `Shift` the remote computer gets this way has its release (решение 208.253, п. 2).
    pub kept_shift: Option<HeldKey>,
    /// ⭐ **The strokes held back for the input thread to send** — [`WM_APP_RESEND`], stage Э122:
    /// the held `Shift` and the key under it, and **every stroke after them until the input thread
    /// has sent them** — so a release typed quickly does not overtake its own press. Taken whole
    /// by the input thread; `None` again once sent.
    pub resend: Option<Resend>,
}

/// ⭐ One stroke held back by the callback — its code, scan code, `LLKHF_` flags and edge, enough to
/// send it again as it was typed (stage Э122).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeldKey {
    /// `KBDLLHOOKSTRUCT.vkCode`.
    pub vk: u16,
    /// `KBDLLHOOKSTRUCT.scanCode` — the viewers drop a key without one (stage Э122).
    pub scan: u16,
    /// `KBDLLHOOKSTRUCT.flags` — `LLKHF_EXTENDED` is what the sending reads.
    pub flags: u32,
    /// A release, not a press.
    pub up: bool,
}

impl HeldKey {
    /// The stroke `key` is.
    pub fn of(key: KeyEvent) -> Self {
        Self {
            vk: key.vk,
            scan: key.scan,
            flags: key.flags,
            up: matches!(key.edge, Edge::Up),
        }
    }
}

/// ⭐ How many strokes may wait for the input thread — stage Э122. The thread answers in
/// microseconds; a queue this long would take a busy thread and a fast hand together. A stroke
/// with no room left is passed on as it comes.
pub const RESEND_MAX: usize = 16;

/// ⭐ The strokes the input thread sends for a `Shift` held back from a viewer, in their order —
/// stage Э122: the press of the `Shift`, the press of the key under it (unless the hook swallows that
/// key as a hotkey), and whatever came after them before they were sent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resend {
    strokes: [HeldKey; RESEND_MAX],
    count: usize,
}

impl Resend {
    /// The strokes, in order.
    pub fn strokes(&self) -> &[HeldKey] {
        &self.strokes[..self.count]
    }

    /// Appends `stroke`; `false` when there is no room.
    pub fn push(&mut self, stroke: HeldKey) -> bool {
        if self.count == RESEND_MAX {
            return false;
        }

        self.strokes[self.count] = stroke;
        self.count += 1;
        true
    }
}

/// **The double press of `Shift`, as a rule of times — task T-95-1, вопрос 159.**
///
/// One body for the two places that need it: the callback, which acts on a double press
/// ([`classify`]), and the capture of the settings window, which assigns one (task T-95-2) — so the
/// field takes exactly the pair the hook answers to.
///
/// The rule — §0 п. 2 of the TZ of stage Э95, the owner's 157.16 and 157.17:
///
/// * a **tap** is a `Shift` that goes down and comes up within [`DOUBLE_TAP_MS`], with nothing else
///   pressed in between — what «nothing else» is, the caller says: [`Self::interrupt`] for a key,
///   and the `clean` of [`Self::press`] and [`Self::release`] for what only it can see (`Ctrl`,
///   `Alt` or `Win` held at the press; a mouse button since the pair began);
/// * the **double press** is a second tap that begins within [`DOUBLE_TAP_MS`] of the beginning of
///   the first, and it is complete on the **release** of the second. The pair is then over: two
///   more taps are the next pair, which returns the word as a second `Pause` would.
///
/// The times are the times of the events — `KBDLLHOOKSTRUCT.time` in the hook, the time of the
/// window message in the capture — and a distance between two of them is taken **forwards only**:
/// an event stamped earlier than the one before it reads as far away and answers «no pair», the
/// safe answer. (The lesson of Э73 — an unsigned difference of two ticks is not «how long ago» — is
/// about a rule that must accept either order; this one must not.)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Taps {
    /// When the `Shift` that is down went down — while that press may still be a tap.
    pressed_at: Option<u32>,
    /// When the first tap of a pair began — while the second may still come.
    first_at: Option<u32>,
}

impl Taps {
    /// No press and no pair — `const`, so that the thread-local of the callback starts on it.
    pub const NONE: Self = Self {
        pressed_at: None,
        first_at: None,
    };

    /// A `Shift` went down — a new press, not the repeat of a held one. `clean`: nothing that
    /// breaks a tap is held at that moment (the hook asks for `Ctrl`, `Alt` and `Win` —
    /// `Alt+Shift` switches the layout and is no tap).
    pub fn press(&mut self, time: u32, clean: bool) {
        if !clean {
            *self = Self::NONE;
            return;
        }

        // The second tap has to begin within the window of the first; a press later than that
        // is no second tap, and it may be the first of the next pair.
        if self.first_at.is_some_and(|first| !within(first, time)) {
            self.first_at = None;
        }

        self.pressed_at = Some(time);
    }

    /// A `Shift` came up. `clean`: nothing that breaks the pair happened that only the caller can
    /// see. `true` when this release completes a double press — and the pair is then over.
    pub fn release(&mut self, time: u32, clean: bool) -> bool {
        let tap = self
            .pressed_at
            .take()
            .filter(|&pressed| clean && within(pressed, time));

        let Some(pressed) = tap else {
            // Not a tap — held too long, broken, or a release with no press of ours behind it —
            // and a pair has no room for anything but taps.
            self.first_at = None;
            return false;
        };

        if self.first_at.take().is_some() {
            return true;
        }

        self.first_at = Some(pressed);
        false
    }

    /// The key came up, and **one tap is the whole hotkey** — the tap of `Ctrl` of [`SINGLE_TAP`]
    /// (решение 208.228). `true` when this release ends a tap: the press was clean, nothing broke
    /// it, and it was held no longer than [`DOUBLE_TAP_MS`]. No pair is kept.
    pub fn single(&mut self, time: u32, clean: bool) -> bool {
        let tap = self
            .pressed_at
            .take()
            .is_some_and(|pressed| clean && within(pressed, time));

        self.first_at = None;
        tap
    }

    /// Something else was pressed: the press is no tap, and the pair is broken.
    pub fn interrupt(&mut self) {
        *self = Self::NONE;
    }

    /// Whether a `Shift` is down that may still be a tap.
    pub fn pressing(&self) -> bool {
        self.pressed_at.is_some()
    }

    /// Whether one tap is made and the second may still come.
    pub fn waiting(&self) -> bool {
        self.first_at.is_some()
    }

    /// Whether the `Shift` that is down may still be a tap at `time` — stage Э122: a held-back
    /// `Shift` that repeats after this is a hold, and is let go.
    pub fn may_still_tap(&self, time: u32) -> bool {
        self.pressed_at.is_some_and(|pressed| within(pressed, time))
    }
}

/// Whether `time` is within [`DOUBLE_TAP_MS`] of `start` — forwards only, see [`Taps`].
fn within(start: u32, time: u32) -> bool {
    time.wrapping_sub(start) <= DOUBLE_TAP_MS
}

/// The result of [`classify`]: what to do with the stroke, and whether a hotkey press has
/// just been recognised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// Suppress the stroke or pass it on.
    pub decision: Decision,
    /// A hotkey press has been recognised and the conversion has to be started — the
    /// `PostMessageW` of [`WM_APP_HOTKEY`]. False for auto-repeat (FR-08) and for the
    /// release.
    pub fire_hotkey: bool,
    /// A modifier key has just been released and the keyboard layout is worth re-reading —
    /// the `PostMessageW` of [`crate::watchdog::WM_APP_LAYOUT`], task T-03-3c. See
    /// [`is_layout_probe`] for which strokes these are and why.
    ///
    /// A flag on the way out rather than a call inside [`classify`], for the reason the whole
    /// of this type exists: the decision stays a function of its arguments, so `tests\hook.rs`
    /// can *measure* that each of the three layout switchers of FR-11 ends in one of these
    /// instead of taking it on trust. The `PostMessageW` itself is in
    /// [`keyboard_hook_proc`], next to the one [`fire_hotkey`](Self::fire_hotkey) drives.
    pub probe_layout: bool,
    /// **The second hotkey has been recognised** — the `PostMessageW` of [`WM_APP_SWITCH_KEY`]
    /// (решение 208.228): the layout is switched, nothing is converted. Never together with
    /// [`Self::fire_hotkey`]: one stroke is one key's.
    pub fire_switch: bool,
    /// ⭐ **The third hotkey has been recognised** — the `PostMessageW` of [`WM_APP_REPLACE_KEY`]
    /// (FR-105): the rule at the end of the typing, or in the selection, is replaced. Never together
    /// with the other two: one stroke is one key's.
    pub fire_replace: bool,
    /// ⭐ **The fourth hotkey has been recognised** — the `PostMessageW` of [`WM_APP_CASE_KEY`]
    /// (FR-106): the case of the last word, or of the selection, goes one step round the circle.
    /// Never together with the other three: one stroke is one key's.
    pub fire_case: bool,
    /// ⭐ **The two keys of the tap of `Ctrl+Alt` are down together** — the `PostMessageW` of
    /// [`WM_APP_MENU_MASK`] (решение 208.237 п. 2): the menu mask goes out while `Alt` is held, and its
    /// release is no lone `Alt` to the window in front.
    pub mask_menu: bool,
    /// ⭐ **Keys are held back for the input thread to send** — the `PostMessageW` of
    /// [`WM_APP_RESEND`] (stage Э122); the keys are in [`HotkeyState::resend`].
    pub resend: bool,
}

impl Outcome {
    /// "Not ours, hand it on."
    const PASS: Self = Self {
        decision: Decision::Pass,
        fire_hotkey: false,
        probe_layout: false,
        fire_switch: false,
        fire_replace: false,
        fire_case: false,
        mask_menu: false,
        resend: false,
    };
}

/// Virtual-key codes of the modifier keys whose **release** is worth a layout probe —
/// task T-03-3c.
///
/// Both the sided codes and the neutral ones, for the reason [`crate::buffer`] accepts both:
/// `WH_KEYBOARD_LL` reports the sided ones, which is what makes `AltGr` recognisable at all,
/// and a neutral code arriving from anywhere else is still the same physical key.
///
/// `CapsLock` is deliberately **not** here, although [`crate::buffer`] counts it a modifier. It
/// is a toggle rather than a held key, it appears in none of the combinations FR-11 names, and
/// every release of it would be a probe that can never find anything.
const LAYOUT_PROBE_MODIFIERS: [u16; 11] = [
    VK_SHIFT.0,
    VK_LSHIFT.0,
    VK_RSHIFT.0,
    VK_CONTROL.0,
    VK_LCONTROL.0,
    VK_RCONTROL.0,
    VK_MENU.0,
    VK_LMENU.0,
    VK_RMENU.0,
    VK_LWIN.0,
    VK_RWIN.0,
];

/// Whether this stroke is the moment to ask the input thread to re-read the keyboard layout —
/// **the probe that closes the open limit of FR-21**, task T-03-3c.
///
/// # The limit
///
/// FR-21 rebuilds the cache "по сообщениям `WM_INPUTLANGCHANGE` и `WM_DEVICECHANGE`", and
/// neither reaches this program — task T-03-2a measured that. Task T-03-3 replaced them with a
/// question asked at `EVENT_SYSTEM_FOREGROUND` and `EVENT_OBJECT_FOCUS`, and that mechanism
/// stays exactly as it is. What it cannot see is a user who switches layout **without leaving
/// the window they are typing in**: no foreground changes and no focus moves, so nothing asks,
/// and every stroke until the next window change is recorded under the previous `hkl` — which
/// is the value FR-26 then converts by.
///
/// # Why a modifier release, and why that is a measured claim and not an assumed one
///
/// The three layout switchers of Windows — `Alt+Shift`, `Ctrl+Shift` and `Win+Space` — differ
/// in composition, and four earlier mechanisms failed on properties only two of them had. The
/// one property all three do share is that **all three end with a modifier being released**,
/// and a release is an event this hook already sees. `tests\hook.rs` drives each of the three
/// through [`classify`] one event at a time and asserts it; nothing here rests on the claim
/// being plausible.
///
/// The **release** and not the press, because the system performs the switch after this
/// callback has returned: a probe fired on the press would read the layout that is on its way
/// out. Both releases of a two-modifier switcher fire one, which is deliberate — the later of
/// the two is the one with the best chance of finding the switch already complete, and the
/// earlier one costs a probe that answers "unchanged".
///
/// # What a false probe costs, and why there is no threshold guarding this
///
/// Releasing `Shift` after a capital letter is a modifier release too, so this answers `true`
/// for it. That is the whole design and not an oversight: the probe **asks**, it does not
/// rebuild. `app::layout_refresh_needed` compares the layout the foreground window is running
/// against the one the buffer is recording under and returns before anything is built when
/// they agree, so an ordinary capital letter costs one `PostMessageW` here and three cheap
/// Win32 reads on the input thread — never the sweep of FR-20.
///
/// ⚠ **FR-11: this flushes nothing.** It asks a question about the layout and that is all it
/// does; the buffer is not touched here, and the path this message ends on
/// (`app::refresh_layout_and_cache`) has no `reset` on it either.
fn is_layout_probe(key: KeyEvent) -> bool {
    matches!(key.edge, Edge::Up) && LAYOUT_PROBE_MODIFIERS.contains(&key.vk)
}

/// Whether this stroke is the release of the grave key while it is bound as a switcher — the one
/// switcher of FR-11 with no modifier to go up afterwards, stage Э113.
///
/// The release and not the press, for the reason [`is_layout_probe`] gives and because the stand
/// shows no switch on the press (208.21). The flag is the last test, so an ordinary key pays one
/// comparison of the edge and one of the code, and the flag itself is one thread-local read: no
/// Win32, nothing that can block (NFR-01 to NFR-05). A release of it with `Ctrl` held costs one
/// probe more than it needs, and only for those who bound the key.
fn is_bound_grave_release(key: KeyEvent) -> bool {
    matches!(key.edge, Edge::Up) && key.vk == VK_OEM_3.0 && crate::buffer::bare_grave_switches()
}

/// Turns the `wParam` of the callback into an [`Edge`].
///
/// `None` for anything else. `WH_KEYBOARD_LL` is documented to deliver only these four
/// messages; a fifth would mean the system is telling us something we do not understand, and
/// the only safe answer to that is to pass the stroke on untouched.
pub fn edge_of(message: u32) -> Option<Edge> {
    match message {
        WM_KEYDOWN | WM_SYSKEYDOWN => Some(Edge::Down),
        WM_KEYUP | WM_SYSKEYUP => Some(Edge::Up),
        _ => None,
    }
}

/// The half of FR-96 that does not need Win32: is this the key of the emergency combination,
/// going down?
///
/// Split from the modifier query on purpose. This is two integer comparisons and runs on
/// **every** stroke; the three `GetAsyncKeyState` calls run only when it has already said
/// yes, that is, when `F12` goes down. Asking the system for the modifiers first would put
/// three system calls on the path of every keystroke in the machine for no gain (NFR-01).
pub fn is_emergency_key(vk: u16, message: u32) -> bool {
    vk == EMERGENCY_VK && matches!(edge_of(message), Some(Edge::Down))
}

/// The whole decision, as a function of its four arguments and of nothing else.
///
/// One effect, and it is deliberate: at the point where the stroke has been established to be
/// the user's own text, the stroke is handed to [`crate::buffer::record`] — task T-03-2, and
/// see the comment at that line for why the point is exactly there. Everything else here is a
/// comparison. No Win32, no global, no allocation, nothing that can block (NFR-01 to NFR-05).
///
/// `held` answers which modifiers the user is holding — [`MOD_CTRL`], [`MOD_ALT`], [`MOD_SHIFT`]
/// and [`MOD_WIN`] — and is **asked at most once, and only for the first press of the hotkey's
/// own key when the hotkey is a combination** (task T-93-1, вопрос 157) **or for a new press of
/// `Shift` when the hotkey is its double press** (task T-95-1). An ordinary letter never asks it,
/// and neither does a bare hotkey: the system calls behind it are the callback's to make, on the
/// one stroke that can need them — the shape FR-96 already has.
///
/// `mouse` answers how many mouse buttons have been pressed so far — `watchdog::mouse_flushes`,
/// FR-13 — and is asked **only on the events of `Shift` while the hotkey is its double press**,
/// at most once each: when a pair begins, and on a release that may end a tap (task T-95-1).
///
/// The order of the tests is fixed by the requirements and is not free:
///
/// * FR-99 first, because a fail-safe program looks at nothing at all;
/// * then FR-03, because our own injected input must never be mistaken for the user's — and
///   it must still reach the application, so it is passed on, not suppressed;
/// * then FR-90/FR-95, because a suspended program suppresses nothing, not even the hotkey;
/// * then the hotkey itself, FR-02, FR-08 and FR-95.
///
/// FR-96 is not here: it is handled before this function is even called. See
/// [`keyboard_hook_proc`].
///
/// ⭐ Stage Э122: last of all, a `Shift` held back from a remote-desktop viewer is let go if this
/// stroke asks for it, and a stroke typed while held-back strokes wait for the input thread waits
/// behind them — [`hold_back`].
pub fn classify(
    mode: Mode,
    state: &mut HotkeyState,
    key: KeyEvent,
    held: impl FnOnce() -> u16,
    mouse: impl FnOnce() -> u32,
) -> Outcome {
    // Stage Э122: the buffer checks `Shift` against the system while this stroke is recorded — a
    // `Shift` held back from a viewer is held ([`with_held_back_shift`]).
    publish_held_back_shift(state);

    let outcome = classify_stroke(mode, state, key, held, mouse);

    hold_back(state, key, outcome)
}

/// ⭐ **A `Shift` held back from a viewer, and the strokes after it** — stage Э122, решение 208.253
/// ([`HotkeyState::kept_shift`]). Whatever the mode is now, so that no held press outlives its key:
///
/// * the **release of that `Shift`** is not passed on — the remote computer never got its press;
/// * **another key going down** under it is held back with it when it would have been passed on,
///   and both go to the input thread in their order, `Shift` first: a capital letter stays a
///   capital (решение 208.253, п. 3). A key swallowed anyway — a hotkey — sends the `Shift` alone;
/// * **while held-back strokes wait** for the input thread, every stroke that would have been
///   passed on waits behind them, so the order is the order typed: a release that came before the
///   thread answered does not reach the viewer ahead of its own press (no key left down there).
///
/// Our own strokes (FR-03) are none of this: they are the sending itself.
fn hold_back(state: &mut HotkeyState, key: KeyEvent, outcome: Outcome) -> Outcome {
    if key.extra_info == INJECTED_SIGNATURE {
        return outcome;
    }

    let held_back = Outcome {
        decision: Decision::Suppress,
        resend: true,
        ..outcome
    };
    let passes = matches!(outcome.decision, Decision::Pass);

    if let Some(kept) = state.kept_shift {
        match key.edge {
            Edge::Up if key.vk == kept.vk => {
                state.kept_shift = None;

                return Outcome {
                    decision: Decision::Suppress,
                    ..outcome
                };
            }
            Edge::Down if key.vk != kept.vk => {
                state.kept_shift = None;

                let queue = state.resend.get_or_insert_with(Resend::default);
                let shift = HeldKey { up: false, ..kept };

                if queue.push(shift) && (!passes || queue.push(HeldKey::of(key))) {
                    return held_back;
                }

                // No room: the key goes as it comes, and what waits is sent.
                return Outcome {
                    resend: true,
                    ..outcome
                };
            }
            _ => return outcome,
        }
    }

    match state.resend.as_mut() {
        Some(queue) if passes => {
            if queue.push(HeldKey::of(key)) {
                held_back
            } else {
                outcome
            }
        }
        _ => outcome,
    }
}

/// The decision of [`classify`] before a held-back `Shift` is looked at (stage Э122).
fn classify_stroke(
    mode: Mode,
    state: &mut HotkeyState,
    key: KeyEvent,
    held: impl FnOnce() -> u16,
    mouse: impl FnOnce() -> u32,
) -> Outcome {
    // FR-99. Buffering is disarmed and "весь ввод пропускается без обработки"; the hotkey is
    // not suppressed either, because a fail-safe program is not an active one and FR-95 only
    // speaks of the active case. The remembered down state is dropped so that a hotkey held
    // across the transition cannot come back as a stale "still down". Task T-52-3 drops the
    // remembered fate of the press with it, and for the same reason: both halves of the hold
    // describe a keystroke this program is no longer part of — and task T-93-1 the third half.
    if mode.fail_safe {
        *state = HotkeyState::default();
        return Outcome::PASS;
    }

    // FR-03. Our own stroke, recognised by the signature we put there ourselves and by
    // nothing else — never by `LLKHF_INJECTED`, which is set on the on-screen keyboard, on
    // accessibility tools and on the autofill of a password manager as well. It is passed on
    // untouched: it was sent *to* the application, and suppressing it would mean replacing
    // text with nothing. What it must not do is come back into the buffer, which is why the
    // return is here and not further down (T-03-2 buffers below this line).
    if key.extra_info == INJECTED_SIGNATURE {
        return Outcome::PASS;
    }

    // FR-90, the "приостановлена" state. FR-95 makes the hotkey disappear only "когда
    // программа активна"; a suspended program has to leave `Pause` working for whatever else
    // wants it.
    if !mode.active {
        *state = HotkeyState::default();
        return Outcome::PASS;
    }

    // ⭐ **Two hotkeys — решение 208.228.** The first, «Исправить набранное», and the second,
    // «Переключить раскладку» (`[switch_hotkey]`), are each one of three things: a key that is
    // pressed, the double press of `Shift` (task T-95-1, вопрос 159; one of the two at most) or —
    // the second only — one tap of a `Ctrl` (В-4). A key that is pressed is compared by its code
    // here; a double press or a tap is no key at all — every stroke is an ordinary one, passed on,
    // recorded, probed, and the taps are counted on the way ([`tap_stroke`]). A double press is
    // tested before the code on purpose: the word carries `VK_SHIFT`, and a neutral `VK_SHIFT` some
    // program sends must not be swallowed as a hotkey. One main key never serves both (the config
    // and the capture refuse it, §5 of the design), so a stroke is one key's at most.
    //
    // NFR-01: an ordinary letter pays two comparisons of its code and three flags — no call.
    //
    // ⭐ Решение 208.237 п. 2: the tap of `Ctrl+Alt` ([`CTRL_ALT_TAP`]) is a way of either key and no
    // key that is pressed — its word carries the left `Alt`, which is never swallowed.
    let fix_pressed = !mode.hotkey_double_tap && !mode.hotkey_tap && key.vk == mode.hotkey_vk;
    let switch_pressed = mode.switch.is_pressed() && key.vk == mode.switch.vk;
    // ⭐ FR-105, stage E124: the third key, «Заменить знаки», the same way — and never a stroke the
    // first two have already taken (the settings refuse one main key to two keys; this keeps a
    // stroke one key's even so). Off, it is `SwitchKey::NONE` and none of this compares anything.
    let replace_pressed =
        mode.replace.is_pressed() && key.vk == mode.replace.vk && !fix_pressed && !switch_pressed;
    // ⭐ FR-106, stage E127: the fourth key, «Сменить регистр», after the three — never a stroke one
    // of them has already taken. Off, it is `SwitchKey::NONE` and compares nothing.
    let case_pressed = mode.case.is_pressed()
        && key.vk == mode.case.vk
        && !fix_pressed
        && !switch_pressed
        && !replace_pressed;
    let counting = mode.hotkey_double_tap
        || mode.hotkey_tap
        || mode.switch.double_tap
        || mode.switch.tap
        || mode.replace.double_tap
        || mode.replace.tap
        || mode.case.double_tap
        || mode.case.tap;

    if !fix_pressed && !switch_pressed && !replace_pressed && !case_pressed {
        return if counting {
            tap_stroke(mode, state, key, held, mouse)
        } else {
            ordinary_stroke(key)
        };
    }

    // A key pressed in the middle of a pair of `Shift` or of a tap of `Ctrl` breaks it — the key of
    // the other hotkey as much as a letter: two taps «подряд» have nothing between them (159.20).
    if counting && key.edge == Edge::Down {
        state.taps.interrupt();
        state.ctrl_taps.interrupt();
        state.chord_taps.interrupt();
    }

    // Each key holds its own FR-08: the press, its fate, and whether it was the key's set.
    let (down, passed, ordinary, modifiers) = if fix_pressed {
        (
            &mut state.hotkey_down,
            &mut state.hotkey_passed,
            &mut state.hotkey_ordinary,
            mode.hotkey_modifiers,
        )
    } else if switch_pressed {
        (
            &mut state.switch_down,
            &mut state.switch_passed,
            &mut state.switch_ordinary,
            mode.switch.modifiers,
        )
    } else if replace_pressed {
        (
            &mut state.replace_down,
            &mut state.replace_passed,
            &mut state.replace_ordinary,
            mode.replace.modifiers,
        )
    } else {
        (
            &mut state.case_down,
            &mut state.case_passed,
            &mut state.case_ordinary,
            mode.case.modifiers,
        )
    };

    match key.edge {
        Edge::Down => {
            // FR-08. The program tracks its own down/up state and reacts to the first press
            // only: holding the key produces one conversion, not a stream of them. The system
            // sends auto-repeat as a run of `WM_KEYDOWN` with no `WM_KEYUP` between them, so
            // "first" is exactly "we did not already think it was down".
            let first_press = !*down;
            *down = true;

            // ---------------------------------------------------------------------------
            // ⭐ **A combination answers only to its own set — task T-93-1, вопрос 157.**
            //
            // `Ctrl+F12` is the hotkey when exactly `Ctrl` is held: not with nothing held, not
            // with `Ctrl+Shift`, not with a `Win`. Any other set makes the press an ordinary
            // stroke, passed on and recorded like any key that is not the hotkey — so the bare
            // `F12` stays with the programs, and FR-10 meets `Ctrl+Shift+F12` as the command it
            // is. The set is asked here, on the first press of the hotkey's own key, and nowhere
            // else: a letter never reaches this line, a repeat or a release follows the answer
            // the press got (see [`HotkeyState::hotkey_ordinary`]), and a bare hotkey (no set)
            // does not ask at all.
            //
            // ⚠ **A bare hotkey answers with any modifiers held** — 157.11, вариант А: `Shift`
            // held over `Pause` is position 22 of the matrix of §11.3 («результат без
            // искажений»), and step 3 of FR-40 exists for exactly that press. Exactness is the
            // combinations' rule.
            //
            // In an excluded process (FR-84, below) nothing is asked either: the key is the
            // application's whatever is held.
            // ---------------------------------------------------------------------------
            if first_press {
                *ordinary = !mode.hotkey_yields && modifiers != 0 && held() != modifiers;
            }

            if *ordinary {
                return ordinary_stroke(key);
            }

            // ---------------------------------------------------------------------------
            // ⭐ **FR-84, and it is the remedy FR-95 already promised — task T-52-3.**
            //
            // FR-95 says the hotkey disappears whenever the program is active, and then points
            // at the way out for an application that needs the key for itself: «предусмотрен
            // список исключений (FR-84)». It was not true of the code. This branch stands above
            // every use of the typing buffer, and the exclusion gate lived *below* it — in the
            // buffer — so an excluded game had `Pause` swallowed exactly as any other window
            // did, and got a refusal and the dull thud of FR-100 in place of the key.
            //
            // In an excluded process the key is not ours: it is passed on untouched and no
            // conversion is started, so nothing sounds and nothing is converted.
            //
            // ⚠ **Decided on the first press and remembered** — see [`HotkeyState::hotkey_passed`].
            // The verdict can move between the press and the release, and an application must
            // see a whole keystroke or none of it. The auto-repeats of FR-08 follow the same
            // remembered answer, which is what lets a held `Pause` go on pausing an excluded
            // console's output.
            // ---------------------------------------------------------------------------
            if first_press {
                *passed = mode.hotkey_yields;
            }

            if *passed {
                return Outcome::PASS;
            }

            Outcome {
                // FR-95: suppressed always, repeats included. The decision to suppress is
                // taken here, synchronously, and whether there is anything to convert is not
                // known until the buffer is consulted, long after this has returned.
                decision: Decision::Suppress,
                fire_hotkey: first_press && fix_pressed,
                // The hotkey of FR-02 is not a modifier and switches no layout — and the second
                // key's switch is its own message, not this probe (решение 208.228).
                probe_layout: false,
                fire_switch: first_press && switch_pressed,
                fire_replace: first_press && replace_pressed,
                fire_case: first_press && case_pressed,
                mask_menu: false,
                resend: false,
            }
        }

        Edge::Up => {
            // The fate of the press this release ends — FR-84, task T-52-3. A release that
            // arrives with no press behind it (the key went down before the program was
            // running, or while it was suspended) finds the flag false and is suppressed, which
            // is what this branch has always done. Task T-93-1 adds the third fate: a press that
            // was not the hotkey's set was an ordinary stroke, and so is its release.
            //
            // Решение 208.228: only this key's hold ends here — the other key, and a pair of
            // `Shift` or a tap of `Ctrl` under way, keep theirs.
            let (was_passed, was_ordinary) = (*passed, *ordinary);

            *down = false;
            *passed = false;
            *ordinary = false;

            if was_ordinary {
                return ordinary_stroke(key);
            }

            if was_passed {
                return Outcome::PASS;
            }

            Outcome {
                // FR-95 again, and not a detail: a suppressed press whose release was let
                // through leaves the application with a key it never saw go down.
                decision: Decision::Suppress,
                ..Outcome::PASS
            }
        }
    }
}

/// An ordinary stroke of an active program — passed on, recorded, and probed for a layout
/// switch. The one answer [`classify`] gives every key that is not the hotkey, and since task
/// T-93-1 the hotkey's own key pressed with another set of modifiers.
///
/// Task T-03-2 puts the stroke in the ring buffer here; T-03-1 ended at this point by the terms
/// of the task. The point is below the three early returns of [`classify`] because everything
/// above it is a reason *not* to buffer: FR-99 has disarmed the program, FR-03 has recognised our
/// own injected input, or FR-90 has suspended it. `record` applies the flush rules of FR-10
/// itself and returns a `Copy` value; it allocates nothing, takes no lock and calls nothing of
/// Win32 (NFR-01 to NFR-05).
fn ordinary_stroke(key: KeyEvent) -> Outcome {
    crate::buffer::record(key);

    // **FR-21, the limit task T-03-3 left open** — task T-03-3c. A modifier going up is the one
    // event all three layout switchers of FR-11 have in common, so this is where the program asks
    // whether the layout moved. It is a flag and not a call: the answer travels out with the
    // outcome and `keyboard_hook_proc` posts it, which keeps the decision free of Win32 (NFR-01,
    // NFR-05) and keeps the rule reachable from a test.
    //
    // Below the three early returns of `classify` on purpose. A fail-safe program (FR-99) asks
    // nothing, our own injected input (FR-03) switches no layout, and a suspended one (FR-90) has
    // no buffer to record under — all three answer `Outcome::PASS`, whose `probe_layout` is false.
    Outcome {
        probe_layout: is_layout_probe(key) || is_bound_grave_release(key),
        ..Outcome::PASS
    }
}

/// Whether `vk` is a `Shift` — either side, or the neutral code another program may send. The
/// double press counts them as one key (157.17: «левый и правый Shift — одна клавиша»).
fn is_shift(vk: u16) -> bool {
    vk == VK_LSHIFT.0 || vk == VK_RSHIFT.0 || vk == VK_SHIFT.0
}

/// One stroke while the hotkey is **the double press of `Shift`** — task T-95-1, вопрос 159.
///
/// Every stroke is an ordinary one ([`ordinary_stroke`]): **nothing is suppressed** — the programs
/// see both taps (FR-95 has nothing to say about a key that types nothing), the buffer records
/// `Shift` as the modifier it is (посылка П1: no flush, the session of the last row of FR-10 stays
/// open), and the release of `Shift` keeps its layout probe (FR-21). What this adds is the count of
/// taps, and on the release that completes a pair the outcome says «fire» beside «pass» (посылка
/// П5: the callback posts on `fire_hotkey` whatever the decision is).
///
/// # The rule of a tap — §0 п. 2 of the TZ of Э95
///
/// * a new press of `Shift` — not the auto-repeat of a held one ([`HotkeyState::shift_held`]) —
///   asks which modifiers are held: `Ctrl`, `Alt` or `Win` held make it no tap (`Alt+Shift`
///   switches the layout). Since task T-97-2 the product asks exactly those three
///   ([`held_command_modifiers`], four reads), not the whole set a combination asks (task T-93-1);
/// * the count of mouse buttons is read when a pair begins and again on a release that may end a
///   tap: `Shift` and a click select text, and a button pressed anywhere in the pair unmakes it;
/// * any other key pressed — the other `Shift` included — breaks the press and the pair: two taps
///   in a row («подряд», 159.20) have nothing between them. A release of another key breaks
///   nothing: a letter typed before the `Shift` may come up after it went down;
/// * the times are `KBDLLHOOKSTRUCT.time`, as everything in this module; the rule of times is
///   [`Taps`].
///
/// # NFR-01
///
/// A letter costs a comparison of three codes and a store of the empty [`Taps`] — no call, no
/// read; an event of `Shift` costs at most one question about the modifiers (on a new press — four
/// reads of the key state since task T-97-2) and one relaxed load of the mouse count. The press of
/// a hotkey that is pressed (`trigger = "press"`) does not come here at all.
///
/// # FR-84
///
/// In an excluded process the hotkey is the application's (task T-52-3), and so is a double press:
/// the pair is counted as anywhere, and it fires nothing.
///
/// # Two hotkeys — решение 208.228
///
/// The double press may be either key's — the first or the second, never both — and the second key
/// may instead be **one tap of a `Ctrl`** ([`SINGLE_TAP`], the side of [`SwitchKey::vk`]). The tap is
/// the same rule of times ([`Taps::single`]): the `Ctrl` goes down with nothing held — no `Shift`
/// (the field [`HotkeyState::shift_held`] says it, kept while a tap of `Ctrl` is counted), no `Alt`,
/// no `Win`, not the other `Ctrl` — comes up within [`DOUBLE_TAP_MS`], no key went down in between
/// and no mouse button was pressed. `AltGr` sends a `Ctrl` of its own before the right `Alt` goes
/// down, so it is no tap. The release that ends the tap fires: the layout switches, the stroke goes
/// on to the programs like any `Ctrl`.
///
/// While only a tap of `Ctrl` is counted, a press of `Shift` asks nothing — it is remembered as held
/// and breaks the tap; the four reads stay the double press's.
fn tap_stroke(
    mode: Mode,
    state: &mut HotkeyState,
    key: KeyEvent,
    held: impl FnOnce() -> u16,
    mouse: impl FnOnce() -> u32,
) -> Outcome {
    let pair = mode.hotkey_double_tap
        || mode.switch.double_tap
        || mode.replace.double_tap
        || mode.case.double_tap;
    // Решение 208.237 п. 2: a tap of the second key is a lone `Ctrl` or `Ctrl+Alt` — the word says
    // which ([`CTRL_ALT_TAP`] carries the left `Alt`).
    let switch_chord = mode.switch.tap && mode.switch.vk == CTRL_ALT_TAP.0;
    // FR-105: the third key's tap is `Ctrl+Alt` only — a lone `Ctrl` is the second key's (208.228).
    let replace_chord = mode.replace.tap && mode.replace.vk == CTRL_ALT_TAP.0;
    // FR-106: and the fourth key's, the same way.
    let case_chord = mode.case.tap && mode.case.vk == CTRL_ALT_TAP.0;
    let ctrl_tap = mode.switch.tap && !switch_chord;
    let tapped_ctrl = ctrl_tap && key.vk == mode.switch.vk;
    let chord = mode.hotkey_tap || switch_chord || replace_chord || case_chord;

    // One stroke may be asked about by two rules — the press of a `Ctrl` that may begin both its own
    // tap and the tap of `Ctrl+Alt` — so each question is asked at most once and the answer kept.
    let (mut held_source, mut held_memo) = (Some(held), None);
    let mut held = || *held_memo.get_or_insert_with(|| held_source.take().map_or(0, |f| f()));
    let (mut mouse_source, mut mouse_memo) = (Some(mouse), None);
    let mut mouse = || *mouse_memo.get_or_insert_with(|| mouse_source.take().map_or(0, |f| f()));

    // Stage Э122: the second tap of a pair, held back from a viewer — [`keep_shift`].
    let mut keep = false;

    let fire = match (is_shift(key.vk), key.edge) {
        (true, Edge::Down) => {
            state.ctrl_taps.interrupt();

            if pair {
                let repeat = state.shift_held == key.vk;

                shift_pressed(state, key, &mut held, &mut mouse);
                keep = keep_shift(mode, state, key, repeat);
            } else if state.shift_held != key.vk {
                state.shift_held = key.vk;
            }

            false
        }
        (true, Edge::Up) if pair => shift_released(state, key, &mut mouse),
        (true, Edge::Up) => {
            if state.shift_held == key.vk {
                state.shift_held = 0;
            }

            false
        }
        (false, Edge::Down) if tapped_ctrl => {
            state.taps.interrupt();
            ctrl_pressed(state, key, &mut held, &mut mouse);
            false
        }
        (false, Edge::Up) if tapped_ctrl => ctrl_released(state, key, &mut mouse),
        (false, Edge::Down) => {
            state.taps.interrupt();
            state.ctrl_taps.interrupt();
            false
        }
        (false, Edge::Up) => false,
    };

    // The tap of `Ctrl+Alt` beside the rules above — its `Ctrl` may be the `Ctrl` of a lone tap too.
    let (chord_fire, mask) = if chord {
        chord_stroke(state, key, &mut held, &mut mouse)
    } else {
        (false, false)
    };

    // The pair of `Shift` is the key that has it; a tap of `Ctrl` is the second key's alone; the tap
    // of `Ctrl+Alt` is the key whose word carries it.
    let (fix, switch, replace, case) = match fire {
        false => (false, false, false, false),
        true if tapped_ctrl => (false, true, false, false),
        true => (
            mode.hotkey_double_tap,
            mode.switch.double_tap,
            mode.replace.double_tap,
            mode.case.double_tap,
        ),
    };
    let (fix, switch, replace, case) = (
        fix || (chord_fire && mode.hotkey_tap),
        switch || (chord_fire && switch_chord),
        replace || (chord_fire && replace_chord),
        case || (chord_fire && case_chord),
    );

    Outcome {
        decision: if keep {
            Decision::Suppress
        } else {
            Decision::Pass
        },
        fire_hotkey: fix && !mode.hotkey_yields,
        fire_switch: switch && !mode.hotkey_yields,
        fire_replace: replace && !mode.hotkey_yields,
        fire_case: case && !mode.hotkey_yields,
        mask_menu: mask && !mode.hotkey_yields,
        ..ordinary_stroke(key)
    }
}

/// ⭐ **Whether this press of `Shift` is held back from a viewer** — stage Э122, решение 208.253
/// ([`HotkeyState::kept_shift`]); called after [`shift_pressed`] has counted it.
///
/// * a **new press that may be the second tap** of a pair — one tap made, this one within its
///   window and clean — in a viewer, in a process that is not excluded (FR-84): held back;
/// * the **repeat** of the held-back press: held back while it may still be a tap, and let go after
///   — passed on, the press the remote computer gets;
/// * anything else — the first tap, a press outside a viewer — is passed on as before (п. 4).
///
/// The recording of the press is [`tap_stroke`]'s as ever: the buffer sees `Shift` held.
fn keep_shift(mode: Mode, state: &mut HotkeyState, key: KeyEvent, repeat: bool) -> bool {
    match state.kept_shift {
        Some(kept) if kept.vk == key.vk => {
            if state.taps.may_still_tap(key.time) {
                return true;
            }

            state.kept_shift = None;
            false
        }
        // The other `Shift` under the held one — [`hold_back`] sends both.
        Some(_) => false,
        None => {
            let second = !repeat
                && mode.viewer_in_front
                && !mode.hotkey_yields
                && state.taps.pressing()
                && state.taps.waiting();

            if second {
                state.kept_shift = Some(HeldKey::of(key));
            }

            second
        }
    }
}

/// Whether a stroke is a **real** `Ctrl` — either side, and not the false left `Ctrl` `AltGr` sends
/// ([`ALTGR_CTRL_SCAN`]): what the tap of `Ctrl+Alt` counts (решение 208.237 п. 2).
fn is_real_ctrl(key: KeyEvent) -> bool {
    (key.vk == VK_LCONTROL.0 || key.vk == VK_RCONTROL.0) && key.scan != ALTGR_CTRL_SCAN
}

/// ⭐ **One stroke for the tap of `Ctrl+Alt`** — решение 208.237 п. 2, [`CTRL_ALT_TAP`]. `(fire, mask)`:
/// the release that ends the tap, and the press that puts the second key down beside the first.
///
/// * the **first press** — a real `Ctrl` ([`is_real_ctrl`]) or the left `Alt` — begins the tap when
///   nothing is held: no `Shift` (from the strokes, [`HotkeyState::shift_held`]), no `Ctrl`, `Alt` or
///   `Win` (asked once); the count of mouse buttons is taken;
/// * the **second press** — the other of the two — makes the tap whole, and asks for the menu mask:
///   the user still holds `Alt`;
/// * **any other key** going down breaks it: the right `Alt`, the false `Ctrl` of `AltGr`, a second
///   `Ctrl`, a `Shift`, a `Win`, a letter. So `AltGr` never makes the tap, on any layout;
/// * the **release of the last** of the two ends it: whole, within [`DOUBLE_TAP_MS`] of the first press
///   ([`Taps::single`]), and no mouse button pressed since — `fire`.
///
/// The auto-repeat of a key already down is no new press. The strokes are passed on and recorded by
/// [`tap_stroke`] as ever — nothing is suppressed.
fn chord_stroke(
    state: &mut HotkeyState,
    key: KeyEvent,
    held: impl FnOnce() -> u16,
    mut mouse: impl FnMut() -> u32,
) -> (bool, bool) {
    let ctrl = is_real_ctrl(key);
    let alt = key.vk == VK_LMENU.0;

    match key.edge {
        Edge::Down if (ctrl && state.chord_ctrl == key.vk) || (alt && state.chord_alt) => {
            // The auto-repeat of a key of the tap already down.
            (false, false)
        }
        Edge::Down if (ctrl && state.chord_ctrl == 0) || alt => {
            let first = state.chord_ctrl == 0 && !state.chord_alt;

            if ctrl {
                state.chord_ctrl = key.vk;
            } else {
                state.chord_alt = true;
            }

            if first {
                let clean = state.shift_held == 0
                    && held() & (MOD_CTRL | MOD_ALT | MOD_SHIFT | MOD_WIN) == 0;

                state.chord_both = false;
                state.chord_taps.press(key.time, clean);

                if state.chord_taps.pressing() {
                    state.chord_mouse = mouse();
                }

                return (false, false);
            }

            // The other key of the two, beside the first.
            let whole = state.chord_taps.pressing() && state.chord_ctrl != 0 && state.chord_alt;

            state.chord_both |= whole;
            (false, whole)
        }
        Edge::Down => {
            // Anything else — the second `Ctrl` among them.
            state.chord_taps.interrupt();
            (false, false)
        }
        Edge::Up if (ctrl && state.chord_ctrl == key.vk) || (alt && state.chord_alt) => {
            if ctrl {
                state.chord_ctrl = 0;
            } else {
                state.chord_alt = false;
            }

            if state.chord_ctrl != 0 || state.chord_alt {
                // One of the two is still down.
                return (false, false);
            }

            let both = std::mem::take(&mut state.chord_both);
            // The mouse is read only for a release that can end a tap.
            let clean = both && state.chord_taps.pressing() && mouse() == state.chord_mouse;

            (state.chord_taps.single(key.time, clean), false)
        }
        Edge::Up => (false, false),
    }
}

/// A press of the `Ctrl` of a tap — see [`tap_stroke`]. The modifiers are asked once, on a new
/// press: the system updates the key state after the callback, so the `Ctrl` itself is not in the
/// answer unless the other one is held.
fn ctrl_pressed(
    state: &mut HotkeyState,
    key: KeyEvent,
    held: impl FnOnce() -> u16,
    mouse: impl FnOnce() -> u32,
) {
    if state.ctrl_held == key.vk {
        // The auto-repeat of the `Ctrl` already down: no new press.
        return;
    }

    state.ctrl_held = key.vk;

    let clean = state.shift_held == 0 && held() & (MOD_CTRL | MOD_ALT | MOD_SHIFT | MOD_WIN) == 0;

    state.ctrl_taps.press(key.time, clean);

    if state.ctrl_taps.pressing() {
        state.ctrl_mouse = mouse();
    }
}

/// A release of the `Ctrl` of a tap — `true` when it ends a tap (see [`tap_stroke`]).
fn ctrl_released(state: &mut HotkeyState, key: KeyEvent, mouse: impl FnOnce() -> u32) -> bool {
    if state.ctrl_held == key.vk {
        state.ctrl_held = 0;
    }

    // The mouse is read only for a release that can end a tap.
    let clean = state.ctrl_taps.pressing() && mouse() == state.ctrl_mouse;

    state.ctrl_taps.single(key.time, clean)
}

/// A press of `Shift` while the hotkey is the double press — see [`tap_stroke`].
fn shift_pressed(
    state: &mut HotkeyState,
    key: KeyEvent,
    held: impl FnOnce() -> u16,
    mouse: impl FnOnce() -> u32,
) {
    if state.shift_held == key.vk {
        // The auto-repeat of the `Shift` already down: no new press.
        return;
    }

    if state.shift_held != 0 {
        // The other `Shift` while one is down: another key pressed in the middle of a tap.
        state.shift_held = key.vk;
        state.taps.interrupt();
        return;
    }

    state.shift_held = key.vk;

    let clean = held() & (MOD_CTRL | MOD_ALT | MOD_WIN) == 0;

    state.taps.press(key.time, clean);

    // A press that may be a tap with no tap before it begins a pair: the mouse count of the pair
    // is taken here, and every release of the pair compares with it.
    if state.taps.pressing() && !state.taps.waiting() {
        state.taps_mouse = mouse();
    }
}

/// A release of `Shift` while the hotkey is the double press — `true` when it completes the pair.
fn shift_released(state: &mut HotkeyState, key: KeyEvent, mouse: impl FnOnce() -> u32) -> bool {
    if state.shift_held == key.vk {
        state.shift_held = 0;
    }

    // The mouse is read only for a release that can end a tap.
    let clean = state.taps.pressing() && mouse() == state.taps_mouse;

    state.taps.release(key.time, clean)
}

// ---------------------------------------------------------------------------------------
// Names of virtual keys — section 7, `[hotkey] key`
// ---------------------------------------------------------------------------------------

/// The named keys [`vk_from_name`] understands, beyond the function keys and the single
/// characters.
///
/// Matched case-insensitively. Several spellings map to one code on purpose: a configuration
/// file is written by hand, and `Break`, `PgUp` and `Esc` are what people write.
const NAMED_KEYS: &[(&str, u16)] = &[
    ("Pause", VK_PAUSE.0),
    ("Break", VK_PAUSE.0),
    ("Escape", VK_ESCAPE.0),
    ("Esc", VK_ESCAPE.0),
    ("Insert", VK_INSERT.0),
    ("Ins", VK_INSERT.0),
    ("Delete", VK_DELETE.0),
    ("Del", VK_DELETE.0),
    ("Home", VK_HOME.0),
    ("End", VK_END.0),
    ("PageUp", VK_PRIOR.0),
    ("PgUp", VK_PRIOR.0),
    ("Prior", VK_PRIOR.0),
    ("PageDown", VK_NEXT.0),
    ("PgDn", VK_NEXT.0),
    ("Next", VK_NEXT.0),
    ("ScrollLock", VK_SCROLL.0),
    ("Scroll", VK_SCROLL.0),
    ("NumLock", VK_NUMLOCK.0),
    ("CapsLock", VK_CAPITAL.0),
    ("PrintScreen", VK_SNAPSHOT.0),
    ("Snapshot", VK_SNAPSHOT.0),
    ("Apps", VK_APPS.0),
];

/// Highest function key Windows has a virtual-key code for.
const HIGHEST_FUNCTION_KEY: u8 = 24;

/// Turns the `[hotkey] key` of section 7 into a virtual-key code.
///
/// `None` for a name this program does not know, which the caller is expected to read as
/// "keep the default" rather than as "no hotkey": a resident utility whose hotkey silently
/// stopped existing because of a typo in a file would be worse than one that answers to
/// `Pause`.
///
/// Understood: a single ASCII letter or digit, whose virtual-key code *is* its uppercase
/// ASCII value; `F1` to `F24`; and the names in [`NAMED_KEYS`]. FR-92 warns the user when the
/// key chosen is a text key — the warning is the settings dialog's business (task T-08-2),
/// and this function does not second-guess the choice.
///
/// Allocation-free, and called from the UI thread rather than from the callback: the result
/// is published into an atomic and the callback only ever reads that.
pub fn vk_from_name(name: &str) -> Option<u16> {
    let name = name.trim();

    // A single ASCII letter or digit is its own virtual-key code: `VK_A` is 0x41, which is
    // `b'A'`, and `VK_0` is 0x30, which is `b'0'`. This is a documented property of the
    // virtual-key space, not a coincidence worth hiding behind a table of 36 entries.
    if let Some(byte) = single_ascii_byte(name) {
        let upper = byte.to_ascii_uppercase();

        if upper.is_ascii_uppercase() || upper.is_ascii_digit() {
            return Some(u16::from(upper));
        }
    }

    if let Some(number) = function_key_number(name) {
        return Some(VK_F1.0 + u16::from(number) - 1);
    }

    NAMED_KEYS
        .iter()
        .find(|(label, _)| label.eq_ignore_ascii_case(name))
        .map(|(_, vk)| *vk)
}

/// The single byte of `name`, if `name` is exactly one ASCII character.
fn single_ascii_byte(name: &str) -> Option<u8> {
    let mut bytes = name.bytes();
    let first = bytes.next()?;

    if bytes.next().is_none() && first.is_ascii() {
        Some(first)
    } else {
        None
    }
}

/// The `n` of `Fn`, if `name` is a function key name in range.
fn function_key_number(name: &str) -> Option<u8> {
    let digits = name.strip_prefix(['F', 'f'])?;
    let number = digits.parse::<u8>().ok()?;

    if (1..=HIGHEST_FUNCTION_KEY).contains(&number) {
        Some(number)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------------------
// Process-wide state
// ---------------------------------------------------------------------------------------

/// Value meaning "there is no hook" in [`HOOK`] and "there is no window" in the two targets.
const NO_HANDLE: usize = 0;

/// [`HOOK`] is being claimed: `SetWindowsHookExW` has been called or is about to be — **task
/// T-36-7, finding Н35**.
///
/// Not a handle any hook can have: `HHOOK` is a pointer into the user-mode address space, and
/// neither of the two marks below is a representable one.
const INSTALLING: usize = usize::MAX;

/// [`HOOK`] carried [`INSTALLING`] when [`uninstall`] was called: whoever is installing must undo
/// it. See [`HookCell`].
const CANCELLED: usize = usize::MAX - 1;

/// What the one cell [`HOOK`] says — the four states of the protocol of task T-36-7.
///
/// # The window this closes
///
/// Installation used to be three steps: check that no hook is registered, register one, publish
/// the handle. Between the second and the third the hook **exists in the system and the program
/// does not know it**. Removal is one indivisible operation and is called from other threads —
/// FR-96 from inside the callback, FR-98 from the panic hook, FR-97 from the timeout thread,
/// FR-83 from the UI. A removal landing in that window answered "nothing to remove" and left the
/// hook standing: the program believes it is no longer listening to the keyboard while it is. The
/// other side of the same window is two hooks at once, which FR-01 forbids outright.
///
/// The window is microseconds wide and it is real. It is closed by giving the cell a **mark** for
/// "being claimed" instead of leaving it at "free" during the call: the invariant "exactly one
/// hook" is then held by the machine rather than by the order of three lines.
///
/// # The rules, as data
///
/// | cell | `install` claims | `uninstall` finds |
/// |---|---|---|
/// | [`Self::Free`] | takes it, leaves [`INSTALLING`] | nothing to do, answers `false` |
/// | [`Self::Installing`] | refused — FR-01, one hook | leaves [`CANCELLED`], answers `false` |
/// | [`Self::Installed`] | refused — FR-01 | takes the handle out, unhooks, answers `true` |
/// | [`Self::Cancelled`] | refused — the claim is somebody else's to undo | nothing to do, `false` |
///
/// ⛔ **No blocking primitive and no waiting anywhere in this**, and the reason is the callers:
/// `uninstall` runs inside the hook callback (FR-96) and inside the panic hook (FR-98), where
/// NFR-04 and the impossibility of deadlock leave nothing else. Every transition is one
/// `compare_exchange` over one `AtomicUsize`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookCell {
    /// No hook, and nobody is installing one.
    Free,
    /// Somebody is between `SetWindowsHookExW` and the publication of its handle.
    Installing,
    /// A hook is registered and this is its handle.
    Installed(usize),
    /// A removal arrived while a claim was in flight; the installer has to undo it.
    Cancelled,
}

/// Reads the raw word of [`HOOK`] as a [`HookCell`] — the one place the marks are interpreted.
pub const fn cell_of(raw: usize) -> HookCell {
    match raw {
        NO_HANDLE => HookCell::Free,
        INSTALLING => HookCell::Installing,
        CANCELLED => HookCell::Cancelled,
        handle => HookCell::Installed(handle),
    }
}

/// Whether a hook is registered **as far as the cell says** — [`HookCell::Installed`] and nothing
/// else.
///
/// ⚠ A claim in flight is deliberately **not** "installed": `is_installed` answers the watchdog's
/// question «does this program believe it has a hook?», and a claim that is cancelled a moment
/// later never becomes one.
pub const fn cell_is_installed(raw: usize) -> bool {
    matches!(cell_of(raw), HookCell::Installed(_))
}

/// The one hook of FR-01, as a raw pointer.
///
/// `HHOOK` is a raw pointer and therefore neither `Sync` nor storable in an atomic; the
/// conversion is round-trip exact in both directions, exactly as `app` does with its window
/// handles.
///
/// An atomic and not a lock because of who reads it: the callback (FR-96), the panic hook
/// (FR-98) on whichever thread panicked, the timeout thread (FR-97), the UI thread (FR-83)
/// and the input thread's own guard. A mutex here would be a mutex on the hook path, which
/// section 6.3 forbids outright, and a panic hook that waited on one could deadlock against
/// the thread that panicked while holding it.
static HOOK: AtomicUsize = AtomicUsize::new(NO_HANDLE);

/// The input thread's window, where [`WM_APP_HOTKEY`] is posted.
static HOTKEY_TARGET: AtomicUsize = AtomicUsize::new(NO_HANDLE);

/// The hotkey — FR-02, published by the UI thread (section 6.3) — **as one word**: the
/// virtual-key code in the low sixteen bits and its modifier set ([`MOD_CTRL`], [`MOD_ALT`],
/// [`MOD_SHIFT`]) in the high sixteen, task T-93-1 (вопрос 157).
///
/// One word and not two atomics, because two would be two publications: a reader between the
/// two stores would match the new key against the old modifiers — `F12` taken for the hotkey
/// in the instant `Pause` became `Ctrl+F12`. One store writes both halves and one load reads
/// both ([`set_hotkey`], [`hotkey`]).
///
/// Task T-95-1 puts the third thing into the same word: the flag [`DOUBLE_TAP`], bit 15 of the
/// high half, for the hotkey that is the double press of `Shift` — for the same reason.
///
/// ⭐ **Решение 208.228 — the second hotkey rides the same word**, «Переключить раскладку»: the
/// first key in the low thirty-two bits, as above, the second in the high thirty-two in the same
/// shape ([`SwitchKey`], with [`SINGLE_TAP`] beside [`DOUBLE_TAP`]); zero there is no second key.
/// One word and not two for the reason of T-93-1: a reader between two stores would compare the
/// new first key with the old second one — `Pause` taken by both in the instant it moved from
/// one to the other. One store, one load ([`set_hotkeys`], [`hotkeys`]).
static HOTKEY: AtomicU64 = AtomicU64::new(DEFAULT_HOTKEY_VK as u64);

/// ⭐ **The third hotkey, «Заменить знаки»** — FR-105, stage E124: the key in the low sixteen bits
/// and its set (with [`DOUBLE_TAP`] or [`SINGLE_TAP`]) in the high sixteen, the shape of a half of
/// [`HOTKEY`]; zero — no third key, which is the default and the whole of the program of 1.9.0.
/// Published by the UI thread ([`set_replace_hotkey`]), read by [`current_mode`].
static REPLACE_HOTKEY: AtomicU32 = AtomicU32::new(0);

/// ⭐ **The fourth hotkey, «Сменить регистр»** — FR-106, stage E127: the shape of
/// [`REPLACE_HOTKEY`]; zero — no fourth key, which is the default and the whole of the program of the
/// base of the stage. Published by the UI thread ([`set_case_hotkey`]), read by [`current_mode`].
static CASE_HOTKEY: AtomicU32 = AtomicU32::new(0);

/// `general.enabled` as the callback sees it — FR-90, FR-95. Published by the UI thread.
///
/// **Disarmed until the configuration says otherwise — task T-36-2, finding С19.** The two
/// threads do not wait for each other: NFR-08 puts the hook up within fifty milliseconds of
/// start-up, while the UI thread is still creating its window, loading icons, reading
/// `config.toml` and building the tray — and only then publishes the settings through
/// [`set_active`]. The window in between is tens to hundreds of milliseconds long, and an
/// armed default spends it acting on settings nobody has read yet: a user who left the program
/// suspended (FR-90) gets `Pause` swallowed in another application at every sign-in, strokes
/// recorded into a buffer that was supposed to be off, and exclusions that do not yet exist.
///
/// Starting disarmed costs nothing in the other direction. FR-95 suppresses the hotkey only
/// while the program is active, so a program that is not yet known to be active suppresses
/// nothing; [`classify`] answers `PASS` on `!mode.active` **before** it compares the key code,
/// so the default hotkey stops being swallowed on its own and [`DEFAULT_HOTKEY_VK`] needs no
/// change. The first publication arms it, which is `app::publish_configuration`.
static ACTIVE: AtomicBool = AtomicBool::new(DEFAULT_ACTIVE);

/// What [`ACTIVE`] holds before the UI thread has published anything — task T-36-2.
///
/// Named rather than written into the initialiser so that the default is a value a test can
/// state: a test binary publishes no configuration, so `is_active()` in one of them is this
/// constant, and the rule "the hook starts disarmed" is measurable instead of inferred.
pub const DEFAULT_ACTIVE: bool = false;

/// FR-99 has disarmed buffering.
static FAIL_SAFE: AtomicBool = AtomicBool::new(false);

/// **The foreground process is excluded — FR-84**, task T-52-3. Published by the **input**
/// thread's message loop, which is the thread that reads the verdict the watcher computed.
///
/// A static of this module rather than a question asked of the module that owns the verdict:
/// section 6.3 gives that module a contract that nothing of it is named on the callback path,
/// and one relaxed store per message of the input thread is the whole price of keeping it. See
/// [`Mode::hotkey_yields`].
static HOTKEY_YIELDS: AtomicBool = AtomicBool::new(false);

/// ⭐ The window in front is a remote-desktop viewer — stage Э122, [`Mode::viewer_in_front`].
/// Written by the input thread ([`set_viewer_in_front`]), read by the callback of the same thread.
static VIEWER_IN_FRONT: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// ⭐ The sides — left, right — of a `Shift` held back from a viewer, as [`classify`] published
    /// them at the start of the stroke under way (stage Э122, [`with_held_back_shift`]). The thread
    /// of the callback only.
    static HELD_BACK_SHIFT: Cell<(bool, bool)> = const { Cell::new((false, false)) };
}

/// Panics inside the callback since the last one that returned normally — FR-99.
static CONSECUTIVE_PANICS: AtomicU32 = AtomicU32::new(0);

/// How many times [`WM_APP_HOTKEY`] has been taken off the queue and acted on.
///
/// The end-to-end proof that the handoff of FR-02 works: the callback recognised the press,
/// the message survived the queue, and the input thread ran the handler. Task T-03-2 replaces
/// the body of that handler with the conversion and this counter stays as its witness.
static HOTKEY_HANDOFFS: AtomicU32 = AtomicU32::new(0);

/// `PostMessageW` calls from the callback that failed — NFR-13 without journalling.
///
/// NFR-05 forbids I/O and journalling inside the callback, and NFR-13 forbids discarding the
/// result of a Win32 call. A counter satisfies both: the result is examined and recorded, and
/// recording it costs one relaxed increment and touches no file. When module `diag`
/// (task T-06-4) arrives it may read this, and it must not put a call to itself in here.
static POST_FAILURES: AtomicU32 = AtomicU32::new(0);

/// **Hotkey presses that reached nobody — task T-36-4, finding Н40.**
///
/// A subset of [`POST_FAILURES`], counted apart because it means something a person can be told.
/// That counter is shared with [`post_layout_probe`], whose failure costs a re-read of the layout
/// list and nothing else; a failure *here* is a press the user made, FR-95 swallowed and nobody
/// acted on — the program looks broken. A row in the panel of section 4.10 that summed the two
/// would be a number with no meaning, so the two are separate atomics and the sum is never taken.
///
/// One relaxed increment on a path that already takes one (the shared counter keeps counting, so
/// the dump keeps its old meaning), and nothing at all on the path where the post succeeds.
static LOST_HOTKEYS: AtomicU32 = AtomicU32::new(0);

/// `UnhookWindowsHookEx` calls that failed — NFR-13, same argument as [`POST_FAILURES`].
static UNHOOK_FAILURES: AtomicU32 = AtomicU32::new(0);

/// `HRESULT` of the last failed `UnhookWindowsHookEx`, or zero.
static LAST_UNHOOK_ERROR: AtomicU32 = AtomicU32::new(0);

/// `TerminateProcess` of FR-96 refused to end this process.
///
/// Almost unreachable, and recorded rather than ignored because of what it would mean: the
/// program is still running and the keyboard has already been released, so the machine is
/// usable and the acceptance run needs to know that FR-96 got half-way.
static EMERGENCY_TERMINATE_FAILED: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// The down/up state of FR-08. Section 6.3: input thread only, no atomic, no mutex.
    ///
    /// `const`-initialised so that reading it compiles to a plain thread-local access with no
    /// lazy-initialisation check, no allocation and no branch worth measuring — which is what
    /// NFR-01 and NFR-03 need of the hot path.
    static HOTKEY_STATE: Cell<HotkeyState> = const {
        Cell::new(HotkeyState {
            hotkey_down: false,
            hotkey_passed: false,
            hotkey_ordinary: false,
            shift_held: 0,
            taps: Taps::NONE,
            taps_mouse: 0,
            switch_down: false,
            switch_passed: false,
            switch_ordinary: false,
            replace_down: false,
            replace_passed: false,
            replace_ordinary: false,
            case_down: false,
            case_passed: false,
            case_ordinary: false,
            ctrl_held: 0,
            ctrl_taps: Taps::NONE,
            ctrl_mouse: 0,
            chord_ctrl: 0,
            chord_alt: false,
            chord_both: false,
            chord_taps: Taps::NONE,
            chord_mouse: 0,
            kept_shift: None,
            resend: None,
        })
    };
}

// ---------------------------------------------------------------------------------------
// Public surface — installation
// ---------------------------------------------------------------------------------------

/// The installed hook, removed when this value is dropped.
///
/// Held by `app::serve_window` on the input thread for as long as that thread pumps
/// messages. Dropping it is the ordinary exit path; FR-96, FR-97, FR-98 and FR-83 all reach
/// [`uninstall`] ahead of it, and the drop then finds nothing left to do.
pub struct Installed {
    /// Neither `Send` nor `Sync`. FR-01 puts the hook on the input thread and `app` holds
    /// this value in that thread's frame; a guard that claimed the right to travel would
    /// invite a drop somewhere the hook was never installed from.
    _not_send: PhantomData<*const ()>,
}

impl Drop for Installed {
    fn drop(&mut self) {
        uninstall();
    }
}

/// What an installation does with the program's belief about the hotkey — task T-36-3.
///
/// The belief is the thread-local [`HotkeyState`]: "the hotkey is held down", decided by FR-08
/// on the press and cleared by the release the callback sees, plus the fate of that press
/// (FR-84). A stretch without a hook is a stretch in which a release could have happened
/// unseen, and coming back from one believing a key is still down costs a conversion — task
/// Т-22-1, finding м2. A **planned** reinstallation is not such a stretch: the hook stood the
/// whole time, this program took it off itself and put it back microseconds later, and forgetting
/// there is what costs the other direction — the auto-repeat of a key held across the tick reads
/// as a new press and the word is converted twice, against FR-08.
///
/// Which of the two it is, is knowledge the caller has and this function does not: only the
/// caller knows why it is installing. See `watchdog::clears_hotkey_state`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyMemory {
    /// Forget the hold: there may have been a release nobody saw.
    Forget,
    /// Keep it: the hook was up the whole time and every release reached the callback.
    Keep,
}

/// Installs the one `WH_KEYBOARD_LL` hook of FR-01 on the calling thread.
///
/// `notify` is the window [`WM_APP_HOTKEY`] is posted to — the input thread's own
/// message-only window, created by `app` immediately before this call. `memory` says whether
/// the belief about a held hotkey survives this installation — see [`HotkeyMemory`].
///
/// # Why this takes no configuration
///
/// NFR-08 gives the program under fifty milliseconds from start-up to an installed hook, and
/// the task specification names the way to lose them: reading a file, building the layout
/// cache, touching COM. So the hook goes up on [`DEFAULT_HOTKEY_VK`] — `Pause`, which is what
/// section 7 says the setting defaults to — and the UI thread, which reads the configuration
/// anyway for the tray, publishes the configured code through [`set_hotkey`] a moment
/// later. Section 6.3 prescribes exactly that direction: "Конфигурация публикуется потоком
/// UI".
///
/// # Errors
///
/// Fails if a hook is already installed — FR-01 says *one* hook and two would mean every
/// stroke seen twice — or if `SetWindowsHookExW` refuses. NFR-13: a null return is an error
/// and not a success, and it is checked twice here, once by the binding and once in plain
/// sight.
///
/// **Since task T-36-7 it also fails when a removal arrived while this installation was in
/// flight** ([`HookCell::Cancelled`]): the hook is taken back off immediately and the error is
/// returned, because the caller that asked for the removal is entitled to have got one.
pub fn install(notify: HWND, instance: HINSTANCE, memory: HotkeyMemory) -> WinResult<Installed> {
    // Stage E111, task T-111-8: before there is a hook to press FR-96 on.
    arm_the_exit_thread();

    // **Task T-36-7, finding Н35 — the claim.** The cell goes from `Free` to `INSTALLING` in one
    // indivisible operation, so from this line on the invariant of FR-01 is held by the machine:
    // a second `install` is refused, and a `uninstall` from any thread sees a claim in flight
    // instead of an empty cell and marks it cancelled. The old code read the cell, called
    // `SetWindowsHookExW` and published afterwards, leaving a window in which the hook existed
    // and the cell still said "free".
    if HOOK
        .compare_exchange(NO_HANDLE, INSTALLING, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err(WinError::from_hresult(
            windows::Win32::Foundation::E_UNEXPECTED,
        ));
    }

    // Published before the hook exists, so that the very first stroke the callback sees
    // already has somewhere to post to. Release pairs with the Relaxed load in the callback
    // on the same thread and with the Acquire elsewhere.
    HOTKEY_TARGET.store(notify.0 as usize, Ordering::Release);

    // SAFETY: `keyboard_hook_proc` is a `'static` function of this module with the exact
    // signature `HOOKPROC` demands, so the pointer the system keeps can never dangle.
    // `instance` is the module handle of the running executable, which is the module the
    // procedure lives in — the pairing `SetWindowsHookExW` requires. The thread id is zero,
    // which is what makes the hook global; that is FR-01, and it is legal for
    // `WH_KEYBOARD_LL` specifically, unlike most hook types, because a low-level keyboard
    // hook is called back in the installing thread's context rather than injected into other
    // processes. The call registers the procedure and returns; it dereferences nothing of
    // ours.
    let hook = match unsafe {
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), Some(instance), 0)
    } {
        Ok(hook) => hook,
        Err(error) => {
            // Task T-36-7: the claim has to be given back, or the cell would say "being
            // installed" for ever and every later installation — the watchdog's included —
            // would be refused. `store` and not a `compare_exchange`: a cancellation that
            // arrived in the meantime is answered the same way, with a free cell and an error.
            HOOK.store(NO_HANDLE, Ordering::Release);
            return Err(error);
        }
    };

    // NFR-13, stated in the code rather than left to the binding: `SetWindowsHookExW` reports
    // failure with a null handle, and a null handle read as success would leave the program
    // convinced it has a hook it does not have — the exact failure FR-80 is about, arrived at
    // by a different road.
    if hook.is_invalid() {
        HOOK.store(NO_HANDLE, Ordering::Release);
        return Err(WinError::from_thread());
    }

    // **Task T-36-7 — the publication, and the one case it can fail.** The claim becomes the
    // handle in one indivisible operation. It fails only when the cell no longer carries the
    // claim, and the single way that happens is [`CANCELLED`]: somebody called `uninstall` while
    // `SetWindowsHookExW` was running. That caller was told there was nothing to remove, so the
    // hook this call has just registered has to come off here — otherwise the program would end
    // up holding a hook nobody asked for and the removal would have been a lie.
    if HOOK
        .compare_exchange(
            INSTALLING,
            hook.0 as usize,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_err()
    {
        // SAFETY: `hook` is the handle `SetWindowsHookExW` returned to this call and has not
        // been published anywhere, so this thread holds the only copy of it and no other path
        // can be unhooking it. Unhooking from the installing thread is what the ordinary exit
        // does as well.
        if let Err(error) = unsafe { UnhookWindowsHookEx(hook) } {
            // NFR-13: examined and counted, exactly as the ordinary removal counts it.
            UNHOOK_FAILURES.fetch_add(1, Ordering::Relaxed);
            LAST_UNHOOK_ERROR.store(error.code().0 as u32, Ordering::Relaxed);
        }

        HOOK.store(NO_HANDLE, Ordering::Release);

        return Err(WinError::from_hresult(
            windows::Win32::Foundation::E_UNEXPECTED,
        ));
    }

    // SEC-04a, feature `testing`, absent from the Release configuration. Read here rather
    // than in the callback, where NFR-05 forbids touching the environment.
    #[cfg(feature = "testing")]
    fault::arm_from_environment();

    // **Point 2 of task T-13-4 — and point 1 arrives here too whenever the buffer is already
    // up.** This function is the single door: `app::serve_window` comes through it at start-up
    // and `watchdog::reinstall_hook` comes through it for every reinstallation FR-80 orders,
    // after a stretch in which this program was seeing no keystrokes at all — including any
    // `CapsLock` the user pressed during it. The seed is one thread-local read on the thread
    // that owns the buffer and nothing at all on any other; see `buffer::set_caps_lock`.
    //
    // At start-up the buffer does not exist yet — NFR-08 puts the hook first and the buffer
    // second, which is `app::start_input_pipeline` — so this call finds nothing and point 1
    // does the seeding a moment later. Ordering the two the other way would cost NFR-08 the
    // one thing it buys.
    //
    // NFR-01 to NFR-05: this is `install`, not the callback. Nothing was added to the callback.
    crate::buffer::set_caps_lock(caps_lock_on);

    // **Task Т-22-1 — the other half of the same absence, finding м2 of the mini-audit of
    // 2026-09-01.** The seed above repairs what the program believes about `CapsLock` after a
    // stretch without a hook; this repairs what it believes about the hotkey itself.
    //
    // FR-08 answers "is this press a press or an auto-repeat?" out of one thread-local bit, and
    // the bit is cleared by a release the callback sees. A release made while the hook was off
    // is a release the callback never saw, so a reinstallation used to bring the program back
    // convinced the hotkey was still held: the next real press was read as a repeat, suppressed
    // by FR-95 and handed off to nobody. One conversion lost per lost release, with nothing to
    // show for it.
    //
    // The same thread and the same reasoning as the seed: this is the input thread — `install`
    // is only ever called from it, at start-up by `app::serve_window` and afterwards by
    // `watchdog::reinstall_hook` — so the thread-local written here is the one the callback
    // reads. At start-up it is already `false` and this is a no-op; after a reinstallation it is
    // the whole repair.
    //
    // Placed after the hook is registered, not before: a failed installation leaves the program
    // with no hook at all, and clearing a belief about a keyboard nobody is watching would be a
    // guess rather than a fact.
    //
    // **Task T-36-3, finding Н39 — by the reason, not by the clock.** Until this task the line
    // ran unconditionally, and `install` is the single door of both the start-up and the
    // reinstallation FR-80 orders every thirty seconds (§10 п. 11, an accepted price). So the
    // repair above was paid for in the other direction: a user holding the hotkey across a tick
    // had the hold forgotten under their finger, the next auto-repeat arrived as a first press,
    // and the word was converted a second time against FR-08. The same goes for the second bit
    // of the state — the fate of the press under FR-84 (task T-52-3): forgotten in an excluded
    // process, the repeat reads as a new press just as surely.
    //
    // The decision is the caller's, because only the caller knows why it is here:
    // `watchdog::clears_hotkey_state` computes it from the reason, from whether the hook was
    // believed to be up, and from whether a silent removal was just counted.
    if memory == HotkeyMemory::Forget {
        HOTKEY_STATE.set(HotkeyState::default());
    }

    Ok(Installed {
        _not_send: PhantomData,
    })
}

/// Removes the hook if there is one, and reports whether this call was the one that removed
/// it.
///
/// **Callable from any thread and at any time, including from inside the callback** (FR-96)
/// and from the panic hook (FR-98). Idempotent by construction: the handle is taken out of
/// the atomic with a single `swap`, so exactly one caller can ever see a non-null value and
/// the other paths find nothing to do. That is what lets FR-96, FR-97, FR-98, FR-83 and
/// [`Installed::drop`] all call it without coordinating.
///
/// NFR-13: the `BOOL` is examined. It is recorded in a counter rather than journalled,
/// because this function is on the FR-96 path, which runs inside the callback where NFR-05
/// forbids journalling. See [`UNHOOK_FAILURES`].
pub fn uninstall() -> bool {
    // **Task T-36-7, finding Н35.** The cell has four states now (see [`HookCell`]) and the answer
    // differs for each, so this is a `compare_exchange` against what was read rather than an
    // unconditional `swap`: a `swap` would take a claim in flight out of the cell and the
    // installer would publish its handle into an empty one, which is the very window this task
    // closes, seen from the other side.
    //
    // ⛔ **The loop is not a wait.** Nothing here blocks and nothing spins on another thread's
    // value: an iteration is repeated only when the cell *changed* between the read and the
    // exchange, which means some other thread made progress — the protocol is lock-free, which
    // is the property FR-96 (from inside the callback) and FR-98 (from the panic hook) need.
    let raw = loop {
        let seen = HOOK.load(Ordering::Acquire);

        match cell_of(seen) {
            // Nothing to remove. A cancelled claim is somebody else's to clean up, and saying
            // "removed" about it would be a lie.
            HookCell::Free | HookCell::Cancelled => return false,

            // A claim is in flight. Mark it cancelled and answer honestly that this call did not
            // remove a hook: `install` will take the hook back off as soon as it has one.
            HookCell::Installing => {
                if HOOK
                    .compare_exchange(INSTALLING, CANCELLED, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    return false;
                }
            }

            // The ordinary path, and the one every exit of the program takes.
            HookCell::Installed(handle) => {
                if HOOK
                    .compare_exchange(handle, NO_HANDLE, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    break handle;
                }
            }
        }
    };

    // SAFETY: `raw` was published by `install` from the handle `SetWindowsHookExW` returned
    // and is taken out of the atomic by the exchange above, so this thread now holds the only
    // copy of it and no second `UnhookWindowsHookEx` can be issued for the same handle.
    // Unhooking from a thread other than the installing one is permitted for `WH_KEYBOARD_LL`
    // and is what FR-97 and FR-98 need — the whole point of the timeout is that the input
    // thread may be the one that is stuck. Unhooking from *inside* the callback is permitted
    // as well: the system keeps the procedure alive until it returns and only then frees the
    // hook, which is the sequence FR-96 relies on.
    match unsafe { UnhookWindowsHookEx(HHOOK(raw as *mut c_void)) } {
        Ok(()) => true,
        Err(error) => {
            UNHOOK_FAILURES.fetch_add(1, Ordering::Relaxed);
            LAST_UNHOOK_ERROR.store(error.code().0 as u32, Ordering::Relaxed);
            false
        }
    }
}

/// Whether a hook is installed right now, as far as this program knows.
///
/// "As far as this program knows" is the whole caveat of FR-80: the system removes a
/// low-level hook silently, and this flag would still say `true`. Proving the hook is alive
/// is the watchdog's business, task T-06-2.
///
/// ⚠ **A claim in flight is not an installed hook** — task T-36-7. The cell carries [`INSTALLING`]
/// for the length of one `SetWindowsHookExW` call, and during it this function still answers
/// `false`: the claim may yet be cancelled, and the watchdog's question is what the program
/// *has*, not what it is trying to get.
pub fn is_installed() -> bool {
    cell_is_installed(HOOK.load(Ordering::Acquire))
}

// ---------------------------------------------------------------------------------------
// Public surface — the state the UI thread publishes, and the counters
// ---------------------------------------------------------------------------------------

/// Publishes the hotkey of FR-02 — the key and its modifier set, **in one store** (task T-93-1,
/// вопрос 157). Called by the UI thread; see [`install`].
///
/// Since task T-95-1 the set may carry the flag [`DOUBLE_TAP`] — the double press of `Shift`,
/// published as `VK_SHIFT` with the flag and nothing else (`settings::Hotkey::binding`).
///
/// Since решение 208.228 it publishes the first key only and leaves the second as it stands — the
/// one writer of the word is the UI thread, so the read and the store below are not a race. What
/// publishes both is [`set_hotkeys`].
pub fn set_hotkey(vk: u16, modifiers: u16) {
    set_hotkeys((vk, modifiers), hotkeys().1);
}

/// Publishes **both hotkeys in one store** — the first, «Исправить набранное», and the second,
/// «Переключить раскладку» (решение 208.228): each the key and its set with the flags in it; a
/// second key of `(0, 0)` is none. Called by the UI thread.
pub fn set_hotkeys(fix: (u16, u16), switch: (u16, u16)) {
    let half = |(vk, set): (u16, u16)| u64::from(vk) | (u64::from(set) << 16);

    HOTKEY.store(half(fix) | (half(switch) << 32), Ordering::Relaxed);
}

/// Both hotkeys the callback is currently matching against, read in one load — the first and the
/// second, each the key and its set (решение 208.228).
pub fn hotkeys() -> ((u16, u16), (u16, u16)) {
    let word = HOTKEY.load(Ordering::Relaxed);
    let half = |bits: u64| (bits as u16, (bits >> 16) as u16);

    (half(word), half(word >> 32))
}

/// ⭐ **Publishes the third hotkey** — «Заменить знаки», FR-105: the key and its set with the flags in
/// it, `(0, 0)` for none. Called by the UI thread, as [`set_hotkeys`] is.
pub fn set_replace_hotkey(replace: (u16, u16)) {
    let (vk, set) = replace;

    REPLACE_HOTKEY.store(u32::from(vk) | (u32::from(set) << 16), Ordering::Relaxed);
}

/// The third hotkey the callback is currently matching against — `(0, 0)` is none (FR-105).
pub fn replace_hotkey() -> (u16, u16) {
    let word = REPLACE_HOTKEY.load(Ordering::Relaxed);

    (word as u16, (word >> 16) as u16)
}

/// ⭐ **Publishes the fourth hotkey** — «Сменить регистр», FR-106: as [`set_replace_hotkey`].
pub fn set_case_hotkey(case: (u16, u16)) {
    let (vk, set) = case;

    CASE_HOTKEY.store(u32::from(vk) | (u32::from(set) << 16), Ordering::Relaxed);
}

/// The fourth hotkey the callback is currently matching against — `(0, 0)` is none (FR-106).
pub fn case_hotkey() -> (u16, u16) {
    let word = CASE_HOTKEY.load(Ordering::Relaxed);

    (word as u16, (word >> 16) as u16)
}

/// The hotkey the callback is currently matching against: the key and its modifier set — the
/// first half of [`hotkeys`].
pub fn hotkey() -> (u16, u16) {
    hotkeys().0
}

/// The second hotkey the callback is currently matching against — the second half of
/// [`hotkeys`]; `(0, 0)` is none (решение 208.228).
pub fn switch_hotkey() -> (u16, u16) {
    hotkeys().1
}

/// The key of the hotkey the callback is currently matching against — the low half of
/// [`hotkey`].
pub fn hotkey_vk() -> u16 {
    hotkey().0
}

/// The modifier set a list of `[hotkey] modifiers` names — task T-93-1, вопрос 157.
///
/// Each name is matched against [`HOTKEY_MODIFIERS`] case-insensitively and with the blanks
/// around it ignored, because the file is written by hand as often as by the program — the rule
/// [`vk_from_name`] reads key names by. A repeated name is the same modifier twice and changes
/// nothing; the order is not significant.
///
/// `None` for a name outside the closed set, which the caller reads exactly as it reads an
/// unknown key: **the whole hotkey keeps the default**. A combination with one modifier silently
/// dropped would be another key than the one written — `Win+F12` read as a bare `F12` — and that
/// is worse than the documented `Pause`.
pub fn modifiers_from_names<S: AsRef<str>>(names: &[S]) -> Option<u16> {
    names.iter().try_fold(0u16, |set, name| {
        let name = name.as_ref().trim();

        HOTKEY_MODIFIERS
            .iter()
            .find(|(label, _)| label.eq_ignore_ascii_case(name))
            .map(|(_, bit)| set | bit)
    })
}

/// Publishes whether the foreground process is excluded — **FR-84**, task T-52-3.
///
/// Called by the **input** thread from the gate that already re-reads the published verdict
/// after every message it receives (`app::apply_buffering_gate`). The gate is the right caller
/// for the same three reasons it is the right caller for the typing buffer: it runs on the
/// thread the callback belongs to, it cannot miss a change however the change was made, and it
/// costs one relaxed load and one relaxed store per message rather than a channel.
///
/// ⚠ **Not called from the callback, and that is the point.** The verdict lives in another
/// module, whose contract is that nothing of it is named on the hook path at all.
pub fn set_hotkey_yields(yields: bool) {
    HOTKEY_YIELDS.store(yields, Ordering::Relaxed);
}

/// Whether the hotkey is currently being left to the application — FR-84, task T-52-3.
pub fn hotkey_yields() -> bool {
    HOTKEY_YIELDS.load(Ordering::Relaxed)
}

/// ⭐ Publishes whether the window in front is a remote-desktop viewer — stage Э122,
/// [`Mode::viewer_in_front`]. Called by the input thread on every layout probe
/// (`app::window_proc`, `watchdog::WM_APP_LAYOUT`), never from the callback.
pub fn set_viewer_in_front(viewer: bool) {
    VIEWER_IN_FRONT.store(viewer, Ordering::Relaxed);
}

/// Whether the window in front is a remote-desktop viewer, as last published — stage Э122.
pub fn viewer_in_front() -> bool {
    VIEWER_IN_FRONT.load(Ordering::Relaxed)
}

/// ⭐ **Takes the keys held back for the input thread** — stage Э122, [`WM_APP_RESEND`]. The slot is
/// emptied: a second message, or a forged one, finds nothing to send (SEC-05).
pub fn take_resend() -> Option<Resend> {
    HOTKEY_STATE.with(|cell| {
        let mut state = cell.get();
        let resend = state.resend.take();
        cell.set(state);
        resend
    })
}

/// Publishes `general.enabled` — FR-90, FR-95. Called by the UI thread.
///
/// # Point 3 of task T-13-4 — the resumption asks for a fresh `CapsLock`
///
/// While FR-90 has the program suspended, `classify` answers `PASS` before `record` is reached,
/// so a `CapsLock` pressed during the pause never reaches the tracker of `buffer::Held` and the
/// belief comes out of the pause inverted — for the rest of the session, in every application.
/// The resumption is therefore a point past which a press may have been missed, and it asks the
/// input thread to read the machine again.
///
/// **Only the `false → true` edge asks.** `app::window_proc` re-publishes `tray.enabled()`
/// through this function after *every* message the UI thread sees, so an unconditional ask would
/// post a message per mouse move over the tray icon. The `swap` makes the edge the condition:
/// the value published is unchanged, and only the transition into "armed" carries the request.
///
/// The request travels as [`WM_APP_SEED_CAPS`] and not as a call, because this runs on the UI
/// thread and the reading is worth nothing there — see that constant, and `buffer::set_caps_lock`
/// for the thread rule it enforces by construction. `app::post_to_input_thread` is one atomic
/// load and one `PostMessageW`: it queues and returns, so the thread publishing a setting never
/// waits on the thread that owns the hook (NFR-04). With no input window registered yet — before
/// start-up has finished, and in every test binary — the post is dropped, which is correct: the
/// buffer that window belongs to does not exist either, and point 1 seeds it when it does.
pub fn set_active(active: bool) {
    let was_active = ACTIVE.swap(active, Ordering::Relaxed);

    // ⭐ Решение 196.1 (stage Э105): the pause of FR-90 ends the short memory of the typing. The
    // `true → false` edge only, for the reason above; the wipe zeroes the ring and the memory on
    // the input thread (`buffer::reset`), and a refused post is a debt `watchdog` replays.
    if !active && was_active {
        crate::watchdog::request_wipe();
    }

    if active && !was_active {
        // Task T-37-1: the answer is dropped, for the reason the last sentence above gives and one
        // more — a queue that refuses the post belongs to an input thread that has stopped taking
        // messages, and the buffer re-reads the machine's `CapsLock` again on its way back from a
        // park (`app::restore_buffer`) and on every return from an absence (`WM_APP_LAYOUT`).
        let _ = crate::app::post_to_input_thread(WM_APP_SEED_CAPS);
    }
}

/// Whether the program is armed. FR-95 suppresses the hotkey exactly when this is true.
pub fn is_active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// Whether FR-99 has disarmed buffering.
pub fn fail_safe() -> bool {
    FAIL_SAFE.load(Ordering::Relaxed)
}

/// Panics inside the callback since the last one that returned normally — FR-99.
pub fn consecutive_panics() -> u32 {
    CONSECUTIVE_PANICS.load(Ordering::Relaxed)
}

/// How many recognised hotkey presses have reached [`handle_input_message`].
pub fn hotkey_handoffs() -> u32 {
    HOTKEY_HANDOFFS.load(Ordering::Relaxed)
}

/// Failed `PostMessageW` calls made from the callback — NFR-13.
///
/// ⚠ **A sum of two different events**: the handoff of a recognised press ([`post_hotkey`]) and
/// the layout probe of FR-21 ([`post_layout_probe`]), plus the sound post of task T-36-4. Use
/// [`lost_hotkeys`] for the one of them that means something to a person.
pub fn post_failures() -> u32 {
    POST_FAILURES.load(Ordering::Relaxed)
}

/// Recognised hotkey presses whose handoff failed — task T-36-4, finding Н40.
///
/// The press was swallowed (FR-95) and nobody acted on it. Non-zero means conversions were lost,
/// which is why this is the number the panel of section 4.10 shows rather than
/// [`post_failures`].
pub fn lost_hotkeys() -> u32 {
    LOST_HOTKEYS.load(Ordering::Relaxed)
}

/// Failed `UnhookWindowsHookEx` calls, and the `HRESULT` of the last of them — NFR-13.
pub fn unhook_failures() -> (u32, u32) {
    (
        UNHOOK_FAILURES.load(Ordering::Relaxed),
        LAST_UNHOOK_ERROR.load(Ordering::Relaxed),
    )
}

/// Whether the `TerminateProcess` of FR-96 failed — NFR-13.
pub fn emergency_terminate_failed() -> bool {
    EMERGENCY_TERMINATE_FAILED.load(Ordering::Relaxed)
}

/// The [`Mode`] the callback would use right now.
pub fn current_mode() -> Mode {
    // Task T-93-1: the key and its modifiers out of **one** load — see [`HOTKEY`]. Task T-95-1:
    // and the flag of the double press, out of the same half as the modifiers (посылка П7 — a
    // flag left in the set would make every combination unequal to the set held).
    // Решение 208.228: and the second key out of the same load.
    let ((hotkey_vk, set), (switch_vk, switch_set)) = hotkeys();
    let (replace_vk, replace_set) = replace_hotkey();
    let (case_vk, case_set) = case_hotkey();

    Mode {
        active: is_active(),
        fail_safe: fail_safe(),
        hotkey_vk,
        // Решение 208.237 п. 2: and the flag of the tap of `Ctrl+Alt`, out of the same half.
        hotkey_modifiers: set & !(DOUBLE_TAP | SINGLE_TAP),
        hotkey_double_tap: set & DOUBLE_TAP != 0,
        hotkey_tap: set & SINGLE_TAP != 0,
        // ⚠ **A fourth relaxed load on the path of every keystroke — task T-52-3, and it is
        // paid here on purpose.** It could be read inside the hotkey branch alone, which would
        // cost an ordinary letter nothing at all; what that would cost instead is the property
        // this whole type exists for — that [`classify`] is a function of its arguments and
        // every combination of its flags is reachable from a test. A relaxed load of a static
        // `bool` is one instruction with no fence and no contention (the writer is the same
        // thread), which does not show at the percentiles NFR-01 is written in; the
        // testability does show, in every row of `tests\hook.rs`.
        hotkey_yields: hotkey_yields(),
        // Stage Э122: a fifth relaxed load, on the terms of the fourth above.
        viewer_in_front: viewer_in_front(),
        switch: SwitchKey::from_word(switch_vk, switch_set),
        replace: SwitchKey::from_word(replace_vk, replace_set),
        case: SwitchKey::from_word(case_vk, case_set),
    }
}

// ---------------------------------------------------------------------------------------
// The input thread's side of the handoff
// ---------------------------------------------------------------------------------------

/// The window-procedure entry point of this module, called by `app::window_proc`.
///
/// `Some` means the message was handled and that value has to be returned to Windows; `None`
/// means it is none of ours. Mirrors [`crate::tray::handle_ui_message`], and for the same
/// reason: the window procedure belongs to `app` and the knowledge of which messages matter
/// belongs to the module that defined them.
///
/// SEC-05: the list is closed and explicit, none of its entries carries a parameter that is
/// read, and none initiates a privileged action. Since task T-13-9 each of the three also
/// answers to something the sender cannot write, which is the standard the rest of the
/// program's private messages were already built to: [`WM_APP_HOTKEY`] converts text the
/// sender can neither see nor influence and is argued at its constant; [`WM_APP_FAIL_SAFE`] is
/// gated on `FAIL_SAFE`, the flag only the fourth consecutive panic inside the callback
/// raises; [`WM_APP_SEED_CAPS`] replaces this program's belief with the system's own reading
/// and cannot carry a value at all.
pub fn handle_input_message(message: u32, _wparam: WPARAM, _lparam: LPARAM) -> Option<LRESULT> {
    match message {
        // FR-02, the far end of the handoff. This runs on the input thread, in its ordinary
        // message loop, with the callback long returned — which is what section 6.1 means by
        // "Выполнение SendInput (вне callback хука)".
        //
        // Both of those are done, and deliberately not here: `app::window_proc` reads the ring
        // buffer and sends the replacement through module `inject` — every `INPUT` stamped with
        // `INJECTED_SIGNATURE` so that FR-03 recognises it coming back — immediately **before**
        // it calls this function, which goes on counting every handoff below (T-03-2, T-04-1).
        // Решение 208.228: the second hotkey is a handoff of a recognised press as much as the
        // first — `app::window_proc` switched the layout one line before this, and it is counted
        // with the rest.
        WM_APP_HOTKEY | WM_APP_SWITCH_KEY | WM_APP_REPLACE_KEY | WM_APP_CASE_KEY => {
            HOTKEY_HANDOFFS.fetch_add(1, Ordering::Relaxed);

            // SEC-04a, feature `testing`. Outside the callback on purpose: this is the panic
            // FR-99 must *not* absorb and FR-98 must answer by removing the hook.
            #[cfg(feature = "testing")]
            fault::panic_if_handoff_armed();

            Some(LRESULT(0))
        }

        // FR-99: buffering has been disarmed and the icon has to say so.
        //
        // **The gate of task T-13-9, point (а) — SEC-05.** The reasoning is written out at
        // [`WM_APP_FAIL_SAFE`]; in one line: this is the only private message of the program
        // that used to act on nothing but the sender's word, and acting meant suspending the
        // program and writing `general.enabled = false` to the disk. `FAIL_SAFE` is written
        // by this process and by nothing else, exactly once, on the fourth consecutive panic
        // inside the callback, so a message that arrives with the flag down is a message this
        // program did not send. It is answered — the list of this function is closed and
        // explicit, and a message of ours stays ours — and nothing is done.
        //
        // `with_tray` answering `None` off the UI thread is the older, weaker half of the
        // defence and stays where it is; it never covered the `set_active(false)` below.
        WM_APP_FAIL_SAFE => {
            if !fail_safe() {
                return Some(LRESULT(0));
            }

            suspend_for_fail_safe();

            Some(LRESULT(0))
        }

        // **Point 3 of task T-13-4, the far end.** [`set_active`] published the resumption of
        // FR-90 on the UI thread and posted this; the reading happens here, in the ordinary
        // message loop of the input thread, with the callback long returned and NFR-01 to NFR-05
        // untouched — the callback gained nothing at all from this task.
        //
        // The window is not tested for. It does not have to be: the probe is called inside
        // `buffer::with`, so on the UI and watcher windows — which share this procedure — this
        // reads one thread-local, finds no buffer and returns without reaching Win32 at all.
        // That is the same shape `WM_APP_FAIL_SAFE` above relies on `with_tray` for.
        WM_APP_SEED_CAPS => {
            crate::buffer::set_caps_lock(caps_lock_on);

            Some(LRESULT(0))
        }

        // ⭐ Stage Э122: the keys the callback held back from a viewer, sent in their order — the
        // slot is taken whole, so a forgery sends nothing (SEC-05, argued at the constant).
        WM_APP_RESEND => {
            if let Some(resend) = take_resend() {
                let _ = crate::inject::send_held_back(resend);
            }

            Some(LRESULT(0))
        }

        _ => None,
    }
}

/// Everything the [`WM_APP_FAIL_SAFE`] arm does once its gate has let the message through —
/// the "сигнализирует состояние иконкой в трее" of FR-99, unchanged by task T-13-9.
///
/// The tray is asked first and only if it believes itself armed: `toggle_state` is the one
/// public way the tray offers to the "приостановлена" icon, and calling it on a program that
/// is already suspended would toggle it back to active. `with_tray` answers `None` on every
/// thread but the UI one, so on the input thread — which is where a legitimate
/// `signal_fail_safe` posts nothing, and where a forgery used to arrive — this half is a
/// thread-local read and a `None`. The second half, [`set_active`], is not thread-bound and is
/// what the gate above exists for.
///
/// # Why this is a function of its own, and `pub`
///
/// The same reason [`classify`] takes a [`Mode`] instead of reading the atomics itself, and
/// the module documentation states it there: `FAIL_SAFE` has exactly one writer, the fourth
/// consecutive panic inside the hook callback, and no test can reach it — a callback the
/// system alone can call, behind a hook a test binary has no window to install. A rule whose
/// only demonstration was "make the program panic four times" would be a rule nothing ever
/// demonstrated. So the *gate* is measured through [`handle_input_message`], with the real
/// atomic in its real state, and the *work behind the gate* is measured through this function
/// — `tests\hook.rs` drives both, and the live proof of FR-99 end to end stays where it has
/// always been, in the acceptance run of §11.5.
///
/// Not a way in for anybody else: it is in-process only, and every caller of it in the
/// program is the one arm above.
pub fn suspend_for_fail_safe() {
    crate::tray::with_tray(|tray| {
        if tray.enabled() {
            tray.toggle_state();
        }
    });

    set_active(false);
}

// ---------------------------------------------------------------------------------------
// FR-96 — the emergency combination
// ---------------------------------------------------------------------------------------

/// Whether `Ctrl`, `Alt` and `Shift` are all held — the Win32 half of FR-96.
///
/// `GetAsyncKeyState` and not `GetKeyState`: the latter answers from the calling thread's own
/// input state, and the input thread of this program is never the keyboard focus, so it would
/// answer "nothing is held" for ever. `GetAsyncKeyState` reads the asynchronous key state of
/// the desktop, which is updated before hooks are called and is unaffected by any suppression
/// this program performs.
///
/// The three codes are the *combined* ones, so either the left or the right key of each pair
/// satisfies FR-96, which is what a user reaching for an emergency exit will expect.
fn emergency_modifiers_held() -> bool {
    // SAFETY: each call takes a virtual-key code by value, returns a `SHORT`, touches no
    // memory of ours and cannot block — it reads a table the system keeps per desktop. It is
    // callable from any thread and from inside a hook callback, which is where this runs. The
    // three are one block rather than three so that NFR-14 — a safety comment for every
    // `unsafe` — is satisfied by construction, instead of by one comment doing duty for its
    // two neighbours.
    let (ctrl, alt, shift) = unsafe {
        (
            GetAsyncKeyState(i32::from(VK_CONTROL.0)),
            GetAsyncKeyState(i32::from(VK_MENU.0)),
            GetAsyncKeyState(i32::from(VK_SHIFT.0)),
        )
    };

    is_held(ctrl) && is_held(alt) && is_held(shift)
}

/// Whether a `GetAsyncKeyState` result means "held down".
///
/// The high bit is the state; the low bit means "was pressed since the last call" and is
/// deliberately ignored, because it would make the answer depend on who called before us.
/// The value is signed, so the test is written on the unsigned reinterpretation rather than
/// on a comparison that would be wrong for exactly the values that matter.
fn is_held(state: i16) -> bool {
    (state as u16) & 0x8000 != 0
}

/// The modifiers as the system reports them — **the repair of defect D**, task T-10-12, and of
/// finding **С8**, task T-39-3.
///
/// Handed to module `buffer` through [`crate::buffer::Recorder::verify_held_with`] and called
/// by [`crate::buffer::Recorder::record`] **on the row of FR-10 that is about to throw the
/// stroke away as a command**, and — since task T-39-3 — **on the first stroke of a word while a
/// `Shift` is believed held**. Ordinary typing — no `Ctrl`, no `Alt`, no `Win` and no `Shift`
/// believed down — never reaches it and pays nothing at all, which is the same shape FR-96 uses
/// above: the cheap test first, the system call only once the answer is already "yes".
///
/// # NFR-01, NFR-02
///
/// Seven leaf reads of a table the kernel keeps per desktop. They are exactly the calls
/// [`emergency_modifiers_held`] documents — nothing blocks, nothing allocates, nothing is
/// journalled — and they are on a path the user takes when pressing a keyboard shortcut or
/// starting a word with a capital, not on every letter. The measured effect of the first five
/// on `callback_p50_ns` and `callback_p99_ns` is in the report of task T-10-12; the two of task
/// T-39-3 are the same call.
///
/// The sided codes are asked for where the side matters and only there: `AltGr` is the right
/// `Alt` with `Ctrl`, and reading both `Alt` keys through the combined `VK_MENU` would lose
/// exactly the distinction between `€` and a menu accelerator that [`crate::buffer`] needs.
/// `Win` has no such distinction in the FR-10 table, but `WH_KEYBOARD_LL` reports it sided and
/// there is no combined virtual key for it, so both halves are asked. `Shift` is asked sided
/// because the buffer tracks its two keys separately (task T-19-2): a real left `Shift` must not
/// keep up a right one whose release was lost.
pub fn physical_modifiers() -> crate::buffer::Physical {
    // SAFETY: the invariants are the ones `emergency_modifiers_held` states above, and they
    // hold identically here — each call takes a virtual-key code by value, returns a `SHORT`,
    // touches no memory of ours, cannot block and is callable from inside a hook callback,
    // which is where this runs. The seven are one block so that NFR-14 is satisfied by
    // construction rather than by one comment doing duty for its neighbours.
    let (ctrl, alt_left, alt_right, win_left, win_right, shift_left, shift_right) = unsafe {
        (
            GetAsyncKeyState(i32::from(VK_CONTROL.0)),
            GetAsyncKeyState(i32::from(VK_LMENU.0)),
            GetAsyncKeyState(i32::from(VK_RMENU.0)),
            GetAsyncKeyState(i32::from(VK_LWIN.0)),
            GetAsyncKeyState(i32::from(VK_RWIN.0)),
            GetAsyncKeyState(i32::from(VK_LSHIFT.0)),
            GetAsyncKeyState(i32::from(VK_RSHIFT.0)),
        )
    };

    with_held_back_shift(crate::buffer::Physical {
        ctrl: is_held(ctrl),
        alt_left: is_held(alt_left),
        alt_right: is_held(alt_right),
        win: is_held(win_left) || is_held(win_right),
        shift_left: is_held(shift_left),
        shift_right: is_held(shift_right),
    })
}

/// ⭐ **The `Shift` held back from a viewer is held** — stage Э122, решение 208.253, п. 3.
///
/// The system has not seen that press yet — the callback held it back ([`HotkeyState::kept_shift`]),
/// or it waits for the input thread ([`HotkeyState::resend`]) — while the user holds it. The buffer
/// checks its belief of `Shift` against [`physical_modifiers`] on the first letter of a word (the
/// repair of defect D, task T-39-3), and without this it lowered the `Shift` and recorded the capital
/// as a small letter: `Ghbdtn` came back `привет` on the stand, 3 of 3, while the viewer got `G`.
/// So the side of that `Shift` answers «held» on top of what the system says.
///
/// The sides are those [`classify`] published as it began the stroke under way — the state before
/// it — on this thread ([`publish_held_back_shift`]).
pub fn with_held_back_shift(physical: crate::buffer::Physical) -> crate::buffer::Physical {
    let (left, right) = HELD_BACK_SHIFT.with(Cell::get);

    crate::buffer::Physical {
        shift_left: physical.shift_left || left,
        shift_right: physical.shift_right || right,
        ..physical
    }
}

/// Publishes the sides of a `Shift` held back from a viewer, for [`with_held_back_shift`] — stage
/// Э122. Its press and release in the queue for the input thread, in order, then the held press.
fn publish_held_back_shift(state: &HotkeyState) {
    let mut sides = (false, false);
    let mut mark = |vk: u16, down: bool| {
        if vk == VK_RSHIFT.0 {
            sides.1 = down;
        } else if is_shift(vk) {
            sides.0 = down;
        }
    };

    if let Some(queue) = state.resend {
        for stroke in queue.strokes() {
            mark(stroke.vk, !stroke.up);
        }
    }

    if let Some(kept) = state.kept_shift {
        mark(kept.vk, true);
    }

    HELD_BACK_SHIFT.with(|cell| cell.set(sides));
}

/// The modifiers the user is holding, as the set [`classify`] compares with the hotkey's —
/// **task T-93-1, вопрос 157**.
///
/// Out of [`physical_modifiers`] — the snapshot the command row of FR-10 already takes — and of
/// nothing new: the same seven reads of the asynchronous key state, made by the same callback, so
/// the figures NFR-01 and NFR-02 are measured against stay the ones that document gives.
/// [`classify`] asks for this only on the first press of the key of a combination, which is the
/// one stroke that can need it.
///
/// The reading of the snapshot is [`held_set`], apart so that a test reaches it without a
/// keyboard.
fn held_modifiers() -> u16 {
    held_set(physical_modifiers())
}

/// The modifier set a snapshot of [`physical_modifiers`] holds — task T-93-1.
///
/// The sides are merged — either `Ctrl` is `Ctrl`, either `Alt` is `Alt`, either `Shift` is
/// `Shift` — so `AltGr`, the right `Alt` with a `Ctrl` the keyboard adds itself, reads as
/// `Ctrl + Alt`. A `Win` is reported as [`MOD_WIN`], which no hotkey carries.
pub fn held_set(held: crate::buffer::Physical) -> u16 {
    let mut set = 0;

    if held.ctrl {
        set |= MOD_CTRL;
    }
    if held.alt_left || held.alt_right {
        set |= MOD_ALT;
    }
    if held.shift_left || held.shift_right {
        set |= MOD_SHIFT;
    }
    if held.win {
        set |= MOD_WIN;
    }

    set
}

/// The modifiers that make a press of `Shift` no tap — `Ctrl`, `Alt` and `Win`, as the system
/// reports them: **task T-97-2, вопрос 164** (долг Э95-Б-1, решение 159.24).
///
/// [`decide_here`] hands this to [`classify`], and not [`held_modifiers`], while the hotkey is the
/// double press of `Shift`. The rule of a tap asks one thing of the set — is `Ctrl`, `Alt` or `Win`
/// held (see [`tap_stroke`]) — and neither the sides of `Alt` nor the two `Shift` that the
/// snapshot of [`physical_modifiers`] carries for the buffer. So a new press of `Shift` costs
/// **four** reads of the asynchronous key state instead of seven, and the rule reads the same
/// answer bit for bit: `VK_MENU` is held exactly when either `Alt` is, `Win` has no combined code
/// and is asked on both sides as before, and `Shift` was never part of the question.
///
/// # NFR-01
///
/// With the seven reads, the volley of the bench (`--experiment-latency --shift --trigger
/// double_tap`) put p99 of the callback at 158.1 µs against the 100 of NFR-01 (159.24); the
/// figures after this task are in its report (`reports\ITOG-E97.md`).
///
/// The combination of task T-93-1 keeps [`held_modifiers`]: it compares the whole set, `Shift`
/// included, and asks it once, on the first press of its key.
fn held_command_modifiers() -> u16 {
    command_set(read_key_state)
}

/// One read of the asynchronous key state — the reader [`held_command_modifiers`] gives
/// [`command_set`].
fn read_key_state(vk: u16) -> i16 {
    // SAFETY: the invariants are the ones `emergency_modifiers_held` states above, and they hold
    // identically here — the call takes a virtual-key code by value, returns a `SHORT`, touches no
    // memory of ours, cannot block and is callable from inside a hook callback, which is where
    // this runs.
    unsafe { GetAsyncKeyState(i32::from(vk)) }
}

/// The set of `Ctrl`, `Alt` and `Win` that `read` reports — task T-97-2.
///
/// `read` answers the asynchronous state of one virtual key ([`read_key_state`] on the product's
/// path) and is asked exactly four times — `VK_CONTROL`, `VK_MENU`, `VK_LWIN`, `VK_RWIN`, in that
/// order — apart so that a test counts the reads and states the keyboard. The bits are the ones
/// [`held_set`] gives the same keys, and no others: [`MOD_SHIFT`] is never in the answer.
pub fn command_set(mut read: impl FnMut(u16) -> i16) -> u16 {
    let ctrl = read(VK_CONTROL.0);
    let alt = read(VK_MENU.0);
    let win_left = read(VK_LWIN.0);
    let win_right = read(VK_RWIN.0);

    let mut set = 0;

    if is_held(ctrl) {
        set |= MOD_CTRL;
    }
    if is_held(alt) {
        set |= MOD_ALT;
    }
    if is_held(win_left) || is_held(win_right) {
        set |= MOD_WIN;
    }

    set
}

/// Whether the machine's `CapsLock` is **on** — the Win32 half of task T-13-4.
///
/// Handed to module `buffer` through [`crate::buffer::set_caps_lock`], which names the five
/// points that ask and why each of them has to.
///
/// # `GetKeyState` here, where every other reader of this module uses `GetAsyncKeyState`
///
/// The two answer different questions and only one of them is asked here. `GetAsyncKeyState`
/// reports whether a key is **held down at this instant**; its low bit means "was pressed since
/// the last call", which depends on who called before us and is not a toggle. `CapsLock` is not
/// a held key at all — what matters is the **toggle**, the same bit the keyboard's light shows,
/// and `GetKeyState`'s low bit is the only reading of it Win32 offers.
///
/// ⚠ **That is why every caller must be on the input thread.** `GetKeyState` answers from the
/// calling thread's own input state, so asking it on the UI or watcher thread would describe a
/// queue that has nothing to do with typing. The rule is enforced by construction rather than by
/// discipline: [`crate::buffer::set_caps_lock`] calls this **inside** `buffer::with`, and the
/// typing buffer is a thread-local of the input thread and of no other (section 6.3).
///
/// # NFR-01 to NFR-05 — where the boundary runs
///
/// **This is never called from the hook callback**, and nothing in task T-13-4 may put it there:
/// the callback is allowed no new call of any kind, and this is a system call. Its callers are
/// [`install`] and the message loop of the input thread. The callback's own reading of modifiers
/// is [`physical_modifiers`] above and is unchanged.
///
/// # NFR-13
///
/// There is no return value to check. `GetKeyState` answers a `SHORT` that is the state itself;
/// it has no failure value, sets no last error and cannot report one — a virtual-key code
/// outside the table simply reads as "up and untoggled". So the value is used whole, and the
/// absence of a check is this paragraph rather than an oversight.
pub fn caps_lock_on() -> bool {
    // SAFETY: the invariants are the ones `emergency_modifiers_held` states above and they hold
    // identically here — the call takes a virtual-key code by value, returns a `SHORT`, touches
    // no memory of ours, allocates nothing and cannot block. It reads the calling thread's input
    // state, which is why the callers are the ones documented above.
    let state = unsafe { GetKeyState(i32::from(VK_CAPITAL.0)) };

    // The **low** bit is the toggle — the keyboard's light. The high bit would be "held down
    // right now", which is a different question and not the one seeding asks.
    state & 1 != 0
}

/// FR-96: release the keyboard and end the process, in that order.
///
/// The order is the requirement. Unhooking first means that whatever happens to the
/// termination afterwards, the machine has its keyboard back — which is the entire purpose of
/// FR-96 and the reason §4.11 of SPEC exists.
///
/// `TerminateProcess` and not `ExitProcess`: this runs inside the hook callback, called by
/// the system, and `ExitProcess` would run the loader's detach path from that context.
/// Nothing is cleaned up on the way out, and that is the trade FR-96 makes explicitly —
/// "немедленное снятие всех хуков и завершение процесса" — with one exception since task T-95-6:
/// a setting of Windows this program changed, the shortcut of the sticky keys, is given back
/// after the hook is off (решение 159.25). The tray icon can be left behind as
/// a ghost until the shell next repaints the notification area; that is a cosmetic price for
/// a guaranteed escape, and the user pressing this combination has a worse problem.
///
/// # ⭐ The process ends right after the callback returns — stage E111, task T-111-8 (Q-206-3)
///
/// "Комбинация подавляется" takes a return of the callback, and a process ended inside the callback
/// never returns: the system gave `F12` to the window after all (Test_VM, Notepad: `X ghbdtn` became
/// `X ghbdt6E`, 3 of 3, its own hex shortcut). So the ending is handed to [`exit_thread`], parked in
/// advance, and the callback returns [`SUPPRESS`].
///
/// ⛔ **FR-96 outranks this.** The thread waits on nothing but the kernel: not on the UI thread,
/// not on a message, not on a file, so a hung main thread stops it no more than it stopped the old
/// order. No thread to hand to — it could not be started — is the old order: the process ends here.
fn emergency_exit() {
    uninstall();

    // ⭐ **Task T-95-6, решение 159.25 — the one thing FR-96 puts back.** The shortcut of the
    // sticky keys of Windows, if the double press took it: the bench and the delivery scripts end
    // the program this way, and a person who reaches for this combination should not be left
    // without five presses of `Shift` until the session ends. After the hook is off — the
    // keyboard is already the system's, so the callback's budget (NFR-01) is no longer at stake —
    // and without a line of the journal (NFR-05).
    crate::sticky::give_back_quietly();

    match EXIT_THREAD.get() {
        Some(thread) => {
            EXIT_ASKED.store(true, Ordering::Release);
            thread.unpark();
        }
        None => terminate_now(),
    }
}

/// Ends this process with the exit code of FR-96 — the one `TerminateProcess` of the program.
fn terminate_now() {
    // SAFETY: `GetCurrentProcess` returns the process pseudo-handle, a constant that names
    // the calling process, needs no closing and cannot be invalid. `TerminateProcess` on it
    // is the documented way for a process to end itself immediately; it takes an exit code by
    // value and dereferences nothing.
    if unsafe { TerminateProcess(GetCurrentProcess(), EXIT_EMERGENCY) }.is_err() {
        // NFR-13: examined, and recorded without journalling — NFR-05. There is nothing else to
        // be done: the hook is already gone.
        EMERGENCY_TERMINATE_FAILED.store(true, Ordering::Relaxed);
    }
}

/// The thread that ends the process for FR-96 — task T-111-8. Started before the hook exists.
static EXIT_THREAD: OnceLock<Thread> = OnceLock::new();

/// FR-96 was pressed. Written once, by the callback.
static EXIT_ASKED: AtomicBool = AtomicBool::new(false);

/// What the callback gets to return through the kernel before the process ends: the suppression is
/// taken when it has returned. A spin and not a sleep: a `Sleep` of one millisecond can take a whole
/// tick of the system timer, 15.6 ms, and FR-96 must not end later than it did (18.8…22.2 ms from the
/// key on Test_VM, of which this is 0.5).
const EXIT_GRACE: Duration = Duration::from_micros(500);

/// Parks until FR-96 is pressed, lets the callback return, ends the process.
fn exit_thread() {
    while !EXIT_ASKED.load(Ordering::Acquire) {
        std::thread::park();
    }

    let asked = Instant::now();

    while asked.elapsed() < EXIT_GRACE {
        std::hint::spin_loop();
    }

    terminate_now();
}

/// Starts [`exit_thread`] once. A thread that cannot be started is no failure of [`install`]:
/// [`emergency_exit`] then keeps the old order.
fn arm_the_exit_thread() {
    if EXIT_THREAD.get().is_some() {
        return;
    }

    if let Ok(handle) = std::thread::Builder::new()
        .name("fr96-exit".to_owned())
        .stack_size(64 * 1024)
        .spawn(exit_thread)
    {
        let _ = EXIT_THREAD.set(handle.thread().clone());
    }
}

// ---------------------------------------------------------------------------------------
// FR-99 — the fail-safe callback
// ---------------------------------------------------------------------------------------

/// Runs the decision under `catch_unwind` — FR-99.
///
/// Present only in a build that unwinds. See the sibling definition below for why that is a
/// `cfg` on the panic strategy rather than on `debug_assertions`.
#[cfg(panic = "unwind")]
fn guarded_decision(key: KeyEvent) -> Outcome {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    IN_CALLBACK.with(|flag| flag.set(true));

    // `AssertUnwindSafe` is the truth here rather than a promise: the only state the closure
    // touches is the thread-local `Cell` of FR-08 and a handful of atomics, all of which are
    // plain values with no invariant that a half-finished update could break. The worst a
    // panic can leave behind is a stale "the hotkey is down", and the very next release, or
    // the fail-safe transition itself, clears it.
    let outcome = catch_unwind(AssertUnwindSafe(|| decide_here(key)));

    IN_CALLBACK.with(|flag| flag.set(false));

    match outcome {
        Ok(outcome) => {
            // "Три подряд, а не три за всё время": every callback that returns normally puts
            // the streak back to zero.
            CONSECUTIVE_PANICS.store(0, Ordering::Relaxed);
            outcome
        }

        Err(payload) => {
            // SEC-01, SEC-07. The payload is dropped **unread**: it is the one object in this
            // program that could have been built next to a key code, and formatting it, or
            // even looking at it, is exactly what those two requirements forbid.
            drop(payload);

            count_callback_panic();

            // FR-99: "весь ввод пропускается без обработки". A stroke the program failed to
            // think about must still reach the application.
            Outcome::PASS
        }
    }
}

/// Runs the decision — the `panic = "abort"` build.
///
/// The Release profile of section 3.2 sets `panic = "abort"`, and under it a panic inside the
/// callback ends the process before any recovery could run: `catch_unwind` catches nothing,
/// three panics in a row cannot happen, and the counter, the streak and the transition would
/// all be code that can never execute.
///
/// So the guard is selected on `cfg(panic = ...)` — the actual panic strategy — and not on
/// `cfg(debug_assertions)`. The difference matters: keying on the profile would leave the
/// machinery compiled into any Release build that unwinds and would break `cargo test`, which
/// unwinds while `debug_assertions` is on. Keying on the strategy states the real
/// precondition, and it is what keeps FR-99 from leaving a single line of unreachable code —
/// or a single `#[allow(dead_code)]` — in the shipped binary. Acceptance point 29.
#[cfg(not(panic = "unwind"))]
fn guarded_decision(key: KeyEvent) -> Outcome {
    decide_here(key)
}

/// Counts one panic and trips the fail-safe if FR-99's threshold has been passed.
#[cfg(panic = "unwind")]
fn count_callback_panic() {
    let streak = CONSECUTIVE_PANICS
        .fetch_add(1, Ordering::Relaxed)
        .saturating_add(1);

    // FR-99, "более трёх раз подряд": strictly more than three, so this fires on the fourth.
    // `swap` makes the transition happen once however many panics follow it.
    if streak > MAX_CONSECUTIVE_PANICS && !FAIL_SAFE.swap(true, Ordering::Relaxed) {
        signal_fail_safe();
    }
}

/// Asks the UI thread to show the "приостановлена" icon of FR-99.
#[cfg(panic = "unwind")]
fn signal_fail_safe() {
    let raw = crate::app::ui_window_raw();

    if raw == NO_HANDLE {
        // The UI thread has no window — it has not created one yet, or it is already gone. In
        // both cases there is no icon to change and nothing to report.
        return;
    }

    // SAFETY: `raw` was published by `app::Window::create` from a handle `CreateWindowExW`
    // returned, and is cleared before that window is destroyed, so it names either a live
    // window of this process or `NO_HANDLE`, which was filtered out above. `PostMessageW`
    // queues the message and returns; it dereferences neither parameter, both of which are
    // zero, and it does not block — which is what makes it callable from here (NFR-04).
    let posted = unsafe {
        PostMessageW(
            Some(HWND(raw as *mut c_void)),
            WM_APP_FAIL_SAFE,
            WPARAM(0),
            LPARAM(0),
        )
    };

    if posted.is_err() {
        POST_FAILURES.fetch_add(1, Ordering::Relaxed);
    }
}

thread_local! {
    /// Whether this thread is inside the guarded region of the callback right now.
    ///
    /// Read by the panic hook of FR-98, which runs on the panicking thread and has to tell a
    /// panic FR-99 is about to absorb from one that means the program is finished. Without
    /// it the panic hook would ask the whole process to shut down on the first panic in the
    /// callback and FR-99 — "программа остаётся запущенной" — could never be satisfied.
    #[cfg(panic = "unwind")]
    static IN_CALLBACK: Cell<bool> = const { Cell::new(false) };
}

/// Whether the panic now unwinding is one FR-99 will absorb.
///
/// The panic hook of FR-98 asks this first: when the answer is yes it returns without
/// removing the hook and without asking the process to come down, because the callback is
/// about to catch the panic, count it and pass the stroke through.
#[cfg(panic = "unwind")]
pub fn panic_is_absorbed() -> bool {
    IN_CALLBACK.with(Cell::get)
}

/// Whether the panic now unwinding is one FR-99 will absorb — the `panic = "abort"` build.
///
/// Always false: nothing is unwinding, the process is already on its way down, and FR-98's
/// duty to release the keyboard is the only thing left that matters.
#[cfg(not(panic = "unwind"))]
pub fn panic_is_absorbed() -> bool {
    false
}

// ---------------------------------------------------------------------------------------
// Fault injection for the acceptance run — SEC-04a, feature `testing`
// ---------------------------------------------------------------------------------------

/// Raises a panic inside the hook callback on demand, so that FR-98 and FR-99 can be
/// *demonstrated* rather than asserted.
///
/// # Why this exists
///
/// FR-98 and FR-99 are two of the four conditions the user's decision on question 18 of
/// `DECISIONS.md` makes a precondition of running this program at all. Neither can be
/// exercised from outside a finished binary: SEC-04 removes every inter-process entry point
/// on purpose, so there is no way to ask the program to panic, and a safety mechanism nobody
/// has ever seen work is exactly the kind of thing §4.11 of SPEC was written about.
///
/// It is compiled **only** under the cargo feature `testing`, which SEC-04a defines for this
/// purpose — automating the acceptance checks of §11.5 — and which is absent from the Release
/// configuration; acceptance criterion 8 of §13 of SPEC checks that the shipped binary carries
/// no trace of the feature.
///
/// # SEC-01, SEC-07
///
/// The panic message is a fixed literal. It carries no virtual-key code, no scan code, no
/// character and nothing derived from one, and the key that armed the fault is compared
/// against but never formatted. That is the same rule the rest of the module lives by, and it
/// is stated here because this is the one place in the program that raises a panic on purpose.
#[cfg(feature = "testing")]
mod fault {
    use std::sync::atomic::{AtomicU32, Ordering};

    use std::sync::atomic::AtomicBool;

    /// Environment variable naming the virtual-key code that raises the fault, in decimal.
    ///
    /// Panics **inside** the callback, which is the case FR-99 absorbs.
    const FAULT_ENV_VAR: &str = "LANGSW_TESTING_PANIC_ON_VK";

    /// Environment variable that makes the hotkey handoff panic instead.
    ///
    /// Panics **outside** the callback, on the input thread's message loop, which is the case
    /// FR-99 does *not* absorb and FR-98 therefore has to handle: remove the hook, then let
    /// the process go down. The two faults are separate variables because they exercise two
    /// different requirements and the difference between them is exactly which one is being
    /// tested.
    const HANDOFF_FAULT_ENV_VAR: &str = "LANGSW_TESTING_PANIC_ON_HANDOFF";

    /// Value meaning "no fault armed". Zero is not a virtual-key code.
    const DISARMED: u32 = 0;

    /// The armed key, read once at installation and never again.
    static PANIC_ON_VK: AtomicU32 = AtomicU32::new(DISARMED);

    /// Whether the hotkey handoff is armed.
    static PANIC_ON_HANDOFF: AtomicBool = AtomicBool::new(false);

    /// Reads the environment once, from [`super::install`].
    ///
    /// Called at installation and not from the callback: NFR-05 forbids the callback to touch
    /// the environment, and NFR-08 would not survive it either.
    pub fn arm_from_environment() {
        let armed = std::env::var(FAULT_ENV_VAR)
            .ok()
            .and_then(|raw| raw.trim().parse::<u32>().ok())
            .unwrap_or(DISARMED);

        PANIC_ON_VK.store(armed, Ordering::Relaxed);

        PANIC_ON_HANDOFF.store(
            std::env::var(HANDOFF_FAULT_ENV_VAR).is_ok(),
            Ordering::Relaxed,
        );
    }

    /// Panics if the hotkey handoff is armed — the FR-98 case.
    pub fn panic_if_handoff_armed() {
        if PANIC_ON_HANDOFF.load(Ordering::Relaxed) {
            // SEC-01, SEC-07: a literal, as above.
            panic!("langsw: injected test fault on the hotkey handoff");
        }
    }

    /// Panics if `vk` is the armed key. One relaxed load otherwise.
    pub fn panic_if_armed(vk: u16) {
        let armed = PANIC_ON_VK.load(Ordering::Relaxed);

        if armed != DISARMED && armed == u32::from(vk) {
            // SEC-01, SEC-07: a literal. Nothing about the stroke reaches this string, and
            // nothing about the stroke may ever be added to it.
            panic!("langsw: injected test fault inside the hook callback");
        }
    }
}

// ---------------------------------------------------------------------------------------
// QPC instrumentation of the callback — criterion 2 of §13, task T-10-1. Feature `testing`.
// ---------------------------------------------------------------------------------------

/// Measures the wall time of [`keyboard_hook_proc`], entry to exit, on every invocation.
///
/// Criterion 2 of §13, word for word: «Задержка callback хука измеряется
/// `QueryPerformanceCounter` на выборке не менее 10 000 нажатий». This module is that
/// measurement. It is compiled **only** under the cargo feature `testing` — the same terms as
/// [`fault`] and for the same reason: the shipped Release configuration carries no trace of
/// it, and acceptance criterion 8 of §13 verifies that. No environment variable arms it
/// (decision Р-53: the five-string list is closed); it is always on in a `testing` build and
/// nonexistent in every other.
///
/// # The instrument obeys the NFRs it measures
///
/// NFR-01 to NFR-05 are properties of the callback, so anything added to the callback must
/// hold them too, or the measurement poisons the measured:
///
/// * **No allocation (NFR-03).** The histogram is a `static` array of fixed cells; the probe
///   is one `i64` on the callback's stack. Nothing is boxed, grown or formatted.
/// * **No blocking (NFR-04).** Two relaxed atomic RMWs per sample — `fetch_add` on one cell,
///   `fetch_max` on the maximum — and nothing that can wait.
/// * **No I/O, no journalling (NFR-05).** `QueryPerformanceCounter` is not I/O: it is a leaf
///   read of the counter the kernel maps into every process — no handle, no file, no
///   syscall that can block. The pair of calls costs **≈ 22 ns on this machine** (measured
///   by T-10-1's microbenchmark, 10⁷ pairs), which is the price the instrument adds to a
///   callback whose budget is 100 µs — one part in four and a half thousand.
/// * **Failure is examined (NFR-13).** Both QPC results are checked; a failed read discards
///   the sample into [`DISCARDED`] rather than fabricating a zero.
///
/// # What one sample is
///
/// One invocation of the callback, whatever path it took — the forwarding of a foreign
/// `code`, a suppressed hotkey, an ordinary recorded stroke, an absorbed panic. Down and up
/// edges are two invocations and therefore two samples. The histogram is **one common
/// sample**: strokes the conversion recorded and strokes that passed by are not separated,
/// because separating them would put a classification branch on the instrumented path and
/// grow the instrument beyond what the criterion asks. Stated plainly for the report of
/// T-10-1, which the task requires to say so.
///
/// # Units
///
/// Cells are one QPC tick wide. The system's tick on this machine is 100 ns
/// (`QueryPerformanceFrequency` = 10 MHz, measured); the conversion to nanoseconds happens
/// in [`callback_latency`], outside the callback, against the frequency read at that moment
/// — the callback itself never multiplies or divides. A sample beyond the last cell lands
/// *in* the last cell, so a percentile that reaches it reads as the range's edge while
/// [`MAX_TICKS`] keeps the exact maximum unclamped.
///
/// # SEC-01, SEC-07
///
/// A duration and a count. No virtual key, no scan code and nothing derived from one enters
/// this module: the probe is constructed before the stroke is even read out of `lparam` and
/// its drop knows only the clock.
#[cfg(feature = "testing")]
mod profile {
    use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

    /// Cells of the histogram, one QPC tick each — 819.2 µs of range at the measured 10 MHz.
    ///
    /// Sized from the requirement, not from hope: NFR-01 puts p99 under 100 µs, so a range
    /// eight times that keeps every percentile the verdicts need inside exact cells, and
    /// only the absolute maximum — which [`MAX_TICKS`] carries exactly — could ever pass it.
    const CELLS: usize = 8192;

    /// Sentinel in [`Probe::start`]: the entry read failed, the sample must be discarded.
    ///
    /// `i64::MIN` is not a value `QueryPerformanceCounter` can return on a running system —
    /// the counter starts near zero at boot and is documented monotone.
    const NO_START: i64 = i64::MIN;

    /// The fixed cells of criterion 2's histogram. Static: zero allocations (NFR-03).
    ///
    /// `u32` per cell: 2³² samples of one duration is over a day of continuous 40 000-a-second
    /// typing, and the acceptance run is ten thousand.
    static HISTOGRAM: [AtomicU32; CELLS] = [const { AtomicU32::new(0) }; CELLS];

    /// The exact maximum, in ticks, unclamped — NFR-02's number.
    static MAX_TICKS: AtomicU64 = AtomicU64::new(0);

    /// Samples thrown away because a QPC read failed — NFR-13: examined and recorded, in an
    /// atomic and not in a journal (NFR-05), the same terms as [`super::POST_FAILURES`].
    /// Never observed non-zero; kept because a discarded sample that left no trace would be
    /// a hole in a measurement whose whole point is to be trusted.
    static DISCARDED: AtomicU32 = AtomicU32::new(0);

    /// The stack half of the instrument: QPC at construction, QPC and one histogram cell at
    /// drop. Dropping at the end of [`super::keyboard_hook_proc`]'s body is what makes every
    /// return path — forward, suppress, pass — one sample without a line at each `return`.
    pub(super) struct Probe {
        start: i64,
    }

    impl Probe {
        /// Reads the entry timestamp. The one call site is the first line of the callback.
        #[inline]
        pub(super) fn begin() -> Self {
            let mut start = 0i64;

            // SAFETY: `QueryPerformanceCounter` writes one `i64` through the pointer to a
            // live local and touches nothing else of ours. It reads the counter page the
            // kernel maps read-only into every process: no handle, no blocking, callable
            // from any context including a hook callback (NFR-04, NFR-05).
            let started = unsafe { QueryPerformanceCounter(&mut start) };

            Self {
                start: if started.is_ok() { start } else { NO_START },
            }
        }
    }

    impl Drop for Probe {
        fn drop(&mut self) {
            if self.start == NO_START {
                DISCARDED.fetch_add(1, Ordering::Relaxed);
                return;
            }

            let mut end = 0i64;

            // SAFETY: identical to the read in `begin`, and for the identical reason.
            if unsafe { QueryPerformanceCounter(&mut end) }.is_err() {
                DISCARDED.fetch_add(1, Ordering::Relaxed);
                return;
            }

            // Monotone by documentation; a negative difference would mean the clock went
            // backwards and is discarded rather than recorded as an enormous unsigned value.
            match u64::try_from(end.wrapping_sub(self.start)) {
                Ok(ticks) => record_callback_ticks(ticks),
                Err(_) => {
                    DISCARDED.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    }

    /// Records one sample, in ticks. Two relaxed RMWs; the whole of the recording path.
    ///
    /// `pub` for one reason: `tests\hook.rs` drives the histogram with a **known**
    /// distribution and asserts the percentiles below against arithmetic, which no real
    /// keyboard can do deterministically. The callback's [`Probe`] funnels through here, so
    /// the test exercises the very path the measurement uses.
    pub fn record_callback_ticks(ticks: u64) {
        MAX_TICKS.fetch_max(ticks, Ordering::Relaxed);

        let cell = usize::try_from(ticks).map_or(CELLS - 1, |t| t.min(CELLS - 1));
        HISTOGRAM[cell].fetch_add(1, Ordering::Relaxed);
    }

    /// One reading of the instrument, in nanoseconds — what the SEC-04a channel publishes.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct CallbackLatency {
        /// Callback invocations measured so far. Criterion 2 wants at least 10 000.
        pub samples: u64,
        /// Median, as the upper bound of its cell — never understated.
        pub p50_ns: u64,
        /// 99th percentile on the same terms — the number NFR-01 bounds by 100 µs.
        pub p99_ns: u64,
        /// The exact worst case — the number NFR-02 bounds by 1 ms.
        ///
        /// Exact where the percentiles are cell bounds, so a run whose every sample sits in
        /// one cell can legitimately report `p99_ns` one cell **above** `max_ns`. The two
        /// answer different questions against different ceilings and are never compared with
        /// each other.
        pub max_ns: u64,
    }

    /// Sums the histogram and converts to nanoseconds. Called outside the callback — by the
    /// channel's `snapshot()` and by tests — where cost does not matter.
    ///
    /// Not a consistent cut, on the same terms as `control::snapshot()`: recording continues
    /// while this reads, every cell is monotone, and a percentile can only be nudged upward
    /// by a sample arriving mid-walk. The tick length comes from `QueryPerformanceFrequency`
    /// read here and now — documented constant since boot, so reading it late is reading it
    /// exactly (NFR-13: the result and the zero case are both examined).
    pub fn callback_latency() -> CallbackLatency {
        let empty = CallbackLatency {
            samples: 0,
            p50_ns: 0,
            p99_ns: 0,
            max_ns: 0,
        };

        let mut frequency = 0i64;

        // SAFETY: writes one `i64` through a pointer to a live local; nothing else of ours
        // is touched. Documented to succeed on anything since Windows XP; examined anyway.
        if unsafe { QueryPerformanceFrequency(&mut frequency) }.is_err() || frequency <= 0 {
            return empty;
        }
        let frequency = frequency as u64;

        let samples: u64 = HISTOGRAM
            .iter()
            .map(|cell| u64::from(cell.load(Ordering::Relaxed)))
            .sum();

        if samples == 0 {
            return empty;
        }

        let to_ns = |ticks: u64| ticks.saturating_mul(1_000_000_000) / frequency;

        CallbackLatency {
            samples,
            p50_ns: to_ns(percentile_ticks(samples, 50)),
            p99_ns: to_ns(percentile_ticks(samples, 99)),
            max_ns: to_ns(MAX_TICKS.load(Ordering::Relaxed)),
        }
    }

    /// The upper bound, in ticks, of the cell holding the sample of rank `⌈total·percent/100⌉`.
    ///
    /// The upper bound and not the index: a sample in cell `i` took **at least** `i` and
    /// **less than** `i + 1` ticks, so `i + 1` is the statement "the percentile is under
    /// this", which is the direction a bound checked against a ceiling must round.
    fn percentile_ticks(total: u64, percent: u64) -> u64 {
        let rank = (total * percent).div_ceil(100).max(1);
        let mut cumulative = 0u64;

        for (index, cell) in HISTOGRAM.iter().enumerate() {
            cumulative += u64::from(cell.load(Ordering::Relaxed));

            if cumulative >= rank {
                return index as u64 + 1;
            }
        }

        CELLS as u64
    }
}

#[cfg(feature = "testing")]
pub use profile::{CallbackLatency, callback_latency, record_callback_ticks};

// ---------------------------------------------------------------------------------------
// The callback — NFR-01 to NFR-05
// ---------------------------------------------------------------------------------------

/// The value returned to suppress a stroke: anything non-zero.
const SUPPRESS: LRESULT = LRESULT(1);

/// Whether the key let go of ends a switch of layout by the keys of Windows — [`crate::flags::ends_a_switch_by_keys`]
/// with the modifiers still held, read only for the keys that rule cares about (task T-119-4).
fn flag_release(vk: u16) -> bool {
    if !matches!(vk, 0x10 | 0x11 | 0x12 | 0x20 | 0x5B | 0x5C | 0xA0..=0xA5) {
        return false;
    }

    let held = |key: u16| {
        // SAFETY: reads the asynchronous key state of a virtual key; no memory of ours is touched.
        is_held(unsafe { GetAsyncKeyState(i32::from(key)) })
    };

    crate::flags::ends_a_switch_by_keys(
        vk,
        held(VK_MENU.0),
        held(VK_CONTROL.0),
        held(VK_SHIFT.0),
        held(VK_LWIN.0) || held(0x5C),
    )
}

/// The low-level keyboard hook procedure of FR-01.
///
/// # What this function is allowed to do
///
/// * **NFR-01, p99 under 100 µs, and NFR-02, an absolute ceiling of 1 ms.** Everything on the
///   path is a comparison, a relaxed atomic load, a thread-local read, or one of exactly two
///   Win32 calls — `CallNextHookEx`, which the system requires, and `PostMessageW`, which
///   queues and returns. `GetAsyncKeyState` is reached only when `F12` goes down. Nothing
///   here touches the disk, the registry, COM, or a window of another process.
/// * **NFR-03, zero allocations.** There is no `String`, no `Vec`, no `format!`, no
///   `to_string`, no `Box` and no collection of any kind in this function or in anything it
///   calls on the working path. [`classify`] operates on three `Copy` values.
/// * **NFR-04, no blocking primitives.** No `Mutex`, no `RwLock`, no channel, no `OnceLock`
///   — atomics and a thread-local `Cell`, which block nothing and can be entered from a
///   context that must never wait.
/// * **NFR-05, no I/O and no journalling.** No `println!`, no `eprintln!`, no `dbg!`, no
///   file, and no call into `diag`. Where NFR-13 requires the result of a Win32 call to be
///   examined, it is examined and recorded in an atomic counter.
///
/// A build with the `testing` feature adds exactly one thing to this list: the QPC probe of
/// module [`profile`] — criterion 2 of §13 — which is two counter reads and two relaxed
/// atomics per invocation and holds every property above; the module's documentation argues
/// each. Every build without the feature has no trace of it.
///
/// # Safety
///
/// Called by the system with the arguments of a low-level keyboard hook. Two obligations are
/// the caller's and are met by the system on every documented path: for `code == HC_ACTION`,
/// `lparam` points at a `KBDLLHOOKSTRUCT` that is valid, initialised and properly aligned for
/// the duration of the call; and for any negative `code` the procedure must pass the event on
/// without inspecting it, which is the first thing this body does.
unsafe extern "system" fn keyboard_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // T-10-1, criterion 2 of §13: the probe measures this function entry to exit, recording
    // on drop so that every return path below is one sample. It stands above the FR-96
    // section legitimately: the property that section states — nothing above it can fail,
    // loop or block — still holds, because constructing the probe is one leaf read of the
    // kernel's counter page (≈ 11 ns), with no branch that hangs and no lock. Compiled only
    // under `testing`; the shipped callback starts, as before, at the `code` check.
    #[cfg(feature = "testing")]
    let _probe = profile::Probe::begin();

    // The system's contract, and the precondition of the dereference below: a negative `code`
    // means "do not process this", and `lparam` is then not a `KBDLLHOOKSTRUCT` at all. This
    // is not logic that FR-96 has to come before — it is the condition under which there is a
    // key event to speak of, and skipping it would make the next line unsound.
    if code != HC_ACTION as i32 {
        // SAFETY: forwarding the three arguments unchanged, which is what the documentation
        // requires of a hook that does not handle the event. `None` for the handle asks the
        // system to find the next hook itself, which is the supported form since Windows XP
        // and avoids reading our own handle out of the atomic on a path that must not fail.
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }

    // SAFETY: `code == HC_ACTION`, so by the documented contract of `WH_KEYBOARD_LL` the
    // system has passed a pointer to a `KBDLLHOOKSTRUCT` it owns, fully initialised and
    // aligned, and it keeps that structure alive for the whole of this call. The reference
    // is used for reads only, it does not escape this function — the three fields taken from
    // it are `Copy` scalars — and its lifetime is confined to the borrow below, so it cannot
    // outlive the call. `KBDLLHOOKSTRUCT` is `#[repr(C)]` and matches the system layout,
    // which is what makes the field offsets correct.
    let event = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };

    // `vkCode` is documented to be in 1..=254, so the truncation cannot lose information;
    // `u16` is the width every virtual-key code in this program is carried at.
    let vk = event.vkCode as u16;
    let message = wparam.0 as u32;

    // -----------------------------------------------------------------------------------
    // FR-96 — first, before any other logic, in both build configurations.
    //
    // Nothing above this point can fail, loop or block, which is the property FR-96 needs:
    // an emergency exit standing behind code that can hang is not an emergency exit. There
    // is no `cfg` on it and there must never be one — §4.11 calls it a safeguard for the
    // user, not a debugging aid, and the decision on question 18 of DECISIONS.md makes its
    // presence in both configurations a condition of running the program at all.
    // -----------------------------------------------------------------------------------
    if is_emergency_key(vk, message) && emergency_modifiers_held() {
        emergency_exit();

        // FR-96: "Комбинация подавляется." This return is what swallows the key, and the thread
        // of [`emergency_exit`] ends the process right after it (task T-111-8). It is the last
        // thing the callback ever does: the hook is already gone.
        return SUPPRESS;
    }
    // ----------------------------- end of the FR-96 section ------------------------------

    let Some(edge) = edge_of(message) else {
        // Not one of the four messages `WH_KEYBOARD_LL` is documented to deliver. Passed on
        // untouched rather than guessed at.
        //
        // SAFETY: as for the forwarding call above.
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    };

    // FR-90б, task T-119-4 (решение 208.113): the keys Windows switches layouts with — `Alt+Shift`,
    // `Ctrl+Shift`, `Win+Space` — are let go: the flag re-reads 60 and 300 ms later. With the flag off
    // this is one relaxed load per release; with it on, three key states for the five keys concerned
    // and a post that queues and returns (NFR-01, NFR-04).
    if edge == Edge::Up && crate::flags::is_on() && flag_release(vk) {
        let _ = crate::app::post_to_ui_thread(crate::flags::WM_APP_FLAG_LATER);
    }

    // The whole stroke, read out of `KBDLLHOOKSTRUCT` in one place: the three fields the
    // decision needs and the three the record of FR-04 needs — the scan code, the flags
    // carrying `LLKHF_EXTENDED` of FR-05, and the timestamp FR-12 resolves races against.
    // Six `Copy` scalars into a value on the stack; nothing is allocated and nothing is
    // published anywhere for a later call to pick up (NFR-01, NFR-03).
    //
    // `scanCode` is documented as the scan code of the key and is carried at `u16` throughout
    // this program, which is the width `KEYBDINPUT::wScan` takes it back at (task T-04-1).
    let key = KeyEvent {
        vk,
        edge,
        extra_info: event.dwExtraInfo,
        scan: event.scanCode as u16,
        flags: event.flags.0,
        time: event.time,
    };

    let outcome = guarded_decision(key);

    if outcome.fire_hotkey {
        post_hotkey(WM_APP_HOTKEY);
    }

    // Решение 208.228: the second hotkey, by the same road to its own message.
    if outcome.fire_switch {
        post_hotkey(WM_APP_SWITCH_KEY);
    }

    if outcome.fire_replace {
        post_hotkey(WM_APP_REPLACE_KEY);
    }

    // ⭐ FR-106: the fourth key, «Сменить регистр».
    if outcome.fire_case {
        post_hotkey(WM_APP_CASE_KEY);
    }

    // Решение 208.237 п. 2: both keys of the tap of `Ctrl+Alt` are down — the menu mask, now.
    if outcome.mask_menu {
        post_quiet(WM_APP_MENU_MASK);
    }

    // Stage Э122: a `Shift` held back from a viewer and the key under it — the input thread sends
    // them (section 6.1: nothing is sent from here). Before the probe below: the keys come first.
    if outcome.resend {
        post_quiet(WM_APP_RESEND);
    }

    // FR-21, task T-03-3c. One `PostMessageW` and nothing else, on the same terms as the one
    // above: `classify` decided, this posts. The two are mutually exclusive for a hotkey that is
    // pressed — its key is not a modifier — and since task T-95-1 one stroke costs both: the
    // release of `Shift` that completes a double press, posted in this order, the conversion first.
    if outcome.probe_layout {
        post_layout_probe();
    }

    match outcome.decision {
        Decision::Suppress => SUPPRESS,

        // FR-01: `CallNextHookEx` on every path where the stroke is not suppressed. Omitting
        // it does not merely skip the hooks behind ours — it is how a program silently breaks
        // the keyboard for everything else on the machine.
        //
        // SAFETY: as for the forwarding call above.
        Decision::Pass => unsafe { CallNextHookEx(None, code, wparam, lparam) },
    }
}

/// The decision, against this thread's FR-08 state and the published mode.
///
/// Separate from [`classify`] so that the decision keeps taking its state as arguments and
/// this — the four lines that touch a thread-local and three atomics — is the only thing
/// between it and the system.
fn decide_here(key: KeyEvent) -> Outcome {
    // Inside the guarded region on purpose: FR-98 and FR-99 are only observable if the fault
    // is raised where a real one would be. Compiled out of every build that does not ask for
    // the `testing` feature, which the Release configuration does not.
    #[cfg(feature = "testing")]
    fault::panic_if_armed(key.vk);

    let mode = current_mode();

    // ⭐ **Task T-97-2, вопрос 164:** the question about the modifiers is the one the hotkey needs
    // — `Ctrl`, `Alt` and `Win` for the double press of `Shift` (four reads), the whole set for a
    // combination (seven, task T-93-1). Either is asked at most once a stroke, and a letter asks
    // neither (see [`classify`]).
    //
    // Решение 208.228: with two keys the whole set is asked whenever either key is a combination
    // — the combination compares `Shift` too; otherwise a double press or a tap of `Ctrl` asks the
    // four (a tap of `Ctrl` reads its `Shift` from the strokes, see [`tap_stroke`]).
    //
    // Решение 208.237 п. 2: the `Ctrl` in the word of the tap of `Ctrl+Alt` is no combination — the
    // tap asks the four, as a tap of `Ctrl` does.
    let combination = (mode.hotkey_modifiers != 0 && !mode.hotkey_tap)
        || (mode.switch.modifiers != 0 && !mode.switch.tap);
    let taps =
        mode.hotkey_double_tap || mode.hotkey_tap || mode.switch.double_tap || mode.switch.tap;
    let held: fn() -> u16 = if taps && !combination {
        held_command_modifiers
    } else {
        held_modifiers
    };

    HOTKEY_STATE.with(|cell| {
        let mut state = cell.get();
        let outcome = classify(mode, &mut state, key, held, crate::watchdog::mouse_flushes);
        cell.set(state);
        outcome
    })
}

/// Posts [`WM_APP_HOTKEY`] to the input thread's window — the handoff of FR-02.
///
/// # What a failed handoff sounds like — task T-36-4, finding Н40
///
/// The callback does no work itself: it recognises the press, the key is already swallowed
/// (FR-95), and everything that follows is the input thread's. When the handoff fails — no
/// window, or a queue that refused the message — **nothing whatever used to happen**: no
/// replacement, and no sound either, because the sound is FR-100's answer *to an outcome* and the
/// outcome never arrived. To the person at the keyboard that is indistinguishable from a program
/// that has stopped working.
///
/// So a failure answers with the idle tone — one atomic load of the UI window and one
/// `PostMessageW` of [`crate::app::WM_APP_SOUND_IDLE`], on the **failure branches only**: the
/// path where the handoff works gains nothing at all, which is what NFR-01 and NFR-02 are about.
/// The tone is the idle one and deliberately not `WM_APP_SOUND_REFUSED`: a refusal is a decision
/// this program made (a password field, FR-70/FR-84), and a lost press is not a decision — it is
/// a press that did nothing, which is exactly what «нечего конвертировать» sounds like.
///
/// NFR-05: the failure of *that* post is counted in an atomic too, never journalled.
///
/// `message` is [`WM_APP_HOTKEY`] or, since решение 208.228, [`WM_APP_SWITCH_KEY`] — the second key
/// is a press as much as the first, and a lost one sounds and counts the same.
fn post_hotkey(message: u32) {
    let raw = HOTKEY_TARGET.load(Ordering::Relaxed);

    if raw == NO_HANDLE {
        // No window to post to. Recorded rather than ignored (NFR-13); it can only happen
        // between the window being destroyed and the hook being removed.
        POST_FAILURES.fetch_add(1, Ordering::Relaxed);
        LOST_HOTKEYS.fetch_add(1, Ordering::Relaxed);
        answer_lost_hotkey();
        return;
    }

    // SAFETY: `raw` was published by `install` from the handle `CreateWindowExW` returned for
    // the input thread's own message-only window, and that window outlives the hook —
    // `app::serve_window` declares it before the hook guard, so the guard is dropped and the
    // hook removed before the window is destroyed. `PostMessageW` queues the message and
    // returns without dereferencing either parameter, both of which are zero, and without
    // blocking, which is what NFR-01, NFR-02 and NFR-04 require of anything called from here.
    let posted = unsafe {
        PostMessageW(
            Some(HWND(raw as *mut c_void)),
            message,
            WPARAM(0),
            LPARAM(0),
        )
    };

    if posted.is_err() {
        // NFR-13: examined and recorded. NFR-05: recorded in an atomic, not in a journal —
        // this is the callback.
        POST_FAILURES.fetch_add(1, Ordering::Relaxed);
        LOST_HOTKEYS.fetch_add(1, Ordering::Relaxed);
        answer_lost_hotkey();
    }
}

/// Asks the UI thread for the idle tone after a lost press — task T-36-4, finding Н40.
///
/// Reached from the two failure branches of [`post_hotkey`] and from nowhere else. What it is
/// allowed to be is set by NFR-01…NFR-05, and this is the whole of it: **one atomic load and one
/// `PostMessageW`**, no allocation, no lock, no journal, no third Win32 call. The target is the
/// UI thread's window rather than the input thread's, because the input thread is precisely the
/// one that did not receive the handoff; `app::window_proc` answers the message there, and its
/// gate (`is_ui_window`, task T-36-4) lets this post through because it really is aimed at that
/// window.
///
/// A window may not exist — early in start-up, late in shutdown — and then there is nothing to
/// do and nothing to report: the press is already counted in [`LOST_HOTKEYS`]. A refused post is
/// counted in [`POST_FAILURES`] with the rest (NFR-13), and the press it belonged to is not
/// counted twice.
fn answer_lost_hotkey() {
    let ui = crate::app::ui_window_raw();

    if ui == NO_HANDLE {
        return;
    }

    // SAFETY: `ui` is the value `app` published for the UI thread's own window out of the
    // register of section 6.1, converted back exactly as `app::ui_window_raw` documents.
    // `PostMessageW` queues the message and returns without dereferencing either parameter —
    // both are zero — and without blocking, which is what NFR-01, NFR-02 and NFR-04 require of
    // anything called from the callback. A window destroyed between the load and this call makes
    // the post fail, which is the branch below, not undefined behaviour.
    let posted = unsafe {
        PostMessageW(
            Some(HWND(ui as *mut c_void)),
            crate::app::WM_APP_SOUND_IDLE,
            WPARAM(0),
            LPARAM(0),
        )
    };

    if posted.is_err() {
        // NFR-13: examined and recorded, in an atomic and not in a journal (NFR-05).
        POST_FAILURES.fetch_add(1, Ordering::Relaxed);
    }
}

/// Posts [`crate::watchdog::WM_APP_LAYOUT`] to the input thread's window — **the layout probe
/// of FR-21**, task T-03-3c. See [`is_layout_probe`] for when and why.
///
/// The same window and the same message as the delivery task T-03-3 built: the input thread's
/// message-only window answers `WM_APP_LAYOUT` by re-reading the layout of the foreground
/// window and rebuilding the cache **only if it really changed**. That mechanism is reused
/// whole and is not touched — this adds a second occasion to ask, not a second way to answer.
///
/// Written here rather than as a call to `app::post_to_input_thread`, which does the same thing
/// for module `watchdog`, for one reason: this runs inside the hook callback, and a failure has
/// to end in an atomic counter (NFR-05, NFR-13) rather than in whatever `app` reports a
/// non-critical error through. It is one atomic load and one `PostMessageW`, which is the whole
/// of what NFR-01 to NFR-05 permit on this path.
///
/// The message carries no parameters — SEC-01 and SEC-07: a keystroke must never travel in a
/// window message, and this one says only "the layout may have moved", never which key moved
/// it. SEC-05: any process at the same integrity level can post it, and all that buys the
/// sender is a re-read of the system's own layout list into memory of ours.
fn post_layout_probe() {
    post_quiet(crate::watchdog::WM_APP_LAYOUT);
}

/// One `PostMessageW` of `message` to the input thread's window from the callback, a failure counted
/// and nothing else — the body of [`post_layout_probe`], and of the menu mask of the tap of `Ctrl+Alt`
/// ([`WM_APP_MENU_MASK`], решение 208.237 п. 2): neither answers a lost post with a tone.
fn post_quiet(message: u32) {
    let raw = HOTKEY_TARGET.load(Ordering::Relaxed);

    if raw == NO_HANDLE {
        // No window to post to — the same window and the same window-less window of time as
        // `post_hotkey`, and recorded rather than ignored for the same reason (NFR-13).
        POST_FAILURES.fetch_add(1, Ordering::Relaxed);
        return;
    }

    // SAFETY: identical to `post_hotkey` above, and for the identical reason: `raw` is the
    // handle `install` published for the input thread's message-only window, that window
    // outlives the hook, and `PostMessageW` queues the message and returns without
    // dereferencing either parameter — both are zero — and without blocking (NFR-01, NFR-02,
    // NFR-04).
    let posted = unsafe {
        PostMessageW(
            Some(HWND(raw as *mut c_void)),
            message,
            WPARAM(0),
            LPARAM(0),
        )
    };

    if posted.is_err() {
        // NFR-13: examined and recorded, in an atomic and not in a journal (NFR-05).
        POST_FAILURES.fetch_add(1, Ordering::Relaxed);
    }
}
