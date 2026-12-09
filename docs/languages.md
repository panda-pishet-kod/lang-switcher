# Interface languages and keyboard layouts

English · [Русский](languages.ru.md) · [All documents](README.md)

**The interface** speaks 66 languages — 64 languages, Serbian and Uzbek in both of their scripts;
Hebrew, Arabic, Urdu, Persian and Uyghur read right to left. The language list of the settings puts
the language of Windows, English, the languages of your keyboard layouts and Russian on top, and the
rest by name.

<details>
<summary>All 66 interface languages</summary>

English, Russian, Ukrainian, German, French, Spanish, Portuguese, Italian, Polish, Czech, Turkish,
Greek, Hebrew, Arabic, Hindi, Bengali, Urdu, Punjabi, Marathi, Telugu, Tamil, Persian, Gujarati,
Thai, Kannada, Odia, Malayalam, Uzbek (Latin and Cyrillic), Nepali, Assamese, Azerbaijani, Khmer,
Kazakh, Serbian (Cyrillic and Latin), Uyghur, Bulgarian, Armenian, Lao, Belarusian, Tatar, Georgian,
Macedonian, Vietnamese, Dutch, Romanian, Hungarian, Swedish, Albanian, Danish, Finnish, Croatian,
Slovak, Norwegian Bokmål, Lithuanian, Slovenian, Bosnian, Latvian, Estonian, Welsh, Maltese,
Icelandic, Luxembourgish, Māori and Norwegian Nynorsk.

</details>

**Typing.** The program converts between any two Windows keyboard layouts installed on your
computer, except layouts with an IME (Chinese, Japanese, Korean), where a character is built from
several keys in a candidate window. It was **measured** on the layouts of Windows 11 for **102
languages — 107 combinations of a language and a script** (96, plus 11 smaller scripts): 16
Cyrillic, 45 Latin with letters of their own, 34 with a script of their own (Arabic, Hebrew, Greek,
Armenian, Georgian, Thai, the Indian scripts and more) and Fula in ADLaM; then 11 smaller scripts
(Cherokee, Javanese, Inuktitut in syllabics and in Latin letters, and others). Azerbaijani, Serbian,
Mongolian, Central Atlas Tamazight and Inuktitut are each counted with two scripts.

<details>
<summary>The finer points</summary>

- Letters a layout gives only with `AltGr`, dead keys (two in a row as well: BÉPO `´`, `´`, `o` is
  `ő`) and keys that print several characters at once (Arabic `لا`, Indian conjuncts) are
  converted the way Windows itself types them.
- Text in scripts with signs above and below the letters is erased and selected exactly: the
  program counts letters the way Windows does (Thai `สวัสดี` is 4 letters and 6 code points).
  In Notepad of Windows 11 the `backspace` method goes by the selection, like `auto`: that field
  loses or repeats characters of an insertion after `Backspace`, and it takes a typed Tamil
  consonant with its pulli (`க்`) off sometimes with one press, sometimes with two. The first press
  over a typed word selects it there by its position in the text, not by caret stops: one stop or
  three on the Tamil conjunct `க்ஷ`, and no count is right for both.
- When a key of the layout is ambiguous (Arabic 101: `لا` is one key, `B`, and also two, `G` and
  `H`) and the word was not typed just now, the program picks the reading that is more probable in
  the target language. It has letter statistics for English, French, Spanish and Russian, and since
  1.2.0 for Arabic, Persian, Indonesian, Hindi, Tamil and Sinhala.
- The level of the right `Ctrl` of Canadian Multilingual Standard (the only layout of Windows with
  such a level, Japanese aside) converts into the same level of a layout that has it; a target
  layout without it does not take such a word, and the program sounds a refusal instead.
- In selected text the program cannot see `CapsLock`, and a character the target layout does not
  have is carried over as it is.

</details>

**Where the letter statistics come from:** public-domain books of Project Gutenberg (English,
French, Spanish, Russian) and the Leipzig Corpora Collection, Universität Leipzig, licensed CC BY
(the six languages of 1.2.0; the Sinhala corpus is drawn from Wikipedia, CC BY-SA). Only tables of
letter frequencies are in the program, not the texts.
