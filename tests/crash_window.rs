//! **Stage E125, task T-125-6** (решения 208.265 (2), 208.266): what a person sees of the black box —
//! the window in the corner after an abnormal end of the previous run, the box «Сведения о сбое» of
//! «Что приложить?» and what it puts into the letter, the label and the foot of the journal by the
//! switch of the full journal (208.264 (1)), and the two lines of «Диагностика». The words are those of
//! section 2 of the TZ, accepted by the owner; en is the executor's.
//!
//! `LANGSW_UI_CRASH_DIR` set — [`print_the_pictures_of_the_crash_window`] prints the frames of C3.

#![cfg(feature = "testing")]

use lang_switcher::corner::{self, Action};
use lang_switcher::diag::blackbox::Opened;
use lang_switcher::letters;
use lang_switcher::letters::report::{Attach, Draft, Facts, build};
use lang_switcher::settings::{self, Language};
use lang_switcher::ui::windows::{self as shell, settings as window_of_settings};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::OnceLock;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_AS_DATAFILE, LoadLibraryExW};
use windows::core::PCWSTR;

/// The strings of the product binary, built beside the tests — as `tests\ui_settings.rs` takes them.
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

/// A black box that remembers an abnormal end, in the lines the box writes.
const BOX: &str = "previous ended abnormally, noticed 2026-12-05 09:12:05.118; started 2026-12-04 09:11:58.402; \
                   last sign of life 2026-12-04 12:24:01.502; ran 11523100 ms; version 2.0.0; windows 19045\n\
                   previous crash 2026-12-04 12:24:01.502 panic at src/hook.rs:812, thread input";

fn facts(crash: &str, on_disk: bool) -> Facts {
    Facts {
        version: "2.0.0".to_owned(),
        windows: "Windows 10 Pro 22H2 19045".to_owned(),
        journal: "12:04:11 hook.install ok".to_owned(),
        journal_entries: 1,
        crash: crash.to_owned(),
        journal_on_disk: on_disk,
        ..Facts::default()
    }
}

/// The ten strings 3460…3469 say the words of section 2 of the TZ in Russian, and the executor's in
/// English.
#[test]
fn the_ten_strings_say_the_words_of_section_two() {
    with_product_strings();
    for (id, ru, en) in [
        (settings::IDS_CORNER_CRASH, "прошлый запуск", "last run"),
        (
            settings::IDS_CRASH_TITLE,
            "Прошлый запуск закончился неожиданно",
            "The last run ended unexpectedly",
        ),
        (
            settings::IDS_CRASH_TEXT,
            "Lang Switcher закрылся не сам. Если такое повторяется, напишите автору: в письмо уйдут только время, место сбоя и события сна и пробуждения — ни одной клавиши.",
            "Lang Switcher did not close the usual way. If this happens again, write to the author: the letter carries only the time, the place of the failure and the sleep and wake-up events — not a single keystroke.",
        ),
        (settings::IDS_CRASH_NOT_NOW, "Не сейчас", "Not now"),
        (
            settings::IDS_WIZARD_ATTACH_CRASH,
            "Сведения о сбое",
            "Crash details",
        ),
        (
            settings::IDS_WIZARD_ATTACH_CRASH_SUB,
            "время и место, сон и пробуждение, ни одной клавиши",
            "time and place, sleep and wake-up, no keystrokes",
        ),
        (
            settings::IDS_WIZARD_ATTACH_JOURNAL_DISK,
            "Журнал программы",
            "The program’s journal",
        ),
        (
            settings::IDS_WIZARD_ATTACH_FOOT_DISK,
            "Журнал хранит и прошлые запуски: если программа закрылась сама, это видно в журнале. Ни одной клавиши в нём нет.",
            "The journal keeps earlier runs too: if the program closed by itself, the journal shows it. There is not a single keystroke in it.",
        ),
        (
            settings::IDS_LOG_ENABLED_SUB,
            "Только имена операций, коды ошибок и время — ни клавиш, ни текста. До 512 КБ, не старше 7 дней.",
            "Only operation names, error codes and times — no keystrokes, no text. Up to 512 KB, no older than 7 days.",
        ),
        (
            settings::IDS_BLACKBOX_NOTE,
            "Сведения о сбоях (до 4 КБ) хранятся всегда.",
            "Crash details (up to 4 KB) are always kept.",
        ),
    ] {
        assert_eq!(settings::text_in(Language::Ru, id), ru, "ru {id}");
        assert_eq!(settings::text_in(Language::En, id), en, "en {id}");
    }
}

/// The window after an abnormal end: the header, the title and the text of section 2; «Написать
/// автору…» the main button (the string that names it in the menu), «Не сейчас» the second; both close
/// the window — the main one opens the wizard as it goes (`corner::crash_ended`). No link, no picture,
/// no check box.
#[test]
fn the_window_after_an_abnormal_end_says_section_two() {
    with_product_strings();
    let content = corner::crash_content_in(Language::Ru);
    assert_eq!(content.about, "прошлый запуск");
    assert_eq!(content.title, "Прошлый запуск закончился неожиданно");
    assert!(content.text.starts_with("Lang Switcher закрылся не сам."));
    assert_eq!(
        content.main,
        ("Написать автору…".to_owned(), Action::Close),
        "the main button is the string of the menu, and it closes the window"
    );
    assert_eq!(
        content.second,
        Some(("Не сейчас".to_owned(), Action::Close))
    );
    assert!(content.note.is_none() && content.link.is_none() && content.third.is_none());
    assert!(!content.picture && content.check.is_none());

    // The catalogue of the shell has it, so the instrument of fitting fits it in every language.
    assert!(
        shell::catalogue(Language::Ml)
            .iter()
            .any(|(name, _)| name == "corner crash"),
        "the window is in the catalogue of the fitting"
    );
}

/// Only the black box decides whether the window is owed: an abnormal end, and not shown within a
/// day. A clean end, a restart of Windows (`WM_ENDSESSION` closes the box as «Выход» does) and a
/// window shown yesterday owe nothing.
#[test]
fn the_window_is_owed_only_after_an_abnormal_end_not_shown_within_a_day() {
    let abnormal = Opened {
        abnormal: true,
        show_window: true,
        ..Opened::default()
    };
    assert!(corner::crash_window_is_due(abnormal));
    assert!(
        !corner::crash_window_is_due(Opened::default()),
        "a clean end"
    );
    assert!(
        !corner::crash_window_is_due(Opened {
            show_window: false,
            ..abnormal
        }),
        "shown within a day"
    );
}

/// «Сведения о сбое» in «Что приложить?» exists only when the black box remembers an abnormal end —
/// first, ticked, with the line of section 2 under it; the press on it takes it off.
#[test]
fn the_box_of_the_crash_is_there_only_when_the_black_box_remembers() {
    with_product_strings();
    let pages = lang_switcher::ui::windows::wizard::states(Language::Ru);
    let body = |name: &str| {
        let (_, window) = pages
            .iter()
            .find(|(page, _)| page == name)
            .unwrap_or_else(|| panic!("the wizard has the page {name}"));
        format!("{:?}", window.body)
    };

    let without = body("wizard attach");
    assert!(
        !without.contains("Crash"),
        "no box without an abnormal end: {without}"
    );
    assert!(!without.contains("Сведения о сбое"));

    let with = body("wizard attach crash");
    let crash = with.find("id: Crash").expect("the box of the crash");
    let machine = with.find("id: Machine").expect("the box of the machine");
    assert!(crash < machine, "the box of the crash comes first: {with}");
    assert!(with.contains(
        "label: \"Сведения о сбое — время и место, сон и пробуждение, ни одной клавиши\", on: true, hint: None"
    ));
    assert!(with.contains("время и место, сон и пробуждение, ни одной клавиши"));

    // The full journal off: the labels as before; on: «Журнал программы» and the foot of 208.264 (1).
    assert!(with.contains("label: \"Журнал программы из памяти\""));
    assert!(with.contains("Файл журнала не нужен"));
    let disk = body("wizard attach crash disk");
    assert!(disk.contains("label: \"Журнал программы\""), "{disk}");
    assert!(disk.contains("Журнал хранит и прошлые запуски"));
    assert!(!disk.contains("Файл журнала не нужен"));
}

/// The letter: the black box under «Сведения о сбое» when its box is ticked and it remembers; not when
/// the box is off, not when there is nothing to remember, not on the road of an idea. The label of the
/// journal follows the switch of the full journal.
#[test]
fn the_letter_carries_the_black_box_only_when_its_box_says_so() {
    with_product_strings();
    // The letter is written in the language of the interface; no other test of this file reads it.
    settings::set_ui_language(Language::Ru);
    let draft = Draft::default();

    let ticked = build(&draft, &facts(BOX, false));
    let at = ticked
        .find("Сведения о сбое")
        .expect("the label of the box");
    assert!(ticked[at..].contains("panic at src/hook.rs:812, thread input"));
    let journal = ticked
        .find("Журнал программы из памяти")
        .expect("the journal off");
    assert!(at < journal, "the box of the crash before the journal");

    let off = build(
        &Draft {
            attach: Attach {
                crash: false,
                ..Attach::default()
            },
            ..Draft::default()
        },
        &facts(BOX, false),
    );
    assert!(!off.contains("Сведения о сбое") && !off.contains("hook.rs:812"));

    let nothing = build(&draft, &facts("", false));
    assert!(!nothing.contains("Сведения о сбое"));

    let idea = build(
        &Draft {
            trouble: letters::report::Trouble::Idea,
            ..Draft::default()
        },
        &facts(BOX, false),
    );
    assert!(
        !idea.contains("hook.rs:812"),
        "an idea carries nothing of the machine"
    );

    let disk = build(&draft, &facts(BOX, true));
    assert!(disk.contains("Журнал программы\r\n"), "{disk}");
    assert!(!disk.contains("Журнал программы из памяти"));
}

/// «Диагностика»: under «Вести журнал» — the limits of the full journal (in place of the line of
/// 208.209) and, the next sentence of the same hint, the black box, which is kept whatever the switch
/// says (208.280: no second line under the frame — it did not fit 900 × 540).
#[test]
fn the_diagnostics_say_the_limits_and_the_black_box() {
    with_product_strings();
    let states = window_of_settings::states(Language::Ru);
    let (_, window) = states
        .iter()
        .find(|(name, _)| name == "settings Diagnostics")
        .expect("the section «Диагностика»");
    let body = format!("{:?}", window.body);
    let toggle = body
        .find("Toggle { id: Log")
        .expect("the switch of the journal");
    let limits = body
        .find("До 512 КБ, не старше 7 дней.")
        .expect("the limits under the switch");
    let note = body
        .find("Сведения о сбоях (до 4 КБ) хранятся всегда.")
        .expect("the black box, the next sentence of the same hint (208.280)");
    let folder = body.find("FieldLabel").expect("«Папка журнала:»");
    assert!(toggle < limits && limits < note && note < folder, "{body}");
    assert!(
        !body.contains("Только имена операций и коды ошибок, ни одной клавиши\""),
        "the line of 208.209 gave its place"
    );
}

/// Prints the frames of C3 into `LANGSW_UI_CRASH_DIR`: the window after an abnormal end, «Что
/// приложить?» with «Сведения о сбое» (the full journal off and on) and «Диагностика» — ru and he (the
/// mirror), light and dark, 100 and 125 %. The window in the corner at its width and the height its
/// content takes; the wizard and the settings at the size they open at on a screen of 1920 × 1080.
#[test]
fn print_the_pictures_of_the_crash_window() {
    use lang_switcher::ui::canvas::{Canvas, Mode};
    use lang_switcher::ui::elements::{self, Look, State};
    use lang_switcher::ui::fit;
    use lang_switcher::ui::layout::{client_size, lay_out, window_size};
    use lang_switcher::ui::scene::WindowKind;
    use lang_switcher::ui::text::{Direction, Text};
    use lang_switcher::ui::tokens::{CORNER_WIDTH, Color, Theme};
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

    let Some(folder) = std::env::var_os("LANGSW_UI_CRASH_DIR") else {
        return;
    };
    // SAFETY: the apartment of this test's thread, for the whole test (`Art` outlives each canvas).
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let mut art = lang_switcher::ui::art::Art::new();
    let folder = Path::new(&folder);
    std::fs::create_dir_all(folder).expect("the folder of the pictures");
    with_product_strings();

    let wanted = [
        "corner crash",
        "wizard attach crash",
        "wizard attach crash disk",
        "settings Diagnostics",
    ];
    let mut lines = Vec::new();
    for language in [Language::Ru, Language::He] {
        let rtl = language.is_rtl();
        let direction = if rtl {
            Direction::RightToLeft
        } else {
            Direction::LeftToRight
        };
        let text = Text::new(language.tag(), direction).expect("DirectWrite");
        for (state, window) in shell::catalogue(language)
            .into_iter()
            .filter(|(name, _)| wanted.contains(&name.as_str()))
        {
            for theme in [Theme::Light, Theme::Dark] {
                for scale in [1.0_f32, 1.25] {
                    let (size, layout) = if window.kind == WindowKind::Corner {
                        let first =
                            lay_out(&window, client_size(CORNER_WIDTH.0, 400.0), 1.0, rtl, &text);
                        let size = client_size(CORNER_WIDTH.0, 400.0 + first.shortfall.h);
                        (size, lay_out(&window, size, 1.0, rtl, &text))
                    } else {
                        let size = window_size(1920.0, 1040.0);
                        let k = fit::k_for(language.tag(), size.class);
                        (size, fit::emergency(&window, size, k, rtl, &text))
                    };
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
                            elements::draw(painter, &look, &item.part, item.rect, State::NORMAL);
                        }
                    });
                    let shade = if theme == Theme::Dark {
                        "dark"
                    } else {
                        "light"
                    };
                    let file = folder.join(format!(
                        "{}-{}-{shade}-{}.png",
                        state.replace(' ', "-"),
                        language.tag(),
                        (scale * 100.0).round() as u32
                    ));
                    canvas.save_png(&file).expect("the picture is written");
                    lines.push(format!(
                        "{state}|{}|{shade}|{:.0}%|{:.0}x{:.0}|B {:.2}|fits {}|short {:.1}",
                        language.tag(),
                        scale * 100.0,
                        size.w,
                        size.h,
                        layout.b,
                        layout.shortfall.fits(),
                        layout.shortfall.h
                    ));
                }
            }
        }
    }
    assert_eq!(
        lines.len(),
        32,
        "four windows × two languages × two themes × two scales"
    );
    std::fs::write(folder.join("crash-layouts.txt"), lines.join("\r\n")).expect("the list");
}
