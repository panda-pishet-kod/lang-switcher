# Known issues

English · [Русский](known-issues.ru.md) · [All documents](README.md)

- After a mouse click in a text field of Microsoft Edge, a layout switch — by Lang Switcher or by Windows' own keys —
  sometimes does not reach Edge: Windows counts the new layout as on, and Edge types in the previous one until it is
  restarted. This is Edge's own behavior: it happens with Lang Switcher stopped too.
- In Windows 11 Notepad, after the right Alt has been pressed alone on the English layout, a tap of Ctrl+Alt opens the
  keytips of the Notepad menu — Notepad does so without Lang Switcher too: the word to be fixed stays as it was, and the
  next word typed goes into the keytips. A restart of Windows ends it; until then, choose another key in the settings.
- Remote desktop. In an AnyDesk or RustDesk window on your own computer, Lang Switcher fixes a word with keys: it erases
  it and types the same keys again in the new layout. The keys become letters on the computer whose layout the
  remote-desktop program uses. In AnyDesk with the keyboard layout set to Auto or Local, and in RustDesk in the translate
  and legacy modes, that is your computer, and the word is fixed. In AnyDesk Remote and in RustDesk map (RustDesk's
  default), it is the remote computer, and the word stays as it was; there, run Lang Switcher on the remote computer and
  add `AnyDesk.exe` or `rustdesk.exe` to the exclusions on yours. Selected text in AnyDesk and RustDesk windows is not
  converted: the hotkey only switches the layout there. The replacement of symbols works in an AnyDesk window in every
  keyboard mode; in a RustDesk window the press knocks: RustDesk does not pass ready symbols to the remote computer. The
  change of case works in the windows of both, in every mode. In RustDesk's translate mode a hotkey with Shift
  (`Shift+F7`, for one) does not work: RustDesk passes only F7 on to the remote computer — choose a key without Shift.
  For Windows Remote Desktop Connection, run Lang Switcher on the remote computer; for TightVNC, on yours. If Lang
  Switcher runs on both computers, a double Shift in an AnyDesk or RustDesk window reaches the remote computer only as its
  first tap, and one copy fixes the word: yours; only your copy replaces symbols and changes case too.

## Reporting a problem or an idea

The tray menu → "Write to the author…" opens a short wizard: it collects what is useful (only what
you leave ticked), shows you the whole text, and sends it with **Send**. Or open an issue in
[Issues](https://github.com/panda-pishet-kod/lang-switcher/issues) — in English or Russian.
