//! **The replacement of signs — FR-105** (stage E124, решения 208.258, 208.259, 208.260).
//!
//! Not an autocorrection: nothing here runs while the person types. The third hotkey,
//! «Заменить знаки», is pressed on purpose and asks this module one of two questions:
//!
//! * **the tail** ([`tail_of_pieces`]) — no selection: the longest rule the typed run ends with,
//!   read stroke by stroke, so that the caller knows how many strokes the rule takes;
//! * **the selection** ([`replace_all`]) — every occurrence of every rule in the selected text,
//!   left to right, the longest rule first at each place.
//!
//! The rules are [`RULES`] and nothing else — thirty signs, thirty-one combinations (₽ has two),
//! accepted by the owner (208.260). The same table stands in SPEC under FR-105, and
//! `tests\symbols.rs` holds one to the other. The letters inside the parentheses are matched in
//! any case: `(C)`, `(TM)`, `(Р)`.
//!
//! Pure functions of their arguments: no Win32, no allocation beyond the answer, nothing kept.
//! What the person typed passes through and is not remembered here (SEC-01).

use crate::convert::Keystroke;
use crate::layouts::LayoutMap;

/// **The rules of FR-105** — what is typed, and the sign it becomes. Lower case: the letters are
/// compared in any case ([`same_letter`]). `(р)` is the Cyrillic «р».
///
/// Accepted by the owner, «Все 30» (208.260); a change of this table is a word of the owner
/// (stop C7 of the TZ of E124).
pub const RULES: [(&str, &str); 31] = [
    ("(c)", "©"),
    ("(r)", "®"),
    ("(tm)", "™"),
    ("1/2", "½"),
    ("1/4", "¼"),
    ("3/4", "¾"),
    ("1/3", "⅓"),
    ("2/3", "⅔"),
    ("(o)", "°"),
    ("(x)", "×"),
    ("->", "→"),
    ("<-", "←"),
    ("<<", "«"),
    (">>", "»"),
    ("--", "—"),
    ("...", "…"),
    ("+-", "±"),
    ("=>", "⇒"),
    ("(n)", "№"),
    ("(e)", "€"),
    ("(р)", "₽"),
    ("(rub)", "₽"),
    ("^2", "²"),
    ("^3", "³"),
    ("!=", "≠"),
    ("<=", "≤"),
    (">=", "≥"),
    ("~=", "≈"),
    ("(s)", "§"),
    ("(v)", "✓"),
    ("(*)", "•"),
];

/// The length of the longest combination of [`RULES`], in characters.
pub const LONGEST: usize = 5;

/// How many strokes a tail is read over at most: the longest combination and room for the
/// strokes that put nothing on the screen (a dead key, a key of no character).
pub const TAIL_STROKES: usize = 16;

/// `ch` as the rules compare it — a letter in lower case, anything else as it is.
fn same_letter(ch: char) -> char {
    let mut lower = ch.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(single), None) => single,
        _ => ch,
    }
}

/// Whether `text` — read in any case of its letters — is the combination `typed` exactly.
fn is_combination(text: &str, typed: &str) -> bool {
    text.chars()
        .map(same_letter)
        .eq(typed.chars().map(same_letter))
}

/// The rule whose combination `text` is, if there is one.
pub fn rule_for(text: &str) -> Option<&'static str> {
    RULES
        .iter()
        .find(|(typed, _)| is_combination(text, typed))
        .map(|(_, sign)| *sign)
}

/// **The tail — FR-105, a press with nothing selected.** `pieces[i]` is what stroke `i` of the
/// run reads as, oldest first; the answer is the longest rule the run ends with — how many strokes
/// from the end it takes, and its sign. `None` — the run ends with no rule.
///
/// Read stroke by stroke and not as a text, because the caller erases strokes: a rule is the text
/// of a whole number of the last strokes, never half of what one stroke typed. Of two counts of
/// strokes that read the same — a stroke that put nothing on the screen in front — the smaller is
/// taken: what typed nothing is not erased.
pub fn tail_of_pieces<S: AsRef<str>>(pieces: &[S]) -> Option<(usize, &'static str)> {
    let mut best: Option<(usize, usize, &'static str)> = None;
    // Never more than LONGEST characters of four bytes: the block is never moved (SEC-02).
    let mut suffix = String::with_capacity(LONGEST * 4);
    let mut chars = 0usize;

    for (taken, piece) in pieces.iter().rev().take(TAIL_STROKES).enumerate() {
        let piece = piece.as_ref();
        let count = piece.chars().count();

        if count == 0 {
            continue;
        }

        chars += count;
        if chars > LONGEST {
            break;
        }

        suffix.insert_str(0, piece);

        if let Some(sign) = rule_for(&suffix)
            && best.is_none_or(|(_, longest, _)| chars > longest)
        {
            best = Some((taken + 1, chars, sign));
        }
    }

    // SEC-01, SEC-02: the copy of what was typed goes back to the allocator as zeroes.
    crate::buffer::zero_string(&mut suffix);

    best.map(|(strokes, _, sign)| (strokes, sign))
}

/// The rule the tail of a typed run ends with — [`tail_of_strokes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tail {
    /// How many of the last strokes the combination takes.
    pub strokes: usize,
    /// The sign they become.
    pub sign: &'static str,
    /// Matched by the strokes read in the Latin layout (п. 4 of the TZ), not as they stand.
    pub latin: bool,
}

/// What one stroke reads as in `map` — the character its key gives there, nothing for a dead key.
fn piece_in(stroke: Keystroke, map: Option<&LayoutMap>) -> String {
    let mapping = map.map_or(stroke.produced(), |map| {
        crate::convert::convert_stroke(stroke, map)
    });

    if mapping.is_dead() {
        String::new()
    } else {
        String::from_utf16_lossy(mapping.units())
    }
}

/// **The tail of the typed run — FR-105 with п. 4 of the TZ of E124.** First as it stands on the
/// screen — `showing`, the layout a press of the first key rendered the run into, or the run as
/// typed when `None`; and when no rule is there, the same strokes read in `latin`, the Latin layout
/// (en-US), by the conversion's own reading of a stroke. So `(с)` typed on ЙЦУКЕН is `(c)` → ©.
///
/// Only the last [`TAIL_STROKES`] strokes are read; the copies are dropped before the answer.
pub fn tail_of_strokes(
    strokes: &[Keystroke],
    showing: Option<&LayoutMap>,
    latin: &LayoutMap,
) -> Option<Tail> {
    let tail = &strokes[strokes.len().saturating_sub(TAIL_STROKES)..];

    let read = |map: Option<&LayoutMap>| -> Option<(usize, &'static str)> {
        let mut pieces: Vec<String> = tail.iter().map(|stroke| piece_in(*stroke, map)).collect();
        let found = tail_of_pieces(&pieces);
        pieces.iter_mut().for_each(crate::buffer::zero_string);
        found
    };

    if let Some((strokes, sign)) = read(showing) {
        return Some(Tail {
            strokes,
            sign,
            latin: false,
        });
    }

    read(Some(latin)).map(|(strokes, sign)| Tail {
        strokes,
        sign,
        latin: true,
    })
}

/// **The selection — FR-105, a press over selected text.** Every occurrence of every rule,
/// replaced, left to right: at each place the longest combination that stands there, and the
/// scan goes on after it. `None` — no rule stands anywhere, and the text is not to be touched.
pub fn replace_all(text: &str) -> Option<String> {
    let mut chars: Vec<char> = text.chars().collect();
    // A combination of two characters or more becomes one sign of at most three bytes, so twice the
    // bytes of the text is room enough: the answer is never moved to a bigger block, and no copy of
    // the person's text is left behind in a freed one (SEC-02).
    let mut out = String::with_capacity(text.len() * 2);
    let mut replaced = false;
    let mut at = 0usize;

    while at < chars.len() {
        let found = (2..=LONGEST.min(chars.len() - at)).rev().find_map(|len| {
            let candidate = &chars[at..at + len];
            RULES
                .iter()
                .find(|(typed, _)| {
                    candidate
                        .iter()
                        .copied()
                        .map(same_letter)
                        .eq(typed.chars().map(same_letter))
                })
                .map(|(_, sign)| (len, *sign))
        });

        match found {
            Some((len, sign)) => {
                out.push_str(sign);
                at += len;
                replaced = true;
            }
            None => {
                out.push(chars[at]);
                at += 1;
            }
        }
    }

    // SEC-01, SEC-02: the working copies go back zeroed; the answer is the caller's to zero.
    crate::buffer::zero_slice(&mut chars);
    if !replaced {
        crate::buffer::zero_string(&mut out);
    }

    replaced.then_some(out)
}
