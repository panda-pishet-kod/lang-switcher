//! **The replacement of signs — FR-105, task T-124-1** (stage E124, решения 208.258…208.260):
//! the table of thirty signs, the tail (the longest rule, whole strokes), the selection (every
//! occurrence), the reading in the Latin layout, the case of the letters — and the table of SPEC
//! held to the table of the code.

use lang_switcher::convert::{FALLBACK_RUSSIAN, FALLBACK_US, Keystroke, fallback_map};
use lang_switcher::layouts::Mods;
use lang_switcher::symbols::{
    LONGEST, RULES, Tail, replace_all, rule_for, tail_of_pieces, tail_of_strokes,
};

use std::collections::BTreeSet;

/// The pieces of a text, one character a stroke.
fn pieces(text: &str) -> Vec<String> {
    text.chars().map(String::from).collect()
}

/// **Every rule: its combination, typed, is its sign — at the tail and in a selection.**
#[test]
fn every_rule_is_its_sign_at_the_tail_and_in_a_selection() {
    assert_eq!(RULES.len(), 31, "30 signs, 31 combinations (208.260)");

    let signs: BTreeSet<&str> = RULES.iter().map(|(_, sign)| *sign).collect();
    assert_eq!(signs.len(), 30, "thirty signs, ₽ twice");

    for (typed, sign) in RULES {
        let length = typed.chars().count();
        assert!(
            (2..=LONGEST).contains(&length),
            "{typed}: LONGEST is the longest"
        );

        assert_eq!(rule_for(typed), Some(sign), "{typed}");
        assert_eq!(
            tail_of_pieces(&pieces(typed)),
            Some((length, sign)),
            "{typed} at the tail"
        );
        assert_eq!(
            tail_of_pieces(&pieces(&format!("word {typed}"))),
            Some((length, sign)),
            "{typed} after a word: only the rule's strokes"
        );
        assert_eq!(
            replace_all(&format!("a {typed} b")).as_deref(),
            Some(format!("a {sign} b").as_str()),
            "{typed} in a selection"
        );
    }
}

/// **The letters in the parentheses in any case** — and «р» is the Cyrillic one.
#[test]
fn the_letters_are_read_in_any_case() {
    for (typed, sign) in [
        ("(C)", "©"),
        ("(R)", "®"),
        ("(TM)", "™"),
        ("(Tm)", "™"),
        ("(Р)", "₽"),
        ("(RUB)", "₽"),
        ("(Rub)", "₽"),
        ("(N)", "№"),
        ("(V)", "✓"),
    ] {
        assert_eq!(rule_for(typed), Some(sign), "{typed}");
    }

    assert_eq!(rule_for("(p)"), None, "the Latin «p» is no rouble");
    assert_eq!(
        rule_for("(с)"),
        None,
        "the Cyrillic «с» is no ©, as it stands"
    );
}

/// **Nothing fits — nothing is answered**, and the text is not to be touched.
#[test]
fn a_run_with_no_rule_at_its_end_answers_nothing() {
    for text in [
        "", "a", "word", "(c) ", "(c", "c)", "1/", "/2", "->x", "-", ".", "..",
    ] {
        assert_eq!(tail_of_pieces(&pieces(text)), None, "{text:?}");
    }

    assert_eq!(replace_all("no signs here"), None);
    assert_eq!(replace_all(""), None);
    assert_eq!(replace_all("1/5 and (q)"), None);
}

/// **The tail is whole strokes**: a rule that would take half of what one stroke typed is no
/// rule; a stroke that typed nothing in front of a rule is not taken.
#[test]
fn the_tail_is_whole_strokes() {
    assert_eq!(tail_of_pieces(&["1/", "2"]), Some((2, "½")));
    assert_eq!(tail_of_pieces(&["x1", "/", "2"]), None, "x1/2 is no rule");
    assert_eq!(
        tail_of_pieces(&["", "(", "c", ")"]),
        Some((3, "©")),
        "the dead stroke is not erased"
    );
    assert_eq!(
        tail_of_pieces(&["(", "", "c", ")"]),
        Some((4, "©")),
        "a dead stroke inside is"
    );
}

/// **The longest rule the run ends with** — and in a selection, the longest at each place, the scan
/// going on after it.
#[test]
fn the_longest_rule_wins_and_a_selection_goes_on_after_it() {
    assert_eq!(tail_of_pieces(&pieces("-->")), Some((2, "→")));
    assert_eq!(tail_of_pieces(&pieces("1/2/3")), Some((3, "⅔")));
    assert_eq!(tail_of_pieces(&pieces("x(rub)")), Some((5, "₽")));

    assert_eq!(replace_all("<--").as_deref(), Some("←-"));
    assert_eq!(replace_all("-->").as_deref(), Some("—>"));
    assert_eq!(replace_all("....").as_deref(), Some("…."));
    assert_eq!(
        replace_all("(c) 2026, 1/2 -> 3/4; a != b, (RUB) or (р)").as_deref(),
        Some("© 2026, ½ → ¾; a ≠ b, ₽ or ₽")
    );
    assert_eq!(replace_all("<<quoted>>").as_deref(), Some("«quoted»"));
}

/// The strokes of `keys` — `(scan, shift)` — recorded in `layout` of the hardwired table of FR-25.
fn typed_in(layout: lang_switcher::layouts::LayoutId, keys: &[(u16, bool)]) -> Vec<Keystroke> {
    let map = fallback_map(layout).expect("the table of FR-25");
    keys.iter()
        .map(|&(scan, shift)| {
            Keystroke::recorded_in(
                &map,
                scan,
                false,
                if shift { Mods::SHIFT } else { Mods::NONE },
            )
        })
        .collect()
}

/// `(`, `)` — `Shift` + 9 and `Shift` + 0 in both layouts of the table.
const OPEN: (u16, bool) = (0x0A, true);
const CLOSE: (u16, bool) = (0x0B, true);

/// **The strokes read in en-US when they fit nothing as they stand** — п. 4 of the TZ of E124: `(с)`
/// typed on ЙЦУКЕН is `(c)` → ©; what fits as it stands is taken as it stands (`(р)` → ₽).
#[test]
fn a_run_that_fits_nothing_is_read_in_the_latin_layout() {
    let latin = fallback_map(FALLBACK_US).expect("en-US of FR-25");

    let c_on_russian = typed_in(FALLBACK_RUSSIAN, &[OPEN, (0x2E, false), CLOSE]);
    assert_eq!(
        tail_of_strokes(&c_on_russian, None, &latin),
        Some(Tail {
            strokes: 3,
            sign: "©",
            latin: true
        })
    );

    let rouble = typed_in(FALLBACK_RUSSIAN, &[OPEN, (0x23, false), CLOSE]);
    assert_eq!(
        tail_of_strokes(&rouble, None, &latin),
        Some(Tail {
            strokes: 3,
            sign: "₽",
            latin: false
        }),
        "(р) as it stands"
    );

    let half_on_russian = typed_in(
        FALLBACK_RUSSIAN,
        &[(0x02, false), (0x35, false), (0x03, false)],
    );
    assert_eq!(
        tail_of_strokes(&half_on_russian, None, &latin).map(|tail| (tail.sign, tail.latin)),
        Some(("½", true)),
        "1.2 on ЙЦУКЕН — the key of «/» read in en-US"
    );

    let nothing = typed_in(FALLBACK_RUSSIAN, &[OPEN, (0x20, false), CLOSE]);
    assert_eq!(
        tail_of_strokes(&nothing, None, &latin),
        None,
        "(в) is (d) — no rule either way"
    );

    // As the first key left it on the screen: typed in en-US and shown in Russian, `(c)` stands as
    // `(с)` — read in Latin again, ©.
    let russian = fallback_map(FALLBACK_RUSSIAN).expect("ru of FR-25");
    let typed = typed_in(FALLBACK_US, &[OPEN, (0x2E, false), CLOSE]);
    assert_eq!(
        tail_of_strokes(&typed, Some(&russian), &latin).map(|tail| (tail.sign, tail.latin)),
        Some(("©", true))
    );
    assert_eq!(
        tail_of_strokes(&typed, None, &latin).map(|tail| (tail.sign, tail.latin)),
        Some(("©", false))
    );
}

/// **The table of SPEC is the table of the code** (FR-105: «Таблица одна — в коде и здесь»).
#[test]
fn the_table_of_spec_is_the_table_of_the_code() {
    let spec =
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("SPEC.md"))
            .expect("SPEC.md");

    let start = spec.find("**FR-105.").expect("FR-105 in SPEC");
    let table: Vec<&str> = spec[start..]
        .lines()
        .skip_while(|line| !line.starts_with("| Знак | Набрать |"))
        .skip(2)
        .take_while(|line| line.starts_with('|'))
        .collect();

    let mut in_spec = BTreeSet::new();
    for row in &table {
        let cells: Vec<&str> = row.trim_matches('|').split('|').map(str::trim).collect();
        assert_eq!(cells.len(), 2, "a row of two cells: {row}");
        for typed in cells[1].split(", ") {
            let typed = typed.trim_matches('`');
            in_spec.insert((typed.to_owned(), cells[0].to_owned()));
        }
    }

    let in_code: BTreeSet<(String, String)> = RULES
        .iter()
        .map(|(typed, sign)| ((*typed).to_owned(), (*sign).to_owned()))
        .collect();

    assert_eq!(table.len(), 30, "thirty rows, one a sign");
    assert_eq!(in_spec, in_code);
}
