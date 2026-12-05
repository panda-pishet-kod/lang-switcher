//! Window descriptions: which elements, in what order, which strings. No numbers, colours or
//! coordinates.

pub mod about;
pub mod author;
pub mod corner;
pub mod letter;
pub mod letters_list;
pub mod settings;
pub mod tray_menu;
pub mod wizard;

use crate::settings::Language;
use crate::ui::scene::Window;

/// Every window of the shell in every state it shows — each step and each section — in
/// `language`, named for the reports. The instrument of fitting (`tests\ui_fit.rs`) goes over this
/// list: a new window adds its line here, and from then on it is fitted with the others.
pub fn catalogue(language: Language) -> Vec<(String, Window<u16>)> {
    let mut all = Vec::new();
    all.extend(
        about::states(language)
            .into_iter()
            .map(|(name, window)| (name, window.map(&|id| id as u16))),
    );
    all.extend(
        author::states(language)
            .into_iter()
            .map(|(name, window)| (name, window.map(&author::Id::number))),
    );
    all.extend(
        letter::states(language)
            .into_iter()
            .map(|(name, window)| (name, window.map(&letter::Id::number))),
    );
    all.extend(
        letters_list::states(language)
            .into_iter()
            .map(|(name, window)| (name, window.map(&letters_list::Id::number))),
    );
    // The wizard «Написать автору» (T-120-19) on its eight pages.
    all.extend(
        wizard::states(language)
            .into_iter()
            .map(|(name, window)| (name, window.map(&wizard::Id::number))),
    );
    // The windows in the corner (T-120-14): the hint of the flag and «Обновлено» in the words of
    // `corner.rs`; the knock of a letter in the words of `letters.rs`. The hint of the tray icon in
    // every way it can stand (T-128-4): the flag and the letters, Windows 11 and 10, under ^ and on
    // the taskbar already.
    let hint = |eleven, letters, on_bar| {
        crate::corner::icon_hint_content(
            language,
            crate::corner::HintOf {
                eleven,
                letters,
                on_bar,
            },
        )
    };
    let mut corners = vec![
        ("corner hint", crate::corner::hint_content_in(language)),
        ("corner hint ten", hint(false, false, false)),
        ("corner hint letters", hint(true, true, false)),
        ("corner hint letters ten", hint(false, true, false)),
        ("corner hint on bar", hint(true, false, true)),
        ("corner hint letters on bar ten", hint(false, true, true)),
        (
            "corner updated",
            crate::corner::release_content_in(language, "1.6.1"),
        ),
        // Stage E125, task T-125-6: the window after an abnormal end of the previous run.
        ("corner crash", crate::corner::crash_content_in(language)),
    ];
    for (name, letter) in [
        ("corner letter thanks", crate::letters::Letter::Thanks),
        (
            "corner letter news",
            crate::letters::Letter::News(crate::letters::sample_entry().id),
        ),
    ] {
        if let Some(content) = crate::letters::notice_content_in(language, letter) {
            corners.push((name, content));
        }
    }
    // The window of the settings (T-120-20): six sections and «Несколько раскладок».
    all.extend(
        settings::states(language)
            .into_iter()
            .map(|(name, window)| (name, window.map(&|id| id as u16))),
    );
    all.extend(
        settings::details_states(language)
            .into_iter()
            .map(|(name, window)| (name, window.map(&|id| id as u16))),
    );
    // The menu of the icon (T-120-15) in its five states.
    all.extend(
        tray_menu::states(language)
            .into_iter()
            .map(|(name, window)| (name, window.map(&|id| id as u16))),
    );
    for (name, content) in corners {
        let window = corner::describe(&content, false, None);
        all.push((name.to_owned(), window.map(&|id| id as u16)));
    }
    all
}
