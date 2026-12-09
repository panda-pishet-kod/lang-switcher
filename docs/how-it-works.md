# Lang Switcher: how it works

English · [Русский](how-it-works.ru.md) · [All documents](README.md)

<img src="img/lang-switcher-demo.gif" width="800" alt="Lang Switcher in Notepad: руддщ, typed with the Russian layout on, becomes hello after one press of Pause/Break and the layout switches to English; then the same with the Hebrew layout">

**Lang Switcher fixes text typed in the wrong keyboard layout.** You meant to type `hello`, but the
Russian layout was on, so the screen shows `руддщ`. Press `Pause/Break`: the word becomes `hello`,
and the window switches to the English layout. Press it again and you get the original back,
exactly as you typed it. One key, no setup, nothing to learn.


**Download:** [Releases](https://github.com/panda-pishet-kod/lang-switcher/releases/latest) of this repository · [the download page](https://panda-pishet-kod.dev/en/langswitcher/download/) of the site. Windows 10 and 11.

**How it differs from auto-switchers.**

- **It fixes, it does not guess.** The program does not decide for you which word is wrong and
  changes nothing on its own: a word is converted only when you press the key, so a word that was
  right is never "corrected".
- **One key.** `Pause/Break` by default; another key, a combination or a double tap of `Shift` if
  you prefer.
- **The original comes back byte for byte.** A second press restores exactly what you typed: the
  program keeps the keys you pressed, not the converted text.

A small tray program, free and open source under `MIT OR Apache-2.0`, with the interface in 66
languages.

<table>
  <tr>
    <td align="center" valign="top"><img src="img/en-tray-menu.png" width="546" alt="The tray menu: Lang Switcher, Working at the top; then Suspend with its key Pause, Settings…, the switch Start when I sign in, Write to the author…, About, Exit"><br>The tray menu</td>
  </tr>
  <tr>
    <td align="center" valign="top"><img src="img/en-settings.png" width="800" alt="The settings window: the sections General, Hotkey, Layouts, Exclusions and Diagnostics on the left; General is open with the switches Start when I sign in, Sound feedback, Fix the selected text, Layout flag in the tray and Tell me about program updates, the interface language, Found a mistake in the translation?, the appearance; Close at the bottom"><br>Settings</td>
  </tr>
</table>

[Program page](https://panda-pishet-kod.dev/en/langswitcher/) · [Keyboard layout converter](https://panda-pishet-kod.dev/en/keyboard-layout-converter/) · [Questions and answers](https://panda-pishet-kod.dev/en/langswitcher/docs/) · [No Pause/Break key on your laptop?](https://panda-pishet-kod.dev/en/langswitcher/docs/hotkey/)

**Status:** version **2.0.0**; the interface speaks **66 languages** (see [Languages](languages.md)).
What changed in each version is in [CHANGELOG.md](../CHANGELOG.md) and on the [Releases](https://github.com/panda-pishet-kod/lang-switcher/releases) page.

## How it works

- **The word you just typed.** Lang Switcher remembers the keys you pressed — the keys, not the
  text — and on `Pause/Break` retypes them in the other layout, erasing the wrong word first. A
  second press goes back, character for character, because the program keeps the keys themselves
  and never overwrites them with the result.
- **Selected text.** Select any text, press `Pause/Break`, and the selection is converted. The
  clipboard is put back exactly as it was afterwards, every format of it.
- **Nothing typed, nothing selected.** Press `Pause/Break` and the layout switches to the next one
  of the program's cycle; press again to go on, or back with two layouts. In a password field the
  key only switches the layout and never converts what was typed.
- **Which layouts.** By default, the two layouts you use most; you can name a pair or a cycle of
  several in the settings window.
- **Where.** Notepad, Word, browsers, messengers, Windows Terminal and the classic console. It also
  works in programs run as administrator. In password fields the program keeps no record of your
  keys at all.
- **The tray icon (since 2.0.0).** «Tray icon» in «General» of the settings: «Standard» — the
  program's icon, as before; «Flag» — the flag of the current layout; «Letters» — two letters of the
  current layout's language (RU, EN) in semibold type the size of the whole icon, with no plate: dark on
  a light taskbar and light on a dark one. A left click on the icon opens the list of keyboard layouts of
  Windows whatever the icon; the right click opens the menu, and the menu has «Layouts…» too. With the
  letters the Windows language indicator (ENG) by the clock shows the same thing twice: when «Letters» is
  chosen, a small window by the tray tells how to hide it — the program itself does not change that
  setting of Windows.
