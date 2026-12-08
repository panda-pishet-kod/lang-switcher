//! **The third hotkey, «Заменить знаки» — FR-105, stage E124** (решения 208.258…208.260): the file
//! (task T-124-2), and the guard of the stage — the switch off is the program of 1.9.0.

use lang_switcher::settings::{
    self, Buffer, CURRENT_SCHEMA_VERSION, Config, Diagnostics, Exclusions, Feedback, General,
    Hotkey, Layouts, Letters, ReadOutcome, ReplaceHotkey, Replacement, Selection, SwitchHotkey,
};

use serde::{Deserialize, Serialize};

const PAUSE: u16 = 0x13;
const SCROLL: u16 = 0x91;
const F8: u16 = 0x77;
const SHIFT: u16 = 0x10;

/// The file of `body` after the stamp of schema 10, read — a current file.
fn read(body: &str) -> Config {
    let text = format!("schema_version = 10\n\n{body}");
    let (config, outcome) = Config::from_toml_str(&text).expect("the file parses");
    assert_eq!(
        outcome,
        ReadOutcome::Current,
        "a file of schema 10 is current"
    );
    config
}

/// `[replace_hotkey]` switched on with `key`, `modifiers` and `trigger`, after `before`.
fn third(before: &str, key: &str, modifiers: &[&str], trigger: &str) -> Config {
    let modifiers: Vec<String> = modifiers.iter().map(|name| format!("\"{name}\"")).collect();
    read(&format!(
        "{before}[replace_hotkey]\nenabled = true\nkey = \"{key}\"\nmodifiers = [{}]\ntrigger = \
         \"{trigger}\"\n",
        modifiers.join(", ")
    ))
}

// -----------------------------------------------------------------------------------------
// T-124-2 — the file
// -----------------------------------------------------------------------------------------

/// **A file without the section is the switch off, as every file before 2.0.0; the section is
/// always written, and the schema stays 10.**
#[test]
fn a_file_without_the_section_is_off_and_the_schema_stays_ten() {
    assert_eq!(CURRENT_SCHEMA_VERSION, 10, "the third key raises no schema");

    let config = read("[hotkey]\nkey = \"Pause\"\n");
    assert_eq!(config.replace_hotkey, ReplaceHotkey::default());
    assert!(!config.replace_hotkey.enabled, "off by default (208.259)");
    assert_eq!(config.replace_binding(), None);

    let written = Config::default().to_toml_string().expect("it writes");
    assert!(written.contains("[replace_hotkey]"), "{written}");
    let back = Config::from_toml_str(&written).expect("and reads back").0;
    assert_eq!(back, Config::default(), "the round trip");
}

/// **The third key in force** reads as the first does: a key, a combination, the double press of
/// `Shift`, the tap of `Ctrl+Alt`; the switch off keeps the key written, in force nowhere.
#[test]
fn the_third_key_reads_as_the_first_does() {
    assert_eq!(
        third("", "F8", &[], "press").replace_binding(),
        Some((F8, 0))
    );
    assert_eq!(
        third("", "f8", &["ctrl"], "PRESS").replace_binding(),
        Some((F8, lang_switcher::hook::MOD_CTRL)),
        "names in any case, as `[hotkey]`"
    );
    assert_eq!(
        third("", "Shift", &[], "double_tap").replace_binding(),
        Some((SHIFT, lang_switcher::hook::DOUBLE_TAP))
    );
    assert_eq!(
        third("", "LeftAlt", &["Ctrl"], "tap").replace_binding(),
        Some(lang_switcher::hook::CTRL_ALT_TAP)
    );

    let off = read("[replace_hotkey]\nenabled = false\nkey = \"F8\"\n");
    assert_eq!(off.replace_binding(), None, "off: kept, not in force");
    assert_eq!(off.replace_hotkey.key, "F8");
    assert_eq!(off.replace_hotkey.binding(), Some((F8, 0)));

    let none = third("", "", &[], "press");
    assert!(none.replace_hotkey.enabled && !none.replace_hotkey.is_set());
    assert_eq!(none.replace_binding(), None, "on, «не задана»");
}

/// **A third key that is no good is no key — never `Pause`**: an unknown name, a lone `Ctrl` (the
/// second key's alone, 208.228), the main key of the first key or of the second in force.
#[test]
fn a_third_key_that_is_no_good_is_no_key() {
    for (config, why) in [
        (third("", "Wobble", &[], "press"), "an unknown name"),
        (third("", "F8", &["Hyper"], "press"), "an unknown modifier"),
        (
            third("", "RightCtrl", &[], "tap"),
            "a lone Ctrl is the second key's",
        ),
        (third("", "LeftCtrl", &[], "tap"), "either side"),
        (
            third("", "F8", &[], "double_tap"),
            "a double press is Shift's",
        ),
        (third("", "Pause", &[], "press"), "the first key's main key"),
        (
            third("", "Pause", &["Shift"], "press"),
            "Shift+Pause beside Pause",
        ),
        (
            third("[hotkey]\nkey = \"Wobble\"\n", "Pause", &[], "press"),
            "the first key as published: Pause for a name nobody knows",
        ),
        (
            third(
                "[hotkey]\nkey = \"Shift\"\ntrigger = \"double_tap\"\n",
                "Shift",
                &[],
                "double_tap",
            ),
            "two double presses",
        ),
        (
            third(
                "[switch_hotkey]\nenabled = true\nkey = \"ScrollLock\"\n",
                "ScrollLock",
                &["Ctrl"],
                "press",
            ),
            "the second key's main key, in force",
        ),
    ] {
        assert_eq!(config.replace_binding(), None, "{why}");
    }

    // The second key in the mode of one key is in force nowhere, and holds nothing.
    let one = third(
        "[switch_hotkey]\nenabled = false\nkey = \"ScrollLock\"\n",
        "ScrollLock",
        &[],
        "press",
    );
    assert_eq!(one.replace_binding(), Some((SCROLL, 0)));
    assert_ne!(one.replace_binding(), Some((PAUSE, 0)));
}

/// **The parse of 1.9.0, frozen** — the top of `Config` as `v1.9.0:src/config.rs` has it, field for
/// field: no `deny_unknown_fields`, every section `#[serde(default)]`. The sections themselves are the
/// types of today, which stage E124 does not change (the guard below holds the frozen copy to every
/// section of today but the new one).
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct ConfigOf190 {
    #[serde(default)]
    schema_version: u32,
    #[serde(default)]
    general: General,
    #[serde(default)]
    hotkey: Hotkey,
    #[serde(default)]
    switch_hotkey: SwitchHotkey,
    #[serde(default)]
    layouts: Layouts,
    #[serde(default)]
    replacement: Replacement,
    #[serde(default)]
    selection: Selection,
    #[serde(default)]
    buffer: Buffer,
    #[serde(default)]
    exclusions: Exclusions,
    #[serde(default)]
    feedback: Feedback,
    #[serde(default)]
    diagnostics: Diagnostics,
    #[serde(default)]
    letters: Letters,
}

/// The document of `config` without its section `[replace_hotkey]` — and, since stage E127, without
/// `[case_hotkey]` either: a section 1.9.0 does not know as well, always written (its own guard —
/// `tests\case_key.rs`).
fn without_the_third(text: &str) -> String {
    let mut text = text.to_owned();

    for header in ["[replace_hotkey]", "[case_hotkey]"] {
        let start = text.find(header).expect("the section is written");
        let end = text[start + 1..]
            .find("\n[")
            .map_or(text.len(), |next| start + 1 + next + 1);
        text = format!("{}{}", &text[..start], &text[end..]);
    }

    text
}

/// **A build of 1.9.0 reads a file of 2.0.0 with the third key on, refuses nothing, and sees the
/// same configuration in every section it knows** (T-124-2: «старые версии файл с новыми полями
/// читают без отказа — проверить тестом с замороженной копией разбора 1.9.0»). Its stamp is the
/// stamp 1.9.0 writes, so the file is current there, not newer: no quarantine, no refusal to write.
/// The price, written in the report: its next write drops the section — the third key is lost on a
/// way back, nothing else.
#[test]
fn a_build_of_1_9_0_reads_the_file_of_the_third_key_without_a_refusal() {
    let config = Config {
        hotkey: Hotkey::double_shift(),
        switch_hotkey: SwitchHotkey {
            enabled: true,
            key: "ScrollLock".to_owned(),
            ..SwitchHotkey::default()
        },
        replace_hotkey: ReplaceHotkey {
            enabled: true,
            key: "F8".to_owned(),
            modifiers: vec!["Ctrl".to_owned()],
            trigger: "press".to_owned(),
        },
        ..Config::default()
    };
    let text = config.to_toml_string().expect("it writes");
    assert!(text.contains("[replace_hotkey]") && text.contains("\"F8\""));

    let old: ConfigOf190 = toml::from_str(&text).expect("1.9.0 parses the file of 2.0.0");
    assert_eq!(
        old.schema_version, CURRENT_SCHEMA_VERSION,
        "current there too"
    );
    assert_eq!(old.hotkey, config.hotkey);
    assert_eq!(old.switch_hotkey, config.switch_hotkey);
    assert_eq!(old.general, config.general);
    assert_eq!(old.letters, config.letters);

    // The frozen copy knows every section of today but the new one: what it writes back is the
    // file of today without `[replace_hotkey]`, byte for byte — so nothing here is a section the
    // copy lacks.
    let again = toml::to_string(&old).expect("1.9.0 writes it back");
    assert_eq!(again, without_the_third(&text));
    assert!(
        !again.contains("replace_hotkey"),
        "the price: the section is dropped"
    );

    // And today's build reads what 1.9.0 wrote back: the third key off, as a file before it.
    let back = Config::from_toml_str(&again).expect("it reads").0;
    assert_eq!(back.replace_hotkey, ReplaceHotkey::default());
    assert_eq!(back.hotkey, config.hotkey);
    assert_eq!(settings::CURRENT_SCHEMA_VERSION, 10);
}

// -----------------------------------------------------------------------------------------
// T-124-3 — the key in the hook, its publication, its capture; the guard of the stage
// -----------------------------------------------------------------------------------------

use lang_switcher::hook::{
    self, Decision, Edge, HotkeyState, KeyEvent, MOD_CTRL, Mode, Outcome, SwitchKey,
};
use lang_switcher::settings::{
    CaptureEvent, CaptureSession, CaptureStep, CaptureTarget, Modifiers, Refusal,
};

use std::sync::{Mutex, MutexGuard};

const LSHIFT: u16 = 0xA0;
const LCONTROL: u16 = 0xA2;
const RCONTROL: u16 = 0xA3;
const LMENU: u16 = 0xA4;

/// The words of the hook are one per process: the tests of this file that publish take turns.
static PUBLICATION: Mutex<()> = Mutex::new(());

fn publishing() -> MutexGuard<'static, ()> {
    PUBLICATION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Armed, healthy, `Pause` as the first key, no second — and `replace` as the third.
fn with_third(replace: (u16, u16)) -> Mode {
    Mode {
        active: true,
        fail_safe: false,
        hotkey_vk: PAUSE,
        hotkey_modifiers: 0,
        hotkey_double_tap: false,
        hotkey_tap: false,
        hotkey_yields: false,
        viewer_in_front: false,
        switch: SwitchKey::NONE,
        replace: SwitchKey::from_word(replace.0, replace.1),
        case: SwitchKey::NONE,
    }
}

/// One stroke of the hand through the decision, `held` the modifiers held, no mouse button.
fn stroke(
    mode: Mode,
    state: &mut HotkeyState,
    vk: u16,
    down: bool,
    time: u32,
    held: u16,
) -> Outcome {
    let key = KeyEvent {
        vk,
        edge: if down { Edge::Down } else { Edge::Up },
        extra_info: 0,
        scan: 0,
        flags: 0,
        time,
    };
    hook::classify(mode, state, key, || held, || 0)
}

/// Which messages an outcome posts: (first, second, third).
fn fired(outcome: Outcome) -> (bool, bool, bool) {
    (
        outcome.fire_hotkey,
        outcome.fire_switch,
        outcome.fire_replace,
    )
}

/// **A third key that is pressed** fires its own message and nothing else, once a hold (FR-08), is
/// swallowed with its repeats and its release (FR-95) — and `Pause` stays the first key's.
#[test]
fn the_third_key_fires_its_own_message_once_a_hold() {
    let mode = with_third((F8, 0));
    let mut state = HotkeyState::default();

    let press = stroke(mode, &mut state, F8, true, 0, 0);
    assert_eq!(press.decision, Decision::Suppress);
    assert_eq!(fired(press), (false, false, true));

    let repeat = stroke(mode, &mut state, F8, true, 30, 0);
    assert_eq!(repeat.decision, Decision::Suppress);
    assert_eq!(
        fired(repeat),
        (false, false, false),
        "FR-08: no second fire"
    );

    let release = stroke(mode, &mut state, F8, false, 60, 0);
    assert_eq!(release.decision, Decision::Suppress);
    assert_eq!(fired(release), (false, false, false));

    let pause = stroke(mode, &mut state, PAUSE, true, 90, 0);
    assert_eq!(
        fired(pause),
        (true, false, false),
        "Pause is the first key's"
    );
    let _ = stroke(mode, &mut state, PAUSE, false, 120, 0);
}

/// **A combination answers only to its own set**, as the first key's (T-93-1); **in an excluded
/// process** the key is the application's and fires nothing (FR-84).
#[test]
fn the_third_combination_answers_its_set_and_yields_where_excluded() {
    let mode = with_third((F8, MOD_CTRL));

    let mut state = HotkeyState::default();
    let bare = stroke(mode, &mut state, F8, true, 0, 0);
    assert_eq!(
        bare.decision,
        Decision::Pass,
        "F8 alone stays the programs'"
    );
    assert_eq!(fired(bare), (false, false, false));
    let _ = stroke(mode, &mut state, F8, false, 20, 0);

    let combo = stroke(mode, &mut state, F8, true, 40, MOD_CTRL);
    assert_eq!(combo.decision, Decision::Suppress);
    assert_eq!(fired(combo), (false, false, true));
    let _ = stroke(mode, &mut state, F8, false, 60, MOD_CTRL);

    let excluded = Mode {
        hotkey_yields: true,
        ..mode
    };
    let mut state = HotkeyState::default();
    let given = stroke(excluded, &mut state, F8, true, 0, MOD_CTRL);
    assert_eq!(given.decision, Decision::Pass);
    assert_eq!(fired(given), (false, false, false));
}

/// **The double press of `Shift` and the tap of `Ctrl+Alt` as the third key** (п. 6 of the TZ) — the
/// rules of the first key's, firing the third's message; nothing is swallowed.
#[test]
fn the_third_key_may_be_the_double_shift_or_the_tap_of_ctrl_alt() {
    let mode = with_third((SHIFT, hook::DOUBLE_TAP));
    let mut state = HotkeyState::default();
    let mut last = None;
    for (down, time) in [(true, 0), (false, 60), (true, 120), (false, 180)] {
        let outcome = stroke(mode, &mut state, LSHIFT, down, time, 0);
        assert_eq!(
            outcome.decision,
            Decision::Pass,
            "the taps reach the programs"
        );
        last = Some(outcome);
    }
    assert_eq!(fired(last.expect("four strokes")), (false, false, true));

    let mode = with_third(hook::CTRL_ALT_TAP);
    let mut state = HotkeyState::default();
    let _ = stroke(mode, &mut state, LCONTROL, true, 0, 0);
    let both = stroke(mode, &mut state, LMENU, true, 20, MOD_CTRL);
    assert!(both.mask_menu, "the menu mask while Alt is held");
    let _ = stroke(mode, &mut state, LMENU, false, 60, 0);
    let end = stroke(mode, &mut state, LCONTROL, false, 80, 0);
    assert_eq!(fired(end), (false, false, true));
}

/// **One stroke is one key's**: a third word that names the first key's main key never takes its
/// stroke (the settings refuse it; the hook holds it even so).
#[test]
fn a_stroke_of_the_first_key_is_never_the_third_keys() {
    let mode = with_third((PAUSE, 0));
    let mut state = HotkeyState::default();
    assert_eq!(
        fired(stroke(mode, &mut state, PAUSE, true, 0, 0)),
        (true, false, false)
    );
}

/// ⭐ **The guard of the stage — the switch off is the program of 1.9.0.** The default configuration
/// publishes no third key; the word is zero, the decision compares nothing more, and no stroke of the
/// 254 codes, pressed and released, under any of the four kinds of a first key, ever fires the third
/// message. (Every test of `tests\hook.rs` of 1.9.0 runs with this `SwitchKey::NONE` and is green
/// unchanged but for the field.)
#[test]
fn the_switch_off_is_the_program_of_1_9_0() {
    let _gate = publishing();
    let before = hook::replace_hotkey();
    hook::set_replace_hotkey((F8, 0));

    let config = Config::default();
    assert!(!config.replace_hotkey.enabled);
    assert_eq!(config.replace_binding(), None);
    lang_switcher::app::publish_configuration(&config);
    assert_eq!(hook::replace_hotkey(), (0, 0), "off publishes no third key");
    assert_eq!(hook::current_mode().replace, SwitchKey::NONE);

    for first in [
        (PAUSE, 0),
        (F8, MOD_CTRL),
        (SHIFT, hook::DOUBLE_TAP),
        hook::CTRL_ALT_TAP,
    ] {
        let mode = Mode {
            hotkey_vk: first.0,
            hotkey_modifiers: first.1 & !(hook::DOUBLE_TAP | hook::SINGLE_TAP),
            hotkey_double_tap: first.1 & hook::DOUBLE_TAP != 0,
            hotkey_tap: first.1 & hook::SINGLE_TAP != 0,
            ..with_third((0, 0))
        };
        let mut state = HotkeyState::default();
        for vk in 1..=254u16 {
            for down in [true, false] {
                let outcome = stroke(mode, &mut state, vk, down, u32::from(vk) * 10, 0);
                assert!(
                    !outcome.fire_replace,
                    "{first:?}: {vk:#04X} fired the third key"
                );
            }
        }
    }

    hook::set_replace_hotkey(before);
}

/// **The publication puts the third key in its own word** while its switch is on; off, or a key the
/// first one holds — zero.
#[test]
fn the_publication_puts_the_third_key_in_its_word() {
    let _gate = publishing();
    let before = hook::replace_hotkey();

    lang_switcher::app::publish_configuration(&third("", "F8", &["Ctrl"], "press"));
    assert_eq!(hook::replace_hotkey(), (F8, MOD_CTRL));
    assert_eq!(
        hook::current_mode().replace,
        SwitchKey::from_word(F8, MOD_CTRL)
    );

    lang_switcher::app::publish_configuration(&third("", "Pause", &[], "press"));
    assert_eq!(hook::replace_hotkey(), (0, 0), "the first key's main key");

    lang_switcher::app::publish_configuration(&read(
        "[replace_hotkey]\nenabled = false\nkey = \"F8\"\n",
    ));
    assert_eq!(hook::replace_hotkey(), (0, 0), "off");

    lang_switcher::app::publish_configuration(&Config::default());
    hook::set_replace_hotkey(before);
}

fn down(session: &mut CaptureSession, vk: u16, held: Modifiers, time: u32) -> CaptureStep {
    session.step(CaptureEvent::KeyDown(vk, held), time)
}

fn up(session: &mut CaptureSession, vk: u16, time: u32) -> CaptureStep {
    session.step(CaptureEvent::KeyUp(vk), time)
}

const NOTHING: Modifiers = Modifiers {
    ctrl: false,
    alt: false,
    shift: false,
    win: false,
};

/// **The capture of the third key** — п. 6 of the TZ: a key, a combination, the double press; the
/// main key of the first or of the second in force refused with its line; a lone `Ctrl` is no key
/// (it is the second's alone, 208.228); the tap of `Ctrl+Alt` asks its warning.
#[test]
fn the_capture_of_the_third_key_takes_what_the_first_takes_and_refuses_the_others() {
    let _gate = publishing();
    let before = (hook::hotkeys(), hook::replace_hotkey());
    let arm = || {
        CaptureSession::arm_for(CaptureTarget::Replace, Hotkey::default(), Some((PAUSE, 0)))
            .also_taken(Some((SCROLL, 0)), Refusal::TakenBySwitch)
    };

    let mut session = arm();
    assert_eq!(
        down(&mut session, PAUSE, NOTHING, 0),
        CaptureStep::Refuse(Refusal::TakenByFix)
    );
    assert_eq!(
        down(&mut session, SCROLL, NOTHING, 10),
        CaptureStep::Refuse(Refusal::TakenBySwitch)
    );
    assert!(matches!(
        down(&mut session, F8, NOTHING, 20),
        CaptureStep::Take(hotkey) if hotkey.key == "F8"
    ));
    drop(session);

    let mut session = arm();
    let _ = down(&mut session, RCONTROL, NOTHING, 0);
    let tapped = up(&mut session, RCONTROL, 50);
    assert!(
        !matches!(tapped, CaptureStep::CtrlTapped(_) | CaptureStep::Take(_)),
        "a lone Ctrl is no third key: {tapped:?}"
    );
    drop(session);

    let mut session = arm();
    let _ = down(&mut session, LSHIFT, NOTHING, 1_000);
    let _ = up(&mut session, LSHIFT, 1_060);
    let _ = down(&mut session, LSHIFT, NOTHING, 1_120);
    assert!(matches!(
        up(&mut session, LSHIFT, 1_180),
        CaptureStep::Take(hotkey) if hotkey.is_double_tap()
    ));
    drop(session);

    assert_eq!(
        Refusal::TakenByReplace.string_id(),
        settings::IDS_CAPTURE_TAKEN_REPLACE
    );
    hook::set_hotkeys(before.0.0, before.0.1);
    hook::set_replace_hotkey(before.1);
}

/// **The captures of the first and the second key refuse the third key's main key** — «Эта клавиша
/// уже заменяет знаки — выберите другую.» — and **a capture suspends all three keys and gives all
/// three back**.
#[test]
fn the_other_captures_refuse_the_third_key_and_every_capture_suspends_it() {
    let _gate = publishing();
    let before = (hook::hotkeys(), hook::replace_hotkey());

    for target in [CaptureTarget::Fix, CaptureTarget::Switch] {
        let mut session = CaptureSession::arm_for(target, Hotkey::default(), None)
            .also_taken(Some((F8, MOD_CTRL)), Refusal::TakenByReplace);
        assert_eq!(
            down(&mut session, F8, NOTHING, 0),
            CaptureStep::Refuse(Refusal::TakenByReplace),
            "{target:?}: F8 beside Ctrl+F8"
        );
    }

    hook::set_hotkeys((PAUSE, 0), (SCROLL, 0));
    hook::set_replace_hotkey((F8, 0));
    for target in [
        CaptureTarget::Fix,
        CaptureTarget::Switch,
        CaptureTarget::Replace,
    ] {
        let session = CaptureSession::arm_for(target, Hotkey::default(), None);
        assert_eq!(
            hook::replace_hotkey(),
            (0, 0),
            "{target:?}: the third suspended"
        );
        assert_eq!(hook::hotkeys(), ((0, 0), (0, 0)), "{target:?}: and the two");
        assert_eq!(session.published_replace(), (F8, 0));
        drop(session);
        assert_eq!(
            hook::replace_hotkey(),
            (F8, 0),
            "{target:?}: the third back"
        );
        assert_eq!(hook::hotkeys(), ((PAUSE, 0), (SCROLL, 0)));
    }

    hook::set_hotkeys(before.0.0, before.0.1);
    hook::set_replace_hotkey(before.1);
}

// -----------------------------------------------------------------------------------------
// T-124-4 — the replacement in the text
// -----------------------------------------------------------------------------------------

use lang_switcher::app::{Press, ReplaceAct, replace_key_act, replace_key_press, selection_press};
use lang_switcher::guard::Field;
use lang_switcher::inject::{
    Delivery, Environment, InjectError, Modifiers as Held, OnScreen, SymbolPress, TextRoad,
    replace_text_in, text_road,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VK_BACK, VK_LEFT,
};

/// One key event as the bench saw it: the virtual key, the unit of a character event, a release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sent {
    Key { vk: u16, up: bool },
    Unit { unit: u16, up: bool },
}

/// The machine with no screen: takes every event, holds nothing, counts the switches it is asked.
#[derive(Default)]
struct Machine {
    sent: Vec<Sent>,
    switches: u32,
    /// The scan code of every key event that is not a character, in order (stage E129).
    scans: Vec<u16>,
}

impl Environment for Machine {
    fn held(&mut self) -> Held {
        Held::NONE
    }

    fn send(&mut self, events: &[INPUT]) -> u32 {
        for event in events {
            let Some(key) = lang_switcher::inject::keyboard(event) else {
                continue;
            };
            let up = key.dwFlags.0 & KEYEVENTF_KEYUP.0 != 0;
            self.sent.push(if key.dwFlags.0 & KEYEVENTF_UNICODE.0 != 0 {
                Sent::Unit {
                    unit: key.wScan,
                    up,
                }
            } else {
                self.scans.push(key.wScan);
                Sent::Key { vk: key.wVk.0, up }
            });
        }
        events.len() as u32
    }

    fn pause(&mut self, _delay_ms: u32) {}

    fn switch_layout(&mut self) {
        self.switches += 1;
    }
}

impl Machine {
    /// The presses of `vk`.
    fn presses(&self, vk: u16) -> usize {
        self.sent
            .iter()
            .filter(|sent| **sent == Sent::Key { vk, up: false })
            .count()
    }

    /// The units typed, in order.
    fn typed(&self) -> Vec<u16> {
        self.sent
            .iter()
            .filter_map(|sent| match sent {
                Sent::Unit { unit, up: false } => Some(*unit),
                _ => None,
            })
            .collect()
    }
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// **The combination off the screen, the sign in its place, the layout left alone** — by `Backspace`
/// (FR-41) and by the selection of FR-42 alike; and the press after it, the way back.
#[test]
fn the_combination_goes_the_sign_comes_and_the_layout_stays() {
    for delivery in [Delivery::Backspace, Delivery::Selection] {
        let mut machine = Machine::default();
        let done = replace_text_in(
            &mut machine,
            OnScreen::of_text(&units("(c)")),
            &units("©"),
            0,
            delivery,
        )
        .expect("a packet");

        assert!(done.reached_the_screen());
        assert_eq!(done.erased, 3, "{delivery:?}");
        assert_eq!(machine.typed(), units("©"));
        let erasing = match delivery {
            Delivery::Selection => machine.presses(VK_LEFT.0),
            _ => machine.presses(VK_BACK.0),
        };
        assert_eq!(erasing, 3, "{delivery:?}: three characters of `(c)`");
        assert_eq!(
            machine.switches, 0,
            "{delivery:?}: no step 5 — the layout is not asked"
        );

        // The way back: the sign off, the typing in.
        let mut machine = Machine::default();
        let back = replace_text_in(
            &mut machine,
            OnScreen::of_text(&units("©")),
            &units("(c)"),
            0,
            delivery,
        )
        .expect("a packet");
        assert_eq!(back.erased, 1);
        assert_eq!(machine.typed(), units("(c)"));
        assert_eq!(machine.switches, 0);
    }
}

/// **The classic console cannot take a sign** — refused before any event (п. 5 of the TZ).
#[test]
fn the_keystroke_path_refuses_a_sign_before_any_event() {
    let mut machine = Machine::default();
    let refused = replace_text_in(
        &mut machine,
        OnScreen::of_text(&units("(c)")),
        &units("©"),
        0,
        Delivery::Keystrokes,
    );
    assert_eq!(refused, Err(InjectError::KeysCannotRepeat));
    assert!(machine.sent.is_empty(), "nothing erased, nothing typed");
}

/// ⭐ **Stage E129 — the window of AnyDesk takes the sign by ready characters**: as many `Backspace`
/// as characters on the screen, each `VK_BACK` with its scan code `0E` (AnyDesk drops a key without
/// one), then the sign; the layout is not asked. And the press after it, the way back, the same road.
#[test]
fn the_window_of_anydesk_takes_the_sign_after_backspaces_with_their_scan_code() {
    let mut machine = Machine::default();
    let done = replace_text_in(
        &mut machine,
        OnScreen::of_text(&units("(c)")),
        &units("©"),
        0,
        TextRoad::Characters,
    )
    .expect("a packet");

    assert!(done.reached_the_screen());
    assert_eq!(done.erased, 3);
    assert_eq!(machine.typed(), units("©"));
    assert_eq!(machine.presses(VK_BACK.0), 3, "three characters of `(c)`");
    assert_eq!(
        machine.scans,
        vec![0x0E; 6],
        "every `Backspace`, down and up, carries the scan code 0E"
    );
    assert_eq!(machine.switches, 0, "no step 5 — the layout is not asked");

    let mut machine = Machine::default();
    let back = replace_text_in(
        &mut machine,
        OnScreen::of_text(&units("©")),
        &units("(c)"),
        0,
        TextRoad::Characters,
    )
    .expect("a packet");
    assert_eq!(back.erased, 1);
    assert_eq!(machine.typed(), units("(c)"));
    assert_eq!(machine.scans, vec![0x0E; 2]);
    assert_eq!(machine.switches, 0);
}

/// ⭐ **Stage E129 — the road of a text by the class of the window in front.** The keystroke path in the
/// session window of AnyDesk (its line feed included) takes ready characters; in the viewer of
/// RustDesk, the classic console, a window with no class read it stays the packet of the keystroke
/// path, which refuses; every other delivery — an explicit method in AnyDesk too — is its own packet.
#[test]
fn the_road_of_a_text_by_the_window_in_front() {
    for anydesk in ["ad_win#2", "ad_win#2\n", "AD_WIN#13"] {
        assert_eq!(
            text_road(Delivery::Keystrokes, Some(anydesk)),
            TextRoad::Characters,
            "{anydesk:?}"
        );
    }

    for other in [
        Some("RustdeskMultiWindow"),
        Some("ConsoleWindowClass"),
        Some("ad_win#"),
        Some("ad_win#2x"),
        None,
    ] {
        assert_eq!(
            text_road(Delivery::Keystrokes, other),
            TextRoad::Packet(Delivery::Keystrokes),
            "{other:?}"
        );
    }

    for delivery in [Delivery::Backspace, Delivery::Selection] {
        assert_eq!(
            text_road(delivery, Some("ad_win#2\n")),
            TextRoad::Packet(delivery),
            "{delivery:?}: an explicit method is the manual override it always was"
        );
    }
}

/// **Where a press of the third key goes** (п. 3, п. 5): the typing, or the selection when nothing is
/// typed and nothing to put back; nothing and no tone in an excluded process and a password field.
#[test]
fn the_fork_of_the_third_key() {
    for field in [Field::Ordinary, Field::Undetermined] {
        assert_eq!(replace_key_act(true, false, field, false), ReplaceAct::Tail);
        assert_eq!(
            replace_key_act(true, true, field, false),
            ReplaceAct::Selection
        );
        assert_eq!(
            replace_key_act(true, false, field, true),
            ReplaceAct::Nothing,
            "FR-84"
        );
    }
    for field in [Field::Password, Field::Pending] {
        for (buffered, empty) in [(true, true), (true, false), (false, true)] {
            assert_eq!(
                replace_key_act(buffered, empty, field, false),
                ReplaceAct::Nothing,
                "FR-71: {field:?} — silent"
            );
        }
    }
    assert_eq!(
        replace_key_act(false, true, Field::Ordinary, false),
        ReplaceAct::Nothing,
        "no buffer on this thread"
    );
}

/// **The tones** (FR-100): text changed — «чк-чк»; no rule, a window that would not take it — the
/// knock of a refusal (Э49).
#[test]
fn the_tones_of_the_third_key() {
    assert_eq!(replace_key_press(SymbolPress::Replaced), Press::Replaced);
    assert_eq!(replace_key_press(SymbolPress::Undone), Press::Replaced);
    assert_eq!(replace_key_press(SymbolPress::NoRule), Press::Refused);
    assert_eq!(replace_key_press(SymbolPress::Refused), Press::Refused);

    use lang_switcher::selection::Outcome;
    assert_eq!(
        selection_press(Outcome::SymbolsDone { replaced: true }),
        Press::Replaced
    );
    assert_eq!(
        selection_press(Outcome::SymbolsDone { replaced: false }),
        Press::Refused
    );
    assert_eq!(
        selection_press(Outcome::Converted {
            mapped: 1,
            carried: 0
        }),
        Press::Replaced,
        "the translation as ever"
    );
}

/// **«Сразу после замены»** (п. 3): the replacement is remembered until any key goes down — a
/// letter, a boundary, a command — or the buffer is flushed; a modifier keeps it (the double press
/// of `Shift` may be the third key itself). What it holds is the sign and what it replaced.
#[test]
fn the_way_back_lives_until_the_next_key() {
    use lang_switcher::buffer::{Recorder, SymbolUndo};

    let undo = SymbolUndo::new(&units("©"), &units("(c)")).expect("it fits");
    assert_eq!(undo.sign(), units("©").as_slice());
    assert_eq!(undo.original(), units("(c)").as_slice());
    assert_eq!(SymbolUndo::new(&[], &units("(c)")), None);

    let key = |vk: u16, down: bool| KeyEvent {
        vk,
        edge: if down { Edge::Down } else { Edge::Up },
        extra_info: 0,
        scan: 0,
        flags: 0,
        time: 0,
    };

    let mut recorder = Recorder::with_capacity(64);
    recorder.set_symbol_undo(undo);
    let _ = recorder.record(key(LSHIFT, true));
    let _ = recorder.record(key(LSHIFT, false));
    assert!(recorder.has_symbol_undo(), "a modifier keeps it");
    let _ = recorder.record(key(u16::from(b'A'), false));
    assert!(recorder.has_symbol_undo(), "a release keeps it");
    let _ = recorder.record(key(u16::from(b'A'), true));
    assert!(!recorder.has_symbol_undo(), "a key that goes down ends it");

    recorder.set_symbol_undo(undo);
    recorder.reset();
    assert!(!recorder.has_symbol_undo(), "a flush ends it");

    recorder.set_symbol_undo(undo);
    assert_eq!(recorder.take_symbol_undo(), Some(undo));
    assert_eq!(recorder.take_symbol_undo(), None, "taken once");
}
