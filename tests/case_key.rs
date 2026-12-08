//! **The fourth hotkey, «Сменить регистр» — FR-106, stage E127** (решения 208.262 (4), 208.263 (7),
//! 208.264 (1)): the file (task T-127-2), and the guard of the stage — the switch off is the program
//! of the base of the stage.

use lang_switcher::settings::{
    self, Buffer, CURRENT_SCHEMA_VERSION, CaseHotkey, Config, Diagnostics, Exclusions, Feedback,
    General, Hotkey, Layouts, Letters, ReadOutcome, ReplaceHotkey, Replacement, Selection,
    SwitchHotkey,
};

use serde::{Deserialize, Serialize};

const PAUSE: u16 = 0x13;
const SCROLL: u16 = 0x91;
const F8: u16 = 0x77;
const F9: u16 = 0x78;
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

/// `[case_hotkey]` switched on with `key`, `modifiers` and `trigger`, after `before`.
fn fourth(before: &str, key: &str, modifiers: &[&str], trigger: &str) -> Config {
    let modifiers: Vec<String> = modifiers.iter().map(|name| format!("\"{name}\"")).collect();
    read(&format!(
        "{before}[case_hotkey]\nenabled = true\nkey = \"{key}\"\nmodifiers = [{}]\ntrigger = \
         \"{trigger}\"\n",
        modifiers.join(", ")
    ))
}

// -----------------------------------------------------------------------------------------
// T-127-2 — the file
// -----------------------------------------------------------------------------------------

/// **A file without the section is the switch off, as every file before it; the section is always
/// written, and the schema stays 10.**
#[test]
fn a_file_without_the_section_is_off_and_the_schema_stays_ten() {
    assert_eq!(
        CURRENT_SCHEMA_VERSION, 10,
        "the fourth key raises no schema"
    );

    let config =
        read("[hotkey]\nkey = \"Pause\"\n[replace_hotkey]\nenabled = true\nkey = \"F8\"\n");
    assert_eq!(config.case_hotkey, CaseHotkey::default());
    assert!(!config.case_hotkey.enabled, "off by default (208.262 (4))");
    assert_eq!(config.case_binding(), None);
    assert_eq!(
        config.replace_binding(),
        Some((F8, 0)),
        "the third as it was"
    );

    let written = Config::default().to_toml_string().expect("it writes");
    assert!(written.contains("[case_hotkey]"), "{written}");
    let back = Config::from_toml_str(&written).expect("and reads back").0;
    assert_eq!(back, Config::default(), "the round trip");

    let on = fourth("", "F9", &["Shift"], "press");
    let back = Config::from_toml_str(&on.to_toml_string().expect("it writes"))
        .expect("and reads back")
        .0;
    assert_eq!(back.case_hotkey, on.case_hotkey, "the round trip of a key");
}

/// **The fourth key in force** reads as the first does: a key, a combination, the double press of
/// `Shift`, the tap of `Ctrl+Alt`; the switch off keeps the key written, in force nowhere.
#[test]
fn the_fourth_key_reads_as_the_first_does() {
    assert_eq!(fourth("", "F9", &[], "press").case_binding(), Some((F9, 0)));
    assert_eq!(
        fourth("", "f9", &["ctrl"], "PRESS").case_binding(),
        Some((F9, lang_switcher::hook::MOD_CTRL)),
        "names in any case, as `[hotkey]`"
    );
    assert_eq!(
        fourth("", "Shift", &[], "double_tap").case_binding(),
        Some((SHIFT, lang_switcher::hook::DOUBLE_TAP))
    );
    assert_eq!(
        fourth("", "LeftAlt", &["Ctrl"], "tap").case_binding(),
        Some(lang_switcher::hook::CTRL_ALT_TAP)
    );

    let off = read("[case_hotkey]\nenabled = false\nkey = \"F9\"\n");
    assert_eq!(off.case_binding(), None, "off: kept, not in force");
    assert_eq!(off.case_hotkey.key, "F9");
    assert_eq!(off.case_hotkey.binding(), Some((F9, 0)));

    let none = fourth("", "", &[], "press");
    assert!(none.case_hotkey.enabled && !none.case_hotkey.is_set());
    assert_eq!(none.case_binding(), None, "on, «не задана»");
}

/// **A fourth key that is no good is no key** (п. 10 of the TZ): an unknown name, a lone `Ctrl` (the
/// second key's alone, 208.228), the main key of the first, of the second in force, **of the third in
/// force**.
#[test]
fn a_fourth_key_that_is_no_good_is_no_key() {
    for (config, why) in [
        (fourth("", "Wobble", &[], "press"), "an unknown name"),
        (fourth("", "F9", &["Hyper"], "press"), "an unknown modifier"),
        (
            fourth("", "RightCtrl", &[], "tap"),
            "a lone Ctrl is the second key's",
        ),
        (fourth("", "LeftCtrl", &[], "tap"), "either side"),
        (
            fourth("", "F9", &[], "double_tap"),
            "a double press is Shift's",
        ),
        (
            fourth("", "Pause", &[], "press"),
            "the first key's main key",
        ),
        (
            fourth("", "Pause", &["Shift"], "press"),
            "Shift+Pause beside Pause",
        ),
        (
            fourth("[hotkey]\nkey = \"Wobble\"\n", "Pause", &[], "press"),
            "the first key as published: Pause for a name nobody knows",
        ),
        (
            fourth(
                "[hotkey]\nkey = \"Shift\"\ntrigger = \"double_tap\"\n",
                "Shift",
                &[],
                "double_tap",
            ),
            "two double presses",
        ),
        (
            fourth(
                "[switch_hotkey]\nenabled = true\nkey = \"ScrollLock\"\n",
                "ScrollLock",
                &["Ctrl"],
                "press",
            ),
            "the second key's main key, in force",
        ),
        (
            fourth(
                "[replace_hotkey]\nenabled = true\nkey = \"F8\"\n",
                "F8",
                &["Alt"],
                "press",
            ),
            "the third key's main key, in force",
        ),
        (
            fourth(
                "[replace_hotkey]\nenabled = true\nkey = \"Shift\"\ntrigger = \"double_tap\"\n",
                "Shift",
                &[],
                "double_tap",
            ),
            "the third key's double press",
        ),
    ] {
        assert_eq!(config.case_binding(), None, "{why}");
    }

    // Keys in force nowhere hold nothing: the second in the mode of one key, the third switched off.
    let one = fourth(
        "[switch_hotkey]\nenabled = false\nkey = \"ScrollLock\"\n",
        "ScrollLock",
        &[],
        "press",
    );
    assert_eq!(one.case_binding(), Some((SCROLL, 0)));
    let third_off = fourth(
        "[replace_hotkey]\nenabled = false\nkey = \"F8\"\n",
        "F8",
        &[],
        "press",
    );
    assert_eq!(third_off.case_binding(), Some((F8, 0)));
    assert_ne!(third_off.case_binding(), Some((PAUSE, 0)));

    // The third is not held to the fourth: the fourth comes after it, and the capture refuses the
    // collision both ways (T-127-3).
    let both = read(
        "[replace_hotkey]\nenabled = true\nkey = \"F8\"\n[case_hotkey]\nenabled = true\nkey = \
         \"F8\"\n",
    );
    assert_eq!(both.replace_binding(), Some((F8, 0)));
    assert_eq!(both.case_binding(), None);
}

/// **The parse of 1.9.0, frozen** — the top of `Config` as `v1.9.0:src/config.rs` has it, field for
/// field (the copy of `tests\replace_key.rs`): no `deny_unknown_fields`, every section
/// `#[serde(default)]`.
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

/// **The parse of stage E124, frozen** — the top of `Config` as `a751d0a:src/config.rs` (the base of
/// this stage, `release/2.0.0` with E124 in it) has it: 1.9.0 and `[replace_hotkey]` after
/// `[switch_hotkey]`.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct ConfigOfE124 {
    #[serde(default)]
    schema_version: u32,
    #[serde(default)]
    general: General,
    #[serde(default)]
    hotkey: Hotkey,
    #[serde(default)]
    switch_hotkey: SwitchHotkey,
    #[serde(default)]
    replace_hotkey: ReplaceHotkey,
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

/// The document `text` without its section `[name]`.
fn without(text: &str, name: &str) -> String {
    let header = format!("[{name}]");
    let start = text.find(&header).expect("the section is written");
    let end = text[start + 1..]
        .find("\n[")
        .map_or(text.len(), |next| start + 1 + next + 1);
    format!("{}{}", &text[..start], &text[end..])
}

/// A configuration with every key on: two keys, the third, and the fourth on `F9` with `Shift`.
fn every_key_on() -> Config {
    Config {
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
        case_hotkey: CaseHotkey {
            enabled: true,
            key: "F9".to_owned(),
            modifiers: vec!["Shift".to_owned()],
            trigger: "press".to_owned(),
        },
        ..Config::default()
    }
}

/// **A build of 1.9.0 and a build of stage E124 read a file of 2.0.0 with the fourth key on, refuse
/// nothing, and see the same configuration in every section they know** (T-127-2: «схема — та же 10,
/// если разбор 1.9.0 (замороженная копия) и разбор Э124 читают файл без отказа»). The stamp is theirs,
/// so the file is current there: no quarantine, no refusal to write. The price, written in the report:
/// their next write drops what they do not know — the fourth key (and in 1.9.0 the third) is lost on a
/// way back, nothing else.
#[test]
fn builds_of_1_9_0_and_of_e124_read_the_file_of_the_fourth_key_without_a_refusal() {
    let config = every_key_on();
    let text = config.to_toml_string().expect("it writes");
    assert!(text.contains("[case_hotkey]") && text.contains("\"F9\""));

    // 1.9.0.
    let old: ConfigOf190 = toml::from_str(&text).expect("1.9.0 parses the file of 2.0.0");
    assert_eq!(
        old.schema_version, CURRENT_SCHEMA_VERSION,
        "current there too"
    );
    assert_eq!(old.hotkey, config.hotkey);
    assert_eq!(old.switch_hotkey, config.switch_hotkey);
    assert_eq!(old.general, config.general);
    assert_eq!(old.letters, config.letters);
    let again = toml::to_string(&old).expect("1.9.0 writes it back");
    assert_eq!(
        again,
        without(&without(&text, "replace_hotkey"), "case_hotkey"),
        "the file of today without the two new sections, byte for byte"
    );

    // Stage E124.
    let e124: ConfigOfE124 = toml::from_str(&text).expect("E124 parses the file of E127");
    assert_eq!(e124.schema_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(
        e124.replace_hotkey, config.replace_hotkey,
        "the third as it is"
    );
    assert_eq!(e124.hotkey, config.hotkey);
    let again_e124 = toml::to_string(&e124).expect("E124 writes it back");
    assert_eq!(
        again_e124,
        without(&text, "case_hotkey"),
        "the file of today without `[case_hotkey]`, byte for byte"
    );

    // And today's build reads what they wrote back: the fourth key off, as a file before it.
    for back in [again, again_e124] {
        let read_back = Config::from_toml_str(&back).expect("it reads").0;
        assert_eq!(read_back.case_hotkey, CaseHotkey::default());
        assert_eq!(read_back.hotkey, config.hotkey);
    }
    assert_eq!(settings::CURRENT_SCHEMA_VERSION, 10);
}

// -----------------------------------------------------------------------------------------
// T-127-3 — the key in the hook, its publication, its capture, the warning; the guard of the stage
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

/// Armed, healthy, `Pause` as the first key, no second, `replace` as the third, `case` as the fourth.
fn with_fourth(replace: (u16, u16), case: (u16, u16)) -> Mode {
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
        case: SwitchKey::from_word(case.0, case.1),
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

/// Which messages an outcome posts: (first, second, third, fourth).
fn fired(outcome: Outcome) -> (bool, bool, bool, bool) {
    (
        outcome.fire_hotkey,
        outcome.fire_switch,
        outcome.fire_replace,
        outcome.fire_case,
    )
}

/// **A fourth key that is pressed** fires its own message and nothing else, once a hold (FR-08), is
/// swallowed with its repeats and its release (FR-95) — and `Pause` stays the first key's, `F8` the
/// third's.
#[test]
fn the_fourth_key_fires_its_own_message_once_a_hold() {
    let mode = with_fourth((F8, 0), (F9, 0));
    let mut state = HotkeyState::default();

    let press = stroke(mode, &mut state, F9, true, 0, 0);
    assert_eq!(press.decision, Decision::Suppress);
    assert_eq!(fired(press), (false, false, false, true));

    let repeat = stroke(mode, &mut state, F9, true, 30, 0);
    assert_eq!(repeat.decision, Decision::Suppress);
    assert_eq!(fired(repeat), (false, false, false, false), "FR-08");

    let release = stroke(mode, &mut state, F9, false, 60, 0);
    assert_eq!(release.decision, Decision::Suppress);
    assert_eq!(fired(release), (false, false, false, false));

    let third = stroke(mode, &mut state, F8, true, 90, 0);
    assert_eq!(
        fired(third),
        (false, false, true, false),
        "F8 is the third's"
    );
    let _ = stroke(mode, &mut state, F8, false, 120, 0);

    let pause = stroke(mode, &mut state, PAUSE, true, 150, 0);
    assert_eq!(
        fired(pause),
        (true, false, false, false),
        "Pause is the first's"
    );
    let _ = stroke(mode, &mut state, PAUSE, false, 180, 0);
}

/// **A combination answers only to its own set**; **in an excluded process** the key is the
/// application's and fires nothing (FR-84).
#[test]
fn the_fourth_combination_answers_its_set_and_yields_where_excluded() {
    let mode = with_fourth((0, 0), (F9, MOD_CTRL));

    let mut state = HotkeyState::default();
    let bare = stroke(mode, &mut state, F9, true, 0, 0);
    assert_eq!(
        bare.decision,
        Decision::Pass,
        "F9 alone stays the programs'"
    );
    assert_eq!(fired(bare), (false, false, false, false));
    let _ = stroke(mode, &mut state, F9, false, 20, 0);

    let combo = stroke(mode, &mut state, F9, true, 40, MOD_CTRL);
    assert_eq!(combo.decision, Decision::Suppress);
    assert_eq!(fired(combo), (false, false, false, true));
    let _ = stroke(mode, &mut state, F9, false, 60, MOD_CTRL);

    let excluded = Mode {
        hotkey_yields: true,
        ..mode
    };
    let mut state = HotkeyState::default();
    let given = stroke(excluded, &mut state, F9, true, 0, MOD_CTRL);
    assert_eq!(given.decision, Decision::Pass);
    assert_eq!(fired(given), (false, false, false, false));
}

/// **The double press of `Shift` and the tap of `Ctrl+Alt` as the fourth key** (п. 10) — the rules
/// of the first key's, firing the fourth's message; nothing is swallowed.
#[test]
fn the_fourth_key_may_be_the_double_shift_or_the_tap_of_ctrl_alt() {
    let mode = with_fourth((F8, 0), (SHIFT, hook::DOUBLE_TAP));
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
    assert_eq!(
        fired(last.expect("four strokes")),
        (false, false, false, true)
    );

    let mode = with_fourth((F8, 0), hook::CTRL_ALT_TAP);
    let mut state = HotkeyState::default();
    let _ = stroke(mode, &mut state, LCONTROL, true, 0, 0);
    let both = stroke(mode, &mut state, LMENU, true, 20, MOD_CTRL);
    assert!(both.mask_menu, "the menu mask while Alt is held");
    let _ = stroke(mode, &mut state, LMENU, false, 60, 0);
    let end = stroke(mode, &mut state, LCONTROL, false, 80, 0);
    assert_eq!(fired(end), (false, false, false, true));
}

/// **One stroke is one key's**: a fourth word that names the main key of the first or of the third
/// never takes its stroke (the settings refuse it; the hook holds it even so).
#[test]
fn a_stroke_of_another_key_is_never_the_fourth_keys() {
    let mode = with_fourth((F8, 0), (PAUSE, 0));
    let mut state = HotkeyState::default();
    assert_eq!(
        fired(stroke(mode, &mut state, PAUSE, true, 0, 0)),
        (true, false, false, false)
    );

    let mode = with_fourth((F8, 0), (F8, 0));
    let mut state = HotkeyState::default();
    assert_eq!(
        fired(stroke(mode, &mut state, F8, true, 0, 0)),
        (false, false, true, false),
        "the third's"
    );
}

/// ⭐ **The guard of the stage — the switch off is the program of the base of the stage.** The default
/// configuration publishes no fourth key; the word is zero, the decision compares nothing more, and no
/// stroke of the 254 codes, pressed and released, under any of the four kinds of a first key and with a
/// third key or without, ever fires the fourth message. (Every test of `tests\hook.rs` and
/// `tests\replace_key.rs` runs with this `SwitchKey::NONE` and is green unchanged but for the field.)
#[test]
fn the_switch_off_is_the_program_of_the_base_of_the_stage() {
    let _gate = publishing();
    let before = hook::case_hotkey();
    hook::set_case_hotkey((F9, 0));

    let config = Config::default();
    assert!(!config.case_hotkey.enabled);
    assert_eq!(config.case_binding(), None);
    lang_switcher::app::publish_configuration(&config);
    assert_eq!(hook::case_hotkey(), (0, 0), "off publishes no fourth key");
    assert_eq!(hook::current_mode().case, SwitchKey::NONE);

    for first in [
        (PAUSE, 0),
        (F8, MOD_CTRL),
        (SHIFT, hook::DOUBLE_TAP),
        hook::CTRL_ALT_TAP,
    ] {
        for third in [(0, 0), (F9, 0), (SHIFT, hook::DOUBLE_TAP)] {
            let mode = Mode {
                hotkey_vk: first.0,
                hotkey_modifiers: first.1 & !(hook::DOUBLE_TAP | hook::SINGLE_TAP),
                hotkey_double_tap: first.1 & hook::DOUBLE_TAP != 0,
                hotkey_tap: first.1 & hook::SINGLE_TAP != 0,
                ..with_fourth(third, (0, 0))
            };
            let mut state = HotkeyState::default();
            for vk in 1..=254u16 {
                for down in [true, false] {
                    let outcome = stroke(mode, &mut state, vk, down, u32::from(vk) * 10, 0);
                    assert!(
                        !outcome.fire_case,
                        "{first:?} {third:?}: {vk:#04X} fired the fourth key"
                    );
                }
            }
        }
    }

    hook::set_case_hotkey(before);
}

/// **The publication puts the fourth key in its own word** while its switch is on; off, or a key
/// the first or the third holds — zero.
#[test]
fn the_publication_puts_the_fourth_key_in_its_word() {
    let _gate = publishing();
    let before = (hook::replace_hotkey(), hook::case_hotkey());

    lang_switcher::app::publish_configuration(&fourth("", "F9", &["Ctrl"], "press"));
    assert_eq!(hook::case_hotkey(), (F9, MOD_CTRL));
    assert_eq!(
        hook::current_mode().case,
        SwitchKey::from_word(F9, MOD_CTRL)
    );

    lang_switcher::app::publish_configuration(&fourth("", "Pause", &[], "press"));
    assert_eq!(hook::case_hotkey(), (0, 0), "the first key's main key");

    lang_switcher::app::publish_configuration(&fourth(
        "[replace_hotkey]\nenabled = true\nkey = \"F9\"\n",
        "F9",
        &["Ctrl"],
        "press",
    ));
    assert_eq!(hook::case_hotkey(), (0, 0), "the third key's main key");
    assert_eq!(hook::replace_hotkey(), (F9, 0), "the third in force");

    lang_switcher::app::publish_configuration(&read(
        "[case_hotkey]\nenabled = false\nkey = \"F9\"\n",
    ));
    assert_eq!(hook::case_hotkey(), (0, 0), "off");

    lang_switcher::app::publish_configuration(&Config::default());
    hook::set_replace_hotkey(before.0);
    hook::set_case_hotkey(before.1);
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

/// **The capture of the fourth key** — п. 10 of the TZ: a key, a combination, the double press; the
/// main key of the first, of the second and of the third in force refused, each with its line; a lone
/// `Ctrl` is no key.
#[test]
fn the_capture_of_the_fourth_key_takes_what_the_first_takes_and_refuses_the_others() {
    let _gate = publishing();
    let before = (hook::hotkeys(), hook::replace_hotkey(), hook::case_hotkey());
    let arm = || {
        CaptureSession::arm_for(CaptureTarget::Case, Hotkey::default(), Some((PAUSE, 0)))
            .also_taken(Some((SCROLL, 0)), Refusal::TakenBySwitch)
            .also_taken(Some((F8, MOD_CTRL)), Refusal::TakenByReplace)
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
    assert_eq!(
        down(&mut session, F8, NOTHING, 20),
        CaptureStep::Refuse(Refusal::TakenByReplace),
        "the third key's main key, whatever the set"
    );
    assert!(matches!(
        down(&mut session, F9, NOTHING, 30),
        CaptureStep::Take(hotkey) if hotkey.key == "F9"
    ));
    drop(session);

    let mut session = arm();
    let _ = down(&mut session, RCONTROL, NOTHING, 0);
    let tapped = up(&mut session, RCONTROL, 50);
    assert!(
        !matches!(tapped, CaptureStep::CtrlTapped(_) | CaptureStep::Take(_)),
        "a lone Ctrl is no fourth key: {tapped:?}"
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

    // A key in force nowhere holds no place: the next one takes it.
    let mut session =
        CaptureSession::arm_for(CaptureTarget::Case, Hotkey::default(), Some((PAUSE, 0)))
            .also_taken(None, Refusal::TakenBySwitch)
            .also_taken(Some((F8, 0)), Refusal::TakenByReplace);
    assert_eq!(
        down(&mut session, F8, NOTHING, 0),
        CaptureStep::Refuse(Refusal::TakenByReplace)
    );
    drop(session);

    assert_eq!(
        Refusal::TakenByCase.string_id(),
        settings::IDS_CAPTURE_TAKEN_CASE
    );
    hook::set_hotkeys(before.0.0, before.0.1);
    hook::set_replace_hotkey(before.1);
    hook::set_case_hotkey(before.2);
}

/// **The captures of the first, the second and the third key refuse the fourth key's main key** —
/// «Эта клавиша уже меняет регистр — выберите другую.» (п. 10: the third, capturing the fourth's key,
/// too) — and **a capture suspends all four keys and gives all four back**.
#[test]
fn the_other_captures_refuse_the_fourth_key_and_every_capture_suspends_it() {
    let _gate = publishing();
    let before = (hook::hotkeys(), hook::replace_hotkey(), hook::case_hotkey());

    for target in [
        CaptureTarget::Fix,
        CaptureTarget::Switch,
        CaptureTarget::Replace,
    ] {
        let mut session = CaptureSession::arm_for(target, Hotkey::default(), None)
            .also_taken(None, Refusal::TakenByReplace)
            .also_taken(Some((F9, MOD_CTRL)), Refusal::TakenByCase);
        assert_eq!(
            down(&mut session, F9, NOTHING, 0),
            CaptureStep::Refuse(Refusal::TakenByCase),
            "{target:?}: F9 beside Ctrl+F9"
        );
    }

    hook::set_hotkeys((PAUSE, 0), (SCROLL, 0));
    hook::set_replace_hotkey((F8, 0));
    hook::set_case_hotkey((F9, 0));
    for target in [
        CaptureTarget::Fix,
        CaptureTarget::Switch,
        CaptureTarget::Replace,
        CaptureTarget::Case,
    ] {
        let session = CaptureSession::arm_for(target, Hotkey::default(), None);
        assert_eq!(
            hook::case_hotkey(),
            (0, 0),
            "{target:?}: the fourth suspended"
        );
        assert_eq!(hook::replace_hotkey(), (0, 0), "{target:?}: the third");
        assert_eq!(hook::hotkeys(), ((0, 0), (0, 0)), "{target:?}: and the two");
        assert_eq!(session.published_case(), (F9, 0));
        drop(session);
        assert_eq!(hook::case_hotkey(), (F9, 0), "{target:?}: the fourth back");
        assert_eq!(hook::replace_hotkey(), (F8, 0));
        assert_eq!(hook::hotkeys(), ((PAUSE, 0), (SCROLL, 0)));
    }

    hook::set_hotkeys(before.0.0, before.0.1);
    hook::set_replace_hotkey(before.1);
    hook::set_case_hotkey(before.2);
}

/// ⭐ **Turning the fourth key on asks first** — п. 2 of the TZ: the switch shows the warning in the
/// place of the groups and touches no file; «Не включать» leaves it off; «Всё равно включить» turns it
/// on with no key set; turning it off is at once, the key kept. The window of the settings, driven by
/// its own events.
#[test]
fn turning_the_fourth_key_on_asks_through_the_warning() {
    use lang_switcher::ui::host::{Content, Reply};
    use lang_switcher::ui::scene::Event;
    use lang_switcher::ui::windows::settings::{Id, Section, Settings};
    use std::cell::RefCell;
    use std::rc::Rc;

    let _gate = publishing();
    let written = Rc::new(RefCell::new(Vec::<Config>::new()));
    let log = Rc::clone(&written);
    let mut window = Settings::with_session(
        Config::default(),
        lang_switcher::settings::Language::Ru,
        Vec::new(),
        Box::new(move |config: &Config| {
            log.borrow_mut().push(config.clone());
            true
        }),
    );
    window.section = Section::Extra;
    let body = |window: &Settings| format!("{:?}", window.describe().body);

    let at_rest = body(&window);
    assert!(
        at_rest.contains("id: ReplaceOn") && at_rest.contains("id: CaseOn"),
        "both switches, off: {at_rest}"
    );

    assert_eq!(window.event(Event::Toggled(Id::CaseOn, true)), Reply::Stay);
    let warning = body(&window);
    assert!(
        warning.contains("id: CaseWarnOn")
            && warning.contains("id: CaseWarnOff")
            && !warning.contains("id: CaseOn")
            && !warning.contains("id: ReplaceOn"),
        "the warning in the place of the groups: {warning}"
    );
    assert!(written.borrow().is_empty(), "no file before the choice");

    let _ = window.event(Event::Pressed(Id::CaseWarnOff));
    assert!(!window.config.case_hotkey.enabled, "«Не включать»: off");
    assert!(written.borrow().is_empty(), "and no file");
    assert!(body(&window).contains("id: CaseOn"), "the groups back");

    let _ = window.event(Event::Toggled(Id::CaseOn, true));
    let _ = window.event(Event::Pressed(Id::CaseWarnOn));
    assert!(
        window.config.case_hotkey.enabled,
        "«Всё равно включить»: on"
    );
    assert!(!window.config.case_hotkey.is_set(), "no key set");
    assert_eq!(window.config.case_binding(), None);
    assert!(!window.config.replace_hotkey.enabled, "the third untouched");
    let on = body(&window);
    assert!(
        on.contains("id: CaseKeySet") && !on.contains("id: ReplaceKeySet"),
        "the field and «Задать» of the fourth only: {on}"
    );

    window.config.case_hotkey.key = "F9".to_owned();
    let _ = window.event(Event::Toggled(Id::CaseOn, false));
    assert!(!window.config.case_hotkey.enabled, "off at once");
    assert_eq!(window.config.case_hotkey.key, "F9", "the key kept");
    assert_eq!(
        written
            .borrow()
            .last()
            .map(|config| config.case_hotkey.enabled),
        Some(false)
    );
}

// -----------------------------------------------------------------------------------------
// T-127-4 — the change in the text
// -----------------------------------------------------------------------------------------

use lang_switcher::app::{Press, case_key_press, selection_press};
use lang_switcher::case::State;
use lang_switcher::inject::{
    CasePress, Delivery, Environment, InjectError, Modifiers as Held, OnScreen, case_step_of,
    replace_text_in,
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

/// The machine with no screen: takes every event, holds nothing, counts the switches it is asked
/// (the bench of `tests\replace_key.rs`).
#[derive(Default)]
struct Machine {
    sent: Vec<Sent>,
    switches: u32,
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

/// **The circle over the word, press by press, on a machine with no screen** (п. 3, п. 4, п. 8):
/// each press takes the text of the state the circle stands at off the screen and types the next —
/// by `Backspace` (FR-41) and by the selection of FR-42 alike; the layout is never asked.
#[test]
fn the_word_goes_round_the_circle_and_the_layout_stays() {
    let as_was = units("пРИВЕТ ");
    for delivery in [Delivery::Backspace, Delivery::Selection] {
        let mut at = State::AsWas;
        let mut screen = "пРИВЕТ ".to_owned();
        for expected in ["ПРИВЕТ ", "привет ", "Привет ", "пРИВЕТ ", "ПРИВЕТ "]
        {
            let step = case_step_of(&as_was, at).expect("the word has case");
            assert_eq!(step.on_screen, units(&screen), "{delivery:?}: what stands");
            assert_eq!(step.typed, units(expected), "{delivery:?}");

            let mut machine = Machine::default();
            let done = replace_text_in(
                &mut machine,
                OnScreen::of_text(&step.on_screen),
                &step.typed,
                0,
                delivery,
            )
            .expect("a packet");
            assert!(done.reached_the_screen());
            let erasing = match delivery {
                Delivery::Selection => machine.presses(VK_LEFT.0),
                _ => machine.presses(VK_BACK.0),
            };
            assert_eq!(erasing, 7, "{delivery:?}: the word and its space");
            assert_eq!(machine.typed(), units(expected));
            assert_eq!(machine.switches, 0, "{delivery:?}: п. 8 — no switch");

            at = step.state;
            screen = expected.to_owned();
        }
    }
}

/// **Every state the same — no step; the keystroke path refuses before any event** (п. 4, п. 9).
#[test]
fn no_case_is_no_step_and_the_keystroke_path_refuses() {
    assert!(case_step_of(&units("12345"), State::AsWas).is_none());
    assert!(case_step_of(&units("שלום"), State::AsWas).is_none());
    assert!(
        case_step_of(&[0xD800], State::AsWas).is_none(),
        "a lone surrogate is no text"
    );

    let step = case_step_of(&units("abc"), State::AsWas).expect("case");
    let mut machine = Machine::default();
    let refused = replace_text_in(
        &mut machine,
        OnScreen::of_text(&step.on_screen),
        &step.typed,
        0,
        Delivery::Keystrokes,
    );
    assert_eq!(refused, Err(InjectError::KeysCannotRepeat));
    assert!(machine.sent.is_empty(), "nothing erased, nothing typed");
}

/// **The tones** (FR-100): the case changed — «чк-чк»; no case, a window that would not take it —
/// the knock of a refusal (Э49); a selection the same.
#[test]
fn the_tones_of_the_fourth_key() {
    assert_eq!(case_key_press(CasePress::Changed), Press::Replaced);
    assert_eq!(case_key_press(CasePress::NoCase), Press::Refused);
    assert_eq!(case_key_press(CasePress::Refused), Press::Refused);

    use lang_switcher::selection::Outcome;
    assert_eq!(
        selection_press(Outcome::CaseDone { changed: true }),
        Press::Replaced
    );
    assert_eq!(
        selection_press(Outcome::CaseDone { changed: false }),
        Press::Refused
    );
    assert!(
        !Outcome::CaseDone { changed: false }.falls_back(),
        "never handed back"
    );
}

// -----------------------------------------------------------------------------------------
// Stage E129 — the fourth key by keys in a viewer of AnyDesk or RustDesk
// -----------------------------------------------------------------------------------------

use lang_switcher::convert::{FALLBACK_RUSSIAN, FALLBACK_US, fallback_map};
use lang_switcher::inject::{CaseRoad, TextRoad, case_road, replace_text_by_keys_in};

/// What a packet of the keystroke path pressed, in order: `Backspace` (with its scan code) as `⌫`, a
/// key by its scan code as the code, our `Shift` around it as `⇧`; releases left out.
fn pressed(events: &[INPUT]) -> Vec<String> {
    events
        .iter()
        .filter_map(lang_switcher::inject::keyboard)
        .filter(|key| key.dwFlags.0 & KEYEVENTF_KEYUP.0 == 0)
        .map(|key| match (key.wVk.0, key.wScan) {
            (0x08, 0x0E) => "⌫".to_owned(),
            (0, 0x2A) => "⇧".to_owned(),
            (vk, scan) => format!("{vk:02X}/{scan:02X}"),
        })
        .collect()
}

/// The machine with no screen that keeps the events it was handed.
#[derive(Default)]
struct Packets {
    events: Vec<INPUT>,
    switches: u32,
}

impl Environment for Packets {
    fn held(&mut self) -> Held {
        Held::NONE
    }

    fn send(&mut self, events: &[INPUT]) -> u32 {
        self.events.extend_from_slice(events);
        events.len() as u32
    }

    fn pause(&mut self, _delay_ms: u32) {}

    fn switch_layout(&mut self) {
        self.switches += 1;
    }
}

/// ⭐ **The circle by keys** (stage E129): each press erases the characters of the state on the screen
/// by `Backspace` with its scan code and types the keys of the next state — the same physical keys,
/// our `Shift` before every capital; the layout is not asked. ЙЦУКЕН: п G 22, р H 23, и B 30, в D 20,
/// е T 14, т N 31.
#[test]
fn a_viewer_goes_round_the_circle_by_keys() {
    let ru = fallback_map(FALLBACK_RUSSIAN).expect("the FR-25 table carries Russian");
    let as_was = units("привет");
    let keys = ["00/22", "00/23", "00/30", "00/20", "00/14", "00/31"];

    let mut at = State::AsWas;
    for (expected, capitals) in [
        ("ПРИВЕТ", [true; 6]),
        ("привет", [false; 6]),
        ("Привет", [true, false, false, false, false, false]),
    ] {
        let step = case_step_of(&as_was, at).expect("the word has case");
        assert_eq!(step.typed, units(expected));

        let mut machine = Packets::default();
        let done = replace_text_by_keys_in(
            &mut machine,
            OnScreen::of_text(&step.on_screen),
            &step.typed,
            &ru,
            false,
            0,
        )
        .expect("a packet");
        assert!(done.reached_the_screen());
        assert_eq!(done.erased, 6);
        assert_eq!(machine.switches, 0, "п. 8 — no switch");

        let mut wanted = vec!["⌫".to_owned(); 6];
        for (key, capital) in keys.iter().zip(capitals) {
            if capital {
                wanted.push("⇧".to_owned());
            }
            wanted.push((*key).to_owned());
        }
        assert_eq!(pressed(&machine.events), wanted, "{expected}");

        at = step.state;
    }
}

/// ⭐ **`CapsLock` on** (stage E129): the key alone gives the capital, our `Shift` the small letter.
#[test]
fn caps_lock_turns_the_shift_of_the_keys_round() {
    let us = fallback_map(FALLBACK_US).expect("the FR-25 table carries US");
    let mut machine = Packets::default();
    replace_text_by_keys_in(
        &mut machine,
        OnScreen::of_text(&units("ab")),
        &units("Ab"),
        &us,
        true,
        0,
    )
    .expect("a packet");

    assert_eq!(
        pressed(&machine.events),
        ["⌫", "⌫", "00/1E", "⇧", "00/30"],
        "A without Shift, b with it"
    );
}

/// ⭐ **A text no key types alone is refused before any event** (stage E129): a sign of no key, half of
/// a surrogate pair.
#[test]
fn a_text_with_no_keys_is_refused_by_keys() {
    let us = fallback_map(FALLBACK_US).expect("the FR-25 table carries US");

    for text in [units("a©"), vec![0x61, 0xD800]] {
        let mut machine = Packets::default();
        let refused = replace_text_by_keys_in(
            &mut machine,
            OnScreen::of_text(&units("ab")),
            &text,
            &us,
            false,
            0,
        );
        assert_eq!(refused, Err(InjectError::KeysCannotRepeat), "{text:?}");
        assert!(machine.events.is_empty(), "nothing erased, nothing typed");
    }
}

/// ⭐ **The road of the fourth key** (stage E129): by keys in a viewer of AnyDesk or RustDesk under the
/// keystroke path; the classic console refuses as before; an explicit method is its packet anywhere.
#[test]
fn the_road_of_the_fourth_key() {
    for viewer in ["ad_win#2\n", "ad_win#2", "RustdeskMultiWindow"] {
        assert_eq!(
            case_road(Delivery::Keystrokes, Some(viewer)),
            CaseRoad::Keys,
            "{viewer:?}"
        );
    }

    for other in [Some("ConsoleWindowClass"), None] {
        assert_eq!(
            case_road(Delivery::Keystrokes, other),
            CaseRoad::Text(TextRoad::Packet(Delivery::Keystrokes)),
            "{other:?}"
        );
    }

    for delivery in [Delivery::Backspace, Delivery::Selection] {
        assert_eq!(
            case_road(delivery, Some("RustdeskMultiWindow")),
            CaseRoad::Text(TextRoad::Packet(delivery)),
            "{delivery:?}"
        );
    }
}

// -----------------------------------------------------------------------------------------
// Stage E129b — the letters whose case is not one capital for one small (совет Fable, риск 4)
// -----------------------------------------------------------------------------------------

use lang_switcher::layouts::{KeyMapping, LayoutId, LayoutMap, LayoutMapBuilder, Mods};

/// A synthetic layout out of `(scan, small, with Shift, with CapsLock)` rows — no layout of the machine
/// is loaded (the owner's machine is not a stand).
fn layout_of(id: usize, rows: &[(u16, char, char, char)]) -> LayoutMap {
    let mut builder = LayoutMapBuilder::new(LayoutId::from_raw(id));
    for &(scan, small, shifted, caps) in rows {
        builder.set(scan, false, Mods::NONE, KeyMapping::from_char(small));
        builder.set(scan, false, Mods::SHIFT, KeyMapping::from_char(shifted));
        builder.set(scan, false, Mods::CAPS, KeyMapping::from_char(caps));
    }
    builder.finish()
}

/// The keys of the circle by keys, three presses from «как было»: what each press pressed.
fn circle_by_keys(as_was: &str, map: &LayoutMap) -> Vec<(String, Vec<String>)> {
    let as_was = units(as_was);
    let mut at = State::AsWas;
    let mut presses = Vec::new();
    for _ in 0..3 {
        let step = case_step_of(&as_was, at).expect("the word has case");
        let mut machine = Packets::default();
        replace_text_by_keys_in(
            &mut machine,
            OnScreen::of_text(&step.on_screen),
            &step.typed,
            map,
            false,
            0,
        )
        .expect("a packet");
        let keys = pressed(&machine.events)
            .into_iter()
            .filter(|key| key != "⌫")
            .collect();
        presses.push((String::from_utf16_lossy(&step.typed), keys));
        at = step.state;
    }
    presses
}

/// ⭐ **`ß` keeps its key without `Shift`** (stage E129b): its capital is two letters, so the circle
/// leaves it as it is (`STRAßE`), and the key of `ß` goes without our `Shift` — with it the German
/// layout types `?`. The case of the key is asked of the letter the key gives, not of
/// `ch == upper(ch)`, which `ß` answers «capital». German keys: s 1F, t 14, r 13, a 1E, ß 0C, e 12.
#[test]
fn sharp_s_goes_round_the_circle_without_shift() {
    let de = layout_of(
        0x0407_0407,
        &[
            (0x1F, 's', 'S', 'S'),
            (0x14, 't', 'T', 'T'),
            (0x13, 'r', 'R', 'R'),
            (0x1E, 'a', 'A', 'A'),
            (0x0C, 'ß', '?', 'ß'),
            (0x12, 'e', 'E', 'E'),
        ],
    );
    let keys = |list: &[&str]| list.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        circle_by_keys("straße", &de),
        [
            (
                "STRAßE".to_owned(),
                keys(&[
                    "⇧", "00/1F", "⇧", "00/14", "⇧", "00/13", "⇧", "00/1E", "00/0C", "⇧", "00/12"
                ])
            ),
            (
                "straße".to_owned(),
                keys(&["00/1F", "00/14", "00/13", "00/1E", "00/0C", "00/12"])
            ),
            (
                "Straße".to_owned(),
                keys(&["⇧", "00/1F", "00/14", "00/13", "00/1E", "00/0C", "00/12"])
            ),
        ]
    );
}

/// ⭐ **The Turkish `ı` and `İ` by their own keys** (stage E129b): `ı` (key 17, capital `I` with
/// `Shift`) and `i` (key 28, capital `İ` with `Shift`) are two keys. The capital of `ı` is the `I` of
/// its own key, the small state gives `ı` back and not `i`; the capital `İ` is `Shift` and key 28, not
/// the `I` of key 17. l 26, k 25, s 1F, t 14, a 1E, n 31, b 30, u 16.
#[test]
fn turkish_dotless_and_dotted_i_keep_their_keys() {
    let tr = layout_of(
        0x041F_041F,
        &[
            (0x17, 'ı', 'I', 'I'),
            (0x28, 'i', 'İ', 'İ'),
            (0x26, 'l', 'L', 'L'),
            (0x25, 'k', 'K', 'K'),
            (0x1F, 's', 'S', 'S'),
            (0x14, 't', 'T', 'T'),
            (0x1E, 'a', 'A', 'A'),
            (0x31, 'n', 'N', 'N'),
            (0x30, 'b', 'B', 'B'),
            (0x16, 'u', 'U', 'U'),
        ],
    );
    let keys = |list: &[&str]| list.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        circle_by_keys("ılık", &tr),
        [
            (
                "ILIK".to_owned(),
                keys(&["⇧", "00/17", "⇧", "00/26", "⇧", "00/17", "⇧", "00/25"])
            ),
            (
                "ılık".to_owned(),
                keys(&["00/17", "00/26", "00/17", "00/25"])
            ),
            (
                "Ilık".to_owned(),
                keys(&["⇧", "00/17", "00/26", "00/17", "00/25"])
            ),
        ]
    );

    let first = &circle_by_keys("İstanbul", &tr)[0];
    assert_eq!(first.0, "İSTANBUL");
    assert_eq!(&first.1[..2], ["⇧", "00/28"], "İ is Shift and the key of i");
}

/// ⭐ **A letter no key of the layout types refuses the whole word, before any event** (stage
/// E129b): the title-case `ǅ` (neither capital nor small to `is_uppercase`/`is_lowercase`) and `ß` in
/// the US layout — the press refuses (стук FR-100), the screen is not touched.
#[test]
fn a_letter_without_a_key_refuses_the_circle_by_keys() {
    let us = fallback_map(FALLBACK_US).expect("the FR-25 table carries US");

    for as_was in ["ǆa", "straße", "aǅ"] {
        let as_was = units(as_was);
        let step = case_step_of(&as_was, State::AsWas).expect("the word has case");
        let mut machine = Packets::default();
        let refused = replace_text_by_keys_in(
            &mut machine,
            OnScreen::of_text(&step.on_screen),
            &step.typed,
            &us,
            false,
            0,
        );
        assert_eq!(
            refused,
            Err(InjectError::KeysCannotRepeat),
            "{}",
            String::from_utf16_lossy(&step.typed)
        );
        assert!(machine.events.is_empty(), "nothing erased, nothing typed");
    }
}

/// The machine with no screen, a user holding `held`, and the answer of
/// [`Environment::releases_by_scan`] — stage E129b.
struct HeldPackets {
    held: Held,
    by_scan: bool,
    events: Vec<INPUT>,
}

impl Environment for HeldPackets {
    fn held(&mut self) -> Held {
        self.held
    }

    fn send(&mut self, events: &[INPUT]) -> u32 {
        self.events.extend_from_slice(events);
        events.len() as u32
    }

    fn pause(&mut self, _delay_ms: u32) {}

    fn releases_by_scan(&mut self) -> bool {
        self.by_scan
    }
}

/// The releases of a packet, in order, as `virtual key/scan code`.
fn releases(events: &[INPUT]) -> Vec<String> {
    events
        .iter()
        .filter_map(lang_switcher::inject::keyboard)
        .filter(|key| key.dwFlags.0 & KEYEVENTF_KEYUP.0 != 0)
        .map(|key| format!("{:02X}/{:02X}", key.wVk.0, key.wScan))
        .collect()
}

/// ⭐ **In a viewer the `Shift` of the combination is released with its scan code** (stage E129b,
/// совет Fable, риск 1): step 3 of FR-40 releases what the user holds before the keys go — with
/// `wScan = 0` AnyDesk passes the release nowhere, and on the remote side the `Shift` stayed down
/// (stand, AnyDesk Remote, `Shift+F7` held: the small state in capitals 4 of 4). So in a viewer the
/// left `Shift` goes up as `A0/2A` and the right one as `A1/36`; elsewhere the release is as before.
#[test]
fn a_held_shift_is_released_by_scan_code_in_a_viewer() {
    let us = fallback_map(FALLBACK_US).expect("the FR-25 table carries US");
    let both = Held::LEFT_SHIFT.with(Held::RIGHT_SHIFT);

    for (by_scan, wanted) in [(true, ["A0/2A", "A1/36"]), (false, ["A0/00", "A1/00"])] {
        let mut machine = HeldPackets {
            held: both,
            by_scan,
            events: Vec::new(),
        };
        let done = replace_text_by_keys_in(
            &mut machine,
            OnScreen::of_text(&units("ab")),
            &units("ab"),
            &us,
            false,
            0,
        )
        .expect("a packet");
        assert_eq!(done.released, both);
        assert_eq!(
            &releases(&machine.events)[..2],
            wanted,
            "by scan: {by_scan}"
        );
    }
}

/// **The circle lives while only this key is pressed** (п. 6): any key that goes down — a letter,
/// a boundary, a command — and every flush (a click, a change of focus) close it; a modifier keeps
/// it (the double press of `Shift` may be the fourth key itself). One forgetting for the memories of
/// the third key and the fourth.
#[test]
fn the_circle_lives_until_the_next_key() {
    use lang_switcher::buffer::{CASE_UNITS, CaseCircle, Recorder, SymbolUndo};

    let circle = CaseCircle::new(&units("пРИВЕТ"), State::Lower).expect("it fits");
    assert_eq!(circle.as_was(), units("пРИВЕТ").as_slice());
    assert_eq!(circle.state(), State::Lower);
    assert_eq!(CaseCircle::new(&[], State::Upper), None);
    assert_eq!(
        CaseCircle::new(&vec![0x61; CASE_UNITS + 1], State::Upper),
        None
    );

    let key = |vk: u16, down: bool| KeyEvent {
        vk,
        edge: if down { Edge::Down } else { Edge::Up },
        extra_info: 0,
        scan: 0,
        flags: 0,
        time: 0,
    };

    let mut recorder = Recorder::with_capacity(64);
    recorder.set_case_circle(circle);
    let _ = recorder.record(key(LSHIFT, true));
    let _ = recorder.record(key(LSHIFT, false));
    assert!(recorder.has_case_circle(), "a modifier keeps it");
    let _ = recorder.record(key(u16::from(b'A'), false));
    assert!(recorder.has_case_circle(), "a release keeps it");
    let _ = recorder.record(key(u16::from(b'A'), true));
    assert!(
        !recorder.has_case_circle(),
        "a key that goes down closes it"
    );

    recorder.set_case_circle(circle);
    recorder.reset();
    assert!(!recorder.has_case_circle(), "a flush closes it");

    let undo = SymbolUndo::new(&units("©"), &units("(c)")).expect("it fits");
    recorder.set_case_circle(circle);
    recorder.set_symbol_undo(undo);
    recorder.forget_extra_memory();
    assert!(
        !recorder.has_case_circle() && !recorder.has_symbol_undo(),
        "one forgetting for both"
    );

    recorder.set_case_circle(circle);
    assert_eq!(recorder.take_case_circle(), Some(circle));
    assert_eq!(recorder.take_case_circle(), None, "taken once");
}
