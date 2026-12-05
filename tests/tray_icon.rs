//! **The choice of the tray icon in the file — task T-128-1, stage E128** (решения 208.262 (5),
//! 208.263 (5)): «Значок в трее: Обычный | Флаг | Буквы» took the place of the check box «Флаг
//! раскладки в трее» of 1.9.0.
//!
//! The file carries the choice twice: `tray_flag`, the key of 1.9.0, is `true` exactly for the flag,
//! and `tray_icon` names the choice. So a file of 1.9.0 reads by its check box, and a build of 1.9.0
//! reading a file of this one shows the flag exactly when the flag is chosen — the parse of 1.9.0 is
//! frozen below for that. `schema_version` does not move: nothing in the file is refused by 1.9.0.

use lang_switcher::settings::{
    Buffer, Config, Diagnostics, Exclusions, Feedback, Hotkey, Language, Layouts, Letters,
    ReadOutcome, Replacement, Selection, SwitchHotkey, TrayIcon,
};
use serde::{Deserialize, Serialize};

/// The document of a file with `[general]` holding `body`.
fn file_with_general(body: &str) -> String {
    format!("schema_version = 10\n\n[general]\nenabled = true\nlanguage = \"ru\"\n{body}")
}

fn read(text: &str) -> (Config, ReadOutcome) {
    Config::from_toml_str(text).expect("the file must be read")
}

/// **A file of 1.9.0 reads by its check box**: `tray_flag = true` is the flag, `false`, a missing
/// key and a missing section are the plain icon — the default of section 7. Read as the current
/// schema: nothing climbs and nothing is written merely by reading.
#[test]
fn a_file_of_1_9_0_reads_by_its_check_box() {
    for (body, expected, why) in [
        ("tray_flag = true\n", TrayIcon::Flag, "the check box on"),
        ("tray_flag = false\n", TrayIcon::Plain, "the check box off"),
        ("", TrayIcon::Plain, "no key — the default"),
    ] {
        let (config, outcome) = read(&file_with_general(body));

        assert_eq!(config.general.tray_icon, expected, "{why}");
        assert_eq!(
            outcome,
            ReadOutcome::Current,
            "{why}: the stamp of 1.9.0 is current"
        );
    }

    let (config, _) = read("schema_version = 10\n");
    assert_eq!(
        config.general.tray_icon,
        TrayIcon::Plain,
        "no [general] — the default"
    );
    assert_eq!(Config::default().general.tray_icon, TrayIcon::Plain);
}

/// **What this build writes: the check box of 1.9.0 and the word.** `tray_flag = true` for the flag
/// and only for it; `tray_icon` names each of the three; and each reads back as itself.
#[test]
fn the_file_carries_the_check_box_of_1_9_0_and_the_word() {
    for (icon, word) in [
        (TrayIcon::Plain, "plain"),
        (TrayIcon::Flag, "flag"),
        (TrayIcon::Letters, "letters"),
    ] {
        let mut config = Config::default();
        config.general.tray_icon = icon;

        let text = config.to_toml_string().expect("the file must serialise");

        assert!(
            text.contains(&format!("tray_flag = {}\n", icon == TrayIcon::Flag)),
            "{word}: the check box of 1.9.0 says whether the flag is chosen: {text}"
        );
        assert!(
            text.contains(&format!("tray_icon = \"{word}\"\n")),
            "{word}: and the word names the choice: {text}"
        );

        let (back, _) = read(&text);
        assert_eq!(back, config, "{word}: reads back as itself");
    }
}

/// **A word this build does not know reads by the check box, not as a refusal** — the choice is no
/// closed set (`config::TrayIcon`): a later build may add a word without a quarantine on the way
/// back. A known word is read in any case and with the blanks around; the word, when known, wins
/// over the check box (a file written by hand).
#[test]
fn a_word_this_build_does_not_know_reads_by_the_check_box() {
    for (body, expected, why) in [
        (
            "tray_flag = true\ntray_icon = \"rainbow\"\n",
            TrayIcon::Flag,
            "unknown word, check box on",
        ),
        (
            "tray_flag = false\ntray_icon = \"rainbow\"\n",
            TrayIcon::Plain,
            "unknown word, check box off",
        ),
        (
            "tray_icon = \" Letters \"\n",
            TrayIcon::Letters,
            "case and blanks",
        ),
        (
            "tray_flag = true\ntray_icon = \"letters\"\n",
            TrayIcon::Letters,
            "the word wins over the check box",
        ),
        (
            "tray_flag = false\ntray_icon = \"flag\"\n",
            TrayIcon::Flag,
            "and the other way",
        ),
    ] {
        let (config, outcome) = read(&file_with_general(body));

        assert_eq!(config.general.tray_icon, expected, "{why}");
        assert_eq!(outcome, ReadOutcome::Current, "{why}");
    }
}

/// **T-128-5, the stand of 2026-12-04 — «Раскладки…» of the menu waits a moment and for the key.**
/// The list of Windows 10 opened at the very moment the menu went by Enter did not come up, and opened
/// while Enter was down it was closed by its release; 0,4 s later it came up and stayed (the frames of
/// `vmlab\out\e128\diag-menu-w10-*`). So the list waits the first looks whatever the keys, then while
/// Enter or the space is down, and opens when the looks are spent all the same.
#[test]
fn the_list_of_the_menu_waits_a_moment_and_for_the_key_that_chose_it() {
    use lang_switcher::tray::{LIST_KEYS_LOOKS, LIST_SETTLE_LOOKS, list_waits_for_the_keys};

    const {
        assert!(LIST_SETTLE_LOOKS > 0 && LIST_SETTLE_LOOKS < LIST_KEYS_LOOKS);
    }

    // The first looks: wait, keys or no keys.
    for left in (LIST_KEYS_LOOKS - LIST_SETTLE_LOOKS + 1)..=LIST_KEYS_LOOKS {
        assert!(
            list_waits_for_the_keys(false, false, left),
            "settling, {left} left"
        );
    }

    // Then: only while Enter or the space is down.
    let after = LIST_KEYS_LOOKS - LIST_SETTLE_LOOKS;
    assert!(
        !list_waits_for_the_keys(false, false, after),
        "keys up: the list now"
    );
    assert!(
        list_waits_for_the_keys(true, false, after),
        "Enter down: wait"
    );
    assert!(
        list_waits_for_the_keys(false, true, after),
        "the space down: wait"
    );

    // The looks spent: the list opens all the same.
    assert!(
        !list_waits_for_the_keys(true, true, 0),
        "no look left: the list now"
    );
}

// -----------------------------------------------------------------------------------------
// The parse of 1.9.0, frozen
// -----------------------------------------------------------------------------------------

fn yes() -> bool {
    true
}

/// `[general]` of 1.9.0, field for field as `v1.9.0:src/config.rs` has it: no
/// `deny_unknown_fields`, every key with its default. `theme` went through a bridge that takes any
/// string (`ThemeSetting::from_config_str`), so a string is what it is here.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct GeneralOf190 {
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default = "yes")]
    autostart: bool,
    #[serde(default)]
    language: Language,
    #[serde(default = "system")]
    theme: String,
    #[serde(default)]
    tray_flag: bool,
}

fn system() -> String {
    "system".to_owned()
}

impl Default for GeneralOf190 {
    fn default() -> Self {
        Self {
            enabled: true,
            autostart: true,
            language: Language::default(),
            theme: system(),
            tray_flag: false,
        }
    }
}

/// The top of `Config` of 1.9.0, field for field — the sections other than `[general]` are the
/// types of today, which this stage does not change.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct ConfigOf190 {
    #[serde(default)]
    schema_version: u32,
    #[serde(default)]
    general: GeneralOf190,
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

/// **A build of 1.9.0 reads the file of every choice without a refusal and shows the flag exactly
/// when the flag is chosen** (T-128-1, п. 8 of the ТЗ). The rest of `[general]` is what this build
/// wrote. The price, written in the report: the save of 1.9.0 drops `tray_icon`, and the letters
/// come back here as the plain icon — the flag and the plain icon come back as themselves.
#[test]
fn a_build_of_1_9_0_reads_the_file_of_every_choice_and_shows_the_flag_exactly_for_the_flag() {
    for icon in TrayIcon::ALL {
        let mut config = Config::default();
        config.general.tray_icon = icon;
        config.general.autostart = false;
        config.general.language = Language::En;

        let text = config.to_toml_string().expect("the file must serialise");
        let old: ConfigOf190 = toml::from_str(&text)
            .unwrap_or_else(|e| panic!("1.9.0 parses the file of {icon:?}: {e}"));

        println!("{icon:?}: schema {} in the file", old.schema_version);
        assert_eq!(
            old.general.tray_flag,
            icon == TrayIcon::Flag,
            "{icon:?}: 1.9.0 shows the flag exactly when the flag is chosen"
        );
        assert!(
            !old.general.autostart,
            "{icon:?}: the rest of [general] as written"
        );
        assert_eq!(old.general.language, Language::En, "{icon:?}");

        // The way back and forth: 1.9.0 saves, this build reads.
        let saved_by_190 = toml::to_string(&old).expect("1.9.0 writes the file");
        assert!(
            !saved_by_190.contains("tray_icon"),
            "{icon:?}: the save of 1.9.0 drops the word"
        );

        let (back, _) = read(&saved_by_190);
        let expected = if icon == TrayIcon::Letters {
            TrayIcon::Plain
        } else {
            icon
        };
        assert_eq!(
            back.general.tray_icon, expected,
            "{icon:?}: after a way back to 1.9.0 and its save"
        );
    }
}
