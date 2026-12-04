//! **The change of case — FR-106** (stage E127, решения 208.262 (4), 208.263 (7), 208.264 (1)).
//!
//! Not an autocorrection either: nothing here runs while the person types. The fourth hotkey,
//! «Сменить регистр», is pressed on purpose, and each press is one step of a circle over the text it
//! takes — the selection, or the word the first key would take:
//!
//! **ВСЕ ЗАГЛАВНЫЕ → все строчные → С заглавной → как было → ВСЕ ЗАГЛАВНЫЕ …** ([`State`]).
//!
//! * «Как было» is the text before the first press of the circle ([`render`] is handed it).
//! * A state that leaves the text on the screen as it is is skipped ([`step`]): from «ПРИВЕТ» the
//!   first press gives «привет» at once. Every state the same text (digits, signs, a script without
//!   case) — no step at all, and the press is a refusal.
//! * «С заглавной» ([`State::Sentence`]) — the first letter of the fragment and the first letter after
//!   the end of a sentence (`.`, `!`, `?`, `…` and a space) capital, every other letter small:
//!   «пРИВЕТ. кАК ДЕЛА» → «Привет. Как дела». A sentence that begins with a digit has no capital:
//!   the first letter or digit takes the place ([`sentence`]).
//!
//! **Case by the character, without a language** (п. 7 of the TZ): the default mappings of Unicode,
//! one character for one, no rule of a language — the Turkish `İ` and `ı` as Unicode has them by
//! default. A character whose capital or small form is more than one character (`ß` → `SS`, `İ` →
//! `i̇`, `ŉ` → `ʼN`) **stays as it is**: the length of the text never changes. The Greek `Σ` small at
//! the end of a word is `ς` — the one condition the default conversion of Unicode has (Final_Sigma,
//! taken from `str::to_lowercase`, [`lower`]); inside a word it is `σ`. Scripts without case pass
//! untouched.
//!
//! Pure functions of their arguments: no Win32, nothing kept. What the person typed or selected
//! passes through and is not remembered here (SEC-01); the working copies go back zeroed (SEC-02),
//! and an answer is the caller's to zero.

/// **The states of the circle**, in the order a press goes through them ([`State::next`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    /// ВСЕ ЗАГЛАВНЫЕ.
    Upper,
    /// все строчные.
    Lower,
    /// С заглавной — the first letter of the fragment and of every sentence ([`sentence`]).
    Sentence,
    /// Как было — the text before the first press of the circle.
    AsWas,
}

impl State {
    /// The four states in the order of the circle, the first press's first.
    pub const CIRCLE: [Self; 4] = [Self::Upper, Self::Lower, Self::Sentence, Self::AsWas];

    /// The state after this one: «как было» is followed by ВСЕ ЗАГЛАВНЫЕ again.
    pub const fn next(self) -> Self {
        match self {
            Self::Upper => Self::Lower,
            Self::Lower => Self::Sentence,
            Self::Sentence => Self::AsWas,
            Self::AsWas => Self::Upper,
        }
    }

    /// The state as one byte, for the memory of the circle ([`Self::from_byte`]).
    pub const fn as_byte(self) -> u8 {
        match self {
            Self::Upper => 0,
            Self::Lower => 1,
            Self::Sentence => 2,
            Self::AsWas => 3,
        }
    }

    /// The state a byte of [`Self::as_byte`] stands for; any other byte is «как было».
    pub const fn from_byte(byte: u8) -> Self {
        match byte {
            0 => Self::Upper,
            1 => Self::Lower,
            2 => Self::Sentence,
            _ => Self::AsWas,
        }
    }
}

/// One character mapped, **if the mapping is one character**; otherwise the character itself
/// (`ß` → `SS`, `İ` → `i̇`).
fn one_for_one(ch: char, mut mapped: impl Iterator<Item = char>) -> char {
    match (mapped.next(), mapped.next()) {
        (Some(one), None) => one,
        _ => ch,
    }
}

/// The capital of one character — the default mapping of Unicode, one character for one.
pub fn upper_of(ch: char) -> char {
    one_for_one(ch, ch.to_uppercase())
}

/// The small form of one character, without the context of a word — the default mapping of
/// Unicode, one character for one. `Σ` is `σ` here; the end of a word is [`lower`]'s question.
pub fn lower_of(ch: char) -> char {
    one_for_one(ch, ch.to_lowercase())
}

/// **The capital at the start of a sentence** — the title case of Unicode, where it is not the
/// capital: the four letters of two Latin letters (`ǆ` → `ǅ`, not `Ǆ`) and the Georgian Mkhedruli,
/// whose title case is the letter itself (Georgian writes no capital at the start of a sentence;
/// Mtavruli is for ВСЕ ЗАГЛАВНЫЕ). Every other character — [`upper_of`].
pub fn title_of(ch: char) -> char {
    match ch {
        'Ǆ' | 'ǅ' | 'ǆ' => 'ǅ',
        'Ǉ' | 'ǈ' | 'ǉ' => 'ǈ',
        'Ǌ' | 'ǋ' | 'ǌ' => 'ǋ',
        'Ǳ' | 'ǲ' | 'ǳ' => 'ǲ',
        '\u{10D0}'..='\u{10FA}' | '\u{10FD}'..='\u{10FF}' => ch,
        _ => upper_of(ch),
    }
}

/// How many characters on either side of a `Σ` decide whether it ends a word — the condition
/// Final_Sigma looks past characters that ignore case (marks, an apostrophe) to the nearest letter;
/// sixteen is more of them than any word has.
const SIGMA_CONTEXT: usize = 16;

/// **The small form of the `Σ` at byte `at` of `text`**: `ς` when it ends a word, `σ` otherwise —
/// the rule Final_Sigma of the default conversion of Unicode, asked of `str::to_lowercase` over the
/// characters around it.
fn small_sigma(text: &str, at: usize) -> char {
    let before = text[..at]
        .char_indices()
        .rev()
        .take(SIGMA_CONTEXT)
        .last()
        .map_or(at, |(index, _)| index);
    let after = text[at..]
        .char_indices()
        .nth(SIGMA_CONTEXT + 1)
        .map_or(text.len(), |(index, _)| at + index);

    let mut left = text[before..at].to_lowercase();
    let mut window = text[before..after].to_lowercase();
    // Every small form of what stands before is the same in both: the sigmas among it are two bytes
    // whether final or not, so the `Σ` asked about stands at the same byte of the window.
    let sigma = window[left.len()..].chars().next().unwrap_or('σ');

    crate::buffer::zero_string(&mut left);
    crate::buffer::zero_string(&mut window);

    if sigma == 'ς' { 'ς' } else { 'σ' }
}

/// The answer's room: a character mapped one for one grows from two bytes to three at most, so
/// twice the bytes of the text is never outgrown — the block is never moved, and no copy of the
/// person's text is left behind in a freed one (SEC-02).
fn room_for(text: &str) -> String {
    String::with_capacity(text.len() * 2)
}

/// **ВСЕ ЗАГЛАВНЫЕ** — every character its capital ([`upper_of`]).
pub fn upper(text: &str) -> String {
    let mut out = room_for(text);
    out.extend(text.chars().map(upper_of));
    out
}

/// **все строчные** — every character its small form ([`lower_of`]), and a `Σ` at the end of a word
/// `ς` ([`small_sigma`]).
pub fn lower(text: &str) -> String {
    let mut out = room_for(text);

    for (at, ch) in text.char_indices() {
        out.push(match ch {
            'Σ' => small_sigma(text, at),
            _ => lower_of(ch),
        });
    }

    out
}

/// Whether `ch` ends a sentence when a space follows it (п. 5 of the TZ).
const fn ends_a_sentence(ch: char) -> bool {
    matches!(ch, '.' | '!' | '?' | '…')
}

/// **С заглавной** — [`lower`], and a capital (the title case of its small form, [`title_of`]: a
/// Mtavruli letter is no capital in Georgian at the start of a sentence) for the first letter of the fragment
/// and for the first letter after the end of a sentence: `.`, `!`, `?` or `…` followed by a space
/// (any white space — a line break too). Quotes and brackets before the letter do not take its
/// place («привет» → «Привет»); **a digit does**: «5 яблок» stays as it is, not «5 Яблок».
pub fn sentence(text: &str) -> String {
    let mut out = room_for(text);
    let mut capital = true;
    let mut previous = None;

    for (at, ch) in text.char_indices() {
        if ch.is_whitespace() && previous.is_some_and(ends_a_sentence) {
            capital = true;
        }

        out.push(if capital && ch.is_alphanumeric() {
            capital = false;
            title_of(lower_of(ch))
        } else if ch == 'Σ' {
            small_sigma(text, at)
        } else {
            lower_of(ch)
        });

        previous = Some(ch);
    }

    out
}

/// **The text of `state`**, the circle having begun from `as_was`.
pub fn render(as_was: &str, state: State) -> String {
    match state {
        State::Upper => upper(as_was),
        State::Lower => lower(as_was),
        State::Sentence => sentence(as_was),
        State::AsWas => {
            let mut out = room_for(as_was);
            out.push_str(as_was);
            out
        }
    }
}

/// **One press of the circle** — the circle began from `as_was` and stands at `at` (a new circle
/// stands at [`State::AsWas`]): the next state whose text is not the text on the screen now, and that
/// text. `None` — every state is the same text, and the press is a refusal (п. 4 of the TZ).
pub fn step(as_was: &str, at: State) -> Option<(State, String)> {
    let mut on_screen = render(as_was, at);
    let mut state = at;
    let mut found = None;

    for _ in 1..State::CIRCLE.len() {
        state = state.next();
        let mut text = render(as_was, state);

        if text != on_screen {
            found = Some((state, text));
            break;
        }

        crate::buffer::zero_string(&mut text);
    }

    crate::buffer::zero_string(&mut on_screen);
    found
}

/// **Whether a text changes in the circle at all** — some state of it is not `text` itself. `false`
/// for digits, signs, and a script without case.
pub fn has_case(text: &str) -> bool {
    match step(text, State::AsWas) {
        Some((_, mut text)) => {
            crate::buffer::zero_string(&mut text);
            true
        }
        None => false,
    }
}
