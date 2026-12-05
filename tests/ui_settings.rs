//! The window of the settings on the shell (T-120-20): its pictures for the control point C3.
//!
//! Printed as the product lays the window out — `fit::emergency` at the factor of the table of the
//! language — into the folder `LANGSW_UI_SETTINGS_DIR` names; without it the test prints nothing.
//! The drawing needs the `testing` feature, and so does the whole file.
#![cfg(feature = "testing")]

use lang_switcher::settings::{self, Language};
use lang_switcher::ui::fit;
use lang_switcher::ui::layout::{WindowSize, client_size, window_size};
use lang_switcher::ui::text::{Direction, Text};
use lang_switcher::ui::tokens::Theme;
use lang_switcher::ui::windows::settings as window_of_settings;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::OnceLock;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_AS_DATAFILE, LoadLibraryExW};
use windows::core::PCWSTR;

/// The languages of C3: two straight, the mirror, and English for the words of the note of a refused
/// write (C6 of the sheet).
const LANGUAGES: [Language; 4] = [Language::Ru, Language::De, Language::He, Language::En];

/// The strings of the product binary, built beside the tests.
fn with_product_strings() {
    static PRODUCT: OnceLock<usize> = OnceLock::new();
    let raw = *PRODUCT.get_or_init(|| {
        let exe = std::env::current_exe()
            .expect("the test executable has a path")
            .parent()
            .and_then(Path::parent)
            .expect("the test executable lives in <target>\\debug\\deps")
            .join("LangSwitcher.exe");
        let path: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: a NUL-terminated path owned by this frame; mapped for its resources only.
        let module =
            unsafe { LoadLibraryExW(PCWSTR(path.as_ptr()), None, LOAD_LIBRARY_AS_DATAFILE) }
                .expect("the product binary opens as a data file");
        module.0 as usize
    });
    settings::set_resource_module(HMODULE(std::ptr::without_provenance_mut(raw)));
}

/// Prints every state of the window — six sections and «Несколько раскладок» — × light and dark ×
/// ru, de, he (the mirror) and en × the window as it opens (900 × 540, 208.227), the largest one a
/// person may stretch it to and the least one, 620 × 500, with a list of the layouts beside them.
#[test]
fn print_the_pictures_of_the_window_of_the_settings() {
    use lang_switcher::ui::canvas::{Canvas, Mode};
    use lang_switcher::ui::elements::{self, Look, State};
    use lang_switcher::ui::tokens::Color;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

    let Some(folder) = std::env::var_os("LANGSW_UI_SETTINGS_DIR") else {
        return;
    };
    // SAFETY: the apartment of this test's thread, for the whole test: `Art` keeps pictures past
    // each canvas in memory.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let mut art = lang_switcher::ui::art::Art::new();
    let folder = Path::new(&folder);
    std::fs::create_dir_all(folder).expect("the folder of the pictures");
    with_product_strings();

    // 208.235: the tightest window of the ordinary class too — the small screen the owner looks at.
    let sizes: [(&str, WindowSize); 4] = [
        ("opening", window_size(1920.0, 1040.0)),
        ("largest", client_size(1280.0, 720.0)),
        ("ordinary", client_size(900.0, 540.0)),
        ("least", client_size(620.0, 500.0)),
    ];
    // The languages of C3, or those `LANGSW_UI_SETTINGS_LANGS` names by their tags («bs,lb»): the
    // pictures of a language the fitting is asked about (208.235).
    let languages: Vec<Language> = match std::env::var("LANGSW_UI_SETTINGS_LANGS") {
        Ok(tags) => tags
            .split(',')
            .filter_map(|tag| {
                Language::ALL
                    .into_iter()
                    .find(|language| language.tag().eq_ignore_ascii_case(tag.trim()))
            })
            .collect(),
        Err(_) => LANGUAGES.to_vec(),
    };
    // FR-105, stage E124 (C3 of its TZ) and stage E128: the pictures at the scales of a screen too —
    // LANGSW_UI_SETTINGS_SCALES names a list («1,1.25»), LANGSW_UI_SETTINGS_SCALE one (1.25 — 125 %); the
    // layout is the same in points, the pixels are the scale's. 100 % by default. And only the states whose name
    // starts with LANGSW_UI_SETTINGS_STATES (settings Hotkey, settings General).
    let scales: Vec<f32> = match std::env::var("LANGSW_UI_SETTINGS_SCALES") {
        Ok(list) => list
            .split(',')
            .filter_map(|scale| scale.trim().parse().ok())
            .collect(),
        Err(_) => vec![
            std::env::var("LANGSW_UI_SETTINGS_SCALE")
                .ok()
                .and_then(|scale| scale.trim().parse().ok())
                .unwrap_or(1.0),
        ],
    };
    let states =
        std::env::var("LANGSW_UI_SETTINGS_STATES").unwrap_or_else(|_| "settings".to_owned());
    let mut lines = Vec::new();
    for language in languages {
        let rtl = language.is_rtl();
        let direction = if rtl {
            Direction::RightToLeft
        } else {
            Direction::LeftToRight
        };
        let text = Text::new(language.tag(), direction).expect("DirectWrite");
        for (state, window) in lang_switcher::ui::windows::catalogue(language)
            .into_iter()
            .filter(|(name, _)| name.starts_with(&states))
        {
            for theme in [Theme::Light, Theme::Dark] {
                for (name, size) in sizes {
                    for scale in scales.iter().copied() {
                        let k = fit::k_for(language.tag(), size.class);
                        let layout = fit::emergency(&window, size, k, rtl, &text);
                        let look = Look {
                            theme,
                            rtl,
                            b: layout.b,
                            h: size.h,
                            text: &text,
                        };
                        let mut canvas = Canvas::in_memory(size.w, size.h, scale, Mode::Direct2D)
                            .expect("a canvas");
                        canvas.frame_with(Some(&mut art), |painter| {
                            painter.clear(Color::Bg.get(theme));
                            for item in &layout.items {
                                elements::draw(
                                    painter,
                                    &look,
                                    &item.part,
                                    item.rect,
                                    State::NORMAL,
                                );
                            }
                        });
                        let shade = if theme == Theme::Dark {
                            "dark"
                        } else {
                            "light"
                        };
                        let percent = format!("-{}", (scale * 100.0).round() as u32);
                        let file = folder.join(format!(
                            "{}-{}-{shade}-{name}{percent}.png",
                            state.replace(' ', "-"),
                            language.tag()
                        ));
                        canvas.save_png(&file).expect("the picture is written");
                        lines.push(format!(
                            "{state}|{}|{shade}|{name}|{:.0}x{:.0}|B {:.2}|k {:.3}|fits {}|short {:.1}",
                            language.tag(),
                            size.w,
                            size.h,
                            layout.b,
                            layout.k,
                            layout.shortfall.fits(),
                            layout.shortfall.h
                        ));
                    }
                }
            }
        }
    }
    std::fs::write(folder.join("settings-layouts.txt"), lines.join("\r\n")).expect("the list");
}

/// **The list of «Исключения» takes what the section leaves** — in the least window too, where a
/// list of its natural six rows would push the two ways to add one under the rule of the buttons.
#[test]
fn the_list_of_exclusions_takes_what_the_section_leaves() {
    use lang_switcher::ui::layout::Part;

    with_product_strings();
    for language in [Language::Ru, Language::De, Language::Ml, Language::Ta] {
        let text = Text::new(language.tag(), Direction::LeftToRight).expect("DirectWrite");
        let (_, window) = window_of_settings::states(language)
            .into_iter()
            .find(|(name, _)| name == "settings Exclusions")
            .expect("the state of «Исключения»");
        let size = client_size(620.0, 500.0);
        let layout = fit::emergency(
            &window,
            size,
            fit::k_for(language.tag(), size.class),
            false,
            &text,
        );
        let rows = layout
            .items
            .iter()
            .filter(|item| matches!(item.part, Part::ListRow { .. }))
            .count();
        let rule = layout
            .items
            .iter()
            .find(|item| matches!(item.part, Part::ButtonRule))
            .map(|item| item.rect.y)
            .expect("the rule over the row of buttons");
        // The content is what starts above the rule — the buttons of the sections among it.
        let lowest = layout
            .items
            .iter()
            .filter(|item| item.rect.y < rule && !matches!(item.part, Part::Panel))
            .map(|item| item.rect.y + item.rect.h)
            .fold(0.0_f32, f32::max);
        println!(
            "{language:?}: rows {rows}, rule {rule}, lowest {lowest}, shortfall {:?}, k {}",
            layout.shortfall, layout.k
        );
        assert!(
            (1..=6).contains(&rows),
            "{language:?}: the list shows what the room lets it, {rows} rows"
        );
        // ⚠ Not `layout.shortfall`: the core measures it from the natural height, where a list in a
        // fill has its six rows (reported to the core, T-120-20).
        assert!(lowest <= rule, "{language:?}: nothing under the rule");
    }
}

/// The words of «Диагностика» from its block «Состояние» on: the block is the last of the section.
fn the_block_of_the_state(language: Language, state: &str) -> Option<String> {
    let (_, window) = window_of_settings::states(language)
        .into_iter()
        .find(|(name, _)| name == state)?;
    let words = format!("{:?}", window.body);
    let at = words.find("Status {")?;
    Some(words[at..].to_owned())
}

/// **T-120-21 — the red before.** The block «Состояние» speaks to a person until «Подробности для
/// автора» is pressed: the state, what is fixed, the key, the start with Windows — and not one word of
/// the developer (the registry and its path, the published exclusions).
#[test]
fn the_block_of_the_state_speaks_to_a_person_before_the_details() {
    with_product_strings();
    for (language, words) in [
        (Language::Ru, ["реестр", "hkcu", "опубликован", "\\"]),
        (Language::En, ["registry", "hkcu", "published", "\\"]),
    ] {
        let block = the_block_of_the_state(language, "settings Diagnostics")
            .unwrap_or_else(|| panic!("{language:?}: «Диагностика» has the block «Состояние»"));
        println!("{language:?}: {block}");
        let lower = block.to_lowercase();
        for word in words {
            assert!(
                !lower.contains(word),
                "{language:?}: «{word}» stands in the block before «Подробности для автора»"
            );
        }
        let details = format!(
            "{:?}",
            window_of_settings::details_states(language)[0].1.body
        );
        assert!(
            details.to_lowercase().contains("hkcu"),
            "{language:?}: «Подробности для автора» opens the lines of the author"
        );
    }
}

/// **Three states, three first lines, three dots — the head of the menu's own** (T-120-21): one
/// source, `tray_menu::status`.
#[test]
fn the_three_states_of_the_program_are_the_menus_three() {
    use lang_switcher::ui::windows::tray_menu;

    with_product_strings();
    for (state, enabled, fail_safe) in [
        ("settings Diagnostics", true, false),
        ("settings Diagnostics paused", false, false),
        ("settings Diagnostics restart", false, true),
    ] {
        let (dot, words) = tray_menu::status(enabled, fail_safe);
        let expected = format!(
            "Status {{ state: {dot:?}, words: {:?} }}",
            settings::text_in(Language::Ru, words)
        );
        let block = the_block_of_the_state(Language::Ru, state).expect("the block");
        assert!(
            block.starts_with(&expected),
            "{state}: {expected} — the block begins {}",
            &block[..block.len().min(80)]
        );
    }
}

/// **«Подробности для автора» shows the four lines as they were, the path of the `Run` key on a line
/// of its own** (the mock-up's `.spath`), in the face of code.
#[test]
fn the_details_show_the_lines_of_the_author_with_the_path_apart() {
    with_product_strings();
    let block = format!(
        "{:?}",
        window_of_settings::details_states(Language::Ru)[0].1.body
    );
    let path = r"C:\Program Files\Lang_Switcher\LangSwitcher.exe";
    let code_lines = block.matches("Text(Code,").count();
    assert_eq!(code_lines, 5, "four lines and the path apart: {block}");
    assert!(
        block.contains(&format!("Text(Code, {path:?})")),
        "the path is a line of its own"
    );
    assert!(
        block.contains(&format!(
            "Text(Code, {:?})",
            settings::text_in(Language::Ru, settings::IDS_STATE_AUTOSTART).replace(
                "{0}",
                settings::text_in(Language::Ru, settings::IDS_AUTOSTART_PRESENT)
                    .replace("{0}", "")
                    .trim_end_matches([',', ' '])
            )
        )),
        "the line of the `Run` key keeps its words: {block}"
    );
}

/// **«Копировать» puts the four lines on the clipboard word for word; «Закрыть» closes; the window
/// opens at the least size** (T-120-21 Б, C6 (а)).
#[test]
fn the_window_of_the_details_copies_the_lines_and_closes() {
    use lang_switcher::ui::host::{Content, Reply};
    use lang_switcher::ui::scene::Event;
    use lang_switcher::ui::windows::settings::{Details, DetailsId, Program};
    use std::cell::RefCell;
    use std::rc::Rc;

    with_product_strings();
    let program = Program {
        enabled: true,
        fail_safe: false,
        details: vec![
            "line one".to_owned(),
            "line two".to_owned(),
            r"Autostart: yes, C:\Program Files\Lang_Switcher\LangSwitcher.exe".to_owned(),
            "line four".to_owned(),
        ],
        path: Some(r"C:\Program Files\Lang_Switcher\LangSwitcher.exe".to_owned()),
    };
    let copied = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&copied);
    let mut details = Details::new(
        Language::Ru,
        lang_switcher::theme::ThemeSetting::Light,
        program.clone(),
        Box::new(move |words: &str| {
            log.borrow_mut().push(words.to_owned());
            true
        }),
    );

    let stays = details.event(Event::Pressed(DetailsId::Copy));
    let closes = details.event(Event::Pressed(DetailsId::Close));

    assert_eq!(stays, Reply::Stay, "«Копировать» leaves the window open");
    assert_eq!(
        copied.borrow().as_slice(),
        [program.details.join("\r\n")],
        "and puts the four lines on the clipboard word for word"
    );
    assert_eq!(closes, Reply::Close, "«Закрыть» closes");
    assert!(
        details.least(),
        "the window opens at the least size of the passport"
    );
    assert_eq!(
        details.shown_lines()[2..4],
        [
            "Autostart: yes".to_owned(),
            r"C:\Program Files\Lang_Switcher\LangSwitcher.exe".to_owned()
        ],
        "the path of the `Run` key on a line of its own"
    );
}

/// **«Подробности для автора» opens a window of the shell owned by the window of the settings.**
#[test]
fn the_details_open_a_window_owned_by_the_settings() {
    use lang_switcher::ui::windows::settings::{Program, open_details, testing};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GW_OWNER, GetWindow, WINDOW_EX_STYLE, WS_POPUP,
    };
    use windows::core::w;

    with_product_strings();
    // SAFETY: a hidden window of this thread stands in for the window of the settings.
    let owner = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("owner"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
    }
    .expect("a window of this thread");
    let details = testing::hidden_while(|| {
        open_details(
            owner,
            Language::Ru,
            lang_switcher::theme::ThemeSetting::Light,
            Program::default(),
        )
    });
    // SAFETY: windows of this thread.
    let owned_by = details.map(|window| unsafe { GetWindow(window, GW_OWNER) });
    if let Some(window) = details {
        // SAFETY: a window of this thread.
        let _ = unsafe { DestroyWindow(window) };
    }
    // SAFETY: the window made above.
    let _ = unsafe { DestroyWindow(owner) };

    assert!(details.is_some(), "the window of the details opens");
    assert_eq!(
        owned_by.and_then(Result::ok),
        Some(owner),
        "owned by the window of the settings"
    );
}

/// **The C3 of T-120-20 (решение 208.160): every section shows its subtitle under its title, and the
/// window its own eyebrow** — `IDS_SETTINGS_EYEBROW`, not the word of the wizard it borrowed before.
/// English and German tell the two keys apart («Settings» against «The settings», «Einstellungen»);
/// in Russian both say «Настройки».
#[test]
fn every_section_shows_its_subtitle_and_the_eyebrow_of_its_own() {
    with_product_strings();
    let sections = [
        ("settings General", settings::IDS_SECTION_GENERAL_SUB),
        ("settings Hotkey", settings::IDS_SECTION_HOTKEY_SUB),
        ("settings Extra", settings::IDS_SECTION_EXTRA_KEYS_SUB),
        ("settings Layouts", settings::IDS_SECTION_LAYOUTS_SUB),
        ("settings Exclusions", settings::IDS_SECTION_EXCLUSIONS_SUB),
        (
            "settings Diagnostics",
            settings::IDS_SECTION_DIAGNOSTICS_SUB,
        ),
    ];
    // French, not German: after the wave of translations both German words are «Einstellungen», and
    // the check could not tell the two keys apart.
    for language in [Language::Ru, Language::En, Language::Fr] {
        let eyebrow = settings::text_in(language, settings::IDS_SETTINGS_EYEBROW);
        if language != Language::Ru {
            // ⚠ Контроль: where the two keys say the same, the check below proves nothing.
            assert_ne!(
                eyebrow,
                settings::text_in(language, settings::IDS_WIZARD_ATTACH_SETTINGS),
                "{language:?}: the eyebrow and the word of the wizard must differ for this check"
            );
        }
        let states = window_of_settings::states(language);
        for (state, subtitle) in sections {
            let (_, window) = states
                .iter()
                .find(|(name, _)| name == state)
                .unwrap_or_else(|| panic!("{state}"));
            let words = format!("{:?}", window.body);
            let subtitle = settings::text_in(language, subtitle);
            assert!(
                words.contains(&format!("eyebrow: Some({eyebrow:?})")),
                "{language:?} {state}: the eyebrow of its own, «{eyebrow}»"
            );
            assert!(
                words.contains(&format!("subtitle: Some({subtitle:?})")),
                "{language:?} {state}: the subtitle under the title, «{subtitle}»"
            );
        }
    }
}

/// **T-120-22 Б: «Нашли ошибку в переводе?» stands under «Язык интерфейса» in every language but
/// Russian** — the language the others are translated from. A usual button, the very next element
/// after the choice of the language and before the theme.
#[test]
fn the_translation_button_stands_under_the_language_in_every_language_but_russian() {
    with_product_strings();
    for language in LANGUAGES {
        let states = window_of_settings::states(language);
        let (_, window) = states
            .iter()
            .find(|(name, _)| name == "settings General")
            .expect("the window has «Общие»");
        let body = format!("{:?}", window.body);
        let choice = body.find("id: Language").expect("«Язык интерфейса»");
        let theme = body.find("id: Theme").expect("«Тема»");
        let button = body.find("id: Translation");
        println!("{language:?}: language at {choice}, button at {button:?}, theme at {theme}");

        if language == Language::Ru {
            assert_eq!(button, None, "Russian has no «Нашли ошибку в переводе?»");
            continue;
        }
        let at = button.unwrap_or_else(|| panic!("{language:?}: the button is there"));
        let between = &body[at..theme];
        let label = format!(
            "{:?}",
            settings::text_in(language, settings::IDS_TRANSLATION_REPORT)
        );
        assert!(
            choice < at && between.contains("kind: Normal") && between.contains(&label),
            "{language:?}: the button {label} under the language and above the theme: {between}"
        );
    }
}

/// **T-120-22 Б, C6 of the sheet, (г): the note of a refused write takes the place of «Нашли ошибку
/// в переводе?»** — with the note over «Общие», the button is not there; without it, it is. The note
/// is temporary, and the button comes back with the next change.
#[test]
fn the_note_of_a_refused_write_takes_the_place_of_the_translation_button() {
    with_product_strings();
    let states = window_of_settings::states(Language::De);
    let body = |name: &str| {
        let (_, window) = states
            .iter()
            .find(|(state, _)| state == name)
            .unwrap_or_else(|| panic!("the window has the state {name}"));
        format!("{:?}", window.body)
    };
    let (plain, refused) = (body("settings General"), body("settings General refused"));
    let note = format!(
        "{:?}",
        settings::text_in(Language::De, settings::IDS_SETTINGS_NOT_SAVED)
    );

    assert!(
        refused.contains(&note) && !plain.contains(&note),
        "the control: the note stands in the one state and not in the other"
    );
    assert!(
        plain.contains("id: Translation"),
        "without the note, the button is there"
    );
    assert!(
        !refused.contains("id: Translation"),
        "with the note, the button is not"
    );
}

/// **208.209, AUDIT-180 Н3, Н4, Н10 — the switches in a group of rows, with their hints.** In
/// «Общие» the five switches stand in one group of rows (passport §3), the flag with its hint under
/// its label; in «Диагностика» «Вести журнал» stands in a group of its own with the hint of what the
/// journal holds.
#[test]
fn the_switches_of_the_settings_stand_in_groups_of_rows_with_their_hints() {
    with_product_strings();
    let states = window_of_settings::states(Language::Ru);
    let body = |name: &str| {
        let (_, window) = states
            .iter()
            .find(|(state, _)| state == name)
            .unwrap_or_else(|| panic!("the window has the state {name}"));
        format!("{:?}", window.body)
    };
    let quoted = |id| format!("{:?}", settings::text_in(Language::Ru, id));

    let general = body("settings General");
    let group = general.find("Group([").expect("«Общие»: a group of rows");
    // The group ends where «Язык интерфейса» begins (its own line since 06b7c9c, not a pair).
    let end = general
        .find("id: Language")
        .expect("«Общие»: the choice of the language under the group");
    let rows = &general[group..end];
    for id in ["id: Autostart", "id: Sound", "id: Selection", "id: Updates"] {
        assert!(rows.contains(id), "«Общие»: {id} in the group: {rows}");
    }
    // T-128-3: the check box of the flag became the choice «Значок в трее» under the group.
    let group_end = rows.find("id: Updates").expect("the last switch");
    let choice = rows
        .find("Segments { id: TrayIcon")
        .expect("«Общие»: the choice of the tray icon");
    assert!(
        group_end < choice,
        "the choice stands under the switches: {rows}"
    );
    // Решение 208.269: no line under the choice — the language follows it.
    assert!(
        !rows[choice..].contains("Text("),
        "«Общие»: nothing between the choice and the language: {rows}"
    );

    let diagnostics = body("settings Diagnostics");
    let at = diagnostics
        .find("Group([Toggle { id: Log")
        .expect("«Диагностика»: «Вести журнал» in a group of its own");
    // Stage E125 (T-125-6, решения 208.266, 208.280, 208.281): the hint is what the journal holds
    // and its limits, and the black box — two strings, one hint, no line under the frame.
    let hint = format!(
        "{} {}",
        settings::text_in(Language::Ru, settings::IDS_LOG_ENABLED_SUB),
        settings::text_in(Language::Ru, settings::IDS_BLACKBOX_NOTE)
    );
    assert!(
        diagnostics[at..].contains(&format!("hint: Some({hint:?})")),
        "«Диагностика»: the hint of the journal"
    );
}

/// ⭐ **Решение 208.263 (stage E124) — the third key stands in «Дополнительные клавиши», the section
/// after «Горячие клавиши»**, and «Горячие клавиши» is the section of 1.9.0 again: one key or two, no
/// group of the third in any state of its own. The new section opens with the switch of the third key;
/// its warning takes the place of the group.
#[test]
fn the_third_key_stands_in_the_extra_keys_after_the_hotkeys() {
    with_product_strings();
    let states = window_of_settings::states(Language::Ru);
    let body = |name: &str| {
        let (_, window) = states
            .iter()
            .find(|(state, _)| state == name)
            .unwrap_or_else(|| panic!("the window has the state {name}"));
        format!("{:?}", window.body)
    };
    let third = ["ReplaceOn", "ReplaceKey", "ReplaceLink", "ReplaceWarnOn"];
    // The words of 208.263.
    for (id, ru, en) in [
        (
            settings::IDS_GROUP_EXTRA_KEYS,
            "Дополнительные клавиши",
            "Extra keys",
        ),
        (
            settings::IDS_SECTION_EXTRA_KEYS_SUB,
            "Замена знаков и смена регистра — по своим клавишам, по желанию",
            "Symbol replacement and case change — on keys of your own, if you want them",
        ),
    ] {
        assert_eq!(settings::text_in(Language::Ru, id), ru);
        assert_eq!(settings::text_in(Language::En, id), en);
    }

    let hotkeys: Vec<_> = states
        .iter()
        .filter(|(name, _)| name.starts_with("settings Hotkey"))
        .collect();
    assert!(hotkeys.len() > 10, "the states of «Горячие клавиши»");
    for (name, window) in hotkeys {
        let shown = format!("{:?}", window.body);
        for id in third {
            assert!(
                !shown.contains(&format!("id: {id}")),
                "{name}: {id} stands in «Горячие клавиши»"
            );
        }
    }

    let extra = body("settings Extra");
    let line = |id| format!("{:?}", settings::text_in(Language::Ru, id));
    assert!(
        extra.contains(&format!(
            "{}, {}",
            line(settings::IDS_GROUP_HOTKEY),
            line(settings::IDS_GROUP_EXTRA_KEYS)
        )),
        "«Дополнительные клавиши» right after «Горячие клавиши» in the panel: {extra}"
    );
    assert!(
        extra.contains("Group([Toggle { id: ReplaceOn"),
        "«Дополнительные клавиши»: the switch of the third key in a group: {extra}"
    );
    assert!(
        extra.contains("id: ReplaceLink"),
        "«Дополнительные клавиши»: the link of the signs under the switch: {extra}"
    );
    assert!(
        body("settings Extra replace").contains("id: ReplaceKeySet"),
        "«Дополнительные клавиши»: the field and «Задать» while the third key is on"
    );
    let warning = body("settings Extra warning");
    assert!(
        warning.contains("id: ReplaceWarnOn") && !warning.contains("id: ReplaceOn"),
        "«Дополнительные клавиши»: the warning takes the place of the group: {warning}"
    );
}

/// **The stand of 23.11 (208.209, AUDIT-180 О5, Н5) — «Оформление» stays a segmented switch.** In a
/// half of a pair beside «Язык интерфейса» its three segments did not fit and turned into a choice
/// field; on a line of its own across the column, under the language, they are segments — in the
/// window of 900 × 540 and in the narrowest one, in Russian and German.
#[test]
fn the_theme_of_the_settings_stays_a_segmented_switch_under_the_language() {
    use lang_switcher::ui::layout::Part;

    with_product_strings();
    for language in [Language::Ru, Language::De] {
        let text = Text::new(language.tag(), Direction::LeftToRight).expect("DirectWrite");
        let (_, window) = window_of_settings::states(language)
            .into_iter()
            .find(|(name, _)| name == "settings General")
            .expect("the state of «Общие»");
        for size in [client_size(900.0, 540.0), client_size(620.0, 500.0)] {
            let layout = fit::emergency(
                &window,
                size,
                fit::k_for(language.tag(), size.class),
                false,
                &text,
            );
            // T-128-3: the choice of the tray icon is a segmented switch too, above the language —
            // «Оформление» is the last one.
            let track = layout
                .items
                .iter()
                .rfind(|item| matches!(item.part, Part::Track))
                .map(|item| item.rect);
            let language_field = layout
                .items
                .iter()
                .find(|item| matches!(item.part, Part::Field { .. }))
                .map(|item| item.rect)
                .expect("the choice field of the language");
            let track = track.unwrap_or_else(|| {
                panic!(
                    "{language:?} {size:?}: «Оформление» is a segmented switch, not a choice field"
                )
            });
            assert!(
                track.y > language_field.bottom() && track.w >= language_field.w,
                "{language:?} {size:?}: the segments under the language, across the column: \
                 {track:?} {language_field:?}"
            );
        }
    }
}

/// **Task T-128-3, решения 208.262 (5), 208.263 (5) — «Значок в трее: Обычный | Флаг | Буквы» in
/// «Общие»:** a segmented switch under its label with the label «новое» after it, each segment with
/// its icon of 16 × 16 before the words — the icon of the program, then the flag and the letters of
/// the language of the interface as the tray draws them (`flags::face_of_language`,
/// `flags::letters_of_language` of its LANGID) — in the narrow and the wide window, in Russian,
/// English and Hebrew (mirrored); no line under it (решение 208.269).
///
/// Red before (on `df30cf3`): «Общие» had the check box `TrayFlag` and no segment with an icon.
#[test]
fn the_choice_of_the_tray_icon_shows_each_choice_with_its_icon() {
    use lang_switcher::flags;
    use lang_switcher::ui::layout::Part;
    use lang_switcher::ui::scene::SegmentIcon;

    with_product_strings();
    for language in [Language::Ru, Language::En, Language::He] {
        let direction = if language.is_rtl() {
            Direction::RightToLeft
        } else {
            Direction::LeftToRight
        };
        let text = Text::new(language.tag(), direction).expect("DirectWrite");
        let (_, window) = window_of_settings::states(language)
            .into_iter()
            .find(|(name, _)| name == "settings General")
            .expect("the state of «Общие»");
        let langid = language.langid();
        let wanted = [
            SegmentIcon::App,
            SegmentIcon::Face(flags::face_of_language(langid)),
            SegmentIcon::Face(flags::letters_of_language(langid)),
        ];
        let words = [
            settings::IDS_TRAY_ICON_PLAIN,
            settings::IDS_TRAY_ICON_FLAG,
            settings::IDS_TRAY_ICON_LETTERS,
        ]
        .map(|id| settings::text_in(language, id));

        for size in [client_size(900.0, 540.0), client_size(620.0, 500.0)] {
            let layout = fit::emergency(
                &window,
                size,
                fit::k_for(language.tag(), size.class),
                language.is_rtl(),
                &text,
            );
            let segments: Vec<(String, Option<SegmentIcon>, bool)> = layout
                .items
                .iter()
                .filter_map(|item| match &item.part {
                    Part::Segment {
                        label,
                        icon,
                        selected,
                        ..
                    } if icon.is_some() => Some((label.clone(), icon.clone(), *selected)),
                    _ => None,
                })
                .collect();
            let what = format!("{language:?} {size:?}");

            assert_eq!(
                segments.len(),
                3,
                "{what}: three segments with icons: {segments:?}"
            );
            for (index, (label, icon, selected)) in segments.iter().enumerate() {
                assert_eq!(label, &words[index], "{what}: the words of segment {index}");
                assert_eq!(icon.as_ref(), Some(&wanted[index]), "{what}: its icon");
                assert_eq!(*selected, index == 0, "{what}: «Обычный» is the default");
            }
            assert!(
                matches!(wanted[1], SegmentIcon::Face(flags::Face::Flag(_))),
                "{language:?}: the language of the interface has a flag"
            );

            let badge = layout
                .items
                .iter()
                .position(|item| matches!(item.part, Part::Badge { .. }));
            let first_segment = layout
                .items
                .iter()
                .position(|item| matches!(&item.part, Part::Segment { icon: Some(_), .. }));
            assert!(
                badge.is_some() && badge < first_segment,
                "{what}: the label «новое» after the label, over the segments"
            );
        }
    }
}

/// **AUDIT-180 Мн1 — the state in the head of the menu in small letters.** The head of the menu of
/// the icon says «работает», «приостановлена», «нужен перезапуск» after its dot, as the mock-up of
/// the menu has it; the block «Состояние» of the settings keeps the words that begin a line.
#[test]
fn the_head_of_the_menu_says_the_state_in_small_letters() {
    use lang_switcher::ui::windows::tray_menu;

    with_product_strings();
    let menus = tray_menu::states(Language::Ru);
    for (name, enabled, fail_safe) in [
        ("menu", true, false),
        ("menu-paused", false, false),
        ("menu-restart", false, true),
    ] {
        let (dot, block) = tray_menu::status(enabled, fail_safe);
        let head = settings::text_in(Language::Ru, tray_menu::head_words(dot));
        let block = settings::text_in(Language::Ru, block);
        let (_, window) = menus
            .iter()
            .find(|(state, _)| state == name)
            .unwrap_or_else(|| panic!("the menu has the state {name}"));
        let body = format!("{:?}", window.body);
        assert!(
            body.contains(&format!("MenuHead {{ state: {dot:?}, words: {head:?} }}")),
            "{name}: the head says {head:?}: {}",
            &body[..body.len().min(120)]
        );
        assert!(
            head.chars().next().is_some_and(char::is_lowercase)
                && block.chars().next().is_some_and(char::is_uppercase)
                && head == block.to_lowercase(),
            "{name}: the head {head:?} is the block's {block:?} in small letters"
        );
    }
}

/// **Z16 (208.210): a tab of a section holds its whole label, the chosen one in its bold** — on a
/// screen of 800 × 600 the sections stand in a row of tabs, and the chosen «Общие», drawn bold in a
/// tab measured for the regular type, was cut to «Общ…» with room to spare. Every section chosen in
/// turn (a state of the catalogue each), in the languages of C3, on the small screen and in the
/// least window, measured by DirectWrite in the weight each tab is drawn in.
#[test]
fn a_tab_of_a_section_holds_its_label_in_the_weight_it_is_drawn_in() {
    use lang_switcher::ui::layout::Part;
    use lang_switcher::ui::text::{Measure, Style, Wrap};
    use lang_switcher::ui::tokens::{Role, SECTION_PAD};

    with_product_strings();
    // The work area of an 800 × 600 screen over a taskbar of 48, and the least window.
    let sizes = [window_size(800.0, 552.0), client_size(620.0, 500.0)];
    let mut cut = Vec::new();
    let mut tabs_seen = 0;
    for language in LANGUAGES {
        let rtl = language.is_rtl();
        let direction = if rtl {
            Direction::RightToLeft
        } else {
            Direction::LeftToRight
        };
        let text = Text::new(language.tag(), direction).expect("DirectWrite");
        for (state, window) in lang_switcher::ui::windows::catalogue(language)
            .into_iter()
            .filter(|(name, _)| name.starts_with("settings"))
        {
            for size in sizes {
                let k = fit::k_for(language.tag(), size.class);
                let layout = fit::emergency(&window, size, k, rtl, &text);
                let pad = SECTION_PAD.h.at(layout.b);
                for item in &layout.items {
                    let Part::Section { current, label, .. } = &item.part else {
                        continue;
                    };
                    tabs_seen += 1;
                    let role = if *current { Role::Strong } else { Role::Body };
                    let style = Style::of(role, layout.b, layout.size.h);
                    let need = text.measure(label, style, Wrap::OneLine, f32::MAX).width;
                    let room = item.rect.w - pad * 2.0;
                    if need > room + 0.01 {
                        cut.push(format!(
                            "{} {state} {:.0}x{:.0}: «{label}» {role:?} needs {need:.1}, has {room:.1}",
                            language.tag(),
                            size.w,
                            size.h
                        ));
                    }
                }
            }
        }
    }
    assert!(tabs_seen > 0, "the states show their sections");
    assert!(
        cut.is_empty(),
        "labels cut in their tabs:\n{}",
        cut.join("\n")
    );
}

/// **AUDIT-180b Н1 (решения 208.227, 208.230)** — the groups of every section stand a block apart,
/// as the passport (§3 «между блоками 1 B») and the mock-up have them: the content under the tabs is
/// a column, whose gap is `BLOCK_GAP` (`ui_layout`,
/// `a_column_stands_its_blocks_a_block_gap_apart_and_rows_a_line_gap_apart`), not rows. «Общие»
/// (208.230): a block only between the switches and «Язык интерфейса»; the language, its button and
/// the theme — rows, half a block; while the note of a refused write stands, all of «Общие». Red
/// before: rows everywhere, half a block — the label «Язык интерфейса» nearer the group above it
/// than its own field.
#[test]
fn the_groups_of_every_section_stand_a_block_apart() {
    use lang_switcher::ui::scene::Node;

    with_product_strings();
    for language in [Language::Ru, Language::De] {
        let states = window_of_settings::states(language);
        assert!(states.len() >= 6, "the six sections at the least");
        for (name, window) in states {
            let Node::Column(body) = &window.body else {
                panic!("{name}: the body is a column")
            };
            let Some(Node::Fill(content)) = body.last() else {
                panic!("{name}: the section takes the rest of the column")
            };
            let Node::Column(groups) = &**content else {
                panic!("{language:?} {name}: the groups of the section are not a block apart")
            };
            if !name.starts_with("settings General") {
                continue;
            }
            if name == "settings General refused" {
                // While the note of a refused write stands over «Общие», the groups close up to half
                // a block (208.230: else de and ta go out of the least window by half a point).
                assert!(
                    matches!(&groups[..], [Node::Rows(_)]),
                    "{language:?} {name}: the note and the groups half a block apart"
                );
                continue;
            }
            let [switches, rows] = &groups[..] else {
                panic!(
                    "{language:?} {name}: «Общие» is the switches and the rows under them, a block apart"
                )
            };
            let (switches, rows) = (format!("{switches:?}"), format!("{rows:?}"));
            assert!(
                switches.contains("id: Autostart") && !switches.contains("id: Language"),
                "{language:?} {name}: the switches first: {switches}"
            );
            assert!(
                rows.starts_with("Rows(")
                    && rows.contains("id: Language")
                    && rows.contains("id: Theme"),
                "{language:?} {name}: the language and the theme half a block apart: {rows}"
            );
        }
    }
}

/// ⭐ **FR-106, stage E127 (208.263 (3)) — the fourth key stands in «Дополнительные клавиши» under
/// the third**, one body (`ExtraKey`): both switches at rest, the switch of the change of case after
/// the replacement of signs; both on — two fields and two «Задать»; the warning of turning it on takes
/// the place of both groups; the words of section 2 of the TZ (208.264 (1)), and en.
#[test]
fn the_fourth_key_stands_under_the_third_in_the_extra_keys() {
    with_product_strings();
    let states = window_of_settings::states(Language::Ru);
    let body = |name: &str| {
        let (_, window) = states
            .iter()
            .find(|(state, _)| state == name)
            .unwrap_or_else(|| panic!("the window has the state {name}"));
        format!("{:?}", window.body)
    };
    for (id, ru, en) in [
        (settings::IDS_CASE_LABEL, "Сменить регистр:", "Change case:"),
        (
            settings::IDS_CASE_HINT_OFF,
            "По своей клавише: пРИВЕТ → ПРИВЕТ → привет → Привет.",
            "With a key of your own: hELLO → HELLO → hello → Hello.",
        ),
        (
            settings::IDS_CASE_HINT_ON,
            "Меняет регистр выделенного или последнего слова: ВСЕ ЗАГЛАВНЫЕ → все строчные → С заглавной.",
            "Changes the case of the selection or the last word: ALL CAPS → all lowercase → Sentence case.",
        ),
        (
            settings::IDS_CASE_WARN_TITLE,
            "Смена регистра может мешать работе",
            "Case change can get in the way",
        ),
        (
            settings::IDS_CAPTURE_TAKEN_CASE,
            "Эта клавиша уже меняет регистр — выберите другую.",
            "This key already changes case — choose another.",
        ),
        (
            settings::IDS_STATUS_CASE_KEY,
            "Смена регистра: {0}",
            "Case change: {0}",
        ),
    ] {
        assert_eq!(settings::text_in(Language::Ru, id), ru);
        assert_eq!(settings::text_in(Language::En, id), en);
    }
    assert!(
        settings::text_in(Language::Ru, settings::IDS_CASE_WARN_TEXT)
            .starts_with("Клавиша смены регистра срабатывает во всех программах:"),
        "the warning of section 2, п. 4"
    );

    let at_rest = body("settings Extra");
    let replace = at_rest
        .find("Toggle { id: ReplaceOn")
        .expect("the third switch");
    let case = at_rest
        .find("Toggle { id: CaseOn")
        .expect("the fourth switch");
    assert!(
        replace < case,
        "the change of case under the replacement: {at_rest}"
    );
    assert!(
        !at_rest.contains("id: CaseKeySet"),
        "off: no field of the fourth key"
    );

    let both = body("settings Extra both");
    for id in ["ReplaceKeySet", "CaseKeySet", "ReplaceOn", "CaseOn"] {
        assert!(
            both.contains(&format!("id: {id}")),
            "both on: {id} — {both}"
        );
    }

    let warning = body("settings Extra case warning");
    assert!(
        warning.contains("id: CaseWarnOn")
            && warning.contains("id: CaseWarnOff")
            && !warning.contains("id: CaseOn")
            && !warning.contains("id: ReplaceOn"),
        "the warning takes the place of both groups: {warning}"
    );
    assert!(
        body("settings Diagnostics four keys").contains(
            &settings::text_in(Language::Ru, settings::IDS_STATUS_CASE_KEY).replace("{0}", "F9")
        ),
        "«Состояние» names the fourth key"
    );
}
