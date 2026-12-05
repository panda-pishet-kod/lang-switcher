//! **The change of case — FR-106, task T-127-1** (stage E127, решения 208.262 (4), 208.263 (7)):
//! the four states of the circle, the skip of a state that changes nothing, «всё совпадает», the
//! capital after the end of a sentence, and the mapping one character for one — `ß`, `İ`, the final
//! `ς`, the Georgian Mtavruli, RTL and the scripts without case.

use lang_switcher::case::{
    State, has_case, lower, lower_of, render, sentence, step, title_of, upper, upper_of,
};

/// The texts of every press of a circle begun from `as_was`, `presses` presses long.
fn presses(as_was: &str, presses: usize) -> Vec<(State, String)> {
    let mut at = State::AsWas;
    let mut seen = Vec::new();

    for _ in 0..presses {
        let (state, text) = step(as_was, at).expect("the text has case");
        seen.push((state, text));
        at = state;
    }

    seen
}

/// **The circle of п. 4: ВСЕ ЗАГЛАВНЫЕ → все строчные → С заглавной → как было → ВСЕ ЗАГЛАВНЫЕ.**
/// The example of the line of the section, «пРИВЕТ → ПРИВЕТ → привет → Привет», and back.
#[test]
fn the_circle_goes_upper_lower_sentence_as_was_and_round_again() {
    assert_eq!(
        State::CIRCLE,
        [State::Upper, State::Lower, State::Sentence, State::AsWas]
    );
    for state in State::CIRCLE {
        assert_eq!(State::from_byte(state.as_byte()), state, "{state:?}");
    }

    let seen = presses("пРИВЕТ", 5);
    let texts: Vec<&str> = seen.iter().map(|(_, text)| text.as_str()).collect();

    assert_eq!(
        texts,
        ["ПРИВЕТ", "привет", "Привет", "пРИВЕТ", "ПРИВЕТ"],
        "the line of the section, then as it was, then round again"
    );
    assert_eq!(
        seen.iter().map(|(state, _)| *state).collect::<Vec<_>>(),
        [
            State::Upper,
            State::Lower,
            State::Sentence,
            State::AsWas,
            State::Upper
        ]
    );
}

/// **A state that leaves the text as it is, is skipped** (п. 4): from «ПРИВЕТ» the first press gives
/// «привет» at once — ВСЕ ЗАГЛАВНЫЕ changes nothing; from «Привет» the fourth press is ВСЕ ЗАГЛАВНЫЕ
/// again — «как было» is «С заглавной».
#[test]
fn a_state_that_changes_nothing_is_skipped() {
    let texts = |as_was: &str, count: usize| -> Vec<String> {
        presses(as_was, count)
            .into_iter()
            .map(|(_, text)| text)
            .collect()
    };

    assert_eq!(texts("ПРИВЕТ", 4), ["привет", "Привет", "ПРИВЕТ", "привет"]);
    assert_eq!(texts("привет", 3), ["ПРИВЕТ", "привет", "Привет"]);
    assert_eq!(texts("Привет", 3), ["ПРИВЕТ", "привет", "Привет"]);
    // Every state differs from the one before it: two presses never leave the screen as it was.
    for as_was in ["ПРИВЕТ", "привет", "Привет", "пРИВЕТ", "Hello World", "a"]
    {
        let seen = presses(as_was, 8);
        let mut on_screen = as_was.to_string();
        for (state, text) in seen {
            assert_ne!(text, on_screen, "{as_was}: {state:?} changed nothing");
            on_screen = text;
        }
    }
}

/// **Every state the same text — no step** (п. 4): digits, signs, spaces, a script without case.
/// The press is a refusal, and the text is not touched.
#[test]
fn every_state_the_same_is_no_step() {
    for text in [
        "",
        "12345",
        "+-*/ 3.14!",
        "   ",
        "שלום",
        "مرحبا",
        "你好",
        "こんにちは",
        "สวัสดี",
        "नमस्ते",
        "ß",
        "İ",
    ] {
        assert_eq!(step(text, State::AsWas), None, "{text:?}");
        assert!(!has_case(text), "{text:?}");
        // From any state of such a circle — still nothing.
        for state in State::CIRCLE {
            assert_eq!(step(text, state), None, "{text:?} at {state:?}");
        }
    }

    assert!(has_case("a"));
    assert!(has_case("123 b"));
}

/// **С заглавной — п. 5:** the first letter of the fragment and the first letter after `.`, `!`,
/// `?`, `…` and a space; every other letter small. The example of the TZ: «пРИВЕТ. кАК ДЕЛА» →
/// «Привет. Как дела».
#[test]
fn sentence_capitalises_the_fragment_and_after_the_end_of_a_sentence() {
    assert_eq!(sentence("пРИВЕТ. кАК ДЕЛА"), "Привет. Как дела");
    assert_eq!(
        sentence("hELLO! hOW aRE yOU? fINE… bYE"),
        "Hello! How are you? Fine… Bye"
    );
    assert_eq!(
        sentence("ОДИН.  ДВА.\r\nТРИ"),
        "Один.  Два.\r\nТри",
        "two spaces, a line break — a space"
    );
    assert_eq!(
        sentence("ВОТ ТАК!?! ДА"),
        "Вот так!?! Да",
        "a run of the signs"
    );
    assert_eq!(
        sentence("ВЕРСИЯ 3.14 ВЫШЛА"),
        "Версия 3.14 вышла",
        "no space after the dot"
    );
    assert_eq!(sentence("КОНЕЦ. "), "Конец. ", "the end of the fragment");
    // Quotes and brackets before the letter do not take its place; a digit does.
    assert_eq!(sentence("«ПРИВЕТ» — ОН СКАЗАЛ"), "«Привет» — он сказал");
    assert_eq!(sentence("(ВОТ)"), "(Вот)");
    assert_eq!(sentence("5 ЯБЛОК. 2 ГРУШИ"), "5 яблок. 2 груши");
    assert_eq!(
        sentence("  ПРОБЕЛЫ"),
        "  Пробелы",
        "spaces before the first letter"
    );
}

/// **One character for one; more than one — as it is** (п. 7): the length of the text never
/// changes. `ß` (capital `SS`), `İ` (small `i̇` by default), `ŉ` (capital `ʼN`), `ﬁ` (capital `FI`).
#[test]
fn a_character_whose_other_case_is_more_than_one_stays() {
    assert_eq!(upper("straße"), "STRAßE");
    assert_eq!(lower("STRAßE"), "straße");
    assert_eq!(upper_of('ß'), 'ß');
    assert_eq!(upper_of('ŉ'), 'ŉ');
    assert_eq!(upper_of('ﬁ'), 'ﬁ');
    // ẞ, the capital sharp s, has a small form of one character.
    assert_eq!(lower_of('ẞ'), 'ß');

    for text in ["straße", "İstanbul", "ŉ ﬁ ǰ", "ΐ", "Ǆ ǅ ǆ"] {
        for state in State::CIRCLE {
            let rendered = render(text, state);
            assert_eq!(
                rendered.chars().count(),
                text.chars().count(),
                "{text}: {state:?} changed the length"
            );
        }
    }
}

/// **The Turkish `İ` and `ı` — as Unicode has them by default, no rule of a language** (п. 7):
/// `ı` is small, its capital `I`; `İ` is capital, its default small form is two characters (`i` and
/// a dot above), so it stays; `I` is small `i`, not `ı`; `i` is capital `I`, not `İ`.
#[test]
fn the_turkish_i_is_the_default_of_unicode() {
    assert_eq!(upper("ı"), "I");
    assert_eq!(
        lower("İ"),
        "İ",
        "the default small form of İ is i + U+0307: two"
    );
    assert_eq!(lower("I"), "i");
    assert_eq!(upper("i"), "I");
    assert_eq!(upper("istanbul ılık"), "ISTANBUL ILIK");
    assert_eq!(lower("İSTANBUL"), "İstanbul");
    assert_eq!(sentence("İSTANBUL"), "İstanbul");
}

/// **The Greek final `ς`** — written down, as the TZ asks: the default conversion of Unicode has
/// one condition, Final_Sigma, and it is kept — `Σ` small at the end of a word is `ς`, inside a word
/// `σ`; the capital of both is `Σ`. One character for one, so the rule of п. 7 holds.
#[test]
fn the_greek_final_sigma_is_the_default_of_unicode() {
    assert_eq!(lower("ΟΔΟΣ"), "οδος");
    assert_eq!(lower("ΣΟΦΙΑ"), "σοφια");
    assert_eq!(lower("ΟΔΟΣ ΣΟΦΙΑΣ."), "οδος σοφιας.");
    assert_eq!(lower("Σ"), "σ", "a sigma alone ends no word");
    assert_eq!(upper("οδος σοφια"), "ΟΔΟΣ ΣΟΦΙΑ");
    assert_eq!(sentence("ΟΔΟΣ. ΣΟΦΙΑ"), "Οδος. Σοφια");
    assert_eq!(lower_of('Σ'), 'σ', "without a word around it");

    let texts: Vec<String> = presses("οδος", 4).into_iter().map(|(_, t)| t).collect();
    assert_eq!(texts, ["ΟΔΟΣ", "οδος", "Οδος", "οδος"]);
}

/// **Every layout's letters by the same rule** (п. 7): Greek, Armenian, Georgian (Mtavruli is the
/// capital of Mkhedruli), the Cyrillic of other languages, Latin with marks.
#[test]
fn the_letters_of_every_layout_by_the_same_rule() {
    assert_eq!(upper("γειά σου"), "ΓΕΙΆ ΣΟΥ");
    assert_eq!(upper("բարեւ"), "ԲԱՐԵՒ");
    assert_eq!(lower("ԲԱՐԵՒ"), "բարեւ");
    assert_eq!(upper("გამარჯობა"), "ᲒᲐᲛᲐᲠᲯᲝᲑᲐ", "Mtavruli");
    assert_eq!(lower("ᲒᲐᲛᲐᲠᲯᲝᲑᲐ"), "გამარჯობა");
    assert_eq!(upper("їжак ґанок"), "ЇЖАК ҐАНОК");
    assert_eq!(upper("ўзбек ҳа"), "ЎЗБЕК ҲА");
    assert_eq!(upper("żółć ěščř ñ"), "ŻÓŁĆ ĚŠČŘ Ñ");
    assert_eq!(lower("ÅÄÖ ÆØ"), "åäö æø");
    assert_eq!(upper("ёжик"), "ЁЖИК");
}

/// **The capital at the start of a sentence is the title case** where it is not the capital: the
/// letters of two Latin letters, and the Georgian Mkhedruli, whose title case is itself — «С
/// заглавной» in Georgian is the text in small letters.
#[test]
fn the_sentence_capital_is_the_title_case() {
    assert_eq!(title_of('ǆ'), 'ǅ');
    assert_eq!(title_of('Ǉ'), 'ǈ');
    assert_eq!(title_of('ǌ'), 'ǋ');
    assert_eq!(title_of('ǳ'), 'ǲ');
    assert_eq!(title_of('а'), 'А');
    assert_eq!(title_of('ა'), 'ა');
    assert_eq!(sentence("ǄEP"), "ǅep");
    assert_eq!(sentence("ᲒᲐᲛᲐᲠᲯᲝᲑᲐ"), "გამარჯობა");

    // A Georgian circle: «как было» is the small text, С заглавной the same — two states.
    let texts: Vec<String> = presses("გამარჯობა", 3)
        .into_iter()
        .map(|(_, t)| t)
        .collect();
    assert_eq!(texts, ["ᲒᲐᲛᲐᲠᲯᲝᲑᲐ", "გამარჯობა", "ᲒᲐᲛᲐᲠᲯᲝᲑᲐ"]);
}

/// **RTL and the scripts without case pass untouched** (п. 7): in a mixed text only the letters
/// with case change, and the marks of direction stay where they stood.
#[test]
fn rtl_and_scripts_without_case_pass_untouched() {
    let mixed = "שלום \u{200F}hello\u{200E} مرحبا world";
    assert_eq!(upper(mixed), "שלום \u{200F}HELLO\u{200E} مرحبا WORLD");
    assert_eq!(lower(&upper(mixed)), mixed);
    assert_eq!(
        sentence(mixed),
        mixed,
        "the Hebrew letter is the first letter"
    );
    assert_eq!(upper("你好 abc"), "你好 ABC");
    assert_eq!(upper("सत्य abc"), "सत्य ABC");
    assert_eq!(upper("สวัสดี abc"), "สวัสดี ABC");
    // Combining marks and the surrogate pairs of another plane.
    assert_eq!(upper("e\u{301}"), "E\u{301}");
    assert_eq!(
        upper("𐐨𐐩"),
        "𐐀𐐁",
        "Deseret — beyond the first plane, one for one"
    );
    assert_eq!(lower("😀 OK"), "😀 ok");
}

/// **Trailing spaces — the word the first key takes** (FR-10, the soft boundary): the spaces after
/// the word go through every state as they are.
#[test]
fn the_spaces_after_the_word_stay() {
    let texts: Vec<String> = presses("привет  ", 4).into_iter().map(|(_, t)| t).collect();
    assert_eq!(texts, ["ПРИВЕТ  ", "привет  ", "Привет  ", "привет  "]);
}
