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

/// **A file without the section is the switch off, as every file before 1.10.0; the section is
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

/// The document of `config` without its section `[replace_hotkey]`.
fn without_the_third(text: &str) -> String {
    let start = text
        .find("[replace_hotkey]")
        .expect("the section is written");
    let end = text[start + 1..]
        .find("\n[")
        .map_or(text.len(), |next| start + 1 + next + 1);
    format!("{}{}", &text[..start], &text[end..])
}

/// **A build of 1.9.0 reads a file of 1.10.0 with the third key on, refuses nothing, and sees the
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

    let old: ConfigOf190 = toml::from_str(&text).expect("1.9.0 parses the file of 1.10.0");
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
