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
