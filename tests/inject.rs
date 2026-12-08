//! Integration tests for task T-04-1 — the injection of the replacement.
//!
//! # Why almost nothing here sends anything
//!
//! Every requirement of §4.5 is a statement about a **packet** or about an **order**: what is
//! in the array `SendInput` is given, in which order, how many structures a character outside
//! the BMP takes, how many calls are made, and what happens before what. None of that needs an
//! event to reach the machine, and letting one reach the machine would be the worst possible
//! way to test it: `SendInput` delivers to whatever window is in the foreground, and during
//! `cargo test` that is the terminal of whoever ran it.
//!
//! So module `inject` is split along exactly that line — pure builders into a caller's slice,
//! and a `lang_switcher::inject::Environment` that owns the four things steps 3 to 6 need from
//! the world. [`Bench`] below is an `Environment` that writes down what it was asked to do, and
//! that log is the evidence for FR-40, FR-41, FR-43, FR-44 and FR-45.
//!
//! # The two tests that do send, and the fence around them
//!
//! Points 22 and 23 of the acceptance criterion are end-to-end and cannot be anything else:
//! type into a window, replace, read the window back. They are `#[ignore]`d, so `cargo test`
//! never runs them, and they must be asked for explicitly:
//!
//! ```text
//! cargo test --test inject -- --ignored --test-threads=1
//! ```
//!
//! Both create their own window, and **neither sends a single event until it has established
//! that this window is the foreground one**. If it does not become foreground, the test fails
//! having sent nothing. That fence is the whole reason they are safe to run at all: the task
//! specification forbids synthetic input reaching any window but our own, and a check of
//! `GetForegroundWindow` immediately before the first `SendInput` is the only way to know.
//!
//! No test in this file installs a keyboard hook, for the reason `tests\hook.rs` gives: a
//! `WH_KEYBOARD_LL` hook in a process that is not pumping messages freezes the keyboard of
//! whoever is running `cargo test`.

use std::sync::{Mutex, MutexGuard, PoisonError};

use lang_switcher::buffer::{self, Recorder};
use lang_switcher::convert::{self, Keystroke};
use lang_switcher::hook::INJECTED_SIGNATURE;
use lang_switcher::inject::{
    self, Dispatched, Environment, InjectError, MODIFIER_COUNT, Modifiers, Replaced,
};
use lang_switcher::layouts::{KeyMapping, LayoutId, LayoutMap, LayoutMapBuilder, Mods};
use lang_switcher::settings::{self, ReplacementMethod};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE,
    VIRTUAL_KEY, VK_BACK, VK_DELETE, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN,
    VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN,
};

// ---------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------

/// Scan codes of `g h b d t n` on the main block of a set 1 keyboard.
///
/// In US they read `ghbdtn`; the same six physical keys read `привет` in Russian, which is the
/// example §1 of SPEC opens with and the one point 22 of the acceptance criterion asks for.
const GHBDTN: [u16; 6] = [0x22, 0x23, 0x30, 0x20, 0x14, 0x31];

/// `U+1F600`, whose UTF-16 spelling is the surrogate pair `D83D DE00` — point 12.
const NON_BMP: char = '\u{1F600}';

/// The leading half of that pair.
const HIGH_SURROGATE: u16 = 0xD83D;

/// The trailing half of that pair.
const LOW_SURROGATE: u16 = 0xDE00;

/// The eight modifier keys of FR-40 as this file's own `(virtual key, bit)` table — task T-04-2.
///
/// A second copy of the table module `inject` releases by, written out here on purpose: a test
/// that borrowed the module's own table could not catch the module putting the wrong bit on the
/// wrong key. It is what [`Bench::machine`] follows the keyboard with.
const MODIFIER_TABLE: [(VIRTUAL_KEY, Modifiers); MODIFIER_COUNT] = [
    (VK_LSHIFT, Modifiers::LEFT_SHIFT),
    (VK_RSHIFT, Modifiers::RIGHT_SHIFT),
    (VK_LCONTROL, Modifiers::LEFT_CTRL),
    (VK_RCONTROL, Modifiers::RIGHT_CTRL),
    (VK_LMENU, Modifiers::LEFT_ALT),
    (VK_RMENU, Modifiers::RIGHT_ALT),
    (VK_LWIN, Modifiers::LEFT_WIN),
    (VK_RWIN, Modifiers::RIGHT_WIN),
];

/// One `INPUT` reduced to the four fields the requirements speak about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Event {
    vk: u16,
    scan: u16,
    flags: u32,
    extra: usize,
}

impl Event {
    /// Whether this is a `Backspace` going down or up — the erasure half of FR-41.
    fn is_backspace(self, up: bool) -> bool {
        self.vk == VK_BACK.0 && (self.flags & KEYEVENTF_KEYUP.0 != 0) == up
    }

    /// Whether this is a character event — `KEYEVENTF_UNICODE`, `wVk = 0`, FR-41.
    ///
    /// Says nothing about the edge, deliberately: the assertions that only care that a slot
    /// holds a character read this one, and the assertions that care *which* edge it is read
    /// [`Event::is_unicode_edge`].
    fn is_unicode(self) -> bool {
        self.flags & KEYEVENTF_UNICODE.0 != 0 && self.vk == 0
    }

    /// Whether this is a character event going down or up — the form task T-10-4 established.
    ///
    /// The edge is part of the requirement now, exactly as it always was for `Backspace`,
    /// `Left` and `Shift`: a code unit travels as a down **and** an up, because Qt renders an
    /// unreleased unicode keydown as the character already latched and the up is what advances
    /// the latch. A test that checked only `is_unicode` would accept the old down-only form and
    /// the new one indifferently, which is the one thing these tests must not do.
    fn is_unicode_edge(self, up: bool) -> bool {
        self.is_unicode() && (self.flags & KEYEVENTF_KEYUP.0 != 0) == up
    }

    /// Whether this is the `Left` arrow of the **navigation block** going down or up — FR-42.
    ///
    /// The extended flag is part of the answer and not an extra: the arrow key and the keypad's
    /// `4` are the same virtual key, and only the `E0` prefix tells them apart.
    fn is_left(self, up: bool) -> bool {
        self.vk == VK_LEFT.0
            && self.flags & KEYEVENTF_EXTENDEDKEY.0 != 0
            && (self.flags & KEYEVENTF_KEYUP.0 != 0) == up
    }

    /// Whether this is a `Shift` going down or up — FR-40 steps 3 and 6, and FR-42's own.
    fn is_shift(self, up: bool) -> bool {
        (self.vk == VK_LSHIFT.0 || self.vk == VK_RSHIFT.0)
            && (self.flags & KEYEVENTF_KEYUP.0 != 0) == up
    }
}

/// Every event of `packet`, reduced.
fn reduce(packet: &[INPUT]) -> Vec<Event> {
    packet
        .iter()
        .map(|event| {
            let key = inject::keyboard(event)
                .expect("module inject builds keyboard events and nothing else");

            Event {
                vk: key.wVk.0,
                scan: key.wScan,
                flags: key.dwFlags.0,
                extra: key.dwExtraInfo,
            }
        })
        .collect()
}

/// What an [`Environment`] was asked to do, in the order it was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    /// FR-40 steps 3 and 6 asked what is held, and got this answer.
    Held(Modifiers),
    /// One `SendInput` — FR-41, FR-44.
    Send(Vec<Event>),
    /// The pause of FR-44.
    Pause(u32),
    /// FR-40 step 5 — the connection point of task T-05-1, FR-43.
    Switch,
    /// ⭐ Stage Э96 — the keystroke path's way back, after a packet that did not reach the screen.
    SwitchBack,
    /// ⭐ Stage E111, task T-111-9 — `EM_SETSEL` to the field of Notepad.
    Select(usize, usize),
}

/// An [`Environment`] that sends nothing and writes down everything.
struct Bench {
    /// What `held` answers, one entry per call. Past the end it answers "nothing held", which
    /// is what makes a test that only cares about the first answer short to write.
    answers: Vec<Modifiers>,
    /// How many times `held` has been asked.
    asked: usize,
    /// How many events every `send` refuses to take — FR-45.
    refuse: usize,
    /// The log.
    log: Vec<Step>,
    /// **Task T-04-2.** The keyboard state this bench models, when it models one.
    ///
    /// `None` is the bench of task T-04-1: `held` reads the scripted `answers` and the events it
    /// is sent change nothing. `Some` is a bench that behaves as the desktop does — the
    /// asynchronous key state follows *injected* modifier events as readily as physical ones —
    /// and it is the only way the trap of FR-42 becomes observable, because a `Shift` the
    /// replacement pressed and failed to release is then a `Shift` left down on the modelled
    /// keyboard. (Until task T-40-3 it was also a `Shift` step 6 found and pressed again; and it is
    /// the same property that made step 6 unable to see the user's own keys — finding С12.)
    keyboard: Option<Modifiers>,
    /// ⭐ **Stage E111, task T-111-6.** What `selects_only` answers — `true` is the field of
    /// Notepad of Windows 11, where the method `backspace` goes by the selection.
    selects: bool,
    /// ⭐ **Stage E111, task T-111-9.** What `field_selection` answers, one entry per call; past the
    /// end it repeats the last, and with no entries it answers `None`.
    field: Vec<Option<(usize, usize)>>,
    /// How many times `field_selection` has been asked.
    field_asked: usize,
    /// What `select_in_field` answers, one entry per call; past the end it answers yes.
    takes: Vec<bool>,
    /// How many times `select_in_field` has been called.
    selected: usize,
    /// What `arrows_may_be_queued` answers.
    arrows_queued: bool,
    /// How many times `note_arrows_sent` has been called.
    arrows_noted: usize,
    /// ⭐ **Stage E110, task T-110-4.** What `switches_ahead` answers — `true` is the field of
    /// Notepad of Windows 11 over Tamil text, where the selection goes out after the switch.
    ahead: bool,
}

impl Bench {
    /// A bench that holds nothing and accepts everything.
    fn new() -> Self {
        Self {
            answers: Vec::new(),
            asked: 0,
            refuse: 0,
            log: Vec::new(),
            keyboard: None,
            selects: false,
            field: Vec::new(),
            field_asked: 0,
            takes: Vec::new(),
            selected: 0,
            arrows_queued: false,
            arrows_noted: 0,
            ahead: false,
        }
    }

    /// A bench whose `held` answers `answers` in order.
    fn holding(answers: &[Modifiers]) -> Self {
        Self {
            answers: answers.to_vec(),
            ..Self::new()
        }
    }

    /// A bench whose every `SendInput` takes `refuse` events fewer than it was given — FR-45.
    fn refusing(refuse: usize) -> Self {
        Self {
            refuse,
            ..Self::new()
        }
    }

    /// **Task T-04-2.** A bench that models the machine: the user is holding `physical`, and
    /// every modifier event this bench is sent moves the state from there.
    fn machine(physical: Modifiers) -> Self {
        Self {
            keyboard: Some(physical),
            ..Self::new()
        }
    }

    /// What the modelled keyboard holds now.
    fn keyboard(&self) -> Modifiers {
        self.keyboard.unwrap_or(Modifiers::NONE)
    }

    /// Every packet that was sent, in order.
    fn sent(&self) -> Vec<Vec<Event>> {
        self.log
            .iter()
            .filter_map(|step| match step {
                Step::Send(events) => Some(events.clone()),
                _ => None,
            })
            .collect()
    }

    /// Every event that was sent, in order, with the packet boundaries dropped.
    fn stream(&self) -> Vec<Event> {
        self.sent().concat()
    }

    /// Position of the first step satisfying `wanted`, if there is one.
    fn position(&self, wanted: impl FnMut(&Step) -> bool) -> Option<usize> {
        self.log.iter().position(wanted)
    }
}

impl Environment for Bench {
    fn held(&mut self) -> Modifiers {
        let answer = match self.keyboard {
            // A modelled keyboard answers with its state and not with a script — that is what
            // makes the two questions of FR-40 steps 3 and 6 able to disagree honestly.
            Some(state) => state,
            None => self
                .answers
                .get(self.asked)
                .copied()
                .unwrap_or(Modifiers::NONE),
        };

        self.asked += 1;
        self.log.push(Step::Held(answer));

        answer
    }

    fn send(&mut self, events: &[INPUT]) -> u32 {
        let reduced = reduce(events);

        // A modelled keyboard follows its own events, exactly as the desktop's asynchronous key
        // state follows injected ones.
        if let Some(state) = self.keyboard.as_mut() {
            for event in &reduced {
                for (key, bit) in MODIFIER_TABLE {
                    if event.vk == key.0 {
                        *state = if event.flags & KEYEVENTF_KEYUP.0 == 0 {
                            state.with(bit)
                        } else {
                            Modifiers::from_bits_truncate(state.bits() & !bit.bits())
                        };
                    }
                }
            }
        }

        self.log.push(Step::Send(reduced));

        let taken = events.len().saturating_sub(self.refuse);

        u32::try_from(taken).unwrap_or(u32::MAX)
    }

    fn pause(&mut self, delay_ms: u32) {
        self.log.push(Step::Pause(delay_ms));
    }

    fn selects_only(&mut self) -> bool {
        self.selects
    }

    fn field_selection(&mut self) -> Option<(usize, usize)> {
        let answer = self
            .field
            .get(self.field_asked)
            .or_else(|| self.field.last())
            .copied()
            .flatten();

        self.field_asked += 1;

        answer
    }

    fn select_in_field(&mut self, start: usize, end: usize) -> bool {
        let answer = self.takes.get(self.selected).copied().unwrap_or(true);

        self.selected += 1;
        self.log.push(Step::Select(start, end));

        answer
    }

    fn arrows_may_be_queued(&mut self) -> bool {
        self.arrows_queued
    }

    fn note_arrows_sent(&mut self) {
        self.arrows_noted += 1;
    }

    fn switches_ahead(&mut self) -> bool {
        self.ahead
    }

    fn switch_layout(&mut self) {
        self.log.push(Step::Switch);
    }

    fn switch_back(&mut self) {
        self.log.push(Step::SwitchBack);
    }
}

/// The hardwired US half of the FR-25 table — the layout the strokes are recorded under.
fn us() -> LayoutMap {
    convert::fallback_map(convert::FALLBACK_US).expect("the FR-25 table carries US")
}

/// The hardwired Russian half of the FR-25 table — the target of the conversion.
fn russian() -> LayoutMap {
    convert::fallback_map(convert::FALLBACK_RUSSIAN).expect("the FR-25 table carries Russian")
}

/// The six strokes of `ghbdtn`, as the buffer would have recorded them under US.
fn ghbdtn() -> Vec<Keystroke> {
    let source = us();

    GHBDTN
        .iter()
        .map(|&scan| Keystroke::recorded_in(&source, scan, false, Mods::NONE))
        .collect()
}

/// The scan code of the space bar — the soft boundary of FR-10, task **Т-24-3**.
const SCAN_SPACE: u16 = 0x39;

/// The six keys of `ghbdtn` **and the space bar**, as a live cache of FR-20 carries them.
///
/// Not [`us`] and [`russian`], and that used to matter: the hardwired table of FR-25 had 47 rows
/// of the main block, the space bar was not one of them, and a space decoded through it carried
/// no character at all — finding м-Э24-1. Task Т-25-1 closed it, so the two would answer alike
/// today; this pair is kept because the mainline claim of task Т-24-3 is about the product's
/// normal state, and a six-key synthetic layout says so with nothing else in it. The two maps
/// that carry the correspondence are checked against each other elsewhere:
/// `tests\convert.rs::the_fallback_table_converts_exactly_as_the_live_cache_does`.
fn ghbdtn_layout(layout: LayoutId, characters: [char; 6]) -> LayoutMap {
    let mut builder = LayoutMapBuilder::new(layout);

    for (&scan, &character) in GHBDTN.iter().zip(characters.iter()) {
        builder.set(scan, false, Mods::NONE, KeyMapping::from_char(character));
    }

    builder.set(SCAN_SPACE, false, Mods::NONE, KeyMapping::from_char(' '));
    builder.finish()
}

/// The English half of the pair above.
fn us_with_space() -> LayoutMap {
    ghbdtn_layout(
        LayoutId::from_raw(0x0409_0409),
        ['g', 'h', 'b', 'd', 't', 'n'],
    )
}

/// The Russian half of the pair above.
fn russian_with_space() -> LayoutMap {
    ghbdtn_layout(
        LayoutId::from_raw(0x0419_0419),
        ['п', 'р', 'и', 'в', 'е', 'т'],
    )
}

/// The six strokes of `ghbdtn` with `spaces` presses of the space bar after them.
///
/// «слово + хвост», the state the soft boundary of FR-10 leaves in the ring since task Т-24-2.
/// The tail is decoded through the same layout the word is, because that is where it comes from:
/// the recorder puts the space bar through the cache like any other key.
fn ghbdtn_with_tail(spaces: usize) -> Vec<Keystroke> {
    let source = us_with_space();

    let mut strokes: Vec<Keystroke> = GHBDTN
        .iter()
        .map(|&scan| Keystroke::recorded_in(&source, scan, false, Mods::NONE))
        .collect();

    let space = Keystroke::recorded_in(&source, SCAN_SPACE, false, Mods::NONE);
    strokes.extend(std::iter::repeat_n(space, spaces));
    strokes
}

/// A one-key layout in which `scan` produces `mapping`.
fn layout_with(layout: LayoutId, scan: u16, mapping: KeyMapping) -> LayoutMap {
    let mut builder = LayoutMapBuilder::new(layout);
    builder.set(scan, false, Mods::NONE, mapping);
    builder.finish()
}

/// `text` as UTF-16.
fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// **The lock every check that makes a `SendInput` come up short has to take** — task T-13-25.
///
/// [`inject::send_mismatches`] is state of the *process* and `cargo test` runs a binary's checks
/// in parallel, so two checks that both make a call come up short while both assert on the
/// counters would be asserting on each other's timing. Until this task there was exactly one
/// such check and the file said so; the counter now has to be readable from the checks of the
/// press as well, and one lock is a cheaper answer than counters that may only be compared with
/// `>=`.
static SHORT_SEND: Mutex<()> = Mutex::new(());

/// Takes that lock, ignoring the poisoning a check that already failed would have left: the
/// counters are `AtomicU32` and no panic can leave them half-written, so a poisoned lock here
/// would only turn one red check into several.
fn short_sends_are_mine() -> MutexGuard<'static, ()> {
    SHORT_SEND.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---------------------------------------------------------------------------------------
// Point 9 — FR-03: every `INPUT` carries the signature
// ---------------------------------------------------------------------------------------

/// **FR-03.** Every structure this module sends carries [`INJECTED_SIGNATURE`] in
/// `dwExtraInfo`, whichever of the three packets it belongs to.
///
/// This is the requirement the whole program rests on and the one whose absence is invisible
/// until it is catastrophic: an `INPUT` without the signature comes back through the hook as
/// the user's own typing, goes into the buffer, and the next hotkey press converts the
/// program's own output — for ever. So the check is made against the events that actually left,
/// through the environment, and not against a builder called in isolation.
#[test]
fn every_input_sent_carries_the_injected_signature_of_fr03() {
    let mut bench = Bench::holding(&[
        Modifiers::LEFT_SHIFT.with(Modifiers::RIGHT_CTRL),
        Modifiers::LEFT_WIN,
    ]);

    let outcome = inject::replace_in(&mut bench, &ghbdtn(), &russian(), 0)
        .expect("the packet is sized from the lengths it is built with");

    // Two packets really did go out: the release of step 3 and the replacement. (A third, the
    // restore of step 6, went out too until task T-40-3.) A test that found nothing would pass the
    // loop below vacuously.
    assert_eq!(bench.sent().len(), 2);
    assert_eq!(outcome.erased, 6);
    assert_eq!(outcome.typed, 6);

    let stream = bench.stream();

    // 6 backspaces down + 6 up + 6 characters down + 6 up + 2 released.
    assert_eq!(stream.len(), 6 * 2 + 6 * 2 + 2);

    for event in stream {
        assert_eq!(
            event.extra, INJECTED_SIGNATURE,
            "FR-03: every INPUT carries the signature, this one did not: {event:?}"
        );
    }
}

/// The signature is on the two builders directly as well, including the modifier packets a
/// replacement with nothing held would never produce.
#[test]
fn the_signature_is_on_every_modifier_event_of_both_directions() {
    let all = Modifiers::from_bits_truncate(u8::MAX);
    let mut out = [INPUT::default(); MODIFIER_COUNT];

    for build in [
        inject::build_release as fn(Modifiers, &mut [INPUT]) -> Result<usize, InjectError>,
        inject::build_restore,
    ] {
        let len = build(all, &mut out).expect("eight keys fit an array of MODIFIER_COUNT");

        assert_eq!(len, MODIFIER_COUNT);

        for event in reduce(&out[..len]) {
            assert_eq!(event.extra, INJECTED_SIGNATURE);
        }
    }
}

// ---------------------------------------------------------------------------------------
// Point 10 — FR-41: the shape of the array
// ---------------------------------------------------------------------------------------

/// **FR-41.** `N` × (`Backspace` down + up), and only then the characters as
/// `KEYEVENTF_UNICODE` with `wVk = 0` and `wScan` = the code unit — each unit down **and** up.
#[test]
fn the_packet_is_backspaces_down_and_up_first_then_unicode_events() {
    let text = utf16("привет");
    let mut out = [INPUT::default(); inject::replacement_events(6, 6)];

    let len = inject::build_replacement(6, &text, &mut out).expect("the array is exactly sized");

    assert_eq!(len, 24);

    let events = reduce(&out[..len]);

    // The erasure comes first, in full, and alternates down and up.
    for (index, event) in events[..12].iter().enumerate() {
        assert!(
            event.is_backspace(index % 2 == 1),
            "FR-41: event {index} must be Backspace {}",
            if index % 2 == 1 { "up" } else { "down" }
        );
        assert_eq!(event.scan, 0);
    }

    // Then the characters, in the order they are to appear, as a down and an up per code unit.
    // Task T-10-4: the up is not optional — without it Qt renders every unit after the first as
    // the first, so the pairing is checked here rather than merely the presence of characters.
    let characters = &events[12..];

    assert_eq!(characters.len(), text.len() * 2);

    for (index, &unit) in text.iter().enumerate() {
        let down = characters[index * 2];
        let up = characters[index * 2 + 1];

        assert!(
            down.is_unicode_edge(false),
            "FR-41: character {index} goes down first"
        );
        assert!(
            up.is_unicode_edge(true),
            "T-10-4: character {index} is released before the next one is pressed"
        );
        assert_eq!(down.scan, unit, "FR-41: wScan is the character");
        assert_eq!(up.scan, unit, "the release names the same code unit");
    }
}

/// **Task T-10-4.** A code unit costs two structures in both modes, and the two sizing functions
/// say so — they are what every caller sizes an array with, so an arithmetic that disagreed with
/// the builders would be refused packets rather than wrong ones.
#[test]
fn a_code_unit_is_two_structures_and_both_sizing_functions_agree() {
    assert_eq!(inject::EVENTS_PER_UNIT, 2);

    // Nothing to erase and nothing to say is nothing at all; then one unit, then the six of
    // `привет` with six characters to take off the screen first.
    assert_eq!(inject::replacement_events(0, 0), 0);
    assert_eq!(inject::replacement_events(0, 1), 2);
    assert_eq!(inject::replacement_events(6, 6), 24);

    // The compatibility mode adds the two `Shift` events and the arrows, and counts the
    // insertion identically. With nothing selected there is no `Shift` at all.
    assert_eq!(inject::selection_events(0, 1), 2);
    assert_eq!(inject::selection_events(6, 6), 26);

    // A character outside the BMP is two code units and therefore four structures.
    assert_eq!(inject::replacement_events(1, 2), 6);
    assert_eq!(inject::selection_events(1, 2), 8);

    // And the builders write exactly what the arithmetic promised.
    let text = utf16("привет");
    let mut out = [INPUT::default(); inject::replacement_events(6, 6)];
    assert_eq!(
        inject::build_replacement(6, &text, &mut out),
        Ok(inject::replacement_events(6, 6))
    );

    let mut out = [INPUT::default(); inject::selection_events(6, 6)];
    assert_eq!(
        inject::build_selection(6, &text, &mut out),
        Ok(inject::selection_events(6, 6))
    );
}

/// **Task T-10-4.** A packet ends on a **release**, in both modes, so that it leaves the latch
/// of the receiving application clean.
///
/// This is the half of the defect that made the down+up form look unusable when it was first
/// measured. Qt advances its character latch on the keyup, so a packet that ended on a keydown
/// left the last code unit latched — and the first code unit of the *next* packet was rendered
/// as that stale one and lost. Measured in Telegram Desktop 7.0.9: a packet of pairs followed
/// by a single down-only unit prints that unit correctly, while a packet whose tail was
/// down-only swallows the first character of whatever comes next.
#[test]
fn a_packet_ends_on_a_release_so_the_next_one_is_not_swallowed() {
    let text = utf16("привет");

    let mut out = [INPUT::default(); inject::replacement_events(6, 6)];
    let len = inject::build_replacement(6, &text, &mut out).expect("sized");
    let events = reduce(&out[..len]);

    assert!(
        events[len - 1].is_unicode_edge(true),
        "FR-41: the last event of a replacement is the release of the last code unit"
    );
    assert_eq!(events[len - 1].scan, *text.last().expect("six units"));

    let mut out = [INPUT::default(); inject::selection_events(6, 6)];
    let len = inject::build_selection(6, &text, &mut out).expect("sized");
    let events = reduce(&out[..len]);

    assert!(
        events[len - 1].is_unicode_edge(true),
        "FR-42: and the compatibility packet ends the same way"
    );

    // The two modes differ in how the old text leaves the screen and in nothing else: the
    // character run at the end of both is the same array of events.
    let mut backspace = [INPUT::default(); inject::replacement_events(6, 6)];
    let taken = inject::build_replacement(6, &text, &mut backspace).expect("sized");
    let backspace = reduce(&backspace[..taken]);

    let mut selection = [INPUT::default(); inject::selection_events(6, 6)];
    let taken = inject::build_selection(6, &text, &mut selection).expect("sized");
    let selection = reduce(&selection[..taken]);

    assert_eq!(
        backspace[12..],
        selection[14..],
        "both modes insert through the very same character events"
    );
}

/// A packet that does not fit is refused whole — FR-41 is about an array that is complete and
/// in order, and half of one is worse than none.
#[test]
fn a_packet_that_does_not_fit_is_refused_and_nothing_is_written() {
    let mut out = [INPUT::default(); 3];

    // 2 backspaces (4 events) and two characters (4 events): the packet is eight and the array
    // is three, so nothing is written and the exact length is reported back.
    assert_eq!(
        inject::build_replacement(2, &utf16("ab"), &mut out),
        Err(InjectError::OutputTooSmall { needed: 8 })
    );

    // Untouched: every slot is still the zeroed structure the array was built with, and a
    // zeroed `INPUT` is not even a keyboard event.
    for slot in &out {
        assert!(
            inject::keyboard(slot).is_none(),
            "a refused packet writes nothing at all"
        );
    }
}

/// An empty buffer is not a `SendInput` call with an empty array, which the system rejects.
#[test]
fn nothing_to_send_makes_no_call_at_all() {
    let mut bench = Bench::new();

    assert_eq!(
        inject::dispatch_in(&mut bench, &[], 0),
        Dispatched::default()
    );
    assert_eq!(
        inject::dispatch_in(&mut bench, &[], 25),
        Dispatched::default()
    );
    assert!(bench.log.is_empty());
}

// ---------------------------------------------------------------------------------------
// Point 11 — FR-41: `N` counts characters, not keystrokes
// ---------------------------------------------------------------------------------------

/// **FR-41.** A ligature is one keystroke and several characters, and all of them are erased.
///
/// The trap the requirement names: counting keystrokes would send one `Backspace` for a key
/// that put two characters on the screen and leave the rest of them behind.
#[test]
fn n_counts_characters_so_a_ligature_is_erased_whole() {
    // One key that gives two characters — what `ToUnicodeEx` reports as a ligature.
    let ligature = KeyMapping::from_to_unicode(2, &utf16("ij"));
    assert!(ligature.is_ligature());

    let source = layout_with(LayoutId::from_raw(0x0413_0413), 0x16, ligature);
    let strokes = [Keystroke::recorded_in(&source, 0x16, false, Mods::NONE)];

    // One stroke, two characters — and it is the two that decide.
    assert_eq!(strokes.len(), 1);
    assert_eq!(inject::typed_chars(&strokes), 2);

    // The same statement through the whole path: the target has nothing on that key, so FR-23
    // carries the stroke through unchanged and the two characters are erased and retyped.
    let mut bench = Bench::new();
    let outcome = inject::replace_in(&mut bench, &strokes, &russian(), 0)
        .expect("the packet is sized from the lengths it is built with");

    assert_eq!(outcome.erased, 2, "FR-41: two characters, two backspaces");

    let replacement = &bench.sent()[0];
    assert_eq!(replacement.iter().filter(|e| e.vk == VK_BACK.0).count(), 4);
}

/// The keys that put nothing on the screen contribute nothing to `N`.
///
/// A key the layout has no character for (FR-23) is recorded as a stroke and erases nothing,
/// because there is nothing of its own to erase.
///
/// ⚠ **This test never covered the dead key its prose used to claim** — audit of 2026-08-31,
/// finding №5. It said "a dead key that has not composed yet erases nothing" and then built a
/// `KeyMapping::EMPTY`, which is a key with no character at all; a real dead mapping carries
/// its accent (FR-24) and was counted as one for as long as the sentence stood. The dead key
/// has its own checks now, built from `KeyMapping::dead` and measured against a live layout —
/// see [`a_composed_pair_is_one_character_on_the_screen`] and the block below it.
#[test]
fn a_stroke_that_produced_no_character_erases_nothing() {
    let nothing = Keystroke::new(
        LayoutId::from_raw(0x0409_0409),
        0x01,
        false,
        Mods::NONE,
        KeyMapping::EMPTY,
    );

    assert_eq!(inject::typed_chars(&[nothing]), 0);
    assert_eq!(inject::typed_chars(&[]), 0);

    // And a real run of six ordinary keys is six characters, not six of something else.
    assert_eq!(inject::typed_chars(&ghbdtn()), 6);
}

// ---------------------------------------------------------------------------------------
// Э20 — мёртвые клавиши. Находка №5 аудита 2026-08-31, решение — DECISIONS вопрос 75.
//
// Числа сняты прибором `deadkeys` из песочницы автора на настоящей раскладке
// «США (международная)» (KLID 00020409, HKL F0010409) и подтверждены живым опытом
// пользователя в Блокноте; журналы — `scratchpad-Э20\замер-композиции.txt` и
// `красное-до-живое.txt`. Раскладка здесь строится синтетически (`KeyMapping::dead`),
// чтобы эти проверки жили в батарее и на машине, где стоят ровно две раскладки.
// ---------------------------------------------------------------------------------------

/// Мёртвый символ раскладки `00020409` — сам апостроф `U+0027`, не `U+00B4`.
///
/// Снято прибором (столбец «В БУФЕРЕ»: «caf'e») и подтверждено живым опытом: после замены
/// на экране стояло «сфа'у» — апостроф на месте четвёртого штриха.
const DEAD_ACUTE: char = '\u{0027}';

/// Штрихи слова `café`, как их записал бы буфер под «США (международной)».
///
/// Пять штрихов: `c`, `a`, `f`, мёртвый акут и `e`. Продукт зовёт `ToUnicodeEx` с
/// `TO_UNICODE_NO_STATE` (FR-06), поэтому состояние мёртвой клавиши не копится и акут
/// с буквой остаются двумя независимыми штрихами — ровно то, что прибор снял на живой
/// раскладке.
fn cafe_under_us_international() -> Vec<Keystroke> {
    let source = us_international();

    [0x2E, 0x1E, 0x21, 0x28, 0x12]
        .iter()
        .map(|&scan| Keystroke::recorded_in(&source, scan, false, Mods::NONE))
        .collect()
}

/// Синтетическая «США (международная)»: пять клавиш слова `café`, четвёртая — мёртвая.
fn us_international() -> LayoutMap {
    let mut builder = LayoutMapBuilder::new(LayoutId::from_raw(0x0409_0409));
    builder.set(0x2E, false, Mods::NONE, KeyMapping::from_char('c'));
    builder.set(0x1E, false, Mods::NONE, KeyMapping::from_char('a'));
    builder.set(0x21, false, Mods::NONE, KeyMapping::from_char('f'));
    builder.set(0x28, false, Mods::NONE, KeyMapping::dead(DEAD_ACUTE));
    builder.set(0x12, false, Mods::NONE, KeyMapping::from_char('e'));
    builder.finish()
}

/// Цель первого шага цикла: те же клавиши по-русски. На мёртвой клавише цели нет ничего —
/// штрих проходит насквозь по FR-24.
fn russian_for_cafe() -> LayoutMap {
    let mut builder = LayoutMapBuilder::new(LayoutId::from_raw(0x0419_0419));
    builder.set(0x2E, false, Mods::NONE, KeyMapping::from_char('с'));
    builder.set(0x1E, false, Mods::NONE, KeyMapping::from_char('ф'));
    builder.set(0x21, false, Mods::NONE, KeyMapping::from_char('а'));
    builder.set(0x12, false, Mods::NONE, KeyMapping::from_char('у'));
    builder.finish()
}

/// **FR-24 не тронут: мёртвый штрих по-прежнему хранится с флагом и со своим акцентом.**
///
/// Ремонт Э20 менял только *счёт* стираемого, и это проверка на то, что он не «починил»
/// дефект, опустошив отображение: пустой мёртвый штрих тоже дал бы ноль на экране, но
/// сломал бы FR-24 и перенос «без изменений».
#[test]
fn a_dead_stroke_is_still_recorded_with_its_flag_and_its_accent() {
    let strokes = cafe_under_us_international();
    let dead = strokes[3];

    assert!(dead.is_dead(), "FR-24: штрих несёт флаг мёртвой клавиши");
    assert_eq!(
        dead.produced().units(),
        &utf16("'")[..],
        "FR-24: акцент хранится в штрихе как был — не опустошён"
    );
}

/// **FR-41 после Э20: `N` — это символы НА ЭКРАНЕ, и скомпонованная пара их даёт один.**
///
/// Замер на живой «США (международной)»: `c a f ' e` кладёт на экран **`café` — четыре
/// символа** (`ToUnicodeEx` вернул `-1` на акут и `1` на `e`, отдав скомпонованное `é`),
/// а в буфер — **пять штрихов**. Считать пять значит послать пятый `Backspace` и съесть
/// символ **перед** словом — чужой текст. Живой опыт 2026-08-31 это и показал: из
/// «12345 café» вышло «12345сфа'у», пробел съеден.
#[test]
fn a_composed_pair_is_one_character_on_the_screen() {
    let strokes = cafe_under_us_international();

    assert_eq!(strokes.len(), 5, "в буфере пять штрихов");
    assert_eq!(
        inject::typed_chars(&strokes),
        4,
        "на экране «café» — четыре символа (прибор deadkeys, строка «слово целиком»)"
    );
}

/// **Хвостовая мёртвая клавиша: на экране ещё ничего.**
///
/// Замер: одна мёртвая клавиша без продолжения кладёт на экран **ноль** символов
/// (`ToUnicodeEx` вернул `-1`, акцент подвешен и готовым символом ещё не стал),
/// а в буфере это один штрих с флагом.
#[test]
fn a_trailing_dead_key_is_nothing_on_the_screen_yet() {
    let source = us_international();
    let dead = [Keystroke::recorded_in(&source, 0x28, false, Mods::NONE)];

    assert!(dead[0].is_dead(), "FR-24: штрих хранится с флагом");
    assert_eq!(
        inject::typed_chars(&dead),
        0,
        "на экране ещё ничего (прибор deadkeys, «dead последним, без продолжения»)"
    );
}

/// **Цена выбранного правила, названная вслух** — DECISIONS вопрос 75.
///
/// Продукт не может отличить `' e` (компонуется, один символ) от `' t` (не компонуется,
/// два), не спросив ОС с накоплением состояния, а это запрещает FR-06. Правило «мёртвый
/// штрих вносит ноль» ошибается на несоставляющей паре **в меньшую сторону**: на экране
/// два символа, сотрётся один, лишний акцент останется стоять. Это осознанный выбор —
/// недостереть значит оставить свой видимый символ, перестереть значит молча съесть чужой
/// текст. Тест держит эту цену на виду, чтобы её нельзя было изменить не заметив.
#[test]
fn the_chosen_rule_is_one_short_on_a_pair_that_does_not_compose() {
    let mut builder = LayoutMapBuilder::new(LayoutId::from_raw(0x0409_0409));
    builder.set(0x28, false, Mods::NONE, KeyMapping::dead(DEAD_ACUTE));
    builder.set(0x14, false, Mods::NONE, KeyMapping::from_char('t'));
    let source = builder.finish();

    let strokes: Vec<Keystroke> = [0x28, 0x14]
        .iter()
        .map(|&scan| Keystroke::recorded_in(&source, scan, false, Mods::NONE))
        .collect();

    // Прибор: на экране «'t» — два символа. Правило отвечает один, и это известно.
    assert_eq!(
        inject::typed_chars(&strokes),
        1,
        "правило вносит ноль за мёртвую: один вместо двух — недостирание, безопасная сторона"
    );
}

/// **Хвост мягкой границы стирается и печатается наравне со словом** — задача Т-24-3.
///
/// `N` из FR-41 — число символов на экране, и с задачи Т-24-2 прогон может кончаться
/// пробелами: пробел стоит на экране обычным символом, стирается обычным `Backspace` и
/// кладётся обратно обычным `KEYEVENTF_UNICODE`. Ни одной оговорки под хвост в механике счёта
/// не заводится — она считает единицы отображения, а у пробела их ровно одна.
///
/// Второй счёт, `as_injected`, снят здесь же: со второго шага цикла на экране стоит
/// предыдущая инжекция (Э20), и у неё та же ширина — пробел отображается в пробел в обеих
/// раскладках пары.
#[test]
fn a_word_with_a_tail_of_spaces_is_erased_and_retyped_whole() {
    let strokes = ghbdtn_with_tail(1);

    assert_eq!(
        inject::OnScreen::as_typed(&strokes).characters(),
        7,
        "FR-41: «ghbdtn » стоит на экране семью символами — шесть букв и хвост"
    );

    let mut bench = Bench::new();
    let outcome = inject::replace_in(&mut bench, &strokes, &russian_with_space(), 0)
        .expect("пакет размерен по длинам, которыми построен");

    assert_eq!(
        outcome.erased, 7,
        "стирается всё, что этот прогон поставил на экран, — вместе с хвостом"
    );
    assert_eq!(
        outcome.typed, 7,
        "и кладётся «привет » — столько же, сколько стёрто"
    );

    assert_eq!(
        inject::OnScreen::as_injected(&strokes, &russian_with_space()).characters(),
        7,
        "со второго шага цикла считается предыдущая инжекция, и она той же ширины"
    );

    // Хвост из двух пробелов — то же самое и на единицу шире с каждой стороны.
    let longer = ghbdtn_with_tail(2);

    assert_eq!(inject::OnScreen::as_typed(&longer).characters(), 8);
    assert_eq!(
        inject::OnScreen::as_injected(&longer, &russian_with_space()).characters(),
        8
    );
}

/// **Хвост считается и в аварийном режиме: семь из семи** — находка м-Э24-1 закрыта, задача
/// **Т-25-1** (решение пользователя 84.1).
///
/// Этот тест — перевёрнутый: до задачи Т-25-1 он стоял здесь под именем
/// `the_space_bar_is_absent_from_the_hardwired_table_of_fr25` и утверждал измеренную нехватку —
/// клавиши пробела среди 47 строк [`FALLBACK_KEYS`] не было, штрих пробела не нёс ни одной
/// единицы отображения, и счёт FR-41 на аварийном пути выходил короче действительного на длину
/// хвоста: «ghbdtn » стиралось шестью `Backspace` из семи нужных. Безразлично это было ровно до
/// задачи Т-24-2, которая начала класть пробел в кольцо.
///
/// Теперь строка `(0x39, [' ', ' '], [' ', ' '])` в таблице есть, и здесь утверждается
/// присутствие: аварийная таблица отдаёт пробел обеими половинами, конвертация переносит его как
/// есть (FR-23 — клавиша читается одинаково в обеих раскладках), и счёт стирания совпадает с тем,
/// что стоит на экране. Живой кэш FR-20 пробел отдавал всегда — `tests\layouts.rs`,
/// `the_live_cache_of_fr20_carries_the_space_bar`; с этой правкой аварийный резерв отвечает как
/// он, что и делает его резервом, а не второй, тихо иной программой.
#[test]
fn the_space_bar_is_in_the_hardwired_table_of_fr25_and_the_tail_is_counted() {
    let (fallback, target) = (us(), russian());
    let space = Keystroke::recorded_in(&fallback, SCAN_SPACE, false, Mods::NONE);

    assert_eq!(
        space.produced().single_char(),
        Some(' '),
        "аварийная таблица FR-25 обязана отдавать пробел: без него счёт FR-41 короче экрана"
    );
    assert_eq!(
        Keystroke::recorded_in(&target, SCAN_SPACE, false, Mods::NONE)
            .produced()
            .single_char(),
        Some(' '),
        "обе половины таблицы — это одна клавиша, а не одна из двух"
    );

    // И вот чем это оборачивается для счёта FR-41 на аварийном пути.
    let mut strokes: Vec<Keystroke> = GHBDTN
        .iter()
        .map(|&scan| Keystroke::recorded_in(&fallback, scan, false, Mods::NONE))
        .collect();
    strokes.push(space);

    assert_eq!(
        inject::OnScreen::as_typed(&strokes).characters(),
        7,
        "семь из семи: «ghbdtn » стирается целиком, хвост считается вместе со словом"
    );
    assert_eq!(
        inject::OnScreen::as_injected(&strokes, &target).characters(),
        7,
        "и то, что кладётся взамен, той же ширины — хвост переносится как есть"
    );
}

/// **Соседний текст цел: замена стирает ровно слово** — инвариант И-1 этапа Э20.
///
/// Тот же путь, что прошёл живой опыт, только через стенд: пять штрихов `café`, цель —
/// русская. Четыре `Backspace`, а не пять; пятый забрал бы символ, стоящий перед словом.
#[test]
fn a_word_with_a_dead_key_is_erased_without_touching_its_neighbour() {
    let strokes = cafe_under_us_international();

    let mut bench = Bench::new();
    let outcome = inject::replace_in(&mut bench, &strokes, &russian_for_cafe(), 0)
        .expect("пакет размерен по длинам, которыми построен");

    assert_eq!(
        outcome.erased, 4,
        "FR-41: на экране «café» четыре символа — четыре Backspace, сосед не тронут"
    );
    assert_eq!(
        outcome.typed, 5,
        "инжекция кладёт «сфа'у» — мёртвый штрих проходит насквозь по FR-24 и композиции \
         при KEYEVENTF_UNICODE нет"
    );

    // Четыре символа — восемь событий: FR-41 просит Backspace вниз и вверх.
    let replacement = &bench.sent()[0];
    assert_eq!(
        replacement.iter().filter(|e| e.vk == VK_BACK.0).count(),
        8,
        "четыре Backspace, каждый вниз и вверх"
    );
}

/// **Шаг цикла ≥ 2 стирает то, что стоит на экране** — инвариант И-2 этапа Э20.
///
/// На втором шаге на экране стоит **предыдущая инжекция**, а не то, что набрал человек.
/// С мёртвой клавишей числа расходятся уже на первом шаге: `café` набрано — четыре
/// символа, те же штрихи вложены по-русски — «сфа'у», пять, потому что композиции при
/// `KEYEVENTF_UNICODE` нет. Это и снял живой опыт 2026-08-31.
#[test]
fn the_second_step_erases_what_the_first_one_injected() {
    let strokes = cafe_under_us_international();
    let first_target = russian_for_cafe();

    let mut bench = Bench::new();
    let first = inject::replace_in_with(
        &mut bench,
        &strokes,
        &first_target,
        inject::OnScreen::as_typed(&strokes),
        0,
        ReplacementMethod::Backspace,
    )
    .expect("пакет размерен");

    assert_eq!(first.erased, 4, "первый шаг стирает набранное — «café»");
    assert_eq!(first.typed, 5, "и кладёт на экран пять символов — «сфа'у»");

    // Второй шаг: те же штрихи (FR-32 буфер не переписывает), другая цель. Считать надо
    // по тому, что стоит на экране сейчас, — по предыдущей инжекции.
    let second = inject::replace_in_with(
        &mut bench,
        &strokes,
        &us_international(),
        inject::OnScreen::as_injected(&strokes, &first_target),
        0,
        ReplacementMethod::Backspace,
    )
    .expect("пакет размерен");

    assert_eq!(
        second.erased, 5,
        "на экране стоит предыдущая инжекция — пять символов, а не четыре набранных"
    );
}

/// **Лигатура на шаге цикла ≥ 2 — та же нога, вторым родом отображения.**
///
/// Лигатур (отображение len>1) не нашлось ни на одной раскладке машины — прибор `deadkeys`
/// ответил «лигатур: НЕТ» на всех трёх, и это записано прямо: живой лигатурой нога не
/// меряется. Синтетикой — меряется, и здесь она измерена.
#[test]
fn the_second_step_erases_a_ligature_the_first_one_injected() {
    let source = layout_with(
        LayoutId::from_raw(0x0409_0409),
        0x16,
        KeyMapping::from_char('u'),
    );
    let strokes = [Keystroke::recorded_in(&source, 0x16, false, Mods::NONE)];

    let ligature = KeyMapping::from_to_unicode(2, &utf16("ij"));
    let first_target = layout_with(LayoutId::from_raw(0x0413_0413), 0x16, ligature);

    let mut bench = Bench::new();
    let first = inject::replace_in_with(
        &mut bench,
        &strokes,
        &first_target,
        inject::OnScreen::as_typed(&strokes),
        0,
        ReplacementMethod::Backspace,
    )
    .expect("пакет размерен");

    assert_eq!(
        first.erased, 1,
        "на экране был один символ — то, что набрали"
    );
    assert_eq!(first.typed, 2, "инжекция положила на экран два символа");

    let second_target = layout_with(
        LayoutId::from_raw(0x0419_0419),
        0x16,
        KeyMapping::from_char('г'),
    );
    let second = inject::replace_in_with(
        &mut bench,
        &strokes,
        &second_target,
        inject::OnScreen::as_injected(&strokes, &first_target),
        0,
        ReplacementMethod::Backspace,
    )
    .expect("пакет размерен");

    assert_eq!(
        second.erased, 2,
        "на экране стоит предыдущая инжекция — два символа, а не один исходный штрих"
    );
}

// ---------------------------------------------------------------------------------------
// Point 12 — FR-41: surrogate pairs
// ---------------------------------------------------------------------------------------

/// **FR-41.** A character outside the BMP leaves as its two code units, adjacent and in order —
/// a pair split apart is two undefined characters, not one character.
///
/// Since task T-10-4 a code unit is a down and an up, so the character is four structures: the
/// leading half pressed and released, then the trailing half. The order of the *units* is what
/// FR-41 fixes and it is unchanged.
#[test]
fn a_character_outside_the_bmp_leaves_as_two_adjacent_inputs() {
    let target = layout_with(
        LayoutId::from_raw(0x0419_0419),
        0x22,
        KeyMapping::from_char(NON_BMP),
    );

    let source = us();
    let strokes = [Keystroke::recorded_in(&source, 0x22, false, Mods::NONE)];

    let mut bench = Bench::new();
    let outcome = inject::replace_in(&mut bench, &strokes, &target, 0)
        .expect("the packet is sized from the lengths it is built with");

    // One character was on the screen, so one `Backspace`; one character comes back, and it
    // takes two code units to say it.
    assert_eq!(outcome.erased, 1);
    assert_eq!(outcome.typed, 2);

    let replacement = &bench.sent()[0];

    // One backspace (2 events) and one character (2 code units × 2 edges).
    assert_eq!(replacement.len(), 2 + 4);
    assert!(replacement[2].is_unicode_edge(false));
    assert!(replacement[3].is_unicode_edge(true));
    assert!(replacement[4].is_unicode_edge(false));
    assert!(replacement[5].is_unicode_edge(true));
    assert_eq!(replacement[2].scan, HIGH_SURROGATE);
    assert_eq!(replacement[3].scan, HIGH_SURROGATE);
    assert_eq!(replacement[4].scan, LOW_SURROGATE, "the pair is not split");
    assert_eq!(replacement[5].scan, LOW_SURROGATE);

    // And the pair is one character for the erasure, not two: two backspaces would have eaten
    // the character before it.
    assert_eq!(inject::typed_chars(&strokes), 1);
}

// ---------------------------------------------------------------------------------------
// Point 13 — FR-40 step 3: the modifiers come off first
// ---------------------------------------------------------------------------------------

/// **FR-40 step 3.** Everything the user is holding is released **before** the first character
/// of the replacement is sent.
///
/// §4.5 of SPEC gives the reason: a `Shift` held while the hotkey is pressed turns the injected
/// `Backspace` into `Shift+Backspace` and the injected characters into a selection, so the user
/// who reached for the hotkey with a little finger on `Shift` gets text selected rather than
/// text replaced.
#[test]
fn the_held_modifiers_are_released_before_the_replacement_is_sent() {
    let held = Modifiers::LEFT_SHIFT
        .with(Modifiers::RIGHT_CTRL)
        .with(Modifiers::LEFT_WIN);

    let mut bench = Bench::holding(&[held, Modifiers::NONE]);

    inject::replace_in(&mut bench, &ghbdtn(), &russian(), 0).expect("the packet is sized");

    let packets = bench.sent();

    // Step 3, and it is the *first* thing that goes out.
    let release = &packets[0];
    assert_eq!(release.len(), 3);

    for event in release {
        assert_ne!(
            event.flags & KEYEVENTF_KEYUP.0,
            0,
            "FR-40 step 3 releases keys, it does not press them"
        );
        assert_eq!(event.vk, event.vk, "a virtual key, not a character");
        assert!(!event.is_unicode());
    }

    // The replacement is the second packet, so not one `Backspace` and not one character was
    // sent while anything was still held.
    let replacement = &packets[1];
    assert!(replacement[0].is_backspace(false));

    // Stated once more on the flat stream, because that is the form the requirement is in:
    // every release strictly precedes every replacement event.
    let stream = bench.stream();
    let last_release = 2;
    let first_replacement = 3;
    assert_ne!(stream[last_release].flags & KEYEVENTF_KEYUP.0, 0);
    assert!(stream[first_replacement].is_backspace(false));
}

/// Nothing held is not a reason to send an empty packet.
#[test]
fn holding_nothing_releases_nothing_and_restores_nothing() {
    let mut bench = Bench::new();

    let outcome = inject::replace_in(&mut bench, &ghbdtn(), &russian(), 0).expect("sized");

    assert_eq!(outcome.released, Modifiers::NONE);
    assert_eq!(outcome.release, Dispatched::default());

    // The replacement, and nothing else, was sent.
    assert_eq!(bench.sent().len(), 1);
}

// ---------------------------------------------------------------------------------------
// Point 14 — FR-40 step 6: not performed (task T-40-3, finding С12, decision 127.2)
// ---------------------------------------------------------------------------------------
//
// ⛔ Until task T-40-3 this block was `only_the_modifiers_held_at_the_moment_of_restoration_come_back`:
// a scripted bench answered «LeftShift and LeftAlt» at step 3 and «RightCtrl» at step 6, and the
// check read the second answer pressed back. The script was the only place that could answer
// differently: on the machine the asynchronous state step 6 asked had already followed step 3's own
// release, so the branch that restored the user's keys ran never — premise П2 of the stage, and the
// comment of the FR-42 check below said as much while calling it the behaviour. Step 6 was taken off
// the main path of both replacements; §10 of SPEC names what that costs the user.

/// ⭐ **A held modifier is not pressed again after the replacement — and that is the recorded
/// behaviour** (FR-40 step 6 «по возможности», §10 of SPEC, finding С12).
///
/// Two benches. The scripted one answers «Shift is held» to every question — the one state in which
/// a step 6 that asked again would press it again, and the check that was red on the base: two
/// questions, one press. The modelled keyboard is the machine as it really behaves: the user's
/// `Shift` comes off at step 3 and stays off until the user presses it again.
#[test]
fn a_held_modifier_is_not_pressed_again_after_the_replacement() {
    let mut bench = Bench::holding(&[Modifiers::LEFT_SHIFT, Modifiers::LEFT_SHIFT]);
    let outcome = press_ghbdtn(&mut bench);

    assert_eq!(
        outcome.released,
        Modifiers::LEFT_SHIFT,
        "step 3 still takes the user's Shift down"
    );

    assert_eq!(
        bench.asked, 1,
        "the modifiers are asked for once, at step 3"
    );

    let presses: Vec<Event> = bench
        .stream()
        .into_iter()
        .filter(|event| {
            MODIFIER_TABLE.iter().any(|(key, _)| key.0 == event.vk)
                && event.flags & KEYEVENTF_KEYUP.0 == 0
        })
        .collect();
    assert!(
        presses.is_empty(),
        "no modifier is pressed by the program after the replacement: {presses:?}"
    );
    assert!(
        matches!(bench.log.last(), Some(Step::Switch)),
        "the press ends at step 5: {:?}",
        bench.log
    );

    // The machine as it really behaves: the user's `Shift` comes off at step 3 and stays off.
    let mut bench = Bench::machine(Modifiers::LEFT_SHIFT);
    press_ghbdtn(&mut bench);
    assert_eq!(bench.keyboard(), Modifiers::NONE);
}

// ---------------------------------------------------------------------------------------
// Point 15 — FR-41: one call at delay zero
// ---------------------------------------------------------------------------------------

/// **FR-41.** With the pause of FR-44 at its default of zero, the whole array goes in
/// **exactly one** `SendInput` call — atomicity and the guarantee of order.
#[test]
fn a_zero_delay_sends_the_whole_array_in_exactly_one_call() {
    let text = utf16("привет");
    let mut packet = [INPUT::default(); inject::replacement_events(6, 6)];
    let len = inject::build_replacement(6, &text, &mut packet).expect("sized");

    let mut bench = Bench::new();
    let done = inject::dispatch_in(&mut bench, &packet[..len], 0);

    assert_eq!(done.calls, 1, "FR-41: one call, not one per event");
    assert_eq!(done.requested, 24);
    assert_eq!(done.accepted, 24);
    assert!(done.is_complete());

    // One call, carrying everything, in order, and no pause anywhere.
    assert_eq!(bench.log.len(), 1);
    assert_eq!(bench.sent()[0].len(), 24);
    assert!(!bench.log.iter().any(|step| matches!(step, Step::Pause(_))));

    // And through the whole of FR-40: two packets, one call each — step 3 and step 4. There was a
    // third, the restore of step 6, until task T-40-3.
    let mut bench = Bench::holding(&[Modifiers::LEFT_SHIFT, Modifiers::LEFT_SHIFT]);
    let outcome = inject::replace_in(&mut bench, &ghbdtn(), &russian(), 0).expect("sized");

    assert_eq!(outcome.replacement.calls, 1);
    assert_eq!(outcome.release.calls, 1);
    assert_eq!(bench.sent().len(), 2);
}

// ---------------------------------------------------------------------------------------
// Point 16 — FR-44: portions with a pause, order preserved
// ---------------------------------------------------------------------------------------

/// **FR-44.** A pause above zero sends the events in portions with the pause **between** them,
/// and the order and the content of the array are exactly what one call would have carried.
///
/// This is the half of the FR-41/FR-44 contradiction the user opts into: atomicity traded for
/// an application that drops events when they arrive in a batch.
#[test]
fn a_delay_above_zero_sends_portions_with_a_pause_and_keeps_the_order() {
    let text = utf16("да");
    let mut packet = [INPUT::default(); inject::replacement_events(2, 2)];
    let len = inject::build_replacement(2, &text, &mut packet).expect("sized");

    let whole = reduce(&packet[..len]);

    let mut bench = Bench::new();
    let done = inject::dispatch_in(&mut bench, &packet[..len], 7);

    // Eight events (2 backspaces down+up, 2 characters down+up), eight calls, and the same
    // eight events in the same order.
    assert_eq!(done.calls, 8);
    assert_eq!(done.requested, 8);
    assert_eq!(done.accepted, 8);
    assert_eq!(
        bench.stream(),
        whole,
        "FR-44 changes the timing, not the order"
    );

    // The pause goes *between*: seven of them for eight portions, never before the first and
    // never after the last.
    let expected: Vec<Step> = whole
        .iter()
        .enumerate()
        .flat_map(|(index, event)| {
            let pause = (index > 0).then_some(Step::Pause(7));
            pause.into_iter().chain([Step::Send(vec![*event])])
        })
        .collect();

    assert_eq!(bench.log, expected);
}

/// **FR-44 against FR-41.** A surrogate pair is never split across portions: two halves in two
/// calls are two undefined characters, not one character delivered slowly.
///
/// Since task T-10-4 the character is four structures rather than two — both halves pressed and
/// released — and all four have to stay in the one call. The trap this guards against is a
/// portioning rule that keys on the code unit alone: the event after the leading half's keydown
/// is that same half's keyup, so such a rule would group *those* two and let the trailing half
/// travel on its own, which is the very split FR-41 forbids.
#[test]
fn a_surrogate_pair_stays_in_one_portion_however_long_the_pause() {
    let mut packet = [INPUT::default(); inject::replacement_events(0, 3)];
    let len = inject::build_replacement(
        0,
        &[HIGH_SURROGATE, LOW_SURROGATE, u16::from(b'!')],
        &mut packet,
    )
    .expect("sized");

    let mut bench = Bench::new();
    let done = inject::dispatch_in(&mut bench, &packet[..len], 3);

    // Three portions: the whole character, then the two edges of the `!`.
    assert_eq!(done.calls, 3);

    let packets = bench.sent();

    assert_eq!(packets[0].len(), 4, "the character travels whole");
    assert_eq!(packets[0][0].scan, HIGH_SURROGATE);
    assert_eq!(packets[0][1].scan, HIGH_SURROGATE);
    assert_eq!(packets[0][2].scan, LOW_SURROGATE, "the pair is not split");
    assert_eq!(packets[0][3].scan, LOW_SURROGATE);
    assert!(packets[0][0].is_unicode_edge(false));
    assert!(packets[0][1].is_unicode_edge(true));
    assert!(packets[0][2].is_unicode_edge(false));
    assert!(packets[0][3].is_unicode_edge(true));

    assert_eq!(packets[1].len(), 1);
    assert_eq!(packets[1][0].scan, u16::from(b'!'));
    assert!(packets[1][0].is_unicode_edge(false));
    assert_eq!(packets[2].len(), 1);
    assert_eq!(packets[2][0].scan, u16::from(b'!'));
    assert!(packets[2][0].is_unicode_edge(true));
}

/// A slice that stops in the middle of a character is portioned to its end and no further.
///
/// Nothing in this module can produce such a slice — the builders always write whole characters
/// — and that is exactly why the guard is worth a test: the portioning walks the events it is
/// given, and an answer past the end would be a panic on the replacement path of a resident
/// program rather than a wrong character.
#[test]
fn a_slice_that_stops_inside_a_character_is_portioned_to_its_end_and_no_further() {
    let mut packet = [INPUT::default(); inject::replacement_events(0, 2)];
    let len =
        inject::build_replacement(0, &[HIGH_SURROGATE, LOW_SURROGATE], &mut packet).expect("sized");

    let mut bench = Bench::new();
    let done = inject::dispatch_in(&mut bench, &packet[..len - 1], 2);

    // Three events of the four: they go out in one portion, short but never overrunning.
    assert_eq!(done.calls, 1);
    assert_eq!(done.requested, 3);
    assert_eq!(bench.sent()[0].len(), 3);
}

// ---------------------------------------------------------------------------------------
// Point 17 — FR-45: the return value is checked
// ---------------------------------------------------------------------------------------

/// **FR-45.** A `SendInput` that reports fewer events than it was given is a discrepancy, and
/// the discrepancy is counted.
///
/// Both the count of calls and the number of events lost are asserted in one test on purpose:
/// the counters belong to the process, `cargo test` runs a binary's tests in parallel, and two
/// tests asserting on the same counter would be asserting on each other's timing. The other
/// tests that make a `SendInput` come up short are the press checks of task T-13-25, and
/// [`short_sends_are_mine`] is what keeps them out of each other's way.
#[test]
fn a_short_return_from_sendinput_reaches_the_counter_of_fr45() {
    let _short_sends = short_sends_are_mine();

    let text = utf16("нет");
    let mut packet = [INPUT::default(); inject::replacement_events(3, 3)];
    let len = inject::build_replacement(3, &text, &mut packet).expect("sized");

    let before = inject::send_mismatches();

    // A complete send changes nothing — the counter must not fire on the ordinary case.
    let mut bench = Bench::new();
    let done = inject::dispatch_in(&mut bench, &packet[..len], 0);
    assert!(done.is_complete());
    assert_eq!(inject::send_mismatches(), before);

    // The system took two events fewer than it was given: one call, two events lost.
    let mut bench = Bench::refusing(2);
    let done = inject::dispatch_in(&mut bench, &packet[..len], 0);

    // 3 backspaces down+up and 3 characters down+up — twelve events, of which ten were taken.
    assert_eq!(done.requested, 12);
    assert_eq!(done.accepted, 10);
    assert!(!done.is_complete(), "FR-45: the return value is examined");

    let after = inject::send_mismatches();
    assert_eq!(after.0, before.0 + 1, "one call came up short");
    assert_eq!(after.1, before.1 + 2, "two events were lost");
}

// ---------------------------------------------------------------------------------------
// Point 18 — FR-43: the replacement is formed and sent before the switch
// ---------------------------------------------------------------------------------------

/// **FR-43.** The replacement is complete — formed *and* sent — before the layout switch of
/// FR-40 step 5 is reached, and the switch is the last thing the press does.
///
/// The switch itself is task T-05-1 and does nothing yet; what T-04-1 owes is its **position**,
/// and a position is only checkable if it is observable, which is why it is a member of
/// `Environment` rather than a comment in the body.
#[test]
fn the_replacement_is_formed_and_sent_before_the_layout_switch_point() {
    let mut bench = Bench::holding(&[Modifiers::LEFT_SHIFT, Modifiers::LEFT_SHIFT]);

    let outcome = inject::replace_in(&mut bench, &ghbdtn(), &russian(), 0).expect("sized");

    let switch = bench
        .position(|step| matches!(step, Step::Switch))
        .expect("FR-40 step 5 is reached exactly once");

    // The log, in full, is the requirement: ask, release, replace, switch. Until task T-40-3 two
    // more entries followed — step 6 asking again and restoring — and step 6 is not performed now
    // (finding С12).
    assert!(matches!(bench.log[0], Step::Held(_)));
    assert!(matches!(bench.log[1], Step::Send(_)));
    assert!(matches!(bench.log[2], Step::Send(_)));
    assert_eq!(switch, 3);
    assert_eq!(bench.log.len(), 4);

    // Everything the replacement consists of went out before the switch was reached, and the
    // whole of it: `accepted` is the system's own count.
    assert_eq!(outcome.replacement.accepted, 24);
    assert!(outcome.replacement.is_complete());

    let sent_before_switch: usize = bench.log[..switch]
        .iter()
        .filter_map(|step| match step {
            Step::Send(events) => Some(events.len()),
            _ => None,
        })
        .sum();

    // The one released `Shift` of step 3, then the whole replacement.
    assert_eq!(sent_before_switch, 1 + 24);
}

// ---------------------------------------------------------------------------------------
// The far end of the handoff — `on_hotkey` on a thread with no buffer
// ---------------------------------------------------------------------------------------

/// A thread with no typing buffer is every thread of the program but the input one, and an
/// unsolicited `WM_APP_HOTKEY` from another process reaches all three windows (SEC-05).
/// Neither may make this program send anything.
#[test]
fn a_thread_without_a_buffer_sends_nothing_at_all() {
    assert!(!buffer::is_installed());
    assert!(inject::on_hotkey().is_none());
}

/// An empty buffer is nothing to replace, and nothing to replace is not a `SendInput` call.
#[test]
fn an_empty_buffer_is_nothing_to_replace() {
    buffer::install_recorder(Recorder::with_capacity(16));

    assert!(inject::on_hotkey().is_none());

    buffer::uninstall();
}

// ---------------------------------------------------------------------------------------
// Task T-13-25 — the press moves the counter of FR-32 only when the injection was taken
// ---------------------------------------------------------------------------------------
//
// The finding of the audit of 2026-08-24: `on_hotkey` branched on `outcome.is_some()` alone,
// and `replace_with` answers `Ok(Replaced)` even when `SendInput` accepted nothing — so a
// blocked injection (UIPI towards an elevated window from a build without `uiAccess`,
// `BlockInput`) left the screen unchanged while the position counter of FR-32 moved and the
// session was marked converted. Every press after that rendered the wrong step of the cycle.
//
// `inject::note_press` is the half of the press that decides, and it is reachable through the
// `Environment` seam — which is the only way to ask this question without letting a single
// event reach the machine, for the reason the head of this file gives.

/// A cycle of three layouts, so that "the counter moved" and "the counter did not" are two
/// different numbers rather than two ways of reading a zero.
const CYCLE_LEN: usize = 3;

/// The whole `backspace` packet for `ghbdtn` → `привет`: six characters taken off the screen and
/// six code units typed back, each of them an edge down and an edge up.
const WHOLE_PACKET: usize = inject::replacement_events(6, 6);

/// Installs a buffer on this thread and leaves the position counter of FR-32 at **1**.
///
/// Off zero on purpose: "the counter did not move" has to be a statement about the press and
/// not about an atomic that was zero anyway. Answers the pair every check below compares with.
fn a_buffer_one_step_along_the_cycle() -> (usize, bool) {
    buffer::install_recorder(Recorder::with_capacity(16));

    buffer::with(|recorder| {
        recorder.advance_cycle(CYCLE_LEN);
        (recorder.cycle_position(), recorder.in_conversion())
    })
    .expect("the buffer was installed on this thread one line ago")
}

/// The position counter of FR-32 and the conversion session of FR-10, as they stand now.
fn cycle_and_session() -> (usize, bool) {
    buffer::with(|recorder| (recorder.cycle_position(), recorder.in_conversion()))
        .expect("the buffer is installed on this thread")
}

/// One press of `ghbdtn` against `bench`, in the `backspace` mode of FR-41.
fn press_ghbdtn(bench: &mut Bench) -> Replaced {
    inject::replace_in(bench, &ghbdtn(), &russian(), 0)
        .expect("the packet is sized from the lengths it is built with")
}

/// **The finding itself.** A replacement `SendInput` refused outright leaves the position
/// counter of FR-32 and the conversion session of FR-10 exactly where it found them.
///
/// The bench takes none of the packet, which is what a blocked injection looks like from inside
/// this program: `replace_in` still answers `Ok`, and the screen still shows the text the user
/// typed. A counter that moved here would describe a screen that does not exist.
#[test]
fn an_injection_the_system_refused_moves_neither_the_counter_nor_the_session() {
    let _short_sends = short_sends_are_mine();

    let (before_cycle, before_session) = a_buffer_one_step_along_the_cycle();
    assert_eq!(
        (before_cycle, before_session),
        (1, false),
        "before the press"
    );

    // Nothing is held, so steps 3 and 6 build empty modifier packets and send nothing at all:
    // the one `SendInput` of this press is the replacement, and this bench takes none of it.
    let mut bench = Bench::refusing(WHOLE_PACKET);
    let outcome = press_ghbdtn(&mut bench);

    assert_eq!(bench.sent().len(), 1, "step 4 alone reached the system");
    assert_eq!(outcome.replacement.requested, WHOLE_PACKET);
    assert_eq!(outcome.replacement.accepted, 0, "the injection was blocked");
    assert!(!outcome.reached_the_screen());

    inject::note_press(Some(&outcome), CYCLE_LEN);

    let (after_cycle, after_session) = cycle_and_session();
    assert_eq!(
        after_cycle, 1,
        "FR-32: the screen did not change, so the position did not move"
    );
    assert!(
        !after_session,
        "FR-10: a session in which nothing was converted is not open"
    );
    assert_eq!((after_cycle, after_session), (before_cycle, before_session));

    // The other way in, unchanged by this task: a press that produced no `Replaced` at all — a
    // sizing failure — moves nothing either.
    inject::note_press(None, CYCLE_LEN);
    assert_eq!(cycle_and_session(), (1, false));

    buffer::uninstall();
}

/// **The ordinary press is untouched.** A packet the system took whole marks the session
/// converted and moves the position counter of FR-32 by one, exactly as before this task.
#[test]
fn a_replacement_the_system_took_whole_moves_the_counter_and_opens_the_session() {
    let (before_cycle, before_session) = a_buffer_one_step_along_the_cycle();
    assert_eq!(
        (before_cycle, before_session),
        (1, false),
        "before the press"
    );

    let mut bench = Bench::new();
    let outcome = press_ghbdtn(&mut bench);

    assert_eq!(outcome.replacement.requested, WHOLE_PACKET);
    assert_eq!(outcome.replacement.accepted, WHOLE_PACKET);
    assert!(outcome.reached_the_screen());

    inject::note_press(Some(&outcome), CYCLE_LEN);

    assert_eq!(
        cycle_and_session(),
        (2, true),
        "FR-32 and FR-10: one step further along the cycle, session open"
    );

    buffer::uninstall();
}

/// **Conservative on purpose.** A packet the system took only *in part* does not move the
/// counter either — and the discrepancy is still counted where FR-45 counts it.
///
/// Half a word replaced is the failure nobody notices: the screen and the counter part company
/// and stay parted for the rest of the session. A counter that did not move is the failure the
/// user repairs by pressing the hotkey again. The second assertion is the other half of the
/// requirement — the bookkeeping of FR-45 was to be left exactly as it was, and it is: one call
/// came up short by one event, and both counters say so.
#[test]
fn a_replacement_taken_in_part_moves_nothing_and_is_still_counted_by_fr45() {
    let _short_sends = short_sends_are_mine();

    let (before_cycle, before_session) = a_buffer_one_step_along_the_cycle();
    assert_eq!(
        (before_cycle, before_session),
        (1, false),
        "before the press"
    );

    let before_counters = inject::send_mismatches();

    let mut bench = Bench::refusing(1);
    let outcome = press_ghbdtn(&mut bench);

    assert_eq!(outcome.replacement.requested, WHOLE_PACKET);
    assert_eq!(outcome.replacement.accepted, WHOLE_PACKET - 1);
    assert!(
        !outcome.reached_the_screen(),
        "part of a packet is not the packet"
    );

    inject::note_press(Some(&outcome), CYCLE_LEN);

    assert_eq!(
        cycle_and_session(),
        (1, false),
        "FR-32 and FR-10: a half-replaced word moves neither"
    );

    let after_counters = inject::send_mismatches();
    assert_eq!(
        after_counters.0,
        before_counters.0 + 1,
        "FR-45: one call still came up short, and is still counted"
    );
    assert_eq!(
        after_counters.1,
        before_counters.1 + 1,
        "FR-45: and the one event it lost is still counted too"
    );

    buffer::uninstall();
}

/// **What `is_complete` counts, and what it does not.** Neither the pause of FR-44 nor a
/// surrogate pair can make a packet the system took whole look incomplete.
///
/// `Dispatched::requested` and `Dispatched::accepted` are `INPUT` **structures**, summed over
/// every call the dispatch made, so the split FR-44 introduces changes `calls` and nothing else.
/// A character outside the BMP is four structures that `portion_end` keeps inside one portion,
/// so the pair is not split across calls in the first place — and even the short last portion of
/// a packet that ended mid-character would still be counted on both sides of the comparison.
/// The check matters because the strength the audit confirmed must not turn into a refusal to
/// advance the cycle.
#[test]
fn neither_the_pause_of_fr44_nor_a_surrogate_pair_makes_a_taken_packet_incomplete() {
    let target = layout_with(
        LayoutId::from_raw(0x0419_0419),
        0x22,
        KeyMapping::from_char(NON_BMP),
    );

    let source = us();
    let strokes = [Keystroke::recorded_in(&source, 0x22, false, Mods::NONE)];

    let (before_cycle, before_session) = a_buffer_one_step_along_the_cycle();
    assert_eq!(
        (before_cycle, before_session),
        (1, false),
        "before the press"
    );

    // A pause above zero is the opt-in case of FR-44: the packet leaves in portions.
    let mut bench = Bench::new();
    let outcome = inject::replace_in(&mut bench, &strokes, &target, 4)
        .expect("the packet is sized from the lengths it is built with");

    assert_eq!(outcome.erased, 1, "one character on the screen");
    assert_eq!(outcome.typed, 2, "two code units — the surrogate pair");
    assert!(
        outcome.replacement.calls > 1,
        "FR-44 really did split the packet into portions"
    );
    assert_eq!(
        outcome.replacement.requested,
        inject::replacement_events(1, 2),
        "the portions add up to the whole packet, structure for structure"
    );
    assert!(
        outcome.reached_the_screen(),
        "`is_complete` counts structures the system took, not the calls that carried them"
    );

    inject::note_press(Some(&outcome), CYCLE_LEN);

    assert_eq!(
        cycle_and_session(),
        (2, true),
        "so the ordinary press of FR-44 advances the cycle exactly as FR-41's does"
    );

    buffer::uninstall();
}

// ---------------------------------------------------------------------------------------
// Task T-40-1 — finding Н18 of the audit of 2026-09-04: an empty replacement is not a replacement
// ---------------------------------------------------------------------------------------
//
// A ring of mute keys — the function row, the volume keys, all recorded by FR-10 like any other
// key — renders into an **empty** packet: nothing to erase, nothing to type. `is_complete` compares
// `accepted` with `requested`, and over zero events that comparison says "everything was taken".
// So the idle press sounded the tone of a replacement, switched the layout of the foreground
// window and moved the position counter of FR-32 — premise П3 of the stage measured all three on
// `9571ff5` (`scratchpad-E40\premises-probe.log`). Decision 127.4: variants 1 and 2 of the finding,
// both here; variant 3 (not recording the mute keys at all) is not this task.

/// The mute keys of the finding: `F5`, `F6` and the extended `E0 30`, which is `Volume Up`.
fn mute_keys() -> Vec<Keystroke> {
    let source = us();

    [(0x3F, false), (0x40, false), (0x30, true)]
        .iter()
        .map(|&(scan, extended)| Keystroke::recorded_in(&source, scan, extended, Mods::NONE))
        .collect()
}

/// **Variant 1, the predicate.** A replacement of zero events has not reached the screen, however
/// "complete" zero out of zero is.
///
/// `Dispatched::is_complete` is deliberately left as it is — it answers a question about a dispatch
/// and zero of zero *is* complete — and the one predicate the press decides by asks the other half.
#[test]
fn an_empty_replacement_has_not_reached_the_screen() {
    let empty = Replaced::default();

    assert_eq!(empty.replacement.requested, 0);
    assert!(
        empty.replacement.is_complete(),
        "is_complete is untouched: zero of zero is a complete dispatch"
    );
    assert!(
        !empty.reached_the_screen(),
        "Н18: but a replacement of nothing did not reach the screen"
    );

    // Control: the whole packet of `ghbdtn`, taken whole, did.
    let whole = Replaced {
        replacement: Dispatched {
            calls: 1,
            requested: WHOLE_PACKET,
            accepted: WHOLE_PACKET,
        },
        ..Replaced::default()
    };
    assert!(whole.reached_the_screen());
}

/// **Variant 2, the refusal.** A press of mute keys is refused before steps 3 to 6: no modifier is
/// asked for, released or restored, the layout is not switched, `on_hotkey` answers `None`, the
/// counter of FR-32 stays put and the tone is the idle click — without a line of `app.rs` changed.
#[test]
fn a_press_of_mute_keys_is_refused_before_steps_three_to_six() {
    let mute = mute_keys();
    assert_eq!(
        inject::typed_chars(&mute),
        0,
        "the premise: these keys put nothing on the screen"
    );

    let (before_cycle, before_session) = a_buffer_one_step_along_the_cycle();

    // The user is holding `Shift`, so a step 3 that ran would show up in the log as a question and
    // a release.
    let mut bench = Bench::holding(&[Modifiers::LEFT_SHIFT, Modifiers::LEFT_SHIFT]);
    let result = inject::replace_in(&mut bench, &mute, &russian(), 0);

    assert_eq!(
        result,
        Err(InjectError::EmptyPacket),
        "Н18: an empty packet is refused, not run"
    );
    assert!(
        !bench.log.iter().any(|step| matches!(step, Step::Switch)),
        "FR-40 step 5: the layout is not switched by an idle press"
    );
    assert!(
        bench.log.is_empty(),
        "steps 3 and 6 do not run either: nothing asked, nothing sent — {:?}",
        bench.log
    );

    // What `on_hotkey` does with the answer, line for line: `.ok()`, then `note_press`.
    let outcome = result.ok();
    inject::note_press(outcome.as_ref(), CYCLE_LEN);
    assert_eq!(
        cycle_and_session(),
        (before_cycle, before_session),
        "FR-32 and FR-10: an idle press moves neither the counter nor the session"
    );

    // And the tone, as `app::window_proc` decides it: `press_outcome(buffered, refuses,
    // on_hotkey().is_some())`. The buffer is here and nothing is refused.
    assert_eq!(
        lang_switcher::app::press_outcome(true, false, outcome.is_some()),
        Some(lang_switcher::app::Press::Idle),
        "FR-100: the idle click, not the tone of a replacement"
    );

    // Control — a press with text does both: the layout is switched and the counter moves.
    let mut bench = Bench::new();
    let replaced = press_ghbdtn(&mut bench);
    assert!(bench.log.iter().any(|step| matches!(step, Step::Switch)));
    inject::note_press(Some(&replaced), CYCLE_LEN);
    assert_eq!(cycle_and_session(), (before_cycle + 1, true));
    assert_eq!(
        lang_switcher::app::press_outcome(true, false, true),
        Some(lang_switcher::app::Press::Replaced)
    );

    buffer::uninstall();
}

// ---------------------------------------------------------------------------------------
// Task T-40-2 — finding Н12 of the audit of 2026-09-04: step 5 asks the same question
// ---------------------------------------------------------------------------------------

/// **FR-40 step 5 is subject to FR-45** — decision 127.3. A replacement the system did not take
/// whole leaves the layout of the foreground window where it was.
///
/// A blocked injection (another program's `BlockInput`, a window of higher integrity, somebody
/// else's injection in progress) is taken as zero events: the counter of FR-32 saw it since task
/// T-13-25, and step 5 asked nothing — the text on the screen stayed as typed and the layout moved
/// under it, so the next word came out in the other language. Three benches, one question each:
/// nothing taken, one event short, everything taken.
#[test]
fn step_five_switches_the_layout_only_after_a_replacement_taken_whole() {
    let _short_sends = short_sends_are_mine();

    for (refuse, label) in [
        (WHOLE_PACKET, "the system took none of the packet"),
        (1, "the system took all but one event"),
    ] {
        let mut bench = Bench::refusing(refuse);
        let outcome = press_ghbdtn(&mut bench);

        assert!(
            !outcome.reached_the_screen(),
            "the premise: {label}, so the replacement did not reach the screen"
        );
        assert!(
            !bench.log.iter().any(|step| matches!(step, Step::Switch)),
            "Н12: {label}, and step 5 must not switch the layout — {:?}",
            bench.log
        );
    }

    // Control: the whole packet taken, and step 5 is where FR-43 puts it — after the replacement.
    let mut bench = Bench::refusing(0);
    let outcome = press_ghbdtn(&mut bench);

    assert!(outcome.reached_the_screen());
    let switch = bench
        .position(|step| matches!(step, Step::Switch))
        .expect("FR-40 step 5 is reached when the replacement is taken whole");
    let replacement = bench
        .position(|step| matches!(step, Step::Send(events) if events.len() == WHOLE_PACKET))
        .expect("the replacement was sent");
    assert!(
        replacement < switch,
        "FR-43: the replacement, then the switch"
    );
}

/// **The risk the task names.** Something erased and nothing typed is **not** an empty packet: the
/// backspaces are events, and the press that brings a run back to a layout in which its keys
/// produce nothing is a real replacement of what the previous press injected.
#[test]
fn erasing_without_typing_is_not_an_empty_packet() {
    // A key the origin layout has no character for, which the previous press rendered into `п`.
    let origin = layout_with(LayoutId::from_raw(0x0409_0409), 0x22, KeyMapping::EMPTY);
    let strokes = [Keystroke::recorded_in(&origin, 0x22, false, Mods::NONE)];

    let mut bench = Bench::new();
    let outcome = inject::replace_in_with(
        &mut bench,
        &strokes,
        &origin,
        inject::OnScreen::as_injected(&strokes, &russian()),
        0,
        ReplacementMethod::Backspace,
    )
    .expect("one backspace is a packet");

    assert_eq!(outcome.erased, 1, "the previous press put one character up");
    assert_eq!(outcome.typed, 0, "and this one types nothing back");
    assert_eq!(
        outcome.replacement.requested,
        inject::replacement_events(1, 0)
    );
    assert!(outcome.reached_the_screen());
    assert!(bench.log.iter().any(|step| matches!(step, Step::Switch)));
}

/// The pause of FR-44 defaults to the zero of section 7 and survives a round trip.
#[test]
fn the_pause_of_fr44_defaults_to_zero_and_can_be_published() {
    assert_eq!(inject::inter_event_delay_ms(), 0);

    inject::set_inter_event_delay_ms(12);
    assert_eq!(inject::inter_event_delay_ms(), 12);

    // Put back, because this is process-wide state and the tests of this binary run in
    // parallel: a value left behind would be another test's environment.
    inject::set_inter_event_delay_ms(0);
}

// =========================================================================================
// Task T-04-2 — FR-42, the compatibility mode through a selection
// =========================================================================================

/// The compatibility packet for `ghbdtn` → `привет`, and the log it produced.
///
/// Six characters: one `Shift` down, six `Left` down + up, one `Shift` up, six characters.
fn selection_run(bench: &mut Bench) -> lang_switcher::inject::Replaced {
    inject::replace_in_with(
        bench,
        &ghbdtn(),
        &russian(),
        inject::OnScreen::as_typed(&ghbdtn()),
        0,
        ReplacementMethod::Selection,
    )
    .expect("the packet is sized from the lengths it is built with")
}

// ---------------------------------------------------------------------------------------
// Point 9 — FR-42: `N` × `Shift+Left`, then the insertion
// ---------------------------------------------------------------------------------------

/// **FR-42.** The packet is `Shift` down, `N` × (`Left` down + up), `Shift` up, and then the
/// insertion — and it contains no `Backspace` and no `Delete` at all.
///
/// The last part is the requirement's point: FR-42 exists because in an application with
/// autocompletion one `Backspace` may delete a whole substituted token instead of one character
/// (§10, constraint 3), so a compatibility mode that still erased anything would mitigate
/// nothing. The selection is replaced by the insertion itself — "выделение заменяется одним
/// событием" — and the first character event is that one event.
#[test]
fn the_compatibility_packet_is_n_shift_left_then_the_insertion() {
    let text = utf16("привет");
    let mut out = [INPUT::default(); inject::selection_events(6, 6)];

    let len = inject::build_selection(6, &text, &mut out).expect("the array is exactly sized");

    // One `Shift` down, twelve arrow events, one `Shift` up, six characters down and up.
    assert_eq!(len, 1 + 12 + 1 + 12);

    let events = reduce(&out[..len]);

    // The selection is made first, under one `Shift` of ours.
    assert!(events[0].is_shift(false), "FR-42: our own Shift goes down");
    assert_eq!(events[0].scan, 0);

    for (index, event) in events[1..13].iter().enumerate() {
        assert!(
            event.is_left(index % 2 == 1),
            "FR-42: event {} must be the Left arrow {}",
            index + 1,
            if index % 2 == 1 { "up" } else { "down" }
        );
        assert_eq!(event.scan, 0);
    }

    assert!(
        events[13].is_shift(true),
        "FR-42: our own Shift comes up, and before the insertion"
    );

    // Then the insertion, a down and an up per code unit — the same run FR-41 ends with, and
    // for the same reason (task T-10-4): this mode inserts through the very same character
    // events, so it had the very same defect in Qt and is fixed by the very same form.
    let characters = &events[14..];

    assert_eq!(characters.len(), text.len() * 2);

    for (index, &unit) in text.iter().enumerate() {
        let down = characters[index * 2];
        let up = characters[index * 2 + 1];

        assert!(
            down.is_unicode_edge(false),
            "FR-42: character {index} goes down first"
        );
        assert!(
            up.is_unicode_edge(true),
            "T-10-4: character {index} is released before the next one is pressed"
        );
        assert_eq!(down.scan, unit, "FR-42: wScan is the character");
        assert_eq!(up.scan, unit, "the release names the same code unit");
    }

    // Nothing is erased anywhere in this mode.
    assert!(
        !events
            .iter()
            .any(|e| e.vk == VK_BACK.0 || e.vk == VK_DELETE.0),
        "FR-42: the selection is replaced, not deleted"
    );

    // Exactly two `Shift` events for six selected characters — one keystroke held, not six.
    assert_eq!(events.iter().filter(|e| e.is_shift(false)).count(), 1);
    assert_eq!(events.iter().filter(|e| e.is_shift(true)).count(), 1);
}

/// Nothing typed is nothing to select, and a `Shift+Left` sent then would select somebody else's
/// character and the insertion would replace it.
#[test]
fn an_empty_run_selects_nothing_and_presses_no_shift_at_all() {
    let text = utf16("да");
    let mut out = [INPUT::default(); inject::selection_events(0, 2)];

    let len = inject::build_selection(0, &text, &mut out).expect("the array is exactly sized");

    // Two code units, a down and an up each, and not one arrow or `Shift` among them.
    assert_eq!(len, 4);
    assert_eq!(inject::selection_events(0, 2), 4);

    let events = reduce(&out[..len]);

    for (index, &unit) in text.iter().enumerate() {
        assert!(events[index * 2].is_unicode_edge(false));
        assert!(events[index * 2 + 1].is_unicode_edge(true));
        assert_eq!(events[index * 2].scan, unit);
        assert_eq!(events[index * 2 + 1].scan, unit);
    }
}

/// A packet that does not fit is refused whole, in this mode as in the other.
#[test]
fn a_compatibility_packet_that_does_not_fit_is_refused_and_nothing_is_written() {
    let mut out = [INPUT::default(); 5];

    // Two `Shift` events, two arrows down and up, two characters down and up.
    assert_eq!(
        inject::build_selection(2, &utf16("ab"), &mut out),
        Err(InjectError::OutputTooSmall { needed: 10 })
    );

    for slot in &out {
        assert!(
            inject::keyboard(slot).is_none(),
            "a refused packet writes nothing at all"
        );
    }
}

// ---------------------------------------------------------------------------------------
// Point 10 — FR-41, FR-42: `N` counts characters, not keystrokes
// ---------------------------------------------------------------------------------------

/// **FR-42.** `N` is the same `N` as in FR-41 — characters on the screen, not keys pressed — so
/// a ligature is selected whole by two `Shift+Left` and not half of it by one.
#[test]
fn n_counts_characters_in_the_compatibility_mode_so_a_ligature_is_selected_whole() {
    let ligature = KeyMapping::from_to_unicode(2, &utf16("ij"));
    assert!(ligature.is_ligature());

    let source = layout_with(LayoutId::from_raw(0x0413_0413), 0x16, ligature);
    let strokes = [Keystroke::recorded_in(&source, 0x16, false, Mods::NONE)];

    // One stroke, two characters — and it is the two that decide.
    assert_eq!(strokes.len(), 1);
    assert_eq!(inject::typed_chars(&strokes), 2);

    let mut bench = Bench::new();
    let outcome = inject::replace_in_with(
        &mut bench,
        &strokes,
        &russian(),
        inject::OnScreen::as_typed(&strokes),
        0,
        ReplacementMethod::Selection,
    )
    .expect("the packet is sized from the lengths it is built with");

    assert_eq!(outcome.erased, 2, "FR-42: two characters, two Shift+Left");

    let packet = &bench.sent()[0];

    // Two presses of the arrow, that is two down and two up — for one keystroke.
    assert_eq!(packet.iter().filter(|e| e.is_left(false)).count(), 2);
    assert_eq!(packet.iter().filter(|e| e.is_left(true)).count(), 2);

    // And still one `Shift`, held across both.
    assert_eq!(packet.iter().filter(|e| e.is_shift(false)).count(), 1);
    assert_eq!(packet.iter().filter(|e| e.is_shift(true)).count(), 1);
}

/// A key that put nothing on the screen selects nothing, exactly as it erases nothing.
///
/// ⚠ **Task T-40-1 moved the answer, not the claim.** No selection means no `Shift` and no arrow,
/// and the FR-23 pass-through of the stroke's own (absent) characters means nothing is inserted
/// either — so the packet is empty. Until finding Н18 that empty packet was answered `Ok` and steps
/// 3 to 6 ran around it; it is now refused whole as [`InjectError::EmptyPacket`] before any of them,
/// in this mode as in the `backspace` one. What this check always said — nothing is sent at all —
/// holds more strictly now: nothing is even asked.
#[test]
fn a_stroke_that_produced_no_character_selects_nothing() {
    let nothing = Keystroke::new(
        LayoutId::from_raw(0x0409_0409),
        0x01,
        false,
        Mods::NONE,
        KeyMapping::EMPTY,
    );

    let mut bench = Bench::new();
    let result = inject::replace_in_with(
        &mut bench,
        &nothing_but(&nothing),
        &russian(),
        inject::OnScreen::as_typed(&nothing_but(&nothing)),
        0,
        ReplacementMethod::Selection,
    );

    assert_eq!(result, Err(InjectError::EmptyPacket));
    assert!(bench.sent().iter().flatten().next().is_none());
    assert!(
        bench.log.is_empty(),
        "not even the modifiers were asked for"
    );
}

/// One stroke as a slice — a name for the `[stroke]` above, so the assertion above reads.
fn nothing_but(stroke: &Keystroke) -> Vec<Keystroke> {
    vec![*stroke]
}

// ---------------------------------------------------------------------------------------
// Points 11 and 12 — FR-40 steps 3 and 6 against the `Shift` of FR-42
// ---------------------------------------------------------------------------------------

/// **FR-40 steps 3 and 6, against FR-42. The trap of this task.**
///
/// Two `Shift`s meet on this path: the one the *user* may be holding when the hotkey is pressed,
/// and the one the compatibility mode presses **itself** to make the selection. The order is
/// forced in both directions:
///
/// * the user's `Shift` is released by step 3 **before** the selection, or the arrows would be
///   indistinguishable from ours and the state would be nobody's;
/// * ours is released **before the insertion**, or the characters would extend a selection
///   instead of replacing it.
///
/// The user here is holding the very key the selection is about to press, which is the case the
/// two could be confused in at all.
#[test]
fn the_users_shift_is_released_before_the_selection_and_ours_before_the_insertion() {
    let mut bench = Bench::machine(Modifiers::LEFT_SHIFT);
    let outcome = selection_run(&mut bench);

    assert_eq!(
        outcome.released,
        Modifiers::LEFT_SHIFT,
        "FR-40 step 3 found the user's Shift"
    );

    let stream = bench.stream();

    // Step 3 goes out first and it is a release.
    assert!(
        stream[0].is_shift(true),
        "FR-40 step 3: the user's Shift comes off before anything else"
    );

    let our_shift_down = stream
        .iter()
        .position(|e| e.is_shift(false))
        .expect("FR-42 presses a Shift of its own");
    let our_shift_up = stream
        .iter()
        .skip(our_shift_down)
        .position(|e| e.is_shift(true))
        .map(|index| index + our_shift_down)
        .expect("FR-42 releases the Shift it pressed");
    let first_arrow = stream
        .iter()
        .position(|e| e.is_left(false))
        .expect("FR-42 selects with the Left arrow");
    let last_arrow = stream
        .iter()
        .rposition(|e| e.is_left(true))
        .expect("FR-42 selects with the Left arrow");
    let first_character = stream
        .iter()
        .position(|e| e.is_unicode())
        .expect("FR-42 inserts the conversion");

    assert!(
        0 < our_shift_down,
        "the user's Shift is off before ours goes on"
    );
    assert!(
        our_shift_down < first_arrow,
        "the selection is made with our own Shift held"
    );
    assert!(
        last_arrow < our_shift_up,
        "the whole selection, then the release"
    );
    assert!(
        our_shift_up < first_character,
        "FR-42: ours is off before a single character is inserted"
    );

    // Three `Shift` events in the entire run and no more: the user's release, ours down, ours
    // up. A fourth would mean somebody pressed a `Shift` nobody accounted for.
    assert_eq!(stream.iter().filter(|e| e.is_shift(false)).count(), 1);
    assert_eq!(stream.iter().filter(|e| e.is_shift(true)).count(), 2);
}

/// **The hygiene of our own events, against FR-42.** The `Shift` the selection pressed itself goes
/// down and up inside the packet and is never left down.
///
/// Until task T-40-3 this check was named after FR-40 step 6 — «step six does not restore the
/// Shift the selection pressed itself» — because the restore learnt what to press from the
/// desktop's asynchronous key state, that state follows injected events too, and a `Shift` left
/// down by the packet would have been reported as the user's and pressed a second time. Step 6 is
/// not performed now (finding С12, decision 127.2); what the check guards is what always mattered:
/// a packet of ours leaves the keyboard as it found it.
#[test]
fn the_shift_the_selection_pressed_itself_is_never_left_down() {
    // The user is holding nothing at all, so every `Shift` in this run is the packet's own.
    let mut bench = Bench::machine(Modifiers::NONE);
    let outcome = selection_run(&mut bench);

    assert_eq!(outcome.released, Modifiers::NONE, "nothing was held");

    // The keyboard is left exactly as it was found.
    assert_eq!(bench.keyboard(), Modifiers::NONE);

    // Two `Shift` events, one down and one up, and both of them the packet's own.
    assert_eq!(
        bench.stream().iter().filter(|e| e.is_shift(false)).count(),
        1
    );
    assert_eq!(
        bench.stream().iter().filter(|e| e.is_shift(true)).count(),
        1
    );

    // The same with the user holding one. Step 3 takes the user's `Shift` down, and it does not
    // come back: FR-40 step 6 was found unperformable — §10 of SPEC, finding С12, decision 127.2.
    // The asynchronous state a restore could ask reads «up» once step 3's own release has gone
    // out, however firmly the key is held, so the user presses `Shift` again after the
    // replacement. That is the recorded behaviour of both modes, not an accident of this bench.
    let mut bench = Bench::machine(Modifiers::LEFT_SHIFT);
    let outcome = selection_run(&mut bench);

    assert_eq!(outcome.released, Modifiers::LEFT_SHIFT);
    assert_eq!(bench.keyboard(), Modifiers::NONE, "no Shift is left down");

    // And the check is not vacuous: a packet that *did* leave its own `Shift` down would be
    // seen by this bench, which is the whole reason it exists.
    let mut leaky = Bench::machine(Modifiers::NONE);
    let mut down = [INPUT::default(); 1];
    let len = inject::build_restore(Modifiers::LEFT_SHIFT, &mut down).expect("one key fits");
    inject::dispatch_in(&mut leaky, &down[..len], 0);

    assert_eq!(leaky.held(), Modifiers::LEFT_SHIFT);
}

// ---------------------------------------------------------------------------------------
// Point 13 — FR-03: the signature is on every `INPUT` of this mode too
// ---------------------------------------------------------------------------------------

/// **FR-03.** Every structure the compatibility mode sends carries [`INJECTED_SIGNATURE`] —
/// the `Shift` and the arrows of the selection as much as the characters of the insertion.
///
/// A `Shift+Left` without the signature would come back through the hook as the user's own
/// navigation, and module `buffer` would take it for the editing key it is and flush the buffer
/// the replacement is being made from.
#[test]
fn every_input_of_the_compatibility_mode_carries_the_injected_signature_of_fr03() {
    let mut bench = Bench::holding(&[
        Modifiers::RIGHT_SHIFT.with(Modifiers::LEFT_WIN),
        Modifiers::LEFT_CTRL,
    ]);

    let outcome = selection_run(&mut bench);

    // Two packets really did go out — a test that found none would pass the loop vacuously. There
    // were three, with the restore of FR-40 step 6, until task T-40-3.
    assert_eq!(bench.sent().len(), 2);
    assert_eq!(outcome.erased, 6);
    assert_eq!(outcome.typed, 6);

    let stream = bench.stream();

    // 2 released + (Shift + 12 arrows + Shift + 6 characters down and up).
    assert_eq!(stream.len(), 2 + (1 + 12 + 1 + 12));

    for event in stream {
        assert_eq!(
            event.extra, INJECTED_SIGNATURE,
            "FR-03: every INPUT carries the signature, this one did not: {event:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------
// Point 14 — FR-41: one call at delay zero, in this mode as well
// ---------------------------------------------------------------------------------------

/// **FR-41.** The compatibility packet goes in **exactly one** `SendInput` call at the default
/// pause of section 7 — the selection and the insertion are one atomic, ordered array.
#[test]
fn a_zero_delay_sends_the_compatibility_packet_in_exactly_one_call() {
    let text = utf16("привет");
    let mut packet = [INPUT::default(); inject::selection_events(6, 6)];
    let len = inject::build_selection(6, &text, &mut packet).expect("sized");

    let mut bench = Bench::new();
    let done = inject::dispatch_in(&mut bench, &packet[..len], 0);

    assert_eq!(done.calls, 1, "FR-41: one call, not one per event");
    assert_eq!(done.requested, 26);
    assert_eq!(done.accepted, 26);
    assert!(done.is_complete());

    assert_eq!(bench.log.len(), 1);
    assert_eq!(bench.sent()[0].len(), 26);
    assert!(!bench.log.iter().any(|step| matches!(step, Step::Pause(_))));

    // And through the whole of FR-40 in this mode: two packets, one call each — step 3 and step 4
    // (the restore of step 6 was a third, until task T-40-3).
    let mut bench = Bench::holding(&[Modifiers::LEFT_ALT, Modifiers::LEFT_ALT]);
    let outcome = selection_run(&mut bench);

    assert_eq!(outcome.release.calls, 1);
    assert_eq!(outcome.replacement.calls, 1);
    assert_eq!(bench.sent().len(), 2);
}

// ---------------------------------------------------------------------------------------
// Point 15 — FR-44: portions with a pause, and the selection is not torn
// ---------------------------------------------------------------------------------------

/// **FR-44 in the compatibility mode.** A pause above zero sends the packet in portions with the
/// pause between them; the order and the content are exactly what one call would have carried,
/// and the selection is not broken in the middle.
///
/// "Not broken" is a statement about the `Shift`: it goes down in the first portion and comes up
/// only after the last arrow, because a portion boundary is a pause and not a release. If it
/// were released between arrows, every arrow after the first would move the caret instead of
/// extending the selection and the insertion would land in the middle of the user's word.
#[test]
fn a_delay_above_zero_portions_the_compatibility_packet_without_tearing_the_selection() {
    let text = utf16("да");
    let mut packet = [INPUT::default(); inject::selection_events(2, 2)];
    let len = inject::build_selection(2, &text, &mut packet).expect("sized");

    let whole = reduce(&packet[..len]);
    assert_eq!(whole.len(), 1 + 4 + 1 + 4);

    let mut bench = Bench::new();
    let done = inject::dispatch_in(&mut bench, &packet[..len], 5);

    assert_eq!(done.calls, 10);
    assert_eq!(done.requested, 10);
    assert_eq!(done.accepted, 10);
    assert_eq!(
        bench.stream(),
        whole,
        "FR-44 changes the timing, not the order"
    );

    // The pause goes *between*: nine of them for ten portions. One event per portion, because
    // there is no character outside the BMP in "да" to hold four events together.
    let expected: Vec<Step> = whole
        .iter()
        .enumerate()
        .flat_map(|(index, event)| {
            let pause = (index > 0).then_some(Step::Pause(5));
            pause.into_iter().chain([Step::Send(vec![*event])])
        })
        .collect();

    assert_eq!(bench.log, expected);

    // The selection survives the portioning: one `Shift` down at the front, one up after the
    // last arrow and before the first character, and nothing in between.
    let stream = bench.stream();
    assert!(stream[0].is_shift(false));
    assert!(stream[4].is_left(true), "the last arrow of the selection");
    assert!(stream[5].is_shift(true));
    assert!(
        stream[6].is_unicode_edge(false),
        "the insertion begins with the first character going down"
    );
    assert_eq!(stream.iter().filter(|e| e.is_shift(false)).count(), 1);
    assert_eq!(stream.iter().filter(|e| e.is_shift(true)).count(), 1);
}

// ---------------------------------------------------------------------------------------
// Point 16 — FR-41: surrogate pairs in the compatibility mode
// ---------------------------------------------------------------------------------------

/// **FR-41 in the compatibility mode.** A character outside the BMP is inserted as its two code
/// units, adjacent and in order — four `INPUT` structures since task T-10-4 — and selected by
/// **one** `Shift+Left`: it is one character on the screen however many code units it takes to
/// say.
#[test]
fn a_character_outside_the_bmp_leaves_the_compatibility_mode_as_two_adjacent_inputs() {
    let target = layout_with(
        LayoutId::from_raw(0x0419_0419),
        0x22,
        KeyMapping::from_char(NON_BMP),
    );

    let source = us();
    let strokes = [Keystroke::recorded_in(&source, 0x22, false, Mods::NONE)];

    let mut bench = Bench::new();
    let outcome = inject::replace_in_with(
        &mut bench,
        &strokes,
        &target,
        inject::OnScreen::as_typed(&strokes),
        0,
        ReplacementMethod::Selection,
    )
    .expect("the packet is sized from the lengths it is built with");

    assert_eq!(outcome.erased, 1);
    assert_eq!(outcome.typed, 2);

    let packet = &bench.sent()[0];

    // Shift, one arrow down and up, Shift, and both halves of the character pressed and
    // released.
    assert_eq!(packet.len(), 1 + 2 + 1 + 4);
    assert_eq!(packet.iter().filter(|e| e.is_left(false)).count(), 1);
    assert!(packet[4].is_unicode_edge(false));
    assert!(packet[5].is_unicode_edge(true));
    assert!(packet[6].is_unicode_edge(false));
    assert!(packet[7].is_unicode_edge(true));
    assert_eq!(packet[4].scan, HIGH_SURROGATE);
    assert_eq!(packet[5].scan, HIGH_SURROGATE);
    assert_eq!(packet[6].scan, LOW_SURROGATE, "the pair is not split");
    assert_eq!(packet[7].scan, LOW_SURROGATE);

    // And it stays unsplit under FR-44 as well: `dispatch_in` recognises the character from the
    // events themselves, so the rule is the same packet by packet and mode by mode.
    let mut bench = Bench::new();
    let mut whole = [INPUT::default(); inject::selection_events(1, 2)];
    let len =
        inject::build_selection(1, &[HIGH_SURROGATE, LOW_SURROGATE], &mut whole).expect("sized");
    inject::dispatch_in(&mut bench, &whole[..len], 4);

    let last = bench
        .sent()
        .pop()
        .expect("the insertion is the last portion");
    assert_eq!(last.len(), 4, "all four events of the character, one call");
    assert_eq!(last[0].scan, HIGH_SURROGATE);
    assert_eq!(last[1].scan, HIGH_SURROGATE);
    assert_eq!(last[2].scan, LOW_SURROGATE);
    assert_eq!(last[3].scan, LOW_SURROGATE);
}

// ---------------------------------------------------------------------------------------
// Points 17 and 18 — FR-42, section 7: the default mode, and the mode of task T-04-1
// ---------------------------------------------------------------------------------------

/// **FR-42, section 7.** The default is `backspace`, in the schema, in `settings` and in
/// `inject`, and choosing it explicitly is the same thing as not choosing at all.
///
/// The journey of a value from a real `config.toml` into the atomic is
/// `inject::tests::the_replacement_section_of_the_configuration_reaches_this_module`, a unit test
/// of the library: both published values are process-wide state, this binary already has a test
/// that publishes a pause and puts it back, and a second writer here would be asserting on that
/// test's timing. Nothing in this file writes either atomic outside the `#[ignore]`d checks.
#[test]
fn the_default_of_section_7_is_auto_and_replace_in_still_runs_the_backspace_packet() {
    // FR-42а moved the default of section 7 from `backspace` to `auto` — in the schema, in
    // the derived default and in the starting value of the published atomic, all three.
    // `backspace` remains as the manual override, and `replace_in` — the seam task T-04-1
    // left — still runs exactly the FR-41 packet, which the rest of this test pins down.
    assert_eq!(
        settings::Replacement::default().method,
        ReplacementMethod::Auto
    );
    assert_eq!(
        settings::Config::default().replacement.method,
        ReplacementMethod::Auto
    );
    assert_eq!(
        settings::Config::default().replacement.inter_event_delay_ms,
        0
    );
    assert_eq!(inject::replacement_method(), ReplacementMethod::Auto);

    // **Point 18.** The mode of task T-04-1 is untouched: the same strokes through `replace_in`,
    // which knows no mode, and through `replace_in_with` in the default one, produce the same
    // events in the same order — down to the log of the environment.
    let mut plain = Bench::machine(Modifiers::RIGHT_CTRL);
    let plain_outcome = inject::replace_in(&mut plain, &ghbdtn(), &russian(), 0).expect("sized");

    let mut chosen = Bench::machine(Modifiers::RIGHT_CTRL);
    let chosen_outcome = inject::replace_in_with(
        &mut chosen,
        &ghbdtn(),
        &russian(),
        inject::OnScreen::as_typed(&ghbdtn()),
        0,
        ReplacementMethod::Backspace,
    )
    .expect("sized");

    assert_eq!(plain.log, chosen.log);
    assert_eq!(plain_outcome, chosen_outcome);

    // And it is still the FR-41 packet: backspaces, no arrows, no Shift of its own.
    let stream = plain.stream();
    assert_eq!(stream.iter().filter(|e| e.is_backspace(false)).count(), 6);
    assert!(!stream.iter().any(|e| e.is_left(false)));
    assert!(!stream.iter().any(|e| e.is_shift(false)));

    // The two packets differ, which is what makes the choice a choice.
    let mut selection = Bench::machine(Modifiers::RIGHT_CTRL);
    selection_run(&mut selection);
    assert_ne!(plain.log, selection.log);
}

// ---------------------------------------------------------------------------------------
// FR-42а — the resolver of `auto`. Task T-10-8.
//
// The rule is a pure function of a window class name (`inject::resolve_auto`), so it is
// driven here with names of this file's choosing — the fake source the task asks for — and
// the Win32 half is exercised once, live, against a real window of this file's own
// registered class (`resolver_live` below). No foreground is needed for either: the pure
// half asks no window anything, and the live half asks a message-only window by handle.
// ---------------------------------------------------------------------------------------

/// **The canon of FR-42а as stage Э96 moved it** (TZ Э96 §0 п. 9) — it read
/// `both_console_classes_resolve_auto_to_backspace` until then.
///
/// Both console hosts still erase with `Backspace` and are still the closed list of T-10-7; what
/// moved is the packet of the classic console: under `auto` a window of `ConsoleWindowClass` gets
/// the keystroke path (decision 160.8 — the classic console with Windows PowerShell 5.1 does not
/// take `KEYEVENTF_UNICODE`, the word disappeared), Windows Terminal keeps the `Backspace` path.
#[test]
fn the_classic_console_resolves_auto_to_keystrokes_and_the_terminal_to_backspace() {
    // The closed list itself, exactly as the module publishes it — both entries, and the
    // measurement of T-10-7 behind them: consoles are where `selection` was measured to
    // break (COOKED input does not select on Shift+Left) and `backspace` to hold.
    assert_eq!(
        inject::CONSOLE_WINDOW_CLASSES,
        ["ConsoleWindowClass", "CASCADIA_HOSTING_WINDOW_CLASS"]
    );
    assert_eq!(inject::CLASSIC_CONSOLE_CLASS, CLASSIC_CONSOLE);

    assert_eq!(
        inject::resolve_auto(Some(CLASSIC_CONSOLE)),
        inject::Delivery::Keystrokes,
        "the classic console gets its replacement typed by keys — decision 160.8"
    );
    assert_eq!(
        inject::resolve_auto(Some(TERMINAL)),
        inject::Delivery::Backspace,
        "Windows Terminal takes KEYEVENTF_UNICODE and keeps the Backspace path"
    );

    // Case-insensitively, because Windows compares class names case-insensitively — the
    // spelling belongs to whoever registered the class, not to this program.
    assert_eq!(
        inject::resolve_auto(Some("consolewindowclass")),
        inject::Delivery::Keystrokes
    );
    assert_eq!(
        inject::resolve_auto(Some("cascadia_hosting_window_class")),
        inject::Delivery::Backspace
    );

    // And the keystroke path is no method of section 7: it equals neither configured packet, so
    // nothing that compares a resolution with a configured value can mistake it for one.
    assert_ne!(inject::Delivery::Keystrokes, ReplacementMethod::Backspace);
    assert_ne!(inject::Delivery::Keystrokes, ReplacementMethod::Selection);
    assert_ne!(inject::Delivery::Keystrokes, ReplacementMethod::Auto);
}

#[test]
fn every_other_class_and_every_refusal_resolves_auto_to_selection() {
    // Ordinary windows of the measured matrix: every one of them held under `selection`
    // (T-10-7), and every one of them gets it.
    for class in [
        "Notepad",
        "Edit",
        "Chrome_WidgetWin_1",
        "Qt51511QWindowIcon",
        "OpusApp",
    ] {
        assert_eq!(
            inject::resolve_auto(Some(class)),
            ReplacementMethod::Selection,
            "{class} is not a console host"
        );
    }

    // Membership, not substring: the list is closed, and a class that merely contains a
    // listed name is a different class nobody measured.
    assert_eq!(
        inject::resolve_auto(Some("ConsoleWindowClass2")),
        ReplacementMethod::Selection
    );
    assert_eq!(
        inject::resolve_auto(Some("XCASCADIA_HOSTING_WINDOW_CLASS")),
        ReplacementMethod::Selection
    );

    // The empty class — no registered window has one, so it can only be a damaged answer.
    assert_eq!(inject::resolve_auto(Some("")), ReplacementMethod::Selection);

    // And the refusal itself: no foreground window at all, or `GetClassNameW` failed. The
    // direction is the decision FR-42а writes out — `selection` held everything measured
    // except the enumerable consoles, so the unknown gets the method with the evidence.
    assert_eq!(inject::resolve_auto(None), ReplacementMethod::Selection);
}

#[test]
fn explicit_methods_pass_through_the_effective_choice_untouched() {
    // Section 7 keeps `backspace` and `selection` as manual overrides without automatics:
    // the effective method of an explicit choice is that choice, whatever window is in
    // front — no class is even asked for, and these two must hold with any foreground.
    assert_eq!(
        inject::effective_method(ReplacementMethod::Backspace),
        ReplacementMethod::Backspace
    );
    assert_eq!(
        inject::effective_method(ReplacementMethod::Selection),
        ReplacementMethod::Selection
    );
}

#[test]
fn the_packet_functions_stay_total_over_auto_and_answer_the_refusal_direction() {
    // `Auto` never reaches the packet builders through `on_hotkey`, which resolves it first;
    // the builders are total anyway, and their answer is the same refusal direction the
    // resolver takes — the `Selection` packet, structure for structure.
    let text = utf16("привет");

    assert_eq!(
        inject::packet_events(ReplacementMethod::Auto, 6, text.len()),
        inject::selection_events(6, text.len())
    );

    let mut from_auto = vec![INPUT::default(); inject::selection_events(6, text.len())];
    let mut from_selection = from_auto.clone();

    let auto_len = inject::build_packet(ReplacementMethod::Auto, 6, &text, &mut from_auto)
        .expect("sized above");
    let selection_len = inject::build_selection(6, &text, &mut from_selection).expect("sized");

    assert_eq!(auto_len, selection_len);
    assert_eq!(
        reduce(&from_auto[..auto_len]),
        reduce(&from_selection[..selection_len])
    );
}

// ---------------------------------------------------------------------------------------
// Stage Э96, task T-96-2 — the classic console: the switch first, then the user's own keys
// (decision 160.8). The window class decides, as FR-42а always did; the two console hosts no
// longer get the same path.
// ---------------------------------------------------------------------------------------

/// The window class of the classic console — written out here and not borrowed from the module,
/// so that a test cannot follow the module into a wrong spelling.
const CLASSIC_CONSOLE: &str = "ConsoleWindowClass";

/// The window class of Windows Terminal.
const TERMINAL: &str = "CASCADIA_HOSTING_WINDOW_CLASS";

/// One press of `ghbdtn` into Russian, the way `on_hotkey` runs it for a window of `class` under
/// `auto` — the resolution of FR-42а and the replacement it chose, through this file's bench.
fn press_in_a_window_of(class: &str, bench: &mut Bench) -> Replaced {
    let strokes = ghbdtn();

    inject::replace_in_with(
        bench,
        &strokes,
        &russian(),
        inject::OnScreen::as_typed(&strokes),
        0,
        inject::resolve_auto(Some(class)),
    )
    .expect("the packet is sized from the lengths it uses")
}

/// **⭐ The red «до» of stage Э96 — decision 160.1, the owner's hand.** In a window of class
/// `ConsoleWindowClass` the packet carries **no** `KEYEVENTF_UNICODE` event: the classic console
/// with Windows PowerShell 5.1 does not take that event, the backspaces before it do reach the line,
/// and the word the user typed disappeared (measured on the product: 10 of 10, stand
/// `--experiment-console-keys product`, entry of 2026-10-07).
///
/// The packet is not empty — it erases six characters and types six keys — so «no Unicode event»
/// cannot be met by sending nothing.
#[test]
fn the_classic_console_packet_carries_no_unicode_event() {
    let mut bench = Bench::new();
    let outcome = press_in_a_window_of(CLASSIC_CONSOLE, &mut bench);

    let stream = bench.stream();

    assert!(
        outcome.reached_the_screen(),
        "the premise: a replacement was sent and taken whole"
    );
    assert_eq!(
        stream
            .iter()
            .filter(|event| is_scan_backspace(event, false))
            .count(),
        6,
        "the six characters on the screen are erased, as FR-41 erases them"
    );
    assert!(
        !stream.iter().any(|event| event.is_unicode()),
        "decision 160.8: not one KEYEVENTF_UNICODE event goes into a classic console — {stream:?}"
    );
}

/// **⭐ The order of decision 160.8 in a classic console:** the modifiers the user holds are
/// released (FR-40 step 3), the layout is switched, and only then does the one packet go out —
/// the switch has to come first, because the keys the packet repeats mean what the layout of the
/// window makes of them.
#[test]
fn the_classic_console_releases_switches_and_then_sends_one_packet() {
    let mut bench = Bench::holding(&[Modifiers::LEFT_SHIFT]);
    press_in_a_window_of(CLASSIC_CONSOLE, &mut bench);

    let switch = bench
        .position(|step| matches!(step, Step::Switch))
        .expect("the layout is switched exactly once");
    let sends: Vec<usize> = bench
        .log
        .iter()
        .enumerate()
        .filter_map(|(index, step)| matches!(step, Step::Send(_)).then_some(index))
        .collect();

    assert!(
        matches!(bench.log[0], Step::Held(_)),
        "step 3 asks first — {:?}",
        bench.log
    );
    assert_eq!(
        sends.len(),
        2,
        "two calls: the release of step 3, then the packet in one call (FR-41) — {:?}",
        bench.log
    );
    assert!(
        sends[0] < switch && switch < sends[1],
        "decision 160.8: release, switch, packet — {:?}",
        bench.log
    );
}

/// The keystroke packet itself: the six backspaces of FR-41 (by the scan code `0E` since stage
/// E122), then the six keys of the run **by their scan codes** — `KEYEVENTF_SCANCODE`, `wVk` zero, the extended flag as recorded (none, for
/// the main block), down and up — no `Shift` for a word typed without one, and the signature of
/// FR-03 on every event, so that the keys coming back through the hook are the program's own and
/// the next press still converts what the user typed (FR-32; the third press of П4).
#[test]
fn the_classic_console_packet_is_the_backspaces_then_the_users_keys_by_scan_code() {
    let mut bench = Bench::new();
    press_in_a_window_of(CLASSIC_CONSOLE, &mut bench);

    let sent = bench.sent();
    assert_eq!(
        sent.len(),
        1,
        "nothing held, nothing released: the packet is the one call — FR-41"
    );

    let packet = &sent[0];
    assert_eq!(packet.len(), 6 * 2 + 6 * 2);

    for (index, event) in packet[..12].iter().enumerate() {
        assert!(
            is_scan_backspace(event, index % 2 == 1),
            "event {index} erases — {event:?}"
        );
    }

    for (key, (&scan, pair)) in GHBDTN.iter().zip(packet[12..].chunks(2)).enumerate() {
        for (edge, event) in pair.iter().enumerate() {
            assert_eq!(
                event.vk, 0,
                "key {key}: named by its scan code, not a virtual key"
            );
            assert_eq!(event.scan, scan, "key {key}: the key the user pressed");
            assert_ne!(
                event.flags & KEYEVENTF_SCANCODE.0,
                0,
                "key {key}: KEYEVENTF_SCANCODE"
            );
            assert_eq!(
                event.flags & KEYEVENTF_EXTENDEDKEY.0,
                0,
                "key {key}: a key of the main block carries no extended flag"
            );
            assert_eq!(
                event.flags & KEYEVENTF_KEYUP.0 != 0,
                edge == 1,
                "key {key}: down, then up"
            );
        }
    }

    assert!(
        packet.iter().all(|event| event.extra == INJECTED_SIGNATURE),
        "FR-03: every event of the keystroke packet carries the signature"
    );
}

/// A capital: **our** `Shift` goes down before the key the user typed with `Shift` and up right
/// after it — around that key and no other — and the user's own `Shift`, held over the hotkey, was
/// released by step 3 before anything. Both `Shift` events carry the signature of FR-03.
#[test]
fn a_capital_repeats_its_shift_around_its_own_key_and_nowhere_else() {
    let source = us();
    let strokes: Vec<Keystroke> = GHBDTN
        .iter()
        .enumerate()
        .map(|(index, &scan)| {
            let mods = if index == 0 { Mods::SHIFT } else { Mods::NONE };
            Keystroke::recorded_in(&source, scan, false, mods)
        })
        .collect();

    let mut bench = Bench::holding(&[Modifiers::LEFT_SHIFT]);
    inject::replace_in_with(
        &mut bench,
        &strokes,
        &russian(),
        inject::OnScreen::as_typed(&strokes),
        0,
        inject::resolve_auto(Some(CLASSIC_CONSOLE)),
    )
    .expect("a capital repeats — the target layout has a character for Shift+G");

    let sent = bench.sent();
    assert_eq!(sent.len(), 2, "the release of step 3, then the packet");
    assert!(
        sent[0][0].is_shift(true),
        "step 3 released the user's Shift — {:?}",
        sent[0]
    );

    let keys = &sent[1][12..];
    let shift = |event: &Event, up: bool| {
        event.scan == 0x2A
            && event.flags & KEYEVENTF_SCANCODE.0 != 0
            && (event.flags & KEYEVENTF_KEYUP.0 != 0) == up
    };

    assert_eq!(
        keys.len(),
        6 * 2 + 2,
        "two events of Shift beside the six keys"
    );
    assert!(shift(&keys[0], false), "Shift down before G — {keys:?}");
    assert_eq!(keys[1].scan, GHBDTN[0]);
    assert_eq!(keys[2].scan, GHBDTN[0]);
    assert!(shift(&keys[3], true), "Shift up right after G — {keys:?}");
    assert_eq!(
        keys[4..].iter().filter(|event| event.scan == 0x2A).count(),
        0,
        "no Shift around the keys typed without it"
    );
    assert!(
        sent[1]
            .iter()
            .all(|event| event.extra == INJECTED_SIGNATURE)
    );
}

/// **Windows Terminal and every other window keep their packet and their order** — the stage
/// changed one window class. The terminal: the `Backspace` packet of FR-41 with
/// `KEYEVENTF_UNICODE`, the switch last (FR-43), the very log an explicit `backspace` produces.
/// Any other window: the compatibility packet of FR-42, the switch last.
#[test]
fn the_terminal_and_every_other_window_keep_their_packet_and_their_order() {
    let mut terminal = Bench::new();
    press_in_a_window_of(TERMINAL, &mut terminal);

    let stream = terminal.stream();
    assert_eq!(
        stream
            .iter()
            .filter(|event| event.is_unicode_edge(false))
            .count(),
        6,
        "Windows Terminal takes the replacement as characters"
    );
    assert!(
        stream
            .iter()
            .all(|event| event.flags & KEYEVENTF_SCANCODE.0 == 0),
        "and no key is repeated by its scan code there"
    );
    assert!(
        matches!(terminal.log.last(), Some(Step::Switch)),
        "FR-43: the switch is the last thing — {:?}",
        terminal.log
    );

    let mut explicit = Bench::new();
    inject::replace_in_with(
        &mut explicit,
        &ghbdtn(),
        &russian(),
        inject::OnScreen::as_typed(&ghbdtn()),
        0,
        ReplacementMethod::Backspace,
    )
    .expect("sized");
    assert_eq!(
        terminal.log, explicit.log,
        "the path of Windows Terminal did not move"
    );

    let mut notepad = Bench::new();
    press_in_a_window_of("Notepad", &mut notepad);
    assert!(notepad.stream().iter().any(|event| event.is_left(false)));
    assert!(
        matches!(notepad.log.last(), Some(Step::Switch)),
        "{:?}",
        notepad.log
    );
}

/// **Н12 on the keystroke path, decision 127.3.** The switch was made before the packet, so a
/// packet the system did not take whole — none of it, or all but one event — switches the layout
/// **back**, after the packet; a packet taken whole does not.
#[test]
fn a_classic_console_packet_not_taken_whole_switches_the_layout_back() {
    let _short_sends = short_sends_are_mine();

    for (refuse, label) in [
        (24, "the system took none of the packet"),
        (1, "the system took all but one event"),
    ] {
        let mut bench = Bench::refusing(refuse);
        let outcome = press_in_a_window_of(CLASSIC_CONSOLE, &mut bench);

        assert!(!outcome.reached_the_screen(), "the premise: {label}");

        let switch = bench
            .position(|step| matches!(step, Step::Switch))
            .expect("the switch ahead of the packet");
        let packet = bench
            .position(|step| matches!(step, Step::Send(events) if events.len() == 24))
            .expect("the packet");
        let back = bench
            .position(|step| matches!(step, Step::SwitchBack))
            .unwrap_or_else(|| {
                panic!(
                    "Н12: {label}, and the layout must go back — {:?}",
                    bench.log
                )
            });

        assert!(
            switch < packet && packet < back,
            "{label}: switch, packet, back — {:?}",
            bench.log
        );
    }

    // Control: the whole packet taken, and nothing goes back.
    let mut bench = Bench::refusing(0);
    let outcome = press_in_a_window_of(CLASSIC_CONSOLE, &mut bench);

    assert!(outcome.reached_the_screen());
    assert!(
        !bench
            .log
            .iter()
            .any(|step| matches!(step, Step::SwitchBack)),
        "a packet taken whole stays in the layout it was typed for — {:?}",
        bench.log
    );
}

/// **The second press — the rollback of FR-32 — takes the same path back** (TZ Э96 §0 п. 3): the
/// switch to the layout the run was typed in, then six backspaces for the six characters the first
/// press put on the screen, then the same six keys again.
#[test]
fn the_second_press_in_the_classic_console_takes_the_same_path_back() {
    let strokes = ghbdtn();
    let mut bench = Bench::new();

    inject::replace_in_with(
        &mut bench,
        &strokes,
        &us(),
        inject::OnScreen::as_injected(&strokes, &russian()),
        0,
        inject::resolve_auto(Some(CLASSIC_CONSOLE)),
    )
    .expect("sized");

    assert!(
        matches!(bench.log[..], [Step::Held(_), Step::Switch, Step::Send(_)]),
        "release (nothing held), switch, packet — {:?}",
        bench.log
    );

    let packet = &bench.sent()[0];
    assert_eq!(
        packet
            .iter()
            .filter(|event| is_scan_backspace(event, false))
            .count(),
        6
    );
    assert_eq!(
        packet[12..]
            .iter()
            .filter(|event| event.flags & KEYEVENTF_KEYUP.0 == 0)
            .map(|event| event.scan)
            .collect::<Vec<_>>(),
        GHBDTN
    );
    assert!(!packet.iter().any(|event| event.is_unicode()));
}

/// **What the keys cannot repeat is refused before any event** — decision 160.8, «запасной — не
/// стирать». `café` under US-International carries a dead key: the conversion carries it over
/// (FR-24), while the key pressed again would start a composition in the console. Nothing is
/// asked, sent or switched — the word stays as typed — and the same run in Windows Terminal is
/// sent as it always was.
#[test]
fn a_run_its_keys_cannot_repeat_is_refused_before_any_event() {
    let strokes = cafe_under_us_international();
    let mut bench = Bench::holding(&[Modifiers::LEFT_SHIFT]);

    let refused = inject::replace_in_with(
        &mut bench,
        &strokes,
        &russian_for_cafe(),
        inject::OnScreen::as_typed(&strokes),
        0,
        inject::resolve_auto(Some(CLASSIC_CONSOLE)),
    );

    assert_eq!(refused, Err(InjectError::KeysCannotRepeat));
    assert!(
        bench.log.is_empty(),
        "nothing asked, nothing sent, nothing switched — {:?}",
        bench.log
    );

    // Control: the same strokes in Windows Terminal go out on the path that takes characters.
    let mut terminal = Bench::new();
    let sent = inject::replace_in_with(
        &mut terminal,
        &strokes,
        &russian_for_cafe(),
        inject::OnScreen::as_typed(&strokes),
        0,
        inject::resolve_auto(Some(TERMINAL)),
    );

    assert!(sent.is_ok(), "{sent:?}");
    assert!(!terminal.log.is_empty());
}

/// ⭐ **The refusal of the classic console is a line of the journal and a refusal for `app`** —
/// stage Э96, decision 160.8. Read off the source of `on_hotkey`, because the refusal is reachable
/// only with a classic console window in front, which no test may conjure: the name is a row of
/// the vocabulary of `diag` (SEC-07 — a fact and no value), `on_hotkey` records it and raises the
/// cell `app` reads right after the press, and a thread that refused nothing hands nothing over.
#[test]
fn the_refusal_of_the_classic_console_is_named_in_the_journal_and_handed_to_app() {
    use lang_switcher::diag::{Kind, Operation};

    let name = "classic console replacement refused";
    let operation = Operation::from_name(name);

    assert_ne!(
        operation,
        Operation::UNLISTED,
        "«{name}» would reach the journal as a code with no name"
    );
    assert_eq!(operation.name(), name);
    assert_eq!(operation.kind(), Kind::Process);

    let source = source_of("inject.rs");
    assert!(
        source.contains(&format!(
            "const CLASSIC_CONSOLE_REPLACEMENT_REFUSED: &str = \"{name}\";"
        )),
        "the module records exactly the name of the vocabulary"
    );

    let remainder = source
        .split("pub fn on_hotkey()")
        .nth(1)
        .expect("on_hotkey is in the module");
    let end = remainder
        .find("\n}\n")
        .expect("the body of on_hotkey is bounded by a brace in the first column");
    let body = &remainder[..end];

    for needle in [
        "Err(InjectError::KeysCannotRepeat)",
        "CLASSIC_CONSOLE_REFUSED.set(true)",
        "Operation::from_name(CLASSIC_CONSOLE_REPLACEMENT_REFUSED)",
    ] {
        assert!(
            body.contains(needle),
            "on_hotkey must carry `{needle}` — the refusal would be silent"
        );
    }

    assert!(
        source_of("app.rs").contains("crate::inject::take_classic_console_refusal()"),
        "app asks for the refusal right after the press"
    );
    assert!(
        !inject::take_classic_console_refusal(),
        "a thread that refused nothing hands nothing over"
    );
}

/// **Stage E107, task T-107-6 (г), решение 201.10а — a word beyond the model is refused, named in
/// the journal and handed to `app` for the tone of a refusal.** Read off the source of
/// `on_hotkey`, as the refusal of the classic console is: the branch takes the mark out of the
/// press, sends nothing, and sets the cell `app` reads beside the classic console's. Since stage
/// E110 (task T-110-1) the mark is `convert::level_missing_in` over the strokes and the target —
/// a word on the level is refused only by a target without the level.
#[test]
fn a_word_beyond_the_model_is_refused_named_and_handed_to_app() {
    use lang_switcher::diag::{Kind, Operation};

    let name = "level stroke replacement refused";
    let operation = Operation::from_name(name);

    assert_ne!(
        operation,
        Operation::UNLISTED,
        "«{name}» must be a name of the journal"
    );
    assert_eq!(operation.kind(), Kind::Process);

    let source = source_of("inject.rs");
    let remainder = source
        .split("pub fn on_hotkey()")
        .nth(1)
        .expect("on_hotkey is in the module");
    let body = &remainder[..remainder.find("\n}\n").expect("the body of on_hotkey")];
    let at = |needle: &str| body.find(needle).unwrap_or(usize::MAX);

    for needle in [
        "beyond_the_model,",
        "if beyond_the_model {",
        "LEVEL_REFUSED.set(true)",
        "Operation::from_name(LEVEL_REPLACEMENT_REFUSED)",
        "let result = (!beyond_the_model).then(",
    ] {
        assert!(body.contains(needle), "on_hotkey must carry `{needle}`");
    }

    assert!(
        at("if beyond_the_model {") < at("replace_with("),
        "the refusal is decided before anything is sent"
    );
    assert!(source.contains(&format!(
        "const LEVEL_REPLACEMENT_REFUSED: &str = \"{name}\";"
    )));
    assert!(
        source.contains("beyond_the_model: crate::convert::level_missing_in(&strokes, &target),"),
        "take_press: the level of the strokes against the level of the target"
    );
    assert!(
        source_of("app.rs").contains("crate::inject::take_level_refusal()"),
        "app asks for the refusal right after the press"
    );
    assert!(
        !inject::take_level_refusal(),
        "a thread that refused nothing hands nothing over"
    );
}

/// The condition of the keystroke path, case by case — `inject::keys_repeat_the_conversion`: plain
/// keys repeat; a dead key of the run, a key under `AltGr`, a key the target gives nothing for and
/// a key that is dead in the target do not.
#[test]
fn only_keys_that_mean_their_conversion_may_be_repeated() {
    let us = us();
    let russian = russian();

    assert!(inject::keys_repeat_the_conversion(&ghbdtn(), &russian));
    assert!(inject::keys_repeat_the_conversion(&ghbdtn(), &us));

    // A dead key of the run itself.
    assert!(!inject::keys_repeat_the_conversion(
        &cafe_under_us_international(),
        &russian_for_cafe()
    ));

    // A key under AltGr.
    let altgr = Keystroke::recorded_in(&us, GHBDTN[0], false, Mods::ALTGR);
    assert!(!inject::keys_repeat_the_conversion(&[altgr], &russian));

    // A key the target layout gives nothing for.
    let nothing = layout_with(
        LayoutId::from_raw(0x0419_0419),
        GHBDTN[1],
        KeyMapping::EMPTY,
    );
    let plain = Keystroke::recorded_in(&us, GHBDTN[0], false, Mods::NONE);
    assert!(!inject::keys_repeat_the_conversion(&[plain], &nothing));

    // A key that is dead in the target layout.
    let dead = layout_with(
        LayoutId::from_raw(0x0419_0419),
        GHBDTN[0],
        KeyMapping::dead('\u{0301}'),
    );
    assert!(!inject::keys_repeat_the_conversion(&[plain], &dead));

    // Stage E110, task T-110-1: a key on the level of the layout — even into a target that gives a
    // character there, the packet would press the key without the right `Ctrl` of CMS.
    let mut builder = LayoutMapBuilder::new(LayoutId::from_raw(0x0001_1009));
    builder.set(
        GHBDTN[0],
        false,
        Mods::NONE.with_level(),
        KeyMapping::from_char('←'),
    );
    let cms = builder.finish();
    let on_level = Keystroke::recorded_in(&cms, GHBDTN[0], false, Mods::NONE.with_level());
    assert!(!inject::keys_repeat_the_conversion(&[on_level], &cms));
}

/// The live half of the resolver check: a real window of this file's own registered class.
///
/// A module of its own so that its imports — window creation, nothing else — are not in scope
/// for any other test, the same fence `behavioural` keeps around `SendInput`.
mod resolver_live {
    use lang_switcher::inject;
    use lang_switcher::settings::ReplacementMethod;

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_MESSAGE, RegisterClassW,
        WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSW,
    };
    use windows::core::{PCWSTR, w};

    /// The class this test registers — a name no console host will ever carry.
    const PROBE_CLASS: PCWSTR = w!("LangSwT108ResolverProbe");

    /// The plainest possible window procedure.
    ///
    /// # Safety
    ///
    /// Called by the system with the arguments of a live window's message, which are exactly
    /// what `DefWindowProcW` takes.
    unsafe extern "system" fn probe_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    /// **The one live test of the resolver** — a real window, of this file's own class, read
    /// back through the very `GetClassNameW` path the product resolves `auto` with.
    ///
    /// Message-only (`HWND_MESSAGE`): it has a class like any window, and it can never become
    /// the foreground window or appear on anybody's screen, so the test needs no foreground
    /// gate and disturbs nothing.
    #[test]
    fn a_real_window_of_our_own_class_reads_back_and_resolves_to_selection() {
        // SAFETY: `None` asks for the handle of the running executable — the documented use.
        let instance = unsafe { GetModuleHandleW(None) }.expect("GetModuleHandleW");

        let class = WNDCLASSW {
            lpfnWndProc: Some(probe_proc),
            hInstance: instance.into(),
            lpszClassName: PROBE_CLASS,
            ..Default::default()
        };

        // SAFETY: `class` is a live, fully initialised `WNDCLASSW` whose two pointers — the
        // window procedure and the static class name — outlive the call and the class.
        // NFR-13: a zero atom is the documented failure and is examined.
        let atom = unsafe { RegisterClassW(&class) };
        assert_ne!(
            atom,
            0,
            "RegisterClassW: {}",
            std::io::Error::last_os_error()
        );

        // SAFETY: the class name is the one registered a line above; `HWND_MESSAGE` as the
        // parent asks for a message-only window; every other argument is a plain value or a
        // null option. NFR-13: the `Result` is examined.
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PROBE_CLASS,
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance.into()),
                None,
            )
        }
        .expect("a message-only window of our own class");

        // The Win32 half answers the very name this test registered...
        let class = inject::window_class(window);
        assert_eq!(class.as_deref(), Some("LangSwT108ResolverProbe"));

        // ...and the rule sends a window that is not a console host down the FR-42 path.
        assert_eq!(
            inject::resolve_auto(class.as_deref()),
            ReplacementMethod::Selection
        );

        // Zero outcome of `GetClassNameW`, live: a null handle names no window and no class,
        // and the answer is the refusal — `None`, never an empty string mistaken for a name.
        assert_eq!(inject::window_class(HWND::default()), None);

        // SAFETY: `window` is the live window created above, owned by this thread.
        unsafe { DestroyWindow(window) }.expect("DestroyWindow");
    }
}

// ---------------------------------------------------------------------------------------
// Stage E122 — the windows of AnyDesk and RustDesk take the keystroke path of the classic console
// (решения 208.250, 208.251). A viewer passes on keys with their scan codes and loses or mangles
// the rest: `Shift` and `Backspace` with `wScan = 0` did not reach the remote side of AnyDesk (0 of
// 14), and RustDesk translate/legacy typed `825b` for the `KEYEVENTF_UNICODE` of `привет`.
// ---------------------------------------------------------------------------------------

/// The session window of AnyDesk 9.8.4 — written out here, as the console's class is, so that a test
/// cannot follow the module into a wrong spelling. **With its line feed**: `GetClassNameW` answers
/// nine code units, the last `U+000A` (stand of stage E122).
const ANYDESK_VIEWER: &str = "ad_win#2\n";

/// The session window of RustDesk 1.5.3.
const RUSTDESK_VIEWER: &str = "RustdeskMultiWindow";

/// The scan code of `Backspace` — set 1, main block.
const SCAN_BACKSPACE: u16 = 0x0E;

/// Whether `event` is a `Backspace` of the keystroke path going down or up: the virtual key **and**
/// its scan code — `wVk = VK_BACK`, `wScan = 0E` — and **no** `KEYEVENTF_SCANCODE`, no extended flag
/// (stage E122, the controller's word on C7). The scan code is for the viewers, which drop a key with
/// `wScan = 0`; the virtual key is for the press with Pause: the tail of the Pause key (`E1 9D C5`)
/// arriving in the middle of the packet turned a `KEYEVENTF_SCANCODE 0E` into `vk = 00`, and RustDesk
/// legacy and the console lost it (`gпривет`, 3 of 3).
fn is_scan_backspace(event: &Event, up: bool) -> bool {
    event.vk == VK_BACK.0
        && event.scan == SCAN_BACKSPACE
        && event.flags & KEYEVENTF_SCANCODE.0 == 0
        && event.flags & KEYEVENTF_EXTENDEDKEY.0 == 0
        && event.flags & KEYEVENTF_UNICODE.0 == 0
        && (event.flags & KEYEVENTF_KEYUP.0 != 0) == up
}

/// **⭐ The red «до» of stage E122 (1).** Under `auto` the session windows of AnyDesk (`ad_win#` and a
/// number: `#2` is the session window of 9.8.4, `#3` its other windows) and of RustDesk get the
/// keystroke path, case-insensitively, as every class of FR-42а.
#[test]
fn the_viewers_of_anydesk_and_rustdesk_resolve_auto_to_keystrokes() {
    for class in [
        ANYDESK_VIEWER,
        "ad_win#2",
        "ad_win#3\n",
        "AD_WIN#2",
        "ad_win#10",
        RUSTDESK_VIEWER,
        "rustdeskmultiwindow",
    ] {
        assert_eq!(
            inject::resolve_auto(Some(class)),
            inject::Delivery::Keystrokes,
            "{class}: the viewer passes on keys by their scan codes, and only them"
        );
    }
}

/// The list is closed, as FR-42а's always was: a class that only looks like a viewer's, the main
/// window of RustDesk (`FLUTTER_RUNNER_WIN`) and the viewers nobody asked for — TightVNC works
/// without the keys, RDP gains nothing from them — keep the path of FR-42.
#[test]
fn only_the_two_viewers_take_the_keystroke_path() {
    for class in [
        "ad_win#",
        "ad_win#\n",
        "ad_win#2\n\n",
        "ad_win#2 ",
        "ad_win#\n2",
        "ad_win#x",
        "ad_win#2a",
        "ad_win2",
        "ad_win",
        "xad_win#2",
        "RustdeskMultiWindow2",
        "XRustdeskMultiWindow",
        "FLUTTER_RUNNER_WIN",
        "FLUTTERVIEW",
        "TvnWindowClass",
        "TscShellContainerClass",
    ] {
        assert_eq!(
            inject::resolve_auto(Some(class)),
            ReplacementMethod::Selection,
            "{class} is not a viewer of the list"
        );
    }
}

/// **⭐ The red «до» of stage E122 (2), and (3).** The backspaces of the keystroke path carry their
/// scan code: AnyDesk did not pass on a `Backspace` with `wScan = 0` (the form probe of
/// `reports\ANYDESK-RESEARCH.md`: «код + wScan» reached the remote side). And they keep their virtual
/// key: the form `KEYEVENTF_SCANCODE 0E` of `b2ca9b3` lost its first event to the tail of Pause —
/// see [`is_scan_backspace`].
#[test]
fn the_backspaces_of_the_keystroke_path_go_by_their_scan_code() {
    let strokes = ghbdtn();
    let mut bench = Bench::new();

    inject::replace_in_with(
        &mut bench,
        &strokes,
        &russian(),
        inject::OnScreen::as_typed(&strokes),
        0,
        inject::Delivery::Keystrokes,
    )
    .expect("sized");

    let packet = &bench.sent()[0];

    for (index, event) in packet[..12].iter().enumerate() {
        assert!(
            is_scan_backspace(event, index % 2 == 1),
            "event {index} erases by the scan code of Backspace — {event:?}"
        );
    }
}

/// ⭐ **Решение 208.253, п. 3.** The strokes the hook held back from a viewer — the `Shift`, the capital
/// under it, what came after them — go out as they were typed, in their order: each the virtual key
/// **with** its scan code, the extended flag it had and its edge — no `KEYEVENTF_SCANCODE`, no
/// `KEYEVENTF_UNICODE`, no `wScan = 0` the viewers drop — and with the signature of FR-03.
#[test]
fn the_keys_held_back_from_a_viewer_go_out_as_they_were_pressed() {
    use lang_switcher::hook::{HeldKey, Resend};

    let held = |vk: u16, scan: u16, flags: u32, up: bool| HeldKey {
        vk,
        scan,
        flags,
        up,
    };
    let strokes = [
        held(VK_LSHIFT.0, 0x2A, 0, false),
        held(0x41, 0x1E, 0, false),
        // `LLKHF_EXTENDED`: a right `Ctrl` typed while they waited.
        held(VK_RCONTROL.0, 0x1D, 0x01, false),
        held(VK_RCONTROL.0, 0x1D, 0x01, true),
        held(0x41, 0x1E, 0, true),
        held(VK_LSHIFT.0, 0x2A, 0, true),
    ];
    let mut resend = Resend::default();

    for stroke in strokes {
        assert!(resend.push(stroke));
    }

    let (events, count) = inject::held_back_events(resend);

    assert_eq!(count, strokes.len(), "one event a stroke");

    for (index, (event, key)) in events[..count].iter().zip(strokes).enumerate() {
        assert_eq!(
            event.r#type,
            windows::Win32::UI::Input::KeyboardAndMouse::INPUT_KEYBOARD
        );
        // SAFETY: the type is checked above — `INPUT_KEYBOARD`, the `ki` member.
        let ki = unsafe { event.Anonymous.ki };
        let mut expected = windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS(0);

        if key.flags & 0x01 != 0 {
            expected |= KEYEVENTF_EXTENDEDKEY;
        }

        if key.up {
            expected |= KEYEVENTF_KEYUP;
        }

        assert_eq!(ki.wVk.0, key.vk, "{index}: the virtual key as typed");
        assert_eq!(ki.wScan, key.scan, "{index}: the scan code as typed");
        assert_eq!(
            ki.dwFlags, expected,
            "{index}: by its virtual key, edge and extension as typed"
        );
        assert_eq!(ki.dwExtraInfo, INJECTED_SIGNATURE, "{index}: FR-03");
        assert_eq!(ki.time, 0, "{index}: stamped by the system");
    }

    assert_eq!(
        inject::held_back_events(Resend::default()).1,
        0,
        "nothing waits, nothing goes"
    );
}

/// A press in the window of a viewer is the press of the classic console, whole: the switch before
/// the one packet, and **every** event of that packet a key with its scan code — the backspaces as
/// `VK_BACK` with `0E`, the keys by `KEYEVENTF_SCANCODE`; not one event with `wScan = 0`, not one
/// `KEYEVENTF_UNICODE` — with the signature of FR-03.
#[test]
fn a_press_in_a_viewer_switches_first_and_sends_only_scan_codes() {
    for class in [ANYDESK_VIEWER, RUSTDESK_VIEWER] {
        let mut bench = Bench::new();
        press_in_a_window_of(class, &mut bench);

        assert!(
            matches!(bench.log[..], [Step::Held(_), Step::Switch, Step::Send(_)]),
            "{class}: release (nothing held), switch, packet — {:?}",
            bench.log
        );

        let packet = &bench.sent()[0];
        assert_eq!(packet.len(), 6 * 2 + 6 * 2, "{class}");
        assert!(
            packet.iter().all(|event| event.scan != 0
                && event.flags & KEYEVENTF_UNICODE.0 == 0
                && event.extra == INJECTED_SIGNATURE),
            "{class}: every event a key with its scan code — {packet:?}"
        );
        assert!(
            packet[..12]
                .iter()
                .enumerate()
                .all(|(index, event)| is_scan_backspace(event, index % 2 == 1)),
            "{class}: the backspaces as VK_BACK with 0E — {packet:?}"
        );
        assert!(
            packet[12..]
                .iter()
                .all(|event| event.vk == 0 && event.flags & KEYEVENTF_SCANCODE.0 != 0),
            "{class}: the keys by scan code — {packet:?}"
        );
        assert_eq!(
            packet[12..]
                .iter()
                .filter(|event| event.flags & KEYEVENTF_KEYUP.0 == 0)
                .map(|event| event.scan)
                .collect::<Vec<_>>(),
            GHBDTN,
            "{class}: the user's keys again"
        );
    }
}

/// The other paths are not touched by stage E122: the packets of FR-41 and FR-42 keep their
/// `Backspace`, `Shift` and `Left` as virtual keys with `wScan = 0`, exactly as before.
#[test]
fn the_other_paths_keep_their_keys_as_virtual_keys() {
    for class in [TERMINAL, "Notepad"] {
        let mut bench = Bench::new();
        press_in_a_window_of(class, &mut bench);

        let packet = &bench.sent()[0];
        let keys: Vec<&Event> = packet.iter().filter(|event| !event.is_unicode()).collect();

        assert!(!keys.is_empty(), "{class}: the packet erases");
        assert!(
            keys.iter().all(|event| event.vk != 0
                && event.scan == 0
                && event.flags & KEYEVENTF_SCANCODE.0 == 0),
            "{class}: virtual keys with wScan = 0 — {keys:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------
// SEC-01, SEC-02 — how the working buffers are released. Task T-13-15.
// ---------------------------------------------------------------------------------------

/// The text of a module under `src\`, with the line endings normalised — task **T-13-30**.
///
/// The one place this file reads a source file, and it collapses `\r\n` to `\n` before anybody
/// downstream sees the text. `.gitattributes` declares `* text=auto eol=crlf`, so **the canonical
/// checkout of this repository is CRLF**, while `cargo fmt` writes LF: one commit is one text
/// after a checkout and another after a format. Any sweep whose needle carries a newline answers
/// differently for the two, and the answer it gives on the canonical tree is the wrong one — the
/// cut in `the_working_buffers_are_released_through_the_volatile_zeroing` below was taking the
/// whole rest of `src\inject.rs` for a function body.
///
/// The same reading, and for the same reason, as `read_normalised` in `tests\guard.rs` after task
/// T-13-12; not reinvented here, because normalising at the read is the only place it can be done
/// once.
fn source_of(module: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join(module);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("src\\{module} must be readable: {error}"));

    text.replace("\r\n", "\n")
}

/// Lines of `text` that contain `needle` and are not comment lines.
///
/// The module documents its own zeroing at length, and a sweep that counted prose would be a
/// sweep nobody could keep green. The same helper, for the same reason, as the one in
/// `tests\selection.rs`.
fn code_lines_with<'a>(text: &'a str, needle: &str) -> Vec<(usize, &'a str)> {
    text.lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line.trim()))
        .filter(|(_, line)| !line.starts_with("//"))
        .filter(|(_, line)| line.contains(needle))
        .collect()
}

/// **The audit of 2026-08-24: the module documentation promised a write the code did not make.**
///
/// The header of `src\inject.rs` says the working buffers are overwritten before they are
/// released, "which is the rule module `buffer` lives by (SEC-02)". Module `buffer` zeroes with
/// `ptr::write_volatile` and a `compiler_fence`, and says in its own documentation why anything
/// weaker is deletable; this module used `slice.fill(...)` in front of three deallocations. The
/// three go through `buffer::zero_slice` now, and no `fill` is left on any release path.
///
/// This is a check on the source and not on a value, because the property is exactly that the
/// write **cannot be optimised away** — a plain `fill` would pass every behavioural test in this
/// file and still leave the user's last word in the freed block under the Release profile of
/// section 3.2.
#[test]
fn the_working_buffers_are_released_through_the_volatile_zeroing() {
    let source = source_of("inject.rs");

    let fills = code_lines_with(&source, ".fill(");

    assert!(
        fills.is_empty(),
        "nothing in this module zeroes with `fill` any more: {fills:?}"
    );

    // Five buffers hold the user's text here and all five are zeroed through the helper: the
    // converted text and the `INPUT` packet of `replace_in_with`, the copy of the strokes
    // `on_hotkey` takes out of the recorder, and since stage Э105 (решение 193.1) the two texts
    // `OnScreen::as_typed` and `OnScreen::as_injected` count the letters of Windows over.
    //
    // ⭐ FR-105, stage E124 — five more, of the third key: the `INPUT` packet of `replace_text_in`,
    // the copy of the strokes `take_symbol_tail` reads, the combination a `SymbolTail` keeps (its
    // `Drop`), the undo taken out of the recorder and the sign typed by `on_replace_key`.
    //
    // ⭐ Stage E126 — five more, of the press in a field of this program: the two texts of
    // `OwnTyped` (what stands on the screen and what goes in its place, zeroed by its `Drop`), the
    // one of them left when the other could not be rendered (`own_field_press`), the copy of the
    // strokes `own_field_press` takes out of the recorder, and the text of `render` it could not
    // finish.
    //
    // ⭐ FR-106, stage E127 — five more, of the fourth key: the copy of the strokes `take_case_word`
    // reads, the circle taken out of the recorder and the word «как было» of `case_word`, and the
    // two texts of a `CaseStep` (its `Drop`) — the text on the screen and the text typed.
    //
    // ⭐ Stage E127, the word of an extra key one body for the packet and for a field of this program:
    // `ExtraWord` (its `Drop`: the text on the screen and the text put in) and `AfterWord::forget`
    // (the way back and the circle it carries) — four; the sign `on_replace_key` typed is the `with`
    // of an `ExtraWord` now, so the third key's five are four.
    //
    // ⭐ Stage E129 — one more: the strokes `replace_text_by_keys_in` types the fourth key's text with
    // in a viewer; the `INPUT` packet of `replace_text_in` is zeroed where both text roads end, in
    // `text_steps`.
    let zeroed = code_lines_with(&source, "buffer::zero_slice(");

    assert_eq!(
        zeroed.len(),
        24,
        "every working buffer is zeroed through the helper: {zeroed:?}"
    );

    for signature in [
        "pub fn replace_in_with",
        "pub fn on_hotkey",
        "fn text_steps(",
        "pub fn replace_text_by_keys_in",
        "fn take_symbol_tail",
        "pub fn replace_word",
        "fn take_case_word",
        "pub fn case_word",
        "impl Drop for ExtraWord",
        "pub fn forget(&mut self)",
    ] {
        let remainder = source
            .split(signature)
            .nth(1)
            .unwrap_or_else(|| panic!("{signature} exists in the module"));

        // ⚠ **No silent fall-back — task T-13-30.**
        //
        // This used to end in `.split("\n}\n").next().unwrap_or_else(|| panic!(…))`. `.next()`
        // on a `Split` that has just been handed a non-empty string **never** answers `None`, so
        // the panic was unreachable; and on the canonical CRLF tree the needle does not occur at
        // all — the file holds `\r\n}\r\n` — so the "first piece" was the whole rest of
        // `src\inject.rs`: 15 661 bytes after `on_hotkey`, against the 1 438 its body is. The
        // assertion below was then satisfied by a `buffer::zero_slice(` belonging to some other
        // function, which was measured rather than supposed: moving the call out of `on_hotkey`
        // into a helper beside it passes the old form of this test and fails this one.
        //
        // A boundary that cannot be found is a broken cut, and a broken cut must fail — the shape
        // `tests\guard.rs` settled on in task T-13-12.
        let end = remainder.find("\n}\n").unwrap_or_else(|| {
            panic!(
                "src\\inject.rs: no closing brace in the first column after {signature}, so its \
                 body cannot be bounded — the assertion below would be made about the rest of \
                 the file"
            )
        });

        let body = &remainder[..end + "\n}\n".len()];

        // And the cut really cut: a body that is the whole remainder is the degenerate case above
        // wearing a different mask, so it is asserted against rather than trusted.
        assert!(
            body.len() < remainder.len(),
            "the body of {signature} was bounded ({} bytes) rather than taken as the rest of the \
             file ({} bytes)",
            body.len(),
            remainder.len()
        );

        assert!(
            body.contains("buffer::zero_slice("),
            "{signature} zeroes what it releases"
        );
    }
}

/// **NFR-01…NFR-05: nothing of this was added to the hook callback.**
///
/// The zeroing runs on the input thread *after* the handoff — `on_hotkey` is called from the
/// message loop, not from the callback — and in `replace_in_with`, which is further down the
/// same path. The callback of `WH_KEYBOARD_LL` lives in module `hook` and calls nothing of this
/// module; the check that it stays that way is that `hook.rs` never names the helper.
#[test]
fn the_zeroing_is_nowhere_near_the_hook_callback() {
    let hook = source_of("hook.rs");

    assert!(
        code_lines_with(&hook, "zero_slice").is_empty(),
        "the hook callback path does not zero buffers — it does not own any"
    );
}

/// **FR-100, task Т-21-5 — the sound is made nowhere near the path of a keystroke.**
///
/// NFR-01…NFR-05 and NFR-09 are the whole of why this test exists. The hook callback owes the
/// system an answer in microseconds and the input thread has thirty milliseconds for a whole
/// replacement; a sound is neither thread's work, whatever `MessageBeep` costs on the day.
///
/// Three assertions, and they are three because the sound could arrive on the wrong thread in
/// three different ways:
///
/// * `hook.rs` — the callback and the module that owns it — must not **make** a sound;
/// * `inject.rs` — the replacement itself, on the input thread — must not name one at all;
/// * in `app.rs`, where both ends live, `MessageBeep` must be reached from exactly one place.
///   The input thread's branch *posts* (`WM_APP_SOUND_DONE` / `WM_APP_SOUND_IDLE`) and the UI
///   thread's window procedure is what answers, so a second caller appearing later would be a
///   sound made on whichever thread happened to run it.
///
/// ⚠ **The canon moved in task T-36-4 (finding Н40), by decision 123 and not by squeezing.**
/// Until then `hook.rs` was forbidden to name `SOUND_` at all, which was a proxy for "the hook
/// does not make sounds" and read as one for as long as the hook had nothing to say about them.
/// Н40 gives it something: when the handoff of a recognised press fails, the press is lost and
/// **nothing at all used to happen** — no replacement and no sound either, which to the person at
/// the keyboard is a program that has stopped working. So the callback now *posts*
/// `WM_APP_SOUND_IDLE` to the UI window on its failure branches — one atomic load and one
/// `PostMessageW`, the two calls NFR-05 permits — and the sound is still made on the UI thread
/// and nowhere else. The assertion is therefore what it always meant: nothing that **plays**.
/// The exact shape of that post is pinned in `tests\hook.rs`
/// (`a_lost_hotkey_press_is_answered_with_the_idle_tone`).
#[test]
fn the_sound_of_fr_100_is_made_on_neither_the_hook_nor_the_input_path() {
    for module in ["hook.rs", "inject.rs"] {
        let source = source_of(module);

        for forbidden in ["PlaySound", "MessageBeep", "sound_press", "answer_press"] {
            assert!(
                code_lines_with(&source, forbidden).is_empty(),
                "{module} must not name {forbidden}: the sound of FR-100 is the UI thread's"
            );
        }
    }

    // The replacement path has no business naming a sound at all — it neither plays one nor
    // asks for one; `app::on_hotkey` is what posts after it returns.
    assert!(
        code_lines_with(&source_of("inject.rs"), "SOUND_").is_empty(),
        "inject.rs must not name the sound messages either"
    );

    // And in `hook.rs` the only sound message named is the one Н40 asks for: the idle tone of a
    // press that reached nobody. A refusal (`WM_APP_SOUND_REFUSED`) is a decision this program
    // makes on the UI side (FR-70, FR-84) and has no business being posted from the callback.
    let hook_source = source_of("hook.rs");
    let hook_sounds = code_lines_with(&hook_source, "SOUND_");

    assert_eq!(
        hook_sounds.len(),
        1,
        "the callback names exactly one sound message — the idle tone of Н40: {hook_sounds:?}"
    );
    assert!(
        hook_sounds[0].1.contains("WM_APP_SOUND_IDLE"),
        "and it is the idle tone, not the refusal one: {hook_sounds:?}"
    );

    let app = source_of("app.rs");
    let product = app.split("mod tests {").next().unwrap_or(&app);

    let beeps = code_lines_with(product, "PlaySoundW(");

    assert_eq!(
        beeps.len(),
        1,
        "exactly one line of the program makes a sound: {beeps:?}"
    );

    // ⚠ And the sound is the program's own. `MessageBeep` was the mechanism until the acceptance
    // by ear of stage Э21, and the user rejected the system tones: borrowing them makes a
    // keystroke sound like an error dialog. A return to them would be a return of the defect.
    let system = code_lines_with(product, "MessageBeep");

    assert!(
        system.is_empty(),
        "the system beep is not the sound of this program any more: {system:?}"
    );

    let callers = code_lines_with(product, "sound_press(");

    // ⚠ **Three → four by task T-42-6.** The fourth is `sound_refusal`, the narrow door the
    // settings window calls when it refuses the ninth tick of the cycle list (finding Н112): it
    // takes no argument, chooses no tone, and runs on the **UI thread** — inside the modal call
    // of the dialog, which is the thread the other two arms run on as well. The sentence this
    // test holds is therefore unchanged in substance: nothing on the hook path and nothing on
    // the input path makes a sound. The number moved because a window learned to speak, not
    // because the rule moved.
    assert_eq!(
        callers.len(),
        4,
        "the production beeper is reached from its definition, from the two arms of the UI \
         thread's window procedure and from the refusal door of the settings window, and from \
         nowhere else: {callers:?}"
    );
}

// ---------------------------------------------------------------------------------------
// Task T-13-13 — the ceiling of `[replacement] inter_event_delay_ms`, measured on the packet
// ---------------------------------------------------------------------------------------

/// An [`Environment`] whose `pause` is the real `thread::sleep`, and which does nothing else.
///
/// [`Bench`] writes the pause down instead of taking it, which is what makes the *count* and the
/// *order* of FR-44 observable; this takes it, which is what makes the count worth anything. One
/// is the model and the other is the calibration of it — see
/// [`a_six_letter_word_at_the_ceiling_of_fr44_costs_seconds_and_not_weeks`].
struct SleepingBench {
    /// Pauses actually slept through.
    pauses: usize,
}

impl Environment for SleepingBench {
    fn held(&mut self) -> Modifiers {
        Modifiers::NONE
    }

    fn send(&mut self, events: &[INPUT]) -> u32 {
        u32::try_from(events.len()).unwrap_or(u32::MAX)
    }

    fn pause(&mut self, delay_ms: u32) {
        self.pauses += 1;
        std::thread::sleep(std::time::Duration::from_millis(u64::from(delay_ms)));
    }

    fn switch_layout(&mut self) {}
}

/// The pauses of `log`, checked to be `delay_ms` every one of them, as one total.
fn total_pause(log: &[Step], delay_ms: u32) -> std::time::Duration {
    let millis: u64 = log
        .iter()
        .map(|step| match step {
            Step::Pause(asked) => {
                assert_eq!(*asked, delay_ms, "every pause is the configured one");
                u64::from(*asked)
            }
            _ => 0,
        })
        .sum();

    std::time::Duration::from_millis(millis)
}

/// ⭐ **Task T-13-13.** A six-letter word replaced at the ceiling of FR-44 costs **seconds**; the
/// same word at the value a hand-edited file could carry before this repair cost **weeks**.
///
/// # What the number is, and why it is measured here
///
/// The audit of 2026-08-24 put the arithmetic in one line — «замена слова из шести букв методом
/// backspace — это ~23 паузы» — and the whole finding rests on it: the pause of FR-44 is taken on
/// the input thread, the thread the `WH_KEYBOARD_LL` hook and the watchdog live on, so the total
/// is the length of time the keyboard of the machine is unattended. This asserts the count against
/// the packet the requirement actually builds rather than against that sentence.
///
/// `backspace` (FR-41): six characters are six `Backspace` down+up pairs and six code units as
/// down+up pairs — twenty-four events, one portion each, and a pause **between** portions, so
/// twenty-three of them. At [`inject::MAX_INTER_EVENT_DELAY_MS`] that is 23 × 250 ms — five and
/// three-quarter seconds. `selection` (FR-42) adds the two `Shift` events of the bracket:
/// twenty-six events, twenty-five pauses, six and a quarter seconds.
///
/// ⚠ **Two hundred and fifty since task T-103-4** — решение 180.1: the reference of Microsoft
/// gives a low-level hook no more than 1000 ms since Windows 10 1709, and a ceiling of a thousand
/// was one gap equal to the whole of it. Until then the ceiling was the thousand of ТЗ-Э13 and the
/// totals twenty-three and twenty-five seconds.
///
/// # Why the total is modelled and one run is real
///
/// A test that really slept six seconds would prove six seconds and cost every future run of the
/// battery six seconds to re-prove arithmetic. So the count and the
/// value of every pause come off the log of [`Bench`] — the seam FR-44 was built against — and a
/// second run of the very same packet through [`SleepingBench`], at a fraction of the ceiling,
/// pays the pauses for real and shows that the model and the machine agree about how many there
/// are. The ceiling figure is that same count at the ceiling.
#[test]
fn a_six_letter_word_at_the_ceiling_of_fr44_costs_seconds_and_not_weeks() {
    let ceiling = inject::MAX_INTER_EVENT_DELAY_MS;

    assert_eq!(
        ceiling, 250,
        "решение 180.1 fixes the ceiling of inter_event_delay_ms at two hundred and fifty \
         milliseconds — a quarter of the 1000 ms the system allows a hook since Windows 10 1709"
    );

    // FR-41, the `backspace` packet.
    let mut bench = Bench::new();
    let outcome = inject::replace_in(&mut bench, &ghbdtn(), &russian(), ceiling).expect("sized");

    assert_eq!(outcome.erased, 6, "six characters on the screen");
    assert_eq!(outcome.typed, 6, "six code units back");
    assert_eq!(outcome.replacement.requested, 24, "twenty-four events");
    assert_eq!(outcome.replacement.calls, 24, "one portion per event");

    let backspace = total_pause(&bench.log, ceiling);
    let backspace_pauses = bench
        .log
        .iter()
        .filter(|step| matches!(step, Step::Pause(_)))
        .count();

    assert_eq!(backspace_pauses, 23, "between twenty-four portions");
    println!("backspace, six letters at the ceiling: {backspace:?}");

    // FR-42, the compatibility packet — the same six letters through the other mode.
    let mut bench = Bench::new();
    let outcome = inject::replace_in_with(
        &mut bench,
        &ghbdtn(),
        &russian(),
        inject::OnScreen::as_typed(&ghbdtn()),
        ceiling,
        ReplacementMethod::Selection,
    )
    .expect("sized");

    assert_eq!(outcome.replacement.requested, 26, "two Shift events more");

    let selection = total_pause(&bench.log, ceiling);
    println!("selection, six letters at the ceiling: {selection:?}");

    // **Seconds.** Not thirty milliseconds — a pause above zero is the explicit trade of NFR-09
    // that FR-44 exists to offer — but a wait a person sits through rather than a machine they
    // restart, which is the whole of what the ceiling buys. The arithmetic of решение 180.1:
    // twenty-three and twenty-five gaps of a quarter of a second each.
    assert_eq!(
        backspace,
        std::time::Duration::from_millis(23 * 250),
        "backspace: twenty-three pauses at the ceiling"
    );
    assert_eq!(
        selection,
        std::time::Duration::from_millis(25 * 250),
        "selection: twenty-five pauses at the ceiling"
    );
    assert!(
        backspace <= std::time::Duration::from_secs(30)
            && selection <= std::time::Duration::from_secs(30),
        "the ceiling must keep a six-letter word inside seconds: {backspace:?} / {selection:?}"
    );

    // And what the same packet cost before the ceiling existed, from the value a `u32` field in a
    // hand-edited file can hold. Days, not seconds — this is the defect, in the same unit.
    let unbounded = std::time::Duration::from_millis(23 * u64::from(u32::MAX));
    println!(
        "backspace, six letters at u32::MAX: {} days",
        unbounded.as_secs() / 86_400
    );
    assert!(
        unbounded > std::time::Duration::from_secs(1_000 * 86_400),
        "the value the file could carry is over a thousand days of frozen keyboard"
    );

    // The calibration: the same packet, the same count of pauses, actually slept through — at a
    // two-hundred-and-fiftieth of the ceiling, one millisecond, so that the battery pays
    // milliseconds to check a model that answers in seconds.
    let sampled = ceiling / 250;
    let mut sleeper = SleepingBench { pauses: 0 };
    let started = std::time::Instant::now();
    inject::replace_in(&mut sleeper, &ghbdtn(), &russian(), sampled).expect("sized");
    let elapsed = started.elapsed();

    println!("the same packet at {sampled} ms, really slept: {elapsed:?}");

    assert_eq!(
        sleeper.pauses, backspace_pauses,
        "the model and the machine count the same pauses"
    );
    assert!(
        elapsed >= std::time::Duration::from_millis(23 * u64::from(sampled)),
        "every pause was really taken: {elapsed:?}"
    );
}

// ---------------------------------------------------------------------------------------
// Points 22 and 23 — the end-to-end path, into a window this file owns
// ---------------------------------------------------------------------------------------

/// Everything the two behavioural checks need from Win32, and the fence around it.
///
/// Separated into a module of its own so that the imports it needs are not in scope for any
/// other test in this file: nothing above may reach a `SendInput`.
mod behavioural {
    use super::{GHBDTN, Recorder, buffer};
    use std::sync::{Mutex, MutexGuard};

    use lang_switcher::convert;
    use lang_switcher::hook::{Edge, INJECTED_SIGNATURE, KeyEvent};
    use lang_switcher::inject::{self, Modifiers};
    use lang_switcher::settings::ReplacementMethod;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SetFocus,
        VIRTUAL_KEY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, CreateWindowExW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
        GetWindowTextW, GetWindowThreadProcessId, MSG, PM_REMOVE, PeekMessageW, SW_SHOW,
        SetForegroundWindow, ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CHAR,
        WM_KEYDOWN, WS_BORDER, WS_POPUP, WS_VISIBLE,
    };
    use windows::core::{PCWSTR, w};

    /// `ES_MULTILINE | ES_AUTOVSCROLL` — the styles of a plain text box.
    const EDIT_STYLES: u32 = 0x0004 | 0x0040;

    /// Virtual key of the `A` key. There is no constant for the letter keys in the `windows`
    /// crate because the codes are the ASCII capitals themselves.
    const VK_A: VIRTUAL_KEY = VIRTUAL_KEY(0x41);

    /// The pause of FR-44 point 24 runs with, in milliseconds.
    ///
    /// Small on purpose: twenty events at this pause is under a tenth of a second, and what the
    /// check is about is that a portioned packet still arrives in order, not how long it takes.
    const POINT_24_PAUSE_MS: u32 = 2;

    /// How many attempts the window is given to become the foreground one before the test gives
    /// up. At the 50 ms pause of `open_foreground_window` this is about five seconds.
    const FOREGROUND_ATTEMPTS: u32 = 100;

    /// Only one of these tests may hold the foreground at a time.
    ///
    /// ⚠ **The second half of the §4.1а debt, and it is not about `SetForegroundWindow` at all.**
    /// `cargo test` runs the test functions **in parallel**. Five of them each create a window
    /// and each wait for *their own* to become foreground; they were competing with one another,
    /// and the winner took the synthetic input meant for all five. Measured: with the foreground
    /// finally being won reliably but without this lock, three tests passed and two read an empty
    /// window — `left: ""`, `right: "ghbdtn"` — because their keystrokes had gone to a sibling's
    /// window.
    ///
    /// The fence inside [`open_foreground_window`] cannot fix that on its own: it proves our
    /// window is foreground at the moment it returns, and a sibling can take the foreground in
    /// the gap between that moment and the `SendInput` in the test body. So the lock is held by
    /// [`TestWindow`] itself and released only when the window is dropped — that is, at the end
    /// of the test body, after the last send and the last read.
    static FOREGROUND: Mutex<()> = Mutex::new(());

    /// A window this test owns, destroyed when the value is dropped.
    ///
    /// Carries the [`FOREGROUND`] guard so that the whole test — asking for the foreground,
    /// sending, and reading back — is serialised against the other four.
    struct TestWindow {
        handle: HWND,
        /// Held, never read: dropping it at the end of the test is the entire purpose.
        _foreground: MutexGuard<'static, ()>,
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            // SAFETY: the handle came from a successful `CreateWindowExW` on this thread and is
            // destroyed exactly once — the type is neither `Copy` nor `Clone`. `DestroyWindow`
            // requires the calling thread to have created the window, and it did.
            let _ = unsafe { DestroyWindow(self.handle) };
        }
    }

    /// `Shift` is released however the test ends, panic included.
    ///
    /// A test that left `Shift` down would leave the machine's keyboard in that state for the
    /// person running it, which is the one failure mode of point 23 that must not be possible.
    struct ShiftGuard;

    impl Drop for ShiftGuard {
        fn drop(&mut self) {
            let mut events = [INPUT::default(); 1];

            if let Ok(len) = inject::build_release(Modifiers::LEFT_SHIFT, &mut events) {
                inject::dispatch(&events[..len], 0);
            }
        }
    }

    /// Creates the window, shows it and waits for it to become the foreground one.
    ///
    /// ⚠ **This is the fence.** Every `SendInput` in this module happens after this function
    /// has returned, and it only returns once `GetForegroundWindow` has answered with our own
    /// window. If the window never becomes foreground the test fails here, having sent nothing.
    fn open_foreground_window() -> TestWindow {
        // Taken before the window exists, so that two tests never even have windows up at the
        // same time. A panicking test poisons the lock; its result is still a usable guard, and
        // failing every later test because an earlier one failed would hide the real cause.
        let guard = FOREGROUND
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        // SAFETY: `EDIT` is a system window class that exists in every process; the window name
        // is null, which asks for empty content; no parent, no menu, no module handle and no
        // creation parameter are passed, which is the documented way to ask for a top-level
        // window with nothing of ours behind it.
        let handle = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                PCWSTR::null(),
                WINDOW_STYLE(EDIT_STYLES) | WS_POPUP | WS_VISIBLE | WS_BORDER,
                200,
                200,
                420,
                120,
                None,
                None,
                None,
                None,
            )
        }
        .expect("the EDIT class is registered in every process");

        let window = TestWindow {
            handle,
            _foreground: guard,
        };

        // SAFETY: `handle` is the live window this frame owns. Both calls take it by value and
        // touch no memory of ours; the returned `BOOL`s are deliberately not treated as fatal —
        // the loop below is what decides.
        unsafe {
            let _ = ShowWindow(handle, SW_SHOW);
            let _ = SetFocus(Some(handle));
        }

        for _ in 0..FOREGROUND_ATTEMPTS {
            ask_for_foreground(handle);
            pump();

            // SAFETY: takes no arguments, returns a handle by value, touches no memory of ours.
            if unsafe { GetForegroundWindow() } == handle {
                return window;
            }

            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        panic!(
            "the test window did not become the foreground window; nothing was sent, which is \
             the point of this check"
        );
    }

    /// Asks the system to put our own window in front — **task T-04-3, debt §4.1а of `STATE.md`**.
    ///
    /// # Why this is not `SetForegroundWindow` alone any more
    ///
    /// These five tests used to ask with `SetForegroundWindow` and nothing else, and they passed
    /// early in a session and stopped passing later on the very same commit. Rake 3 of §2 of
    /// `TOOLCHAIN.md` names the cause: **Windows ignores `SetForegroundWindow` from a process
    /// that is not itself in the foreground.** Not an error — ignored, and only sometimes,
    /// depending on whether the desktop happens to be willing to hand focus over.
    ///
    /// The acceptance bench of task T-04-3 hit the same wall and settled it with
    /// `WScript.Shell.AppActivate` by process id, which goes through the shell's own foreground
    /// arbitration instead of around it. That is the technique these tests are moved onto, and
    /// this function is the whole of the change: **what the five tests check is untouched.**
    ///
    /// # Why not `AppActivate` itself, letter for letter
    ///
    /// It was tried here first, and it does not work **for this window**: `AppActivate` locates
    /// a window by process id or by title, and the window these tests create is a `WS_POPUP`
    /// `EDIT` control with **no title at all**. Measured — the five tests still failed on the
    /// same line, single-threaded, with `AppActivate` being called: it had nothing to find.
    ///
    /// So the bench's *mechanism* does not transfer, but the bench's *lesson* does, and the
    /// lesson is the part that matters. The bench drives **other** processes, where the only way
    /// in is the shell's arbitration. A test drives **its own** window, where the documented way
    /// past the foreground lock is to attach this thread's input queue to the queue of whichever
    /// thread currently owns the foreground: while the two are attached they share foreground
    /// rights, `SetForegroundWindow` stops being ignored, and the attachment is undone
    /// immediately afterwards. No child process, no PowerShell, and it works from a background
    /// process — which is exactly what `SetForegroundWindow` alone would not do.
    ///
    /// ⚠ **The half that actually decides is not here but in the caller:** the loop waits for
    /// `GetForegroundWindow` to answer with our window and refuses to send anything until it
    /// does. Asking better without checking the answer would leave the same race that §4.1а
    /// recorded.
    fn ask_for_foreground(handle: HWND) {
        // SAFETY: `GetForegroundWindow` takes no arguments and returns a handle by value.
        let foreground = unsafe { GetForegroundWindow() };

        // SAFETY: `foreground` may be null, which `GetWindowThreadProcessId` answers with zero —
        // examined below. `None` for the optional out-parameter asks only for the thread id.
        let owner = unsafe { GetWindowThreadProcessId(foreground, None) };
        // SAFETY: takes no arguments, returns this thread's id.
        let ours = unsafe { GetCurrentThreadId() };

        // Attaching a thread to itself is an error, and a zero owner means there is no
        // foreground window at this instant — in both cases the plain call below is all there is.
        let attached = owner != 0 && owner != ours;

        if attached {
            // SAFETY: both ids name live threads — ours by construction, the other one obtained
            // from the current foreground window a moment ago. A failed attach is not fatal: the
            // call below is then simply the unprivileged attempt, and the caller re-reads the
            // fact either way.
            unsafe {
                let _ = AttachThreadInput(ours, owner, true);
            }
        }

        // SAFETY: `handle` is the live window the caller owns. Both calls take it by value and
        // touch no memory of ours; their `BOOL`s are deliberately not fatal — the caller re-reads
        // `GetForegroundWindow`, which is the only thing the next `SendInput` depends on.
        unsafe {
            let _ = BringWindowToTop(handle);
            let _ = SetForegroundWindow(handle);
        }

        if attached {
            // SAFETY: undoes exactly the attachment made above, with the same two ids. Leaving
            // input queues attached would make this thread share the fate of another one.
            unsafe {
                let _ = AttachThreadInput(ours, owner, false);
            }
        }
    }

    /// Runs this thread's message queue dry, translating key messages into characters.
    ///
    /// `TranslateMessage` is required and not decoration: a `KEYEVENTF_UNICODE` event arrives as
    /// `WM_KEYDOWN` with `VK_PACKET`, and it is `TranslateMessage` that turns it into the
    /// `WM_CHAR` an `EDIT` control inserts.
    fn pump() {
        let mut message = MSG::default();

        loop {
            // SAFETY: `message` is a live, properly aligned `MSG` owned by this frame for the
            // whole call and is the only buffer written to. `None` for the window filter asks
            // for every message of this thread; the two zero filters mean "no range filter".
            let present = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) };

            if !present.as_bool() {
                return;
            }

            // SAFETY: `message` was filled by the `PeekMessageW` above and is read, not written,
            // by both calls.
            unsafe {
                let _ = TranslateMessage(&message);
                let _ = DispatchMessageW(&message);
            }
        }
    }

    /// The text of the window, as the control holds it now.
    fn window_text(window: &TestWindow) -> String {
        let mut buffer = [0u16; 256];

        // SAFETY: `window.handle` is the live window this frame owns and `buffer` is a live,
        // properly aligned array owned by this frame; the call is given its true length and writes no
        // more than that, NUL included. The return value is the length written, which is what
        // bounds the slice below.
        let written = unsafe { GetWindowTextW(window.handle, &mut buffer) };

        String::from_utf16_lossy(&buffer[..written.max(0) as usize])
    }

    /// Types `text` into the foreground window and records the same six strokes into the buffer.
    ///
    /// The typing goes through this task's own `KEYEVENTF_UNICODE` builder rather than through
    /// virtual keys, and deliberately: a virtual key produces whatever the *machine's* current
    /// layout says it does, so a run on a machine sitting in Russian would have typed `тщдвшт`
    /// and the test would have been measuring the tester's layout instead of this module. What
    /// is under test is the replacement, and the replacement needs the text on the screen and
    /// the strokes in the buffer to agree — which is exactly what this function establishes.
    fn type_ghbdtn(text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        // Sized from the module's own arithmetic and not from the number of code units: a unit
        // is a down and an up (task T-10-4), and a hand-written length here would refuse the
        // packet rather than fail an assertion.
        let mut events = vec![INPUT::default(); inject::replacement_events(0, units.len())];

        let len = inject::build_replacement(0, &units, &mut events).expect("sized");
        inject::dispatch(&events[..len], 0);

        pump();

        for &scan in &GHBDTN {
            buffer::record(KeyEvent {
                vk: 0,
                edge: Edge::Down,
                extra_info: 0,
                scan,
                flags: 0,
                time: 0,
            });
        }
    }

    /// The replacement mode and the pause of FR-44 go back to the defaults of section 7 however
    /// a check ends, panic included.
    ///
    /// Both are process-wide state that `on_hotkey` reads, and a check that left either changed
    /// would be the next check's environment — and, with `--ignored --test-threads=1`, the next
    /// check is the one that runs the mode of task T-04-1.
    struct ModeGuard;

    impl Drop for ModeGuard {
        fn drop(&mut self) {
            inject::set_replacement_method(ReplacementMethod::Backspace);
            inject::set_inter_event_delay_ms(0);
        }
    }

    /// One keyboard `INPUT` for a virtual key, carrying the signature of FR-03.
    ///
    /// The only place in this file that assembles an `INPUT` instead of asking module `inject`
    /// for one, and it exists for a single check: point 26 asks whether `Shift` is stuck, and a
    /// `KEYEVENTF_UNICODE` event cannot answer that. Such an event carries its character
    /// literally and would look identical with `Shift` welded down; only a **virtual** key, whose
    /// meaning the receiving application derives from the modifier state, can be asked.
    fn vk_event(vk: VIRTUAL_KEY, up: bool) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: if up {
                        KEYEVENTF_KEYUP
                    } else {
                        KEYBD_EVENT_FLAGS(0)
                    },
                    time: 0,
                    dwExtraInfo: INJECTED_SIGNATURE,
                },
            },
        }
    }

    /// **Point 26.** Presses one ordinary letter key and answers whether what appeared in the
    /// window is lower case — that is, whether `Shift` is stuck down after the replacement.
    ///
    /// "Lower case" and not "the letter `a`" because the answer depends on the layout the
    /// machine happens to be sitting in: `VK_A` reads `a` in US and `ф` in Russian, and both are
    /// lower case, which is the whole of what is being asked.
    fn an_ordinary_key_gives_a_lower_case_letter(window: &TestWindow) -> bool {
        let before = window_text(window).chars().count();

        inject::dispatch(&[vk_event(VK_A, false), vk_event(VK_A, true)], 0);
        pump();

        let after = window_text(window);

        after.chars().count() > before && after.chars().skip(before).all(|ch| !ch.is_uppercase())
    }

    /// Installs a typing buffer holding the hardwired FR-25 cache, recording under US.
    fn install_buffer() {
        buffer::install_recorder(Recorder::with_capacity(64));

        buffer::with(|recorder| {
            recorder.set_cache(convert::fallback_cache());
            recorder.set_active_layout(convert::FALLBACK_US);
        });
    }

    /// **Point 22.** `ghbdtn` typed into a window this test owns, replaced, and read back.
    #[test]
    #[ignore = "sends synthetic input; run with --ignored --test-threads=1"]
    fn ghbdtn_becomes_privet_in_our_own_window() {
        let window = open_foreground_window();

        install_buffer();
        type_ghbdtn("ghbdtn");

        assert_eq!(window_text(&window), "ghbdtn", "the run to be replaced");

        let outcome = inject::on_hotkey().expect("the buffer holds six strokes under US");
        pump();

        assert_eq!(outcome.erased, 6);
        assert_eq!(outcome.typed, 6);
        assert_eq!(window_text(&window), "привет");

        buffer::uninstall();
    }

    /// **Task T-10-6 — what the system really delivers for one packet of FR-41.**
    ///
    /// The other half of the separating measurement of that task. The channel says the product
    /// builds six *distinct* character events; this says what arrives at the far end when the
    /// application does **not** retrieve a single message until the whole packet has been
    /// injected — the state a busy application is in, and the state the collapse happens in.
    ///
    /// The queue is left to fill for eighty milliseconds and then drained by hand, and the
    /// messages are examined rather than the text: six separate `WM_KEYDOWN` of `VK_PACKET`, each
    /// with **repeat count 1**, and six `WM_CHAR` carrying six **different** characters. That is
    /// what rules out the reading the shape of the defect suggests first — that Windows merges a
    /// run of injected characters into one message with a repeat count, which an application
    /// honouring that count would render as N copies of one character.
    ///
    /// ⚠ It asserts the message stream and not merely the final text: the text alone would pass
    /// on a queue that had merged and been un-merged by the control.
    #[test]
    #[ignore = "sends synthetic input; run with --ignored --test-threads=1"]
    fn a_stalled_queue_still_receives_every_character_separately() {
        let window = open_foreground_window();

        install_buffer();
        type_ghbdtn("ghbdtn");
        assert_eq!(window_text(&window), "ghbdtn", "the run to be replaced");

        let units: Vec<u16> = EXPECTED_UNITS.to_vec();
        let mut events = vec![INPUT::default(); inject::replacement_events(6, units.len())];
        let len = inject::build_replacement(6, &units, &mut events).expect("sized");
        inject::dispatch(&events[..len], 0);

        // Not a wait on a condition and deliberately so: the condition **is** the delay. Nothing
        // is retrieved until the whole packet is certainly injected, because the question is what
        // a queue that filled up before anybody looked at it holds.
        std::thread::sleep(std::time::Duration::from_millis(80));

        let mut message = MSG::default();
        let mut characters = Vec::new();
        let mut packets = Vec::new();

        loop {
            // SAFETY: `message` is a live, properly aligned `MSG` owned by this frame and the only
            // buffer written to; `None` asks for every message of this thread.
            let present = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) };
            if !present.as_bool() {
                break;
            }

            let repeat = (message.lParam.0 as u32) & 0xFFFF;
            match message.message {
                WM_KEYDOWN if message.wParam.0 == VK_PACKET => packets.push(repeat),
                WM_CHAR if repeat == 1 && message.wParam.0 > 0x20 => {
                    characters.push(message.wParam.0 as u16);
                }
                _ => {}
            }

            // SAFETY: `message` was filled by the `PeekMessageW` above and is read, not written.
            unsafe {
                let _ = TranslateMessage(&message);
                let _ = DispatchMessageW(&message);
            }
        }

        assert_eq!(
            packets,
            vec![1; units.len()],
            "one WM_KEYDOWN of VK_PACKET per code unit, none of them a repeat"
        );
        assert_eq!(
            characters, units,
            "and the characters arrive whole and in order, however long the queue stood"
        );
        assert_eq!(window_text(&window), "привет");

        buffer::uninstall();
    }

    /// `VK_PACKET` — the virtual key `KEYEVENTF_UNICODE` arrives as.
    const VK_PACKET: usize = 0x00E7;

    /// `привет` in UTF-16, which is what the packet of the check above carries.
    const EXPECTED_UNITS: [u16; 6] = [0x043F, 0x0440, 0x0438, 0x0432, 0x0435, 0x0442];

    /// **Task T-10-6 — four presses in a row, in a window this test owns.**
    ///
    /// The defect the user found is a press whose result is six copies of the **last** character
    /// of the text that should have appeared: `nnnnnn` for `ghbdtn`, `тттттт` for `привет`. The
    /// bench reproduces it in Notepad, and the channel of SEC-04a says the packet the product
    /// built on those very presses carried six **distinct** code units — so what this check is
    /// for is the other end: a plain `EDIT`, driven by the same `on_hotkey`, with the message
    /// queue pumped by this thread between presses.
    ///
    /// Every press is asserted, not only the last: the collapse is intermittent, and a check that
    /// looked at the end state alone would pass on a run in which press 2 collapsed and press 3
    /// put the right text back.
    #[test]
    #[ignore = "sends synthetic input and switches the layout; run with --ignored --test-threads=1"]
    fn four_presses_in_a_row_alternate_and_never_collapse() {
        let window = open_foreground_window();

        install_buffer();
        type_ghbdtn("ghbdtn");

        assert_eq!(window_text(&window), "ghbdtn", "the run to be replaced");

        let expected = ["привет", "ghbdtn", "привет", "ghbdtn"];
        let mut seen = Vec::new();

        for press in 1..=expected.len() {
            let outcome = inject::on_hotkey()
                .unwrap_or_else(|| panic!("press {press}: the buffer still holds six strokes"));
            pump();

            seen.push((outcome.erased, outcome.typed, window_text(&window)));
        }

        for (index, want) in expected.iter().enumerate() {
            let (erased, typed, shown) = &seen[index];
            assert_eq!(
                (*erased, *typed),
                (6, 6),
                "press {}: FR-41 erases as many characters as it types back; whole run {seen:?}",
                index + 1
            );
            assert_eq!(
                shown,
                want,
                "press {}: the alternation of FR-33 over a cycle of two; whole run {seen:?}",
                index + 1
            );
        }

        buffer::uninstall();
    }

    /// **Point 23.** The same, with `Shift` physically held — the case FR-40 step 3 exists for.
    #[test]
    #[ignore = "sends synthetic input and holds Shift; run with --ignored --test-threads=1"]
    fn a_held_shift_does_not_turn_the_replacement_into_a_selection() {
        let window = open_foreground_window();

        install_buffer();
        type_ghbdtn("ghbdtn");

        assert_eq!(window_text(&window), "ghbdtn");

        // Down goes `Shift`, and it comes back up however this test ends.
        let _guard = ShiftGuard;
        let mut events = [INPUT::default(); 1];
        let len = inject::build_restore(Modifiers::LEFT_SHIFT, &mut events).expect("one key");
        inject::dispatch(&events[..len], 0);
        pump();

        assert!(
            inject::held_modifiers().contains(Modifiers::LEFT_SHIFT),
            "the precondition of this check is that Shift really is held"
        );

        let outcome = inject::on_hotkey().expect("the buffer holds six strokes under US");
        pump();

        assert!(
            outcome.released.contains(Modifiers::LEFT_SHIFT),
            "FR-40 step 3: the held Shift was released before the replacement"
        );
        assert_eq!(
            window_text(&window),
            "привет",
            "not a selection, and not ПРИВЕТ"
        );

        buffer::uninstall();
    }

    // -----------------------------------------------------------------------------------
    // Task T-04-2 — points 22, 23, 24 and 26 in the compatibility mode of FR-42
    // -----------------------------------------------------------------------------------

    /// **Point 22, and point 26.** The compatibility mode of FR-42 end to end, in a window this
    /// test owns: `ghbdtn` typed, the hotkey path run, `привет` read back — and no `Shift` left
    /// stuck by the selection.
    ///
    /// This drives `inject::on_hotkey`, the very function `app::window_proc` calls, with the
    /// mode published exactly as the UI thread publishes it. Nothing is faked but the
    /// configuration source.
    #[test]
    #[ignore = "sends synthetic input; run with --ignored --test-threads=1"]
    fn ghbdtn_becomes_privet_through_a_selection() {
        let window = open_foreground_window();

        install_buffer();
        type_ghbdtn("ghbdtn");

        assert_eq!(window_text(&window), "ghbdtn", "the run to be replaced");

        let _mode = ModeGuard;
        inject::set_replacement_method(ReplacementMethod::Selection);

        let outcome = inject::on_hotkey().expect("the buffer holds six strokes under US");
        pump();

        assert_eq!(outcome.erased, 6);
        assert_eq!(outcome.typed, 6);
        assert_eq!(window_text(&window), "привет");

        // **Point 26.** The `Shift` the selection pressed itself is up again, both by the
        // desktop's own account and by what an ordinary key now produces.
        let held = inject::held_modifiers();
        assert!(
            !held.contains(Modifiers::LEFT_SHIFT),
            "no Shift is stuck down"
        );
        assert!(!held.contains(Modifiers::RIGHT_SHIFT));
        assert!(
            an_ordinary_key_gives_a_lower_case_letter(&window),
            "point 26: ordinary typing gives lower-case letters after the replacement"
        );

        buffer::uninstall();
    }

    /// **Point 23 in the compatibility mode.** The user is holding `Shift` — the very key the
    /// selection is about to press itself — and the result is still the replacement.
    ///
    /// The two ways this can go wrong are both asserted against: `ПРИВЕТ` would mean the user's
    /// `Shift` was still down when the characters went out, and a window still reading `ghbdtn`
    /// would mean the insertion extended the selection instead of replacing it.
    #[test]
    #[ignore = "sends synthetic input and holds Shift; run with --ignored --test-threads=1"]
    fn a_held_shift_does_not_turn_the_selection_into_capitals() {
        let window = open_foreground_window();

        install_buffer();
        type_ghbdtn("ghbdtn");

        assert_eq!(window_text(&window), "ghbdtn");

        let _mode = ModeGuard;
        inject::set_replacement_method(ReplacementMethod::Selection);

        // Down goes `Shift`, and it comes back up however this test ends.
        let _guard = ShiftGuard;
        let mut events = [INPUT::default(); 1];
        let len = inject::build_restore(Modifiers::LEFT_SHIFT, &mut events).expect("one key");
        inject::dispatch(&events[..len], 0);
        pump();

        assert!(
            inject::held_modifiers().contains(Modifiers::LEFT_SHIFT),
            "the precondition of this check is that Shift really is held"
        );

        let outcome = inject::on_hotkey().expect("the buffer holds six strokes under US");
        pump();

        assert!(
            outcome.released.contains(Modifiers::LEFT_SHIFT),
            "FR-40 step 3: the user's Shift was released before the selection"
        );
        assert_eq!(
            window_text(&window),
            "привет",
            "not ПРИВЕТ, and not a selection left standing"
        );

        buffer::uninstall();
    }

    /// **Point 24.** The compatibility mode with the pause of FR-44 above zero: the same text,
    /// in the same order, only slower — and the selection is not torn by the pauses.
    #[test]
    #[ignore = "sends synthetic input; run with --ignored --test-threads=1"]
    fn a_selection_survives_the_pause_of_fr44() {
        let window = open_foreground_window();

        install_buffer();
        type_ghbdtn("ghbdtn");

        assert_eq!(window_text(&window), "ghbdtn");

        let _mode = ModeGuard;
        inject::set_replacement_method(ReplacementMethod::Selection);
        inject::set_inter_event_delay_ms(POINT_24_PAUSE_MS);

        let outcome = inject::on_hotkey().expect("the buffer holds six strokes under US");
        pump();

        // Twenty-six events, twenty-six calls: the packet really was portioned, which is what
        // makes the result below a statement about FR-44 and not about FR-41 again. Fourteen of
        // them are the selection (Shift, six arrows down and up, Shift) and twelve are the six
        // characters, each a down and an up.
        assert_eq!(
            outcome.replacement.calls,
            inject::selection_events(6, 6),
            "FR-44: portions, not one call"
        );
        assert!(outcome.replacement.is_complete());
        assert_eq!(window_text(&window), "привет");

        assert!(
            !inject::held_modifiers().contains(Modifiers::LEFT_SHIFT),
            "the Shift of the selection is up even when the packet was portioned"
        );

        buffer::uninstall();
    }
}

// -------------------------------------------------------------------------------------
// Task T-93-3, вопрос 157, посылка П5 — the menu mask of a hotkey with `Alt`
// -------------------------------------------------------------------------------------

/// **The mask is two events of the unassigned key 0x07 — a press and a release, signed — and only
/// for a set with `Alt`.** Of `Alt+F12` an application sees `Alt` down and `Alt` up (FR-95 took
/// the `F12`), which is a lone `Alt` and takes the window into its menu; the mask between the two
/// makes the `Alt` a used one. A hotkey without `Alt` sends nothing at all.
#[test]
fn the_menu_mask_is_a_signed_press_and_release_of_0x07_and_only_for_alt() {
    use lang_switcher::hook::{MOD_ALT, MOD_CTRL, MOD_SHIFT};

    for set in [0, MOD_CTRL, MOD_SHIFT, MOD_CTRL | MOD_SHIFT] {
        assert!(
            inject::menu_mask(set).is_none(),
            "a hotkey without Alt sends no mask ({set:#05b})"
        );
    }

    for set in [
        MOD_ALT,
        MOD_CTRL | MOD_ALT,
        MOD_ALT | MOD_SHIFT,
        MOD_CTRL | MOD_ALT | MOD_SHIFT,
    ] {
        let events = inject::menu_mask(set).expect("a hotkey with Alt sends the mask");
        let keys: Vec<_> = events
            .iter()
            .map(|event| inject::keyboard(event).expect("a keyboard event"))
            .collect();

        assert_eq!(keys.len(), 2, "a press and a release ({set:#05b})");
        assert_eq!(keys[0].wVk, VIRTUAL_KEY(inject::MENU_MASK_VK));
        assert_eq!(keys[1].wVk, VIRTUAL_KEY(inject::MENU_MASK_VK));
        assert_eq!(keys[0].dwFlags.0 & KEYEVENTF_KEYUP.0, 0, "the press first");
        assert_ne!(keys[1].dwFlags.0 & KEYEVENTF_KEYUP.0, 0, "then the release");

        for key in &keys {
            assert_eq!(
                key.dwExtraInfo, INJECTED_SIGNATURE,
                "FR-03: the mask carries the signature, so the hook passes it and the buffer never \
                 records it"
            );
        }
    }

    assert_eq!(
        inject::MENU_MASK_VK,
        0x07,
        "the unassigned key of the measurement"
    );
}

/// **The mask goes out first** — the input window answers `WM_APP_HOTKEY` with the mask before
/// it chooses a path for the press: the person still holds `Alt` at that moment, and the release of
/// step 3 of FR-40, the `Ctrl+C` of the selection path and the hand letting go all come after it.
///
/// Read off `src\app.rs`: in the window procedure the call stands between the line that names the
/// hotkey and the gate of the selection path. Controls: the order reversed in a copy is seen.
#[test]
fn the_input_window_sends_the_menu_mask_before_it_chooses_a_path() {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("app.rs"),
    )
    .expect("src/app.rs must be readable")
    .replace("\r\n", "\n");

    let order = |text: &str| -> Option<(usize, usize, usize)> {
        let hotkey = text.find("let hotkey = message == crate::hook::WM_APP_HOTKEY;")?;
        let mask = text.find("crate::inject::send_menu_mask();")?;
        let path = text.find("crate::selection::wants_selection_path()")?;
        Some((hotkey, mask, path))
    };

    let (hotkey, mask, path) = order(&source).expect("all three lines are in src/app.rs");

    assert!(
        hotkey < mask && mask < path,
        "the mask is sent after the hotkey is named ({hotkey}) and before the path is chosen \
         ({path}), at {mask}"
    );
    assert_eq!(
        source.matches("crate::inject::send_menu_mask();").count(),
        1,
        "one place sends the mask"
    );

    // Control: a copy with the mask moved below the gate must be caught.
    let moved = source
        .replacen("crate::inject::send_menu_mask();", "", 1)
        .replacen(
            "crate::selection::wants_selection_path()",
            "crate::selection::wants_selection_path() && { crate::inject::send_menu_mask(); true }",
            1,
        );
    let (_, mask, path) = order(&moved).expect("the control keeps the three lines");
    assert!(
        mask > path,
        "the sweep does not see the mask moved below the gate"
    );
}

// =========================================================================================
// Решение 193.1 (stage Э105) — the selection counts letters of Windows, `Backspace` code points
// =========================================================================================

/// A layout in which the keys from `Q` on produce `keys`, one string per key — a key may put
/// several code points on the screen, as the ligature key `क्ष` of Hindi InScript does.
fn keys_from_q(layout: LayoutId, keys: &[&str]) -> LayoutMap {
    let mut builder = LayoutMapBuilder::new(layout);

    for (offset, key) in keys.iter().enumerate() {
        let units: Vec<u16> = key.encode_utf16().collect();
        let scan = 0x10 + u16::try_from(offset).expect("a short word");
        let mapping =
            KeyMapping::from_to_unicode(i32::try_from(units.len()).expect("a short key"), &units);
        builder.set(scan, false, Mods::NONE, mapping);
    }

    builder.finish()
}

/// The strokes of `keys` typed in [`keys_from_q`].
fn typed_from_q(layout: &LayoutMap, keys: usize) -> Vec<Keystroke> {
    (0..keys)
        .map(|offset| {
            let scan = 0x10 + u16::try_from(offset).expect("a short word");
            Keystroke::recorded_in(layout, scan, false, Mods::NONE)
        })
        .collect()
}

/// How many `Left` (selection) and `Backspace` (erasure) the two packets of one press send.
fn lefts_and_backspaces(
    strokes: &[Keystroke],
    target: &LayoutMap,
    on_screen: inject::OnScreen,
) -> (usize, usize) {
    let mut selection = Bench::new();
    inject::replace_in_with(
        &mut selection,
        strokes,
        target,
        on_screen,
        0,
        ReplacementMethod::Selection,
    )
    .expect("the selection packet goes out");

    let mut erasure = Bench::new();
    inject::replace_in_with(
        &mut erasure,
        strokes,
        target,
        on_screen,
        0,
        ReplacementMethod::Backspace,
    )
    .expect("the erasure packet goes out");

    (
        selection
            .stream()
            .iter()
            .filter(|e| e.is_left(false))
            .count(),
        erasure
            .stream()
            .iter()
            .filter(|e| e.is_backspace(false))
            .count(),
    )
}

/// The words of table 191.2 — `(name, keys, code points, letters of Windows)`, measured on
/// Test_VM in Блокнот, Edit and RichEdit (`reports\MEASURE-Q191-erase.md`).
const TABLE_191_2: [(&str, &[&str], usize, usize); 7] = [
    ("latin control", &["h", "e", "l", "l", "o"], 5, 5),
    (
        "Thai, case 4b",
        &[
            "\u{0E2A}", "\u{0E27}", "\u{0E31}", "\u{0E2A}", "\u{0E14}", "\u{0E35}",
        ],
        6,
        4,
    ),
    (
        "Thai, vowel and tone",
        &[
            "\u{0E17}", "\u{0E35}", "\u{0E48}", "\u{0E19}", "\u{0E35}", "\u{0E48}",
        ],
        6,
        2,
    ),
    (
        "Hindi, conjunct",
        &[
            "\u{0928}", "\u{092E}", "\u{0938}", "\u{094D}", "\u{0924}", "\u{0947}",
        ],
        6,
        3,
    ),
    (
        "Hindi, ligature key",
        &["\u{0915}\u{094D}\u{0937}", "\u{092E}", "\u{093E}"],
        5,
        2,
    ),
    (
        "Vietnamese, tone key",
        &["V", "i", "\u{00EA}", "\u{0323}", "t"],
        5,
        4,
    ),
    ("acute key", &["c", "a", "\u{0301}"], 3, 2),
];

/// **The selection of FR-42 takes as many `Shift+Left` as Windows has letters, `Backspace` as
/// many as there are code points** — решение 193.1, table 191.2. Until Э105 the selection got
/// the code points: six `Shift+Left` over `สวัสดี` (four stops) selected the space and the guard
/// before it too (case 4b of 187).
#[test]
fn the_selection_counts_letters_of_windows_and_the_backspace_code_points() {
    let target = us();

    for (name, keys, points, letters) in TABLE_191_2 {
        let source = keys_from_q(LayoutId::from_raw(0x041E_041E), keys);
        let strokes = typed_from_q(&source, keys.len());

        let (lefts, backspaces) =
            lefts_and_backspaces(&strokes, &target, inject::OnScreen::as_typed(&strokes));

        assert_eq!(lefts, letters, "{name}: Shift+Left per letter of Windows");
        assert_eq!(backspaces, points, "{name}: Backspace per code point");
    }
}

/// **From the second press on the same holds of what the previous press injected** — the text
/// on the screen is then the strokes rendered into `previous` (Э20), and its letters are what the
/// selection takes: Latin typed and turned into Thai by the first press is four letters again.
#[test]
fn the_selection_after_a_press_counts_the_letters_the_press_put_there() {
    let target = us();

    for (name, keys, points, letters) in TABLE_191_2 {
        let previous = keys_from_q(LayoutId::from_raw(0x041E_041E), keys);
        let strokes = typed_from_q(&target, keys.len());

        let (lefts, backspaces) = lefts_and_backspaces(
            &strokes,
            &target,
            inject::OnScreen::as_injected(&strokes, &previous),
        );

        assert_eq!(lefts, letters, "{name}: Shift+Left per letter injected");
        assert_eq!(
            backspaces, points,
            "{name}: Backspace per code point injected"
        );
    }
}

/// How many `Backspace` and how many `Left` the packet of `method` sends over `strokes` in a field
/// that does (`notepad`) or does not take the method `backspace` by the selection — stage E111, task
/// T-111-6. The bench answers both questions of Блокнот alike.
fn erasure_in_field(
    strokes: &[Keystroke],
    target: &LayoutMap,
    on_screen: inject::OnScreen,
    notepad: bool,
    method: ReplacementMethod,
) -> (usize, usize) {
    let mut bench = Bench {
        selects: notepad,
        ..Bench::new()
    };
    inject::replace_in_with(&mut bench, strokes, target, on_screen, 0, method)
        .expect("the packet goes out");

    let stream = bench.stream();

    (
        stream.iter().filter(|e| e.is_backspace(false)).count(),
        stream.iter().filter(|e| e.is_left(false)).count(),
    )
}

/// ⭐ **Stage E111, task T-111-6 (BACKLOG Q-198-1, слово владельца 206.5; T-111-2 is its special case)
/// — in Блокнот the method `backspace` goes by the selection, every word and every press.** The field
/// loses the first character of an insertion even after the settling of Э106 (1 of 30 with the
/// program, 1 of 50 without, 198.23), gave `X aa` for `X Ta` on the third press of a cycle (3 of 3),
/// and takes a Tamil consonant with its pulli off with one `Backspace` or two, about evenly. Red «до»
/// on `0b0d081`: code points of `Backspace` and no `Left`, in every row.
///
/// ⚠ The control: every other field keeps the code points of FR-41.
#[test]
fn backspace_in_notepad_goes_by_the_selection_every_word_and_every_press() {
    let target = us();

    // (name, layout, keys, `Left` in Блокнот, `Backspace` everywhere else)
    let rows: [(&str, usize, &[&str], usize, usize); 6] = [
        (
            "ka pulli ka a, four keys",
            0x0449_0449,
            &["\u{0B95}", "\u{0BCD}", "\u{0B95}", "\u{0B85}"],
            3,
            4,
        ),
        (
            "ksha by the ligature key, a — the count of the way back, nothing added (T-111-9)",
            0x0449_0449,
            &["\u{0B95}\u{0BCD}\u{0BB7}", "\u{0B85}"],
            2,
            4,
        ),
        (
            "shri by the ligature key, a — Grantha",
            0x0449_0449,
            &["\u{0BB6}\u{0BCD}\u{0BB0}\u{0BC0}", "\u{0B85}"],
            2,
            5,
        ),
        (
            "Hindi ksha by one key, a",
            0x0439_0439,
            &["\u{0915}\u{094D}\u{0937}", "\u{0905}"],
            2,
            4,
        ),
        (
            "Hindi namaste by keys",
            0x0439_0439,
            &[
                "\u{0928}", "\u{092E}", "\u{0938}", "\u{094D}", "\u{0924}", "\u{0947}",
            ],
            3,
            6,
        ),
        (
            "Thai sawasdee by keys, the word of Q-198-1",
            0x041E_041E,
            &[
                "\u{0E2A}", "\u{0E27}", "\u{0E31}", "\u{0E2A}", "\u{0E14}", "\u{0E35}",
            ],
            4,
            6,
        ),
    ];

    for (name, layout, keys, lefts, elsewhere) in rows {
        let source = keys_from_q(LayoutId::from_raw(layout), keys);
        let strokes = typed_from_q(&source, keys.len());
        let on_screen = inject::OnScreen::as_typed(&strokes);

        assert_eq!(
            erasure_in_field(
                &strokes,
                &target,
                on_screen,
                true,
                ReplacementMethod::Backspace
            ),
            (0, lefts),
            "{name}: (Backspace, Left) in Блокнот"
        );
        assert_eq!(
            erasure_in_field(
                &strokes,
                &target,
                on_screen,
                false,
                ReplacementMethod::Backspace
            ),
            (elsewhere, 0),
            "{name}: (Backspace, Left) in every other field"
        );
    }

    // A plain word as well: it is the field that decides, not the word.
    let strokes = ghbdtn();
    assert_eq!(
        erasure_in_field(
            &strokes,
            &russian(),
            inject::OnScreen::as_typed(&strokes),
            true,
            ReplacementMethod::Backspace
        ),
        (0, 6)
    );

    // Over Tamil text in Блокнот the packet goes the way of that selection: after the switch.
    let keys: &[&str] = &["\u{0B95}", "\u{0BCD}", "\u{0B95}", "\u{0B85}"];
    let source = keys_from_q(LayoutId::from_raw(0x0449_0449), keys);
    let strokes = typed_from_q(&source, keys.len());
    let mut bench = Bench {
        selects: true,
        ahead: true,
        ..Bench::new()
    };
    inject::replace_in_with(
        &mut bench,
        &strokes,
        &target,
        inject::OnScreen::as_typed(&strokes),
        0,
        ReplacementMethod::Backspace,
    )
    .expect("the packet goes out");
    let switch = bench
        .position(|step| matches!(step, Step::Switch))
        .expect("the switch");
    let send = bench
        .position(|step| matches!(step, Step::Send(_)))
        .expect("the packet");
    assert!(switch < send, "the switch first: {:?}", bench.log);

    // The next presses of the cycle: what the program inserted is selected by letters too.
    let previous = source;
    let strokes = typed_from_q(&target, keys.len());
    let injected = inject::OnScreen::as_injected(&strokes, &previous);
    assert_eq!(
        erasure_in_field(
            &strokes,
            &target,
            injected,
            true,
            ReplacementMethod::Backspace
        ),
        (0, 3)
    );
    assert_eq!(
        erasure_in_field(
            &strokes,
            &target,
            injected,
            false,
            ReplacementMethod::Backspace
        ),
        (4, 0),
        "the control: every other field keeps FR-41 on the next presses as well"
    );
}

/// **Every other way a press can be configured is what it was in Блокнот** — `selection` is what it
/// says, and the keys of the classic console are never asked about the field (stage E111, T-111-6).
#[test]
fn only_the_method_backspace_is_sent_by_the_selection_in_notepad() {
    let target = russian();
    let strokes = ghbdtn();
    let on_screen = inject::OnScreen::as_typed(&strokes);

    let mut bench = Bench {
        selects: true,
        ..Bench::new()
    };
    inject::replace_in_with(
        &mut bench,
        &strokes,
        &target,
        on_screen,
        0,
        inject::Delivery::Keystrokes,
    )
    .expect("the keys go out");
    assert_eq!(
        bench
            .stream()
            .iter()
            .filter(|e| is_scan_backspace(e, false))
            .count(),
        6,
        "the keys of the classic console are not rerouted"
    );

    assert_eq!(
        erasure_in_field(
            &strokes,
            &target,
            on_screen,
            true,
            ReplacementMethod::Selection
        ),
        (0, 6)
    );
}

/// **The channel of the bench names the path the press really ran** — the selection, not the
/// `backspace` the configuration said (stage E111, task T-111-6).
#[cfg(feature = "testing")]
#[test]
fn the_channel_names_the_selection_a_backspace_press_ran_in_notepad() {
    use lang_switcher::control;

    let strokes = ghbdtn();

    control::note_replacement_method(ReplacementMethod::Backspace);
    erasure_in_field(
        &strokes,
        &russian(),
        inject::OnScreen::as_typed(&strokes),
        true,
        ReplacementMethod::Backspace,
    );
    assert_eq!(control::snapshot().last_replacement_method, "selection");
}

/// **Only the field of Блокнот** — by its class, case-insensitively; an unreadable class answers no,
/// so every other window keeps the method it was given (stage E111, task T-111-6).
#[test]
fn only_the_field_of_notepad_takes_the_method_backspace_by_the_selection() {
    assert!(inject::selects_in(Some("RichEditD2DPT")));
    assert!(inject::selects_in(Some("richeditd2dpt")));

    for other in [
        "Edit",
        "RichEdit20W",
        "RICHEDIT50W",
        "Chrome_RenderWidgetHostHWND",
        "ConsoleWindowClass",
        "CASCADIA_HOSTING_WINDOW_CLASS",
        "Notepad",
        "",
    ] {
        assert!(!inject::selects_in(Some(other)), "{other}");
    }

    assert!(!inject::selects_in(None));
}

/// ⭐ **Stage E110, task T-110-4 — in Блокнот over Tamil text the selection goes out after the
/// switch**, as the keys of the classic console do (`run_steps_ahead`): the switch first, then the
/// packet, and the way back when the packet did not reach the screen (Н12). Every other field keeps
/// FR-43 — the packet, then the switch.
#[test]
fn the_selection_over_tamil_in_notepad_goes_out_after_the_switch() {
    let target = russian();
    let strokes = ghbdtn();
    let steps = |bench: &Bench| {
        bench
            .log
            .iter()
            .filter_map(|step| match step {
                Step::Send(_) => Some("send"),
                Step::Switch => Some("switch"),
                Step::SwitchBack => Some("back"),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let run = |bench: &mut Bench, method: ReplacementMethod| {
        let _ = inject::replace_in_with(
            bench,
            &strokes,
            &target,
            inject::OnScreen::as_typed(&strokes),
            0,
            method,
        );
    };

    let mut bench = Bench {
        ahead: true,
        ..Bench::new()
    };
    run(&mut bench, ReplacementMethod::Selection);
    let order = steps(&bench);
    assert_eq!(order.first(), Some(&"switch"), "{order:?}");
    assert!(
        order.contains(&"send") && !order.contains(&"back"),
        "{order:?}"
    );
    assert_eq!(
        order.iter().filter(|step| **step == "switch").count(),
        1,
        "one switch, ahead: {order:?}"
    );

    let mut bench = Bench {
        ahead: true,
        ..Bench::refusing(usize::MAX / 2)
    };
    run(&mut bench, ReplacementMethod::Selection);
    assert_eq!(
        steps(&bench).last(),
        Some(&"back"),
        "the way back when the packet did not reach the screen"
    );

    let mut bench = Bench {
        ahead: true,
        ..Bench::new()
    };
    run(&mut bench, ReplacementMethod::Backspace);
    let order = steps(&bench);
    assert_eq!(
        order.last(),
        Some(&"switch"),
        "the control: Backspace keeps FR-43: {order:?}"
    );

    // The pure rule: Блокнот, and the text on the screen in a Tamil layout.
    let tamil = Some(LayoutId::from_raw(0xF0C8_0449));
    assert!(inject::switches_ahead_in(Some("RichEditD2DPT"), tamil));
    assert!(inject::switches_ahead_in(Some("richeditd2dpt"), tamil));
    assert!(!inject::switches_ahead_in(
        Some("RichEditD2DPT"),
        Some(LayoutId::from_raw(0x0409_0409))
    ));
    assert!(!inject::switches_ahead_in(Some("Edit"), tamil));
    assert!(!inject::switches_ahead_in(None, tamil));
    assert!(!inject::switches_ahead_in(Some("RichEditD2DPT"), None));
}

/// `க்ஷஅ` typed under Tamil 99: two keys, two letters of `ScriptBreak`, four code units.
fn ksha_a_typed() -> (Vec<Keystroke>, inject::OnScreen) {
    let keys: &[&str] = &["\u{0B95}\u{0BCD}\u{0BB7}", "\u{0B85}"];
    let source = keys_from_q(LayoutId::from_raw(0x0449_0449), keys);
    let strokes = typed_from_q(&source, keys.len());
    let on_screen = inject::OnScreen::as_typed(&strokes);

    assert_eq!(
        (on_screen.letters(), on_screen.units()),
        (2, 4),
        "the word of these tests"
    );

    (strokes, on_screen)
}

/// The field of Notepad answering `answers` to `EM_GETSEL`, one press over [`ksha_a_typed`] in `method`.
fn press_in_notepad(
    mut bench: Bench,
    answers: &[Option<(usize, usize)>],
    method: ReplacementMethod,
) -> (Bench, inject::Replaced) {
    let (strokes, on_screen) = ksha_a_typed();

    bench.selects = true;
    bench.field = answers.to_vec();

    let replaced = inject::replace_in_with(&mut bench, &strokes, &us(), on_screen, 0, method)
        .expect("the packet goes out");

    (bench, replaced)
}

/// Whether a stream of events is the selection and then the insertion and nothing of ours stays down.
fn lefts_and_insertion(bench: &Bench) -> (usize, usize) {
    let stream = bench.stream();

    assert_eq!(
        stream.iter().filter(|e| e.is_shift(false)).count(),
        stream.iter().filter(|e| e.is_shift(true)).count(),
        "our `Shift` is balanced: {stream:?}"
    );

    (
        stream.iter().filter(|e| e.is_left(false)).count(),
        stream.iter().filter(|e| e.is_unicode_edge(false)).count(),
    )
}

/// ⭐ **Stage E111, task T-111-9, BACKLOG Q-204-1 — in Блокнот the word is selected by its code units
/// and only the insertion goes out as a packet.** Red «до» on the stand: `X க்ஷஅTa` in B2 of the
/// delivery `CA162CE6…0B36`, 3 of 3 (`q111-pass10`), `X க்Ta` in the fresh session of the rule that
/// came before it, 23 of 30 (`q111-pass9`).
#[test]
fn notepad_selects_the_word_by_its_code_units_and_sends_only_the_insertion() {
    let (bench, replaced) = press_in_notepad(
        Bench::machine(Modifiers::NONE),
        &[Some((6, 6)), Some((6, 6)), Some((5, 6)), Some((2, 6))],
        ReplacementMethod::Selection,
    );

    assert!(replaced.reached_the_screen());
    assert_eq!(
        bench.keyboard(),
        Modifiers::NONE,
        "nothing of ours stays down"
    );

    let packets = bench.sent();
    assert_eq!(packets.len(), 2, "the marker, the insertion: {packets:?}");

    let marker = &packets[0];
    assert_eq!(marker.len(), 4, "{marker:?}");
    assert!(marker[0].is_shift(false) && marker[3].is_shift(true));
    assert!(marker[1].is_left(false) && marker[2].is_left(true));

    assert_eq!(
        packets[1].iter().filter(|e| e.is_unicode()).count(),
        packets[1].len(),
        "the insertion and nothing else: {:?}",
        packets[1]
    );
    assert_eq!(lefts_and_insertion(&bench), (1, 2), "one arrow, two units");
    assert_eq!(
        bench.arrows_noted, 0,
        "the marker is proved, nothing stays in the queue"
    );

    let order: Vec<&str> = bench
        .log
        .iter()
        .filter_map(|step| match step {
            Step::Send(_) => Some("send"),
            Step::Select(2, 6) => Some("select"),
            Step::Select(..) => Some("wrong select"),
            _ => None,
        })
        .collect();
    assert_eq!(order, ["send", "select", "send"]);
}

/// ⛔ **The order is the danger of task T-111-9: a message overtakes the input queue.** The answer
/// before the marker can stand before the last key of the word: here `(5, 5)` with the caret truly at
/// 6. Only the end of the selection the marker makes is the caret, so the word is `2..6` and not `1..5`.
#[test]
fn the_caret_is_taken_only_from_the_answer_behind_the_marker() {
    let (bench, _) = press_in_notepad(
        Bench::new(),
        &[Some((5, 5)), Some((5, 5)), Some((5, 6)), Some((2, 6))],
        ReplacementMethod::Selection,
    );

    assert!(
        bench.log.contains(&Step::Select(2, 6)),
        "the caret behind the marker: {:?}",
        bench.log
    );
    assert_eq!(bench.selected, 1, "{:?}", bench.log);
}

/// ⭐ **Every way back of task T-111-9 is the count of `ScriptBreak`, nothing added** — too few is the
/// allowed side (decision 75), and one letter more ate the space in plain text (`q111-pass10`, B2).
#[test]
fn every_way_back_of_the_selection_by_positions_is_the_count_of_letters() {
    // Not answered: a timeout, a hung window, the refusal of UIPI, −1. The whole packet, in one call.
    let (bench, replaced) = press_in_notepad(Bench::new(), &[None], ReplacementMethod::Selection);
    assert!(replaced.reached_the_screen());
    assert_eq!(bench.sent().len(), 1, "one call: {:?}", bench.log);
    assert_eq!(lefts_and_insertion(&bench), (2, 2));
    assert_eq!(bench.selected, 0);

    // A selection already there.
    let (bench, _) = press_in_notepad(Bench::new(), &[Some((2, 6))], ReplacementMethod::Selection);
    assert_eq!(bench.sent().len(), 1, "one call: {:?}", bench.log);
    assert_eq!(lefts_and_insertion(&bench), (2, 2));
    assert_eq!(bench.selected, 0);

    // The marker never shows: the rest of the count behind it, in the same order.
    let (bench, replaced) =
        press_in_notepad(Bench::new(), &[Some((6, 6))], ReplacementMethod::Selection);
    assert!(replaced.reached_the_screen());
    assert_eq!(lefts_and_insertion(&bench), (2, 2));
    assert_eq!(bench.selected, 0);
    assert!(bench.sent()[0].len() == 4, "the marker first");
    assert_eq!(
        bench.arrows_noted, 1,
        "the arrows of the count are written down"
    );

    // The caret before the word's units: the same.
    let (bench, _) = press_in_notepad(
        Bench::new(),
        &[Some((3, 3)), Some((2, 3))],
        ReplacementMethod::Selection,
    );
    assert_eq!(lefts_and_insertion(&bench), (2, 2));
    assert_eq!(bench.selected, 0);

    // The field took another selection: the caret back, then the whole packet.
    let (bench, replaced) = press_in_notepad(
        Bench::new(),
        &[Some((6, 6)), Some((5, 6)), Some((3, 6))],
        ReplacementMethod::Selection,
    );
    assert!(replaced.reached_the_screen());
    let selects: Vec<&Step> = bench
        .log
        .iter()
        .filter(|step| matches!(step, Step::Select(..)))
        .collect();
    assert_eq!(selects, [&Step::Select(2, 6), &Step::Select(6, 6)]);
    assert_eq!(
        lefts_and_insertion(&bench),
        (3, 2),
        "the marker and the two of the count"
    );

    // The field took no message at all after the marker: the same, and it says so.
    let (bench, _) = press_in_notepad(
        Bench {
            takes: vec![false],
            ..Bench::new()
        },
        &[Some((6, 6)), Some((5, 6))],
        ReplacementMethod::Selection,
    );
    assert_eq!(lefts_and_insertion(&bench), (3, 2));
}

/// **The caret that cannot be put back ends the press:** the word stays selected and nothing is
/// inserted over a selection nobody knows. Not «reached the screen» (Н12), so no switch of the layout.
#[test]
fn a_caret_that_cannot_be_put_back_ends_the_press_without_a_switch() {
    let (bench, replaced) = press_in_notepad(
        Bench {
            takes: vec![true, false],
            ..Bench::new()
        },
        &[Some((6, 6)), Some((5, 6)), Some((3, 6))],
        ReplacementMethod::Selection,
    );

    assert!(!replaced.reached_the_screen());
    assert_eq!(lefts_and_insertion(&bench), (1, 0), "{:?}", bench.log);
    assert!(
        !bench.log.contains(&Step::Switch),
        "no switch: {:?}",
        bench.log
    );
}

/// **A marker the system did not take ends the press as a refused packet does** (FR-45, Н12).
#[test]
fn a_marker_refused_by_the_system_ends_the_press() {
    let (bench, replaced) = press_in_notepad(
        Bench::refusing(1),
        &[Some((6, 6)), Some((5, 6))],
        ReplacementMethod::Selection,
    );

    assert!(!replaced.reached_the_screen());
    assert_eq!(bench.selected, 0);
    assert_eq!(bench.sent().len(), 1, "{:?}", bench.log);
}

/// **The two orders of the steps stay what they are:** over Tamil the switch goes ahead of the marker
/// (T-110-4), over other text after the insertion (FR-43); the method `backspace` in Блокнот is the
/// same selection (T-111-6).
#[test]
fn the_selection_by_positions_keeps_both_orders_of_the_steps() {
    let answers = [Some((6, 6)), Some((5, 6)), Some((2, 6))];
    let order = |bench: &Bench| -> Vec<&'static str> {
        bench
            .log
            .iter()
            .filter_map(|step| match step {
                Step::Send(_) => Some("send"),
                Step::Select(..) => Some("select"),
                Step::Switch => Some("switch"),
                _ => None,
            })
            .collect()
    };

    let (bench, _) = press_in_notepad(
        Bench {
            ahead: true,
            ..Bench::new()
        },
        &answers,
        ReplacementMethod::Selection,
    );
    assert_eq!(order(&bench), ["switch", "send", "select", "send"]);

    let (bench, _) = press_in_notepad(Bench::new(), &answers, ReplacementMethod::Selection);
    assert_eq!(order(&bench), ["send", "select", "send", "switch"]);

    let (bench, _) = press_in_notepad(Bench::new(), &answers, ReplacementMethod::Backspace);
    assert_eq!(order(&bench), ["send", "select", "send", "switch"]);
    assert!(
        bench.stream().iter().all(|e| !e.is_backspace(false)),
        "no `Backspace` in Блокнот"
    );
}

/// **Only the field of Блокнот is asked.** Every other field keeps the one packet of FR-42, and the
/// other paths the packet of their own; the field is not asked anything there.
#[test]
fn every_other_field_and_path_is_not_asked_about_the_selection() {
    let (strokes, on_screen) = ksha_a_typed();
    let answers = vec![Some((6, 6)), Some((5, 6)), Some((2, 6))];

    let mut bench = Bench {
        field: answers.clone(),
        ..Bench::new()
    };
    inject::replace_in_with(
        &mut bench,
        &strokes,
        &us(),
        on_screen,
        0,
        ReplacementMethod::Selection,
    )
    .expect("the packet goes out");
    assert_eq!(bench.field_asked, 0);
    assert_eq!(bench.sent().len(), 1);
    assert_eq!(lefts_and_insertion(&bench), (2, 2));

    let mut bench = Bench {
        field: answers.clone(),
        ..Bench::new()
    };
    inject::replace_in_with(
        &mut bench,
        &strokes,
        &us(),
        on_screen,
        0,
        ReplacementMethod::Backspace,
    )
    .expect("the packet goes out");
    assert_eq!(bench.field_asked, 0, "Backspace elsewhere");

    let mut bench = Bench {
        selects: true,
        field: answers,
        ..Bench::new()
    };
    inject::replace_in_with(
        &mut bench,
        &strokes,
        &us(),
        on_screen,
        0,
        inject::Delivery::Keystrokes,
    )
    .expect("the keys go out");
    assert_eq!(bench.field_asked, 0, "the keys of the classic console");
}

/// **What the selection by positions takes is the code units the user typed**: a surrogate pair is
/// two. A press of a cycle has none: it goes by the count.
#[test]
fn the_units_are_what_the_user_typed_and_a_cycle_has_none() {
    let (strokes, _) = ksha_a_typed();
    let previous = keys_from_q(
        LayoutId::from_raw(0x0449_0449),
        &["\u{0B95}\u{0BCD}\u{0BB7}", "\u{0B85}"],
    );
    assert_eq!(
        inject::OnScreen::as_injected(&strokes, &previous).units(),
        0,
        "what the previous press inserted"
    );

    let emoji = NON_BMP.to_string();
    let keys: &[&str] = &[emoji.as_str(), "a"];
    let source = keys_from_q(LayoutId::from_raw(0x0409_0409), keys);
    let typed = typed_from_q(&source, keys.len());
    let on_screen = inject::OnScreen::as_typed(&typed);
    assert_eq!(on_screen.characters(), 2, "code points");
    assert_eq!(on_screen.units(), 3, "UTF-16 units");
}

/// ⛔ **A press of a cycle goes by the count, through the queue** — P1 of task T-111-9: three presses
/// at once took the selection of the second, still in the queue, for the marker of the third and ate
/// `X␣` (`க்ஷTaa`, 1 of 10). The field is not asked anything, one call, the letters of what the
/// previous press inserted, and the arrows are written down for the press after this one.
#[test]
fn a_press_of_a_cycle_goes_by_the_count_through_the_queue() {
    let (strokes, _) = ksha_a_typed();
    let previous = keys_from_q(
        LayoutId::from_raw(0x0449_0449),
        &["\u{0B95}\u{0BCD}\u{0BB7}", "\u{0B85}"],
    );
    let mut bench = Bench {
        selects: true,
        field: vec![Some((6, 6)), Some((5, 6)), Some((2, 6))],
        ..Bench::new()
    };

    inject::replace_in_with(
        &mut bench,
        &strokes,
        &us(),
        inject::OnScreen::as_injected(&strokes, &previous),
        0,
        ReplacementMethod::Selection,
    )
    .expect("the packet goes out");

    assert_eq!(bench.field_asked, 0, "{:?}", bench.log);
    assert_eq!(bench.selected, 0, "{:?}", bench.log);
    assert_eq!(bench.sent().len(), 1, "one call: {:?}", bench.log);
    assert_eq!(lefts_and_insertion(&bench), (2, 2));
    assert_eq!(bench.arrows_noted, 1, "the arrows are written down");
}

/// ⛔ **A first press right after arrows sent by the queue goes by the count too:** press, press, a
/// letter, press within the time the field takes. Their selection cannot be told from the marker's.
#[test]
fn a_first_press_behind_arrows_in_the_queue_goes_by_the_count() {
    let (bench, replaced) = press_in_notepad(
        Bench {
            arrows_queued: true,
            ..Bench::new()
        },
        &[Some((6, 6)), Some((5, 6)), Some((2, 6))],
        ReplacementMethod::Selection,
    );

    assert!(replaced.reached_the_screen());
    assert_eq!(bench.field_asked, 0, "{:?}", bench.log);
    assert_eq!(bench.sent().len(), 1, "one call: {:?}", bench.log);
    assert_eq!(lefts_and_insertion(&bench), (2, 2));
}

/// **The moment of the arrows on the real machine:** nothing written down answers no, a moment
/// written down answers yes for a limit that outlasts what the field took on the stand, then no.
#[test]
fn arrows_in_the_queue_are_a_matter_of_a_limit() {
    let mut system = inject::System::default();

    assert!(!system.arrows_may_be_queued(), "nothing was sent yet");

    system.note_arrows_sent();
    assert!(system.arrows_may_be_queued(), "just sent");

    std::thread::sleep(std::time::Duration::from_millis(600));
    assert!(!system.arrows_may_be_queued(), "past the limit");
}

/// **The two integers of `EM_GETSEL`:** the low word, the high word; −1, a document past 16 bits, is
/// no answer.
#[test]
fn the_answer_of_the_field_is_two_positions_or_nothing() {
    assert_eq!(inject::selection_from_answer(0), Some((0, 0)));
    assert_eq!(inject::selection_from_answer(0x0006_0006), Some((6, 6)));
    assert_eq!(inject::selection_from_answer(0x0006_0002), Some((2, 6)));
    assert_eq!(inject::selection_from_answer(0xFFFF_FFFF), None);
    assert_eq!(inject::selection_from_answer(usize::MAX), None);
    assert_eq!(inject::selection_from_answer(0xFFFF_0002), None);
}

/// **SEC: two integers cross the process border and no text; a window that hangs does not hold the
/// press.** Read from the source, because a bench cannot see what a window is sent. The way back is a
/// fact of the journal and no value.
#[test]
fn the_field_is_asked_two_integers_by_a_message_that_cannot_hang() {
    use lang_switcher::diag::{Kind, Operation};

    let source = source_of("inject.rs");
    let body = source
        .split("let field = self.field?;")
        .nth(1)
        .expect("the question of `System`");
    let body = &body[..body
        .find("selection_from_answer(answer)")
        .expect("the end of the body")];

    assert!(body.contains("SendMessageTimeoutW("), "{body}");
    assert!(body.contains("EM_GETSEL"), "{body}");
    assert!(body.contains("SMTO_ABORTIFHUNG"), "{body}");
    assert!(
        body.contains("WPARAM(0)") && body.contains("LPARAM(0)"),
        "{body}"
    );

    let name = "selection by positions fell back";
    let operation = Operation::from_name(name);
    assert_ne!(
        operation,
        Operation::UNLISTED,
        "«{name}» must be a name of the journal"
    );
    assert_eq!(operation.kind(), Kind::Process);
    assert!(source.contains(&format!(
        "const SELECTION_BY_POSITIONS_FELL_BACK: &str = \"{name}\";"
    )));
}
