# The hotkey

English · [Русский](hotkey.ru.md) · [All documents](README.md)

`Pause/Break` by default. In the settings window you can set another key, alone or with `Ctrl`,
`Alt` and `Shift` (`Ctrl+F12`, `Alt+Shift+K`), a **double tap of `Shift`** — two short taps in a
row — or a **tap of `Ctrl+Alt`**. No `Pause` key? Try `Fn+Pause`, a combination such as `Ctrl+F12`,
`CapsLock` or the double `Shift`. While the one key is `Pause`, the section «Hotkeys» says so under
the field — «No Pause key? A double Shift works too.» — and the welcome letter says the same, with
the way there: «Settings → Hotkeys».

**A tap of `Ctrl+Alt`.** Press `Ctrl` and the left `Alt` together and let both go: the tap counts
when the last of them is up within 0.4 s of the first press and no other key or mouse button came
between. Only the left `Alt` counts, with either `Ctrl`; the right `Alt` never does — in Russian,
Polish, German and many other layouts it is `Alt Gr`, which Windows reads as `Ctrl+Alt`. Before the
tap is set, the program warns that it can get in the way where `Ctrl+Alt` is needed for itself —
VMware releases the mouse with it; remote desktop, virtual machines and games use it — and offers
«Set it anyway» or «Choose another key». After «Set it anyway» the warning stays under the field in
small grey letters. The tap can be either of the two keys described below.

**Combinations Windows uses.** `Alt+Shift`, `Ctrl+Shift` and `Win+Space` switch the input language
in Windows, so the capture refuses them and says so. A combination Windows gives to one language in
its «Hot keys for input languages» — `Ctrl+Shift` or the left `Alt+Shift` with a digit — is
accepted, with a grey note under the field: while Lang Switcher is running, Lang Switcher gets it.

In the settings file `%APPDATA%\Lang_Switcher\config.toml`:

```toml
[hotkey]
key       = "F12"
modifiers = ["Ctrl"]    # any of "Ctrl", "Alt", "Shift"; [] for the key alone
trigger   = "press"     # press; double_tap (with key = "Shift" only); tap (Ctrl+Alt)
```

A tap of `Ctrl+Alt` is `key = "LeftAlt"`, `modifiers = ["Ctrl"]`, `trigger = "tap"`.

**One key or two.** «One key», the default, fixes the typed word and switches the layout, as before.
With «Two keys» in the section «Hotkeys» each key has one job. «Fix typed text» only fixes: with
nothing typed or selected it does nothing and knocks. «Switch layout» only switches to the next
layout of the program and leaves the text, the selection and the clipboard as they are — after a word
and a space it switches the layout for the next word. The second key is set the way the first one is;
the double tap of `Shift` can belong to one of the two. The second key alone can also be a single tap
of the left or the right `Ctrl`: the program first says what that can break — `Ctrl` shortcuts,
games, remote desktop — and offers «Set it anyway» or «Choose another key»; after «Set it anyway»
the warning stays under the field in grey until the key is changed. «Remove» beside «Set» of the
second key clears it back to «Not set»; «Two keys» stays.

```toml
[switch_hotkey]
enabled = true          # «Two keys»; false — one key (the second key is kept for later)
key     = "ScrollLock"  # names as in [hotkey]; "LeftCtrl" or "RightCtrl" with trigger = "tap"
trigger = "press"       # press, double_tap (Shift) or tap (a single Ctrl, or Ctrl+Alt)
```

An older version of the program does not know this section: it works with one key and forgets the
second one when it saves its settings. Nor does it know a tap of `Ctrl+Alt`: version 1.6.1 uses
`Pause` instead and says under the field that it does not recognize the key.

**Replace symbols — the third key (since 2.0.0).** The group «Replace symbols:» of the section «Extra
keys» (right after «Hotkeys») is off by default. Turning it on first warns that the replace key
works in every program —
«Turn on anyway» or «Don’t turn on»; the key is set the way the first one is (a single `Ctrl` is not).
A press replaces the combination at the end of what is typed left of the cursor — `(c)` → ©, `3/4` → ¾,
`->` → → — or every combination in the selected text; a second press right after a replacement of the
typed text puts it back (after a selection, `Ctrl+Z` of the program does). A combination typed with the
same keys in the Russian layout (`(с)`) gives the symbol too. The layout is not switched. In a password
field and in a program of «Exceptions» the key does nothing and makes no sound. In a classic console and
in a RustDesk window it changes nothing and knocks: the symbol cannot be typed there.
Windows Terminal and an AnyDesk window take the symbols. It is not autocorrection: nothing is replaced while you type. All 30
symbols are on the page «Which symbols are replaced»:
https://panda-pishet-kod.dev/en/langswitcher/docs/symbols/?lang=en (the link is under the group too).

```toml
[replace_hotkey]
enabled = true          # the switch of the group; false — off (the key is kept for later)
key     = "F8"          # names as in [hotkey]
trigger = "press"       # press, double_tap (Shift) or tap (Ctrl+Alt)
```

An older version of the program does not know this section: it reads the file without a refusal and
forgets the third key when it saves its settings.

**Change case — the fourth key (since 2.0.0).** The group «Change case:» stands under «Replace symbols:»
in the section «Extra keys», off by default and turned on through the same kind of warning. Each press
moves the selected text — or, with nothing selected, the last word typed (the word the first key would
fix) — one step round a circle: ALL CAPS → all lowercase → Sentence case → as it was → ALL CAPS… A step
that would change nothing is skipped (from `HELLO` the first press gives `hello`). Sentence case is a
capital for the first letter and for the first letter after `.`, `!`, `?` or `…` and a space. The circle
goes on while you press only this key; typing, a click or another window start a new one. Over a
selection the changed text stays selected, so the next press goes on with it. The layout is not switched;
letters of every script with case are changed by the defaults of Unicode, one character for one (`ß` and
`İ` stay as they are), and scripts without case are left alone. It does not work in a password field,
a program of «Exceptions» or a classic console; in AnyDesk and RustDesk windows the case is changed by
the keys of the word. Section `[case_hotkey]` — as `[replace_hotkey]`.
