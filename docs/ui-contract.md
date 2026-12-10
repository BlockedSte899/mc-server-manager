# UI contract (Rust + Slint, все экраны и desktop lifecycle, §§1–18)

Источник истины для интерфейса, генерируемого из `app/ui/*.slint` через
`slint::include_modules!()` (`app/src/lib.rs`, lib-крейт
`mc_server_manager_lib`). Имена в `.slint` — kebab-case, на стороне Rust —
snake_case (геттеры `get_*`, сеттеры `set_*`, коллбеки `on_*`/`invoke_*`).
Документ включает все перенесённые экраны. §§9–18 расширяют ранние таблицы;
при чтении старых поэтапных описаний применяется итоговый контракт ниже.

Компиляция UI: `app/build.rs` → `slint_build::compile_with_config` с
`.with_debug_info(true)` — эквивалент `SLINT_EMIT_DEBUG_INFO=1`. Debug info
встраивает element type names/ids в сгенерированный компонент; без него не
работают ни `get_element_tree`/`find_elements_by_id` MCP-сервера, ни
`ElementHandle::find_by_element_id` в тестах.

## 1. AppWindow (корень)

Таблица свойств root-компонента; все — зеркала состояния глобалов
(источник истины — сами глобалы, см. §2), предназначены для Rust-стороны и
для проверки состояния.

| .slint | Rust | Тип | Нач. значение | Источник |
|---|---|---|---|---|
| `current-screen` | `get_current_screen()` | string | `"servers"` | `Nav.current-screen` |
| `server-count` | `get_server_count()` | int | `0` | `ServersModel.items.length` |
| `has-servers` | `get_has_servers()` | bool | `false` | `ServersModel.items.length > 0` |
| `toast-count` | `get_toast_count()` | int | `0` | `ToastsModel.items.length` |

Действия идут через коллбеки глобалов (§2, §9). Root `copy-text(string)` —
внутренний clipboard-adapter: скрытый TextInput.select-all()/copy(), не shell.

Разметка: `ServersScreen` при `current-screen == "servers"`, `ServerScreen`
 при `"server"`, `SettingsScreen` при `"settings"`, `WizardScreen` при `"wizard"`,
`ImportScreen` при `"import"`. `PlaceholderScreen` — только defensive fallback
для неизвестного route, не экран миграции: поддерживаемая навигация туда не ведёт.
Back to Servers возвращает на серверы. Поверх всего
— тост-стек (360 px, правый нижний угол); TestProbe-зеркала объявлены раньше
экранов, чтобы присутствовать в дереве независимо от активного экрана.

### TestProbe-элементы (адресация через element id)

`TestProbe` — безмолвный 1×1 px элемент с `opacity: 0` и
`accessible-role: text`, чей `accessible-label` несёт значение состояния
(см. §4). Не требует переименования ни одного существующего свойства.

| Element id (`component::name`) | Значение (accessible-label) | Где живёт | Жизненный цикл |
|---|---|---|---|
| `AppWindow::probe-current-screen` | `servers\|server\|settings\|import\|wizard` | AppWindow | всегда |
| `AppWindow::probe-server-count` | число, `"0"`… | AppWindow | всегда |
| `AppWindow::probe-has-servers` | `"true"` / `"false"` | AppWindow | всегда |
| `AppWindow::probe-toast-count` | число активных тостов | AppWindow | всегда |
| `ServersScreen::probe-confirm-dialog` | `"closed"` / `"delete"` / `"restart"` | ServersScreen | только пока активен экран Servers |

Оговорка: зонды внутри `if`-ветки существуют только пока условие активно
(экран размонтируется — элемент исчезает из дерева, поиск вернёт пусто).
Это не ошибка, а результат архитектуры состояний: диалоги могут быть
открыты только пока активен экран Servers.

## 2. Глобалы (`ui/widgets.slint`, ре-экспорт из appwindow.slint)

### Nav

| Элемент | Тип | Нач. | Кем меняется |
|---|---|---|---|
| `current-screen` (in-out) | string | `"servers"` | экраны напрямую (`= "wizard"`/`"import"`), `open-server`, Rust через `set_current_screen`; допустимые значения: `servers\|server\|settings\|import\|wizard` |
| `server-id` (in-out) | string | `""` | `ServersModel.open_server` |

Кнопка `ServersScreen::settings` вызывает `SettingsModel.open()`, не просто
меняет Nav: open начинает отдельную draft-сессию. Обратный переход —
`SettingsModel.back()`, который также отменяет preview и поздние ответы.

### ServersModel

| Элемент | Тип/сигнатура | Комментарий |
|---|---|---|
| `items` (in-out) | `[ServerItem]` | модель карточек; заливается в bridge.rs (refresh 4 с + точечные патчи событий) |
| `start(id)` | callback string | прямое действие: `process::start` |
| `stop(id)` | callback string | прямое действие: `process::stop` |
| `restart(id)` | callback string | вызывается ПОСЛЕ подтверждения диалогом; порядок stop → fresh meta → start |
| `delete(id)` | callback string | ПОСЛЕ подтверждения: `manager::delete_server`; успех — тост + refresh |
| `open-server(id)` | callback string | `Nav.server-id = id; Nav.current-screen = "server"`; ServerView + новая загрузка console tail, см. §9 |

Реализация lifecycle-коллбеков — `src-tauri/src/bridge.rs::connect`, open-server —
`src-tauri/src/server_view.rs::ServerBridge::connect` (tokio-задачи
на стороне моста; ошибки выполнения показываются тостами).

### ToastsModel

| Элемент | Тип/сигнатура | Комментарий |
|---|---|---|
| `items` | in-out `[ToastItem]` | модель стека |
| `push(message, kind)` | callback string,string | реализован в bridge.rs: push + авто-скрытие 4.5 с (`TOAST_HIDE_AFTER`) + лимит 5 (`TOAST_LIMIT`: самые старые удаляются). kind = `info\|success\|error` (цвет полосы — в разметке) |

`AppWindow::{toast-stack,toast-scroll,toast-card}` anchors the stack at bottom
right. Cards start at 36px with vertically centered one-line text and have 8px
vertical gaps. Slint measures up to four complete wrapped lines of the actual
message at the same font and width as the full text. Longer messages scroll
within the card to the end; `ToastCard::message-view` exposes the full accessible
message without scrolling. The stack scrolls above 240px. Model order,
lifetime, limit and semantic accent colors are unchanged.

## 3. ServersScreen (`ui/servers-screen.slint`)

### Свойства

| .slint | Rust | Тип | Нач. | Комментарий |
|---|---|---|---|---|
| `confirm-delete` | — (не читается Rust-тестами, смотри пробу `ServersScreen::probe-confirm-dialog`) | bool | `false` | открыт ли delete-ConfirmDialog; связан с диалогом через `open <=>` |
| `confirm-restart` | — (смотри ту же пробу) | bool | `false` | открыт ли restart-ConfirmDialog |
| `server-count` (private) | — | int | `0` | привязка к `ServersModel.items.length`; зеркалится в root `server-count` |
| `pending-id`, `pending-name` (private) | — | string | — | цель открытого диалога подтверждения |

Коллбеки компонента — только внутренние: `ServerCard.request-delete()`,
`ServerCard.request-restart()` (открывают диалог; сама команда уходит через
`ServersModel.delete`/`restart` после `confirmed`).

### Состав

- Header: логотип40px + BrassMC, отдельный заголовок «Servers», счётчик («N servers»), New Server (brand primary),
  Velocity Proxy (outline); Settings/Import доступны как подписанные для a11y
  utility icon buttons с tooltip. Wizard/Import callbacks прежние (§16).
- Пустое состояние при `server-count == 0` с кнопкой New Server.
- Карточная сетка `ServerCard` (ScrollView, колонки адаптивные по ширине);
  клик только по body карточки → `open-server`, footer не всплывает в body.
- ConfirmDialog ×2 (Delete server — danger; Restart server).

### Display-name modal (desktop hybrid)

`ServerCard::edit-name` is a non-bubbling footer icon immediately before Manage
(gear), label `Edit display name`, full server name in its description/tooltip.
`ServersModel.rename(id)` requires exactly one displayed row and its physical
origin installed atomically with that inventory. Fresh admission compares that
origin with the exact directory identity and a unique physical inventory, never
uses JSON IDs to redirect a card. Mismatched folder/ID and all duplicate claims
are excluded uniformly, including an otherwise legitimate sibling. The fresh
metadata/name, settings root/epoch and navigation revision are captured asynchronously.
Full inventory publication is centralized in `bridge::{scan_cards,publish_cards}`:
the opaque inventory carries metadata AND exact origins with one epoch/revision/
icon-policy fence. Periodic refresh and every successful Wizard Create/Import
completion use that same UI installation point. Commit presentation retains
existing live status/icons, patches fresh metadata, and gives new rows their
physical origins BEFORE any routing or pencil can observe them. A stale commit
snapshot cannot replace either half or route using an old row; ambiguous IDs
remain excluded on both pathways. No periodic refresh is required to enable a
newly created/imported card's first rename.
New in-out state: `rename-open/loading/ready/saving:bool`, `rename-id/original/draft/error:string`.
`ready` is true only after an accepted fresh baseline; loading/error-without-
baseline never exposes editable inputs or an enabled Save.
`save-name()` validates trimmed1–120 Unicode characters without controls;
`cancel-name()` discards without IO, is disabled after a save is admitted.
The modal uses `ServersScreen::{name-overlay,name-input,cancel-name,save-name}`;
the input label is `Server display name`. Focus is on the input after readiness
(Cancel while loading); Enter in the input never implicitly submits. The complete
Tab cycle includes input/Cancel/Save; close restores the same card's pencil.
Escape cancels only before saving; background cards/header are unavailable.
`Nav.rename-suspended()` invalidates an unsubmitted modal on route change.
Settings/Wizard/server-open production callbacks refuse navigation while open.
Direct lifecycle start/stop/restart/delete callbacks also refuse admission.

`services/server/display_name.rs` modifies **only** JSON `name`. ID/path, worlds,
proxy/game config, optional/unknown fields (including their absence) are retained.
Running is permitted; `runtime::reserve(...,false)` excludes backup/core-change/
delete/other app metadata operations. The reservation lives in the blocking
atomic tempfile+sync+persist transaction even if its caller is dropped. Fresh
JSON/name/ID, root epoch and exact captured directory are rechecked; a changed
name/ambiguous legacy metadata is an error, not an implicit migration.
Linux reads/writes are relative to the pinned directory handle with no-follow,
mount-checked regular bounded metadata reads and byte conflict checks before
replacement. Duplicate object keys at any depth fail closed. Publication patches
only the top-level name's original string span: all other bytes, whitespace,
escapes and unknown numeric precision are retained, not Value-reserialized.
Other platforms fail closed until equivalent handle-bound publication is
implemented (localized error, no pathname-based mutation fallback).
Successful save increments `core.servers_revision` in the worker before returning
its result; queued old inventories and pending gear-open replies are rejected.
The accepted result projects only name/initial into the displayed card.
External programs are not locked by app reservations: byte checks detect edits
before publication, but are not an OS-wide atomic compare-and-swap.

Header logo/wordmark share a compact48px theme card; the old separator before
Servers is removed. Original logo sources/40px geometry and IDs are unchanged.

### ServerItem (структура модели, задана в widgets.slint)

Поля — kebab в .slint → snake в Rust; данные собирает `bridge.rs::build_items`
из `services/server/manager::ServerMeta` + `process::status()` + кэша
метрик/игроков + декодированных иконок (`server-icon.png`, декод только при
смене mtime).

| Поле | Тип | Описание |
|---|---|---|
| `id` | string | идентификатор сервера (slug) |
| `name` | string | display name |
| `name-initial` | string | read-only UI projection: первый Unicode scalar name в uppercase (возможна экспансия ß→SS), пустой name → `?`; не новое persisted поле |
| `status` | string | `running\|stopped\|starting\|stopping` (пустой StatusInfo → `stopped`) |
| `core` | string | vanilla/fabric/paper/velocity/… |
| `mc-version` | string | версия Minecraft |
| `loader-version` | string | read-only UI projection существующего `ServerMeta.loader_version`; None → пустая строка; не новое persisted поле |
| `is-proxy` | bool | core == velocity |
| `players-online` | int | `-1` = неизвестно |
| `cpu-percent` | float | `-1.0` = нет данных (sysinfo) |
| `mem-used-mib` | int | MiB; `0` = нет данных (raw bytes / 1048576, i32) |
| `mem-max-mib` | int | MiB (`max_ram`, кламп до i32::MAX) |
| `icon` | image | пустая = плейсхолдер-глиф |

### ToastItem

`message: string`, `kind: string` (`info\|success\|error`).

## 4. Тестируемость: TestProbe вместо @testable

Slint 1.18 **не имеет** атрибута `@testable` у свойств (проверено по исходникам
компилятора 1.18.1). Состояние, проверяемое через embedded MCP-сервер / Rust
testing backend, устроено так:

- **element id** — каждый проверяемый элемент имеет осмысленное имя в разметке
  (`probe-*`, кнопки/зонды) — адресация через `find_elements_by_id`
  (MCP) / `ElementHandle::find_by_element_id`, требует debug info из build.rs;
- **поля accessible-*** — читаемая поверхность MCP
  (`get_element_properties`): `accessible-label`, `accessible-role` и пр.
  Свойство «@testable-класса» (значение состояния) у нас — `accessible-label`
  на TestProbe-элементе;
- **Rust-сторона** — читает зеркала напрямую (`get_current_screen` и т.д.).

Пример из `tests/ui_smoke.rs`: `ElementHandle::find_by_element_id(&app,
"AppWindow::probe-server-count")` → `probe.accessible_label() == Some("0")`.

## 5. Accessible-подписи (кликабельность по имени)

Общие правила: каждый кастомный кнопочный компонент объявляет
`accessible-role: button` + `accessible-label`; внутренние `Text` скрыты
из a11y-дерева (`accessible-role: none`), чтобы поиск по имени возвращал
ровно одну кнопку.

| Компонент / элемент | accessible-label | Источник значения |
|---|---|---|
| `IconButton` (Servers toolbar + empty state) | свойство `label` | New Server, Velocity Proxy, Settings, Import; прежние подписи и element IDs сохранены |
| `IconButton` (Servers footer) | свойство `label` | Start / Stop, Restart, Console, Manage, Delete; context/full server name в accessible-description и tooltip, только Start/Stop имеет видимый текст |
| `GhostButton` (PlaceholderScreen) | свойство `label` | Back to Servers |
| `ActionButton` (ConfirmDialog) | свойство `label` | Cancel, confirm-label (= «Delete» / «Restart»); прежний private DialogButton |
| ConfirmDialog «✕» | `"Close"` | фиксированная |
| `ServerCard` (корень карточки) | `"Open server " + name` | динамически по модели |

Двусмысленность (принять, не менять): card-кнопки «Delete»/«Restart» и
confirm-кнопка открытого диалога имеют одинаковый label. Поиск по имени
вернёт несколько кандидатов — при проверке диалогов смотри по контексту
(дерево под ConfirmDialog) или закрой диалог перед поиском.

## 6. ConfirmDialog (widgets.slint, без ре-экспорта)

| Свойство/коллбек | Тип | Комментарий |
|---|---|---|
| `dlg-title`, `message` | string in | тексты |
| `confirm-label` | string in | подпись кнопки подтверждения (по умолчанию «Confirm») |
| `danger` | bool in | destructive outline на Theme.magenta, читаемый Theme.fg; безопасный Cancel — primary (§19) |
| `open` (in-out) | bool | управляется компонентом-хозяином через `<=>` |
| `confirmed()` | callback | действие выполняет хозяин; диалог сам закрывается |

Также: клик по подложке закрывает; кнопка «✕» (`Close`).

## 7. Как проверять тесты

- Headless-тесты UI: `nix develop -c -- cargo test` — `app/tests/ui_smoke.rs`
  на `i-slint-backend-testing = "=1.18.1"` (без дисплея, без tokio). Одна
  функция `ui_smoke` — бэкенд инициализируется один раз на процесс
  (ограничение `i-slint-backend-testing`).
- Запуск приложения со встроенным MCP-сервером (порт задаётся переменной):
  `SLINT_MCP_PORT=9223 cargo run --features slint/mcp` — только CLI-флаг,
  в `[features]`/`[dev-dependencies]` Cargo.toml ничего не добавляется.
  `SLINT_EMIT_DEBUG_INFO=1` при этом больше не требуется (build.rs включает
  debug info всегда), но и не мешает.
- При отсутствии дисплея: `SLINT_BACKEND=headless` (или headless-software).

### Production renderer startup default (Linux)

`app/src/lib.rs::run` calls `startup::apply` before creating the Tokio runtime,
notification workers or `AppWindow`. Only on Linux, an **absent**
`SLINT_BACKEND` receives `winit-software`. `var_os` presence is authoritative:
empty, non-Unicode, GPU, testing/headless and invalid explicit values are never
rewritten. Windows/macOS keep the previous selection. No Cargo feature,
GPU capability, saved setting, UI property/callback or data format changes.
GPU override example: `SLINT_BACKEND=winit-femtovg brassmc`. Unset the variable
to restore the Linux default; empty is still explicit. Slint may fall back for an
unknown/unavailable renderer; an environment value alone is not runtime proof.

This executable-level policy covers Nix, AppImage, deb/rpm, desktop/autostart,
source-built and direct product binary launches; both compatibility launchers
execute the adjacent canonical binary with the inherited environment.
The development-only `ui_gallery` example bypasses production startup and does
not apply this default. The policy does not install a
Slint platform: existing tests initialize the testing backend independently and
do not call production `run()`. Regressions in `startup.rs` test pure policy and
source wiring without modifying process-global environment.

Validation limitation for this change: no local build, Cargo tests/clippy or GUI
launch is permitted after the reported OOM. A freshly built native checkpoint
must verify the default and explicit GPU override, normal/small geometry
(1280×820, 940×620), text/icons, scrolling, menus and dialogs on relevant screens.
Historical native-renderer results do not validate this new default.

## 8. Оговорки

- Итоговый контракт остальных Server-табов, Wizard, Import, desktop и сборки
  находится в §§10–18. Ранние таблицы фиксируют историю расширения API.
- Контракт описывает только UI-слой: соответствие полей `ServerItem`
  сервисному слою см. в `src-tauri/src/bridge.rs` (`build_items`).

## 9. ServerScreen / Console / Logs (этап 3)

Имена глобалов реэкспортированы appwindow.slint. Свойства `in-out`, кроме явно
помеченных `out`.
Rust: kebab-case → snake_case, `get_*` / `set_*` / `on_*` / `invoke_*`.
Существующий контракт этапа 2 сохранён. Kill не добавлен.

### ServerView

| Свойство | Тип / начальное значение | Доступ / семантика |
|---|---|---|
| `server-id`, `name`, `status` | string / `""` | in-out; выбранный сервер и его header state |
| `active-tab` | string / `"console"` | in-out; активная вкладка, расширения допустимых значений описаны ниже |
| `view-revision` | int / `0` | out, Rust `get_view_revision()`; синхронно увеличивается при изменении identity через `select-identity` или вкладки через `show-tab`; без root mirror/`@testable` |

`server-id`, `name`, `status`: string (по умолчанию пустые),
`active-tab`: string (`"console"`). `select-tab(string)` принимает только
`console|logs`; `back()` инвалидирует запросы выбранного сервера и открывает
Servers. Header name/status синхронизируется с ServersModel. Start/Stop и
подтверждённый Restart идут через прежние ServersModel callbacks.

### ConsoleModel

| Свойство | Тип / начальное значение | Семантика |
|---|---|---|
| lines | [string], [] | очищенный поисковый вид |
| line-count | int, 0 | весь очищенный буфер, ≤8000 |
| loading / booted | bool, false | tail pending / tail завершён (НЕ Minecraft ready) |
| command / query | string, "" | ввод команды / регистронезависимый поиск |
| following | bool, true | §24: autoscroll ONLY; false still publishes new records. Output focus independently protects selection; explicit Follow releases hold and scrolls to latest. Wheel-up disables follow; bottom never implicitly enables it. |
| suggestions | [CommandSuggestion], [] | `name:string, hint:string`; 34 команды, максимум 8 |
| suggestion-index | int, 0 | выбранная подсказка |
| hints-visible | bool, false | видимость подсказок |

Callbacks буквально: `send()`, `clear()`, `search(string)`,
`input-edited(string)`, `history-up()`, `history-down()`, `suggest-next()`,
`suggest-previous()`, `accept-suggestion(int)`, `dismiss-hints()`.

Search input uses `text <=> ConsoleModel.query`; its edited notification then
calls `search(text)` to update the Rust `ConsoleState.query` filter. The callback
alone is not a setter of the bound UI property. A programmatic fixture must
establish both sides, or use the actual keyboard/accessibility input path.
The hide/restore regression uses the production accessibility set-value action
(bound text update followed by edited/search, without changing native focus) and
checks nonempty UI query, Rust filter and matching rows before hiding, while
hidden, immediately on Show and after accepted asynchronous inventory/deferred UI
work. It also
checks that selection/console session generation did not change: hide/restore
does not reopen the server or clear its query. An actual new open remains the
existing query-reset boundary.

TextInput принимает Enter; Tab — подсказка, Ctrl+Up/Down — выбор,
Escape — скрыть, обычные Up/Down — история с восстановлением draft.
Успешные отправки сохраняются отдельно по серверу (≤50), ошибки — toast,
ввод остаётся. Selection + input-revision защищают новый ввод от позднего send.
Clear очищает ring и UI, не disk logs и не историю отправленных команд.

Очистка: CSI/OSC/terminal controls удалены, CR/LF разбиваются, пустые сегменты,
`<--[HERE]` и /list summary убраны. EOF остаётся `-- EOF --`, без стирания;
маркер эмитится ровно один раз на процесс (stdout-ридер, stderr-ридер молчит) —
осознанное отличие от legacy, где каждый закрытый pipe добавлял свой маркер.
Stopped marker добавляется по переходу, не по периодическому refresh.
Backend ring сохраняется после stop (ёмкость из settings, максимум 8000);
видимый live-буфер ограничен 8000 очищенных строк. Файловые форматы не менялись.

Согласование snapshot/live: process-wide monotonic sequence; push+emit под
одним ring lock; snapshot содержит watermark и номера строк. Pending live
мержится строго по sequence, НЕ по тексту. Новое открытие/Back/Clear меняет
generation; FIFO worker не позволяет tail обогнать ранее запрошенный Clear.
ConsoleRecord — новый внутренний event с sequence; прежний EventSink.console_line
и console_tail/clear_console API сохранены (default adapter для старых sinks).

### LogsModel

`lines:[string]=[]`, `path:string=""`, `total-lines:string="0"` (u64 целиком),
`truncated:bool=false`, `loading:bool=false`, `error:string=""`,
`following:bool=true`. Callbacks: `refresh()`, `copy()`.

Первичный/ручной refresh доступен stopped. Поллинг 2 с только на видимом окне,
`CoreState.ui_visible`, screen=server, tab=logs, status=running|starting|stopping.
Один disk read in-flight на мост, повторный refresh коалесцируется; устаревший
ответ не меняет другой сервер. Ошибки in-tab, не toast при поллинге.
Copy отключён для пустого view; копируются именно показанные очищенные строки.

Сервис `services/logs.rs`: latest.log → новейший logs/*.log → server.log;
нет файла → пустой view, нет каталога сервера → ошибка. BufRead + bounded
VecDeque, память не зависит от всего файла (но зависит от длины строки).
total/truncated считаются по исходным строкам ДО очистки. UI запрашивает 600,
как прежний logApi; сервис 0→400, cap=5000. ANSI/CR/list-фильтры общие с Console.

### Дополнительные root out-зеркала и зонды

Каждому свойству ниже соответствует постоянный `AppWindow::probe-<имя>`.
Значение — accessible-label (bool `true|false`, числа — десятичный string).

| Root свойство | Тип | Источник |
|---|---|---|
| active-tab | string | ServerView.active-tab |
| selected-server / selected-status | string | ServerView.server-id / status |
| console-total / console-visible | int | ConsoleModel.line-count / lines.length |
| console-loading / console-booted | bool | ConsoleModel.loading / booted |
| console-query / console-input | string | ConsoleModel.query / command |
| console-hints / console-following | bool | ConsoleModel.hints-visible / following |
| logs-count | int | LogsModel.lines.length |
| logs-total | string | LogsModel.total-lines |
| logs-truncated / logs-loading | bool | LogsModel.truncated / loading |
| logs-error | string | LogsModel.error |
| logs-following | bool | LogsModel.following |

`ServerScreen::probe-confirm-dialog` — `closed|restart|kill|delete`, существует только
на ServerScreen. Новых `@testable` нет: 1.18.1 не поддерживает атрибут (§4).

### Адреса элементов и accessible-label

| Element id | accessible-label |
|---|---|
| ServerScreen::back | Back to Servers |
| ServerScreen::start-stop | Start / Stop |
| ServerScreen::restart | Restart |
| ServerScreen::console-tab / logs-tab | Console / Logs |
| Console::search | Search console |
| Console::command | Server command |
| Console::send / clear | Send / Clear console |
| Console::follow | Following console / Follow console |
| Console::output | §24 SelectableConsole, virtual scrollspace + near-viewport native read-only pages: Console output |
| LogsTab::refresh / copy | Refresh logs / Copy logs |
| LogsTab::follow | Following logs / Follow logs |
| LogsTab::output | §25 shared SelectableConsole, native read-only paged output: Log output |

Подсказки имеют label `Suggest <command>`. §25 Console and Logs share the same
parameterized, coalesced selectable native paged viewer,
never a per-record full join; copied selection includes genuine multiple rows.
Native clipboard TextInput (`AppWindow::clipboard`) remains invisible.

Headless production test: `server_view::tests::production_bridge_headless_server_console_logs`
(unit GUI test внутри lib для доступа к private bridge::connect). Подключает
реальный мост, временные метаданные и shell-child вместо Java; не запускает
run(), scheduler, автозапуск/автобэкап и не читает пользовательские settings.
`tests/ui_smoke.rs` этапа 2 сохранён как отдельный integration-test процесс.

## 10. Settings / Theme / bundled gettext (этап 4a)

`SettingsModel`, `Theme`, `JavaInstallItem`, `JavaOverrideItem` реэкспортированы
из `appwindow.slint`. Прежние Nav/ServersModel/ServerView/ConsoleModel/LogsModel
не переименованы. Launch-tab в 4a **не добавлялся**: 4b расширяет
ServerView.select-tab и вызывает собственный LaunchModel.open(server-id).

### SettingsModel (`ui/settings-model.slint`)

Все свойства `in-out`; defaults ниже — до подключения core. При connect
draft/theme/language заполняются сохранёнными Settings, после создания первой
компоненты. Категория/поиск не считаются изменениями настроек.

| Свойство | Тип / default |
|---|---|
| loading / saving / scanning / picking / dirty | bool / false |
| exit-open / exit-request | bool / false, int / 0; контроллер открывает решение о выходе и выдаёт новый токен закрытия dropdown до показа |
| error / query | string / "" |
| category | string / "all" (`all|general|servers|java|interface|notifications|fonts`) |
| show-general / show-servers / show-java / show-interface / show-notifications | bool / true, результат `filter()` |
| servers-dir | string / "", после connect — сохранённый путь |
| min-ram / max-ram | string / "2048" / "4096", Settings.min/max_ram_default |
| console-max-lines | string / "2000", сохраняется без сброса на default |
| api-key | string / "", Settings.curseforge_api_key (пустой → None) |
| ui-scale | string / "100", Settings.ui_scale |
| lang / theme | string / "en" / "kanagawa-paper" |
| tray-enabled | bool / true (поведение tray возвращается на этапе 6) |
| autostart / autostart-known | bool / false, OS-состояние загружается в open |
| notify-desktop / notify-on-start / notify-on-crash | bool / true |
| notify-on-stop / notify-on-backup | bool / false |
| java-installs | [JavaInstallItem] / [] |
| java-overrides | [JavaOverrideItem] / [] |
| override-major / override-path | string / "21" / "", ввод новой записи |
| custom-surface0 / custom-surface1 / custom-surface2 / custom-surface3 | string / #0b1220 / #111a2e / #182338 / #22304a |
| custom-edge / custom-fg / custom-fg-dim | string / #2a3a58 / #e6edf7 / #8fa3bf |
| custom-brand / custom-accent / custom-magenta | string / #27c985 / #38bdf8 / #c084fc |

`JavaInstallItem { major:int, path:string, vendor:string, source:string }`;
`JavaOverrideItem { major:string, path:string }`. Discovery не изменяет overrides.
Override можно указать до установки бинарника: валидация проверяет major=1..999,
непустой путь без NUL/CR/LF, не запускает произвольный бинарник при Save.

Callbacks (буквальные имена/сигнатуры):

| Callback | Семантика |
|---|---|
| open() | новая generation, Nav=settings, async core snapshot + OS startup state; controls loading |
| back() | clean → Nav=servers; dirty → открыть решение без записи; запрещён во время Save |
| stay() | закрыть решение без изменения draft/category/query/scroll; Escape или первоначальный Enter |
| discard-and-leave() | из решения; восстановить последние committed theme/lang, инвалидировать scan/pick, уйти без записи |
| save-and-leave() | из решения; тот же pipeline, что `save()`, уход только после успешной записи той же generation и revision |
| save() | snapshot/validate; async persistence; успешный commit core; при ошибке dirty draft остаётся |
| edited() | вызывать после изменения draft: revision++, dirty=true, preview theme/lang/custom |
| filter() | применяет category/query, регистронезависимые EN/RU terms |
| rescan() | async Java discovery, один запрос на сессию in-flight |
| pick-directory() | async rfd portal, результат только при прежних generation/revision |
| add-override() | читает override-major/path, добавляет/заменяет major, очищает path |
| remove-override(string) | удалить major (строковый ключ) |
| reset-custom() | 10 Dark defaults, dirty, preview |
| select-theme(string) | выставить theme, dirty, немедленный preview |
| select-language(string) | выставить lang, dirty, bundled translation preview |
| set-autostart(bool) | **только draft**, работает при autostart-known=true |
| open-curseforge() | только hardcoded https://console.curseforge.com/ через OS Command, без shell |

Все пользовательские numeric inputs валидируются, а не заменяются default:
min≥128 MB, max≥min, scale=50..300, console lines>0. Select масштаба предлагает
старые 75/90/100/110/125/150/175/200%; сохранённые другие значения в пределах
50..300 не теряются. Новый масштаб применяется после restart. HEX строго
#RGB/#RRGGBB, при Save нормализуется в lowercase #RRGGBB. Lang=en|ru;
theme — один из 7 ids ниже или custom. Сохраняются все поля Settings и
неизвестные JSON extension keys (serde flatten), старые файлы читаются с defaults.

Ни timer refresh, ни Java result не переписывают draft. Picker guarded по
generation+revision, scan — по generation; поздний Save коммитит snapshot,
но не затирает более новую редакцию (dirty остаётся true). Save сериализован
core.settings + process.configuration; start со старым directory snapshot
отклоняется до запуска. При любом tracked process менять servers-dir нельзя.
Существующие серверы не перемещаются/не удаляются, новый каталог создаётся.

До завершения snapshot Settings **и** OS startup read форма не создаётся
(ScrollView.enabled не отключает дочерние inputs). Back, поиск и категории
доступны; callbacks изменения draft, Save, picker/discovery и внешняя ссылка
отклоняются по внутреннему session-ready, включая прямые MCP callback calls.
Baseline startup и форма заполняются независимо от revision; до ready нельзя
изменить startup switch. Ошибка OS read по-прежнему разрешает обычный Save
без изменения неизвестного startup. Search имеет фиксированную высоту36px;
ScrollView занимает остаток (проверено1280×820 и940×620).

Settings пишется через tempfile рядом с целью + sync_all + atomic replacement,
Unix mode0600. Core меняется только после успешной записи. Login startup
изменяется только если его draft отличается от исходного OS bool; при ошибке
записи settings выполняется rollback startup (ошибка rollback явно показана).
Ошибка чтения OS startup оставляет обычные настройки редактируемыми и
отключает startup switch. Linux: XDG autostart desktop, quote Exec по двум
уровням freedesktop escaping, распознаются Hidden/X-GNOME-disabled. Windows:
HKCU Run. macOS: **явный unsupported**, без ложного успешного plist.

### Theme (`ui/theme.slint`)

`theme-id:string="kanagawa-paper"`; `surface0/1/2/3`, `edge`, `fg`, `fg-dim`, `brand`,
`accent`, `magenta`: **color** (используются также как brush), defaults Kanagawa Paper
в `services/theme.rs` / `theme.slint`; custom-таблица выше сохраняет Dark defaults.
Видимые палитры `zinc|dark|kanagawa-paper|catppuccin|gruvbox|tokyonight|nord`;
сохранённый `midnight` поддерживается без отображения в выборе. Остальные прежние
цвета сохранены. Неизвестный saved id → dark, повреждённый custom color →
соответствующий Dark color (draft Save
всё равно отклоняет невалидный HEX). Все нейтральные заливки перенесённых
экранов, кнопки, диалоги, toast/log/console используют Theme; semantic
success/error/warning остаются константами. Палитровые мини-swatches намеренно
показывают цвета соответствующей темы. LineEdit/CheckBox/ComboBox — небольшие
theme-aware компоненты той же геометрии; std-widgets Palette в 1.18 read-only.
Нативные scrollbar/popup window chrome остаются Slint dark scheme.

### Переводы

Source-каталог `translations/ru/LC_MESSAGES/mc-server-manager.po`; EN — source
language. В Slint1.18 default @tr context — имя компоненты, **без contextless
fallback**. build.rs расширяет общие contextless записи для всех компонентов
из ui/*.slint (явный msgctxt приоритетен) в OUT_DIR/bundled-translations,
затем передаёт этот путь в with_bundled_translations. Канонический PO и
Rust-message table остаются единым источником переводов.
`slint::select_bundled_translation("ru"|"en")` после AppWindow::new().
Статические строки перенесённых экранов — @tr (включая formatted dialogs,
server-count plural, SettingsScreen context, multiline Java rows). Каталог
содержит все578 уникальных ключей старого словаря и новые строки этапов 2–4a;
старые named placeholders для будущих табов сохранены без изменения.
Rust messages генерируются из того же PO на build-time, без JS во время
выполнения. Низкоуровневые OS error details не переводятся; основные validation,
Save/startup errors, Server deleted/crash, Logs copied и 34 hints локализованы.
Не переводится вывод пользовательских серверов (кроме собственного stopped marker).

### Root mirrors / TestProbe

Каждому имени ниже соответствует `AppWindow::probe-<имя>`; bool→true|false,
counts→decimal. Все зонды постоянные, в том числе вне Settings:

| Root property | Тип / источник |
|---|---|
| settings-loading / settings-saving / settings-scanning / settings-picking / settings-dirty | bool / одноимённый SettingsModel |
| settings-error / settings-query / settings-category | string / SettingsModel |
| settings-language | string / SettingsModel.lang |
| theme-id | string / Theme.theme-id |
| settings-directory | string / SettingsModel.servers-dir |
| settings-java-count / settings-override-count | int / длины Java моделей |
| settings-autostart / settings-autostart-known | bool / SettingsModel |

Новых @testable нет (Slint1.18.1); **API key никогда не зеркалируется в
TestProbe/root/logs**. Masked input, пустой accessible-value у password Field и
ThemedLineEdit; tests/GUI fixtures не содержат настоящего ключа.

### Стабильные element ids

- `ServersScreen::settings`; `SettingsScreen::heading`, `back`, `save`, `search`, `scroll`.
- `SettingsScreen::category-all|category-general|category-servers|category-java|category-interface|category-notifications`.
- `SettingsScreen::language-en|language-ru`.
- `SettingsScreen::servers-dir|min-ram|max-ram|console-max-lines|api-key|pick-directory|curseforge-link`.
- `SettingsScreen::rescan|override-major|override-path|add-override`;
  повторяющиеся Remove-кнопки — label Remove/Удалить внутри строки major.
- `SettingsScreen::ui-scale|tray-enabled|autostart`.
- `SettingsScreen::theme-zinc|theme-dark|theme-kanagawa|theme-catppuccin|theme-gruvbox|theme-tokyonight|theme-nord|theme-custom`.
- `SettingsScreen::custom-surface0|custom-surface1|custom-surface2|custom-surface3|custom-edge|custom-fg|custom-fg-dim|custom-brand|custom-accent|custom-magenta|reset-custom`.
- `SettingsScreen::notify-desktop|notify-on-start|notify-on-stop|notify-on-crash|notify-on-backup`.

Ids не локализуются; accessible labels переводятся (таблицы этапов 2–3 теперь
описывают EN/source labels). Field wrapper имеет text-input role и set-value
action; клавиатурный input внутри `Field::input`. Custom ColorField содержит
Field. При поиске/категориях скрытые поля отсутствуют в дереве.

Компактный экран: Back и общий Save — подписанные icon actions в закреплённой
шапке. Слева постоянная компактная панель с поиском и семью категориями,
Fonts сразу после Notifications (не в шапке). Справа один ScrollView с
фиксированно открытыми группами-карточками, без Advanced/Overridden.
В фильтре Servers остаются
секции: Servers Directory, Defaults и CurseForge API Key; предупреждение о
каталоге у поля, масштаб — с предупреждением о перезапуске. Иконки каталога,
сканирования и внешней ссылки сохраняют старые callback/guard; занятость не
блокирует редактирование draft. Превью темы/языка и маскирование не меняются.
Внутренний glyph поиска не перекрывает текст (leading icon/inset у
ThemedLineEdit — opt-in, другие поля без изменений). Java installs всегда
открыты; `SettingsScreen::java-disclosure` теперь неинтерактивная подпись с count,
не кнопка. Ограниченный ListView результатов scan и overrides независимы.
Палитры — две выровненные строки по четыре одинаковые плитки, галочка
выбора и отдельная клавиатурная обводка.

`SettingsScreen::exit-overlay` перекрывает окно и блокирует фоновое колесо,
ввод и a11y-активацию. Открытый `ui-scale` PopupWindow закрывается до
первого ввода. `stay|discard-and-leave|save-and-leave` — стабильные ids
действий; при Save and leave блокировка остаётся до результата, Escape и
повторные действия не отменяют запись. При validation/I/O error решение
закрывается, ошибка показывается в форме с сохранённым draft. Успешная
запись более старой revision обновляет committed, но не закрывает форму.
На Stay и при ошибке фокус возвращается на Back. Reentrant `open()` уже
активной Settings — no-op. Поздний picker не пишет за открытым решением.
Обычный Save по-прежнему допускает редактирование в ожидании. Это только
выход из Settings; desktop close, quit и tray не меняются.

## 11. Launch / per-server Java / version change (этап 4b)

Desktop hybrid presentation: the existing single content ScrollView contains
fixed-open grouped cards (Memory/JVM/Java/Automation/Schedule/Version), with no
sidebar, search, Advanced or Overridden. Header Save and all controller/modal/
draft guards below are unchanged; native text/Java/schedule controls retain IDs.

Launch preset/shared themed dropdowns and Launch version/loader dropdowns use the
existing bundled `Icons.chevron-down` through `UiIcon`, not a font-dependent
triangle. Their internal `dropdown-chevron` element is 16×16, theme-colored,
vertically centered and hidden from accessibility; public callbacks/state,
keyboard selection and popup behavior are unchanged. No new `@testable` state.

`LaunchModel`, `ScheduleItem` реэкспортируются из `appwindow.slint` для Rust.
`ServerView.select-tab(string)` теперь принимает `console|logs|launch`.
Header, Console, Logs и их имена сохранены. При выборе Launch вызывается
`LaunchModel.open(ServerView.server-id)`: повторный open того же selection —
no-op; timer/cards/status никогда не заполняют draft. Back и каждый переход
на сервер вызывают `close()` и инвалидируют предыдущую generation, включая
A→B→A. Переход Launch→Console→Launch сохраняет несохранённый draft.

### LaunchModel (`ui/launch-model.slint`)

Все свойства `in-out`, kebab-case → snake_case в Rust. Значения до open:

| Свойства | Тип / default |
|---|---|
| server-id / error | string / "" |
| loading / ready / saving / dirty | bool / false; ready только после успешной baseline загрузки |
| min-ram / max-ram | string / "2048" / "4096" |
| preset / args | string / "auto" / "" |
| auto-start / watchdog | bool / false |
| schedule | [ScheduleItem] / [] |
| command / resolved-path / preview-error | string / "" |
| java-choice / java-path / java-major | string "auto" / string "" / int 0 |
| resolving / scanning / picking | bool / false |
| java-pick-sequence | int / 0; внутренний токен принятого Java pick (Rust → Slint, без root mirror/probe) |
| session-sequence / java-scanned | int / 0, bool / false; внутренние токен смены baseline и результат хотя бы одного scan в сессии |
| java-installs | [JavaInstallItem] / [] (§10, major/path/vendor/source) |
| current-version / current-loader | string / "" |
| needs-loader / version-open / confirm-open | bool / false |
| custom-version-open | bool / false; manual version entry is opt-in, reset by open-versions/close |
| versions-loading / loaders-loading / applying | bool / false |
| versions / loaders | [string] / [] |
| picked-version / picked-loader / version-error / stage | string / "" |
| progress | float / -1 (unknown size), иначе clamp 0..100 |

`ScheduleItem { day:string, hour:string, minute:string, action:string }`.
Числа в draft строковые: невалидный ввод не превращается в default.
Сохранённый `ScheduleRule` формат не меняется (hour/minute unsigned numbers).

| Callback | Семантика |
|---|---|
| open(string) | один async metadata/settings snapshot на selection; до baseline форма скрыта и draft callbacks отклоняются |
| close() | инвалидировать generation, очистить selected-id и pending UI flags/dialogs; уже запущенный backend не отменяется |
| edited() | после прямого изменения draft: revision++, dirty=true, async draft command preview |
| save() | validate snapshot, узкий fresh metadata patch + atomic save; newer edits остаются dirty |
| add-rule() | добавить every / 04:00 / stop, только draft |
| update-rule(int,string,string) | index + field `day|hour|minute|action` + новое текстовое значение; только draft |
| remove-rule(int) | удалить строку; пустой список тоже сохраняется Save schedule |
| rescan-java() | async shared Settings discovery dependency, результат не меняет Java choice |
| select-java(string) | empty/whitespace → auto и снятие java_path override при Save (JSON null допустим); иначе manual path; java major не меняется |
| choose-detected-java(string, int) → bool | путь из текущих результатов + captured session-sequence; только готовый текущий Launch draft, не во время native picker/version; успешный выбор использует select-java и закрывает Detect |
| pick-java() | rfd AsyncFileDialog.pick_file, guarded generation+revision; dismiss/error None не меняет draft |
| open-versions() | открыть read-only dialog, initial current MC/loader, async catalog; загрузчики условно по core |
| select-version(string) | новое MC, очистить loader selection, async loader catalog; stale responses отсечены request counter |
| select-loader(string) | только selection, снять pending confirmation |
| request-apply() | validate identifiers/required loader/not-same, открыть **обязательное** confirmation для MC и loader |
| confirm() | действует только при version-open && confirm-open; guarded service apply; без request/после Cancel no-op |
| cancel() | закрыть version/confirm dialogs и инвалидировать catalog jobs, без записи/скачиваний; disabled при applying |

Preset ids: `auto|aikar|vanilla|custom` (старый пустой preset → auto при load).
RAM: integer min≥128, max≥256 и ≥min, каждый ≤1048576 MB; overflow/garbage
отклоняются. Schedule: `every|mon|tue|wed|thu|fri|sat|sun`, hour0..23,
minute0..59, `start|stop`. JVM args и Java path без NUL/CR/LF. Аргументы
разбиваются тем же existing whitespace parser, не shell parser; кавычки
внутри custom args не задают группировку. Display quoting отражает реальные
argv tokens; команда **никогда не запускается через shell**.

### Persistence / races / version backend

`services/server/runtime.rs` без Slint: validation, narrow patch, save/apply.
Сохраняются только RAM/JVM/auto_start_on_boot/auto_restart_on_crash/schedule/
java_path. `java`, core, worlds/backups/source/warnings/version не теряются.
Save перечитывает metadata под per-server reservation; `save_meta` merge
текущих top-level JSON extensions и tempfile+sync+atomic replace. Auto Java
использует Settings java_overrides по сохранённому major. Отсутствующий/не-file
path (и non-executable на Unix) виден в preview-error; Save path не запускает Java/сервер.
Auto сохраняет прежний serde Option-формат: `java_path:null` равнозначен
отсутствующему ключу; физическое удаление ключа не требуется.

Lock order: `core.settings` (если нужен) → `process.configuration` → короткий
reservation set → `running`. Start удерживает existing configuration gate до
spawn и перечитывает metadata: stale card/scheduler/watchdog snapshot не
запустит старый runtime. Apply при admission **повторно** проверяет stopped,
резервирует только этот server-id, затем отпускает global configuration gate
на весь network/install. Start/save/second apply/delete того же сервера
отклоняются с retry error, другие серверы доступны. Directory Save отклонён,
пока есть reservation; jobs со старым directory snapshot отклонены.
Fresh metadata.id обязан совпадать с requested server-id при load Launch,
save/apply и start **до** backend/Java spawn; другое id — ошибка, а не смена
зарезервированной цели. Delete передаёт reservation внутрь spawn_blocking:
отмена async caller не разрешает start/save/apply до завершения удаления.

Версии/Java/preview/load/save защищены selection generation; preview/picker/
draft load и completion Save также revision. Late successful Save обновляет
saved baseline, но не переписывает newer draft. При version success runtime
baseline и текущая версия обновляются, unsaved launch draft сохраняется;
обновляется card version/name/RAM и draft command. Ошибка снимает applying,
оставляет dialog открытым для retry.
При загрузке новой selection ScrollView с draft controls отсутствует, поэтому
старые Alpha values и keyboard focus не доступны на Beta. Все draft callbacks
guarded наличием baseline в session, в том числе прямые MCP calls. На обычном
переключении Console/Logs/Launch draft сохраняется; guards поздних preview/
picker/save после валидной загрузки не ослаблены.
`ready=false` также после ошибки load и close: форма/Save недоступны даже
когда pending job уже завершён с ошибкой, предыдущий draft не показывается.

Forge private runtime argfile перенаправляет module/class paths **и** точный
case-sensitive `-DlibraryDirectory=libraries` в `.runtime-UUID/libraries`.
Кавычки/пробелы/comment сохраняются; Windows separators распознаются, prefix
относительный ASCII, не OS Path::display. Cwd по-прежнему исходный сервер,
worlds/configs не переносятся. Preview и Play используют один опубликованный
`@argfile`; произвольные файлы/строки вне installer argfile не переписываются.

`services/catalog.rs`: прежние core_versions/loaders semantics, newest_first
для MC; shared Catalog injection seam, без Tauri. `forge|neoforge|fabric|quilt`
требуют loader; остальные не требуют. NeoForge сопоставляется и с MC26.x.
Velocity download теперь использует выбранную версию, а не latest другого MC.
Dropdown + manual fields работают и при ошибке каталога. Snapshots picker
пока отсутствует (service core_versions сохраняет include_snapshots API).

Native apply вызывает настоящий manager::change_version с EventSink:
download/install в изолированном `.core-staging-*` под сервером; новый runtime
публикуется в уникальном `.runtime-*`, metadata содержит относительный jar/
argfile путь. Forge argfile library paths перенаправлены в этот runtime,
cwd остаётся серверным (worlds/configs не перемещаются). Fabric/Quilt получают
явный runtime-specific `-Dfabric.gameJarPath` / `-Dloader.gameJarPath`, чтобы
не загрузить старый cwd/server.jar и не менять launcher configs. Старый jar удаляется
только после успешного metadata commit. Download/install/save failure не
затирает действующий jar; это не world rollback и не гарантия совместимости.
Частные старые runtime directories/libraries могут оставаться для безопасной
диагностики; сборщик мусора runtime пока не добавлен. Version/id/filename
проверяются до destructive writes, пути не могут выходить за server directory.

`LaunchSink` сохраняет real EventSink delivery и дополнительно привязывает
progress к generation+apply-token. Только `server:{id}:core` и Stage id={id}
могут менять pending model, percent finite clamp0..100, total0→-1. События
других серверов/старой операции игнорируются. install_forge получает scope
из actual server directory id (включая staging id), больше не literal install;
подпись installer function не изменена, create/import остаются совместимыми.

### Root mirrors / TestProbe / ids

Новых @testable **нет** (Slint1.18.1 не поддерживает). Для каждого имени ниже
есть getter `AppWindow::launch-<name>` и постоянный
`AppWindow::probe-launch-<name>` с accessible-label (bool true|false, числа decimal):

- string: `server`, `error`, `min-ram`, `max-ram`, `preset`, `java-choice`,
  `resolved-path`, `command`, `preview-error`, `version`, `picked-version`,
  `picked-loader`, `version-error`, `stage`;
- bool: `loading`, `ready`, `saving`, `dirty`, `resolving`, `scanning`, `picking`,
  `auto-start`, `watchdog`, `version-open`, `confirm-open`, `applying`,
  `versions-loading`, `loaders-loading`;
- int: `java-count`, `rule-count`; float: `progress`.

`server` mirrors server-id, `version` mirrors current-version; остальные
одноимённые (counts = длины соответствующих моделей). Settings API-key не
используется в Launch и не появляется в probes.

Стабильные ids:
- `ServerScreen::launch-tab`;
- `LaunchTab::save|scroll|min-ram|max-ram|preset|args|command`;
- `LaunchTab::java-auto|java-path|rescan-java|pick-java`;
- `LaunchTab::auto-start|watchdog|add-rule|save-schedule`;
- повторяющиеся `LaunchTab::rule-action|rule-day|rule-hour|rule-minute|remove-rule`
  (порядок модели; выбирать nth row);
- `LaunchTab::change-version|version-options|version-input|loader-options|loader-input`;
- `LaunchTab::version-scroll` — каталог/inputs/error скроллятся, footer всегда доступен;
- `LaunchTab::cancel-version|apply-version|cancel-confirm|confirm-apply`.

Labels @tr, ids не локализуются. `LaunchTab::rescan-java` (Detect) открывает
`ServerScreen::java-overlay`, не вызывая discovery. `discover-java`
явно вызывает `rescan-java()`; `java-results` ограничен и прокручивается,
строки `choose-java` показывают major/vendor/source/path и текущее
выбранное значение; полный path доступен через tooltip/a11y. Предыдущие
результаты остаются при refresh. При публикации нового списка фокус
переходит на `close-java` только если он был на удаляемой кнопке `choose-java`;
фокус других элементов не меняется. `close-java`/Escape не меняют draft.
Выбор записывает только Java-путь в draft, обновляет preview и, как явное
закрытие, возвращает фокус к Detect. После закрытия discovery может
опубликовать список только в той же generation, без изменения выбора.
Detect и Command используют один dashboard modal owner и общий pre-open
dismissal, исключают друг друга и version/picker; при инвалидировании не
восстанавливают stale focus. Version caption, значение и действие на
одной оси; если оба значения пусты, значение отсутствует, длинный
текст elide и доступен целиком через tooltip/a11y.
Числовые inputs принимают text/set-value и обычный keyboard input. Catalog
dropdown общим ThemedComboBox ограничен280px и скроллится (также Settings).
Полностью clipped controls не видны introspection — прокручивать Launch scroll.
Cancel-confirm закрывает только confirmation; Cancel-version закрывает весь
диалог. No downloads до отдельного confirm-apply.

Компактный экран: Min/Max RAM на одной строке, JVM preset/arguments в своей
секции. `LaunchTab::command` — однострочный read-only text input с полным
value (выделение/навигация нативные). `LaunchTab::view-command` открывает
модальный `ServerScreen::command-overlay` на весь dashboard, с wrapped scroll
`ServerScreen::command-scroll` и полным `ServerScreen::full-command`.
Dashboard владеет состоянием просмотра: header/nav и Launch draft controls
отключены (включая accessibility actions), фон не прокручивается и сохраняет
позицию. До показа overlay закрываются открытые dropdown preset/action/day
(включая повторяющиеся строки); закрытие popup не выбирает значение.
Tab/Shift+Tab остаются внутри окна; Home/End и PageUp/PageDown
прокручивают команду. `ServerScreen::close-command`/Escape возвращают фокус
к кнопке открытия. Смена экрана, вкладки, сервера или потеря готовности/открытие
version dialog закрывают просмотр без перевода фокуса к прежнему opener.
Пока `LaunchModel.picking` активно, opener отключён. Принятие `pick-java()`
закрывает просмотр без возврата фокуса, даже если picking успел завершиться
до следующего обновления Slint. Контроллер ровно один раз меняет
`LaunchModel.java-pick-sequence` перед установкой `picking` и запуском async
picker; отклонённый вызов, завершение и `close()` токен не меняют. Dashboard
запоминает токен при запросе на просмотр: несовпадение инвалидирует этот
запрос, а после завершения picker можно открыть просмотр новым запросом.
Установка сырого `picking` в тесте моделирует активный флаг, а не факт
принятия операции; для сценария краткого pick до обновления нужно менять и
токен. Picking не меняет доступность других действий.
Просмотр не меняет draft,
не запускает команду и не обращается к буферу обмена автоматически. Automation
остаётся вертикальной, время в schedule набирается в часах/минутах рядом;
`save-schedule` — вторичный shortcut к **тому же** полному `save()`, а не отдельный
commit. При втором подтверждении первый диалог временно скрыт из дерева и
снова получает фокус после отмены подтверждения. Предупреждения о
несовместимости, backup/no rollback и необходимости остановки сохранены.

## 12. Files / plain-text Editor / image preview (этап 5a)

Глобалы и structs реэкспортированы `appwindow.slint`; kebab-case → snake_case.
Старые глобалы/API не переименованы. `ServerView.select-tab` принимает также
`files` и вызывает `FilesModel.open(server-id)`. Back/смена сервера вызывают
`close()`, включая A→B→A; Console/Logs/Launch drafts сохранены. Повторный вход
Files того же selection сохраняет путь/буфер; изменение directory epoch
инвалидирует session даже при изменении каталога A→B→A.

### FilesModel (`files-model.slint`)

Все свойства `in-out`, defaults до connect/open:

| Свойства | Тип / default |
|---|---|
| server-id / path / error | string / `""`; path POSIX relative, root=`""` |
| entries / breadcrumbs | [FileItem] / [Breadcrumb], `[]` |
| loading / busy / picking / ready / dragging / can-unzip | bool / false |
| sort-key / sort-desc / view | string `"name"` / bool false / string `"list"` |
| selected-count / clipboard-count | int / 0 |
| clipboard-mode | string / `""` (`copy|cut` при непустом буфере) |
| dialog / dialog-name / dialog-error | string / `""` |

`FileItem { name:string, relative-path:string, is-dir:bool, size-text:string,
 modified:string, modified-text:string, modified-text-ru:string, selected:bool,
 thumbnail:image, has-thumbnail:bool }`;
`Breadcrumb { name:string, path:string }`.
Размер остаётся u64 в service, форматируется строкой B/KiB/MiB/GiB (не Slint int).
Modified — raw UTC RFC3339, без преобразования в потенциально переполняющийся int.
§22 adds local-time human EN/RU display projections; raw service sorting unchanged.
Директории всегда первые; ties по имени. `name|size|modified` + asc/desc.
List — строки; Grid — реальная многоколоночная сетка с теми же действиями.

| Callback | Семантика |
|---|---|
| open(string) / close() | новая selection generation / инвалидировать pending UI, очистить root-bound clipboard и модалы; backend уже admitted work не отменяется |
| refresh() | перечитать текущий путь; при ошибке initial load повторить open |
| navigate(string) / up() | snapshot относительного пути, очистить selection, async list; root допустим |
| select(string,bool) | name + additive; Ctrl/Meta-toggle, обычный клик выбирает новый либо снимает выбранный, сохраняя остальные выбранные |
| select-all() | все ↔ ни одного |
| sort(string) / toggle-sort() / set-view(string) | только name/size/modified, направление, list/grid; selection не теряется |
| open-entry(string) | папка → navigate, известное image extension → preview, иначе UTF8 editor |
| new-file() / new-folder() / rename() / delete() / zip() | открыть dialog `new-file|new-folder|rename|delete|zip`; targets и папка фиксируются сейчас, не при Confirm; Rename — первый выбранный; ZIP при пустой selection — весь текущий список |
| confirm() / cancel() | валидация single-component name + async operation / закрыть без записи; Enter в поле равен Confirm |
| copy() / cut() / paste() / clear-clipboard() | root-bound paths, collision suffix ` (N)`; cut потребляется только после успешного Paste |
| upload() | async portal multi-picker; только прежний root/path/generation и активный Files при completion |
| unzip() | только один выбранный ZIP (`can-unzip`); merge directories, **никогда не overwrite files**, конфликты — ошибка до записи |
| open-folder() | native OS opener текущей папки, без интерпретатора команд; Linux/macOS argv-only, Windows ShellExecuteExW |

Windows folder opening passes a checked absolute directory as UTF-16 `lpFile`,
with explicit `open` verb and no parameters, environment expansion or Explorer
process wait. Recognized canonical verbatim disk/UNC prefixes are converted to
Shell spelling only after a canonical round-trip confirms the same target;
trailing-dot/space names, device names and stream syntax fail closed rather than
changing their interpretation. Missing/non-directory/ambiguous paths fail before
handoff. A fresh dedicated thread owns COM/STA initialization, synchronous
handoff and balanced cleanup; it never inherits a reused Tokio worker's COM mode.
`SEE_MASK_NOASYNC` follows the documented requirement for callers without a
message loop. The existing blocking caller waits at most 10 seconds for this
isolated operation; that bound does not cover the controller's earlier path IO.
A timeout reports an **unknown outcome**, not cancellation or success: the
folder may still open later. One retained completion receiver prevents further
native requests while the worker remains pending, with no pool of leaked workers.
The next activation reports any late success/error without opening another
folder; only a subsequent deliberate activation can start a new request.
Worker start/disconnect/state errors remain explicit. Native Shell work is not
forcibly terminated; a hung third-party handler may retain one isolated thread.
Success acknowledges Shell acceptance only, not the lifetime of Explorer or
visibility of its window. Shell/COM failures remain errors in `FilesModel.error`:
FALSE preserves both `GetLastError` and legacy `hInstApp/SE_ERR` diagnostics,
including zero values; HRESULT errors are unchanged. No failure is inferred
from `hInstApp` alone on TRUE. Late results are retained in memory until the next
activation or app exit, not silently discarded on timeout. Confinement/generation
guards, public properties/callbacks and data formats are unchanged.
Reported desktop-icon flashing is retained as possible evidence of a desktop
shell restart, not dismissed as a harmless launcher exit. Static review cannot
distinguish restart/crash from icon refresh. Shell acceptance cannot detect a
later handler/Explorer crash; this handoff change is not a verified fix for that
native symptom. It adds no Explorer restart/termination commands or automatic
retry/fallback. Windows event/process evidence is still required separately.

§22 replaces the old per-row checkbox by Control/Meta additive row selection;
Space/Enter on the row still select/open;
select/select-all обновляют только изменённые rows через set_row_data в прежнем
VecModel (без смены ModelRc): FocusScope и TouchArea сохраняют focus/doubleclick
state в list/grid. Sort/refresh могут перестраивать rows; sort сохраняет selection.
double-click opens an entry (the old separate Open button is removed by §22).
Пока loading/busy/picking
либо открыт modal, каждый action/input/row отключён отдельно: `ScrollView.enabled`
не используется как замена gating детей. Header также отключён под модалами,
подложки перехватывают pointer events (никакого click-through). Service errors
показываются in-tab/in-dialog; Cancel не запускает mutation.

### EditorModel / ImageViewerModel

| Editor property | Тип / default |
|---|---|
| open / ready / loading / saving / dirty / discard-open | bool / false |
| path / name / content / saved-content / error | string / `""` |
| line-count | int / 0; после load/edit число LF+1 |
| changed-count / added-count / deleted-count | int /0; §23 logical-line analysis against current saved baseline |
| analysis-pending / analysis-available / diff-approximate | bool /false; working/worker availability/conservative result |
| analysis-revision | int /0; invalidates read-only visible-line mark bindings |
| pending-kind / pending-target | string / `""`, внутренний deferred navigation snapshot |

Callbacks: `edited(string)`, `save()`, `request-close()`, `confirm-discard()`,
`cancel-discard()`. §23 adds analyze() and pure line-kind(line,analysis-revision)
and replaces TextEdit with scoped CodeEditor/public native TextInput +ScrollView,
native selection/clipboard/history and a visible-line gutter. Syntax remains
plain text (no safe public editable-span API on the pinned version). Ctrl/Meta+S — Save,
Esc — close request. Save **остаётся в editor**; baseline обновляется только
после успеха; новые edits остаются dirty, поздний Save не закрывает/не меняет
другой документ. Save errors сохраняют content/dialog и возможность retry.
Close/Esc/Back/tab/server/path navigation с dirty открывают discard confirm;
Cancel сохраняет content и selection, Confirm исполняет зафиксированную navigation.
`pending-kind=close|back|tab|server|path`, target — только id/tab/relative path.
До успешного UTF8 load `ready=false`, **TextEdit отсутствует**, Save недоступен.
Invalid UTF8/NUL и >2MiB — error, не бинарный editor.

`ImageViewerModel { open:bool=false, loading:bool=false, name:string="",
error:string="", size:string="", image:image=empty }`; callback `close()`.
Encoded cap12MiB; PNG/JPEG/GIF/WebP/BMP/ICO decode off-UI через image0.25.10,
GIF показывает первый frame. SVG через resvg0.48.1 — standalone vectors,
без внешних/embedded ресурсов, masks/clips/filters/layer isolation и pattern paints;
unsupported effect → явная error без изменения файла. SVG≤20000 nodes/depth32.
Raster dimensions≤8192 на сторону и ≤16Mi pixels, decoder allocation cap128MiB;
SVG проверяется до pixmap allocation/render: parsed Path.fill/stroke Paint::Pattern
отвергаются рекурсивно, включая Node.subroots/flattened text/referenced subtrees;
маленький canvas не разрешает огромную pattern tile. RGBA→Slint Image создаётся на UI thread,
не dataURL и не deferred unchecked path decode. Size=`"width × height"`.
§23's input/gutter/selection/toolbar use Theme; native scroll chrome retains the
existing standard ScrollView. Labels use bundled @tr EN/RU.

### Admission, confinement, stale completions

`files_view.rs` — production controller, `services/server/files.rs` — чистая FS
логика. Все FS/archive/decode/native opener — off UI (spawn_blocking or §23's
single bounded passive thumbnail worker); portal — async.
Snapshot содержит requested id/root/settings directory epoch/path/request,
editor дополнительно document generation/revision. Settings publishes monotonic
`CoreState.directory_epoch` только после успешного directory commit. Результаты
проверяются на UI без удержания async mutex; эпоха ловит и directory A→B→A.
Mutation admission: core.settings → configuration → per-server runtime reservation;
guard перемещается **внутрь** blocking closure. Caller cancellation не разрешает
concurrent start/version/save/delete раньше фактического завершения FS work.
Metadata ID повторно проверяется против requested id до mutation, не используется
для выбора reservation. Другие серверы не заблокированы на время долгой операции.

POSIX paths отвергают absolute/drive/backslash/NUL/dot/dotdot/empty components;
проверяется каждый существующий ancestor, включая nonexistent-child случаи.
Все symlinks намеренно запрещены, включая внутренние/циклические и server-root
aliases. Root допустим для browse/destination, но никогда source delete/rename/move.
Recursive copy/archive preflight reject symlinks, нормализуют nested selections;
folder→descendant отвергается, move в тот же parent=no-op, copy создаёт suffix.
create_new/persist_noclobber защищают новые файлы/ZIP; Rename не overwrite.
Destination collision проверяется symlink_metadata: dangling link тоже existing
entry, не свободное имя; ошибки кроме NotFound пробрасываются. Copy/upload
suffix policy также учитывает dangling links; archive target отвергает их.
ZIP snapshot составляется до открытия output, пустые каталоги сохраняются.
Это не sandbox против adversarial external rename/TOCTOU-процесса.

Unzip: до writes проверяются paths/symlinks/duplicates/ancestor conflicts и
existing-file conflicts; entries≤10000, declared и observed bytes≤512MiB,
central directory≤16MiB и metadata read budget32MiB проверяются до/при parse.
ZIP64 поддержан: EOCD64 record_size≥44, extensible sector≤64KiB; checked
record/locator/directory offsets должны совпадать с физическими границами до
ZipArchive::new, не только с declared file length. EOCD32 comment≤65535 bytes,
entry name/extra/comment — u16≤65535 каждый, aggregate directory≤16MiB.
Metadata parse использует bounded immutable directory/end snapshot; все возможные
EOCD64 candidates в нём проверяются на size/count caps (даже в extra/comment).
Payload скрыт от fallback search; только fixed local headers30B доступны для
data_start pinned zip2.4.2. Ошибка metadata parse не может открыть giant allocation
через более ранний end record в payload. Нестандартные ambiguous metadata могут
отвергаться; prepended-data/multi-disk/trailing-data ZIP не поддержаны. Streaming64KiB,
полная staging+CRC validation до publish, no-clobber hard links на том же FS.
Bad ZIP не публикует ничего. Publish I/O failure может оставить новые файлы,
но **не изменяет существующие**; универсального filesystem rollback не обещаем.
Text Save: original bytes compare (UTF8 exact string), conflict вместо overwrite;
tempfile рядом + sync_all + atomic replace с сохранением permissions.

### Native drops / testing seams

Cargo feature `slint/unstable-winit-030`; pinned1.18.1
`WinitWindowAccessor::on_winit_window_event` — единственный project window filter,
всегда Propagate для существующих Slint событий. Не выбирает backend принудительно.
DroppedFile events собираются на следующий UI turn; HoveredFile/Cancelled меняют
dragging. Принимаются только активный Files/ready/not busy/no dialogs/editor,
исходный snapshot проверяется повторно перед import. Native multi-picker/opener
и blocking admission barrier инъецируются через FilesDependencies; headless test
вызывает **тот же** `dropped_file` handler, не отдельный fake callback.
Winit0.30.13 Wayland implementation не эмитит DroppedFile (нет native Wayland
DnD); X11/macOS/Windows пути wired, но live OS validation отложен gui-tester.
Testing backend callback — no-op. См. limitations/recipe stage5a-gui-check.md.

### Root mirrors / TestProbe / stable ids

Новых `@testable` нет: Slint1.18.1 не поддерживает. Каждому root имени ниже
соответствует постоянный `AppWindow::probe-<имя>` (bool true|false, count decimal).
**Content/saved-content не зеркалируются в probes.**

- `files-`: strings `server,path,error,dialog,clipboard-mode,view,sort-key`;
  ints `count,selected,clipboard-count`; bools `loading,ready,busy,picking,sort-desc,can-unzip`.
  server→server-id, count→entries.length, selected→selected-count.
- `editor-`: bools `open,ready,loading,saving,dirty,discard-open`, strings `name,error`.
- `image-`: bools `open,loading`, strings `name,size,error`.

Ids (не локализуются; labels переводятся):

- `ServerScreen::files-tab`;
- `FilesTab::root-path|up|path|refresh|open-folder|new-file|new-folder|rename|delete|upload|zip|unzip`;
- `FilesTab::select-all|copy|cut|paste|clear-clipboard|sort|sort-direction|list|grid|scroll`;
- repeated `FilesTab::row|grid-row`; внутри `FileRow::glyph|name|size|modified`;
  accessible row label `Select {name}`; Space selects, double-click/Enter opens.
  §22 intentionally removes persistent check/open-entry and3 sort buttons;
  breadcrumbs — name label внутри горизонтального Flickable;
- `FileOperationDialog::dialog-name|cancel|confirm`;
- `EditorDialog::content|save|close|cancel-discard|confirm-discard`;
- `ImageViewerDialog::close-image`.

Headless production coverage — `files_view::tests::checks` в unified
`server_view::tests::production_bridge_headless_server_console_logs`;
completion marker/event-loop прежний, без второго backend. Native seams не
запускают приложения/portal. Отдельный integration `tests/files_ui.rs` проверяет
RU/probes и usable editor bounds на940×620/1280×820. Реальный GUI не заявлен.

## 13. Worlds / Backups / Datapacks (этап 5b)

### Worlds workspaces (supersedes the stage 5b presentation and catalog contract)

- `ServerScreen::navigation` includes `ServerScreen::{worlds-tab,backups-tab}`
  in that order before Files. Both are absent on proxies; `active-tab` routes
  `worlds|backups`. Backups defaults to Worlds; see the two-track contract below. The contextual
  listing Retry is `WorldsTab::retry` and scheduler Retry is independent.
  `WorldsModel.backup-dialog` and `active-page` mirror the page, not a modal or
  authorization source. Direct Backups loads both listing and scheduler. Backups
  does not disable server navigation. Restore starts without a target; the
  existing captured-target warning starts on Cancel and also handles Escape.
  `BackupsDialog::*` moved to `BackupsPage::*`.
  Archive Delete keeps the full archive name in its accessible label; only its
  delayed hover hint is short and anchored inside the archive scrollport.
- `WorldRow` shows exact name, compact size, divider, Backup and an explicit
  toggleable `Manage {name}`, then icon-only Delete. Three equal columns at
  content width ≥990px, two at 560–989px, one below; tall content scrolls as a
  page. Datapacks and World settings are full-width below the grid. `GameruleItem`
  adds `boolean-rule`, `editable`, `dirty` (kind stable for the loaded draft);
  the World settings Save is separate from the scheduler Save. Installed packs
  use ConfigSwitch with the existing exact `(name,enabled)` target. No automatic
  reload or implicit start/stop. Explicit operations report outcomes;
  no polling toasts. A toggle holds the same existing busy/admission guard and
  performs one scoped readback under the reservation. `pack-toggle-name:string=""`
  and `pack-toggle-enabled:bool=false` identify its source variant (not the desired
  value), and `packs-refreshing` covers the readback. While held, the exact row
  has a fixed-size `WorldsTab::cancel-pack-toggle` in the delete slot, and there
  is no top Working row. The URL and in-memory settings draft controls keep
  focus and remain editable; conflicting actions and settings Save/Discard do not
  admit work. Stale listings cannot publish; identical rows keep their delegates,
  unique names reconcile an observed enabled change in place, and ambiguous
  names in either snapshot match by the exact variant. Failed writes do not
  optimistically flip anything. Completion reports a short bounded toast.
- World settings: `edit-flag(string,bool)` accepts exact `hardcore|allowCommands`;
  `edit-difficulty(string)` and `edit-rule(int,string)` edit the captured world's
  draft. `save-settings()` validates and admits one batch; `discard-settings()`
  reverts and rereads the same scoped world. Selection and leaving the server
  require Save or explicit Discard; sibling dashboard tabs keep the dirty draft
  on the same server. `copy-seed()` delivers the exact loaded signed i64 decimal
  via root `copy-text`, never for unknown seed. `settings-ready`, `settings-dirty`,
  `settings-saving`, `settings-feedback`, `hardcore/allow-cheats/difficulty-{editable,dirty}`
  default false or empty. Dirty compares against the loaded snapshot, numeric by
  i32 value. `SettingLabel::{caption,dirty-dot}` shares the caption center and
  keeps the same 11px leading gutter without a dot when clean.
  Controls: `WorldsTab::{copy-seed,hardcore,allow-commands,difficulty,
  save-settings,discard-settings,rule-value,rule-switch}`. Nonboolean/non-i32
  legacy strings remain visible read-only. Missing or differently typed fields
  are not editable; duplicate settings tag paths fail rather than guessing.
  Hardcore, Allow commands and Difficulty have separate right-aligned control
  rows (`WorldsTab::{hardcore-row,allow-commands-row,difficulty-row}`).
  `WorldsTab::game-rules-panel` follows `settings-panel` in the same outer
  scroll. One Save (with the save glyph) and Discard still cover both panels.
  Difficulty opts into the shared dropdown's opaque, inset outlined popup;
  other ThemedComboBox consumers keep their existing style and focus behavior.
  Shared `ConfigSwitch` never takes focus on pointer activation. A pointer click
  clears only that switch's preexisting focus, not an unrelated focused editor.
  Tab focus, ring, Space/Return and the accessible default action are retained.
  A disabled switch skips Tab and rejects activation but still receives focus
  loss; reenabling it cannot restore the ring after focus moved to the URL field.
- Stopped Save only patches existing NBT byte tags `Data/Difficulty`,
  `Data/hardcore`, `Data/allowCommands` and existing bool/i32 string rules in
  `Data/GameRules` with safe legacy names. No new/namespaced rule layouts or
  missing fields are synthesized. Held stopped reservation, snapshot digest
  and file identity, raw byte range splices, same raw/gzip form (not identical
  gzip header), bounded staged readback, original bytes/identity/scope recheck
  before same-directory atomic publication. No `level.dat_old` or
  `server.properties` changes. Startup may override values; allowCommands is
  not OP or command blocks. Residual races with external filesystem actors are
  not locked out. Failures keep the draft.
- Editing and unified Save are stopped-only for all fields and supported cores.
  While starting, running or stopping, loaded values and draft markers are shown
  read-only, with a localized hint and explicit Discard still available. Launch
  metadata cannot verify the world opened by the process; Save never uses stdin.
  Console manual commands are unchanged. Stopped Save does not depend on the
  runtime JAR layout (including the managed `.runtime-<uuid>/server.jar`).
- Backup draft `auto-ready`, `auto-selected` and `auto-worlds:[BackupWorldChoice
  {name,selected,present}]`; `select-auto-world(string,bool)` edits selected
  names on the page. Stale names are shown and removable. Explicit Save updates
  only `auto_backup_days`, `auto_backup_keep`, and `auto_backup_scope` as one fresh
  atomic JSON patch. Absent scope = legacy All; persisted shape `{"mode":"all"}` or
  `{"mode":"selected","worlds":[...]}`. Invalid data never falls back to All.
  The editor parses typed settings and scope from the same `server.json` byte
  snapshot, rejecting duplicate controls and invalid explicit values. Archive
  history is still an independent server-wide listing. Other metadata writers
  preserve the scope as an extension. No archive or cleanup just
  from visiting/saving the page. Interval 0 = off; retention 0 = keep forever.
  Retention is the same server-wide ZIP mtime cutoff, even with interval 0,
  and does not change meaning by selection. Legacy All uses newest ZIP globally;
   Selected defers stale or markerless names without changing the saved selection
   or falling back to All. A `level-name` directory accepted by discovery and Save
   becomes eligible on the first scheduler pass with a real, correctly typed world
   marker. Selected clocks each eligible target independently using validated ZIP
   v1 source metadata, never a guessed/renamed filename.
  Commentless legacy backups still restore but don't postpone selected schedules.
   A selected parent and its selected, currently eligible Bukkit siblings form
  one target. A validated layout for that parent postpones the group only when
  each selected sibling has archived world markers: exact `level.dat[_old]`
  files or explicit `region`, `DIM-1` or `DIM1` directories, including empty
  marker directories as in discovery. A sibling root alone or unrelated file
  is not coverage. This bounded inspection does not affect restore. One failed
  selected target does not prevent the others from being considered.
  Creation failures suppress retention for that pass. Stopped reservation and
  directory epoch protect the scheduler; nothing stops or starts a server.
- `mr-*` callbacks/properties retain their spelling but now support both providers.
  `DatapackProject` adds `installable:bool`, `blocked-reason:string`; `project-id`
  is provider-qualified. New `search-source` default `modrinth`, `search-version`,
  `search-versions:[string]`, `versions-loading`, `versions-error`, `search-completed`,
  `expanded-project`, `gallery-loading`, `gallery-error`, `gallery:[image]`. All
  retain ordinary empty/false defaults otherwise. New callbacks are
  `query-edited(string)`, `source-selected(string)`, `version-selected(string)`,
  `load-versions()`, `preview-project(string id-or-empty)`, `suspend-search()`.
  Open starts one release-list load (20s, ≤2000 options, explicit retry), current MC
  is the default without changing metadata. Opening also queues one Popular
  browse, not triggered by the release completion. Query text ≤1000 scalars,
  trailing 300ms or immediate explicit Browse/Enter. Empty/whitespace normalized
  to one Popular intent; `search-text:bool` marks a trimmed nonempty name query.
  Clear and provider/version changes invalidate the old search and make one new
  intent, including Popular. Cancel does not self-restart; an unopened/closed
  modal sends no catalog search. Loading/scoped error/accepted-empty stay distinct.
  Close/Escape/replacement/
  server/world/epoch/nav/hide retire queued and in-flight catalog work, including
   icons and previews. Search checks the captured revision after the directory
   and key waits, before provider admission, and between CurseForge Categories
   and Search. This prevents new requests from retired work; a request already
   sent cannot be unsent. Catalog install keeps the original dialog ticket through
   the reservation wait and read-only MC, digest, ZIP/CRC and target preflight.
   The original ticket's atomic admission immediately before the first target
   write orders this write against Hide. Hide winning means not even `datapacks/`
   is created; Show cannot revive the ticket. An admitted catalog write no longer
   consults cancellation and holds the reservation until it finishes. Manual URL
   installation still checks ordinary cancellation before publication.
   The real centered panel is ≤768px; query receives initial focus. Escape in
   an open Provider or MC picker closes only that popup; with the picker closed
   it reaches the modal, whose close retires any queued search. A single
  inline gallery (≤6 images) opens under the exact row with explicit close.
- Modrinth uses `all_project_types:datapack`, `loaders:datapack`, and `versions`
  when narrowed to a Minecraft version. Bounded search and bulk DTOs retain
  `all_project_types` without changing `versions` field semantics. Accept a
  primary `datapack` or an explicit `datapack` member of that list; a generic `mod`
  or absent type is insufficient. On known MC, browsing a
  different version is allowed but installation is blocked; the actual version
  is revalidated under the reservation before publication. Unknown Modrinth MC
  keeps wildcard semantics unless narrowed by an explicit filter. CurseForge
  on unknown MC requires an explicit selection for installation.
- [CurseForge REST v1](https://docs.curseforge.com/rest-api/#get-categories): discover
  the Minecraft class with `categories?gameId=432&classesOnly=true`, requiring
  `isClass=true` and the exact `data-packs` slug or canonical
  `https://www.curseforge.com/minecraft/data-packs` category URL. Fail clearly if
  unavailable/ambiguous. Query `classId` and verify results; no broad fallback.
  Missing key = zero calls, authenticated requests do not redirect, key is not
  forwarded to artifact/media clients. Recheck project class and distribution;
   choose the newest eligible ZIP matching `File.gameVersions` exactly, using
   only an authorized `File.downloadUrl`. A newer unavailable/early-access file
   or one without a usable official URL does not mask an eligible older one;
   project-wide denial is terminal. The first response must contain ≤50 files.
   No eligible authorized URL gives local ZIP fallback; digest failure never
   retries an older artifact.
  Worlds-only: Mods/Plugins CurseForge remains catalog-only (§14). Verify
  provided SHA1/SHA512 and size before usual ZIP validation; MD5-only and unknown
  digest metadata cannot authorize installation. Catalog artifact transport uses
  HTTPS/no downgrade (only HTTP loopback for tests), max128MiB. Manual URL policy
  unchanged. Catalog ≤8MiB/40 rows; icon ≤2MiB/128px, gallery ≤4MiB/512px each;
  shared two-permit media admission held through safe decode off UI.
- Additional probe suffixes: `active-page`, `auto-selected`, `search-source`,
  `search-version`, `search-completed`, `expanded-project`, `gallery-count`.
  Checkpoint IDs: `WorldsTab::{retry,world-row,pack-panel,
  settings-panel,rule-switch,modrinth}`; `BackupsPage::{scheduler,scope-all,
  scope-selected,world-checkbox,history,restore-target}`; `DatapackSearchDialog::{panel,
  provider,version,query,search,clear,close,results,project-row,inline-preview}`;
  `DatapackCard::{install,expand,artwork}`, `DatapackGallery::{close-preview,preview-image}`.
  Synthetic `ui_gallery worlds-reference[-manage|-dirty|-running|-backups|-restore|-search|-preview]
  [en|ru] [dark|light] [normal|small]` works with no app controller/network/picker/
  native notifications; PNG media generated in memory and decoded by production
  primitives. Normal is 1280×820, small 940×620. Headless geometry, production
  synthetic I/O and actual decoded RGBA are not a PNG or native visual verdict.

### Two backup tracks

- `BackupTracks::{worlds,server}` select the dashboard subtab via
  `ServerBackupsModel.select-track(bool server)`. Worlds is default on entry;
  switching subtabs retains both drafts and does not write either policy.
  Server history has explicit Refresh. Proxies have neither track.
  Destructive warnings are dashboard-wide; Cancel has initial focus and Escape
  cancels. Confirm uses the captured archive and target (including server ID).
- Worlds: `manual-worlds:[BackupWorldChoice]`, `manual-count:int=0`,
  `select-manual-world(string,bool)`, `create-manual()`. Manual targets are
  separate from automatic selection. A successfully archived parent covers
  selected separated dimensions; other targets are independent legacy ZIPs.
  Partial success is reported; existing quick Backup and Rename are retained.
  `BackupsPage::manual-selection` is a content-height Rectangle
  (`manual-worlds.length ×34px`), not an inner ScrollView. The outer
  `BackupsPage::content` owns wheel/keyboard scrolling for the complete list;
  checkbox/name columns, model selection and disabled/a11y state are unchanged.
  Automatic scope's separate bounded selection list is intentionally unchanged.
  History warnings bind the listed archive identity; Restore verifies it again
  at the final service guard. `BackupsPage::{manual,manual-checkbox,create-manual,
  interval-enabled,retention-enabled}` are new; the compact Restore icon keeps
  its exact accessible label. `WorldsModel.confirm-kind="retention"` and
  `confirm-age:string` warn on enabling/tightening legacy mtime retention.
  The loaded policy baseline and the Save/Confirm ticket pin the original
  server directory identity. On Unix, the raw `server.json` snapshot and its
  final comparison use no-follow opens relative to that directory handle; the
  temporary file and both names of the atomic rename use the same handle.
  A replaced path fails the identity check even when the ID and current
  retention agree. If the original directory moves *after* the final check,
  the rename can still finish there, never in the replacement. These checks
  do not implement compare-and-swap on `server.json` against external writers.
  Windows retains pathname-based policy I/O with identity checks; the Unix
  handle-relative guarantee does not apply there.
  ZIP expiry can remove the last world copy, even with interval off. No cleanup
  when opening/editing/saving either policy.
- `ServerBackupsModel` (`ui/backups-model.slint`, re-exported):
  `server-track:bool=false`, `supported:bool=true` (production false outside
  Linux), `ready/loading/busy:bool=false`, `days/keep:string="0"`,
  `history:[ServerBackupRow {name:string,kind:string}]`,
  `error/confirm-kind/confirm-target/confirm-age:string=""`.
  `restore-warning:string=""` is an acknowledged root-level notice carrying
  the localized applied-but-degraded result and stable recovery paths; closing
  the dashboard does not clear it.
  Callbacks: `select-track(bool); retry(); create(); save();
  request(string kind,string archive); confirm(); cancel(); close()`.
  Warnings: `restore|delete|save` (save only enabling/tightening expiry).
  Widget IDs: `ServerBackupsPage::{create,retry,scheduler,interval-enabled,days,
  retention-enabled,keep,save,history,restore,delete}`, count and warning probes;
  `ServerBackupConfirm::{cancel,confirm}`.
- Private storage is `<servers-dir>/.mcsm-server-backups/<id>/`. It is
  excluded from server inventory and outside the live tree. Creation refuses
  pre-existing unregistered directories rather than adopting them; independent
  `policy.json` survives replacement. Both rules default off (`0`). UTC
  creation time for manual/automatic copies drives the interval and expiry;
  recovery copies are exempt. The stopped-only hourly pass keeps the newest
  usable copy and skips unregistered, partial and damaged files. Creation
  failure suppresses pruning; Start/Stop do not invoke maintenance.
  Notification Policy still owns successful manual/automatic creation events.
  History allows 10,000 visible copies (including recovery) with a separate
  bounded physical scan (20,016 other-than-marker/policy entries, including
  retained stages and foreign files). Manual, automatic and recovery
  publication all check capacity before writing. No implicit deletion to make
  space; explicit Delete and saving `policy.json` still work at capacity.
- One `.mrpack` and a local receipt (size, SHA-256 and server identity) per
  registered bundle. Modrinth index envelope with `mcsm_full_server_backup`
  manifest v1 and explicit `mcsm-server-v1/` payload members; restore only via
  this app, not a launcher format or cross-manager interchange. Generic pack
  import rejects full snapshots; artifact-only export is unchanged.
  Includes raw `server.json`, regular files/empty dirs, local world ZIPs, runtime,
  worlds/player data and logs. May contain credentials; keep private and local.
  Unsupported paths, special files, links/hardlinks, nested mount points,
  duplicates and case collisions fail instead of producing a partial copy.
  Bounds: 65,533 payload members (65,534 ZIP entries including the index,
  below the shared reader’s ZIP64 count sentinel), UTF-8 path ≤1,000 bytes /
  64 components, ≤64 MiB ZIP central directory, 64 GiB expanded payload,
  Stored/Deflate. Modes are owner-only, retaining owner
  executable for files; owner/group, timestamps and ACLs are not restored.
- Create/Restore are stopped-only under the runtime reservation shared with
  Start, Files, Delete, settings root changes and world jobs. Confirm binds
  directory epoch, live and archive identity, and the dashboard scope.
  Restore validates the whole archive into a private same-mount stage, then
  publishes a durable recovery copy before atomic Linux `RENAME_EXCHANGE`.
  Unsupported exchange fails closed; no rename-away fallback. The reservation
  is not an OS lock against external filesystem actors. Stop external processes
  and do not modify paths out of band during the transaction. Store creation,
  archive staging, extraction and exchange probes check the no-follow
  directory handle against the parent mount before using it; reads and writes
  inside work directories use those handles, and publication/exchange uses
  parent handles and checked leaf names. Cleanup is limited to known identities
  and does not follow links or traverse a detected mount change or substituted
  directory. Suspect work may remain, and cleanup can be partial before detecting
  a later mismatch. Creation/open and identity-check/name-mutation are not a
  single kernel operation; these are not guarantees against a privileged or
  same-user actor continuously replacing private entries.
  Both tracks gate selected-server Start/Delete callbacks while
  confirming/working. The applied root warning additionally gates Rust
  lifecycle callbacks, including already confirmed/ticketed Delete, on every
  route and for every target until acknowledged. It does not cancel jobs
  admitted before the warning or pause the background scheduler.
  Server Delete requires an exact direct folder for its ID and matching
  metadata; a sibling alias can't use another ID's reservation. Delete checks
  its original root and leaf identities before Stop and again in the worker
  after async waits. Linux checks mount IDs (not device IDs) for the server
  folder, metadata file and entries at every depth, including same-device
  binds. A read-only worker preflight rejects a stable nested mount before
  deleting any entries. The iterative removal pass checks again before using
  each pinned directory or unlinking a checked name relative to its pinned
  parent. Unreadable identities/mount IDs cause refusal; symlinks are unlinked,
  not followed. Preflight is not a snapshot: a late rename, mount or I/O error
  can leave the original folder partly removed, and name checks and unlinks
  are not atomic against external mutators. Other platforms retain pathname-
  based recursive removal after the worker recheck.
  A failed exchange has not changed the live directory. After any applied
  exchange the stopped reservation retires that ID’s old console and
  watchdog ticket before Start or UI completion can observe it. The dashboard
  discards stale draft/read state and closes if still on that server; reopen
  from Servers to see restored data. Final fsync failure retains the previous
  tree; cleanup failure may leave only part of it. Those cases show an
  acknowledged warning with the durable recovery archive and previous tree
  path if present; no success toast. Errors remain visible via an error toast
  when completion is no longer on the backup page.
- Synthetic no-product-I/O gallery: `backups`, `worlds-reference-backups`,
  `backups-server[-restore|-delete|-retention|-running|-empty]` with
  `[en|ru] [dark|light] [normal|small]` at 1280×820 and 940×620.
  `backups-server-restore-warning` and `backups-server-cleanup-warning`
  show the two acknowledged result states on Servers. IDs:
  `ServerRestoreWarning::{details,acknowledge}`.

### Base stage 5b safety and compatibility contract (superseded items above)

**Этап 5b завершён; история GUI/review — stage5b-gui-check.md.** Общий глобал
`WorldsModel` (`ui/worlds-model.slint`, реэкспорт из AppWindow). Имена в Slint
kebab-case, Rust getters/setters/callbacks — snake_case. Existing §9–12 names
не переименованы. `ServerView` дополнен `is-proxy: bool / false`; active-tab
принимает `worlds`. Proxy не имеет Worlds-кнопки, backend также отказывает.
Shared `ActionButton` дополнен необязательным `danger: bool / false` (красный
фон, контрастный текст; старое поведение при false сохранено).
Review fix: необязательный `display-label: string / label` (`display_label`
в Rust) отделяет короткий видимый текст от `label` — полного target-bearing
accessible-label. `accessible-description` отражает **фактический Text.text**;
Text с id `ActionButton::button-text` ограничен внутренними bounds (8px padding,
elide) и не создаёт отдельного accessibility node. Старые labels/ids/callbacks
сохранены. World/backup/datapack/rule actions показывают локализованные короткие
Backup/Delete/Rename/Restore/Enable/Disable/Apply, а ARIA identity по-прежнему
содержит **полное имя конкретной цели**. Имена мира/ZIP отображаются отдельно с
elide. WorldRow двухъярусный: выбор/информация над отдельной строкой actions.

### Типы и defaults

- `WorldItem { name:string, size-text:string, modified:string,
  has-backup:bool, selected:bool }`.
- `BackupItem { name:string }`; список **всех** архивов сервера, не только
  выбранного мира; count задаётся вместе со списком.
- `DatapackItem { name:string, enabled:bool, kind:string }`, kind=`zip|dir`;
  identity — пара `(name,enabled)`, не одно имя.
- `GameruleItem { name:string, value:string, boolean-rule:bool, editable:bool, dirty:bool }`;
  канонический Minecraft rule name показывается рядом, Save общий.
- `DatapackProject { project-id:string,title:string,description:string,
  downloads:string,icon:image }`. Icon — декодированное изображение Slint,
  **не** data URL. Пустая иконка при отсутствии/ошибке загрузки.

Все strings по умолчанию `""`, bools=false, models=[], int=0, кроме
seed/difficulty=`"unknown"`, auto-days/auto-keep=`"0"`.

| WorldsModel properties | Type / meaning |
|---|---|
| server-id | string / snapshot server |
| loading / ready / busy / error | bool / bool / bool / string; основной load/admission state |
| worlds / selected-world | [WorldItem] / string; повторный выбор снимает selection |
| datapacks / settings-loading / settings-error | [DatapackItem] / bool / string; очищаются немедленно при смене мира |
| seed / difficulty / hardcore / allow-cheats | string / string / bool / bool; seed точная decimal i64 строка |
| gamerules | [GameruleItem] |
| backups / backup-count / backup-dialog | [BackupItem] / int / bool |
| auto-loading / auto-days / auto-keep / saving-auto / auto-error | bool / string / string / bool / string |
| restore-target | string; dropdown выбирает **существующий распознанный мир**, не имя из архива |
| confirm-kind / confirm-target / rename-name / confirm-error | strings; kind=`delete-world|rename-backup|restore|delete-backup|delete-pack` или пусто |
| picking / installing / download-url | bool / bool / string |
| mr-dialog / mr-query / mr-searching / mr-error / mr-results | bool / string / bool / string / [DatapackProject] |

### Callbacks (точные сигнатуры)

```
open(string server-id); close(); refresh(); select-world(string name);
backup(string world); delete-world(string world);
enter-route(); leave-route(); open-backups(); save-auto();
rename-backup(string name); restore-backup(string name); delete-backup(string name);
confirm(); cancel(); cancel-work();
pick-install(bool folder); download(); toggle-pack(string name,bool enabled);
delete-pack(string name,bool currently-enabled);
open-modrinth(); close-modrinth(); search-modrinth(); install-modrinth(string project-id);
edit-rule(int index,string value); edit-flag(string name,bool value); edit-difficulty(string value);
save-settings(); discard-settings(); copy-seed(); suspend-settings();
```

`delete-world`, `rename-backup`, `restore-backup`, `delete-backup`, `delete-pack`
только открывают подтверждение. В Rust отдельно сохраняется immutable
`Confirmation {scope,kind,name,enabled,target_world,archive_paths}`. Смена restore-target или
других публичных UI-полей **после** открытия не перенаправляет Confirm. Cancel
не запускает filesystem work. Restore target всегда явный, поэтому человеческое
переименование ZIP не мешает восстановлению. Header/tab controls не работают
сквозь модальные окна. Worlds и Backups проходят Files/Config dirty guards.
Back/смена сервера закрывают session; уход на соседнюю вкладку сохраняет
world draft только в текущем server scope и инвалидирует прежние completions.
Hide отменяет ещё не допущенное сохранение, не сбрасывая черновик.

### Persistence / admission / safety

- `worlds_view.rs` — production controller; `services/server/worlds.rs` и
  `worlds/{archive,datapacks}.rs`, `world_config.rs` — Slint-independent logic.
  I/O/NBT/ZIP/decode вне UI; native picker async rfd. Default зависимости
  используют существующий Modrinth API; tests подменяют picker/catalog/fetch
  и deterministic before-work barrier, а не callback implementation.
- Snapshot включает server-id/root/settings, generation, directory_epoch и
  world_epoch. A→B→A, Back, смена мира и закрытый search dialog не принимают
  поздние read/picker/network/icon результаты. World selection обновляет
  существующий VecModel in-place и сохраняет keyboard focus. Один world-list
  refresh in flight; 10 s polling на активных видимых Worlds/Backups без модалов
  и pending work. Background refresh keeps the last successful list, reconciles
  changed rows and does not switch on global loading or reread NBT. Separate
  `refreshing` / `packs-refreshing` are nonblocking job state. Errors are
  inline; initial contextual Retry opens a fresh session.
  Selected NBT reads have their own revision, separate from packs; a newer read
  or an admitted affected Restore/Delete retires the old read before it may
  change loading, feedback, the snapshot or the draft.
- Backup, Restore и Delete world — **stopped-only**, runtime reservation
  проверяет running map независимо от UI. Start (включая scheduler/watchdog),
  version, Files mutations и другие ручные/auto операции разделяют admission.
  Reservation перемещается внутрь non-cancellable blocking closure и живёт до
  конца реального I/O при отменённом async caller. Auto-backup и retention
  выполняются под одной stopped reservation; busy/running servers пропускаются.
- Auto interval/retention — strings до явного Save; никакого parse→default(0).
  Неотрицательные i64, checked day→seconds; 0 off / keep forever. Save читает
  **fresh** metadata и меняет только auto_backup_days/auto_backup_keep, сохраняя
  Java/runtime/version/schedule/extensions. Другие controls не включают бэкап.
- Имена строго single component (без NUL, slash, backslash, colon, `.`/`..`).
  Все existing ancestors/recursive links, включая backups/datapacks/.disabled и
  dangling destination links, отвергаются. Это не sandbox от внешнего
  adversarial rename/TOCTOU. Traversal iterative, depth≤128, entries≤100000.
- Backup создаётся во временном файле и публикуется no-clobber; одинаковая
  секунда получает ` (N)`. Существующий ZIP не перезаписывается. Формат старый:
  main contents на ZIP root + `<oldworld>_nether/`, `<oldworld>_the_end/`.
  Новые ZIP добавляют только необязательный стандартный ZIP comment
  `mcsm-world-layout-v1:{"source":"oldworld","dimensions":[...]}`: source —
  исходное имя мира, dimensions — точные имена включённых sibling directories.
  Ни reserved members, ни новый member layout, ни изменение JSON/config нет;
  обычные ZIP readers/старые версии игнорируют comment. Обоснование: flat
  main-relative mod/custom directory с DIM/level.dat может быть неотличим от
  sibling dimension. Явный comment позволяет roundtrip без перемещения таких
  данных и переживает human rename/cross-name restore. Comment валидируется;
  неизвестная версия/повреждённые metadata отвергаются до publish. Коллизия
  main-relative пути с настоящим sibling prefix отклоняет Backup до публикации
  ZIP вместо записи двух одинаковых members.
  Restore также понимает старый root-prefixed `<oldworld>/...` layout.
  Vanilla `DIM-1`, `DIM1`, custom files остаются **внутри** выбранного мира.
  Recognized separated dimensions перенаправляются в chosen-world siblings.
  В legacy ZIP без comment один suffix `_nether`/`_the_end` **никогда** не
  evidence: bare files и `notes_nether/readme.txt`, `notes_the_end/readme.txt`
  остаются main-relative. Требуются directory `DIM-1`/`DIM1` соответствующего
  измерения либо level.dat[_old] + region-directory; для root-prefixed main
  допустим также level.dat[_old] при точном общем source prefix. Все separated
  dimensions имеют один source prefix, совпадающий с prefixed main, если он
  доступен. Flat level.dat-only suffix folder, конфликтующие source prefixes
  и mixed/multiple main roots неоднозначны: ошибка до extraction/publish,
  старые target bytes не меняются. Имя chosen target **не** evidence источника.
  Root нормализуется на service boundary; relative servers_dir и absolute
  используют одинаковые canonical bases. До canonicalization проверяется root
  symlink, запрет links не снимается.
  Не полагаемся на filename: human rename работает. Неоднозначные multi-world,
  mixed flat/prefixed, чужие dimensions и небезопасные paths отвергаются до
  замены. Никаких level.dat/region/server.jar/server.properties writes в root
  сервера и никаких writes в другие миры.
- ZIP reader переиспользует Files ZIP64 preflight и immutable metadata snapshot:
  extension≤64KiB, Worlds directory≤64MiB, metadata reads≤128MiB, entries≤100000,
  streamed extraction≤32GiB суммарно (включая объявленные и реальные размеры).
  Multi-disk, prepended/trailing data и ambiguous layouts не поддержаны.
  Worlds/datapacks принимают Stored/Deflated (все старые generated backups);
  другие codecs явно отвергаются через raw metadata inspection до создания
  potentially unbounded dictionary decoder. Files policy не изменена.
  CRC/truncation/limits проверяются в staging **до** изменения real worlds.
  Затем rename old directories в owned rollback container и publish всех
  новых; при I/O failure оба этапа откатываются. Если rollback сам невозможен,
  recovery directories сохраняются, путь возвращается в error. Это не
  power-loss/filesystem-wide atomic transaction.
- Delete world preflight + owned trash/rollback включает main, Bukkit siblings
  и только точно совпавшие timestamp backups, не `foo-bar` при удалении `foo`.
  Человечески переименованные архивы без узнаваемого timestamp остаются (нет
  неявной/новой metadata для привязки).
  Before warning, Restore/Delete capture the server root, required main,
  `_nether` and `_the_end` (including absence), and the selected directory if
  any. At Confirm, under the stopped reservation, and at the final archive
  service write guard, every original identity and presence must still match,
  even when overlap stays unchanged. The selected settings baseline also pins
  the directory it was read from. Identity checks run off the UI thread, use
  native filesystem aliases without case folding, and reject links/reparse
  points and unverifiable paths. Affected drafts require Save or explicit
  Discard. For changed paths, cancel, refresh and request a new confirmation;
  a stale dirty settings baseline must be explicitly discarded/reloaded.
  Unrelated/rejected work preserves the draft, selection and settings read
  revision. Pending NBT results wait for the write outcome; a successful
  affected write invalidates them before Clear (Delete) or Reread (Restore).
  The reservation serializes manager operations; external filesystem changes
  can still race the last identity check and subsequent path-based renames.
- Datapacks: local ZIP или folder с root pack.mcmeta, collision suffix; source
  directory не может содержать destination, links/special files запрещены.
  Toggle не затирает existing enabled/disabled counterpart. Delete подтверждает
  конкретный `(name,enabled)` variant. HTTP(S), без credentials, redirects≤5,
  connect15s/total180s; streamed chunks, даже unknown Content-Length, encoded
  download≤128MiB. ZIP CRC/paths/entry count≤10000/extracted≤512MiB проверены
  перед no-clobber publish. Errors/partial HTTP/cancel не трогают existing pack.
  Cancel pending work отменяет picker/network или queued mutation; уже начатая
  файловая транзакция завершается под reservation, а не бросается посередине.
- Modrinth catalog JSON≤8MiB; ≤40 rows. Popular asks the provider for
  `index=downloads`; a CurseForge Popular request uses `TotalDownloads=6`,
  descending, still constrained to the verified Data Packs class. Text ordering
  is unchanged. MR install selects the newest compatible datapack-loader version
  and prefers its primary ZIP (otherwise its first ZIP), never a mod JAR or an
  incompatible MC fallback. The digest, filename, URL, ZIP and admission checks
  still apply to the selected artifact.
  При unknown MC (`""`/`".*"`) старое поведение сохранено: version facet
  отсутствует, выбирается newest datapack; при известной MC фильтр строгий.
  Icons encoded≤2MiB и Files safe image decoder (§12), SVG restrictions прежние.
  No automatic `/reload`:
  явная подсказка про reload/restart, не fake immediate activation.
- level.dat: raw/gzip Java NBT, encoded≤16MiB, decompressed≤64MiB, depth≤64,
  tags/list iteration≤1000000; u16 string lengths, checked signed arrays/lists.
  Unused tags не строят дерево. UTF-8 и Java modified UTF-8 (surrogate pairs,
  Cyrillic, NUL) декодируются без lossy replacement. Modern seed и RandomSeed,
  difficulty/hardcore/allowCommands/GameRules; corruption даёт visible error,
  отсутствующий seed/difficulty — `unknown`, не фальшивый normal/seed0.
  See Save semantics above; ASCII alnum/underscore names ≤128 for editable
  legacy rules; difficulty is enumerated.

### Root mirrors / probes / stable ids

Slint1.18.1 по-прежнему без `@testable` (§4); **новых @testable нет**.
`AppWindow::probe-worlds-X` соответствует root getter `worlds-X`:

- strings: server→server-id, selected→selected-world, error, settings-error,
  seed, difficulty, confirm-kind, confirm-target, confirm-error, auto-days,
  auto-keep, auto-error, mr-error;
- bools: loading, ready, busy, settings-loading, hardcore, allow-cheats,
  backup-dialog, auto-loading, saving-auto, picking, installing, mr-dialog,
  mr-searching;
- ints: count→worlds.length, rule-count, pack-count, backup-count, mr-count.

Ids (labels localized, ids immutable):

- `ServerScreen::worlds-tab|backups-tab` (не существуют для proxy).
- `WorldsTab::retry|cancel-work|content|world-row` (row repeated);
  `WorldRow::select-world|backup|delete-world`, row name label, Space/Return
  toggles selection after pointer focus.
- `WorldsTab::difficulty|rule-row|rule-value|rule-switch`; rules repeated,
  labels announce modified state.
- `WorldsTab::install-zip|install-folder|modrinth|download-url|download|pack-row|toggle-pack|delete-pack`.
- `BackupsDialog::close|auto-days|auto-keep|save-auto|restore-target|backup-row|backup-name|rename-backup|restore-backup|delete-backup`.
  restore-target — combobox; repeated popup items `RestoreWorldPicker::choice`,
  accessible label каждого — имя мира.
- `WorldConfirmDialog::rename-name|cancel|confirm`.
- `DatapackSearchDialog::close|query|search|cancel-work|project-row|install`.

Unified production headless chain теперь server_view→settings→launch→files→
worlds::tests::checks, с прежним обязательным completion marker. Fixtures,
fake stdin child, catalog/picker/fetch seams; никаких Minecraft downloads или
OS portal. `tests/worlds_ui.rs` — отдельный display-free process: RU/probes,
disabled native inputs, proxy absence и modal geometry940×620/1280×820;
review regression проверяет RU/EN long world/ZIP names, реальные text bounds
внутри кнопок, renderer glyph metrics коротких labels, отсутствие overlap и
выхода world/backup/right-panel actions за viewport при обеих размерах.
История настоящего GUI/MCP/review — stage5b-gui-check.md; финальный native
all-screen checkpoint этапа 8 фиксируется отдельно в stage8-check.md.

## 14. Mods / Plugins (этап 5c)

### Plugins redesign follow-up (2026-11-15; supersedes old filter toolbar)

Mods and Plugins share two workspaces, default **Installed**; **Search** keeps
the existing compatibility filter, provider, live query, catalog cards and
Local file action. Tabs use the same centered 42px `DashboardTab` track as
Players. Local/remote install, update, toggle, delete, ZIP-copy and restart-only
behavior below remain; update now requires explicit warning confirmation too.
CurseForge is still catalog/preview-only, with its existing Settings key gate.

New ModsModel properties: `mc-versions:[string]=[]`,
`versions-loading:bool=false`, `versions-error:string=""`. New callbacks:
`source-selected(string)` (`modrinth|curseforge`), `version-selected(string)`
(compatibility filter only), `load-versions()` (explicit retry),
`suspend-search()` (lifecycle-only retirement, NOT cancellation of filesystem work)
and `window-shown()` (delivery after successful native Show and `ui_visible=true`).
Names map to the same snake_case Rust API. ServerMeta/Settings/file formats are
unchanged. No API key is added to logs, assets, probes or request/cache identity.

The Minecraft-release catalog starts on the first Search visit, asynchronously via an
injected `game_versions` dependency and existing `catalog::core_versions`
(`vanilla,false`, including for plugin/proxy capabilities; never Velocity releases).
20s timeout,2000 token cap, scoped generation/directory epoch/request serial and
scope cancellation. The current value is inserted first even when custom or
absent from the list; the empty-string `All versions` option retains the
existing unfiltered/wildcard semantics. Successful loads NEVER select latest or
change the current filter; failure keeps the current value usable and offers
retry plus an explicit custom-filter pencil/input. Leaving Search cancels a
pending version request; re-entry starts it once if it has not settled. This filter affects catalog
search/install only, never persisted server metadata. Update still uses actual MC.

`query-edited` invalidates/cancels obsolete searches, gallery and icon batches
immediately, clears actionable stale rows, caps text1000 scalars and starts one
owned cancellable trailing300ms task. Enter cancels that task and searches now;
provider/version selection invalidates first, then uses that same trailing task
for empty/whitespace Popular or searches immediately for a nonblank query.
Empty/whitespace uses provider-ranked Popular; first Search entry and
clearing a nonempty query start one scoped browse. Editing surrounding whitespace
does not repeat the normalized query. Installed refresh and version catalog
completion never start Search. Popular uses Modrinth `index=downloads` or
CurseForge REST v1 `sortField=6&sortOrder=desc` (`TotalDownloads`), with the
current MC and available loader filters. CurseForge restricts and validates
Minecraft class (`6` mods, `5` Bukkit plugins); its loader enum does not cover
plugin server cores. Modrinth text relevance and the existing CurseForge text
download ordering are unchanged. Busy/picker/delete confirmation
defer the latest intent; completion schedules it once when available. Switching
to Installed retires Search debounce/requests/gallery/icons, closes previews and
keeps query, provider, filter and already accepted search results. Re-entry
resumes an interrupted search intent exactly once, when admitted; completed
queries are not repeated automatically. Off-page search and installed action
callbacks do not admit work. Native hide retires rather than replays pending
searches and dismisses any unconfirmed warning.
Explicit cancel-work does not renew it. Close/server switch/root epoch changes
and shutdown retire queued/in-flight work; native hide calls
`suspend-search()` synchronously before quick hide/show can revive a response.
It does not cancel admitted filesystem work. A completed mutation refreshes the
Installed snapshot immediately even while hidden. Its outcome (including partial
counts and the first meaningful error) is delivered only once on Show, only in
the same Mods route, server generation and directory epoch. Leaving that scope
or shutting down discards the pending outcome; Show does not replay Search.
Callbacks also require current server/mods route, visible/not quitting state,
scope generation and search revision. Missing CF key still makes zero backend calls.
Existing bounded media cache/single-flight/revision checks are unchanged.

Presentation: one filter row with34px controls, themed6px radii, provider selection
and both popup options show embedded16px genuine Simple Icons SVG marks. Sources,
pinned upstream commit, CC0 and trademark notice, original/bundled SHA256 are in
`app/ui/brands/README.md`; no runtime SVG URL or new dependency/license rewrite.
`ModsSelect` has focus ring, accessible combobox value/expanded state, bounded
scrollable popup, Home/End/Up/Down selection, Enter/Space and Escape; values remain
controller-owned. Query/custom drafts reconcile model changes independently of
native editor caret/selection. The progress row exists only for active work;
completed mutations use translated in-app toasts. An idle empty grid is 28px and displays a
search hint, an actual no-match message, an unfinished-search hint, or neither during loading/error. `search-completed` is controller-owned, reset on new query/filter/work or scope retirement, and set only by an accepted successful response. Suspension cancels pending callbacks while keeping a settled snapshot; no-match requires that flag and zero results. Direct public ModrinthProject deserialization interprets ambiguous `versions`-only payloads as legacy search hits; endpoint DTOs independently interpret bulk `versions` as project IDs and prefer explicit `game_versions`. Cards use two columns when
the results area is at least920px, otherwise one;12px gaps and132px card height,
odd final card keeps column width. Each actual nested Image is explicitly40×40
inside a clipped40px holder. Titles are Text, preview is a labelled Screenshots
toggle with show/hide accessible context; bounded
two-line description, compact downloads (156.0k/1.5k) with a local download glyph, compatibility metadata and
explicit Install have disjoint bounds/full accessible context and tooltips.
One 48px installed row: controlled Config-style switch, 32px artwork, elided
name, then 34px icon-only Update and Delete. The visible JAR name drops the
extension and disabled suffix; ZIP display and all exact action identities are
unchanged. Exact names remain accessible and in tooltips. The count beside the
Installed title includes disabled files and has a localized accessible label;
folder identity stays in the model/probe, not beside the count.
The Installed wrapper is transparent with no full-workspace border/inset;
header, count, refresh, row surfaces and group actions remain.
Multi-select
shows separate per-row checkboxes; it disables the
enable switches and exposes group Update/Delete with selected count. Selection
is keyed by exact filename plus verified snapshot: an unchanged file remains
selected across refresh/workspace switch, while removed, replaced or unverifiable
targets are unchecked. Unconfirmed actions cannot write.
The always-visible restart/ZIP banner is removed: restart/no reload is in the
confirmations, and the ZIP caveat is on the Local file action's help.
`installed-snapshot:bool=false` becomes true only after a successful initial
listing and resets on close/server change. The existing installed rows and empty
state remain in place while an automatic refresh runs; the fixed-size Refresh
action exposes the in-progress state. `dismiss-error()` explicitly clears an
operation error, independently of search edits; failures remain readable until
dismissed or the existing operation lifecycle clears them.

Current IDs: `ModsTab::{filters,mc,versions-retry,custom-toggle,mc-custom,query,
provider,local,clear,results-grid,project-row,installed-panel,refresh,installed-row}`;
mc-custom exists only when opened. Former separate `modrinth|curseforge` search
buttons are intentionally replaced by `provider`, tests updated synchronously.
`ModsTab::{navigation,installed-tab,search-tab,installed-title,installed-count,installed-list,
multi-select,batch-update,batch-delete,inline-preview}`;
`ModGallery::{close-preview,gallery,preview-status,preview-image}`;
`close-preview` is a tab-focusable 28×28 button with localized label, 8px right
inset, in the header and above the preview pixels at either column breakpoint.
`ModsSelect::{selected-logo,option-row,option-logo}`; `ModIcon::artwork`;
`ModProjectRow::{artwork,title,description,downloads,compatibility,expand,install}`.
No `@testable` (pinned Slint1.18.1); public globals/root probes and element geometry
remain the testing surface. Headless tests are structural/behavioral, NOT pixel PASS.

Wizard follow-up: `open()` starts the current core catalog once at readiness.
Accepted core and snapshot changes immediately replace that catalog request.
Each changed valid MC token on a loader core schedules a compatible loader
catalog after a180ms coalescing delay; a newer intent aborts/drops the old future.
Repeated identical selections / Refresh while loading do not duplicate requests.
Manual Refresh remains available after completion/failure. Catalog work is
invalidated on core/version/snapshots/Back/navigation/hide/submit/new generation,
and Session drop aborts remaining futures. Completion checks generation, request,
directory epoch, route revision, visibility and the exact core/MC/snapshots.
Edit revisions preserve custom typing, deliberate clearing and manual loader
selection. EULA, artifacts, Java installation and creation remain explicit.
Create alone has
700-weight text and a34px icon holder with the actual16px server-plus composition
centered at y9; other Wizard button text stays400. Original card hierarchy/width
and controlled-draft synchronization are preserved.

Synthetic GUI handoff (no production controller/network/portal/filesystem):
`ui_gallery plugins-reference [en|ru] [dark|light] [normal|small]`, plus
`plugins-reference-empty|error|loading|long`; normal1280×820, small940×620.
Memory-only debounce/filter/preview/toggle and single/group confirmation callbacks;
Local file, Install and Confirm use explicitly synthetic toasts only. Preview
tiles use generated opaque raster PNGs decoded by the production image service.
CF selection displays a
synthetic missing-key hint. Wizard presets use canned entry/core/version catalogs,
counting version requests in Wizard.stage. Java/disclosures do not fetch.
Production scheduling is separately tested
with injected controlled catalogs, not inferred from synthetic fixture callbacks.

`ui/mods-model.slint`, `mods-tab.slint`, `src/mods_view.rs`, pure services
`services/server/mods.rs`, `mods/media.rs`, bounded `mod_icons.rs`.
Tauri-команды не возвращаются. Форматы settings/server.json не меняются.

### Routing / capabilities

`ServerView.active-tab="mods"`; новые bool `mods-available=false` и
`uses-plugins=false` (Rust `mods_available`, `uses_plugins`) вычисляет
`services::server::mods::capability(core)` при header sync. Mods доступны для
Fabric/Forge/NeoForge/Quilt; Plugins для Paper/Purpur/Spigot/Bukkit/**Folia**.
Vanilla/Velocity/proxy вкладки не имеют. Velocity service mapping сохраняет
loader=velocity/type=plugin/folder=plugins на будущее, не добавляя новую UI-фичу.
Folia использует Modrinth paper/plugin. `ServerMeta.mod_folder()` делегирует
тому же источнику истины. Шесть нынешних tabs помещаются при940px.
Files dirty-editor navigation guard остаётся перед сменой вкладки/сервера/Back;
Launch drafts и существующие Console/Logs/Files/Worlds callbacks сохранены.
Mods.close вызывается при уходе/Back/смене сервера, отменяет pending работу.

### Native external JAR copy (2026-12-10)

Mods/Plugins use the **existing sole** `native_events.rs` Winit router, alongside
Files and physical shortcuts; no second native filter. Files' batching,
admission and `upload_many` are unchanged. Config icon DnD remains deferred.
Native Mods admission is restricted to screen=server, tab=mods,
workspace=Installed, visible/not quitting, ready, not loading/busy/picking,
no delete/update confirmation or image viewer, and the accepted server identity,
generation and directory epoch. Search is not a drop target.
The existing `Nav.scope-invalidated` owner also calls the internal
`ModsModel.cancel-native-drop()` / `on_cancel_native_drop` callback synchronously;
it is extended, not replaced by a competing navigation callback.
This callback is an eager cancellation path, **not the only precommit guard**.
The blocking worker requests a fresh snapshot through
`Weak::upgrade_in_event_loop` both before staging and inside the service's actual
precommit. Only that UI-thread closure reads `AppWindow`/`active_route`, selected
server, Installed workspace, ready/busy/loading/picking/modal/viewer state and
visibility. The worker receives an owned boolean and rechecks its shared
scope/generation/epoch/cancel token after receiving it. Missing/disconnected
snapshot, dropped UI or a two-second timeout fails closed. The bounded wait
occurs exclusively in `spawn_blocking`, never on the UI thread.

Snapshots also compare admission-time `Nav.screen-revision` and new read-only
`ServerView.view-revision:int=0` (`get_view_revision`, no root mirror/`@testable`).
`select-identity` and `show-tab` synchronously increment view-revision on a
change, independently of the Rust Nav callback; `show-screen` already increments
screen-revision. A supported screen/tab/identity ABA completed before the
corresponding queued-drop check, worker UI snapshot or result check is rejected
by the changed revision, even without the optional Nav owner. The callback-free
staged-copy tests place navigation after staging but **before** the precommit UI
snapshot; they do not establish atomicity between that snapshot and publication.
Direct raw property setters are not navigation APIs; a currently wrong raw-set
screen/tab is still refused by the fresh snapshot. Navigation after the snapshot
or final check can race with persist; cancellation is best-effort and a durable
copy may remain. This is not a UI/filesystem atomic compare-and-swap or rollback.

`ModsModel.dragging:bool=false` (`get/set_dragging`) mirrors to root
`mods-dragging` / `get_mods_dragging()` and permanent
`AppWindow::probe-mods-dragging` (`true|false`). There is no new `@testable`.
Hover uses only a cheap absolute-path/JAR/Unicode-leaf shape check, **not** a
promise that the file is valid. `ModsTab::drop-hint` and the tab outline mean
“copy into this tab”: there is no cursor hit-testing, row target or fake Upload
button highlight because native file events carry no coordinates.

The first iteration is **one JAR at a time, copy only**: no source deletion,
move, merge, replacement or automatic server reload. ZIP/disabled artifacts,
directories and special files are not accepted by DnD. The chooser's existing
JAR/ZIP policy is unchanged. The native path stays a lossless `PathBuf` throughout;
non-Unicode parent components are not rewritten, and non-Unicode filenames are
explicitly refused (the destination service requires a Unicode name). The app
does not canonicalize the incoming source or bypass ancestor/reparse checks.
The crate-private chooser dependency also now carries `Option<PathBuf>` instead
of `Option<String>`; chooser source paths no longer use lossy Unicode conversion.
This changes no Slint callback or persisted format.

Events observed before the next UI turn are grouped with bounded storage
(one path; a second event marks the whole group rejected). More than one event
in that group publishes **nothing**. No IO occurs before admission. A late event
while a native copy is in flight is refused and cancels remaining work, with an
explicit “earlier copy may have completed” error. Winit has no gesture ID/end
event: events split over multiple turns **cannot be treated atomically**. A first
file may already be durably copied; if its completion was already delivered,
another event is a new admission. Never promise whole-gesture rejection/rollback
or batch atomicity; drop one file and wait for its result before the next.

The worker uses `mods::prepare` and the **same** `install_local` transaction,
extended by `install_local_checked` with an additional caller precommit fence.
Ancestor/reparse, regular-file, 256MiB, archive limits/CRC, staging/hash comparison,
unique-name and `persist_noclobber` checks are retained. Source and existing
destination files are never removed. A concurrent destination collision fails
closed; the existing service's suffix policy handles pre-existing names.
Scope/cancellation is checked before/after async admission, before blocking IO,
immediately before publication, and again before result presentation. Closing,
navigation/generation/epoch changes, workspace changes, hide/suspend, cancel,
native cancellation/leave/close/occlusion retire pending work. Cancellation cannot
undo a completed persist or close the tiny check-to-persist race with external
programs; filesystem-wide transactional rollback/locking is not promised.
No success toast is shown on hover/drop/admission: only a completed copy result.
Stale results cannot report into another selection/workspace, including workspace
ABA: the report also checks its native admission serial. Installed refresh
reconciles admitted work; retired native reports (including hide cancellation)
are discarded rather than replaying a success on Show.

**Keyboard/fallback:** `ModsTab::installed-local` offers the existing
`install-local()` chooser on Installed as well as Search (`ModsTab::local`).
Tab/Shift+Tab reach Local file with the existing focus ring; Enter/Space activate
the same chooser. Native chooser Cancel is non-mutating. Cancel pending work
remains available while copying. No drag is needed to install a local artifact.

**Platforms / evidence:** pinned Winit0.30.13 delivers one HoveredFile/DroppedFile
per path on Windows and X11, with no file-event coordinates. X11 canonicalizes
paths **upstream**, so this layer cannot recover/reject the original symlink
spelling that Winit already resolved. Native Windows OLE/file-manager behavior,
effect/cursor negotiation, reparse/UNC cases and real native X11 delivery are
**NOT VERIFIED**; source retention describes app behavior, not an OS-wide move
guarantee. Native Wayland generation of these events was not found in the pinned
implementation: **unavailable in this route / NOT VERIFIED**, not supported by
synthetic tests. Use Local file (portal chooser) instead. No new Wayland bridge,
Windows hook or macOS validation is included.

Local synthetic coverage is added to `mods_view::tests::checks` through
`Router::event`: Mods and Plugins success/source retention, no early success,
suffix collision, multi-event rejection, wrong route/workspace/state,
pending cancellation/ABA, invalid archives/directories/symlink ancestors,
non-Unicode filename rejection, and blocked-worker cancellation/workspace/route/
epoch/hidden/second-file races. Pure native-path tests and service precommit/
no-clobber tests are also added. The production fixture now connects the real
`core_change_view::connect` Nav owner in the same order as `run()`; registration
does not inspect a server or fetch anything. An additional isolated controller
fixture intentionally has **no Nav/ServerBridge owner**: a test-only hook holds
the actual `install_local_checked` precommit after staging, then screen/tab leave,
screen/tab/identity ABA and raw-set wrong routes must refuse publication using
the fresh snapshot itself, retain source bytes and clean the stage. A pure
route-stamp unit test covers active-route and ABA rejection. These tests,
build/clippy and live GUI are
**NOT RUN** under the OOM restriction; no runtime or visual PASS is claimed.
Future GUI checkpoint:1280×820 and940×620, EN/RU, Mods/Plugins Installed normal/
hover/pending/error/result, Local file keyboard Cancel, Search rejection, hide/
Back/navigation and Files DnD regression; Windows and X11 separately. Native
Wayland requires a separately approved transport, not a PASS from this checkpoint.

### Types, defaults, callbacks

Все свойства `ModsModel` in-out. Строки по умолчанию `""`, bool=false,
models=[], int=0, кроме `source="modrinth"`:

| Type | Properties |
|---|---|
| string | server-id, core, folder, error, mc-version, query, source, search-error, expanded-key, gallery-error, target, progress, confirm-kind, active-page (`installed`) |
| bool | is-plugins, ready, loading, installed-snapshot, refreshing, busy, picking, dragging, can-search, searching, search-completed, gallery-loading, delete-confirm, selecting |
| int | cache-count, selected-count, confirm-count, confirm-ticket, expanded-index (`-1` when closed) |
| [InstalledMod] | installed |
| [ModProject] | remote-results |
| [GalleryImage] | gallery |

- InstalledMod: `name:string` exact filename **including .disabled**, `display-name:string`, `initial:string`
  Unicode first letter, `enabled:bool`, `selected:bool`, `size-text:string`, `size-bytes:string`
  exact u64 decimal, `modified:string` RFC3339 nanoseconds, `icon:image`.
  Missing icons use initial, not a web/data URL.
- ModProject: `key,source,project-id,title,initial,description,downloads,versions,
  server-support:string`, `installable:bool`, `icon:image`. key is
  `modrinth:<id>` or `curseforge:<id>`, never just an index/id. downloads compact
  display string (e.g.156.0k), versions at most three display versions; raw compatibility and
  filename data are always revalidated by services, not by the display strings.
- GalleryImage: `key:string` source+project+ordinal, `url:string`, `image:image`,
  `failed:bool`. At most six images of **one expanded project**. Selecting another
  closes the previous preview (intentional bounded-memory refinement vs old
  multiple-expanded cards). Loading/empty/full failure are compact inline text;
  partial failure shows placeholders in the bounded horizontal tray. The gallery
  starts 8px below its own 132px card at the same width and x position; subsequent
  grid rows move by the expanded height + 8px while the paired card stays in place.
  Closing is allowed during a preview request and compatible busy states.

Callbacks (kebab-case→snake_case):
`open(string id), close(), refresh(), query-edited(string), search(string source),
expand(string source-qualified-key), install(string key), install-local(),
toggle(string exact-filename,bool desired-enabled), update(string exact-filename),
request-delete(string exact-filename), confirm-delete(int ticket), cancel(), cancel-work(),
select-page(string), toggle-selection(), select-row(string exact-filename), request-batch(string kind)`.
`query-edited` updates query/can-search (`can-search` means nonempty text, not
provider admission) and invalidates old search/gallery/icon revisions when the
normalized query changes. Empty/whitespace enters Popular. Enter uses Modrinth by default, or
CurseForge after explicit CF selection. Clear search clears results/previews/
errors without leaking previous-source results. `update` and `request-delete`
capture a single target, and `request-batch(update|delete)` captures all selected
targets in lexical exact-filename order. Legacy ID `ModDeleteDialog` and boolean
`delete-confirm` now cover both warnings. Modal shows the exact single name or
the captured group count; Escape and initial Enter Cancel without I/O. A ticket
authorizes only its own warning once. The controller also matches active route,
server generation, directory epoch and the verified snapshot before admitting
the callback. The service rechecks the target at mutation using size/mtime plus
`dev,ino,ctime` on Unix or volume and 128-bit `FileIdInfo` from a regular-file
handle on Windows (verified NTFS/ReFS only, reparse points rejected). Missing or
unsupported IDs can be listed, but may not authorize update/delete/toggle; two
unknown IDs never match. These path/metadata checks detect observed replacement;
they are not atomic compare-and-unlink against arbitrary external actors.
Operations serialized (one global busy state per selected server; no new
parallel row mutations). `progress` is a **transient stage**, not fake byte
percent. One reservation covers the batch; sequential items check cancellation
and scope between items and at commit. Networking may be cancelled independently;
admitted blocking work is joined before releasing busy or counting cancellation.
Outcomes distinguish changed, current, failed and unprocessed/cancelled. A group
posts one concise toast and retains the first meaningful failure inline; refresh
starts once, not per file. An accepted explicit Installed Refresh replaces a
previous inline error on listing failure, including when that manual request
was coalesced behind another in-flight listing in the same mutation revision.
Queued refresh work from before a mutation's revision change becomes automatic
reconciliation. Initial listing, polling and post-operation reconciliation only
show a listing failure if the notice is empty; they do not replace mutation
details. Failure keeps the last good Installed snapshot. Success clears a
listing error, not an operation error.
Polling does not repeatedly toast. No automatic server reload/restart/Java invocation.

### Filesystem / update / admission guarantees

- Missing mods/plugins folder is Empty; permission/I/O errors shown. Only regular
  JAR/ZIP and JAR/ZIP.disabled files listed; symlink folders/files/special entries
  rejected. Local ZIP remains a ZIP, not extracted (and may not load in Minecraft).
  Displaying ZIP rows improves visibility vs old list which silently hid copied
  ZIP files. Toggle/delete never traverse into unrelated configuration files/dirs.
- Explicit rfd JAR/ZIP picker permits external **read** sources; destination is
  only fresh validated server mods/plugins. Source symlink ancestors rejected;
  copy staged, size/mtime/content hash rechecked, ZIP validated before publish.
  Name collisions get `name (1).jar` etc and exact published name in progress.
- Toggle creates target atomically without replacement (`hard_link`, then source
  unlink with rollback); existing regular or dangling-link target is never
  overwritten. User .disabled variant is preserved by update. Hard-link support
  on the configured filesystem is required; unsupported FS gets an explicit error.
- UI+service share `runtime::reserve` with Files/Worlds/version/save/delete/start.
  Running-server mutations remain allowed (legacy behavior), but Minecraft may
  keep a JAR open/locked; OS write errors are shown; changes require next restart.
  Configuration lock is never held across HTTP. Prepared operation retains its
  guard from identity validation through remote download to publish; ownership
  moves **inside** non-cancellable blocking work, so UI cancellation/async abort
  cannot prematurely unlock the actual filesystem transaction.
- Prepared identity includes requested ID, canonical server root, core and actual
  MC. Metadata ID/root/core/version checked freshly before staging and commit;
  directory epoch prevents Settings A→B→A from reviving work. Controller selected
  server generation + search/gallery revisions reject late picker/search/media
  completions. No UI I/O, hashing, ZIP parsing or image decoding. Stable VecModel
  for installed rows; unchanged polling ticks do not replace it or rows/icons.
- Install re-fetches the actual Modrinth project and rejects unsupported server
  projects even after a stale search. Select newest compatible MC+core loader,
  primary only if server-compatible, otherwise another compatible file/version.
  Empty/`.*` MC adds no literal wildcard facet. Explicit MC override affects
  search/install. Update uses fresh reserved server MC (ignores input override);
  if server identity changed since opening, reopen is required.
- **Update identity is SHA1 of installed bytes, including disabled artifacts**:
  official API v2 `POST /version_file/{sha1}/update?algorithm=sha1`, JSON
  `{loaders:[loader],game_versions:[actual_mc]}`. Verified via Context7
  `/websites/modrinth_api`, 2026-11-02. 404/unknown hash is a meaningful error,
  original untouched; **no fuzzy filename search fallback**. Returned project is
  rechecked for server support. No dependency/modpack automatic installation.
- Require valid API SHA1 and exact file size, bounded complete HTTP200 body and
  valid ZIP/JAR (including CRC) before publishing. Old content SHA1 snapshot
  rechecked immediately before commit; external changes produce conflict. Same
  original path uses atomic replacement; a different target uses no-clobber
  publication, then old unlink; failed old unlink rolls back the new owned file.
  If rollback itself fails, report both-file recovery state rather than remove
  more files. A validated same-hash candidate is compared byte for byte and
  reports already current without rewriting or renaming; unknown hash/404 still
  reports failure. Cancellation/partial body/bad hash/
  filename/collision/staging errors leave the original intact. Like Files this
  is not a sandbox against an adversarial concurrent external directory rename.

### Network / credentials / resource limits

MR and CF JSON streaming bounded8MiB; serde recursion limit remains enabled.
MR bulk≤100 IDs, CF≤100, search UI≤40 results. API timeouts; CF has **no redirects**
on authenticated search/bulk/files. Key only in x-api-key header, never in URLs,
media requests, probes, logs or cache keys. Missing key from Settings produces a
localized error **without even calling the backend**. CF remains **catalog and
gallery only**, no new install buttons. Existing public API helpers retained.

Artifacts≤256MiB (unknown-length chunks also bounded), network timeout120s,
connect10s, at most5 HTTP(S) redirects, no credential-bearing URLs/HTTPS downgrade.
Production artifact/media URLs require HTTPS; HTTP allowed only for loopback
fixtures, never an insecure production CDN URL.
Media≤4MiB encoded per URL, safe Files decoder (dimensions/allocator/SVG pattern guards),
icons downscaled128px, Mods/Plugins gallery1600px longest edge (§31; small images
not enlarged). Modrinth prefers bounded `raw_url` with `url` fallback, or a plain
URL string; CurseForge prefers its full URL with one bounded thumbnail fallback. Distinct safe URLs only, still
subject to the same redirect, size, decode, cache and shared concurrency rules.
Remote media
shares three transport-only permits across search/gallery batches; up to six
encoded bodies have separate residency admission. Icon/gallery class lanes feed
one common heavy-memory permit retained by blocking work (§31). Remote icons use
one current batch (≤40 URL groups, ≤3 active futures); repeated listing refreshes
reuse an in-flight batch instead of queuing more waiters. Projects sharing a URL
share its request. Query edit/search/cancel-work/server switch/close cancel old icon batches;
completion/cancellation/error releases admission. Successful cache hits do not
download again; failed images stay cached until listing refresh clears failures
(at most one retry per URL in the next batch, never a tight retry loop).
Superseded queries/previews cancel pending requests. Local icon jobs use the icon
class lane and the same common heavy-memory permit, not network admission (and
are sequential within each refresh). A decoder owns its permit inside
blocking work until it actually finishes, even on cancellation. Local decode
sequential. Decoded cache≤256 entries **and**64MiB;
failure cache bounded and refresh retries. Local key=root+filename+len+mtime;
remote key=URL+thumbnail dimension. Models independently bounded: at most256 local
icons,40 remote icons,6 gallery images; large installed lists use placeholders.

JAR icon reader uses Files `safe_archive` ZIP64 EOCD preflight + bounded central
metadata (≤20000 entries/16MiB), not legacy unchecked ZipArchive construction.
Metadata≤1MiB; raw/compressed icon actual bytes≤256KiB; only Stored/Deflated
compression accepted **before decoder construction**, actual read+CRC checked.
Fabric string/object icons, Quilt quilt_loader.metadata.icon, Forge/NeoForge
META-INF/*mods.toml logoFile/default logo.png. Malformed/missing→placeholder.

### Testable mirrors / ids / coverage

Slint1.18.1 has no `@testable`; retain established root getters + invisible
`AppWindow::probe-mods-*` (accessible-label). No secret-bearing properties:

- strings: server→server-id, folder, error, source, search-error, expanded-key,
  gallery-error, target, progress, active-page, confirm-kind;
- bools: ready, loading, refreshing, busy, picking, searching, gallery-loading,
  delete-confirm;
- ints: result-count, installed-count, selected-count, confirm-count, gallery-count, cache-count.

All getters are named `mods-*` / Rust `get_mods_*`. Defaults match global.
Ids: `ServerScreen::mods-tab`; `ModsTab::refresh|local|mc|query|provider|
clear|cancel-work|content|project-row|installed-row`;
`InstalledModRow::name|toggle|select|update|delete`; `ModProjectRow::expand|install` (install
exists **only MR**, client-only disabled); `ModDeleteDialog::confirm|cancel`.
Row action accessible labels contain **full exact target**, visible actions are
compact icons, names elided. RU/EN940×620/1280×820 geometry tests.

Unified production chain now extends worlds→mods::tests::checks before the
existing final completion marker. External catalog/media/portal seams are only
in injected Rust test dependencies, not hidden production env switches. Actual
download uses loopback HTTP and production validation/publication. Separate
`tests/mods_ui.rs` covers contract/geometry/translations and disabled native inputs.
Security tests use disposable FS, loopback API, CRC/hash failures, rename rollback,
credential redirect trap, bounded cache, and memory-limited hostile ZIP64 children;
old Files SVG/ZIP64 regressions preserved. Native MCP remote gallery/search NOT
claimed by these automated tests; see isolated recipe stage5c-gui-check.md.

Listing refresh is single-flight with one coalesced pending refresh and a
mutation revision invalidated at admission and completion. A stale success/error
never replaces last-good rows; mutation completion or stale completion retries
immediately in the current server/directory generation, without waiting for the
8 s poll. Failed reads release refreshing admission. Keyed VecModel reconciliation
and unchanged-row identity remain unchanged; unrelated controls are not made busy.
The crate-private injected `ModsDependencies::after_list` barrier runs after the
real listing snapshot (success or failure), off the UI thread; default is no-op.
It adds no Slint property/callback/probe or production environment override.
Deterministic controller regressions hold old/fresh snapshots across toggle,
delete, mutation/listing errors and server switch, and hold 1×1 image providers
across repeated refresh/query replacement/cache failure retry/cancellation.
## 15. Stage 5d — Players, Config, Velocity

Implementation: `players_view.rs`, `details_view.rs`, UI-independent
`services/server/{players,config,velocity}.rs`, `services/utils/props.rs`.
Public globals/structs are re-exported by `appwindow.slint`. As elsewhere,
`server-id` → Rust `get_server_id()/set_server_id()`, `request-list()` →
`on_request_list()/invoke_request_list()`; all callback arguments are by value.
No `@testable` syntax exists in pinned Slint 1.18.1. Root getters plus the **34**
permanent `TestProbe.accessible-label` elements below are its substitute.
No raw properties, MOTD, secret value or secret length is mirrored to root/probes.

### Navigation / draft ownership

`ServerView.active-tab` adds `players|config|velocity`. Players is available on
both server types, Config only non-proxies, Velocity only proxies. Existing
Console/Logs/Launch/Files/Worlds/Mods conditions remain unchanged. Initially two
rows; §21 now uses one centered segmented track at940×620/1280×820, including RU:
8 tabs on mod/plugin-capable game servers, 7 on vanilla, 6 on proxies.
IDs: `ServerScreen::{console,logs,launch,files,players,worlds,mods,config,velocity}-tab`.

Config/Velocity share a Rust-owned draft session identified by metadata ID,
canonical root, directory epoch, generation and edit revision. Status/card
polls do not reload drafts. `back`, `select-tab` and `open-server` callbacks
consult the guard (not just button enabled bindings). Dirty navigation/reload
opens one immutable pending intent; subsequent navigation cannot retarget it.
`ServerScreen::cancel-discard` keeps the draft; `::discard` explicitly abandons
it and replays the intent only if its scope is still valid. After a directory
epoch change explicit discard clears the obsolete draft but does **not** replay
the old navigation: choose the destination again. Close cannot bypass dirty or
in-flight editor guards. Save and icon picking block dangerous navigation.
Files' existing editor guard is still consulted. Artifact export is implemented
by §16; it is independent of the Config draft and is not a world/config backup.

### PlayersModel (`ui/players-model.slint`)

All properties are `in-out`; unspecified initial values are empty strings,
false booleans, zero integers, empty lists/images.

| Properties | Type | Meaning |
|---|---|---|
| `server-id` | string | current server ID |
| `is-proxy`, `ready`, `loading`, `refreshing`, `syncing`, `busy` | bool | type, admitted snapshot, initial/disk refresh, list request and stdin operation state |
| `error` | string | inline error, never a stopped-server toast loop |
| `online` | `[OnlinePlayer]` | bounded online rows, at most 256 |
| `max-online` | int | latest known maximum/count from backend |
| `whitelist-enabled` | bool | Java Properties `white-list` value |
| `whitelist`, `ops`, `banned`, `banned-ips`, `usercache` | `[string]` | bounded disk names/IPs; only explicit stopped-IP recovery may edit banned-ips.json (§26) |
| `whitelist-name`, `op-name`, `ban-target`, `command` | string | input drafts, cleared only after an accepted write and unchanged input revision |
| `can-send` | bool | proxy input is a nonblank, bounded, single-line command |
| `cache-count` | int | bounded avatar cache entries, max 256 |

`OnlinePlayer {name:string, avatar:image, placeholder:bool}`: absent/failed media
uses the placeholder, not a broken network Image URL.

| Callback | Signature | Semantics |
|---|---|---|
| `open`, `close` | `(string)`, `()` | scope load / cancel current snapshot and image batch |
| `refresh`, `request-list` | `()`, `()` | manual disk refresh plus list / explicit list only |
| `action` | `(string kind, string target)` | validated console action below, or explicit stopped-IP recover-ip (§26) |
| `send-command` | `()` | proxy free command, strips leading slash |
| `input-edited` | `(string field,string text)` | field `whitelist|op|ban|ip|command`, updates text and revision |

Action kinds: `kick` → `kick NAME Bye!`; `ban`, `op`, `deop`, `pardon`,
`whitelist-add`, `whitelist-remove`, `ban-ip`, `pardon-ip`. `ban-target` dispatches
to `ban-ip` for a parsed IP, otherwise `ban`. `list` sends `list` on a game server
or `velocity list` on a proxy. `command` is proxy-only. Names are ASCII
`[A-Za-z0-9_]{1,16}`, IPs use `std::net::IpAddr`; CR/LF/NUL and oversized commands
are rejected before stdin. Except explicit stopped-IP recover-ip (§26), actions need a current running process, fresh
metadata/root/epoch, runtime admission and the same process `started_at` identity.
The session comparison is revalidated under the short running-map boundary after
acquiring instance-owned stdin; no global mutex spans the bounded pipe write. No shell is
used for game commands. Controlled actions are hidden on proxies.

One refresh runs at a time; pending timer/manual requests coalesce. Polling is
5 seconds only while Players is active and the app is visible. Only open/manual
refresh asks for `/list`, never event feedback/timer refresh. A short bounded
post-command refresh is scheduled without an 8-second wait. Online events have
a revision; an older disk/cache result cannot overwrite newer names or max.
Production `PlayersScoped` events carry root and process identity; the old
`EventSink::players` adapter remains compatible with non-process sinks.
Pipe readers do **not** take/try the global running-map mutex, independently of
short metadata/admission activity there. A separate short-lived
`player_sessions` publication boundary checks `(id, canonical root, started_at)`
and serializes cache mutation plus event emission against activation/retirement.
Start resets the cache and installs that identity atomically at this boundary;
Stop/kill/exit retire only their own **player** identity. Console identity is
separate (see below). Obsolete readers cancel/discard without publishing into a
restarted instance. There are still only two reader
tasks per process, no task/queue per line. Start activation uses
`running -> player_sessions -> players`; readers use only the final two locks.
Retirement releases the session-checked player boundary before taking running,
so no pipe publication can hold the map behind Stop's child/stdin wait.

Console-retirement follow-up: the captured per-process RingBuffer has a separate
`ConsoleScope` (ID/root/start identity, monotonic current token, two-pipe EOF
counter). Child Stop/normal exit retires players but **does not** retire that
current console. Buffered stdout/stderr may finish asynchronously after status
becomes stopped; both final diagnostics are appended and forwarded. The last
of the two pipe readers emits **one** EOF after both tails, never an early
stdout-only EOF before delayed stderr. Stop reports child termination, not an
assertion that both file descriptors are already closed.

`EventSink::console_scoped` / `SinkEvent::ConsoleScoped` retain this token through
the UI queue; ServerBridge checks current-token plus target ID before applying a
record. Default sink adapters preserve compatibility with old console_record/
console_line implementations. A new process buffer, successful configured-root
change (including A→B→A), or server deletion permanently revokes the old token
and invalidates its cached tail. Already queued old records cannot repaint the
new view. Supersession also wakes/cancels obsolete readers waiting on idle pipes,
without waiting for an inherited FD to close. Console publication uses a short
synchronous boundary, released before player-cache awaits; it never acquires the
global running mutex and introduces no per-line tasks or new line queue.

The existing configured console ring capacity (at most 8000 lines) remains.
If a descendant retains a current process's inherited pipe, EOF can be delayed
until that FD closes; Stop itself does not wait on pipe readers or deadlock on
their output. No Slint properties/callbacks, presentation IDs or 34 probes change
in this follow-up. Production reader and headless ServerBridge tests cover late
current diagnostics, exactly-once final EOF, root/restart revocation and queued
obsolete/wrong-ID delivery.
Stopped servers show disk lists, **never** historical log online ghosts. Running
fallback order: current cache, console tail, confined latest.log tail (256 KiB).
JSON reads reject links/special files, cap bytes at 2 MiB and entries at 10,000;
serde's default nesting limit stays enabled. Invalid arrays are explained.

Avatars use native HTTPS `mc-heads.net/avatar/{validated-name}/16`, 256 KiB/8 s
request bounds, guarded image decode and nearest-neighbour 32px heads (never the
smooth general-purpose thumbnail path), with pixelated Slint display. One cancellable
batch, at most four requests, a 256-entry decoded/failure cache; manual Refresh
retries failures. Stale scope/batch completions cannot repaint another server.
No avatar request occurs on the default Online page of a stopped server with
zero online players. Explicitly visiting another list requests only its current
32-name page (plus at most32 picker candidates), not its entire disk snapshot.

Stable IDs: `PlayersTab::{refresh,command,send,whitelist-name,op-name,ban-target,ip-target,add,from-players}`;
`OnlinePlayerRow::{name,kick,ban,op,remove}` and `PlayerHead::avatar` (row-qualified
full accessibility labels, compact icon-only actions); remove labels explain
deop/whitelist removal/unban and target. Row model mutations preserve unchanged
rows and input focus instead of replacing the whole model every poll.

### Players five-page presentation (additive redesign)

Historical implementation gate: the earlier Players unit left a retained Console
hover-recovery regression (`console_redesign_ui`). Its failed receipts remain in
`.opencode/tmp/players-redesign-*`. The subsequent Config unit's current-source
gate/repair evidence is separate (`config-redesign-*`); neither this normative
contract nor the older manually accepted Players view implies a native visual PASS.

The complete `whitelist/ops/banned/banned-ips/usercache:[string]` snapshots and
`OnlinePlayer` schema remain unchanged. `players_presentation` is a no-IO shared
projection used by the controller and explicitly synthetic gallery. New fields:

| Property | Type/default | Ownership/meaning |
|---|---|---|
| `active-page` | string=`online` | UI intent accepted by Rust; `online|ops|whitelist|banned|ips`; proxies permit only online |
| `page-rows` | `[OnlinePlayer]` | current sorted/deduplicated32-entry disk list page; address rows always placeholder |
| `page-index/page-count/entry-count` | int=`0/1/0` | clamped zero-based page, total pages (at least1), deduplicated list count |
| `ip-target` | string | separate manual IPv4/IPv6 draft, never a player-name draft |
| `picker-open/picker-query` | bool/string | explicit picker visibility/search (max64 characters); reset on navigation/open/close |
| `picker-rows` | `[OnlinePlayer]` | at most32 current matching candidates |
| `picker-index/picker-pages/picker-count` | int=`0/1/0` | clamped paging/count after case-insensitive substring search |

New callbacks: `select-page(string)`, `navigate(int delta)`, `toggle-picker()`,
`search-players(string)`, `navigate-picker(int delta)`, `choose-player(string)`.
Deltas clamp to±1 and indices clamp after snapshots change. A picker choice fills
the matching existing name draft, increments input revision and closes; it never
sends implicitly. All entries remain reachable by pagination (10,000 per input
file retained), not silent truncation. Picker candidates union online, usercache,
ops, whitelist and bans, deduplicate case-insensitively and validate strict names.
The IP picker is **online-only** and uses explicit confirmation, not a fake IP
in a text field. Search and page navigation only project bounded models.

Additive action `ban-ip-player NAME` formats `ban-ip NAME`. Only this kind accepts
a name for IP resolution: original `ban-ip` and `pardon-ip` still require strict
`IpAddr`. Controller checks UI online membership and the current process's latest
online cache before the existing session-guarded stdin write. Minecraft Java
dedicated-server support: https://minecraft.wiki/w/Commands/ban#ban-ip (read
2026-11-12) explicitly permits the name of an **online** player as the address
target. No reverse lookup, log IP scan, address persistence or invented association.
The server resolves the address; existing address-only disk entries have unknown
owners and a consistent geometric pixel head. Manual IP formatting remains strict;
§26 now refuses running IPv6 pardon with explicit offline recovery help. Some
vanilla versions reject IPv6 syntax/addresses (the
same source documents MC-97885). UI explicitly says server support/results must
be checked in Console; stdin write success is NOT a server-command acknowledgement.

Duplicate adds to ops/whitelist/banned/address lists report an error without
writing stdin. Existing input revision protection includes the IP draft; errors
retain drafts and newer edits are never cleared. Open/close clears all list and
picker projections to prevent previous-server data from flashing. Root/epoch,
active-route, app-visible, process instance and runtime reservation guards remain.
Normal CRUD uses existing commands; §26 adds only explicit stopped-IP recovery.
Other offline lists stay read-only; proxy command Send remains. Kick/Ban and removals/unban require captured
target confirmation (Cancel initially focused); Op grants directly or gives
already-listed feedback. No whitelist-enable toggle added.

Five `DashboardTab` segments use exactly the dashboard's existing42px track,
4px padding,2px gap,34px segments/radius11 and theme paints. Refresh is34×34 at
right, selected/disabled while refreshing; no conditional Loading label or row
height change. Previous rows remain during refresh. All rows are48px with32px
crisp heads and34px actions; only the active page gets the ListView space.
`PlayersTab::{online-tab,ops-tab,whitelist-tab,banned-tab,ips-tab,previous,next,
picker-search,picker-list,picker-close,choose}` are stable presentation targets.
Read-only `page-probe`, `page-count-probe` (`index;pages;count`),
`picker-count-probe` (`open;index;pages;count`) expose state without experimental
`@testable`. Existing34 stage5d probes remain unchanged.

Safe gallery adds `players-reference`, `players-reference-long` (320 entries),
`players-reference-empty`, `players-reference-stopped`, `players-reference-proxy`,
`players-reference-loading` (128 total presets). New optional fixture callbacks
validate inputs, synthesize delayed in-memory CRUD/refresh and error recovery
(`FailFixture`), and preserve input revision on failure/new edits. All list pages
share an original8×8 pixel head. IP rows deliberately retain fallback heads. The
fixture's explicit online-name IP result is documentation-only198.51.100.42,
not evidence that production knows any player's address. No controller/HTTP,
filesystem, Java/server process or OS clipboard is used by Players gallery.
The standalone gallery host also overrides `copy-text` to a no-op, so native
Console/Logs hint activation checkpoints never overwrite the OS clipboard.
Headless tests do NOT install this override and exercise the production native
Copy bridge against the testing backend's private clipboard.
Normal1280×820 and small940×620, EN/RU dark/light remain native GUI checkpoints.

### ConfigModel (`ui/config-model.slint`)

All properties `in-out`, initial strings `""`, booleans false unless specified, lists/images empty.

| Properties | Type | Meaning |
|---|---|---|
| `server-id`, `error` | string | admitted server / inline error |
| `ready`, `loading`, `saving`, `picking`, `dirty`, `discard-open` | bool | snapshot, work and confirmation state |
| `raw` | string | single authoritative Java Properties editor draft (2 MiB budget) |
| `quick` | `[QuickProperty]` | 19 quick rows; MOTD is the twentieth quick property |
| `motd`, `preview` | string | parsed MOTD presentation / bounded **plain text** preview |
| `motd-editable` | bool | quick MOTD fits its 16 KiB presentation budget |
| `quick-valid` | bool, default true | authoritative raw syntax parsed; false locks quick controls/MOTD while retaining last valid projection |
| `icon`, `has-icon` | image, bool | validated existing/picked icon or placeholder |
| `raw-mode` | bool | compatibility state only; both synchronized columns now remain visible in either state (§26) |

`QuickProperty {key:string,value:string,boolean:bool,editable:bool}`. Exact quick keys:
`motd, server-port, online-mode, max-players, white-list, view-distance,
simulation-distance, difficulty, gamemode, pvp, hardcore, spawn-protection,
enable-command-block, spawn-monsters, spawn-animals, allow-nether,
enforce-secure-profile, sync-chunk-writes, prevent-proxy-connections,
max-tick-time`. Boolean rows match the old UI's eleven switches; numeric quick
properties receive numeric/range validation. Unknown raw keys are retained.

| Callback | Signature |
|---|---|
| `open`, `close` | `(string)`, `()` |
| `raw-edited` | `(string)` |
| `quick-edited` | `(string key,string value)` |
| `format` | `(string code,int anchor-byte-offset,int cursor-byte-offset)` |
| `save`, `reload`, `pick-icon` | `()` |
| `confirm-discard`, `cancel-discard` | `()` |
| `request-navigation` | `(string kind,string target) -> bool` (internal navigation adapter) |

Raw edits dirty immediately, including invalid syntax; quick edits patch the
same raw text. Invalid raw input is retained with an error; quick controls may
show the last successfully parsed values but cannot rebuild/erase invalid raw.
The narrow Java grammar supports `=`, `:`, whitespace separators, escaped keys,
comments, continuations, escaped leading spaces and Unicode UTF-16 surrogate
pairs (emoji). Quick edits preserve unrelated/unknown physical lines/comments,
normalize CR/CRLF to LF and collapse duplicate occurrences of the edited key;
raw duplicate-key semantics are last-wins. No forced `&`→`§` conversion.
Disk reads follow Java `Properties.load(InputStream)` Latin-1 byte semantics.
Save serializes non-ASCII document characters as ASCII `\uXXXX` UTF-16 units
(surrogate pairs for emoji), without rebuilding separators/comments/continuations
or double-escaping existing literal `\\u...` strings. Identity escapes before
non-ASCII characters are normalized to equivalent Unicode escapes. The 2 MiB
budget also applies to the serialized representation; overflow fails before
publication. The current raw UI draft/selection is **not** replaced on Save;
its conflict snapshot stores the actual escaped bytes written to disk. Explicit
Reload may therefore show normalized escape sequences. Independent regression
checks use `java_properties` for Latin-1/BMP grammar and std UTF-16 validation
for real surrogate pairs (the old crate rejects individual surrogate units).
Quick/MOTD text layouts are bounded at 16 KiB: an overlong value is presented
as a disabled/read-only prefix with an explicit hint to edit raw. The complete
authoritative raw value remains intact and may still be saved as raw text.

MOTD has 16 color codes plus `l/o/n/m/k/r` insertion at UTF-8-safe selection
boundaries. Preview recognizes `&`, `§`, literal `\u00A7`, strips recognized
format codes and displays plain text (4096-byte bound). No HTML, MiniMessage,
obfuscation animation or styled segments are claimed; preview never rewrites
the real draft. Reload asks confirmation when dirty. Save is allowed while a
server runs, with a restart notice. Byte-for-byte baseline conflict checks
(stronger than a hash comparison) stop external Files/Worlds edits. Validation
precedes atomic staged/synced replacement; failures/newer edits keep dirty state.
Reservations are owned inside blocking work, including cancellation.

PNG chooser uses `rfd`, validates actual bytes and **64×64 IHDR before decode**,
rejects non-PNG/wrong size rather than silently resizing, then atomically replaces
only `server-icon.png`. Existing icons are bounded too. Cards now use the same
guarded decoder; their cache includes configured root, ID, size and mtime
(plus inode/ctime on Unix, invalidating atomic replacements and root ABA). The chooser
now captures/retains its native parent via public Slint WinitWindowAccessor before
starting rfd. No native portal success is claimed from injected tests. rfd0.15.4's
public Option conflates cancellation and portal failure: None shows a neutral
"No file selected" recovery hint, not a fabricated cancellation/error diagnosis.
Injected errors and a120s dialog timeout show localized inline failure/retry help.
Cancel abandons only dialog selection; admitted decode/atomic IO is not cancellable
and keeps runtime admission until completion. Properties drafts/dirty stay unchanged.
An explicit Enter icon path… recovery flow uses the SAME bounded importer, not a
replacement for the chooser. PNG extensions are hints only; actual bytes/64×64 IHDR
and full decode are validated. Unix sources reject symbolic and hard links and use
O_NOFOLLOW/O_NONBLOCK plus regular-file/inode verification. Original PNG bytes/alpha
are installed unchanged with existing destination conflict/regular-file guards.

**Config icon DnD is deferred on ALL transports in the explicitly approved narrow
repair cycle.** The unshipped geometry callback/router/hover/pending-confirmation
branch was removed, not replaced by stale geometry mirrors or weaker bounds tests.
The UI truthfully says icon drag & drop is unavailable and offers chooser/path
recovery; dropping anywhere in Config does not import. Pinned winit0.30.13 also
lacks Wayland file-drop delivery, requiring a separately approved future unit.
The ONE `native_events` filter preserves Files upload batching and physical
shortcuts. Native close/occlusion abandons a pending icon chooser, not admitted IO.
Chooser completion rechecks the visible, ready nonproxy Config route and every
modal/save guard. After runtime reservation the worker checks the live UI again
on its owning thread BEFORE reading/writing the root, then checks ticket, active
generation, root/epoch, visibility and quitting before atomic publication. No UI
mutex spans filesystem/decode work. Already admitted IO owns its reservation
until completion; no promise of cancellation after atomic publication begins.

IDs: `ConfigTab::{save,reload,raw,pick-icon,motd,body}` (raw-mode action retired; compatibility property retained),
`QuickPropertyRow::{label,toggle,value}`. The 20 keys map to the old human-friendly
`@tr` labels (Server port, Max players, Online mode (auth), Whitelist, etc.).
Boolean rows have one human label inside the shared Config pill switch, not a duplicate raw key
beside it. Quick input/checkbox accessible labels are `<localized label> · <key>`;
callbacks still receive the unchanged key. Non-boolean visible label text has
its own row-qualified ID. Color
buttons have their literal `&code` accessible labels.
`ConfigSwitch.checked` is a controlled input; `toggled(bool desired)` never
assigns to it. Launch/Settings synchronous edits still write to their global
draft and emit the existing edit callback; async autostart and Velocity/Config
writes remain callback-owned. Wizard and Import EULA write to their existing
drafts. Mods uses the compact unlabeled variant with exact accessible context.
Selection checkboxes and transient Console/Logs toolbar commands are not settings.

### VelocityModel (`ui/velocity-model.slint`)

All properties `in-out`; strings initially `""`, bool false, lists empty, except
`forwarding-mode` initially `"modern"`. `secret` exists **only in this global**,
never as a root getter/probe; the password input exposes an empty accessible
value and no value-bearing accessible label/description.

| Properties | Type |
|---|---|
| `server-id`, `error`, `bind`, `motd`, `show-max-players`, `forwarding-mode`, `secret` | string |
| `ready`, `loading`, `saving`, `dirty`, `online-mode`, `force-key-authentication`, `prevent-client-proxy-connections`, `has-secret`, `native-format`, `candidates-loading`, `add-dialog`, `discard-open` | bool |
| `servers`, `candidates` | `[VelocityBackend]`, `[VelocityCandidate]` |

`VelocityBackend {key:string,address:string,enabled:bool}` uses immutable key
targets, not delayed row indices. `VelocityCandidate {id:string,name:string,
address:string}` lists fresh non-proxy metadata, parsed properties ports or 25565.
Ordering is deterministic. Reserved `try`, duplicate keys, invalid addresses,
numeric overflow and dangling try/forced-host references are rejected.

| Callback | Signature |
|---|---|
| `open`, `close`, `edit` | `(string)`, `()`, `(string field,string value)` |
| `save`, `reload`, `generate-secret` | `()` |
| `open-add`, `close-add`, `add` | `()`, `()`, `(string candidate-id)` |
| `address`, `enable`, `remove` | `(string key,string address)`, `(string key,bool)`, `(string key)` |
| `confirm-discard`, `cancel-discard` | `()` |
| `request-navigation` | `(string kind,string target) -> bool` (internal) |

Edit fields: `bind|motd|show-max-players|online-mode|force-key-authentication|
prevent-client-proxy-connections|forwarding-mode|secret`; bool values use
`"true"|"false"`. Forwarding modes `none|legacy|bungeeguard|modern`; bind/address
accept host:port or bracketed IPv6. Missing modern secret has an explicit hint.
An unloaded model's initial `"modern"` is not a native runtime default. Once
ready, native documents omitting forwarding mode use Velocity's `"none"`;
legacy/manager-creation defaults remain separate and use `"modern"`.

Native hyphenated root keys, `[servers] name="host:port"`, ordered `try` arrays,
`[forced-hosts]` arrays and `forwarding-secret-file` are read/written as native.
Manager-legacy underscore fields, `[servers.name] {address,enabled}`,
`forced_hosts` single values and inline `forwarding-secret` stay legacy. No
automatic migration; mixed schemas are rejected. Unknown sections/fields,
config-version, advanced/query, backend extensions and references survive a
semantic TOML value-tree patch. TOML comments/formatting are not preserved.
Existing documents patch only fields whose values changed from their snapshot;
unchanged absent keys (including mode/security flags, servers and try) remain
absent. An unrelated MOTD Save cannot activate modern forwarding, add default
flags or create/populate a secret file. Backend patches also preserve omitted
`enabled` when only its address changed. Explicitly enabling modern requires a
nonempty, explicitly supplied/generated secret; clearing an existing modern
secret is rejected. An already-modern document with a missing secret remains
readable and allows unrelated edits with its warning, without automatic repair
or rotation. New-manager creation still explicitly writes its intended legacy
defaults and generated secret, rather than using sparse-existing-file policy.
Unicode/quoted keys serialize safely. Legacy enabled toggles work; **native
toggle is disabled with an explanation**, because native Velocity has no such
flag. Referenced backends cannot be removed/disabled; no backend properties are
automatically rewritten. Structured editor only, no raw TOML editor is promised.

Generate changes the **draft only**; explicit Save persists rotation. Reads and
Default no longer generate secrets. New-server creation explicitly generates
its original secret, preserving the existing create API. Native secret path is
confined relative to the server, rejecting traversal/absolute paths/symlink
ancestors/leaves, hard links and special files; 4096-byte bound, 0600 on create.
Save rechecks both baselines, stages both files before publication and rolls
back the secret if TOML publication fails. Legacy inline style creates no
secret file. TOML parser errors redact source context; no Debug implementation
for secret-bearing config/documents. All filesystem work stays off the UI.
Atomic replacement is not advertised as a sandbox against adversarial external
ancestor rename races (same limitation as Files).

IDs: `VelocityTab::{save,reload,add,bind,motd,max-players,online-mode,key-auth,
prevent,mode,secret,generate}`, `VelocityBackendRow::{name,address,enabled,remove}`,
`VelocityAddDialog::{close,candidate}`; scrolling reaches lower controls.
Backend Remove labels contain full key, while visible action text is concise.

### Root getters / permanent probes (exact 34)

Each entry below has the **same** AppWindow property name and
`AppWindow::probe-<name>` element ID. Rust getter is `get_<snake_case>()`.
Initial values: strings `""`, bool `false`, ints `0`; probes stringify booleans
as `"true"|"false"` and integers as decimal. No secret-length/value mirror exists.

| Prefix | string properties | bool properties | int properties |
|---|---|---|---|
| `players-` | `server,error` | `ready,loading,refreshing,busy,syncing` | `online-count,whitelist-count,ops-count,banned-count,banned-ip-count,cache-count` |
| `config-` | `server,error` | `ready,loading,saving,picking,dirty,discard-open,has-icon` | — |
| `velocity-` | `server,error` | `ready,loading,saving,dirty,discard-open,has-secret,native-format,add-dialog` | `server-count,candidate-count` |

13 Players + 9 Config + 12 Velocity = 34. These are projections, not a second
state store. The single production headless chain now calls
`details_view::tests::checks()` after Mods and marks successful completion;
`tests/stage5d_ui.rs` independently checks presentation in both languages/sizes.
Its tab assertions measure the actual 13px label width against button inner
width and check non-overlap within/between both tab rows, not merely window
bounds; they include Mods and Plugins labels and translated quick-row targets.
Native GUI/MCP/portal/live HTTPS coverage is recorded separately in
`docs/stage5d-gui-check.md`, not inferred from these tests.
## 16. Wizard, Import and artifact Export (stage 5e)

Production state is in `provision_view.rs`; UI-agnostic transactions are in
`services/provision.rs`, pack parsing/materialization in `importer/pack.rs`,
artifact export in `server/export.rs`. All three globals are exported through
AppWindow/include_modules. Kebab-case names map to snake_case Rust accessors.
No `@testable`: pinned Slint 1.18.1 still uses root getters + TestProbe.

### WizardModel (`ui/provision-models.slint`)

All properties are `in-out`. Initially strings `""`, booleans false, ints 0,
lists empty, **except `core="paper"`, `java-major="21"`**.

| Properties | Type / meaning |
|---|---|
| `ready` | bool; captured Settings defaults have arrived |
| `name`, `core`, `mc-version`, `loader-version` | string drafts |
| `java-major`, `min-ram`, `max-ram` | string numeric drafts; no Slint int overflow |
| `java-touched`, `include-snapshots`, `accept-eula` | bool |
| `custom-version-open`, `custom-loader-open`, `manual-java-open` | bool UI disclosures only; initially false, reset on open; core changes close version/loader disclosures, hiding alone preserves entered text |
| `javas`, `versions`, `loaders` | `[string]`; Java majors, exact version tokens |
| `loading-java`, `loading-versions`, `loading-loaders` | bool |
| `busy`, `cancelling`, `indeterminate` | bool job state |
| `error`, `stage`, `job-id`, `result-id` | string inline error, stage, immutable operation identity, published ID |
| `percent` | int, clamped 0–100; unknown length is indeterminate, not a false 100% |

| Callback | Signature |
|---|---|
| `open`, `back` | `(string default-core)`, `()` |
| `core-edited`, `version-edited`, `loader-edited`, `java-edited` | `(string)` |
| `snapshots-edited` | `(bool)` |
| `load-versions`, `load-loaders`, `submit`, `cancel-job` | `()` |

Exactly ten cores: `velocity,paper,purpur,spigot,bukkit,vanilla,fabric,quilt,
forge,neoforge`. New Server and the empty-state action open Paper; New Proxy
opens Velocity. Velocity's input label is its own version, not Minecraft.
Only Vanilla/Fabric/Quilt expose snapshot catalog filtering; only the four
loaders expose loader controls. **Custom version input is always available via
the disclosure**, even after a catalog failure; custom loader input has the same
opt-in disclosure (`WizardScreen::custom-loader-toggle`, hidden `loader`).
Wizard entry/core/version scheduling follows the policy above. Import opening
does no HTTP. `suspend-catalogs()` cancels only read-only catalog work; Desktop
successful hide also invokes it via the existing suspend-import-picker handler.
`Nav.wizard-suspended()` is synchronous on leaving Wizard, preventing ABA revival.
Versions use the native single source of truth plus `newest_first`; Forge
puts an available recommended build first, otherwise latest. Compatible core
families keep MC choice; incompatible core changes clear it. Loader requests
include `(core,mc)` and independent monotonic request revisions. Late catalog
responses never replace a custom edit, including an intentionally cleared
input. Selection and loading flags cannot be restored by an obsolete request.

Java discovery runs off the UI thread; explicit major edits set `java-touched`
and survive late discovery/core/version changes. Recommendations are Java
8/17/21 for their MC generations, Java25 for MC26+, and Java21 for Velocity;
manual majors 8–99 (including 25) are accepted. No detected Java is a visible
hint, not a hidden forced choice or automatic installation. Native installers
resolve a matching local Java and fail before publication if unavailable.

RAM defaults come from Settings on each new form. Name is trimmed, nonempty,
≤128 Unicode characters/512 bytes, without controls. Core is allowlisted;
MC/loader tokens are bounded ASCII alphanumeric plus `._+-`, never shell text.
Loader is required for loader cores; RAM min128/max256, ≤1048576 MB and max≥min.
**EULA is initially false**, editable, and required even for the retained proxy
creation policy. This intentionally requires fresh explicit consent rather
than inheriting the old true default. Form errors retain all drafts.

#### Creation screen layout (UI-only redesign)

At 1280×820 and the supported 940×620 minimum, one native ScrollView contains
the header and a **640px maximum-width, content-height card** (20px padding,
12px group spacing, 8px card /6px control radii). The card is not stretched to
window height. Name → version choice and underlined custom disclosure → core
and core-specific help → conditional loader → actual detected Java chips and
manual disclosure → two RAM columns → EULA switch → full-card-width Create.
Only RAM is two-column. Controls/switches are34px, disclosures24px, icon16px;
Back and explicit catalog refresh are34px icon buttons, not wide competing actions.
Create composes the existing Lucide server+plus assets, never a shield. Primary
ink is selected against its actual fill using IconColors, not Theme.surface0.

`mc-version` remains the sole authoritative version draft. Dropdown selection and
custom edits invoke the same `version-edited`; closing/reopening a disclosure
does not modify it or call the catalog. The choice displays this draft even when
the catalog is empty or it is a custom token. Java chips are only `javas`, not
hard-coded installed versions; they wrap at72px/6px gaps and invoke `java-edited`
so touched/recommendation semantics remain unchanged. Current major is also
displayed above the chips even when not detected; Other Java exposes the same
8–99 string draft. No-Java shows the manual field unconditionally and explains
the local-installation requirement. UI disclosure flags are not creation data.

Version, loader and Java manual fields use a Wizard-local controlled projection:
an independent read-only `model-text` follows the authoritative draft, while
native/a11y edits change only local editable text and emit the existing intent
callback once. In particular, the version callback still observes the OLD global
version before clearing loader state and invalidating its requests. A queued
`changed model-text` reconciles a different value after catalog/chip/controller
updates without recreating the input; an equal acknowledgement does not write
native text or disturb caret/selection. Programmatic reconciliation emits no
edit intent. Name/RAM keep their existing two-way draft links. No public model,
callback, persisted data, catalog policy or controller lifecycle is changed.

Empty/loading catalogs have localized hints and never replace or disable custom
inputs. Java discovery/absence, recommendation and manual override are explained
in-place. Errors retain their complete accessible text in an independently
scrollable viewport up to120px high (not elided); the outer scroll reaches the
card's consent/actions. Create is still enabled by `ready && !busy`, **not** by EULA or draft
validation. Busy locks edits/Back/Create; Cancel remains enabled until cancelling.
These rules include Velocity and its retained explicit EULA requirement.

Wizard-local buttons have pointer/keyboard focus, Enter/Space and accessibility
default actions. Local themed combos support Tab focus, Home/End and Up/Down
selection, Enter/Space to open the pointer popup and Escape to close it; selection
only emits the existing edit callback. After an external/custom value or model
change, keyboard catalog traversal starts at its first entry (Home explicitly
selects first; End selects last). Pointer selection sets the traversal position.
Native popup focus/keyboard traversal still needs the GUI checkpoint; the
presentation test is not native/visual proof. Wizard-local line edits preserve
the shared themed edit properties/actions, text/placeholder colors, 10px
horizontal padding, 14px font and standard keyboard editing. Their focused
TextInput spans the full 34px frame height with vertically centered text: Slint
1.18.1 reveals the focused item's bounds, not its decorative parent's bounds.
This avoids the previous 6px bottom-border clipping caused by an inner input
inset 6px vertically. The accepted local Wizard fix remains intact; the same
full-height focus rule is now applied to shared controls in the UI-only pass §19.
The regression traverses actual Tab/Shift+Tab to Java and both RAM inputs,
checks the whole outer frame inside the body and verifies typing in the intended
field, then reveals the full consent/action frames inside the scroll surface.
There is intentionally no stationary window footer. It runs both sizes in RU/EN and dark/light;
the native F1 follow-up is a separate visual gate, not inferred from this test.
The consent switch reuses ConfigSwitch without changing Config geometry or any
global checkbox. It retains checkbox accessibility and Enter/Space semantics.
Version, loader and Java disclosures expose expandable/expanded state and full-frame native focus.

### ImportModel

Same initial-value rule; exception **`java-major="21"`**.

| Properties | Type |
|---|---|
| `ready`, `picking`, `inspecting`, `accept-eula`, `busy`, `cancelling`, `indeterminate` | bool |
| `path`, `name`, `java-major`, `min-ram`, `max-ram` | string drafts |
| `summary`, `error`, `stage`, `job-id`, `result-id` | string |
| `percent` | int 0–100 |
| `warnings` | `[string]`, bounded messages |

| Callback | Signature |
|---|---|
| `open`, `back`, `pick-file`, `inspect`, `submit`, `cancel-job` | `()` |
| `path-edited` | `(string)` |

Choose uses rfd (mrpack/zip filter); the **editable full path** also supports
offline MCP without a portal. The accessible path is full; the visual input
scrolls its bounded line. Pinned Wayland/winit native file DnD remains
unsupported: there is no pretend drop target. Empty name uses index/manifest
name, then archive basename. Java choices retain old import 21/17/8; Settings
RAM defaults and a real editable, initially unchecked EULA checkbox apply.
Inspect only reads local bytes and returns type/core/MC/loader/eligible file
count/warnings; it never resolves Java, downloads, installs or creates a server.
Path revision, picker/inspector generation and directory epoch reject late
completions, including A→B→A. Inspect never overwrites a typed server name.
Inspection now has a **single admitted blocking reader plus one latest pending
request**, not one reader per obsolete path/edit. Path edits, Back and opening
another/new form cancel the supplied token and discard the pending request.
`pack::prepare_cancellable(path, settings, &AtomicBool)` is used by both the
controller and import jobs; the existing `prepare` convenience API is retained.
Snapshot/manifest copies and CRC streams check cancellation every ≤64KiB, and
inventory/planning loops check between entries. Root/shutdown invalidation and
an async-driver Drop guard cancel the reader rather than aborting it while it
owns a snapshot. A newer Inspect coalesces behind the actual reader's lifetime.

#### Pack compatibility and security

* Detect contents, not extension. Standard MR `formatVersion=1`, Minecraft game,
  dependencies and standard overrides/server-overrides are supported. Client
  overrides are ignored; server overrides have the sole defined higher-priority
  replacement policy. Old custom override maps and root/`minecraft/` embedded
  exports remain readable. Prefix trimming is exact and occurs after validation.
* Preserve exact snapshot/pre/alpha versions; strip only an exact Forge MC
  prefix. Ambiguous/unknown required dependencies, ranges and wildcard loader
  values (including old `*`) produce an explicit exact-version error rather
  than silently choosing the wrong release or doing Internet I/O on Inspect.
* MR required files need valid SHA1 and/or SHA512; validate **both when present**,
  declared size, embedded bytes too. Missing embedded copy plus no URL fails;
  optional missing/corrupt/unavailable files warn, server-unsupported files skip
  without fetching or embedding. Warnings ≤64, each ≤300 characters. Eligible
  inspector count is planned server files, not a claim all were installed.
  Namespace `mcsm.artifacts` integrity is reconciled against **every final
  target**, regardless of override, root/legacy embedded or remote-index source.
  Conflicting size/shared-checksum declarations fail early; compatible checksum
  sets merge (hex case-insensitive), and both SHA1/SHA512 are verified against
  the actual bytes. Canonical target aliases/case collisions in the extension
  are rejected. An extension's required artifact cannot be weakened by an
  optional index record; missing final targets fail. Explicit source priority
  is resolved first, preserving server-overrides precedence over superseded
  sources; namespace checks still constrain the final selected source.
* CF reads nested `minecraft.modLoaders[{id,primary}]` and old top-level strings;
  missing `required` means **true**. Ambiguous primary/unknown loaders fail, not
  Vanilla fallback. Authenticated exact `/v1/mods/{project}/files/{file}` metadata
  must return the requested file ID. Filename comes from validated metadata,
  never URL splitting; SHA1/size checked when supplied. Missing key with required
  files fails **before core resolution/download**. Optional missing key/restricted
  files warn; null/403 downloads are never bypassed. Key is only an HTTP header;
  authenticated requests never redirect, errors contain no key/body/secret URL.
* Source must be regular (no symlink/hard link). Snapshot once into an owned,
  bounded temporary; both inspection and installation use checked immutable
  bytes. Shared 5a `safe_archive` ZIP64 preflight is used before every decoder;
  `distinct_archive` additionally inspects actual central records, because zip2
  otherwise silently deduplicates exact names. No attacker-selected metadata
  allocation, even ZIP64 extensible sectors/backtracking. Inspect streams every
  entry through CRC and actual expanded-byte limits.
* Limits: archive4GiB, per file1GiB, actual expanded/staged8GiB, 20000 entries,
  central metadata16MiB, names1024 bytes, manifest2MiB, network catalog/CF JSON8MiB.
  Stored/Deflated only. Reject links/special modes, SFX, traversal, absolute paths,
  drive/backslash/NUL/control paths, duplicates/case aliases and file ancestors.
  All outputs are new regular files; nested ZIPs are copied, not recursively run
  or expanded. Unsupported hard-link encodings are never materialized as links.
  **The 20000 count also caps distinct generated output plans**, not only ZIP
  or index records: nested legacy mappings cannot multiply the limit. Check
  before each new target insertion, count priority replacement as the same
  slot, and reserve CF remote-record slots against the combined override/remote
  budget before metadata I/O. CF materialization uses the same bounded target
  map. Ancestor/prefix BTreeMap lookups and bounded source-prefix ranges replace
  quadratic whole-key scans; no unbounded plan vector is constructed first.
* Manager `server.json`, EULA/runtime/launcher scripts, launcher properties,
  libraries and hidden runtime roots cannot come from a pack. Only trusted native
  core resolution provides installers; no pack installer/script is executed.
  Preserve provided `server.properties`; write defaults only if absent.
* New pack downloads require credential-free HTTPS, bounded cancellable streaming,
  byte budgets, complete nonempty content and synced staging. Test loopback is an
  explicit injected seam, never global environment/backend mode. Catalog bodies
  and SHA hashing are streaming/bounded too. No `Response::bytes`/whole-JAR hashes.

### Shared creation/import job lifecycle

UI Context carries one UUID, cancellation flag, expected directory epoch and a
scoped sink. Native stage/progress updates are correlated only to that UUID and
`job:<uuid>:` keys, including an explicit installer-stage adapter; unrelated
server events and obsolete job deliveries cannot change the form. Duplicate
stage events and download progress are coalesced/throttled. Ready/input edits
remain independent from long-lived workers; no I/O occurs on the Slint thread.

Admission uses existing configuration→operations lock order and blocks root
changes via `has_operations`. Captured Settings/root/epoch are checked on
admission and immediately before commit; no network/installer holds global
locks. Detached worker ownership survives an aborted caller and awaited
blocking extraction/installer work. Hidden owned `.new-job-*` staging is never
listed as a server. Runtime JAR/argfile and libraries are validated before
EULA/config/meta. Native Velocity explicitly generates its creation defaults
and one secret; no auto-start. New metadata defaults match old Launch defaults.
Linux publishes with `renameat2(RENAME_NOREPLACE)`, collision suffixes atomic
under concurrent creates; portable fallback claims an owned destination and
publishes metadata last. No existing path is deleted/overwritten. `exports` is
reserved for artifacts (new servers with that name use `exports-server`).

Cancel is cooperative during local streaming/download, before/after I/O and
commit. **An active Java installer is awaited**, with cancelling state and
navigation/root changes blocked; its 900s timeout explicitly kills and reaps
the child before cleanup. No unsafe `abort` while a worker writes; a cancel
after atomic publication returns completed, never deletes the new server.
Back stays blocked until work settles. Success scans genuine metadata, puts
the new row in ServersModel, **then** invokes the normal open-server callback
(Console tab). Up to three success warnings are toasted; complete bounded
warnings and original source path remain in existing ServerMeta fields.

### ExportModel / Config artifact export

All initial strings `""`, bool false, ints0, lists empty; properties `in-out`.

| Properties | Type |
|---|---|
| `server-id`, `error`, `stage`, `job-id`, `result-path`, `result-name` | string |
| `busy`, `cancelling`, `indeterminate` | bool |
| `percent`, `files` | int |
| `warnings` | `[string]` |
| Callbacks `open`, `export` | `(string server-id)` |
| Callbacks `cancel-job`, `clear-result` | `()` |

Config opens its inline export state, Export runs explicitly, Clear result only
clears presentation. Result full path/name/count and warnings stay visible;
no auto opener/upload/file manager. Export does not discard Config's unsaved
draft (it does not export configuration). Proxy export is not exposed/supported.
Running export retains old allowed behavior with an explicit snapshot warning.
Reservation excludes app mutations/delete/root changes and lives inside the
blocking worker; external file changes cause conflict. Artifacts are read once,
hashed from exactly the bytes written to ZIP, with inode/size/mtime/ctime checks.
No source writes, even when mods/plugins is absent. Symlinks, hardlinks and
nonregular artifacts fail. Only top-level `.jar`, `.jar.disabled`, `.zip`,
`.jar.disabled.zip`, `.zip.disabled` are included; disabled names/folder stay
unchanged. Worlds/config/logs/player data/metadata/secrets/libraries are excluded.
Export enumeration checks cancellation for **every directory entry**, including
irrelevant files. The 20000-artifact bound is enforced before stat/path retention
of the first excess eligible entry; later entries are not visited. Only the
already-bounded vector is sorted. Small-limit tests call this same production
collector over real directory entries and prove the early-stop boundary.

Owned temporary ZIP in real non-server `servers_dir/exports`, finish + sync,
then `persist_noclobber`, unique `name (2).mrpack` suffixes. Fail/cancel never
leave a published partial or replace earlier exports. New output is a standard
MR index (`formatVersion/game/versionId/name/dependencies`, `files=[]`) plus
embedded **server-overrides/**. Namespaced optional `mcsm:{core,artifacts:[{path,
hashes:{sha1,sha512},fileSize,env}]}` records own integrity/native core identity;
import uses only the validated allowlisted core, never executable/runtime paths.
This avoids invalid empty download URLs for standard index files. External
clients can apply overrides and ignore the optional extension; their generic
MR server support may still choose Vanilla for Paper-like cores. Our roundtrip
preserves Paper/Purpur/Spigot/Bukkit; legacy exports without core extension retain
the old Vanilla fallback when no loader dependency exists (known old limitation).

### Root getters / permanent probes — exact 47

Every name below is both an AppWindow out property and
`AppWindow::probe-<name>` ID; getter `get_<snake_case>()`. Projection only, no
second state store. Initial values mirror globals (thus wizard-core `paper`,
wizard-java `21`, other strings empty); booleans stringify true/false, ints decimal.

| Prefix | strings | booleans | ints |
|---|---|---|---|
| `wizard-` | `core,version,java,error,stage,job,result` | `ready,java-touched,eula,snapshots,busy,cancelling,indeterminate,loading-versions,loading-loaders,loading-java` | `percent,version-count,loader-count,java-count` |
| `import-` | `path,summary,error,stage,job,result` | `ready,eula,picking,inspecting,busy,cancelling,indeterminate` | `percent,warning-count` |
| `export-` | `server,error,stage,job,result-path,result-name` | `busy,cancelling,indeterminate` | `percent,files` |

21 + 15 + 11 = 47. No API key or secret mirror added.

Stable IDs: `ServersScreen::{new-server,new-proxy,import,empty-new-server}`;
`WizardScreen::{back,body,name,core,version,load-versions,version-choice,snapshots,
loader,loader-choice,load-loaders,java,java-choice,min-ram,max-ram,eula,submit,
cancel,error,progress}` (conditional elements exist only when applicable);
`ImportScreen::{back,body,path,choose,inspect,summary,name,java,min-ram,max-ram,
eula,submit,cancel,error,progress}`; `ExportPanel::{export,clear,cancel,result}`.
Additional UI-only IDs: `WizardScreen::{title,footer,error-body,catalog-hint,
loader-hint,java-hint,card,header,custom-toggle,java-toggle,java-choices}`;
`java-choice` is now a repeated chip (not a combo), `version`/`java` are conditional
manual fields. No root getter or permanent probe is changed/added.
The scrollable form body keeps Back/EULA/submit/progress reachable at both
940×620 and 1280×820. The public stage5e_ui integration checks RU/EN text fit,
all ten core presentations, full paths, editable consent and disabled Back.
`wizard_redesign_ui` adds RU/EN × dark/custom-light × both sizes × all ten cores,
28–40px control geometry, useful input widths, pairwise non-overlap, individual
row scroll reachability, bounded content card and in-card actions, complete scrollable long errors,
empty/loading/no-Java states and representative keyboard/accessibility callbacks.
Fixtures count catalog callbacks and never connect production I/O. Existing
stage5e checks remain unchanged.
Real production callbacks join the single existing headless chain after 5d,
including actual FS/ZIP/hash/transaction/list-before-routing/cancel guards;
only external catalog/discovery/chooser/core I/O are injected. Native GUI/portal,
network and real Java coverage must be recorded separately; see
`docs/stage5e-gui-check.md`. No GUI or native Minecraft installer was run by
the implementation agent.
## 17. Desktop lifecycle, tray and notifications (stage 6)

### Linux authority Show (unreleased, source-only follow-up)

Linux production bootstrap now owns the local UID/netns abstract endpoint before
loading settings or creating CoreState. A repeated no-argument launch sends
authenticated protocol-3 `show`, never creates another manager, and requires
`shown` acknowledgement. Startup/quit/incompatible/unreachable owners fail closed;
scope and old-build/namespace/crash limitations are in [CLI](cli.md).

`Desktop::ipc_show_handler` transports only the existing controller ID and a
one-shot acknowledgement through `slint::invoke_from_event_loop`. The UI thread
looks up that exact controller, rejects core/desktop quitting and canceled
waiters, and calls the same `Controller::show` as tray Show. Ack follows Show,
unminimize and visibility publication; compositor focus remains best effort.
No route/draft/reset or new Slint callback/property is added. Readiness is a
queued UI-turn marker after successful initial window.show, not socket readiness.
The listener ownership survives server/job shutdown; it is not a global server
lock and does not change CLI Restart's fail-closed status or non-Linux startup.

Existing `desktop-window-visible`, `desktop-quitting`, `desktop-tray-ready`
root mirrors/TestProbes and `CoreState.ui_visible` remain the observation points;
no `@testable` is introduced. The existing headless desktop chain adds Show/quit
adapter checks with fake tray, bounded FIFO event-loop delivery and actual
acknowledgement waits; canceled Show is observed hidden before the next Show.
Build/tests/native GUI verification for this
follow-up are **NOT RUN** locally after OOM; no visual PASS is asserted.

`DesktopModel` is re-exported from `desktop-model.slint` through AppWindow.
Its `in-out` properties are **controller-owned presentation outputs**, not
editable Settings drafts. Changing a presentation property cannot acknowledge
a tray or bypass the controller's close/quit decision. No existing names from
§§1–16 change; the stage-6 planned stub is replaced by this section.

### Properties / root mirrors / permanent TestProbes — exact 10 pairs

Every property below has an AppWindow `out` mirror named `desktop-<property>`,
Rust getter `get_desktop_<snake_case>()`, and permanent
`AppWindow::probe-desktop-<property>` whose accessible-label is the stringified
value. These use the existing TestProbe convention, **not unsupported
`@testable` syntax** in Slint 1.18.1. No paths, server names, settings values,
API keys, forwarding secrets or native error strings are exported here.

| DesktopModel property | Type / declaration default | Runtime meaning |
|---|---|---|
| tray-enabled | bool / false | committed Settings.tray_enabled |
| tray-ready | bool / false | current generation's confirmed usable native registration |
| tray-status | string / "disabled" | disabled / starting / ready / unavailable |
| tray-error | string / "" | empty, native-tray-unavailable, window-show-failed |
| window-visible | bool / true | last successful explicit show/hide, not focus/minimized state |
| quitting | bool / false | one irreversible application quit request |
| shutdown-state | string / "idle" | idle / stopping-servers / waiting-for-jobs / complete |
| notifications-enabled | bool / false | committed master notification preference |
| notifications-pending | int / 0 | at most 33 queued + executing deliveries combined |
| notification-error | bool / false | best-effort delivery/queue failure; latest successful delivery clears it |

Five zero-argument callbacks: `request-close()`, `show()`, `quit()`,
`preferences-changed()`, `test-notification()`. `preferences-changed` is the
production Settings-save integration hook, **only after persistence succeeds**;
the controller also reconciles the committed snapshot every 100ms. Language
and theme previews/discard do not start/stop/relabel a tray or change the
notification policy. The snapshot is independent of the async Settings lock:
there is no `try_lock().unwrap_or(true)` close-to-tray fallback.

Internal adapter `presentation-visibility-changed(bool)` (Rust
`on_presentation_visibility_changed` / `invoke_presentation_visibility_changed`)
is emitted **only on a changed, successfully shown/hidden native window**, after
`CoreState.ui_visible` and `window-visible` agree. It does not admit service work
or acknowledge tray readiness. Repeated Show is not a new transition; failed
show/hide does not evict or resume presentation state. Focus loss, minimization
and compositor occlusion do not opt into this policy.

### Hidden-window presentation resource policy

This is a deliberately partial, reconstructable-UI-only optimization:

- The 4s card refresh timer still wakes, but admits no inventory scan/status
  assembly/icon IO while explicitly hidden. Hide clears the bounded decoded-card
  icon cache **and** images held by existing rows; metadata, physical origins,
  names and status rows remain. A visible/hidden generation retires old refresh
  assembly and queued publication even on immediate hide/show. Icon collection
  checks cancellation between files/before decode and under the cache-install
  lock, so late work cannot refill an evicted cache. An already executing bounded
  decode/read is not forcibly interrupted; its result is dropped.
- Passive Files thumbnails cancel pending/queued worker generations, clear
  their LRU and row images, and reject hidden viewport requests. Restore requests
  the retained range with the worker's fresh serial and current Files snapshot.
  Entries, selection, clipboard, paths, editor drafts, and the explicit full-image
  viewer are NOT discarded. A retained Files session on another tab refills on
  its normal same-ID reopen. Installed-file transactions are not cancelled.
- Ordered console events and bounded `ConsoleState` continue to collect live
  lines, sequence identities, EOF/stopped markers and pending tail results.
  Hidden `flush` skips row cloning/search/filtering/Slint publication, leaving
  the dirty bit set. Restore flushes that retained state once. It does NOT reload
  a smaller process ring or clear history, command/query, selection identity,
  drafts or in-flight sends. This intentionally retains non-reconstructable data.
- Console/Logs `suspend-output()` (`on_suspend_output` / `invoke_suspend_output`)
  cancels only text-projection workers and retires their serials. Joined text,
  pages, tones, offsets and frozen-source duplicates are released only when
  following=true, selection-held=false and pinned-page<0. A manual viewport or
  native selection may contain historical text no longer in the bounded source:
  these pages are deliberately retained. Source models remain. Restore marks
  projection dirty for the existing coalesced presentation timer (≤350ms nominal
  interval, not a service-control delay). No new `@testable` state is added.
- Log-view reads are not admitted hidden. Existing reads complete off-thread,
  but cannot publish across visibility generations. On restore, the active Logs
  tab requests a fresh read even for a stopped server, coalesced behind any old
  in-flight read. Existing file-rotation/checkpoint reset semantics still apply.
  Disk logs, pipe readers and persistence are untouched. Nonactive Logs retains
  its last source until selected/refreshed normally.
- Metrics/player presentation patches and ConsoleStats formatting are skipped
  hidden; service caches/events are retained and cards are refreshed on restore.
  Every successful restore explicitly refreshes ConsoleStats synchronously,
  before the asynchronous card refresh: hidden Exit/stopped transitions must
  immediately change known readings to unknown/zero, without waiting for a
  sampler, another event, or the next inventory publication. This does not
  resume formatting while hidden or clear console/editor/user draft state.
  After a fenced card inventory is accepted and its rows/header installed, an
  explicit post-publication ConsoleStats refresh projects the updated running
  player count (including known→unknown). It runs only with both native and core
  visibility, the Server route and a nonempty matching Nav/ServerView selection.
  This explicit hook is skipped for rejected inventories and hidden/other-route
  publication, without adding background formatting.
  Header field synchronization is separate on this path to avoid a duplicate
  indirect refresh; other event paths retain their existing header/stats hook.
  Existing process metrics sampling behavior is unchanged (it can still wait
  out its pre-existing hidden sleep); a fresh UI generation is not a promise of
  an immediate new CPU/RAM sample.

No scheduler, automatic/manual backup job, watchdog, process, CLI request,
notification delivery, mutation, service reservation or shutdown path is
suspended by this adapter. Existing hide-time catalog/picker/confirmation
invalidation remains separate. Tray-unavailable/disabled/reconfigured recovery
uses the same successful Show path, rebuilding UI; failure to Show keeps its
previous hidden state and the existing registration/retry behavior.

Not all UI memory is disposable: renderer/font/internal GPU caches, explicit
image viewer, draft models, historical selections, console data and other screen
caches are retained. No allocator/RSS return, numeric CPU/RAM saving or native
visual PASS is asserted from source changes.

Synthetic regressions added to the existing headless test chain cover real
desktop transition idempotence/tray-loss recovery, blocked thumbnail/card work
across hide/show, eviction of row images, fresh icon reconstruction, hidden
console ingestion without row publication, and blocked old Logs replies followed
by a fresh read. A synthetic stopped/Exit restore regression seeds known stats,
consumes each event hidden, then checks unknown/zero values immediately on Show
without yielding to inventory/timers, while retaining console/editor state.
Synthetic publication checks cover running counts, known→unknown, current
selection, both inventory fences, hidden/native visibility and other-route guards.
Pure tests cover visible-generation ABA and cancelled icon cache
installation/page-disposal policy. **NOT RUN for this change**: build, clippy,
Cargo tests, GUI and before/after measurements (explicit OOM safety restriction).
Native checkpoint, when authorized: Servers + Console/Logs + Files, 1280×820 and
940×620; running/stopped, manual selection, unsent/unsaved drafts, repeated rapid
hide/show, host loss/recovery, and pending reads. Measure the same built binary
with owned synthetic fixtures before/hidden/after restoration (idle and log burst),
report elapsed settling interval, CPU/RSS and renderer/platform; never use
source counts or a saved PNG as measured resource savings.

### Actual lifecycle routes / readiness

OS `WindowEvent::CloseRequested` and `request-close` enter the same controller.
The OS callback returns `KeepWindowShown` because that controller explicitly
hides or starts asynchronous shutdown. Hide occurs **only** when the committed
tray preference and current confirmed readiness are both true and not quitting.
Hide preserves controllers, Console/Files/Config/Velocity drafts and running
servers; `ui_visible` changes only after successful show/hide. Existing metrics
polling uses 1s visible / 15s hidden cadence. `run_event_loop_until_quit` keeps
the last hidden window's event loop alive. Only completed shutdown calls
`quit_event_loop`, not window hiding.

SNI Activate, SecondaryActivate, menu Open, `show`, and Win/mac left/middle
click forward to that same show path through Slint's event queue. All window
show/hide/unminimize/activation and native Win/mac icon lifetime operations
are UI-thread-only. Activation uses winit's best-effort `focus_window`; Wayland
compositor activation policy is respected, without coordinate/focus hacks.
Tray Quit and `quit` enter the same graceful path; late actions/readiness are
ignored while quitting or after a registration generation has been superseded.

Linux pins **ksni=0.2.2**. The owned service/handle is retained until cleanup;
`run()` errors are observed rather than discarded by ksni's `spawn()` helper.
Readiness is checked off the UI thread once per second using a real watcher
host, `RegisteredStatusNotifierItems`, and an exact unique per-registration
`Id` on a responding own item (64×64 network-order ARGB pixmap). Neither
thread spawn nor `watcher_online` alone acknowledges readiness. Owner changes
invalidate a health sample; `watcher_offine` immediately reports unavailable.
Loss/no host cannot hide a window; losing availability while hidden restores
it. Disabling/relabeling a hidden tray first successfully shows the window,
then invalidates and tears down the old registration. Old Ready/Activate/Quit
callbacks cannot affect a new generation.

One health supervisor + one ksni service thread per live registration; no task
per poll. Missing watchers can arrive later. Service failures have at most 8
attempts with 1/2/4/8/16/32s bounded backoff. Query RPCs use 500ms deadlines;
one health scan has a 2s RPC budget and at most 16 rotating own-PID-name
candidates. Watchers may return either the KDE well-known name/path or its
canonical `:1.N/StatusNotifierItem` owner/path. The adapter enumerates KDE names
in this process's PID namespace, resolves each candidate's current unique owner,
and verifies `GetConnectionUnixProcessID == own PID` **before any item payload
read**. Host membership must name that same service or unique owner at the
ksni object path. The exact per-generation token and Active status are read on
that owner, followed by an ownership recheck; stale owners or another live item
in the same PID with a different token cannot acknowledge readiness. Verified
services are cached; bounded candidates rotate after misses, so foreign watcher
entries do not consume candidate slots or trigger foreign item property reads.
`Handle::shutdown` is
nonblocking on the UI thread; service joins happen on the supervisor thread.
Unavailable tray operation leaves a normally reachable, visible application.

Windows/macOS use target-only **tray-icon=0.24.2**, no Tauri handle or second
winit loop. Creation is deferred until the running Slint loop's first timer
tick. Global native handlers are installed once and route through a replaceable
current icon/menu-ID registration; stale native IDs are rejected. The original
ARGB asset is converted to RGBA in memory. Native Win/mac runtime and
cross-compilation are **not verified by the Linux gate** (see checkpoint matrix).

### Graceful shutdown / ownership / process events

`CoreState::begin_quit` atomically transitions once, cancels registered owned
jobs and wakes scheduler/backup loops. Core and ProcessManager share the flag.
Start checks it under configuration admission and again after Java discovery;
shutdown drains that admission barrier before its process snapshot. A racing
accepted spawn is either rejected or included in the stop snapshot. Runtime
reservations, Settings Save, new provisioning/export work and commands reject
new admission after begin-quit. Watchdog rechecks before/after its 3s delay,
uses fresh committed Settings and rejects changed directory epochs/roots.
The crashed session/root/epoch is carried into private restart admission and
validated **under the same configuration mutex as manual Start**, then again
after Java discovery before spawn (including fresh metadata's watchdog flag).
A pre-lock session check alone is not sufficient: a queued manual Start/Stop
must invalidate the old watchdog even when it wins admission during that wait.
Boot auto-start, scheduler and auto-backup cannot launch new work after quit.

The core shutdown coordinator is idempotent, with one owned stopping/waiting coordinator;
concurrent callers await the same completion. StopAll marks **all observed
instance identities expected before sending any stop command**, sends stop to
all before waiting for the first child, then uses one shared 30s grace deadline.
Stdin writes have 2s deadlines; kill requests are followed by a 10s reaping wait.
Manual Stop has its own 30s grace budget. A child not confirmed reaped remains
tracked and prevents exit; there is no false-success timeout that orphans it.
Running-map serialization now covers metadata/session ownership only. Each
RunningServer retains Arc-owned child and stdin handles until actual reap.
Child locking spans only synchronous try_wait/start_kill, **never child.wait**;
20ms bounded polling releases it between checks, so Force Kill can overtake a
graceful30s Stop. Stdin locking is instance-local with a2s total write/acquisition
deadline. No running/configuration mutex is held across IO, exit wait or stopping
EventSink delivery. Start(B), status and commands(B) remain responsive during
Stop(A); A remains in the map, blocking duplicate Start, stopped-only reservation,
world work and directory switches. Delete still waits for Stop before reserved
removal; it never deletes a live instance. status(A) reflects the same session's
expected-stop marker as **stopping**, not running after a refresh.

Stop/Kill/input own bounded IO tasks; cancellation of their caller does not
drop a taken child/stdin or abandon an expected-stop rollback. The original
monitor can reap and retire an intentionally stopped child after cancellation.
Explicit Stop intent is sticky per instance. Console stop/end rollback owns
**only a newly inserted marker from that attempt**. Acquisition timeout, missing
stdin, stale admission and a failed duplicate never clear a previous successful
console intent. The instance stdin guard spans admission, write timeout AND
owned rollback, so a queued successful writer cannot race another writer's
cleanup. The total acquisition/admission/write budget remains2s, without global
map IO. Failed owned rollback also preserves a concurrent sticky Stop/Kill.
StopAll marks all session identities
first, sends requests independently (not under the map), and keeps its shared
grace deadline in an owned request/wait/escalation batch even if the caller is
cancelled. Retire verifies session **and child Arc identity**, detaches the
payload/clears its marker/removes membership atomically; only the winning
Stop/Kill/monitor publishes retirement. Old waiters cannot remove a replacement.
Independent pipe readers are kept:
final stdout/stderr tails, retained console scope and exactly one final EOF
remain covered by the previous production regressions.

Unix review fixtures bound delayed file waits to400×20ms and also stop waiting
when their owned server.json/root disappears. ReleaseFile Drop requests release,
not reap; tests explicitly reap exact owned children before propagating failed
observations. Root-removal/lost-release fault injection and no-release finite
expiry cover failure paths without enabling production kill_on_drop.

Manual Stop, Kill, Delete's stop, scheduler Stop, explicit console `stop`/`end`,
and shutdown emit one **Stop** for an actual instance, never for an absent
process; monitor and manual paths share instance deduplication. Unexpected
exit emits **Crash** and the existing exit event; intentional stop/shutdown
does not emit Crash or restart via watchdog. Restart intentionally produces
Stop then Start when both policies allow them. No Start is emitted on launch
failure. Stop/Start decisions are service-level, not UI-event heuristics.
Monitor, Stop and Kill detach the old lifecycle payload and decide/clear its
expected-termination marker while retiring the running instance under the
running mutex. The owned payload is submitted only **after all those locks
are released**, even if a stopped-status observer delays delivery and a new
Start reuses the id. Submission still reads the current committed language /
flags / root policy, so detached payloads neither disappear on replacement nor
produce a notification for an abandoned directory.

Quit cooperatively cancels provisioning/import/export/inspection/download work,
including native Launch version resolve/download and Mods/Worlds work. Owned
blocking transactions retain reservations until they actually finish; no
`spawn_blocking` abort or early staging cleanup is used. An already running
installer remains awaited with the existing **900s installer timeout**, followed
by kill+wait before cleanup. Jobs and operation reservations both have to drain
before the runtime/event loop can exit. A committed atomic publication may
finish a quit race, but its late completion cannot navigate/open another UI.
Slow accepted atomic FS transactions and an OS child that cannot be reaped may
extend shutdown: there is deliberately no unsafe global force-exit deadline.
The localized `AppWindow::{shutdown-overlay,shutdown-heading,shutdown-detail}`
shows stopping/waiting and suppresses new pointer actions while the loop stays
responsive. Job cancellation is already requested; no misleading force-exit or
cancel-cleanup button is offered.

### Notification ownership / settings / external delivery

`CoreState::with_notifications` supplies a UI-independent shared policy to
ProcessManager and backup services. Entry point injects the native dispatcher;
tests inject only OS delivery. `CoreState::new` is silent by default for
embedders/headless service usage. Every event reads the fresh committed policy,
checks current root identity, then applies `notify_desktop && notify_on_<event>`.
Manual and scheduled archive creation share `worlds::backup_notified`; one
notification per actually published archive, none for errors/no archive.
No retained Start/Crash call uses the launch-time Settings snapshot.

Delivery is best effort through **one serial worker**, 32 queue slots plus one
executing delivery. Full queue drops the incoming event without spawning a task
or blocking an operation/UI. Linux sends freedesktop `Notify` directly through
dbus with a **2s RPC deadline** (not display TTL); daemon/bus failure cannot fail
Start/Stop/Backup/shutdown. Non-Linux uses notify-rust on that same bounded
worker; its OS-specific RPC duration is not established by Linux testing.
Titles use committed en/ru, bodies strip controls, truncate to 256 Unicode
scalars before escaping `<`, `>`, `&`; no URLs/settings/errors/secrets are sent.
Queue overload can intentionally drop events; exactly-once here means one
service emission per instance/archive, not guaranteed daemon presentation.

Settings adds `SettingsScreen::{test-notification,test-notification-hint}`.
Button text is `Test notification` / `Проверка уведомлений`, with a saved-policy
hint. It uses `DesktopModel.test-notification`, the real production dispatcher,
and **committed master flag only**, deliberately independent of the four event
flags. Master off disables the button and also prevents direct callback delivery;
an unsaved checkbox cannot bypass this. Title explicitly says Test, body is
always the harmless `BrassMC`, not an invented lifecycle event.

Production headless checks extend the existing single backend chain after
provisioning, including actual OS close events, native-IO-only tray injection,
settings persistence, loss recovery, stale callbacks, preserved drafts, test
button delivery policy, real graceful quit and worker ownership. Separate real
shell children exercise Start/Stop/StopAll/Crash/watchdog and actual backup ZIPs.
Private `dbus-run-session` tests exercise the **real ksni/native notification
adapter** against fake watcher/host/daemon: delayed watcher, no host, readiness,
Activate/SecondaryActivate, discovered DBusMenu IDs, owner/host loss/recovery,
unregistration and a daemon that withholds replies (2s deadline). They never
alter the real panel. RU/EN presentation runs at 940×620 and 1280×820.
These are not a native niri/Noctalia screenshot or Windows/macOS runtime PASS;
the separate native recipe and coverage ledger are `docs/stage6-gui-check.md`.
## 18. Build, layout and delivery (stage 7)

Owner approval 2026-11-04: `src-tauri/` → **`app/`**, license
**GPL-3.0-only**, not or-later. Workspace member `app`; package/binary
`mc-server-manager`, library `mc_server_manager_lib`, app ID `dev.mcsm.manager`
are unchanged. The workspace Cargo version is authoritative (currently **2.1.0**);
Nix reads it and the Rust packaging helper injects it into generated configs.
Tag publication requires exact `v` + that stable MAJOR.MINOR.PATCH version.

The stage-7/8 checkpoints used **1.1.7**. After migration completion, the owner
requested **2.0.0** and CI on `slint` (2026-11-04); historical build evidence
remains unchanged. A branch push builds CI artifacts, not a published release,
and `slint` does not receive the Cachix authentication token. No UI properties,
callbacks or TestProbe contracts change with this version bump.

### Source and UI compatibility

`app/{src,ui,tests,translations,icons,build.rs,Cargo.toml}` retains the entire
pre-stage-7 Rust/Slint tree, including untracked prior-stage modules. Only the
inventoried Svelte/TS/CSS/frontend manifests, old Tauri config/capability and four
generated Tauri schemas were deleted. `app/icons/source-logo.svg` preserves the
former frontend SVG byte for byte; active icon/tray bytes are unchanged.
Historical `src-tauri/...` references in §§1–17, migration-map and stage3–6
ledgers mean **`app/...`** now; historical removed IPC/Svelte file references
are not active build instructions. No UI API, callback, root getter, permanent
TestProbe or serialized user data/location from §§1–17 changes in this stage.
No new `@testable` syntax: pinned Slint still requires the existing probes.

### Build-script stack policy

`app/build.rs` delegates all existing build work to `app/build_support.rs`'s
named `slint-build` worker with an explicit **16 MiB** stack on every host.
This avoids Windows/MSVC main-thread stack exhaustion (`0xc00000fd`) without
global linker flags or reliance on `RUST_MIN_STACK` (which does not affect the
main thread). Compiler configuration is constructed inside the worker; main
joins it, propagates its original panic payload, and fails if spawning fails.
The helper is a watched Cargo build input. Slint entry point, debug info,
translation expansion/bundling, XKB directives and write-if-changed semantics
are unchanged. Runtime thread policy and all UI APIs/probes are unchanged.
Native Windows validation remains a CI gate, not a locally verified result.

### Startup environment (before threads and Window)

Explicit `SLINT_SCALE_FACTOR` has priority even if empty or invalid; it is
Slint's setting to interpret. If unset and `Settings.ui_scale != 100`, use the
50..300%-clamped setting; 100 leaves native DPI unchanged. This is startup-only,
not a live change/restart bypass. Tests exercise the actual pure decision code
without racing global process environment mutation.

Explicit `XKB_CONFIG_ROOT` also wins. Otherwise use `$APPDIR/usr/share/X11/xkb`
only when its `rules/evdev` exists, then `MCSM_XKB_CONFIG_ROOT` captured at compile
time (Nix xkeyboard-config closure). Ordinary distro binaries otherwise leave
system XKB lookup intact. No system configuration is changed. Packaged Nix uses
RPATH for Slint dlopen libraries, not a WebKit/GSettings/LD wrapper; the devShell
**must retain** its native library LD prefix and XKB fallback. Optional withJava
PATH/JAVA_HOME wrapping remains valid and still selects OpenJDK 17.

### Packaging and release ownership

`packaging/packager-{linux,windows}.json` are versionless source templates for
**cargo-packager 0.11.8**. `cargo run --locked --example package -- config PLATFORM`
resolves source/output paths from the repo root, not the crate/config directory,
and injects the Cargo workspace version. Generated configs go under
`target/package-config/`; binary comes from root `target/release/`. CLI:
`cargo packager --release --config <generated.json>` (`--release` does not build
when using explicit configs; drivers build first). Linux formats `appimage,deb`,
Windows `nsis,wix` (localized MSI). `files` maps **source → destination** in the
pinned API. Windows resources explicitly install LICENSE/README beside the exe;
Linux installs them in `usr/share/{licenses,doc}/mc-server-manager/`.

The Linux driver runs `scripts/run-linux-packager.py` for the pinned packager.
It preseeds x86_64 AppRun from the **same upstream HTTPS URL** into an exclusive
0700 per-run tools cache under `target/`, with exact file mode0755, and passes
that cache as the child-only `XDG_CACHE_HOME`. It never reads/chmods the ambient
user cache. This handles both fresh and previously cached runners: upstream
0.11.8 writes mode0764 and plain `cp` under umask0022 otherwise produces0744 in
AppDir. The child shell uses umask0022 so all execute bits survive even when the
caller uses0077, without changing the parent mask or requiring Popen's `umask`
keyword. An absent `target/` cache parent is created safely; existing files and
symlink parents are rejected, not replaced/chmodded. Other tools/downloads remain
packager-owned. No permission-check bypass
is used; extraction additionally requires a nonsymlink AppRun with exact0755.
This does not add a content checksum absent from upstream; native AppImage
generation/startup still needs CI verification. Offline regression tests use
inert bytes and fixture cargo/cp only, including failure propagation/cleanup.

Windows NSIS retains `currentUser`, English/Russian and the language selector.
`nsis.template` and every `nsis.customLanguageFiles` path are resolved from the
repo root by the same generator, even when invoked from another working
directory; the generated config's parent is not their source directory.
The attributed `packaging/windows/installer.nsi` is pinned to 0.11.8's template
and MIT option (`packaging/windows/LICENSE_MIT`); that notice is installed as
`LICENSE_MIT` by NSIS and both MSIs, separately from the application's GPL
`LICENSE`. The loose Windows artifact alias remains `cargo-packager-LICENSE_MIT`.
WiX in 0.11.8 emits File Source without Name: resource target directories are
honored, but the installed basename comes from the source. The config generator
therefore rejects mapped-file basename changes whenever Windows formats include
`wix`; same-basename directory relocation and NSIS-only renames remain allowed.
Inspection still requires the exact installed filename and full canonical-source
SHA256 in all three installers; no license checks are skipped. English
keeps the built-in supplement; BOM-encoded `Russian.nsh` supplies all 21 keys
(including upstream's `choowHowToInstall` spelling). Tests compare its inventory
to the hash-pinned upstream English supplement AND all actual template uses.
Missing supplementary Russian LangStrings are confirmed in pinned upstream;
the user's white/light native NSIS page is not evidence of a Slint color bug.

Before calling a prior NSIS uninstaller, the template checks our exact uninstall
key's DisplayName, an existing absolute local `uninstall.exe`, and the sibling
`mc-server-manager.exe`. Commands/relative paths/malformed quotes are rejected.
The old root is resolved from the manufacturer key, then our uninstall key's
quoted InstallLocation, then the validated executable's parent; a registry root
must match that parent. The executable is quoted, while `_?=OLD_ROOT` is last,
nonempty and unquoted, preserving spaces/Unicode. This addresses a source-level
empty-root migration hazard, **not a confirmed native reproduction** of the
reported “Error launching installer”. MSI still executes its original msiexec
command without NSIS flags; no fallback executes foreign apps or silently
continues after a failed removal. Failure/cancellation restores a visible page
and aborts its transition; translated errors offer safe optional manual removal.
Cleanup is limited to the validated uninstaller and nonrecursive empty old root;
no appdataPaths, elevation, recursive recovery deletion or GUI API changes.

Native CI compiles/runs a silent NSIS harness using the **same extracted guard**,
GUID-owned staging and HKCU test keys (not installed application keys). It tests
missing/stale registrations, quoted/spaced/Unicode roots, fallback, command
rejection, child exit/launch errors and a preserved data canary. This is NOT a
maintenance-page interaction/rendering test, nor a full app install smoke test.
Only fresh GitHub-hosted Windows runners may execute it; it is not run locally.
The mandatory, independent `windows-installer-guard` job runs on PRs and pushes
without Rust/Cargo or secrets. It downloads the **same NSIS 3.09 archive pinned
by cargo-packager 0.11.8**, verifies its pinned SHA1 before contained extraction
under the test's GUID staging directory, and uses no global install or PATH
change. The Windows Rust/package job requires both `checks` and this guard;
the former duplicate post-package guard step is removed. Only owned `*.log`
diagnostics are retained, including on failure, not binaries/source/config.
Harness failures report phase-labelled actual/expected values and bounded
UTF-16 diagnostic summaries in public check annotations. Setup IO/registry
readbacks are checked; the constant owned old directory is created before
GetFullPathName and validated before any derived-path writes. Child root errors
log to a constant owned staging path even when the child's INSTDIR is wrong.
This instrumentation does not establish the cause of the earlier ambiguous
`FAIL 20`, nor imply a native production upgrade PASS; native feedback is needed.
Native interactive fresh install/reinstall/upgrade, English/Russian warning
dialogs, Back/Cancel and final app startup remain manual acceptance checkpoints.
Startup restoration uses that same validated root rather than trusting a stale
manufacturer value or losing the previous custom install directory.
Existing NSIS extraction and both localized MSI inspections remain required.
Windows artifact collection includes same-run `SHA256SUMS`; version 2.0.0 and
dependency locks are unchanged. New artifacts must be identified by CI source
commit/run and checksum, not by the unchanged filename alone.

RPM is **not a cargo-packager format**: `scripts/build-rpm.sh` and
`packaging/mc-server-manager.spec` package the existing distro-built binary,
desktop entry and icons. A Nix-store RPATH binary is rejected. No data deletion
or user-config uninstall actions exist. All desktop/icon names remain
`mc-server-manager`; StartupWMClass/app identifier remain `dev.mcsm.manager`,
consistent with existing autostart filename and native window app ID.

AppImage explicitly includes dlopen Wayland/XKB/EGL/GL/fonts/DBus/X11 libraries
and XKB data; Deb/RPM explicitly declare their runtime dependencies. GPU drivers
and desktop portal/tray/notification services stay external. Cross-distro and
NixOS AppImage startup is unverified, not a zero-setup guarantee. The normal
Linux release host is Ubuntu 22.04/glibc 2.35, not Nix's patched binary.

The shared Rust `packaging/tools.rs` normalizer requires every platform format,
nonempty regular files, safe names/current version, no normalized collisions
and no output overwrite. It collects under `target/release-assets/PLATFORM/`,
with stable Linux `mc-server-manager_amd64.AppImage` alias. Package drivers and
inspection operate only under owned target staging/output paths; binary package
inputs never glob source, credentials, `.opencode` or user worlds/logs/settings.

CI defaults to contents:read; PR checks have no secrets or publication. Only
trusted main/master/version-tag runs with a configured token may push Cachix,
configured **before** the Nix build using a single Nix installer. Only successful
pushes of version-matching tags publish after all checks/packages/Nix jobs; that
job alone has contents:write. No workflow/tag/release/cache upload has been run
for this checkpoint. Full GPL text is installed with packages; exact-tag source
archives include source, lock and build scripts. Unsigned installers/new Linux
bundles and Win/mac native behavior are not claimed verified by static checks.

Inventory, SHA256 rename audit, validation coverage and isolated native recipe:
`docs/stage7-check.md`. Stage 8 all-screen final verification is not part of this
stage. Stage-6 visual tray/toast and Win/macOS limitations remain open.

### Stage 8 acceptance clarification (no API change)

`server_view::tests::acceptance::checks` joins the **same** production headless
loop before the existing desktop/shutdown checks. It exercises core routing,
Config→Files UTF-16 Properties Save→Config reload, editor/Config/Velocity guards,
Launch draft retention across tabs (but discard on server selection), actual
backup/artifact export, native TOML MOTD without secret rotation, stale Config
loads and Settings preview rollback. Settings Back intentionally discards at
once (§10); unlike Config/Velocity/Editor it has no discard confirmation.
No property/callback/ID/probe is added or renamed; no `@testable` (1.18.1).
Legacy JSON defaults/extension preservation are separately tested without Slint.
Native evidence and offline fixture instructions: `stage8-check.md`.

## 19. Application-wide compact desktop presentation

UI-only follow-up to the accepted Wizard design; no change to globals, data
formats, production controllers/services, callbacks, root getters/probes or the
stable element IDs documented in §§1–18. The private BarButton/CardButton/
DialogButton implementations now reuse ActionButton; private type ancestry is
not a stable automation address. Original accessible target identities and
`display-label`/`accessible-description` separation are preserved.

`ui/desktop.slint` supplies presentation-only Desktop constants (34px control,
12px gap, 24px section gap, 960px form width), SectionTitle/Hint/Divider, bounded
scrollable Notice and ModalFrame. No business model or callback is added there.
ActionButton has a UI-local `selected` flag, separate from filled primary
`accent`: navigation/filter/follow selections no longer compete with Save or
Create. Danger uses a Theme.magenta outline/tint with Theme.fg text, not a fixed
pink foreground; destructive confirmations highlight safe Cancel. ActionButton
keeps guarded pointer/accessible/Enter/Space actions, visible focus and bounded
natural width; short format/time controls can still override the minimum.

Shared themed line edits have a 34px full-height native TextInput, centered
14px text and 10px horizontal padding. Shared buttons, checkboxes and combos
also give their real FocusScope full control bounds so scroll-to-focus exposes
the whole decorated control. Checkboxes wrap localized labels and have a 28px
minimum. Combos retain the existing `model/current-value/current-index/selected`
interface: an explicit selection sets index **before** value/callback. Keyboard
Home/End/arrows use that index; opening a list, a custom draft or a model change
does not automatically normalize drafts, select data or issue a request.
The existing externally-owned index/value bindings are not replaced by a new
business state store. No native/type-ahead parity beyond tested keys is claimed.

Forms (Settings, Import, Launch, Config quick, Velocity, Players) bound useful
input width while lists, logs, file browser and text/image editors keep their
available width. Header/footer/action rows do not consume spare vertical space;
scrolling work areas do. Settings/Launch use section titles and dividers instead
of stacked cards. The initial two-row Server navigation is superseded by §21's
single centered icon track; all RU/EN labels remain visible at940px.
World list/details remain side-by-side because their tested minimum widths fit
940px; list and detail content scroll without hiding their data/actions.

Notice exposes the complete message as accessible-label and a real bounded
scroll viewport, rather than permanent max-height+ellipsis. The same rule covers
errors, long confirmation targets, previews/warnings and toast messages.
Export result/progress/error/warning batches share one96px maximum details
viewport, rather than growing the panel once per warning above Config's body.
The export/clear/cancel actions remain outside that viewport. Long
paths/names may still elide in list/header cells, with full values available via
accessible labels/values/target-bearing action identities. Fixed consent and
creation/import actions retain backend validation (including proxy EULA), busy
locks and cancellation semantics. No catalog request is added on open/edit.

ModalFrame centers/bounds panels, blocks blank-panel pointer clicks and contains
Tab with leading/trailing focus sentinels. It initially focuses a safe caller-
supplied control; if all children are disabled, its keyboard scope consumes Tab
instead of reaching the obscured page. It also forwards rejected keys to the
caller's existing shortcuts, preserving Editor/Image Escape and Ctrl+S. Each
overlay retains its existing cancel/close/action guards; ModDeleteDialog now
blocks backdrop clicks too. Server header/tab actions are locked while the
existing restart/version dialogs are open. No transaction guard is delegated
to this presentation layer.

Theme remains the existing ten-color service palette/custom data. For native
TextEdit/scrollbars whose palette brushes are read-only in pinned1.18.1, native
Palette.color-scheme follows light/dark surface brightness; it does not rewrite
Theme colors or introduce a saved theme. Native widget brushes may therefore
follow the corresponding native scheme, not every exact custom color token.
No contrast/pixel PASS follows from the source rules alone.

`app/tests/app_redesign_ui.rs` uses the real AppWindow and deterministic example
fixture data for RU/EN × dark/custom-light ×1280×820/940×620. It covers every
allowlisted scene, operational label metrics/compact geometry, modal bounds,
long-notice end reachability, shared-input keyboard reveal/editing, combo index
consumers, modal pointer/Tab/default-action guards, and dirty/loading/read-only
states. All preceding tests, including Wizard/F1, remain in the workspace gate.

### First native-checkpoint corrections (presentation only)

Files ScrollView explicitly owns list/grid content-height. In pinned1.18.1 the
two conditional children alone compiled to content-height=visible-height, even
though their rows extended below it: no scroll range existed. List extent is
originally `n*54px + max(n-1,0)*4px`, grid `ceil(n/columns)*92px`; §22 replaces
these with dense38px rows/40px pitch and96px grid cells/104px pitch,12px scrollbar
reserve. The same column count still drives extent and tiles.
FileRow's real FocusScope spans the row for full Tab reveal. Select/additive/
double-click/open callbacks, model entries and clipboard/target ownership stay
unchanged. The old short Open control is superseded by §22's single row keyboard
target and complete name/open instructions. Velocity's220px secret
caption wraps without enlarging the34px masked input.

Settings loading destroys the same draft ScrollView/controls as before; a new
noninteractive growing loading-body owns the remaining space so header/search/
category y positions stay stable across ready/error/saving/loading. Restore
picker's real34px scope and Theme.accent focused border follow shared controls;
Home/End/arrows still assign only an explicit target, never restore on selection.
Config's current restart/64×64 hint has a matching bundled RU entry (the old key
including “Export arrives later.” is no longer its translation lookup).

`app/tests/app_redesign_fix1_ui.rs` supplements, not replaces, the preceding
suite: real wheel/Tab last-row reach and callback identity, all8 Open glyph
widths/row bounds in both views, wrap+measured caption geometry, actual bundled
hint text, stable Settings shell and destroyed drafts, multi-world picker keys/
popup Escape/busy guards/full focus geometry. A source/catalog audit checks all
production @tr keys including context against nonempty RU entries; this is not
a claim of translation quality or native pixel review. The development gallery
now supplies two static Files breadcrumbs and two worlds in backups/restore/
rename-backup presets; no production fixture hook or filesystem callback added.

The optional `app/examples/ui_gallery.rs` is a **development-only presentation
host**, not a production fixture hook/backend. It creates the real AppWindow,
sets synthetic globals/images in memory, and connects only inert/view-draft
navigation callbacks. It never calls the library's production `run()`, settings
load, services/controllers, filesystem, HTTP, Java or a game. CLI arguments are
allowlisted: `PRESET [en|ru] [dark|light] [normal|small]`; exact presets live in
`examples/support/gallery.rs::PRESETS`, shared with the tests. Build only:
`cargo build --locked --example ui_gallery --features slint/mcp`. Only gui-tester
may launch it. Fixture PNGs prove presentation only, **not** production IO,
async lifecycle or transaction success. Native production-safe routing should
still be checked independently with isolated HOME/XDG and no real install/start.

## 20. Servers-only legacy web parity step

This subsequent user-directed step changes **only Servers**, not the accepted
other screens. Reference is local `origin/main` commit
`c416be9ee29c2459c8d4b8daa4cb91361005a391`: ServerCard.svelte, ServersPage.svelte,
Button.svelte, Header.svelte, styles.css and themes.ts (16px root). The desired
image's geometry is transcribed in the plan; implementation does not certify
that the attached image was viewed or that native pixels match it.

Servers page uses20px horizontal/24px vertical padding,20px header-to-grid gap,
16px grid gaps,2 columns at940px,3 at1280/1291px,4 at1536px. Width breakpoints
are page/client widths, not floor(width/400). The scroller extends10px into the
existing right page margin, retaining full grid width while keeping its thumb
off cards. Cards are150px:100px clickable identity/stats
body,50px footer (12px horizontal/8px vertical padding). Radius12px; avatar36px,
name16px semibold, metadata/status/inline stats12px. Metadata is
`mc VERSION · LOADER` or `velocity · LOADER`, omitting absent loader. Header is
20px bold/count14px; create38px md, footer34px sm; ghost icons36px wide. The
empty panel stays bounded (184px includes the retained creation CTA), not a
growing hero. No unsupported mobile/minimum-size promise.

First native correction: header min/max48px,38px actions centered at page y29;
first grid row at y92 (24+48+20). Scroller has explicit(0,0) within its parent,
so first card x20 and last-column edge client−20 retain exact reference widths.
Body has explicit(0,0) within each150px card; footer is(0,100). Its background,
cap and divider all start at footer y0, not implicit centered positions. Status
is a36px box with8px dot y14 and text y0/h36. Each metric glyph is x0/y2.5,
13×13, followed by caption x19/y0/h18. Stats are card y64..82, never inside
footer y100..150. Body pointer scope and whole150px focus bounds also have
explicit origins. Missing coordinates previously passed dimensions-only tests
but caused real implicit Slint centering/overlaps; coordinate regressions now
compare actual absolute/relative origins, dot centers and icon/text gaps.

The footer's Start uses Theme.brand (not accent); running Stop is subtle.
Restart/Console/Manage/Delete are real icon buttons with unchanged accessible
labels and full server context in descriptions/tooltips. Every button has a
Lucide vector; metrics have Users/CPU/MemoryStick, status has an8px dot **and**
localized text. Stopped/transition rows always show0 online/CPU—/RAM—, never
cached live stats. Running -1 sentinels show—, CPU has one decimal, RAM uses
MB/GB plus allocated maximum. The existing mem0 sentinel cannot distinguish
unknown from real zero; no more precise claim/data format is introduced.

`ui/icons.slint` provides opt-in UiIcon/IconButton/IconHint and embedded official
Lucide0.460.1 assets (ISC/Feather MIT; THIRD_PARTY_NOTICES.md + icons/LICENSE).
IconButton handles guarded pointer/a11y/Enter/Space with full34px focus bounds;
built-in pinned Tooltip provides input-transparent hover popups, custom themed
content; an additional inline focus hint labels keyboard-only icons. No font
glyph approximation, external runtime asset URL or new package dependency.
ServerCard's real focus bounds span150px for full scroll reveal; its clickable
navigation TouchArea is only the100px body. A parent TouchArea observes hover
over the whole150px card, forwards to children and has no activation callback;
it is not an overlaid input-stealing target. Footer actions never bubble open-server through the
body. Console and Manage still both invoke open-server (no new destination).
Local confirmation disables underlying card/header targets, retains pending
ID/name snapshots and safe initial Cancel. Restart/Delete only dispatch after
confirm; busy/starting/stopping admission behavior is unchanged.

Shared ActionButton only gains an optional image property; empty default keeps
its exact preceding geometry/colors/labels. ConfirmDialog only gains opt-in
`with-icons=false` default; Servers alone enables it. Other consumers, including
the accepted Config/Velocity discard focus correction, are not restyled.
Servers uses the selected Theme; dark headings retain the legacy near-white
contrast, while light uses Theme.fg. Follow-up polish opts **only the card Start**
into Theme.accent and actual-fill WCAG sRGB black/white ink selection. §21 also
opts New Server into this accent/contrast treatment. Fallback avatars use accent-tonal
surface2, accent/edge border and accent ink if contrast≥4.5, otherwise the
better black/white ink. Real icon artwork and its preceding wrapper style stay
unchanged. Actual current/hover fills drive contrast; custom theme/window
brightness is not used as a proxy for Start ink. Palette storage,
preview and selection are unchanged; no global forced Kanagawa palette.

The two ServerItem fields above are presentation-only. `server_card.rs` is pure
metadata projection (no IO): initial uses Unicode scalars/uppercase, not bytes
or a new grapheme dependency. `bridge::build_items` projects snapshots;
`provision_view::refresh_items` projects both new creation/import rows and
existing rows while preserving their live caches; guarded `launch_view::patch_card`
projects version/loader/name updates. No ServerMeta persisted-schema/service/
network/installer/admission change. Unit and existing real-controller headless
checks cover these three paths, not just Default-filled fixture fields.

The development gallery retains `servers-reference` with20 synthetic legacy-core
mixed-status rows: all game versions there are **1.21.1**, not attachment data.
An additional `servers-reference-stopped` supplies20 all-stopped comparison rows
using the parent's transcribed Bukkit/Fabric/NF/Paper/Purpur/Quilt/server/Spigot/
Vanilla labels and sample versions; its final3 Forge/Velocity rows are expressly
supplemental demo data. These comparison strings are **not** validated catalog
versions or production recommendations.85 total presets (preceding84 retained),
680 broad RU/EN×dark/light×size scenes. Additional `servers-stopping` is an
explicitly opt-in view-only demo: Stop(A) updates only synthetic A to stopping,
Start(B) updates only B to starting, no process/IO/business hooks. Only that
example CLI preset wires these callbacks; other fixtures remain inert.
Allowlisted CLI themes now cover all7 builtins plus synthetic light; `kanagawa`
aliases `kanagawa-paper`. Palette values come from the unchanged service table.
Example:
`ui_gallery servers-reference en kanagawa normal` (1280×820), or ru/small
(940×620). This is real AppWindow presentation without service callbacks/IO;
not a production environment switch. Old dark/light signatures remain usable.
Focused `servers_web_parity_ui` checks24 language/theme/size scenes, card/footer/
icon/metric/metadata geometry, wheel+ordinary Tab to the last full card, actual
built-in hover popup and focus hint, all footer/header targets, safe confirmation
and pending-target identity. Native GUI/image parity still belongs to tester.
`servers_web_parity_fix1_ui` additionally checks48 coordinate scenes across both
20-row presets, RU/EN,3 themes,4 sizes including1291×975/1536×820. All existing
semantics/callback/metadata tests remain present. The all-stopped comparison
fixture is for native composition review only, not evidence of real operations.

### Servers polish — transition and hover contract

The outline animates hover-in/out over180ms, Theme.edge to a restrained55%
Theme.accent mix, including footer/whitespace. Keyboard body focus overrides it
immediately with Theme.accent; no geometry animation/pulse or new motion setting.
No existing reduced-motion preference is exposed; OS preference integration is
not claimed. New read-only `ServerCard::{probe-outline,probe-paints}` expose the
actual animated border and primary/avatar fill/ink channels for headless/native
inspection, without @testable/global setters or layout/input effects.

Starting/stopping Start/Stop controls show existing localized Starting…/Stopping…
labels, disabled neutral/subtle styling, play for starting and stop-square for
stopping. They cannot invoke start via pointer, Enter/Space or a11y until stopped.
IconButton conditionally destroys its TooltipArea/popup when disabled, also
gates inline focus hints and key handlers; no arbitrary focus reassignment.
Enabled hover/focus hints and full names/metrics elsewhere remain available.

`servers_polish_ui` checks all7 palettes plus light,12 live custom accent/base
combinations and actual/hover/tonal text contrast≥4.5; deterministic mock-clock
intermediate180ms border samples, whole-card hover and non-bubbling footer
dispatch; a genuinely open Stop tooltip followed by click, pointer leave and1s
of backend time shows no stale hint. RU/EN
starting/stopping labels and all footer bounds remain checked at940/1280/1536.
Production real-child regressions independently prove Start(B) while child(A)
waits, tracked stopping truth, live guards, paused EventSink independence,
cancelled/duplicate Stop + concurrent Kill, StopAll cancellation and one retirement.
Those child tests are not replaced by the view-only demonstration.

## 21. Dashboard identity/actions and centered segmented navigation

User-authorized follow-up, not a redesign of tab bodies or a new Overview page.
Main Servers changes only New Server's opt-in Theme.accent/fill contrast plus a
read-only paint probe; the150px cards/gaps/columns and all polish remain intact.

ServerScreen outer insets20px horizontal/24px top/20px bottom. Header is bounded
52px, with36px icon Back, name20px bold (full accessible-label + Tooltip, eliding
only when necessary), compact uppercase core badge20px/12px, and12px actual
version/loader + status/dot subtitle. Actions are34px icon+text, gap8: Start/Stop,
Restart, Force kill, Delete. Start uses accent and actual-fill contrast; Delete
alone has an opt-in solid red danger variant. Other IconButton defaults unchanged.
Missing metadata is empty, not a fabricated Paper/version. Build is not added:
this step uses existing ServerItem core/mc-version/loader-version only.

Read-only ServerView projection adds string `core`, `core-label` (Rust uppercase),
`version`, `loader`, synchronized from native snapshot refresh in sync_header;
selection/Back clears them. No ServerMeta/ServerItem schema, IO/catalog adapter or
persisted format changes. Seven new safe gallery header presets use synthetic
matching metadata; total92 presets,736 RU/EN×light/dark×size broad presentations.

ONE natural-width track, centered against the interface,42px high,16px radius,
surface1/edge border,4px inset/2px segment gap. Each34px DashboardTab has15px SVG,
6px icon/text gap,13px semibold full label,10px horizontal inset,11px radius.
The initial65% accent selection is superseded by §22's undimmed Start accent;
actual-fill text contrast remains. Keyboard focus has a themed ring/track gap.
All labels fit one row
at940 RU: Console, Launch, Logs, Players, Config/Velocity, Mods/Plugins, Worlds,
Files, preserving existing actual routes and capability rules (8/7/6 visible).
No Console→Overview alias. New layout yields content y143 vs preceding155 (12px
more useful height) without changing tab-body components. No increased minimum.

All old ServerScreen tab IDs remain. DashboardTab is accessible-role tab, track
tab-list, selected reflects ONLY actual ServerView.active-tab. Pointer, ordinary
Tab/ShiftTab and Enter/Space invoke the existing select-tab callback; dirty/discard
guards decide whether selection changes. No direct UI active-tab assignment or
arrow-key mode. Every modal/quitting state disables underlying controls/a11y/keys.
Conditional IconButton tooltip lifetime and Starting…/Stopping… disabling remain.
Force kill is available for running/starting/stopping, disabled when stopped or
busy/modal/quitting; runtime reservation/admission errors remain truthful errors.

Added `ServersModel.kill(string)` delegates to existing process::kill after
confirmation, without modifying process ownership code. Header confirmations use
ServerView `request-action(kind)`, `confirm-action()`, `cancel-action()` plus
`action-kind`, `action-name`, `action-open` presentation fields. Rust captures
ID/name/Settings root/directory epoch/selection generation at OPEN; Cancel clears
pending intent. Initial Enter selects safe Cancel. Restart/kill/delete never bind
their target to a later current selection/name. ConfirmDialog.cancelled() is an
additive component callback on backdrop/Close/Cancel; existing consumers unchanged.

Kill admission uses a per-target runtime reservation, NOT a held global mutex;
captured root/epoch checked under that lease, preventing same-ID/root replacement
during existing kill IO. Header guarded Delete uses the same per-target lease
before graceful Stop, then exact directory/metadata validation and reserved
blocking removal (§13). It rechecks stopped before removal; child ownership
does not change and there is no long configuration mutex. Other server operations
remain independent. Ordinary manager::delete_server/main-card deletion shares the
checked removal and keeps missing-ID idempotence.

Only actual successful deletion of the STILL-selected ID/root epoch/selection
generation force-closes the dashboard. Explicit destructive confirmation states
unsaved changes are discarded only on success. Shared close helper invalidates
console/log generations and all Launch/Files/Worlds/Mods/Players/Config/Velocity
controllers/IDs; selected-success clears dirty drafts/history. Error keeps the
dashboard/drafts and reports the error. A different server, same-ID re-open or
changed directory epoch cannot be asynchronously redirected or have drafts cleared.
Ordinary Back/tab/open navigation still uses existing dirty/discard guards.

Read-only probes: ServerScreen::probe-start-paints, DashboardTab::{probe-paints,
probe-focus}, ServersScreen::probe-new-server-paints expose actual bound colors/
focus without setters/layout/input effects. New official pinned Lucide0.460.1
arrow-left/skull/file-text/folder/globe/package SVGs share existing ISC/Feather MIT
notices already in root LICENSE; no extra appendix/dependency/runtime asset fetch.

Focused headless tests measure all7 palettes +light, RU/EN,940/1280/1544, five core/
name variants, actual caption metrics/glyph separation/centered row and contrast;
safe confirmations, conditional tabs, disabled actions and keyboard traversal.
Production connected regression exercises native metadata refresh, real owned
shell Kill, failed Delete, root tickets/lease, actual delayed Stop/delete with
changed selection, late completion root guard, and selected-success cleanup.
Gallery counters are not that production proof. Native/PNG comparison remains
gui-tester-only; no attachment or screenshot vision is implied by this contract.

### Dashboard correction cycle1 — focus lifecycle and paint

IconButton and DashboardTab retain an enabled internal FocusScope so pinned1.18.1
can deliver FocusOut during modal handoff (its disabled scope returns before
clearing has-focus). Disabled controls are excluded via focus-on-tab-navigation,
disabled pointer areas, accessible-action/key guards; effective has-focus includes
the public enabled flag. Hints AND outlines use that same effective focus, not an
independent stale latch. No app-global owner/ID or change to action callbacks.
IconButton::probe-focus mirrors this actual effective state read-only (1px,
opacity0), including the main New Server/card consumers.

DashboardTab paints its existing fill opaquely (idle surface1 equals track) and
mounts a separate fixed2px/11px-radius focus-ring inside unchanged segment bounds.
No zero-width border on an otherwise transparent root is needed to invalidate
the native paint. Selected ring uses selected ink; unselected uses contrast-safe
accent against actual idle/hover fill (black/white fallback). Conditional ring
creation/removal changes the paint item tree; it does not capture input or change
geometry, selected route or content. DashboardTab::probe-ring under focus-ring
mirrors actual border width and RGBA, not a claimed pixel capture.

Headless replay reproduces the original accumulating-hints failure and verifies
the correction, legitimate keyboard hints, main shared-widget compatibility,
RU940 Console→Tab ring lifecycle/bound paint across8 palettes/hover/350ms/modal
restore and selected focus. This establishes runtime lifecycle/paint parameters,
NOT native renderer/PNG success. Native F2 cause remains unproven; the explicit
paint-item strategy is a mitigation pending focused native retest.

### Dashboard correction cycle2 — contended Settings admission

Confirmed main-card Delete has no approved header ticket. If its nonblocking
Settings snapshot cannot be captured, the live controller now reports the existing
localized `Settings are busy; retry` error and invokes its completion(false)
exactly once, synchronously on the UI thread. No filesystem/process task is
launched, no UI mutex wait or deferred duplicate is introduced. The user can retry
after contention clears. The shared Kill fallback reports the same capture failure;
it has no completion callback. Approved header-ticket dispatch remains unchanged.

Delete completion is a live-window UI notification, not a durable job receipt:
if weak window upgrade fails at entry or before asynchronous result delivery,
there is no UI notification or completion invocation. Existing window-destruction
semantics are unchanged; this is distinct from a live app silently losing a command.

Connected production tests hold the real Settings mutex, confirm main-card Delete
through the actual bridge, check EN/RU localized error feedback and unchanged
files/selection/epoch/drafts, then release and retry through actual successful
deletion. The same connected controller is also called with an observing completion
closure to prove immediate false exactly once (the bridge's private cache-cleanup
closure is not presented as independently introspected). Analogous Kill fallback
failure is exercised through its real bridge callback. No UI source changed;
fix1's focused native evidence remains scoped to its tested presentation states.

## 22. Files web-style baseline and undimmed dashboard selection

User-approved next step after dashboard fix2; no new backend feature. Reference
is the saved old FilesTab.svelte and parent's attachment transcription, not a
claimed image comparison by implementer. Other tab bodies/editor/image dialogs,
main cards, Start/New Server styles and dashboard track/header geometry unchanged.

DashboardTab selected normal fill is now exactly Theme.accent, with the SAME
15%-darken hover/actual-fill ink as Start. No faded selected tonal layer. Pointer
selection has no focus frame; keyboard Tab focus uses verified FocusScope
focus-changed-event/FocusReason.tab-navigation, NOT an unsupported CSS selector.
Its conditional2px ring uses Theme.accent (Theme.fg fallback against low-contrast
custom track) and a1px surface1 gap inside unchanged segment bounds. It does not
use selected black/white text ink for a border. Input focus/effective ownership,
event-enabled FocusScope/disabled traversal, and safe modal handoff remain fix1's
mechanism. Selected/unselected keyboard focus is distinct from selection; no
overlap into adjacent segments. Earlier all-focus black-ring assertions are
intentionally replaced by keyboard-only ring/track-gap contrast/pointer-no-ring
checks; lifetime/geometry and prior F1/F2 input replays remain.

FilesTab owns a surface1/edge rounded12px panel within existing server content.
Its60px surface2 title band has14px semibold Files,12px subtitle, selection/item
count, compact Select all/Open folder/Refresh icon controls and a divider. Body
insets16px, gap8px. Navigation/path/sort/view use one28px row. Full path is exposed
via FilesTab::path label/Tooltip; breadcrumbs scroll horizontally and remain real
navigate callbacks, including Root and Up. Deep labels are not discarded.

Ten operations use scoped FileAction (28px bounded height,12px text,14px SVG,
5px icon/text gap,8px side insets), not a global shared-button resize. Two natural
groups keep New file/New folder/Upload/Copy/Cut/Paste and Rename/Zip/Unzip/Delete
reachable; second group moves to a second28px row only when actual preferred
widths do not fit. EN940/1280 and RU1280 fit one row, RU940 deliberately two. No
four large toolbar rows, forced hidden overflow or stretched buttons. Paste
stays in toolbar; a conditional28px clipboard strip reports Copied/Cut count and
keeps a visible Clear clipboard action. Select all remains visible in the header.
List/Grid expose checked state and retain actual set-view callbacks.

FileSort is a scoped controlled combobox: current-index derives solely from
FilesModel.sort-key, option/keyboard callbacks invoke FilesModel.sort(name/size/
modified). Unlike optimistic local selection, denied callbacks cannot display
an unapplied sort. Popup has three real options, keyboard Home/End/Up/Down and
Enter/Space/Escape, theme bindings and disabled guards. The common34px in-out
ThemedComboBox is untouched; its geometry/state semantics were unsuitable for this
strictly controlled28px slot. Existing sort-direction callback remains unchanged.

Dense list rows are38px with2px gap/radius7/edge border; SVG16px, name14px flex
with full accessible value/Tooltip, size12px in76px right column, human modified
12px in216px column. No row checkbox or separate Open button. Single row pointer
selection including Control/Meta additives, Space, Enter and double-click open
still call the existing native controller; no new selection state engine.
Selected rows use12% accent tone and accented edge, hover surface2, focus accent.
FileRow remains one keyboard target with select/open instructions. Grid uses real
responsive columns,96px cells/104px pitch,28px SVG/name/size; no fake list grid.
Scroll extent is explicit for BOTH modes: max(0,n*40px-2px), or ceil(n/columns)*104px,
columns=max(1,floor((visible-width-12px)/176px)). Last row is wheel/Tab reachable.

Files callbacks, raw service FileEntry, sort keys/raw numeric size/raw timestamp
sorting, root/epoch snapshots, clipboard ownership, archive-current-folder with
zero selection, upload/picker/drop, symlink/zip security and editor discard guards
remain. FileOperationDialog and Editor/Image dialogs are not redesigned. FilesTab
additive `enabled` binds ServerScreen.available; disabled header/global modal and
quitting state cannot dispatch underlying file operations. Loading/busy/picking,
error, empty and dragging indicators remain, with the work area owning free height.

FileItem additive `modified-text`, `modified-text-ru` are read-only presentation
projections from public pure file_presentation::modified_labels(raw). Existing
chrono parses RFC3339 including offset/fraction and converts to system Local for
that instant: EN `%m/%d/%Y, %I:%M:%S %p`, RU `%d.%m.%Y, %H:%M:%S`; invalid/missing
becomes em dash. Both projected together so SettingsModel.lang changes the same
visible row live without IO/reloading/losing selection. No OS locale installation
or browser-locale/DST database parity is claimed. Raw modified remains unchanged
for service sorting and the full raw date Tooltip. Sizes/units/formats on disk
unchanged; no persisted field or DTO dependency update.

New18 local official Lucide0.460.1 SVGs use the same immutable source commit and
existing ISC/Feather MIT licensing (root LICENSE/notices byte-preserved). No icon
font, Unicode arrows, runtime remote assets or crate/package dependency. FileRow
probe-paints is read-only bound fill RGB, with no layout/input effect.

Gallery adds7 allowlisted files-reference variants: root/grid/nested/empty/loading/
busy/clipboard (99 presets total,792 broad presentations). Only an explicit CLI
files-reference launch opts into synthetic selection/view/sort/path/clipboard/
dialog-cancel handlers. Confirm/paste/upload/unzip/open-folder/file-open remain
inert and do not touch disk/processes. Root fixture has16 matching legacy names;
nested fixture demonstrates long names/path. This is presentation evidence, NOT
production controller/file security proof. Existing connected production tests
are retained, updated to real row+Enter/Control selection and actual sort combo,
and verify projected metadata/live date locale. New focused144-scene headless
matrix tests8 palettes/RU+EN/940+1280+1142, bounded controls/rows/dates and last-row
scroll in both modes, plus actions/controlled sort/view/disabled states/live custom
tones. Native PNG comparison/acceptance remains gui-tester-only.

## 23. Native editor history/gutter/change marks and passive image thumbnails

User-approved step after Files baseline; accepted dashboard/nav/cards/Files panel
geometry/date/toolbar/selection/callback behavior stays unchanged except real
image previews within the same16px list/28px grid glyph slot. Image is a passive
non-input Image with image-fit contain, NO colorize or unchecked path load.
Folders/nonimages/pending/corrupt/unsupported previews keep their existing SVG.
FileItem.thumbnail and has-thumbnail are additive UI-only fields, not FileEntry
or persisted metadata. Full viewer still reads/decodes the full image separately.

### Passive pipeline and ownership

FilesModel.thumbnail-range(first,last) reports visible/overscan indices from the
existing ScrollView/pitch/columns; Rust caps each window to96. One dedicated
coalescing worker per controller, one replaceable pending batch, at most one UI
delivery pending. It does not set busy/loading or reserve operations/disable Files.
No task per file, network fetch or UI decode. Cache is128-entry LRU, including
quiet negative results, RGBA<=128*96*96*4 (4.5MiB). Model retains only current
<=96 previews (~3.4MiB extra); off-window images are cleared. Later scrolling
requests later pages: no permanent128-file directory cutoff. Extremely large
viewports still use the96-index budget; supported940/1280 layouts fit it.

Keys include canonical root/server/directory epoch/list generation/request,
relative path/raw size/modified. Explicit refresh cancels old jobs/clears cache
even if size+mtime are unchanged. Close/path/root changes invalidate old work.
Before/after read and at UI delivery, job serial and snapshot generation/request/
root/ID/epoch are checked; actual canonical server root is rechecked before IO.
Completions locate the current row by relative path, not a captured sorted index;
selection/sort/current ModelRc are preserved. Cache locks are released before UI
row notifications. Background decode failure is a quiet glyph fallback, never a
toast or overwrite of file-operation error state.

services::server::files::read_thumbnail reuses read_image's confined path and
bounded12MiB reader/decoder checks:8192/side,16Mi pixels,128MiB decoder allocation,
existing safe standalone SVG rules (no resources/entities/images/filters/masks/
patterns/isolation, complexity cap). Then existing image crate downsizes to fit
96×96 with aspect/straight RGBA alpha preserved, without upscaling small images.
GIF uses the existing first-frame decoder. No file:// or direct Slint path decode.
Inherited non-adversarial external-rename/TOCTOU limitation remains unchanged.
Test seam FilesDependencies.before-thumbnail is no-op production, on worker only.

### Compact editor and real history

EditorDialog keeps24px outer modal inset,16px inner padding.32px title row uses
14px Edit:filename +SVG/close-X; a divider and28px path/status/Undo/Redo/Close/Save
row preserve code as the growing work area. Full filename/path remain accessible/
tooltipped. Save opt-in FileAction.primary uses theme accent/actual-fill ink;
existing Files controls' defaults are unchanged. Ready-state IDs
EditorDialog::{content,save,close} remain, with undo/redo/status/toolbar additions.
Loading/binary-error has no editable workspace/history toolbar and keeps title
Close/Escape; it never fabricates an input. Discard Cancel remains safe default.

CodeEditor is an original public-API composition, not a copied whole widget:
ONE TextInput/no-wrap +ScrollView.13px explicitly embedded DejaVu Sans Mono2.37
Book for input/gutter/digit measurement ONLY; no app default font change. The
pinned shaper treats a literal "monospace" as a named family, which can miss and
fall back to sans; a source family-string assertion is not font-resolution proof.
Unmodified local font bytes/license/provenance: app/ui/fonts/README.md and LICENSE;
root distributed LICENSE appends the full font notice once after the unchanged
GPL/icon bytes, using the existing license-distribution mappings.

CodeFont.row-height20px is calibrated via the embedded face's public natural font
metrics (zero leading) to line-height-factor, shared by input/gutter/digits. Actual
single-line shaped digits.preferred-height drives geometry. An integral line box
avoids pinned parley's repeated-f32-addition paragraph drift against index*pitch
at large line counts; the former fractional metrics*1.2 drifted almost a row at10k.
Cursor Point is rounded to nearest shared row origin (minimum1), not floored at
an assumed exact subpixel boundary or capped to a stale model line count: native
cursor callback precedes edited(), so Enter may already be on a new row. Caret reveal includes
the whole row, including trailing-empty EOF. Scroll extent remains actual native
input.preferred-height/width, not a fake text extent. Sticky
dynamic-width1-based gutter and code backgrounds share content-y/padding8px;
only visible+overscan rows (cap200) are instantiated. Horizontal scrolling owns
natural logical-line extent. Cursor-position-changed(Point) reveals real caret
using actual line metric, not internal cursor/anchor/preedit offsets. Native
selection/caret/IME/copy/paste remain; the standard four-item clipboard context
menu is retained. No fake caret, transparent-text syntax overlay or per-line inputs.

Buttons, Ctrl/Cmd+Z, Ctrl+Y and Ctrl/Cmd+Shift+Z all call the SAME native public
TextInput.undo/redo. No second document-copy history or fake canUndo counter.
Pinned native history availability is not public; ready buttons may safely no-op
on empty history. Native undo/redo cursor/selection semantics are retained (toolbar
refocus does not force EOF or inspect internal offsets). Explicit wrapper guards
are required because public native undo/redo ignore enabled/read-only internally.
Discard/loading/not-ready block all entry points; history and Save are disabled
while saving, but ordinary typing remains allowed, preserving edits-during-save.
CtrlS routes through the same guarded Save; controller Save also rejects discard.
Save never assigns current input text; baseline updates only after successful
saved revision. Undo after Save becomes dirty/marked; redo to saved becomes clean.
The conditional workspace lifetime/reset clears native history on new documents,
including an immediate close/reopen of identical text. Existing snapshot/revision/
epoch/conflict/unsaved navigation checks remain; error leaves baseline unchanged.

### Bounded diff / accurate status

Public pure editor_analysis::diff compares CURRENT saved-content to content.
Lines split at LF, preserving CR as content; trailing LF is an empty logical line.
Empty document has zero diff tokens but still displays editable line1. Matching
lines shift through insertions rather than marking the whole suffix. Prefix/suffix
matching, unique-line patience/LIS anchors, and bounded256×256 LCS gaps handle
multihunk/repeated-line edits. Replacement hunk contributes min(old,new) changed,
remaining added/deleted; displayed changed-count is the sum. Deletions mark the
nearest surviving line/EOF (line1 when empty), while deleted-count counts removed
logical lines, not marker rectangles. Kind labels expose Added/Changed/Deleted,
not only color. Active-line background is separate from changed-line tone/3px bar.

Ambiguous gaps>256 with no anchors/depth16 use a conservative hunk and explicit
diff-approximate/≈ status. Above200k lines, streaming prefix/suffix +conservative
middle avoids allocating millions of references; pure insertion/deletion at a
matching boundary remains exact. No quadratic whole-document table. Ancestor
hash tables are freed before recursion; memory is linear/bounded by line cap plus
one small LCS table and compressed ranges. No text trim/newline normalization.
Actual read cap remains2MiB.100k-line and400k-short-line fixtures exercise bounds,
with representative timing recorded, not a flaky10ms performance assertion.

One off-UI analysis worker +one replaceable pending snapshot; no per-keystroke
thread/task/history copies. Generation token invalidates old results on edit/
saved-baseline/new-document/close; at most one UI result delivery waits. Visible
line-kind uses binary search in compressed ranges with analysis-revision binding.
Pending status is honest Analyzing…, unavailable worker is explicitly reported,
not a fabricated zero count. AnalysisHandle lifetime keeps the worker and shuts it
down when the last guard drops. Native TextInput still owns editing independent
of analysis. Optional syntax coloring is DEFERRED: pinned public TextInput exposes
one color brush/no editable spans; preserving native caret/selection/Unicode/IME
takes priority over an unverified overlay. Footer truthfully says Plain text.

### Evidence / presentation host

Existing252 tests retained. New pure diff/worker/cache/service tests cover hunks,
shifts/repeats/CRLF/UTF8/empty/EOF/large bounds, job coalescing, LRU byte bound and
actual safe PNG/GIF/SVG/invalid/oversize/symlink/aspect/alpha decode. New mock-clock
native-input test exercises real typing/history via toolbar and Ctrl/Meta aliases,
Unicode selection/clipboard, Save/rebase/Undo, disabled shortcuts, same-document
reset, gutter/line metrics and large horizontal/vertical caret scrolling at
940/1280 RU/EN dark/light. Actual connected controller tests extend raw file Save/
conflict/pending-save/newer-edit/different-document/discard guards and real passive
preview completion with selection/sort/model preservation, same-metadata refresh,
A→B/same-name and actual Settings-root epoch races, rolling pages and quiet fallback.
These are headless service/input/paint-parameter evidence, not native PNG vision.

Gallery adds editor-reference YAML/properties/JSON/plain/dirty/large/loading/error/
discard plus thumbnail-list/grid/fallback (111 presets,888 broad presentations).
Only editor-reference CLI launches install pure demo edited/Save-baseline/close/
discard callbacks and shared analysis. Real history is native; Save is NO filesystem.
Thumbnail demo pixels are in-memory RGBA, not actual path reads. Production decoder/
controller proof is separate. GUI launch/capture/actual PNG Read remains tester-only.

Native checkpoint E1/E2 fix1 adds actual input preferred-width measurements for
eight i/W/zero/dot/Cyrillic/Greek glyphs (equal after real native selection+typing),
full native cursor/gutter origin and extent/visible EOF bounds at100/1000/5001/
10001, real EOF append/change marker/history and both supported window sizes.
CodeEditor::probe-metrics exposes actual input preferred-width;preferred-height;
cursor Point.x;Point.y;scroll.visible-height as a read-only test probe, not another
text shape or internal cursor-byte contract. Existing probe-scroll format stays.
Packaging checks the immutable TTF hash/family/full embedded license/coverage/
equal advances/zero leading and complete distributed font appendix; old GPL/icon
mutation/CRLF/staging checks stay strict. Original258 tests retained +1 font asset
test =259. Headless uses the backend's real parley shaping path (not FixedTestFont);
it does not prove native pixels, OS font fallback for CJK/emoji, fractional display
scale, or Windows/macOS rasterization. Those remain native-checkpoint limitations.

## 24. Compact Console overview / selectable output / overlay / keyboard layout

Approved scope follows editor-fix1 (243 sources/259 tests). Editor syntax remains
explicitly deferred; no dependency/pin/version/schema/terminal-engine changes.
Three ConsoleOverview groups form ONE104px row with8px gaps/12px inner padding,
13px SVG title/12px data, two3px bars each for RAM/CPU. Status has textual state,
uptime, known players or —, core/version. No Java fourth card or new Overview tab.
Console header34px/command row34px,8px rhythm; output owns remaining height
(>=200px at supported940×620 in headless geometry). Existing dashboard/Files/cards
and editor geometry/fonts/history/guards remain; code font tokens were only factored
to code-font.slint for shared explicit embedded DejaVu13px/20px usage. Root font/
icon licenses/bytes remain unchanged. Java configured/resolved draft summary is in
existing Launch section, next-start only; chooser/scan/Auto/Save policy unchanged.
Summary's elided full path is accessible/tooltipped; no second Java discovery loop.

### Actual selected metrics, not presentation fixtures

ConsoleStats is an additive UI-only global with strings uptime,players,server-ram,
limit,system-ram,server-cpu,system-cpu (unknown —), float server-ram-percent,
system-ram-percent,server-cpu-percent,system-cpu-percent (unknown0); refresh().
bridge::Caches retains existing card(cpu,MiB) cache unchanged and adds a narrow
full ServerMetrics cache. Existing event batches and4s refresh/sync_header project
only selected ID; no new metrics sampler/network/Java query. Uptime comes from
current existing RunningServer.started_at (same source as StatusInfo), not first
received-event time. Players use existing card/cache known=-1 sentinel. limit is
current metadata max_ram MiB converted safely to bytes, NOT a live JVM heap query.
Server text is RSS vs configured Xmx; process CPU retains sysinfo multi-core scale
(can exceed100); only bar fractions clamp0–100. NaN/Inf/negative CPU ->unknown;
missing bytes ->unknown; system total0 ->unknown RAM/bar0. Binary MiB/GiB labels.

Only running/current process session/root/directory epoch and <=4s cached readings
are shown; others reset to —/0, while configured limit can remain known stopped.
Try-lock contention is conservative unknown, not UI blocking. Status/exit clears
readings; changing selected target cannot show A's data as B's. Lifecycle payload
root is the servers DIRECTORY (not server subfolder); lexical dot-component
normalization avoids UI filesystem IO. Existing metadata/status/player refresh
updates selected projection without plumbing system fields into every ServerItem.
Event-dispatch receive epoch is rechecked at UI delivery before caching stats;
root/session/age guards are repeated at projection. IMPORTANT inherited limit:
existing ServerMetrics/SinkEvent::Metrics is unscoped (no producer session token).
A stale producer event arriving only after another same-ID process has started
cannot be perfectly attributed by this payload. This step does not alter process
P1/P2/lifecycle or claim a new end-to-end scoped metrics guarantee. Current-map/
epoch/root/session guards and stopped resets are conservative UI defenses, not a
fabricated stronger service contract. Canonical/symlink aliases can display unknown
rather than resolve paths on UI. Production lifecycle admission remains unchanged.

### Genuine selection with bounded/coalesced rendering

ConsoleModel retains lines/search/line-count/loading/booted/command/history and
existing callbacks; backend ConsoleState8000-line sequence/watermark/Clear FIFO
and cleanup/order/duplicates/EOF semantics unchanged. Added properties:
display-text:string,display-tones:[string],display-count/display-revision:int,
presentation-available:bool,command-bytes:int; callbacks present(),reset-output().

console_presentation::connect returns a lifetime handle. One350ms UI cadence
coalesces requests, captures <=8000 immutable SharedString references, one worker
plus one replaceable pending snapshot joins/parses off UI, at most one queued
delivery. Job serial rejects old reset/search/target completions; last handle drop
shuts worker. Hidden window/other route/tab skips snapshot work. Generation reset
clears displayed text/selection immediately in production Clear/search/open/Back.
The old lines model still updates once/channel batch; no per-record UI text join
or8000 input/row widget allocation. Buffer memory remains dependent on inherited
line lengths: the existing ring has a line-count bound, not a total-byte bound.
Snapshot adds one joined string/current+pending bounded-by-line snapshots; no new
silent byte truncation, deduplication or data format was introduced. `display-text`
is a Rust compatibility/test projection ONLY, never bound to a rendered native input.
Native text shaping is now virtualized by the page contract below; the historical
whole-buffer native 2.8s stall is not a current performance PASS.
Projection-worker creation failure is visible, never silently shown as empty logs.

Approved seamless paging: `ConsolePage {text:string, first-row:int, rows:int,
continuation:bool}`; `pages:[ConsolePage]`, `visual-rows:int`, `source-lines:[string]`,
`frozen-source:[string]`, `source-server:string` and `copy-all()` extend ConsoleModel. Rust owns all these
projections. `first-row` is the global VISUAL offset, not a source line index.
`display-count` remains logical filtered source count, `line-count` unfiltered.
Pages contain at most200 visual rows and32768 UTF8 bytes. The shared20px pitch and
ONE outer8px inset give exact contiguous placement, no page gap, number or border.
Full scroll extent is visual-rows*20px+16px (at least viewport height). Only pages
intersecting the viewport +2-row margin and ONE pinned page instantiate TextInput;
offscreen page metadata rectangles never measure glyphs. Global horizontal extent
grows from visited-page native preferred widths; no full-source width measurement.

Each page uses a genuine read-only native TextInput: multiline Unicode pointer/
keyboard selection and Copy/Select-all-in-this-page context menu. Native Ctrl+A
selects ONLY that page, as described accessibly. Selection stops invisibly at the
page boundary; arbitrary cross-page drag is intentionally NOT supported, approved
by user. No fake caret, selection getter, private offsets or custom hit-testing.
Cut/paste/edit/history/Send are refused. Native copied bytes equal that page's
source substring, with original LF between its normal records, no extra trailing
LF. Source boundaries BETWEEN pages aren't selectable in either page.

Global Ctrl/Meta+Home transfers native focus/caret to byte0 of the first page;
Ctrl/Meta+End to the actual UTF8 end of the last page. PageUp/Down move one bounded
native page backward/forward (not one viewport), placing its caret at byte0.
This deliberate page-edge policy does not approximate private cursor columns.
Ordinary Home/End/arrows remain native/local. Global navigation clears the old
selection/pin and defers focus until the conditional destination input exists,
with one temporary focus sentinel. Revision/reset/Follow, disabled state or blur
to another control/modal invalidate the handoff. Cursor reveal is suppressed
until the new focus/pin is installed; no offscreen old caret can bounce it back.
`ConsolePageView::focus-probe` reports native has-focus;pin;first-row;pending for
read-only testing (no private cursor getters or unsupported `@testable`).
`SelectableConsole::source-tail-probe` mirrors the current source's last logical
record as accessibility metadata only (not a TextInput or a rendered text shape),
independent of the frozen displayed page. The long-live gallery uses an independent
monotonic synthetic counter (8000,8001,…) even after its8000-record ring evicts.

Records over2048 UTF8 bytes split at UTF8 scalar boundaries into <=2048-byte native
pages/visual continuation rows (soft-wrap-like continuation, not no-wrap across
fragments). `continuation=true` means no source LF before this fragment. Combining
sequences may split visually at the budget boundary; no byte is dropped/changed.
Severity carries over every fragment; logical counts don't count visual fragments.
The smaller per-record cap prevents a viewport full of one-row32KiB pages from
reintroducing a whole-megabyte shaping burst. At height H, live text is bounded by
roughly (ceil(H/20)+6)*2048+2*32768 bytes plus one pinned <=32768-byte page.
Normal records remain no-wrap with shared horizontal scroll; LogsTab is unchanged.

`copy-all()` is explicitly UNFILTERED and always captures latest `source-lines`,
EVEN with Follow off or a pinned native selection (§25 supersedes the old global
snapshot policy). Native page Copy still copies the exact selected frozen bytes.
Joins logical source records with LF exactly once, retaining duplicates/order and
any literal source trailing LF (normal ConsoleState cleaning strips terminal LF).
Source server identity is checked at submit, delivery and copy; a mismatched
target CANCELS copy without modifying clipboard. Root/search/reset serial still
rejects obsolete queued deliveries. It does not copy only the focused page or
add fragment newlines. Uses existing
AppWindow.copy-text clipboard callback, now clearing its temporary text in the
same synchronous invocation so no full-log canvas is RETAINED after copy.
This still briefly passes text through the inherited hidden native clipboard
bridge, NOT a direct public clipboard setter; strict no-hidden-input CopyAll is
an explicit remaining API/acceptance limitation, not claimed compliant. Pinned
native select-all computes cursor geometry and can shape that transient text;
clearing it does NOT prove CopyAll has bounded shaping/latency.

Follow is autoscroll, NOT publication. Toggling it off or merely wheeling upward
keeps the displayed pages/count live at the350ms cadence without following the tail.
Wheel bottom does not silently enable it. §25 removes the rejected global
focus/selection publication hold. `selection-held` now describes only ONE bounded
page pin; neither submission nor delivery is conditional on it. Command/search/
Send focus, explicit Follow ON and reset release the pin; popup Copy does not.
Public Slint1.18.1 has no selection-offset getter: local native focus protects a
page conservatively (even a caret), never the entire stream.

`source-row-ids:[string]` contains opaque unique clean-record identities aligned
with FILTERED `lines` (not source-lines). Production ConsoleState maintains an
internal monotonically increasing ID deque alongside its8000 lines; cleaning,
raw service DTOs, order, duplicates, sequence watermark and stored formats unchanged.
IDs survive ring movement and never use text matching. Gallery maintains synthetic
IDs alongside its ring and filtered views. `display-row-ids:[string]` and
`display-row-offsets:[int]` are Rust-owned snapshot metadata (logical ID -> visual
row start). `removed-visual-rows:int` is the signed old-row minus new-row
displacement of the actually visible fragment, computed by bounded linear identity
lookup at delivery, NOT worker submission. Typed (record ID, fragment ordinal)
keys avoid collisions with exported display suffix strings. Oversized UTF8
continuations count exactly. An evicted visible fragment clamps to its first
surviving successor. If none survives, the nearest surviving predecessor defines
the following insertion boundary (live head after a detached pin); without either,
use row0. Preserve the within-row offset, then clamp y to the valid extent.
A viewport inside the immutable pin does not move merely because live history
below it evicts. A viewport below that pin follows its own live fragment identity,
not the unchanged head of the merged pin/live projection. Metadata-free direct test clients
may omit IDs: append keeps y but eviction anchoring then cannot be guaranteed.
Native cursor callbacks retain ordinary reveal/navigation, including an explicit
End at the same caret geometry after the user has scrolled away. No remembered
Point is used to infer whether native cursor navigation occurred.
`viewport-y:length` is two-way bound to outer ScrollView content-y;
`publication-y:length` captures it BEFORE extent replacement/clamping. On the
SAME UI delivery turn, AFTER replacing extent/pages and BEFORE incrementing
`display-revision`, Rust applies publication-y + removed rows*20px when Follow
is off. Non-evicting appends leave y unchanged. The viewer clamps CURRENT y to
its actual extent. Slint `changed` handlers are deferred: they must NEVER replay
a captured publication-y over a subsequent wheel/native navigation, nor defer
the fragment displacement until some later frame. publication-y/removed rows
remain diagnostic inputs, not a second delayed restoration owner.
This is not a publication hold; source/worker/page updates keep arriving.
Follow-on scrolls
to bottom. No duplicate overlap heuristic or quadratic suffix/prefix search.

Console header is34px, Search consumes remaining width; Follow/Clear/Copy and
primary Send are icon-only34x34,16px glyphs,6px radius; command/search fields34px.
FileAction opt-in control-height/icon-size/corner-radius defaults28/14/5 preserve
Files/editor geometry; optional focused() reports focus. IDs/callbacks retained.
No visible Server Console title, counter or Paused suffix. `Console::state-probe`
reports unfiltered count;displayed count;loading/ready;held/live without shaping
log text. `Console::probe` reports live/browsing autoscroll. Follow and Copy tooltips
and accessibility descriptions explain auto-scroll/selection snapshot semantics
in EN/RU. Status/Memory/CPU use exactly (overview.width-16px)/3 each, height104px,
8px gaps. All meter track/fill coordinates are explicitly left anchored x0, fill
clamped0..100 and invisible at0 (no fake dot); values/unknown units unchanged.
`Meter::geometry-probe` exposes track x;y;width;fill x;y;width;visible/hidden;
label preferred width;value preferred width, including zero-width fills omitted
from visual element search; this is metadata only, not a new text input.

No OS
clipboard contents are inspected; headless copy proof pastes into another native
input using backend-private clipboard. Native OS clipboard/IME still need testing.

WARN/ERROR uses safe read-only ROW backgrounds and2px stripes, not transparent
native text/token overlays. Only bounded visible+overscan rows (cap200); glyphs/
selection use ordinary native input above backgrounds. Shared integral20px pitch
retains editor E1 fix. Anchored bracket-prefix level parsing (classic thread/INFO,
time INFO,WARNING/SEVERE) never interprets ANSI/markup or message-substring ERROR;
plain/no-level AND INFO rows have exactly the same neutral base. INFO retains
only its restrained left stripe. Literal level remains in copy/a11y text; light/
dark semantic amber/red are not color-only status semantics.

### Suggestions and shortcut compatibility

Console::suggestions is painted last OUTSIDE VerticalLayout, anchored6px above
command input, width<=560/input width, height<=188/available above;10px rounded
opaque themed surface,4px inset,30px rows,140ms opacity entry. No popup focus steal,
blur/glass/per-frame expensive filter or output/input coordinate changes. Selected
CtrlUp/Down scrolls last of up to8 options into view. Tab accepts (ShiftTab remains
focus traversal), Escape hides without clearing text; mouse/accessible accept
focuses command and places caret via UTF8 command-bytes (Rust len), not character
count. Up/Down history/Enter/Send unchanged; acceptance never sends. Blur/modal/
disabled/target lifecycle dismisses overlay, suggestions are existing34 local
commands only. Labels Suggest <name> retained; hint is accessible-description.

shortcuts.slint maps only Ctrl/Meta AND !Alt to native functions. Russian logical
aliases я/н/ы/ф/с/м/ч (+uppercase/ShiftZ) supplement z/y/s/a/c/v/x for editor and
console native input; normal Unicode/IME/AltGr is never transliterated. Existing
editor history/Save/discard/loading/saving guards apply equally to aliases, with
one native history (including native insertion/paste coalescing).

shortcuts::PhysicalShortcuts normalizes native winit physical KeyZ/Y/S/A/C/V/X
under Ctrl/Super, Alt excluded. It dispatches canonical press/repeat/release into
Slint's existing focus/modifier/modal routing and prevents original letter only
when replaced; no direct model action/global keyboard hook/second history. Tracks
pressed canonical keys across modifier release, clears/releases on focus loss;
synthetic focus-acquisition letters pass to pinned backend's suppression. All
other letters/Enter/functions/modifiers/IME propagate. Production handler is MERGED
with the existing sole Files drop/hover filter, not installed over it; gallery uses
same helper in its sole filter. No forced winit on testing backend.

Public Slint KeyEvent is logical text/modifiers/repeat only; testing/MCP logical
RU aliases are NOT arbitrary-layout physical proof. Pure winit-position/modifier/
paired-release/focus-state tests cover the filter; live native non-English OS
layout/physical delivery, macOS modifier swap/Windows/IME remain explicit gaps.
Native winit KeyEvent private platform fields are not fabricated for a fake test.

### Evidence and safe host

All259 prior tests retained. New console UI test exercises104px3-group row/minimum
output RU/EN/light/dark, real pointer multi-row copy/Unicode/duplicates via separate
native paste input, frozen snapshot during append/resume, read-only refusal,
search/Clear/reset, unchanged bounds under overlay, keyboard/mouse/last option/blur,
and8000-row real-font preferred layout. Existing editor native test adds RU aliases
for history/Save/clipboard/discard guards; connected production test adds full
metrics/raw240%/RSS bar-only clamp/uptime/A→B, actual Settings-root transaction,
same-ID refreshed metadata/owned new-root child/fresh metrics/stop reset and display lifecycle evidence,
retaining send/search/FIFO/drop/root tests. Pure severity/performance, metrics
units/stamps and physical mapping tests are additive. Headless evidence is not PNG
vision or a native font/layout/OS keyboard PASS.

Gallery119 presets/952 broad presentations. New console-reference(-stopped,
-unknown,-long,-suggestions,-severity,-live) and launch-java-reference are synthetic
in-memory fixtures, not production metrics. Explicit console-reference launches
wire real presentation worker, local suggestions/search/history and inert Send
(records synthetic history only, logs VIEW-ONLY/no process IO); live fixture adds
one canned bounded line/sec. Static other console launches get presentation only.
Existing editor-reference view-only Save remains baseline-only; main app is NOT
the safe GUI host. Actual native checkpoint/capture/PNG Read is gui-tester-only.

## 25. Live immutable-page pins and shared Logs viewer

Supersedes §24's global focus/selection snapshot freeze. All existing console
service ordering, cleaning, unique record IDs, FIFO watermarks, Clear/search,
history/suggestions/send guards and raw copy formats remain authoritative.
`selection-held` is retained for compatibility/observability but now means a
single bounded page pin, NEVER a publication guard. Additive `pinned-page:int=-1`
is the stable metadata slot of the original native input. Mere output focus pins
locally without disabling Follow or publication. Keyboard global navigation
explicitly disables autoscroll; ordinary local keys remain native. No native
selection/cursor/anchor/preedit getter or selection transfer to another input.

One persistent VecModel is updated with row notifications, not replaced each
350ms. The selected slot/input/text is preserved; its y/navigation metadata can
change in place. New source records split into live pages before/after the pin,
including when the old tail page had fewer than200 rows. Fragment identities are
record ID + UTF8 fragment ordinal, not text matching. Overlapping live records
are represented once by the frozen page; after complete eviction the one frozen
page precedes current live history. Current8000 source plus at most200 pinned
visual records/32KiB; no accumulated historical snapshots. Metadata slot count is
max(current page count including pin, original pinned slot index+1): unused slots
contain no text/keys and are recycled, never appended indefinitely while pinned.
Follow ON, command/search/Send focus, reset/search/Clear/new target release pin.
Global CopyAll always copies current unfiltered source, NOT all frozen history;
native page Copy preserves that original page's exact selected bytes.

`ConsolePage` additionally supplies previous-slot,next-slot,first-slot,last-slot
for navigation through stable (not necessarily chronological) slots. first-row
still determines contiguous visual placement; no visible pages/gaps/numbers.
With Slint1.18.1 a fully clipped focused input is classified as hidden on the
next pointer/key dispatch; its native selection is cleared before wheel-back.
The SAME pinned TextInput therefore touches the nearest viewport clip edge only
while its logical page is completely offscreen (opacity0 prevents boundary
rasterization). Its text, width/height, selection, focus and persistent model slot
are not transferred or recreated. Once its logical page intersects the viewport,
its local y is0 and opacity1 again. No timer/refocus, invisible whole-buffer clone,
fake selection paint or focus-gated publication. Native caret reveal continues
to use the logical page origin, not its temporary edge position. Ordinary focus
to command/search/toolbars/modals/hidden routes retains normal native ownership.
ConsolePageView's internal viewport-top/bottom inputs are local clip edges; no
new Rust/global callback or property. Offscreen accessible geometry can be parked,
so do not infer a source-row anchor from that nonpainted pin's physical origin.
Display row IDs/offsets now cover visual fragments, including the pin, to anchor
eviction precisely. Fragment0 keeps its original record ID; subsequent fragments
have a presentation suffix. The public pure pages() byte/pitch/reconstruction
contract remains. Native text is instantiated only near viewport plus one pin.

`SelectableConsole` is parameterized by pages,tones,source-lines,display-count,
visual-rows,revision,presentation-available,publication-y,removed-visual-rows,label;
two-way viewport-y,following,selection-held,pinned. It has NO global model access.
Both Console and Logs bind this same viewer, native page input,20px CodeFont,
severity, scroll, keyboard, context menu and selection implementation. Legacy
unused LogView is removed. Only WARN/ERROR receive8% whole-row color; neutral/INFO
have transparent row backgrounds over the identical Theme.surface0. INFO may
retain its left stripe. paint-probe reports kind;actual row alpha;base RGB, not
native pixels. Existing source-tail-probe and native focus-probe remain read-only.

LogsModel has its OWN presentation properties/callbacks matching the Console
projection subset: source-row-ids,display-row-ids,display-row-offsets,
removed-visual-rows,viewport-y,publication-y,selection-held,pinned-page,
source-lines,source-server,frozen-source,pages,visual-rows,display-text,
display-tones,display-count,display-revision,presentation-available;
present(),reset-output(),copy-all(). Separate workers/dirty flags/page models/pins
are retained by Bridge; only active visible route submits shaping work. Hidden
channels retain dirty latest source for return. No Console command/history/query/
buffer changes from Logs refresh/copy/follow. Original Logs refresh()/copy(),
path,error/loading,total-lines,truncated,following remain. CopyLogs copies ALL
loaded cleaned tail records (last600 RAW source lines), not entire disk file.
There is no extra8000-record truncation of cleaned Logs output.

Disk IO remains the existing read-only blocking-tail worker and2s active-running/
starting/stopping poll; stopped manual refresh remains. Narrow LogView metadata
adds row_ids,file_identity,checkpoint,continued. IDs combine opened file identity,
path, absolute raw-line ordinal, cumulative raw-prefix digest and cleaned-fragment
ordinal. Append preserves IDs, duplicates differ; the previous full-prefix
checkpoint detects truncate/rewrite even when tail text repeats. Replace/rotation,
missing/error/target reset clears pins immediately. Unix identity is dev/inode;
non-Unix creation timestamp fallback is weaker and needs platform checkpoint.
No new disk format, path input, network request, dependency or poller. Refresh
captures selection and directory epoch before async settings/file read, and
checks both at UI completion; same-selection stale-root result clears old logs
instead of publishing wrong-root data. source-file/source-checkpoint are internal
read-only UI metadata fields. Every successful read explicitly marks projection
dirty even if VecModel contents compare equal (important for repeated tail IDs).

Scoped log-controls.slint shares34px/16px/radius6 icon actions and a clamped,
input-transparent full EN/RU hint overlay. Files/editor defaults stay28px.
Logs has Follow/Copy/Refresh only, no duplicate stats/command/search feature.
Path,600-source-line notice,error/loading remain. LogsTab.enabled follows the
same dashboard admission/modal/quitting availability as Console.

Action-hint follow-up: `FileAction.activate()` is the SINGLE guarded path for
pointer click, Enter/Space and accessible default action. It dismisses before
focus transfer and after the callback; programmatic focus events (including the
transient native Copy bridge) never re-arm this interaction. Pointer leave then
re-entry, or a new keyboard Tab-navigation focus cycle, re-arms discovery. Escape
still dismisses without activation. For external hints, retained focus/Follow
selected-state changes and disabled→enabled changes do not immediately reopen a
dismissed hint. Their TouchArea keeps observing real exits while disabled (all
activation paths still guard enabled); ordinary Files/editor disabled pointer
routing is unchanged. Native
Files/editor Tooltip uses the same dismissal latch;28px defaults, callbacks,
selection and layout remain unchanged. External Console/Logs overlays remain
passive and parent-clamped; no focus clearing, timer or polling introduced.

Safe gallery adds logs-reference,logs-reference-live,logs-reference-long (600),
mixed4 plain preamble/INFO/WARN/ERROR including199/200 transition. Refresh appends
synthetic in-memory records; live adds monotonic synthetic IDs with600-record cap.
No actual file/process/Java/server mutations in gallery.119 prior presets retained,
122 total. Headless native/clipboard and pure projection/real-tempfile checks are
not native compositor/PNG/OS keyboard evidence. Normal1280×820/small940×620,
EN/RU,dark/light remain required gui-tester checkpoints. The existing transient
whole-buffer native clipboard bridge limitation for explicit CopyAll is unchanged.

Narrow anchor checkpoint fixture (opt-in fifth gallery argument `anchor-eviction`)
is accepted ONLY with `console-reference-long-live` or `logs-reference-long`.
It starts with synthetic IDs0..7999 /0..599; after20 one-second timer ticks it
replaces the in-memory ring with IDs200..8199 /200..799, then advances one ID per
tick. This lets native testing select page0 and browse below its detached pin
without waiting for200 appends. No production IO/clipboard/server is involved;
ordinary presets and accepted geometry/theme tokens remain unchanged.

## 26. Config three-panel form / centered Players / explicit offline IP recovery

Config is a synchronized form, not mutually exclusive Quick/Raw modes. The
`raw-mode` bool and its Rust accessors remain compatible but never hide an editor.
All existing callbacks, raw draft/data formats, byte-offset MOTD formatting,
comments/unknown keys, conflict/revision/discard/root guards and icon validation
in §15 remain authoritative. `quick-valid` is additive; invalid syntax keeps raw
and the last valid quick projection, disables quick inputs, switches and MOTD
formatting, and explains how to unlock them. Fixing raw syntax unlocks in place.
Unchanged VecModel rows/native inputs are reused, not replaced on each keystroke.

The stable34px toolbar (outside page scroll) has icon Reload, dirty/saved status,
secondary icon Export as .mrpack and primary icon Save Changes on the right.
`ExportPanel::export|clear|cancel|details|result` remain targets. Action/detail
instances use `show-actions/show-details/show-disclaimer` (default true); the
single entire progress/error/result/warnings viewport stays bounded at96px with
real inner scrolling and full accessible strings. Clear/Cancel are labeled icon
actions. Artifact export remains independent of Save and explicitly NOT a
world/configuration backup; no autosave or secret export feature was added.

Full-width bordered Icon & MOTD panel: exact64px icon/placeholder and icon chooser
left,16 colored swatch controls + B/I/U/S/K/reset glyph controls,80px multiline
native TextInput and bounded plain-text preview right. Every format action still
reports the native public UTF-8 anchor/cursor offsets; no guessed end insertion,
HTML rendering or syntax highlighting. The icon caption still says it saves
immediately; chooser/path imports use the same guarded eager replacement (§15).
Formatting pointer actions keep editor focus until the selection is read. Native
1.18.1 collapses TextInput's anchor on FocusOut (`items/text.rs:1249–1255`), so
Tab/ShiftTab capture its REAL public byte range before blur, paired with that
exact text revision. Keyboard format activation uses this range only if text
still matches; accepted edits place the caret after the inserted two-byte code
and return to the native input. No fake end offset or private backend property.
Every Config action has a meaningful icon/swatch/style glyph and accessible name.

Below, two equal columns remain usable at940×620 (normal1280×820). Quick has
stacked text labels/34px fields and38px boolean rows. Its intrinsic layout content
is the SOLE height authority for the columns container and both panels. Raw's
preferred height is0 with stretch ONLY inside that already bounded panel, using
bundled licensed CodeFont and native inner scrollbars. Neither line count nor raw
preferred height can resize the panels. The whole page scrolls for the complete
19-row form; Raw scrolls independently for long documents. No binding cycle from
Raw back to Quick. New geometry targets: `ConfigTab::toolbar|identity-panel|
icon-preview|columns|quick-panel|raw-panel` in addition to §15's retained IDs.
Invisible `scroll-probe/raw-scroll-probe` report only geometry
`content-y;content-height;visible-height` in logical px, pinned inside the viewport
so actual outer/inner scrolling can be tested without exposing document contents.
Quick is explicitly anchored x=0 inside columns (Slint otherwise centers a fixed
width Rectangle child), and Raw starts at Quick.right+12px. The MOTD column receives
the flexible width after the154px icon column and20px gap, with a16px right inset.
Headless regressions now assert absolute left/right containment, nonintersection,
the12px gap and MOTD right-fill, not only equal widths/heights. They are NOT native
visual proof. Additive ConfigModel properties `icon-choosing/icon-path-open:bool`,
`icon-status/icon-path:string`, and callbacks `cancel-icon/import-icon-path:()`
serve chooser recovery only. No geometry callback, hover or pending-drop state is
shipped; ALL Config DnD is deferred (§15). New IDs: `ConfigTab::icon-target|motd-column|
motd-frame|icon-path|import-icon`. No @testable/private Slint backend access added.
`QuickPropertyRow::toggle` uses the shared `ConfigSwitch`: the original38×20
track/16px knob were superseded by40×24/18px in §31, including compact Mods rows.
Theme surfaces/accent and contrast ink, visible keyboard focus, checkbox role,
checked/enabled state, Space/Enter/Tab and guarded accessible activation. Other
checkbox families and FileAction defaults stay untouched.

Players' five-segment group now centers on the WHOLE body with symmetric flexible
34px reserved wings;34px Refresh anchors to the right wing. RU and all five pages
retain accepted row/head/action geometry and behavior.

IPv6 diagnosis: inspected BanIpCommands.banIpOrName resolves `ban-ip NAME` with
getPlayerByName then getIpAddress(), so a valid word NAME can store an IPv6 ban
even though literal IPv6 cannot pass the word parser. The address is the SERVER's
actual connection address (possibly ::1). 0.0.0.0 is not that identity and is never
substituted. Inspected public Vanilla PardonIpCommand source registers
`StringArgumentType.word()`. Brigadier SINGLE_WORD reads readUnquotedString,
whose whitelist excludes both colon and quotes. Quoting ::1 therefore does not
repair this parser; stdin write is not success. Sources read2026-11-12:
https://raw.githubusercontent.com/mahtomedi/minecraft/main/src/main/java/net/minecraft/server/commands/PardonIpCommand.java
https://raw.githubusercontent.com/mahtomedi/minecraft/main/src/main/java/net/minecraft/server/commands/BanIpCommands.java
https://raw.githubusercontent.com/Mojang/brigadier/master/src/main/java/com/mojang/brigadier/arguments/StringArgumentType.java
https://raw.githubusercontent.com/Mojang/brigadier/master/src/main/java/com/mojang/brigadier/StringReader.java
These are source evidence, not runtime capability detection for arbitrary mods.
Running IPv6 pardon is conservatively rejected with localized Stop→Unban help,
not a falsely successful stdin write. Normal live IPv4 command formatting stays.

Additive `PlayersModel.action("recover-ip", exactStoredAddress)` is ONLY for an
explicit selected-IP confirmation while stopped. It never stops/restarts a server
and does NOT enable offline Op/whitelist/name bans/commands/picker. UI readiness,
busy, nonproxy, status and captured target guard the button; production controller
independently checks accepted selection/root/epoch and exact snapshot membership.
`runtime::reserve(..., stopped=true)` rechecks ACTUAL process-map membership under
the same configuration gate as Start; it rejects starting/running/stopping tracked
children. Reservation ownership moves into the blocking worker, survives caller
cancellation and excludes Start/delete/root changes until transaction completion.
Worker rechecks identity, directory epoch and active generation after admission.

`players::IpBans` snapshots original bytes + validated full JSON values, using
config::read limits2MiB/10,000 entries and existing regular-file/link/path checks.
Removal matches EXACT stored string, not normalized IpAddr equality. Exactly one
matching entry is required; missing/duplicate identities fail without writing.
All other entries/unknown nested metadata/address spellings remain BYTE-FOR-BYTE
unchanged. A small delimiter scan of the already-validated array removes only the
selected entry and its comma/owned whitespace; serde validates the proposed output
against all remaining parsed entries before publication. It never serializes
opaque metadata through f64 (which could round huge extension numbers or rewrite
escapes/number spellings). No unrelated file is managed.
config::replace stages/syncs locally then compares original bytes immediately
before atomic publication; changed/missing/invalid files are not overwritten.
Only a subsequent checked disk read publishes the result. Effect is next Start;
no optimistic hiding or IPv4 guess. Address rows never trigger avatar lookups.
External untracked processes are outside ProcessManager's ownership; callers must
not run another server against the same directory. Atomic optimistic replacement
has the same external-writer/TOCTOU limits as other configuration operations.

Hover regression correction: keyboard/accessibility activation with pointer
already outside consumes focus but must retain `hint-pointer-left=true`. There
will be no future hover=false edge for an already-outside pointer. Previously
unconditionally setting false permanently disarmed the next genuine entry. The
central path now records `!area.has-hover`. Click/retained pointer dismissal,
deferred Copy focus and genuine Tab/re-entry rearming retain §25 semantics.

Safe gallery adds config-reference,config-reference-long (2000 synthetic raw
comments),config-reference-error,config-reference-loading,config-reference-dirty
and players-reference-ip-recovery (synthetic ::1). Prior presets retained. Optional
Config callbacks perform in-memory draft/save/discard/export/cancel only; no file
chooser/filesystem/process/network/OS clipboard. User explicitly defers native
GUI testing for this unit: headless structure/function is not a capture/visual
PASS. Current source/gate/preservation receipts are `config-redesign-*`.

## 27. Backup navigation and compact application polish

This section supersedes earlier presentation references to a separate Servers
**Velocity Proxy** or **Import** action, a card Console icon, card Restart on
stopped servers, the Config/Files/Settings subtitles removed below, and the
persistent Logs truncation notice. It adds no dependencies.

- `ServersModel.open-server(id)` still opens Console from the card body.
  `open-server-settings(id)` carries only the target ID; Rust resolves grounded
  `config::Identity` off the UI thread and opens the selected server through the
  ordinary tab and details controllers (`config`, or `velocity` for a proxy).
  The selection is kept stable during the read. Latest open intent, source
  screen revision and ID, directory epoch, server publication revision, quit,
  restore warning, backup/provision/draft/navigation guards all gate delivery.
  `Nav.show-screen(screen)` and read-only `screen-revision` record production
  page transitions including ABA; fixtures may still assign `current-screen`.
  `ServersModel.begin-list-confirmation(kind)` synchronously opens Restart or
  Delete and advances `list-confirm-revision`; `list-confirm-delete` and
  `list-confirm-restart` expose the current modal. A newer confirmation
  permanently supersedes a pending Gear intent even after Cancel. A current
  list/dashboard confirmation blocks new opens; the actual dashboard action
  controller also revokes Gear on admission.
  `ServerView.type-resolved` marks a real identity that an initial or stale
  card snapshot must not overwrite. Editor/Config discard tickets preserve
  the `server-settings` intent. The card's `manage` ID now dispatches only to
  settings; card `restart` mounts for running only and still confirms before
  dispatch. The dashboard Restart UI is unchanged.
- `WizardModel.pick-import()` and `import-picking` use the existing archive
  picker directly from a ready Wizard. Cancel keeps the draft and route.
  Results require the same Wizard generation, picker ticket, screen revision,
  committed directory epoch and current visibility/modal/quit/job admission.
  Desktop invokes `WizardModel.suspend-import-picker()` synchronously on
  successful tray hide; it retires only that picker and resets its spinner.
  Returning visibility never resurrects the ticket. A path opens
  the existing review without reading it, auto-inspecting or installing; Inspect
  remains explicitly offline and Install still requires its own EULA. The
  Wizard-origin review sets `ImportModel.from-wizard`; Back retires pending
  picker/inspection work and returns to that draft if its generation and
  directory epoch still match. Direct `ImportModel.open()` / Back and supported
  pack formats (including full-server-backup rejection) are unchanged.
- `Icons.core(kind)` now provides ten user-supplied core SVGs (ZincMC rebrand,
  see §28) and a server fallback. The model values and
  selection order are unchanged. Targets: `WizardScreen::import-server|core`,
  `WizardCombo::core-glyph|option-glyph`, `ServerScreen::badge-icon|badge-label`.
- Servers settings owns `SettingsModel.require-64px-server-icons` (draft)
  and `committed-require-64px-server-icons` (persisted projection; write in
  production only on load/save/discard). `require_64px_server_icons` defaults
  to true, including old JSON without the key. Persistence uses the ordinary
  atomic Settings transaction and preserves unknown keys. On a change,
  `server-icon-policy-changed()` reapplies the committed policy to card display.
  The Config chooser and path import use the same bounded PNG validation
  and byte-preserving replace, with the committed policy serialized against
  the write. Both card and Config preview ignore non-64×64 PNGs while strict,
  without deleting or changing their bytes; they return when relaxed. Relaxing
  does not relax the bounded static PNG profile: signature, chunk names/order/
  cardinality, color-dependent header/palette/transparency, continuous IDAT,
  per-chunk CRC, exact terminal IEND, standard metadata envelopes (including
  pHYs; the iTXt method is ignored for uncompressed text) and bounded pixel
  decode/allocation. The row decoder runs with Adler-32 checking enabled, but
  output-row completion does not guarantee validation of the full IDAT zlib
  remainder or Adler-32 trailer. Animation and unknown critical chunks are
  rejected; private ancillary payloads are opaque and embedded
  profiles/Exif are not exhaustively interpreted. The installed PNG is never
  resized or converted. Display-only thumbnails keep aspect and
  alpha, never upscale, and fit within 96×96; strict rejects non-64×64 before
  allocating a raster. Cards share thumbnail pixel buffers with the cache,
  limited to 256 icons and 2 MiB per card snapshot (remaining cards get the
  normal glyph). One refresh runs through UI delivery with at most one queued
  rerun, so replacement can only briefly hold the previous bounded snapshot
  as well. Config caption is size-neutral. Choose PNG and Import icon share
  a short policy-aware accessible description and a passive hover/focus hint
  clamped inside the Config scrollport. It does not consume input or layout.
  Config retains the first physical directory handle from admission into scope.
  Unix loads metadata, properties and the existing icon relative to that same
  descriptor, even if the configured pathname is temporarily substituted.
  For icon import, chooser and explicit path compare it after selection,
  under reservation and immediately before mutation. Unix stages and renames
  the icon relative to that descriptor; even a swap after the final comparison
  cannot redirect the icon write to the substitute directory. Windows checks
  file IDs and holds non-delete-sharing handles on the canonical directory chain
  during path-based Config reads and icon staging/publication. These temporary
  pins request FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES: attributes-only
  handles do not enforce the intended delete-sharing exclusion. Every ancestor
  must permit listing; an incompatible existing DELETE handle refuses Config
  reads/icon staging before child-file IO. There is no weaker-access fallback.
  DirectoryId's long-lived attributes-only handle remains an identity capability,
   not a rename lock; this does not promise that an ancestor can be renamed while
   its descendant identity handle remains open. DELETE access and namespace
   rename eligibility are separate Windows checks. Native regressions directly
   require DELETE-open success before/after pins (retaining the same Target) and
   exact SHARING_VIOLATION while pinned, independently at leaf and ancestor.
   Pinned rename rejection is additional coverage, not the sharing proof.
   Positive rename controls run separately with ALL retained handles closed.
   Child icon staging/publication/reread is also a separate test, so a sharing/
   rename assertion cannot short-circuit it. CI requires all six exact test
   names and emits phase-labelled output. Fail-closed pin conflicts and rejection
   of substituted directories remain covered. Native execution is not verified
   by Linux formatting/source checks.
  The descriptor-bound write guarantee is for icon
  import only; ordinary Config Save of `server.properties` retains its
  existing path-based write.
  Windows namespace/remount behavior and native OS dialogs are not covered by
  Linux tests. On all platforms the final comparison and publication are not
  a leaf-level CAS against arbitrary concurrent external writers; Unix can
  still finish against the originally admitted directory if it is renamed
  in that last interval. The application reservation still serializes its
  own conflicting mutations.
- `BackupTracks::worlds|server` are dashboard tab segments in one centered
  42px track. Manual/automatic world selectors share 34px rows and a common
  vertical center for each checkbox and its name. Full-server Includes/Stop
  help and destructive warnings remain; the extra persistent privacy sentence
  was removed. No backup business rules changed.
- Config retains its Quick/Raw controls, MOTD/icon panel, actionable errors
  and export result/progress/warnings (including the artifact-only disclaimer
  in the export workflow). Files' 44px header centers title and actions.
  Settings keeps controls and removes tray/test-notification explanatory help;
  CurseForge help is “Required for CurseForge.” Logs retains the 600-source-line
  cap, truncation state, path and Copy behavior/context; no persistent notice.
- Headless test IDs and accessible names expose geometry and intent without
  new permanent AppWindow probes. `ui_gallery` is view-only, uses synthetic
  per-preset fixtures and never invokes a real picker, installs or copies to
  the host clipboard. Verify native layout independently at 940×620 and
  1280×820; source/headless geometry do not prove the rendered pixels.

## 28. BrassMC display brand and user core artwork (updated2026-11-29)

Display name is **BrassMC** in both languages. Additive root
`app-name:string` → Rust `get_app_name()` is constant `"BrassMC"`, mirrored by
permanent `AppWindow::probe-app-name` (accessible-label). Native `Window.title`
binds to it; `Window.icon` embeds `app/icons/icon.png` (approved improved Brass A). No callback,
route, existing property or test name was renamed. Slint 1.18.1 still uses
TestProbe, not unsupported `@testable`.

`ServersScreen::brand-logo` is a compact noninteractive 40×40 Image, contain,
pixelated, in the existing 48px header. Accessible label is `BrassMC logo` /
`Логотип BrassMC`; heading `Servers`, actions and card layout stay intact.
Native tray title/tooltip/open-menu labels, notification app name/test body,
new Linux autostart contents and distribution display metadata say BrassMC.
Tray lifecycle/generation, close-to-tray behavior and settings callbacks do
not change. Transparent `app/tray.argb` matches the approved A 64px PNG in
network-order ARGB; Windows/macOS retain straight-RGBA conversion.

`Icons.core(kind)` explicitly maps all ten IDs to unchanged embedded
`app/ui/brands/cores/<id>.svg`: bukkit, fabric, forge, neoforge, paper, purpur,
quilt, spigot, vanilla, velocity. Existing `UiIcon` applies theme ink to their
alpha; geometry (16px Wizard / 14px Server badge), labels, core order and fallback
stay unchanged. These are **user-provided resources**, not independently
authenticated official upstream/licensed assets. Source hashes/mapping and
redistribution limitation are recorded beside the assets; root `icons/` stays.

Canonical executable, Linux package/desktop/icon and collected release filenames
now use `brassmc`. Both legacy executables (`zincmc`, `mc-server-manager`) are adjacent-only compatibility
launcher (Unix exec preserves PID/signals); Windows's configured main launcher
is kept solely for the pinned WiX UpgradeCode, with canonical brassmc.exe included.
App ID, settings/server paths, autostart entry/Run value, export/backup formats,
Cargo/gettext domain, library and real GitHub/cache URLs stay stable. No user
data migration or merge occurs. NSIS separates old registry-key names from BrassMC display,
accepts exact MC Server Manager/ZincMC/BrassMC DisplayName under the same validated guard; MSI
upgrade identity remains tied to unchanged binary/app ID. Full policy and safe
gallery **1280×820 / 940×620** EN/RU, dark/light matrix:
[`brassmc-rebrand.md`](brassmc-rebrand.md). Gallery has no native tray; headless
asset/geometry checks are not visual/native tray PASS.

Review fixes: NSIS installerIcon is an independently configured absolute path.
Legacy .lnk cleanup is deliberately deferred without verified exact ownership;
ambiguous/foreign links are not deleted. Raw Windows PE icon/version resource
integration is **BLOCKED** without a supported local offline resource compiler.
These limitations are explicit in the linked rebrand policy, not Windows PASS.

### Purpur small-size follow-up

`Icons.core("purpur")` now embeds `brands/cores/purpur-small.svg` at the existing
Wizard selected/popup16px and dashboard badge14px slots. Only the user's
Purpur stroke-width changes1.8→6.0 in this derivative; all12 paths, transforms
and viewBox are retained. Both original copies and the other nine marks remain
unchanged. Manifest pins the derivative separately; no public UI property,
callback, core ID, label, geometry or theme-ink behavior changes.
New memory-only gallery presets: `wizard-purpur`, `dashboard-header-purpur`.
Raw resvg coverage/compositing checks are not a native visual PASS; repeat
the narrow matrix in the linked rebrand policy.

### Wizard Core popup selection versus hover

Only `WizardCombo` with `core-icons=true` uses separate row states: committed
selection (`current-value`) has an accent-tinted fill and a right-hand check;
hovered unselected rows have a neutral theme tint and no check. Hovering the
selected row keeps its selection paint/check. Core rows retain their button
label/action and expose `accessible-checkable=true`, with `accessible-checked`
bound only to the authoritative value. No model/callback/keyboard behavior,
core assets, other Wizard combos or other screens change.

`WizardCombo::option-row|option-label|option-check` are local element IDs.
`probe-option-state` is a hidden1px text probe in core popup rows only:
`core|selected/unselected|hover/rest|r,g,b` reflects the actual row fill.
It adds no public model property/@testable. Existing core/option glyph IDs and
16px geometry remain. Headless regression uses real pointer movement,
accessibility activation, Escape/Home/Down/Enter, and both themes/sizes.

### Wizard Core popup viewport bounds

The Core instance supplies local `WizardCombo.popup-viewport-y` and
`popup-viewport-height` from `WizardScreen::body`'s absolute top and **visible**
height, not its scrollable content height. These are presentation-only inputs,
not new public Rust/global model fields; all existing names stay fixed.
Core placement prefers below when the desired popup fits, otherwise uses the
roomier side above/below the live anchor. A 4px edge gap and 1px inset keep the
frame inside the visible form/window; the viewport budget is capped at eight
32px rows and reduced to whole rows when space is constrained. The popup frame
clips its own content, not the catalog: all ten rows remain in the ScrollView,
whose full content extent is explicit. Last-row reachability is tested with
real wheel input and activation at the scroll end. Non-Core combos keep their
previous positioning/height policy. Selection, hover, callbacks, keyboard
handlers, accessible labels/checked states, themes and icons are unchanged.

New local IDs: `WizardCombo::popup-frame`, `option-scroll`,
`probe-popup-geometry`. The hidden 1px probe format is
`host-x|host-y|frame-width|frame-height|visible-height|content-height|content-y|above/below`
(numbers in logical px). Origin is the **requested host-window placement**;
frame/viewport sizes and content offset come from actual bound elements.
Slint 1.18.1's public testing `absolute_position()` remains popup-local, not a
native popup-position introspector. The headless test measures actual frame/
Flickable geometry plus that origin, and verifies input hits/reachability.
No `@testable` or dependency change. A 940×500 headless stress case is below
the unchanged 940×620 production minimum, not a new supported window size.

### Zinc default, compact brand and Java results (2026-11-27)

Historical Zinc-default decision below is superseded by the2026-11-29 BrassMC
section at the end: new defaults are Paper; explicit Zinc/missing-field Dark stay.

This section supersedes the older Dark/default and visible Midnight descriptions
in §10. `services/theme.rs::IDS` is the eight **visible choices**, in order:
`zinc|dark|kanagawa-paper|catppuccin|gruvbox|tokyonight|nord|custom`.
Zinc uses dark green-neutral surfaces and the approved pixel artwork's exact
`#72b6a9` brand / `#90d3c5` accent; named Theme tokens remain the only runtime
palette API. Brand/wordmark use the existing UI font, not a new font resource.

`Settings::default`, Theme and the disconnected SettingsModel default to Zinc.
Deserializing an **existing file without a theme field** still yields Dark.
Explicit Dark, custom and other saved choices are unchanged. Persisted Midnight
is a supported **hidden legacy** choice: its original palette/id survive
preview, validation, Save and Discard; a hint explains why no visible tile is
checked. There is no automatic file rewrite/migration. Unknown IDs and invalid
custom colors keep the previous per-field Dark fallback. Custom Reset still
resets to the original Dark colors, not Zinc.

`ServersScreen::brand-logo` is40×40 (approved artwork itself unchanged),
`brand-name` is BrassMC inside the compact theme brand card, with no divider before the separate
`heading`/`count`. Header remains48px; all existing actions/callbacks/count
pluralization remain. The tray64×64 payload alone removes one blank source cell
on each edge before scaling, retaining a transparent gutter and enlarging
occupied bounds48→56px. Linux ARGB and native Windows/macOS straight RGBA carry
the same alpha; panel-chosen display size is not controlled by this change.

Settings Java is fixed open; its old disclosure ID is a read-only count heading.
`java-toolbar` is bounded
to34px and separate from `java-results`, a ListView capped at three60px rows.
Each `java-install` exposes the full previous multiline accessible label;
visible Java/vendor/source has stronger hierarchy over an elided path, whose
full value is also available through the row tooltip. No path data is truncated
in the model. Manual overrides, scan callbacks, modal guards and save ownership
are unchanged. New local IDs: `java-toolbar`, `java-heading`, `java-results`.

### Current-core version selection; no cross-core migration

`LaunchModel.custom-version-open` (Rust `get/set_custom_version_open`) is
presentation state, initially false and reset on `open-versions()` and `close()`.
`LaunchTab::custom-version-toggle` toggles the manual MC/Velocity input; hiding
it keeps the selected value. `version-input` exists only while expanded.
`version-options`, `loader-options` and `loader-input` keep their previous IDs
and callback semantics. Manual inputs independently resynchronize from the
controller after native edits. Local VersionCombo controls take read-only
model-value and dispatch selected(string) without assigning the displayed value;
both visible caption and accessible-value always read controller state. Thus
catalog selection followed by a manual MC edit clears the visible loader as
well as the controller loader. The shared ThemedComboBox is unchanged.
Velocity labels describe a proxy release, not Minecraft. Initial modal focus is
the safe Cancel action. Existing required confirmation, staging/admission,
generation/request/revision guards and failure preservation are unchanged.
Closed version dialogs reject version/loader callbacks; selecting the same
version does not unnecessarily discard its loader.

Wizard already presents and actually forwards MC/core/loader for Fabric, Quilt,
Forge and NeoForge. No duplicate picker or fictitious backend is added. New
fixture-only Gallery presets `wizard-forge|wizard-neoforge|wizard-quilt` make that
existing surface inspectable. Connected fixtures additionally verify each
loader catalog is keyed by the selected game version, game edits invalidate the
loader, and exact selected core/MC/loader reach the fake installation seam and
published fixture metadata. This does not claim live catalog or installer
verification.

Catalog membership/identifier syntax do not prove world/mod/plugin compatibility.
The existing same-core warning and confirmation remain; there is no new claim of
automatic world rollback or guaranteed downgrade compatibility. No cross-core
picker, metadata substitution or new conversion permission is exposed.
Spigot/Bukkit retain the backend's existing GetBukkit behavior, not an invented
BuildTools implementation or invented version URLs.

Wizard `core-help-text` now states in EN/RU that Spigot/CraftBukkit downloads a
prebuilt GetBukkit JAR, not a local BuildTools build, and availability depends
on the version. The same existing element ID exposes its real text via
accessible-label; no selection/download callback or backend behavior changes.
Pure resolution and actual localized markup tests cover the wording.

Changing the **type** of an existing server core remains unimplemented, not
fulfilled by this current-core version dialog. See
`docs/core-migration-feasibility.md` for source-based staging/admission/undo
findings, exact supported creation IDs and the durable no-data-loss design gate.
No new migration picker or callback is exposed. Proxy↔Minecraft remains excluded.

### Core-type publication safety checkpoint

**2026-11-28 practical contract supersedes the unconditional-CAS stop below.**
The user accepts the residual final-check/rename race with non-cooperating
external writers, and must stop external editors while changing cores.
The first real transition scope is Linux Paper↔Purpur, same Minecraft release,
direct JAR only (no loader, no proxy crossing). Isolated immutable runtime
generations retain previous metadata/runtime, never remove original artifacts
or user worlds/configs/mods/plugins/eula. Reservations block app Start/Delete/
backup/config operations. Repeated metadata/descriptor identity checks protect
normal stale completions; no unconditional filesystem CAS is claimed.
Post-publication sync/identity errors are applied/uncertain, never "unchanged".
Runtime recovery is not a world backup or a guarantee of plugin/world compatibility.

Implementation: `services/server/core_change.rs` / `core_change_view.rs` /
`core-change.slint`. `CoreChangeModel` is exported through AppWindow. The Launch
`change-core` action exists only for Paper/Purpur Minecraft servers and requires
stopped, ready, clean draft, not saving/applying. A separate async inspection
captures complete metadata SHA, exact parent/leaf directory identity and epoch.
There is no loader picker: this initial direct-JAR subset does not use loaders;
Minecraft remains explicitly unchanged. Current-core version changes remain
the separate existing action. Linux-only service fails closed elsewhere.

`CoreChangeModel`: open/loading/busy/applied/uncertain/can-restore/restoring,
acknowledged/external-acknowledged booleans; current/target/minecraft/error/
generation/details strings; show/select-core(string)/restore/confirm/cancel
callbacks. Kebab-case maps to snake_case. Target changes clear both consents.
Confirm requires both compatibility/own-backup and stopped-external-editor
acknowledgments; no Return/default destructive apply. Escape cancels preparation
or closes idle dialog. Root modal blocks underlying Launch/header/navigation.
Controller serial+route checks suppress stale inspection/completion; route
retarget sets cancellation. The detached worker owns its reservation through
download/cancel/commit, including blocking commit work; UI lifetime cannot
release an in-progress guard. Shutdown is checked during fetch and pre-commit.

Native preparation only resolves/downloads HTTPS Paper/Purpur direct JARs.
Tests inject Fetch and Faults; no installer, Java, catalog HTTP or server launch.
Only normalized relative original runtime paths are read; every ancestor is
opened no-follow under pinned descriptors, same mount, regular non-hardlinked
bounded files. Both old/new JARs have bounded archive/CRC/path validation.
Versioned `.zinc-core-<uuid>`0700 directories contain synced before.json,
after.json, previous.jar, target.jar and checksum receipt.json. Atomic publication
replaces only server.json through pinned directory FDs, after repeated identity,
epoch, metadata and complete generation checks. Original JAR and all user
world/config/mod/plugin/eula/properties files are never removed, moved or edited.
Unknown JSON extensions/unrelated metadata are retained. Same-core version
cleanup does not delete artifacts in these retained generation directories.

Prepared/failed/cancelled generations are deliberately retained, never blindly
cleaned after foreign replacement. The16-directory cap (including incomplete
prefix matches) bounds automatic accumulation; no automatic garbage collection.
This is **runtime history**, not a complete server/world backup.
Before the rename attempt failures are Not applied, with live metadata intact
unless an external writer changed it. At/after rename errors are conservative
Outcome.uncertain (candidate metadata is not asserted active); the UI does not
optimistically retarget the header. Both sync operations are still attempted.
Details preserve actual failure diagnostics. Start reopens/verifies the referenced
generation/receipt and synchronizes its directories before Java; corrupted or
missing history refuses Start. This verifies reopened state, not hardware
power-loss behavior or an unconditional external-writer CAS.

Restore previous runtime uses the retained validated previous.jar, makes another
immutable generation and performs the same guarded publication. No original
runtime is removed and no world/config rollback is performed. Reopen discovers
restoration from current metadata + history files; no volatile-only receipt.
No claim that Paper/Purpur plugins/configs/world data are compatible, that a JAR
bootstrap can never require further upstream downloads at first start, or that
runtime restore can undo later writes by a running server.

Safe Gallery `core-change` / `core-change-uncertain` presets display the actual
dialog with synthetic memory state only. Their Confirm explicitly refuses to
perform IO and never reports a fake successful migration. Real-controller
headless tests use temp fixtures and fake Fetch, not Gallery's inert callback.
No `@testable`; observable properties are the exported model and accessible
actions/labels (`CoreChangeDialog::paper|purpur|compatibility|external|apply|
restore|cancel|scroll`). Native GUI/capture remains a separate tester checkpoint.

### Zinc/icon2 visual scope (2026-11-28)

Historical artwork/default notes in this subsection are superseded by the final
BrassMC section; its runtime/core/UNCERTAIN semantics remain authoritative.

#### Review corrections (2026-11-28, supersede affected details below)

Inspection now returns an opaque process-local `PinnedDirectory`, not an
identity string: it owns actual parent AND leaf descriptors via Arc<ExactDirectory>.
Current, Session (under its mutex), Plan and worker retain those handles without
a gap; numeric dev/inode/mount values are only compared while the original
objects are held alive. No ticket is persisted/reconstructed across restart.
Reopen after restart requires new inspection. Platform mutation stays Linux-only.
Dropping/invalidating the UI releases only its owners; detached work keeps the
capability and reservation until it ends. No cleanup follows a replaced pathname.

`Nav.scope-invalidated()` is a new synchronous callback called by accepted
navigation events. `Nav.show-screen`, `ServerView.select-identity(id)` and
`ServerView.show-tab(tab)` invoke it before state mutation. Production server
open requests (including delayed settings opens), open/close and tab handlers
use this boundary; other page transitions use Nav.show-screen. Handlers are
not replaced by polling or property-change observers. Raw property setters
remain fixture/data APIs, not production navigation APIs.
The core controller increments its serial, clears consent scope/pinned Current
and invalidates the active PublicationTicket immediately. Rapid A→B→A is not
equivalent to no navigation. No 30ms safety timer remains.
An accepted same-tab Launch callback also retires consent before reopening its
draft; no-op property equality is not used as a session identity.

The ticket has atomic Pending→Invalidated versus Pending→Publishing transitions:
invalidation wins before the boundary and forbids publication, independent of
UI completion timing. Once Publishing wins, cancellation cannot promise rollback.
`CoreChangeModel.cancellation-late` (Rust cancellation_late) exposes that state
with a translated warning. Stale results never retarget a new selection, but a
completed disk publication still increments servers_revision and retains history.
The controller Drop retires its scope and refuses later callback resurrection.
Workers never lock the UI session across filesystem IO.

`Phase::FinalCheck` is after heavy generation/baseline checks; cancellation and
pm.check_admission run immediately before the atomic ticket boundary. Both
switch and restore use the same commit path. `Phase::Publishing` is a test seam
after that irreversible cancellation boundary; errors there are conservative
uncertainty, not an unchanged result. The accepted external filesystem-writer
race is unchanged and is not an unconditional CAS requirement.

Theme.edge remains the quiet decorative #4e5a68. Significant enabled control
outlines now use a separate derived `Theme.control-border`: neutral #7f8997 for
Zinc (≥3:1 against all four actual Zinc surfaces), otherwise the original edge.
It is not a new serialized palette/custom-settings field. Text/focus thresholds
remain≥4.5. Shared inputs/combos/checkbox outlines, local pickers, outlined buttons,
MOTD/command inputs and Wizard/Settings control boundaries use the token.
The editable file-content frame uses it too. Zinc's selected ThemeChoice uses
the steel accent against its selected fill; other themes retain their original
selected-border behavior.
Panels/dividers/cards keep their existing decorative edge. Nonpainting
ThemedLineEdit/ThemedComboBox::probe-control-paints expose actual outline/fill
bindings for headless contrast checks, not native visual evidence.
The real navigation regression checks share the existing single-initialization
Slint testing host (`production_bridge_headless_server_console_logs`), rather
than creating a second testing platform in the unit-test process.

Memory `core-change` and `core-change-uncertain` seed the dashboard as real Paper
identity (PAPER badge, Minecraft1.21.1, no loader/proxy, plugins semantics). The
modal source/Minecraft are populated from that same seeded dashboard state.
Confirm remains explicitly presentation-only; no production behavior changes.

Zinc ID/default and legacy/custom/light/dark semantics remain unchanged.
Zinc surfaces are now neutral cold charcoal171b20/1e2329/272d35/303843, quiet
decorative edge4e5a68, normal/dim text e4e8ee/adb8c5, muted brand b9c9c5,
steel accent abc0c8 and secondary d1bbc8. Semantic/focus contrast remains tested;
the decorative border is deliberately quieter, not the keyboard-focus token.
The Settings Zinc swatch and startup defaults match Rust. No typography,
wordmark/title, other palettes or shared control redesign.
The exact approved root program-icon2.png supplies all existing app/window/
tray/package/icon formats; no user input file is overwritten. Tray dimensions
64px and56px visible bounds are retained. Generated manifests/pixel/container
tests establish asset integrity, not a native visual PASS.

The subsequent implementation attempt first evaluates an exact-identity
publication requirement: replacing the existing `server.json` must not clobber
a different file installed by an external writer after the last check, even
while the app owns its stopped-server reservation. An advisory in-process
reservation is not a filesystem compare-and-swap.

No core/MC/loader migration controls may be exposed unless that publication
contract and durable history/reopen behavior are demonstrated by the actual
backend. An exchange followed by inspection/rollback is not fail-before-commit;
in-place metadata writes are not an atomic replacement. Tests of unsafe
candidate primitives are counterexamples, not evidence of a working migration.
See `docs/core-publication-blocker.md` for this exact safety checkpoint.

### Players presentation and font scope

Only the permanent “Disk lists only…” and “Vanilla cannot pardon IPv6…” text
blocks were removed from Players. Owner-unknown address labeling, errors,
confirmation of dangerous actions and stopped-only exact-IP recovery remain.
No Players service, IPv6 validation, parser or permissions changed.

No font chooser/default change is included. Local bundled resources contain only
the licensed DejaVu Sans Mono face; no Monocraft file or verified Monocraft
license was found in project artwork/font inputs. It is not offered as an
unavailable/fake choice. Separate font work requires the actual approved file
and a broader metrics/selection checkpoint; current CodeFont13px/20px-row
contracts and system UI font remain unchanged.

No @testable is introduced (Slint1.18.1); existing TestProbe/accessibility and
root mirrors remain. New Gallery settings fixture: `settings-java-long`
(24 long synthetic paths). Version Gallery callbacks are memory-only;
confirmation never downloads, installs, writes metadata or runs a server.
Native GUI checkpoint remains1280×820 and940×620 in EN/RU, independently from
headless structural/runtime tests.

### Separate typography stage: independent startup-only preferences

This section supersedes the earlier deferred-font note. The existing UI font
default remains the platform/system default; code remains DejaVu Sans Mono13px,
20px rows. Monocraft4.2.1 is optional, never a new default. Only unmodified
official Regular/Bold faces from the user-approved local release are embedded.
Full independent OFL-1.1 attribution/license is bundled and readable inside the
product; it does not relicense the GPL application. DejaVu bytes/license remain.

Persisted `Settings.ui_font` / `code_font` (Slint `SettingsModel.ui-font` /
`code-font`) are stable IDs. UI choices: `system|dejavu|monocraft`; code choices:
`dejavu|monocraft`. Code deliberately does not offer an unpredictable system
monospace alias. Missing fields use `system` / `dejavu`. Unknown saved strings
are preserved by unrelated Save and round-trip but resolve to these defaults,
with a visible fallback hint. Malformed non-string font fields independently
fall back without dropping other settings. Arbitrary family names/file paths
are never passed from saved input to native font lookup or an OS command.

`SettingsModel.select-font(string kind,string id)`, kind `ui|code`, accepts only
the corresponding allowlist, only during the same editable draft session as
other Settings actions. It marks dirty/revision and changes preview samples,
not active application typography. `show-fonts` defaults false for disconnected
legacy presentation fixtures; the real `filter()` enables it for all/fonts and
EN/RU typography search terms. Fonts is the seventh sidebar category immediately
after Notifications; there is no Fonts action in the header.
`font-licenses` is constant legal text, not user data. The inline license
heading/text is fixed open, read-only and does not mark the draft dirty.

Save / Save and leave use the existing atomic complete Settings pipeline.
Stay retains the draft; Discard restores the committed choices. Save completion
does not overwrite newer font edits, under the existing revision guard.
Both previews explicitly state that Save **and restart** is required; there is
no claim of live global font switching. Preview includes English, full sample
Russian including Ё/ё, digits and code symbols. The explicit system sample uses
the backend's platform fallback instead of inheriting an already-running
Monocraft Window; its metrics are compared with a separate default Window in
the headless regression. The actual `FontSample::sample` in Settings also has a
read-only `FontSample::metrics-probe`, anchored at x/y0 inside its visible frame:
`ascent;descent;preferred-width;preferred-height` in logical pixels, all read from
that same production Text. Fields use Slint's current locale decimal separator
(EN dot / RU comma); semicolons remain the delimiter. The headless test selects System inside an already
active Monocraft Window, compares the actual sample's text/width-matched metrics
with a separate default Window, and requires switching the actual preview to
Monocraft to produce different metrics. This is shaping evidence, not native
rasterization or proof of the exact platform fallback face on other backends.

`font_view::apply_startup(&AppWindow, ui_id, code_id) -> bool` resolves IDs through
`services::fonts`, rejects visible/already-initialized windows and sets the
`Typography` global once before the first show. `run()` captures the persisted
choices before moving Settings into Core and invokes this same helper before
connecting/showing UI. Gallery invokes it only at a fresh process/window start.
Settings preview/Save/Discard never calls it, preserving live native
selection/history, cached console widths and viewport state.

`Typography` runtime fields: initialized(bool), ui-id/code-id(string defaults
system/dejavu), ui-family/code-family(string defaults empty/DejaVu Sans Mono).
Window.default-font-family reads ui-family. Existing CodeFont.family reads
code-family, so Console/Logs, CodeEditor, raw properties, commands/code-like
paths share the independent code preference. CodeFont size13px and row-height20px
are unchanged. Monocraft's verified97/1080 em leading is included in the
line-height factor using the actual resolved font's ascent/descent. Native
editor height/caret and retained Console/Logs selection/scroll/copy tests gate
the integral row; Rust pagination/anchor constants remain20, not guessed from
the nominal point size.

Root out mirrors: `applied-ui-font` / `applied-code-font` (normalized runtime IDs),
with `AppWindow::probe-applied-ui-font|probe-applied-code-font`. These deliberately
stay unchanged after Save until restart. New Settings ids:
`category-fonts`, `font-ui-system|font-ui-dejavu|font-ui-monocraft`,
`font-code-dejavu|font-code-monocraft`, `font-ui-preview|font-code-preview`,
`font-licenses`. New `ConsolePageView::metrics-probe` is read-only:
`page-rows;actual-native-preferred-height;requested-family`; it does not shape
extra text or inspect private selection offsets. It is anchored at x/y0 instead
of the tall page's auto-centered position so the top-of-page viewport can
discover it without changing native input/render/selection. No @testable in1.18.1.

Distributed root LICENSE retains the frozen GPL prefix and existing complete
icon/DejaVu notices byte-for-byte, followed by a separated Monocraft heading and
the full canonical `app/ui/fonts/Monocraft-OFL.txt`. Strict packaging composition
requires this exact complete suffix (newline-only checkout normalization), not
a prefix match or ignored trailing text. Staging preserves source bytes and
checks canonical OFL; missing copyright, altered/truncated OFL and extra tails
are rejected. Acquisition URLs/hashes are provenance in THIRD_PARTY_NOTICES,
not permission for this stage to download.

Safe new Gallery presets: `settings-fonts`, `fonts-ui-monocraft`,
`fonts-ui-dejavu`, `fonts-both-monocraft`, `fonts-code-monocraft`,
`fonts-logs-monocraft`, `fonts-editor-monocraft`. The entrypoint applies only their
allowlisted startup choices; synthetic Save/Discard mutate memory only.
Font choice controls never download, scan/install fonts, open a native chooser,
modify the OS clipboard or activate a saved font live.

Bundled cmap/hmtx checks cover Russian alphabet, Latin/digits/preview symbols.
Arbitrary CJK/emoji/script coverage or equal advances for platform fallback
glyphs are not promised. Native rasterization/visual acceptance on both sizes,
including optional UI monospace choices, remains a separate GUI checkpoint.

## 29. BrassMC / Kanagawa Paper defaults (2026-11-29)

Effective branding/default override for historical Zinc/icon2 notes above:
`app-name`/probe/title = **BrassMC**, logo a11y `BrassMC logo` /
`Логотип BrassMC`. Existing kebab/snake names, callbacks, routes, IDs and core/
UNCERTAIN semantics do not change. App/window/header/tray/installer assets are
generated from exact improved A `app/icons/approved-brass-a.png`; original
author assets/history are retained. Tray64px/occupied56px; header40px contain.

New Settings, disconnected SettingsModel.theme and Theme.theme-id default to
`kanagawa-paper` with the existing ten Paper colors from services/theme.rs.
Kanagawa swatch is first; Zinc remains an option with its ID/colors. Explicit
saved themes/custom fields/unknown extension keys are not overwritten.
Missing-theme legacy files retain the previous explicit Dark compatibility;
unknown saved ID→Dark and custom fallback/reset behavior remain unchanged.
Derived Theme.control-border is #92968f for Paper, #7f8997 for Zinc, otherwise
edge. This strengthens significant Paper control boundaries without persisting
new colors or changing other palettes. Shared probe-control-paints tests use
actual outline/fill bindings; no property @testable is added in Slint1.18.1.

Canonical binary/package/artifacts are brassmc. zincmc/mc-server-manager remain
adjacent-only aliases; technical paths/app/registry/MSI/format/real URL identities
are stable. No settings/file migration, network, production runtime or GUI
operation is part of this rebrand. See [compatibility, Windows resource block
and safe synthetic gallery matrix](brassmc-rebrand.md), EN/RU1280×820/940×620.
Native GUI/tray/installer/PE-resource acceptance is not established by headless
tests. The known BrassMC GitHub name collision is explicitly user-accepted,
not a claim of trademark clearance or a renamed remote.

## 30. Catalog paging, installed filtering and desktop follow-up (2026-12-04)

Additive Slint1.18.1 kebab-case ↔ Rust snake_case names; no existing callback,
row identity, test name, server/backup format or persisted technical path renamed.
No @testable; `FileAction::probe-focus` / `ActionButton::probe-focus` expose
`focused|unfocused` through the existing hidden accessibility TestProbe seam.

- Settings removes the1120px centered content ceiling. Both edges use16px safe
  gutters; categories/controls retain compact heights and the content scrollport.
  Iconless FileAction captions have equal8px horizontal insets (font choices).
  Header brand content explicitly occupies the48px holder height; approved artwork
  bytes are unchanged. ZIP rename is30px icon-only pencil with localized target
  label/hint; confirmation and service callbacks remain unchanged. Restore world
  placeholder is “Select a world” / “Выберите мир”, never an implicit target.
  Seed/copy share34px centers and the11px settings label gutter.
- `InstalledMod.hidden:bool` is a presentation projection, not deletion.
  `ModsModel.installed` retains the complete authoritative keyed model.
  `installed-query:string`, `visible-count:int`,
  `installed-query-edited(string)`, `select-visible()` are additive. Filtering is
  local Unicode lowercase with sharp-S/final-sigma folds; canonical Unicode
  normalization/full Unicode casefold is not claimed. Query is bounded1000 chars.
  Filtering clears hidden selections (clearing does not reselect them). Selection
  count and batch confirmations refer only to visible names. Single toggle,
  update/delete admission and stale select-row callbacks independently reject
  hidden names; refresh retains existing verified-artifact identity checks and
  reapplies the projection without replacing the source VecModel. Select-visible
  toggles exactly the visible verified set. Search controls are blocked in a
  confirmation/busy scope; accepted server/directory epoch guards are unchanged.
- Inline gallery width is the entire results grid; it follows both cards in its
  row and shifts subsequent rows once, for one/two columns and odd result counts.
  `viewer-index:int=-1`, `view-image(string key,int index)`, `close-viewer()` open
  a full-**application-window** overlay, never OS fullscreen/window resize.
  Controller requires current source-qualified project key/revision/scope and a
  successful decoded gallery image. Viewer reuses that existing≤512px thumbnail;
  it does not fetch a high-resolution original or allocate another decoded raster.
  Escape/close and left/right navigation retain modal keyboard confinement.
  Search reset, expand/collapse, suspend/close retire the viewer; stale keys fail.
  Existing six-image, bounded image decoder/semaphore/cache remain the media path.
  Native catalog image fetch now allows only HTTPS cdn.modrinth.com,
  media.forgecdn.net,mediafilez.forgecdn.net, without credentials/nondefault port,
  proxy or redirects; DNS must return only public addresses and is pinned into
  the request client. Unsupported CDNs fail closed. Fake dependencies bypass only
  external IO and supply synthetic bounded bytes. Artifact policy is unchanged.
- `Settings.mods_page_size:usize` defaults20 for old JSON; allowed10|20|40|50.
  Load independently normalizes an invalid value/type for this additive field
  to20, preserving every other valid setting and unknown extension. It does
  not repair unrelated invalid fields/truncated JSON or write anything on load.
  `SettingsModel.mods-page-size:string` is the ordinary atomic Save/Discard draft.
  Invalid values fail complete validation; unknown JSON extensions still roundtrip.
  Mods reads the committed Core settings, never a live Settings draft. Page-size
  changes reset to page0; no dependency or service-call policy changes.
- `ModsModel.page-index:int` is zero-based; `page-size:int`, `page-count:string`
  (`?` means unknown, not an invented total), `has-next:bool`, `capped:bool`,
  `change-page(int)` are controller projections/intents. Next/previous operate
  adjacent pages only, disallow pending/busy/invalid boundaries and preserve
  query/provider/MC/core/server and Installed selection. Query/source/MC/server/
  committed page-size changes reset offset. Page+size are in revision completion
  checks; normal cancellation, hide/modal/ABA/server epoch guards still apply.
  Errors preserve previous-page reachability and never install anything.
  Modrinth requests `offset=page*limit`,limit≤100, preserving empty-query downloads
  browsing/facets and query relevance. `total_hits` supplies real page counts.
  CurseForge requests `index`,pageSize≤50,index+pageSize≤10000 with game/class/
  version/loader filters; response pagination index/pageSize/resultCount/totalCount
  are validated. Representable whole pages cap at10000; larger total is labelled,
  not claimed fully browsable. Missing totals remain unknown; a full page permits
  a guarded next request. Duplicate source-qualified IDs are removed per page.
- `open-project(string key)` admits only a current result, not row position.
  Title/icon are plain, non-underlined, keyboard/accessibility buttons with
  localized “Open in browser” hints. Native opener receives one argv URL on a
  blocking worker, never shell interpolation. HTTPS exact modrinth.com project/
  mod/plugin routes or curseforge.com/www.curseforge.com Minecraft mc-mods/
  bukkit-plugins routes only; credentials/ports/query/fragment/escaping/traversal/
  untrusted domains rejected. Provider must match result source. Tests inject
  a recorder, never a browser. Once admitted to OS opening, cancellation cannot
  undo an external browser already consuming argv.
  The injected argv opener's result returns to the UI event loop. Failure
  (including worker join failure) reports a fixed localized “Could not open
  project in browser”, never raw OS error/path/argv. Server generation, directory
  epoch, visibility/route, search revision, exact current project and latest
  browser request ticket gate delivery; stale/closed/ABA results are ignored.
- Shared `ButtonInput.pointer-serial` is presentation-only; pointer activation
  retires custom-button keyboard admission, including a DIFFERENT old focus owner.
  FileAction/ActionButton/IconButton/DashboardTab, theme choices, Wizard controls,
  server cards and themed checkbox retain their natural logical Tab anchor where
  they previously used one, but no retained pointer focus ring or Space/Return
  repetition. `keyboard-armed` prevents deferred focus notifications rearming the
  click. Real Tab records the current serial and restores visible focus/activation;
  explicit accessibility activation remains intentional. FileAction, ActionButton
  and IconButton synchronously admit explicit programmatic focus handoffs too
  (initial safe modal action and restored opener); their own pointer-anchor focus
  is immediately retired before dispatching the click. No deferred observer is
  needed to establish a modal's initial keyboard admission. ConfigSwitch/MOTD and
  focus-on-activate=false keep their editor-preserving behavior. Selection/checking
  is independent. Inputs/native widgets, combo semantics and explicit modal/editor/
  command focus handoffs are not globally blurred or intercepted. Focus probes
  report effective keyboard focus, not merely a retained logical Tab anchor.
- Tray derivative crops the exact approved16px image only to its proven occupied
  square(2..13 each axis), preserving every nontransparent source pixel; resamples
  premultiplied then stores straight RGBA/network-order ARGB. Occupied64px canvas
  now64px, previously56px. No matte/redraw/approved-source edit. Native host panel
  still owns display scale; Linux/Windows/macOS rendering is NOT visually tested.

Safe checkpoints use existing Settings fonts/interface, plugins-reference-long,
Backups/world settings and Servers fixtures. Headless matrix targets940×620,
1280×820,1600×1030 EN/RU/dark/light/system/Monocraft. Actual native captures and
independent visual review are still required; source/geometry is not a visual PASS.

## 31. Bounded screenshot detail and small-control motion (2026-12-09)

Release/workspace version remains **2.1.0**. No dependency/lockfile, persisted
setting, server metadata, memory validation rule, service measurement/history,
public model property or callback was removed/renamed. All new state is
presentation-only. No real server, user configuration or native desktop service
is needed by the added regressions.

### Motion and controlled switches

`Motion` is re-exported by AppWindow: `reduced: bool` (`get_reduced` /
`set_reduced`, default false), and derived `quick/gentle/meter: duration`
(110/160/180ms, all zero when reduced). This is a host/test opt-out, **not**
a new persisted preference and **not automatically wired to an OS reduced-motion
setting**. That platform integration remains an explicit limitation.

ConfigSwitch still accepts `checked` and emits `toggled(bool)`; no local boolean
copy. Track40×24, circular light thumb18×18,34px interaction row and44px compact
width. Thumb travel and track color animate; keyboard focus, accessible checked
state and callbacks are immediate. Bright track colors are darkened for the
light thumb, with contrast-derived neutral/active outlines. Theme colors/data
are not rewritten. DashboardTab selected fill/ink and semantic state stay
instantaneous (avoids transient text-contrast failures); only a small selection
cue fades. Existing server-card hover and console suggestion fade use the same
motion tokens. No delayed activation, focus animation or animated layout/input.
`mods_ui.rs` follows this shared design, not the old38px track assertion: at both
940×620/1280×820 and EN/RU it requires the unchanged44×34 compact hitbox,40×24
track at(2,5),18×18 thumb with3px insets throughout its animated travel, and a
contained44×28 keyboard ring. The48px installed row,32px artwork and non-overlap
of switch/artwork/title/update/delete remain checked. Synthetic callbacks verify
exact filename/desired-state intent, controlled checked state, native Backtab/
Space/Return and disabled selection/busy guards without a controller or IO.
These updated assertions are **NOT RUN** locally under the OOM restriction.

### Dropdown frames and memory editing

ThemedComboBox, Launch VersionCombo, ModsSelect and WizardCombo share a complete
8px rounded1px frame (`DropdownSurface`) with6px scrollport inset. Frame color
falls back to contrasting theme ink when the decorative control-border is weak.
Rows retain32px sizing, a selected outline and independent hover/keyboard focus.
Fade is110ms, without moving/scaling the hitboxes. Bounded scrolling, Home/End/
arrows, Return/Space, Escape, Tab and explicit click-outside dismissal remain;
keyboard selection reveals its row. Wizard Core retains its existing
viewport-aware above/below geometry; its budget now includes the6px inset.
`outlined-popup` remains live/public for compatibility (Worlds difficulty uses
it): false/default gives the standard1px frame, true emphasizes that same rounded
frame at2px, within the same6px inset. Every shared popup stays framed.
ThemedComboBox adds opt-in `icon-only: bool` (default false).

CI scope/geometry correction on `ui-motion-ci`: enclosing `choose/expand/key`
functions no longer read/write `options.content-y/visible-height` or
`option-scroll` descendants. A PopupWindow is lowered into a separate component;
only its own keyboard handler/rows access its ScrollView. The popup-local
`reveal(index)` uses native viewport/content measurements and clamps the offset
to `[min(0, visible-height - content-height), 0]`. Home/End/arrows request a reveal
even if the selected value did not change (e.g. Home after manual wheel scroll).
Chosen-row initialization/change and popup-open/geometry changes keep the
selected row visible on first show/reopen/resize, without moving focus or
introducing a timer. Selection callbacks and Tab/Backtab/Escape/Return routing
are unchanged. Named `ThemedComboBox::option-row` / `VersionCombo::option-row`
ids are additive; the other stable popup ids remain.

`ThemedRamEdit` combines a native themed input with a34px preset arrow.
Its inherited string `text`, `enabled`, `edited(string)`, `show-presets` (default true)
and `popup-dismissal` are view-local. ThemedLineEdit adds `trailing-inset:length`
(default0px); only the visible preset reserves38px, leaving all other input
geometry unchanged.
The RAM arrow has explicit34px width/height and no redundant `max-width`
declaration: the explicit size fixes its geometry without the Slint CI error
from simultaneously specifying width and max-width on the same instance.
Presets are512/1024/2048/3072/4096/6144/8192/12288/16384 **MB**; choosing one emits
one edit. Arbitrary saved/typed strings are never rounded, normalized to a preset,
clamped to available hardware or replaced with a default. Existing Rust
validators remain the sole Save/creation admission (including min/max relation).
It is used for min/max in Launch, Settings defaults, Wizard and Import.
Existing outer min/max ids, accessible labels, model strings and callbacks remain.
RAM keyboard order is native MB text → its preset arrow → the next control;
both stops remain reachable. `app_redesign_ui.rs` accounts for both Import RAM
stops after the long-summary scroll at940×620/1280×820, RU/EN, dark/light. It
requires exact Ctrl+A replacement with non-preset values before/after keyboard
preset selection, peer/model consistency, Backtab to native text, Escape to the
preset anchor, distinct accessibility SetValue and forward Tab to EULA. Wrapper,
native input and arrow must fit the real viewport. These updated assertions are
**NOT RUN** locally under the OOM restriction; no runtime/visual PASS is claimed.
`wizard_redesign_ui.rs` uses the same two-stop RAM order. After revealing/clicking
the manual-Java disclosure, focus traversal uses ONLY native keyboard input and
non-scrolling `focused_element` lookups (public edit actions separately restore
drafts): Java → min text → min preset → max text
→ max preset → EULA → Create. It asserts exact non-preset MB edits, peer/model
consistency, Home/Down/Return preset selection, editable text after Backtab,
Shift+Tab/Backtab through max text/min preset/min text/Java, and full native/preset
frames inside the real viewport. EULA is toggled/restored by Space; all RAM/Java/
consent drafts and Java disclosure/touched state are restored between scenarios.
The later pointer-consent phase explicitly clicks native max text, preserves its
focus on EULA click, then traverses max preset before EULA. Busy also blocks both
RAM arrows. EN/RU, dark/light and both sizes remain; these updated assertions are
**NOT RUN** locally. No production focus, animation, callback or ID changes.
`Field::input` and `LaunchField::input` ids remain, including for RAM. The optional
RAM control inherits ThemedLineEdit; the native input remains
`ThemedLineEdit::input`, and its arrow is `ThemedRamEdit::presets`. Other fields
disable the preset/trailing inset and retain ordinary native editing, including
password masking (a hidden preset never receives a secret field's text).
Settings exit and Launch command modal dismissal
tokens reach these popups; disabling also closes them. No new `@testable`:
the pinned version's existing TestProbe convention remains authoritative.

Launch header has the same18px right gutter as its scroll content, aligning Save
with the grouped cards rather than the scrollbar lane.

### Exact CPU/RAM readings, short cosmetic transitions

The actual mechanism is `services/server/process.rs`'s existing roughly1s
metrics sampling, `console_stats.rs`'s guarded selected projection, then four
`console-stats.slint::Meter` widths formerly bound directly to each new percent.
There is no time-series chart in these four controls. Sampling, hidden-window
policy, source values, cache age/session/root guards, labels and units are
unchanged; no smoothing/filter is applied to measurements.

Only a private clamped `displayed-percent` eases monotonically for180ms between
targets, with no overshoot or continuous oscillator. The thin exact target marker
and native accessible text update immediately; animated intermediate fill is
not a reported sample. Unknown/stopped targets disappear immediately. An identity
change clears the old cosmetic fill before a one-shot1ms identity handoff, rather
than interpolating A's usage under B's label. No new sampler, history, heap-sized
projection, per-sample timer or change to scrollbars/progress indicators.
TestProbe `Meter::sample-probe` contains `raw-percent;displayed-percent;known|unknown`;
existing `geometry-probe` observes the actual animated width.

### Screenshot detail, ceilings and memory

Mods/Plugins gallery and viewer now share bounded **1600px longest-edge** pixels,
not512px decoded previews. Original/raw catalog URLs are preferred (with one
bounded optimized/thumbnail fallback). Images at or below1600 retain source
resolution; larger ones downscale proportionally. The viewer reuses these pixels
without another request/decode. It is **not** an unlimited original-resolution or
zoom/pan viewer; a small source/fallback cannot gain missing detail.

Unchanged transport protection:4MiB encoded response cap (including streamed
unknown-length responses), trusted CDN allowlist, HTTPS/no credentials or
explicit ports, public-address pinned DNS, no proxy/redirect, timeouts. Output
edge0 or above1600 is rejected; the encoded cap is also enforced at the decoder
entry/test seam. Shared Files source guards remain8192 per axis,16,777,216 pixels,
128MiB decoder allocation limit, and the existing SVG resource/complexity guards.
The higher *output* ceiling does not bypass source decompression-bomb admission.

At most6 gallery images,3 admitted network futures, **one** source decode/resize
or gallery pixel-buffer copy per ModsController. Following the review, admission
is split without adding another decoder:

- `image_slots=6`: bounded encoded-body residency, acquired before HTTP; the
  permit follows bytes through pending decode and into its blocking closure.
  Cache hits need no body/download slot.
- `media_slots=3`: **transport only**, released immediately after the injected/
  production fetch completes, including errors, BEFORE waiting for decoding.
  Slow source decoding no longer holds all network permits hostage.
- `icon_decode_lane=1` and `gallery_decode_lane=1`: class lanes acquired BEFORE
  the common gate. The icon lane includes local JAR icons; the gallery lane
  includes source decode AND cached/uncached Slint pixel-buffer preparation.
  Only one head per class can join the common FIFO. Several gallery jobs cannot
  all enqueue ahead of the next icon. This is bounded class fairness, **not**
  hard icon priority, a new small-image decoder pool or preemption. Only after
  an icon head reaches the common FIFO can it have at most one gallery head
  ahead of it; this is NOT an end-to-end icon latency or residency guarantee.
- `decode_slots=1`: the actual shared heavy-memory gate across BOTH classes,
  local icons and pixel copies. Class+common permits are owned INSIDE blocking
  work until actual completion, including after caller cancellation. Cache-hit
  pixel preparation also obtains them before spawning, not afterwards.

**Deliberate remaining tradeoff:** the six residency slots are shared, with no
reserved icon quota. Gallery requests can occupy all six before a remote icon
gets to its icon lane, so that icon may wait even with a free transport permit.
Concretely, a cache-miss128px icon arriving after six gallery bodies have obtained
residency must wait BEFORE its HTTP request/icon-lane admission; the three network
permits may all be free. A cached gallery copy uses no remote-body slot but still
occupies the single heavy gate. Releasing transport therefore does not guarantee
that a new icon can start or that a local icon can decode immediately.
Local icons do not need a remote-body slot, but share the same nonpreemptive
heavy gate: a gallery decode/pixel copy can still delay local icons; a local
JAR read/decode can conversely delay gallery work. The icon lane itself is FIFO,
including local jobs. Class interleaving does not remove those upstream waits
and provides no wall-clock completion bound or full icon priority. The current
step intentionally keeps this memory/latency compromise rather than introducing
a second potentially128MiB decoder, extra residency memory or a more complex
priority/reservation scheduler. This common gate remains per ModsController,
not a process-wide limiter for Worlds/Files/renderers.
There is no production millisecond/second ceiling on these queue/decode/IO waits:
HTTP timeouts do not bound semaphore waits or an already admitted blocking job,
and cancellation does not preempt that job. The5s/15s fixture timeouts below are
test-failure deadlines, NOT an icon-latency SLA. The fairness regression concerns
an already admitted icon head, not priority before residency admission.

Queued futures retain only bounded encoded bodies/cache references; cancellation
drops unadmitted waiters and their tokens. Production batch/scope cancellation
still uses the existing outer cancellation future. Visibility/epoch/batch tokens
are rechecked after admissions, before blocking work; failure paths release the
same RAII tokens. No second128MiB decoder is introduced for128px icons: their
small OUTPUT edge says nothing about the accepted SOURCE's decode allocation.
Cancellation/epoch/visibility gates are rechecked
after download, after decoder admission and after decode; stale server/query/
gallery generations still gate publication. Pixel-buffer allocation/copy for the
larger gallery also happens in blocking work. The UI completion only transfers
prepared buffers into Slint Images. Existing cache key includes URL+edge,
cache≤256 entries **and**64MiB; failure cache/retry behavior is unchanged.

Per output≤1600²×4=10,240,000 bytes (~9.77MiB); six worst-case square images
≤61,440,000 bytes (~58.59MiB) in the model/prepared gallery. The decoded cache and
Slint model buffers are distinct allocations; cache eviction cannot free pixels
still retained by a model or in-flight result. Add cache64MiB, at most6 encoded
bodies including active downloads/detached workers (6×4MiB=24MiB, formerly at most
3×4MiB=12MiB while network permits covered decoding), one shared source decode/
conversion/resize or pixel copy, plus existing bounded local JAR inputs;
renderer textures/codec scratch/other screens add overhead. **These are component
ceilings, not a hard process RSS ceiling or an OOM guarantee.** Source decoding
still needs the original accepted image before downscaling. No runtime RSS/native
renderer profiling was permitted. Worlds/Datapacks gallery's independent512px
presentation is unchanged.

### Focus-stable server.properties editor

`ConfigTab::raw` is now ThemedTextEdit: one native multiline TextInput in a bounded
ScrollView, fixed Theme.surface2 fill in focused/unfocused states, contrasting
focus border, themed native selection and editing/IME/undo/clipboard menu.
No document mirror/token overlay or second editing state. Existing raw draft,
`raw-edited(string)`, read/Save/conflict guards and Quick synchronization remain.
The component exposes read-only `content-y/content-height/visible-height` for the
existing raw-scroll probe. `ThemedTextEdit::paint-probe` exposes fill RGB and focus,
**never document text**. Its RGB uses the same private color binding that paints
the editor background. This existing1×1 TestProbe is explicitly at x/y1px outside
the inner scroll content, not auto-centered halfway down the tall editor.
The pinned testing backend excludes fully Flickable-clipped elements from id
searches; opacity0 does not itself exclude this probe. Its qualified id is
unchanged; no alias fallback, duplicate probe or @testable was added.
`config_redesign_ui.rs` first verifies server/config/ready context, reveals the
editor's top with outer-gutter wheel input, then queries that live editor's
descendants and checks probe bounds/schema. It checks unfocused→focused→unfocused
fill equality, clicks the visible native input instead of the offscreen full
editor center, and asserts Ctrl+A/native multiline replacement, native selection
replacement, Quick/model synchronization and retained native handles. Visibility
is re-established after native focus/caret auto-scroll, without setting focus.
The raw-focus helper now explicitly restores the measured outer scroll offset
to0 after its final paint read, then requires fresh visible icon-preview/MOTD
handles inside the actual Flickable. Each fixture/resize phase also establishes
that top precondition: route reset writes are not proof of conditional remount
or scroll reset. Outer scrolling uses wheel input in the left gutter, not the
body center that could target nested Raw. Server-port/online-mode and Raw
targets are revealed through bounded wheel discovery with mandatory bounds/
existence assertions, including after the invalid-syntax Notice changes layout;
missing targets always fail. Fixed-toolbar/export-details/modal checks stay
separate from this content viewport. No production UI or focus behavior changes.
The synthetic matrix is EN/RU, dark/light,1280×820/940×620. Updated assertions are
**NOT RUN** locally under the OOM restriction, not runtime or visual evidence.
Raw/outer columns retain their prior sole-height authority.

### Evidence and checkpoint scope

Added3 synthetic media unit tests: one-pixel1280×720 detail beyond512, output/
encoded/source-bomb ceilings, and byte-budget/quality-key cache behavior.
Extended the production injected gallery regression to retain1280×720 in the
real Slint model and keep no-refetch viewer behavior; added cancellation while
queued behind the actual single-decoder semaphore. Existing backend scenarios
now cover editable custom MB→preset→custom MB, untouched max, compact arrow,
Save/card alignment; switch track/thumb geometry and focus-stable raw fill;
meter endpoints/intermediate value/raw-label independence/unknown/identity reset.

Review follow-up adds an executable controller regression which holds the REAL
blocking gallery worker with a test-only gate, drops its caller, completes three
queued gallery downloads plus an icon download, and asserts transport remains
available while decoding is blocked. It checks the sixth-body bound, cancellation
of a seventh waiter without HTTP, icon admission ahead of queued gallery jobs,
abandoned-result nonpublication and return of all class/common/body/transport
permits. Inputs are tiny synthetic PNGs; the blocking-work hook is cfg(test) only.
The subsequent isolation review found that acquiring one icon/common permit
and changing `icon_round` did NOT prove all prior cancellation-test workers had
finished, and a shared take-next-worker hook could be stolen by a late worker.
That supposed drain was removed, not described as quiescence.

The fairness regression now creates a fresh, unconnected ModsController using
the SAME constructor as production: fresh CoreState, synthetic settings/identity,
session/cache/semaphores, injected fetch channel and hook. A later scope review
also removed the inherited `previous.scope()` and shared CoreState: they could
carry a cancelled token or stale/mutable directory epoch from the preceding
scenario. Only the synthetic window Weak is reused, not prior core/scope state,
worker resources or the hook from `media_cancel_regression`. No timer/UI
callbacks/local refresh are installed on this test controller. The test-only
hook receives the actual request URL and edge; only the exact held-request URL
enters its gate. It is no longer a one-shot `take()`. An explicit unrelated hook
invocation before the held request is recorded in the expected trace and must
NOT enter/consume the gate; the trace is neither filtered nor cleared. Previous
workers may still finish on their own controller/thread pool, but cannot consume
this hook or affect its permit counters. No global drain/quiescence is claimed.
The gate-entry wait has an outer5s timeout (around the existing polling helper),
the blocking test gate has a15s timeout, and decoder-result timeouts are5s each.
No sleep/grace delay or
unbounded permit-drain await is added. These are tests written, not executed.
The live scope is constructed directly, without Identity::load, directory reads
or persisted settings: new cancellation token, generation1 installed in its own
Session, and epoch matching its new CoreState. Assertions check separate core/
session/epoch/visibility/shutdown/token ownership, live flags, installed generation
and identity, plus bounded production `validate(scope)` success. Cancelled and
expired-epoch sibling scopes are asserted to reject image admission without a
fetch while leaving the live scope/batch/generation unchanged. `image()` itself
does not implement the UI-delivery generation guard: the fixture checks Session
ownership here, not a fabricated generation-rejection guarantee for image().

Popup Tab/Shift+Tab source review used the cached pinned1.18.1 implementation:
`i-slint-core/window.rs`1350–1370 processes default Tab/Backtab AFTER an item
rejects the event, and1632–1670 starts traversal from the current focus item.
The four popup families close, restore their opener, and deliberately **reject**
plain Tab or Backtab so the Window performs exactly one normal traversal.
The Shift modifier is not discarded. Raw `Key.Backtab` is handled too; Ctrl/
Alt/Meta+Tab does not close the popup. No synthetic key injection or focus timer.
`popup_tab_ui.rs` exercises all four production families at1280×820/940×620,
EN/RU, asserting the intended destination by actual text edits/button callbacks,
not merely by checking popup closure. It also checks Ctrl+Tab and Escape restore.
The CI scope fix extends that same test (none disabled) with18-row synthetic
catalogs/the9 RAM presets, measured first/last-row viewport containment,
Home/End/Up/Down endpoint selection, repeated Home after native wheel scrolling
without a selection change, selected-last-row reopen, and exact34×34 RAM-arrow
geometry. These new assertions, like all local tests this cycle, are **NOT RUN**.
This analysis targets the pinned shared-window/embedded popup path used by the
production winit backend. Native popup adapters/platform focus still require a
native checkpoint; source review is not proof of event delivery or native focus.
All these executable regressions remain **NOT RUN** under the OOM restriction.

**No Cargo build/test/clippy, Nix build/develop, GUI, external network, real
settings/server/filepicker/tray/clipboard operation was run**, per OOM restriction.
Rust formatting and local source/contrast/bounds audits are not compilation or
behavioral/visual PASS. New tests remain NOT RUN; a future explicitly permitted
checkpoint must cover1280×820 and940×620, EN/RU, all bundled themes plus light/
custom, switches on/off/focus/disabled, popup first/last/selected/outside/Escape/
Tab/scroll, all four RAM forms and validation, sustained metrics/identity change/
unknown/reduced motion, partial/failed screenshot galleries and viewer navigation,
and raw focus/native selection/horizontal+vertical scrolling.
