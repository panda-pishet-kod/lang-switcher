//! The factor k of a window's type size.
//!
//! The factor is one per language and class of window, from a table a probe measures (T-120-11):
//! no window picks its own while it runs. Until the table exists — and after, as the road of last
//! resort only — a window whose content does not fit at its factor is laid out at a smaller one,
//! down to the floor of 12 points, and the journal says so ([`emergency`]).
//!
//! Knows nothing of Direct2D.

use crate::diag;
use crate::ui::layout::{Class, Layout, WindowSize, lay_out_for};
use crate::ui::scene::Window;
use crate::ui::text::Measure;
use crate::ui::tokens::{TYPE_FLOOR, window_b};

/// The journal's name for a window laid out at a smaller type size than its factor
/// (`src\diag.rs`, the vocabulary).
pub const TYPE_SIZE_LOWERED: &str = "ui layout: type size lowered";

/// Halvings of the search between the floor and the factor: the factor is then known to a 256th of
/// the span, finer than a tenth of a point of type.
const SEARCH_STEPS: u32 = 8;

/// `window` laid out at the factor `k`; when its content does not fit, at the largest factor that
/// fits down to the one that gives B = 12 — or at that one, fitting or not. A lowered factor is
/// written to the journal.
pub fn emergency<I: Copy>(
    window: &Window<I>,
    size: WindowSize,
    k: f32,
    rtl: bool,
    measure: &dyn Measure,
) -> Layout<I> {
    emergency_for(window, size, k, rtl, measure, false)
}

/// [`emergency`] for the canvas that draws it: `plain` — the plain look of GDI
/// ([`lay_out_for`], решение 208.220).
pub fn emergency_for<I: Copy>(
    window: &Window<I>,
    size: WindowSize,
    k: f32,
    rtl: bool,
    measure: &dyn Measure,
    plain: bool,
) -> Layout<I> {
    let at = |k: f32| lay_out_for(window, size, k, rtl, measure, plain);
    let first = at(k);
    if first.shortfall.fits() {
        return first;
    }

    let floor = (TYPE_FLOOR.0 / window_b(size.w, size.h, 1.0)).min(k);
    let mut best = at(floor);
    if best.shortfall.fits() {
        let (mut fits, mut fails) = (floor, k);
        for _ in 0..SEARCH_STEPS {
            let middle = (fits + fails) / 2.0;
            let tried = at(middle);
            if tried.shortfall.fits() {
                fits = middle;
                best = tried;
            } else {
                fails = middle;
            }
        }
    }

    diag::record(
        diag::Operation::from_name(TYPE_SIZE_LOWERED),
        diag::OsCode::NONE,
    );
    best
}

/// The factor k of one language for the three classes of window (passport §2: narrow 620 × 500,
/// ordinary 900 × 540, large 1280 × 690 — each the tightest window of its layout).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct K {
    pub narrow: f32,
    pub ordinary: f32,
    pub large: f32,
}

impl K {
    /// The factor of `class`.
    pub fn of(self, class: Class) -> f32 {
        match class {
            Class::Narrow => self.narrow,
            Class::Ordinary => self.ordinary,
            Class::Large => self.large,
        }
    }
}

/// The factor of the language tagged `tag` in a window of `class`, from [`TABLE`]: no window picks
/// its own while it runs (T-120-11). A language the table lacks takes 1, and the road of last resort
/// ([`emergency`]) remains.
pub fn k_for(tag: &str, class: Class) -> f32 {
    TABLE
        .iter()
        .find(|(known, _)| *known == tag)
        .map_or(1.0, |(_, k)| k.of(class))
}

// ⭐ Решение 208.274 (stage E127): in 2.0.0 the table goes only down and only where the instrument
// asks — ta and ka took the factor the instrument printed for them (0.841, the line of «Состояние»
// with four keys); a print of the whole table would also raise az, bs, lt, mr, sk, which only a word
// of the owner may do.
// ⟦ The table of k — printed by `tests\ui_fit.rs` (LANGSW_UI_FIT_WRITE): the smallest factor every
// window of the shell needs in the language and class, with both main faces, so that its content
// still fits at a type 3 % larger. Not edited by hand; the guard of the table checks it. ⟧
pub const TABLE: &[(&str, K)] = &[
    (
        "ru",
        K {
            narrow: 0.837,
            ordinary: 0.837,
            large: 0.953,
        },
    ),
    (
        "en",
        K {
            narrow: 0.857,
            ordinary: 0.857,
            large: 0.989,
        },
    ),
    (
        "uk",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "de",
        K {
            narrow: 0.833,
            ordinary: 0.833,
            large: 0.953,
        },
    ),
    (
        "fr",
        K {
            narrow: 0.837,
            ordinary: 0.837,
            large: 0.953,
        },
    ),
    (
        "es",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.987,
        },
    ),
    (
        "pt",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "it",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.987,
        },
    ),
    (
        "pl",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "cs",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "tr",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "el",
        K {
            narrow: 0.837,
            ordinary: 0.837,
            large: 0.953,
        },
    ),
    (
        "he",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "ar",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "hi",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "bn",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "ur",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "pa",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "mr",
        K {
            narrow: 0.842,
            ordinary: 0.842,
            large: 0.979,
        },
    ),
    (
        "te",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "ta",
        K {
            narrow: 0.833,
            ordinary: 0.833,
            large: 0.959,
        },
    ),
    (
        "fa",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "gu",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "th",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "kn",
        K {
            narrow: 0.837,
            ordinary: 0.837,
            large: 0.953,
        },
    ),
    (
        "or",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "ml",
        K {
            narrow: 0.84,
            ordinary: 0.84,
            large: 0.96,
        },
    ),
    (
        "uz",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "uz-Cyrl",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "ne",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "as",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "az",
        K {
            narrow: 0.845,
            ordinary: 0.845,
            large: 0.989,
        },
    ),
    (
        "km",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "kk",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "sr",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "sr-Latn",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "ug",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "bg",
        K {
            narrow: 0.837,
            ordinary: 0.837,
            large: 0.953,
        },
    ),
    (
        "hy",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "lo",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "be",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "tt",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "ka",
        K {
            narrow: 0.841,
            ordinary: 0.841,
            large: 0.962,
        },
    ),
    (
        "mk",
        K {
            narrow: 0.837,
            ordinary: 0.837,
            large: 0.953,
        },
    ),
    (
        "vi",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "nl",
        K {
            narrow: 0.837,
            ordinary: 0.837,
            large: 0.953,
        },
    ),
    (
        "ro",
        K {
            narrow: 0.837,
            ordinary: 0.837,
            large: 0.953,
        },
    ),
    (
        "hu",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "sv",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "sq",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "da",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "fi",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "hr",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "sk",
        K {
            narrow: 0.842,
            ordinary: 0.842,
            large: 0.979,
        },
    ),
    (
        "nb",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "lt",
        K {
            narrow: 0.842,
            ordinary: 0.842,
            large: 0.979,
        },
    ),
    (
        "sl",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "bs",
        K {
            narrow: 0.842,
            ordinary: 0.842,
            large: 0.979,
        },
    ),
    (
        "lv",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "et",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "cy",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "mt",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "is",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
    (
        "lb",
        K {
            narrow: 0.837,
            ordinary: 0.837,
            large: 0.953,
        },
    ),
    (
        "mi",
        K {
            narrow: 0.837,
            ordinary: 0.837,
            large: 0.953,
        },
    ),
    (
        "nn",
        K {
            narrow: 0.863,
            ordinary: 0.863,
            large: 0.989,
        },
    ),
];
// ⟦ End of the table. ⟧
