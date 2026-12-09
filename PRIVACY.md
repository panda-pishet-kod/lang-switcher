# Privacy · Приватность

[English](#english) · [Русский](#русский)

## English

### Security and trust

*Why the program asks Windows for `uiAccess`, the full and the base version, and the signature: [docs/certificate.md](docs/certificate.md#why-the-program-asks-windows-for-uiaccess-the-two-versions-the-signature).*

A program that sees every key you press has to earn trust. What it does and does not do, in short;
the details, and how to report a vulnerability, are in [SECURITY.md](SECURITY.md).

Your keystrokes are **never** written to disk — not to the log, not to the settings, not to
temporary files. In a password field the program keeps no record of your keys at all.

**Crash details — always.** Since 2.0.0 the program keeps one small file, `%APPDATA%\Lang_Switcher\blackbox.txt`
(at most 4 KB, rewritten in place, never grows): when it started, its last sign of life (every 10 minutes), the
last sleep, hibernation and wake-up, the keyboard hook put back, and — if it crashed — where: the place in its own
source and the thread, or the error code and offset. That is how the next start knows the previous run ended
unexpectedly (closed by somebody, out of memory, lost after hibernation) and offers to tell the author; a restart
or shutdown of Windows is not a failure. No key, character, window or program name is in it.

**The full journal — only if you switch it on** («Keep a journal» in the settings; off by default, and then its
files do not exist). It writes program events to `%APPDATA%\Lang_Switcher\diag.log` (and `diag.old.log`): start
and exit, the end of the previous run, the place of a crash, sleep and wake, locking the session, the hook put back,
one line per conversion of a selection with milliseconds. Never a key, a character, a window or program name. A
failure in a loop cannot flood it: repeats fold into one line, an operation writes at most one line a second after
the first twenty, and a storm of more than 200 lines a minute stops writing until a minute of quiet. Two files of
256 KB — never more than 512 KB; entries older than 7 days delete themselves. An ordinary day is about 7 KB.

**What goes over the network, and when.**

Once a day Lang Switcher reads a short news file from the author's site; it sends nothing about your
computer. When a new version comes out, the program downloads it from the same site by itself,
checks the author's signature and installs it while the computer is idle. After an important update
a small window by the tray icon tells you once what is new; it is turned off in the settings («Tell
me about program updates»).

A message to the author from the wizard goes to the site only when you press **Send** yourself —
exactly the text you saw before sending; a way to contact you is optional.

How it works, in detail:

- **The news file** is `https://panda-pishet-kod.dev/langswitcher/news.toml` — one `GET` request
  with no parameters — but once: the first read after an installation (when the program creates its
  settings file itself) adds `?first=1` to the address, with no number and nothing about the
  computer, and stops after the site's first answer; an update sends no such mark. The header
  carries only the name and the version number of the program, for example `LangSwitcher/1.6.0`.
  If it does not come, the next try is not before tomorrow. Letters and news
  from it can be turned off in the settings file (`[letters] feed = false`). The last good copy
  of the file is kept in `%APPDATA%\Lang_Switcher\news.toml`, its signature is checked again at
  every start, and the uninstaller removes it.
- **Updates** are installed not by the program itself but by a separate file without a window,
  `LangSwitcherUpdate.exe`, a scheduled task "Lang Switcher Update" running as the system. It takes
  the installer only from the `/langswitcher/files/` folder of the same site; its size and SHA-256
  must match the ones signed in the news file, and its version must be newer than yours. If the new
  version does not start, the previous one comes back. The updater reads the same news file at
  most once a day whether letters and news are on or off — that is how it learns of a new version —
  with the same header and never with the `?first=1` mark.
- **A message from the wizard** is one `POST` request to
  `https://panda-pishet-kod.dev/langswitcher/feedback`, sent only when you press **Send** or
  **Retry**. It carries the text of the message as it stands in the window, the language of the
  interface, the kind of message (a problem or a suggestion), the version of the program, your
  contact if you typed one, and a random number of the request so that the site does not file a
  repeat twice. The program waits for the answer no longer than 15 seconds. If the site does not
  answer, the wizard offers to send the same text by email to `lang.switcher@panda-pishet-kod.dev`
  or to save it to a file.
- **A picture of an author's card** (since 1.9.0). A card is a letter from the author with a picture,
  shown once in its term. Only when the news file names one does the program download its picture —
  one PNG or JPEG, one `GET` request after a good read of the news file, only from the
  `/langswitcher/cards/` folder of the same site, no sooner than a week before the term and no larger
  than 1 MB. Its size and SHA-256 must match the ones signed in the news file before the picture is
  opened at all. It is kept in `%APPDATA%\Lang_Switcher\cards\` and deleted when the term is over;
  the uninstaller removes the folder. With no card in the news file there is no such request, and
  with letters and news turned off there are no cards.

There is no other network activity. The details are in section 9 of the specification (in Russian).

## Русский

### Приватность

Нажатия клавиш **никогда** не записываются на диск — ни в журнал, ни в конфигурацию,
ни во временные файлы.

**Сведения о сбоях — всегда.** С 2.0.0 программа хранит один маленький файл
`%APPDATA%\Lang_Switcher\blackbox.txt` (до 4 КБ, перезаписывается, не растёт): когда запущена, последний
признак жизни (раз в 10 минут), последние сон, гибернацию и пробуждение, переустановку перехватчика и — если
программа упала — где: место в её исходнике и поток или код ошибки и смещение. По нему следующий запуск
узнаёт, что прошлый закончился неожиданно (программу закрыли, кончилась память, она пропала после гибернации),
и предлагает написать автору; перезагрузка и выключение Windows сбоем не считаются. Ни одной клавиши, знака,
имени окна или программы в нём нет.

**Полный журнал — только если вы его включите** («Вести журнал» в настройках; по умолчанию выключен, и тогда
его файлов нет). Он пишет события программы в `%APPDATA%\Lang_Switcher\diag.log` (и `diag.old.log`): старт и
выход, конец прошлого запуска, место падения, сон и пробуждение, блокировку сеанса, переустановку перехватчика,
одну строку на перевод выделения с миллисекундами. Ни клавиш, ни знаков, ни имён окон и программ. Сбой в цикле
его не засыплет: повторы сворачиваются в одну строку, операция после первых двадцати пишет не чаще раза в
секунду, а шквал больше 200 строк в минуту останавливает запись до минуты тишины. Два файла по 256 КБ — не
больше 512 КБ; записи старше 7 дней удаляются сами. Обычные сутки — около 7 КБ.

Раз в сутки Lang Switcher читает с сайта автора короткий файл новостей; о вашем компьютере он
ничего не передаёт. Когда выходит новая версия, программа сама скачивает её с того же сайта,
проверяет подпись автора и устанавливает, пока компьютер простаивает. После важного обновления у
значка один раз появится небольшое окно о том, что нового; выключается оно в настройках
(«Сообщать об обновлениях программы»).

Обращение к автору из мастера уходит на сайт, только когда вы сами нажмёте «Отправить», — ровно
тот текст, который вы видели перед отправкой; контакт для связи — по желанию.

Как это устроено. Файл новостей — `https://panda-pishet-kod.dev/langswitcher/news.toml`, один
запрос `GET` без параметров — кроме одного раза: первое чтение после установки (когда программа
сама создаёт файл настроек) добавляет к адресу `?first=1`, без номера и без сведений о компьютере,
и после первого ответа сайта больше этого не делает; при обновлении отметки нет. В заголовке —
только имя и номер версии программы, например `LangSwitcher/1.6.0`. Если файл не получен, следующая попытка — не
раньше чем назавтра. Письма и новости из него отключаются в файле настроек
(`[letters] feed = false`). Последняя удачно прочитанная копия файла хранится в
`%APPDATA%\Lang_Switcher\news.toml`, её подпись проверяется заново при каждом запуске, а
деинсталлятор её удаляет. Скачивает и ставит новую версию не сама программа, а отдельный
файл `LangSwitcherUpdate.exe` без окна — задача планировщика «Lang Switcher Update» от имени
системы: установщик берётся только из папки `/langswitcher/files/` того же сайта, его размер и
SHA-256 должны совпасть с подписанными в файле новостей, версия должна быть новее установленной;
если новая версия не запустится, вернётся прежняя (SPEC, SEC-10). На время установки программа
ненадолго закрывается и затем запускается снова. Обращение из мастера «Написать автору» — один
запрос `POST` на `https://panda-pishet-kod.dev/langswitcher/feedback`, только по нажатию
«Отправить» или «Повторить»: текст обращения, как он стоит в окне, язык интерфейса, тип обращения
(ошибка или пожелание), версия программы, контакт, если вы его вписали, и случайный номер
запроса, по которому сайт не запишет повтор дважды; ждать ответа программа будет не дольше
15 секунд. Если сайт не ответил, мастер предложит отправить то же письмом на
`lang.switcher@panda-pishet-kod.dev` или сохранить в файл. Открытка автора (с 1.9.0) — письмо
автора с картинкой, которое показывается один раз в свой срок. Картинку открытки программа
скачивает, только если её называет файл новостей: один запрос `GET` после удачного чтения, только
из папки `/langswitcher/cards/` того же сайта, не раньше чем за неделю до срока и не больше 1 МБ;
её размер и SHA-256 должны совпасть с подписанными в файле новостей, прежде чем картинка вообще
будет открыта. Хранится она в `%APPDATA%\Lang_Switcher\cards\` и стирается после срока;
деинсталлятор удаляет папку. Без открытки в файле новостей такого запроса нет, а при выключенных
письмах и новостях нет и открыток. Иной сетевой активности нет.
Буфер набора обнуляется явной перезаписью, а не пометкой «пуст».
В поле ввода пароля буфер не ведётся — защита реализована и покрыта тестами.

Подробно — раздел 9 спецификации.
