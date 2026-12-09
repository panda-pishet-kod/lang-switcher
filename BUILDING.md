# Building from source · Сборка из исходников

[English](#english) · [Русский](#русский)

## English

### Building from source

```bash
cargo build --release
```

Before a release build:

```bash
cargo clippy -- -D warnings
```

```bash
cargo test
```

The tests are tied to the developer's machine (exactly two layouts, Russian and US) and are not
expected to pass unchanged elsewhere; this is a decision of the project, not a defect. Every push
is checked by [GitHub Actions](.github/workflows/ci.yml): `cargo fmt --check`, clippy of both
builds and `cargo test` without the 25 tests that need the author's machine (the list and the
reasons are in the workflow). The release
scripts, the installer and the signing are described in [the Russian part of this file](#русский) and in the
specification `SPEC.md`; like the other documents of the project, they are in Russian.

## Русский

### Что здесь лежит

| Файл | Назначение |
|---|---|
| `SPEC.md` | Техническое задание. **Только чтение.** Изменяется исключительно по прямому указанию пользователя |
| `.gitignore`, `.gitattributes` | Правила репозитория. Секреты не версионируются ни при каком условии |
| `src/` | Код продукта: 15 модулей по таблице §6.2 спецификации, `app.rs` (жизненный цикл процесса, решение R-18), `control.rs` (отладочный канал SEC-04a, только с фичей `testing`), `lib.rs` и `main.rs`; `letters.rs` — письма от автора и чтение ленты (FR-101, FR-102). Заглушек не осталось |
| `tests/` | Интеграционные тесты по модулям и сквозной стенд приёмки §11.5 в `tests/e2e/` |
| `res/`, `build.rs`, `app.rc` | Иконки, `VERSIONINFO`, диалоговые шаблоны. Встраиваются через `embed-resource` |
| `app.manifest`, `app-dev.manifest` | Манифесты: с `uiAccess` — полного образа; без него — отладочной сборки и запасного образа. Выбор — в `build.rs`, по профилю сборки и переменной `LANGSW_NO_UIACCESS` |
| `tools/` | Скрипты сборки поставки: `release.ps1` (сборка обоих образов, проверка критерия 8, подпись), `build-installer.ps1`, `make-cert.ps1`, `make-icons.ps1`, `make-installer-art.ps1` (картинки мастера установки: бамбук и логотип сайта автора), `verify-criterion8.ps1`, `verify-icons.ps1`, `verify-one-body.ps1` (полный и запасной образы — одно тело), `verify-perimeter.ps1` (NFR-07, критерий 4, адреса SEC-03), `verify-version.ps1`, `accept-clean-machine.ps1` (приёмка установщика на чистой машине); ленты автора касаются `make-news-key.ps1` (ключи подписи) и `sign-news.ps1` (подпись файла ленты) — оба работают у автора, в программу не входят |
| `installer/` | `LangSwitcher.iss` — сценарий Inno Setup; `local-trust.ps1` — помощник установщика, делающий полный образ доверенным на машине пользователя; `lang/` — свои сообщения установщика на его языках; `art/` — фон мастера и логотип подписи автора, светлые и тёмные, по размеру на каждый масштаб экрана (их рисует `tools/make-installer-art.ps1`); `Output/` — собранный подписанный установщик |

Артефакты сборки в репозиторий не попадают: переменная `CARGO_TARGET_DIR` уводит их
в каталог, заданный ею; без неё `cargo` пишет в `target\`, и `.gitignore` не пускает его в дерево.
В каталоге проекта — только чистый код.

### Где всё остальное

Контур проекта — состояние, бэклог, решения, вопросы, точные версии инструментов, отчёты этапов,
— инструментарий (rustup, cargo, Build Tools, Inno Setup), микро-crate'ы для проверки отдельных
черт поведения Win32, сборки, установщики и публичная часть сертификата живут у автора вне
репозитория. Скрипты поставки находят папки машины через переменные окружения — раздел ниже.
Ссылки в коде и комментариях вида «решение 120.4», `DECISIONS`, `STATE.md`, `TOOLCHAIN.md`,
`scratchpad-…` ведут в этот внутренний журнал автора; он не публикуется.

### Сборка

```bash
cargo build --release
```

Перед каждой сборкой Release обязательны (§11.4 спецификации):

```bash
cargo clippy -- -D warnings
```

```bash
cargo test
```

### Переменные окружения поставки

| Переменная | Что задаёт | Без неё |
|---|---|---|
| `LANGSW_ARTIFACTS` | папку подписанного образа, установщика и публичного сертификата | `dist\` в корне репозитория |
| `LANGSW_ISCC`, `LANGSW_SIGNTOOL` | пути к `ISCC.exe` (Inno Setup 6) и `signtool.exe` (Windows SDK) | поиск в `PATH`, затем в Program Files и Windows Kits |
| `LANGSW_NEWS_KEYS` | папку ключей подписи ленты автора | `make-news-key.ps1` и `sign-news.ps1 -Reserve` отказываются |
| `LANGSW_NEWS_SITE`, `LANGSW_CONTROL` | файл ленты для теста `tests\feed.rs`; папку контура для стенда `tests\e2e` | тест печатает `SKIPPED_NO_NEWS_SITE`; стенд пишет в `<target>\e2e-reports\` |

Удобнее всего задать их в `tools\local.ps1` — файл не отслеживается; образец — `tools\local.example.ps1`.

### Три образа

Это не удобство, а следствие устройства `uiAccess` (§8.2 спецификации).

| Образ | Манифест | Расположение | Назначение |
|---|---|---|---|
| Debug | без `uiAccess` | любое | Разработка. Покрывает всё, кроме элевированных окон |
| Release, полный — `LangSwitcher.exe` | `uiAccess="true"` | `%ProgramFiles%\Lang_Switcher` | Поставка: работает и в окнах программ, запущенных от имени администратора |
| Release, запасной — `LangSwitcher-base.exe` | без `uiAccess` (`LANGSW_NO_UIACCESS=1`) | `%ProgramFiles%\Lang_Switcher` | Поставка там, где полному образу машина не доверяет: тот же код, окна администратора недоступны |

Полный и запасной образы — одна сборка: `tools\verify-one-body.ps1` проверяет, что они
различаются манифестом и полями, которые компоновщик выводит из содержимого файла, и больше ничем.
Полный образ **обязан** быть подписан сертификатом, которому машина доверяет, и лежать
в `%ProgramFiles%`. Как Windows отказывает иначе, **измерено** — и это три разных исхода:

- подписи машина не доверяет, запуск через `ShellExecute` (так запускают «Пуск» и Проводник) —
  программа не запускается вовсе: ошибка 8235, «Сервер возвратил ссылку»;
- запуск через `CreateProcess` — ошибка `740 (ERROR_ELEVATION_REQUIRED)` в любой папке и при любой
  подписи: флаг `uiAccess` ставит служба AppInfo, а до неё доходит только `ShellExecute`;
- подпись доверена, но файл вне `%ProgramFiles%` — программа запускается с `UIAccess = 0`, то есть
  без полномочий обхода UIPI, и не видит окон администратора.

### Безопасность при разработке

Программа ставит глобальный клавиатурный хук. Неисправная сборка способна поглотить
весь клавиатурный ввод в системе, лишив возможности переключиться на другое окно.

Защита (§4.11 спецификации):

- **`Ctrl+Alt+Shift+F12`** — аварийное снятие всех хуков и завершение процесса.
  Обрабатывается **первой**, до любой другой логики, и присутствует в обеих конфигурациях сборки.
- Отладочная сборка сама завершается через 10 минут после запуска.
  Значение задаётся переменной `LANGSW_DEBUG_TIMEOUT_SEC` (по умолчанию `600`).
- Обработчик паники снимает хуки до аварийного завершения.
