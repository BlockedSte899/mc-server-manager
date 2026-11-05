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

- Header: заголовок «Servers», счётчик («N servers»), кнопки New Server
  (primary), Velocity Proxy, Import — вторая и третья ведут в
  полноценные `wizard`/`import` (§16).
- Пустое состояние при `server-count == 0` с кнопкой New Server.
- Карточная сетка `ServerCard` (ScrollView, колонки адаптивные по ширине);
  клик по карточке вне кнопок → `open-server`.
- ConfirmDialog ×2 (Delete server — danger; Restart server).

### ServerItem (структура модели, задана в widgets.slint)

Поля — kebab в .slint → snake в Rust; данные собирает `bridge.rs::build_items`
из `services/server/manager::ServerMeta` + `process::status()` + кэша
метрик/игроков + декодированных иконок (`server-icon.png`, декод только при
смене mtime).

| Поле | Тип | Описание |
|---|---|---|
| `id` | string | идентификатор сервера (slug) |
| `name` | string | display name |
| `status` | string | `running\|stopped\|starting\|stopping` (пустой StatusInfo → `stopped`) |
| `core` | string | vanilla/fabric/paper/velocity/… |
| `mc-version` | string | версия Minecraft |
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
| `BarButton` | свойство `label` | New Server (header + empty state), Velocity Proxy, Import |
| `CardButton` (row actions карточки) | свойство `label` | Start / Stop (статус-зависимый), Restart, Console, Manage, Delete (danger) |
| `GhostButton` (PlaceholderScreen) | свойство `label` | Back to Servers |
| `DialogButton` (ConfirmDialog) | свойство `label` | Cancel, confirm-label (= «Delete» / «Restart») |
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
| `danger` | bool in | красная кнопка подтверждения |
| `open` (in-out) | bool | управляется компонентом-хозяином через `<=>` |
| `confirmed()` | callback | действие выполняет хозяин; диалог сам закрывается |

Также: клик по подложке закрывает; кнопка «✕» (`Close`).

## 7. Как проверять тесты

- Headless-тесты UI: `nix develop -c -- cargo test` — `src-tauri/tests/ui_smoke.rs`
  на `i-slint-backend-testing = "=1.18"` (без дисплея, без tokio). Одна
  функция `ui_smoke` — бэкенд инициализируется один раз на процесс
  (ограничение `i-slint-backend-testing`).
- Запуск приложения со встроенным MCP-сервером (порт задаётся переменной):
  `SLINT_MCP_PORT=9223 cargo run --features slint/mcp` — только CLI-флаг,
  в `[features]`/`[dev-dependencies]` Cargo.toml ничего не добавляется.
  `SLINT_EMIT_DEBUG_INFO=1` при этом больше не требуется (build.rs включает
  debug info всегда), но и не мешает.
- При отсутствии дисплея: `SLINT_BACKEND=headless` (или headless-software).

## 8. Оговорки

- Итоговый контракт остальных Server-табов, Wizard, Import, desktop и сборки
  находится в §§10–18. Ранние таблицы фиксируют историю расширения API.
- Контракт описывает только UI-слой: соответствие полей `ServerItem`
  сервисному слою см. в `src-tauri/src/bridge.rs` (`build_items`).

## 9. ServerScreen / Console / Logs (этап 3)

Имена глобалов реэкспортированы appwindow.slint. Все свойства `in-out`.
Rust: kebab-case → snake_case, `get_*` / `set_*` / `on_*` / `invoke_*`.
Существующий контракт этапа 2 сохранён. Kill не добавлен.

### ServerView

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
| following | bool, true | автоскролл; wheel вверх отключает, низ/Follow включает |
| suggestions | [CommandSuggestion], [] | `name:string, hint:string`; 34 команды, максимум 8 |
| suggestion-index | int, 0 | выбранная подсказка |
| hints-visible | bool, false | видимость подсказок |

Callbacks буквально: `send()`, `clear()`, `search(string)`,
`input-edited(string)`, `history-up()`, `history-down()`, `suggest-next()`,
`suggest-previous()`, `accept-suggestion(int)`, `dismiss-hints()`.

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

`ServerScreen::probe-confirm-dialog` — `closed|restart`, существует только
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
| Console::output | обёртка LogView, внутри list: Console output |
| LogsTab::refresh / copy | Refresh logs / Copy logs |
| LogsTab::follow | Following logs / Follow logs |
| LogsTab::output | обёртка LogView, внутри list: Log output |

Подсказки имеют label `Suggest <command>`. LogView использует virtual ListView
и отдельные переносимые строки, не пересоздаёт огромный joined TextEdit на
каждом событии. Native clipboard TextInput (`AppWindow::clipboard`) невидим.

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
| error / query | string / "" |
| category | string / "all" (`all|general|servers|java|interface|notifications`) |
| show-general / show-servers / show-java / show-interface / show-notifications | bool / true, результат `filter()` |
| servers-dir | string / "", после connect — сохранённый путь |
| min-ram / max-ram | string / "2048" / "4096", Settings.min/max_ram_default |
| console-max-lines | string / "2000", сохраняется без сброса на default |
| api-key | string / "", Settings.curseforge_api_key (пустой → None) |
| ui-scale | string / "100", Settings.ui_scale |
| lang / theme | string / "en" / "dark" |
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
| back() | discard, committed theme/lang, Nav=servers; инвалидирует jobs; запрещён во время Save |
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

`theme-id:string="dark"`; `surface0/1/2/3`, `edge`, `fg`, `fg-dim`, `brand`,
`accent`, `magenta`: **color** (используются также как brush), defaults как custom
таблица выше. Палитры `dark|midnight|kanagawa-paper|catppuccin|gruvbox|tokyonight|nord`
в точности `src/lib/themes.ts`, находятся в `services/theme.rs`. Неизвестный saved
id → dark, повреждённый custom color → соответствующий Dark color (draft Save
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
- `SettingsScreen::theme-dark|theme-midnight|theme-kanagawa|theme-catppuccin|theme-gruvbox|theme-tokyonight|theme-nord|theme-custom`.
- `SettingsScreen::custom-surface0|custom-surface1|custom-surface2|custom-surface3|custom-edge|custom-fg|custom-fg-dim|custom-brand|custom-accent|custom-magenta|reset-custom`.
- `SettingsScreen::notify-desktop|notify-on-start|notify-on-stop|notify-on-crash|notify-on-backup`.

Ids не локализуются; accessible labels переводятся (таблицы этапов 2–3 теперь
описывают EN/source labels). Field wrapper имеет text-input role и set-value
action; клавиатурный input внутри `Field::input`. Custom ColorField содержит
Field. При поиске/категориях скрытые поля отсутствуют в дереве.

## 11. Launch / per-server Java / version change (этап 4b)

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
| java-installs | [JavaInstallItem] / [] (§10, major/path/vendor/source) |
| current-version / current-loader | string / "" |
| needs-loader / version-open / confirm-open | bool / false |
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

Labels @tr, ids не локализуются. Discover rows label `Java {major}: {path}`.
Числовые inputs принимают text/set-value и обычный keyboard input. Catalog
dropdown общим ThemedComboBox ограничен280px и скроллится (также Settings).
Полностью clipped controls не видны introspection — прокручивать Launch scroll.
Cancel-confirm закрывает только confirmation; Cancel-version закрывает весь
диалог. No downloads до отдельного confirm-apply.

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
modified:string, selected:bool }`; `Breadcrumb { name:string, path:string }`.
Размер остаётся u64 в service, форматируется строкой B/KiB/MiB/GiB (не Slint int).
Modified — UTC RFC3339, без преобразования в потенциально переполняющийся int.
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
| open-folder() | native argv-only OS opener текущей папки, без shell |

Checkboxes имеют отдельный additive toggle, Space/Enter на row — select/open;
select/select-all обновляют только изменённые rows через set_row_data в прежнем
VecModel (без смены ModelRc): FocusScope и TouchArea сохраняют focus/doubleclick
state в list/grid. Sort/refresh могут перестраивать rows; sort сохраняет selection.
double-click и отдельная Open-кнопка открывают entry. Пока loading/busy/picking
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
| pending-kind / pending-target | string / `""`, внутренний deferred navigation snapshot |

Callbacks: `edited(string)`, `save()`, `request-close()`, `confirm-discard()`,
`cancel-discard()`. TextEdit — plain text, native selection/clipboard/history;
syntax highlighting/line-number gutters намеренно вне v1. Ctrl/Meta+S — Save,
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
Native TextEdit/scroll chrome использует штатную Slint dark palette; оболочка,
toolbar, строки, диалоги — Theme; labels — bundled @tr EN/RU.

### Admission, confinement, stale completions

`files_view.rs` — production controller, `services/server/files.rs` — чистая FS
логика. Все FS/archive/decode/native opener — spawn_blocking; portal — async.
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
- `FilesTab::select-all|copy|cut|paste|clear-clipboard|sort-name|sort-size|sort-modified|sort-direction|list|grid|scroll`;
- repeated `FilesTab::row|grid-row`; внутри `FileRow::check|open-entry`;
  accessible labels `Select {name}`, `Toggle {name}`, `Open {name}`;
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
- `GameruleItem { name:string, value:string }`; значение редактируемое,
  канонический Minecraft rule name показывается рядом, Apply для каждой строки.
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
open-backups(); close-backups(); save-auto();
rename-backup(string name); restore-backup(string name); delete-backup(string name);
confirm(); cancel(); cancel-work();
pick-install(bool folder); download(); toggle-pack(string name,bool enabled);
delete-pack(string name,bool currently-enabled);
open-modrinth(); close-modrinth(); search-modrinth(); install-modrinth(string project-id);
edit-rule(int index,string value); apply-rule(int index); apply-difficulty();
```

`delete-world`, `rename-backup`, `restore-backup`, `delete-backup`, `delete-pack`
только открывают подтверждение. В Rust отдельно сохраняется immutable
`Confirmation {scope,kind,name,enabled,target_world}`. Смена restore-target или
других публичных UI-полей **после** открытия не перенаправляет Confirm. Cancel
не запускает filesystem work. Restore target всегда явный, поэтому человеческое
переименование ZIP не мешает восстановлению. Header/tab controls не работают
сквозь модальные окна. Новый Worlds tab проходит старый Files dirty guard;
Back/смена сервера/уход с Worlds закрывают session и инвалидируют completions.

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
  refresh in flight; 10 s polling только на активном видимом Worlds без модалов
  и pending work. Ошибки показываются inline, не спамят Toasts.
  Refresh остаётся доступным после initial-load error и создаёт новую session
  для retry; failed ready=false не блокирует восстановление экрана.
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
- Datapacks: local ZIP или folder с root pack.mcmeta, collision suffix; source
  directory не может содержать destination, links/special files запрещены.
  Toggle не затирает existing enabled/disabled counterpart. Delete подтверждает
  конкретный `(name,enabled)` variant. HTTP(S), без credentials, redirects≤5,
  connect15s/total180s; streamed chunks, даже unknown Content-Length, encoded
  download≤128MiB. ZIP CRC/paths/entry count≤10000/extracted≤512MiB проверены
  перед no-clobber publish. Errors/partial HTTP/cancel не трогают existing pack.
  Cancel pending work отменяет picker/network или queued mutation; уже начатая
  файловая транзакция завершается под reservation, а не бросается посередине.
- Modrinth search facets сохраняют старые project_type:datapack +
  loaders:datapack + versions:MC; newest compatible version, без fallback на
  несовместимую MC. Catalog JSON≤8MiB; ≤40 rows.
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
  Offline read-only; Apply difficulty/gamerule идут через настоящий
  process::send_input только running. Name ASCII alnum/underscore≤128, value
  single-line≤1024 без CR/LF/NUL/control, difficulty — enum. NBT не пишется.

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

- `ServerScreen::worlds-tab` (не существует для proxy).
- `WorldsTab::refresh|backups|cancel-work|content|world-row` (row repeated);
  `WorldRow::select-world|backup|delete-world`, row name label, Space/Return
  toggles selection after pointer focus.
- `WorldsTab::difficulty|apply-difficulty|rule-row|rule-value|apply-rule`;
  rules repeated, accessible Apply {rule name}.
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

### Types, defaults, callbacks

Все свойства `ModsModel` in-out. Строки по умолчанию `""`, bool=false,
models=[], int=0, кроме `source="modrinth"`:

| Type | Properties |
|---|---|
| string | server-id, core, folder, error, mc-version, query, source, search-error, expanded-key, gallery-error, target, progress |
| bool | is-plugins, ready, loading, refreshing, busy, picking, can-search, searching, gallery-loading, delete-confirm |
| int | cache-count |
| [InstalledMod] | installed |
| [ModProject] | remote-results |
| [GalleryImage] | gallery |

- InstalledMod: `name:string` exact filename **including .disabled**, `initial:string`
  Unicode first letter, `enabled:bool`, `size-text:string`, `size-bytes:string`
  exact u64 decimal, `modified:string` RFC3339 nanoseconds, `icon:image`.
  Missing icons use initial, not a web/data URL.
- ModProject: `key,source,project-id,title,initial,description,downloads,versions,
  server-support:string`, `installable:bool`, `icon:image`. key is
  `modrinth:<id>` or `curseforge:<id>`, never just an index/id. downloads decimal
  i64 string, versions at most three display versions; raw compatibility and
  filename data are always revalidated by services, not by the display strings.
- GalleryImage: `key:string` source+project+ordinal, `url:string`, `image:image`,
  `failed:bool`. At most six images of **one expanded project**. Selecting another
  closes the previous preview (intentional bounded-memory refinement vs old
  multiple-expanded cards). Gallery loading/error/empty/failed images explicit.

Callbacks (kebab-case→snake_case):
`open(string id), close(), refresh(), query-edited(string), search(string source),
expand(string source-qualified-key), install(string key), install-local(),
toggle(string exact-filename,bool desired-enabled), update(string exact-filename),
request-delete(string exact-filename), confirm-delete(), cancel(), cancel-work()`.
`query-edited` updates query/can-search and invalidates old search/gallery/icon
revisions. Empty/whitespace query disabled. Enter uses Modrinth by default, or
CurseForge after explicit CF selection. Clear search clears results/previews/
errors without leaking previous-source results. `cancel()` only closes delete
confirmation, no I/O; target is an immutable server+generation+exact filename.
Operations serialized (one global busy state per selected server; no new
parallel row mutations). Progress is a **stage/result string**, not fake byte
percent. Cancel pending picker/network/precommit work; committed changes cannot
be undone. No automatic server reload/restart/Java invocation.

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
  more files. Same content reports no-op. Cancellation/partial body/bad hash/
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
Media≤4MiB encoded, safe Files decoder (dimensions/allocator/SVG pattern guards),
icons downscaled128px, gallery512px (small images not enlarged). Remote media
shares a three-permit semaphore across search/gallery batches. Remote icons use
one current batch (≤40 URL groups, ≤3 active futures); repeated listing refreshes
reuse an in-flight batch instead of queuing more waiters. Projects sharing a URL
share its request. Query edit/search/cancel-work/server switch/close cancel old icon batches;
completion/cancellation/error releases admission. Successful cache hits do not
download again; failed images stay cached until listing refresh clears failures
(at most one retry per URL in the next batch, never a tight retry loop).
Superseded queries/previews cancel pending requests. Local icon jobs share the same three
permits (and are sequential within each refresh). A decoder owns its permit inside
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
  gallery-error, target, progress;
- bools: ready, loading, refreshing, busy, picking, searching, gallery-loading,
  delete-confirm;
- ints: result-count, installed-count, gallery-count, cache-count.

All getters are named `mods-*` / Rust `get_mods_*`. Defaults match global.
Ids: `ServerScreen::mods-tab`; `ModsTab::refresh|local|mc|query|modrinth|curseforge|
clear|cancel-work|content|project-row|close-preview|gallery|installed-row`;
`InstalledModRow::name|toggle|update|delete`; `ModProjectRow::expand|install` (install
exists **only MR**, client-only disabled); `ModDeleteDialog::confirm|cancel`.
Row action accessible labels contain **full exact target**, visible labels are
short translated verbs, names elided. RU/EN940×620/1280×820 text-metric tests.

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
Console/Logs/Launch/Files/Worlds/Mods conditions remain unchanged. Two tab rows
(four buttons each at most) fit 940×620 and 1280×820, including Russian labels:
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
| `whitelist`, `ops`, `banned`, `banned-ips`, `usercache` | `[string]` | bounded disk names/IPs; no offline JSON modifications |
| `whitelist-name`, `op-name`, `ban-target`, `command` | string | input drafts, cleared only after an accepted write and unchanged input revision |
| `can-send` | bool | proxy input is a nonblank, bounded, single-line command |
| `cache-count` | int | bounded avatar cache entries, max 256 |

`OnlinePlayer {name:string, avatar:image, placeholder:bool}`: absent/failed media
uses the placeholder, not a broken network Image URL.

| Callback | Signature | Semantics |
|---|---|---|
| `open`, `close` | `(string)`, `()` | scope load / cancel current snapshot and image batch |
| `refresh`, `request-list` | `()`, `()` | manual disk refresh plus list / explicit list only |
| `action` | `(string kind, string target)` | validated console action below |
| `send-command` | `()` | proxy free command, strips leading slash |
| `input-edited` | `(string field,string text)` | field `whitelist|op|ban|command`, updates text and revision |

Action kinds: `kick` → `kick NAME Bye!`; `ban`, `op`, `deop`, `pardon`,
`whitelist-add`, `whitelist-remove`, `ban-ip`, `pardon-ip`. `ban-target` dispatches
to `ban-ip` for a parsed IP, otherwise `ban`. `list` sends `list` on a game server
or `velocity list` on a proxy. `command` is proxy-only. Names are ASCII
`[A-Za-z0-9_]{1,16}`, IPs use `std::net::IpAddr`; CR/LF/NUL and oversized commands
are rejected before stdin. All actions need a current running process, fresh
metadata/root/epoch, runtime admission and the same process `started_at` identity.
The session comparison and stdin write share one running-map lock. No shell is
used for game commands. Controlled actions are hidden on proxies.

One refresh runs at a time; pending timer/manual requests coalesce. Polling is
5 seconds only while Players is active and the app is visible. Only open/manual
refresh asks for `/list`, never event feedback/timer refresh. A short bounded
post-command refresh is scheduled without an 8-second wait. Online events have
a revision; an older disk/cache result cannot overwrite newer names or max.
Production `PlayersScoped` events carry root and process identity; the old
`EventSink::players` adapter remains compatible with non-process sinks.
Pipe readers do **not** take/try the global running-map mutex: an unrelated
server's Stop may hold it while awaiting child exit. A separate short-lived
`player_sessions` publication boundary checks `(id, canonical root, started_at)`
and serializes cache mutation plus event emission against activation/retirement.
Start resets the cache and installs that identity atomically at this boundary;
Stop/kill/exit retire only their own **player** identity. Console identity is
separate (see below). Obsolete readers cancel/discard without publishing into a
restarted instance. There are still only two reader
tasks per process, no task/queue per line. Lock order for lifecycle operations:
`running -> player_sessions -> players`; readers use only the final two locks,
never blocking pipe drain behind Stop's child/stdin wait.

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
request bounds, guarded image decode and <=32px thumbnails. One cancellable
batch, at most four requests, a 256-entry decoded/failure cache; manual Refresh
retries failures. Stale scope/batch completions cannot repaint another server.
No avatar request occurs for stopped fixtures with zero online players.

Stable IDs: `PlayersTab::{refresh,command,send,whitelist-name,whitelist-add,op-name,op-add,ban-target,ban}`;
`OnlinePlayerRow::{name,avatar,kick,ban,op}` (row-qualified full accessibility
labels, concise visible actions); `PlayerList::remove` includes list heading
and target in its full accessible label. Row model mutations preserve unchanged
rows and input focus instead of replacing the whole model every poll.

### ConfigModel (`ui/config-model.slint`)

All properties `in-out`, initial strings `""`, booleans false, lists/images empty.

| Properties | Type | Meaning |
|---|---|---|
| `server-id`, `error` | string | admitted server / inline error |
| `ready`, `loading`, `saving`, `picking`, `dirty`, `discard-open` | bool | snapshot, work and confirmation state |
| `raw` | string | single authoritative Java Properties editor draft (2 MiB budget) |
| `quick` | `[QuickProperty]` | 19 quick rows; MOTD is the twentieth quick property |
| `motd`, `preview` | string | parsed MOTD presentation / bounded **plain text** preview |
| `motd-editable` | bool | quick MOTD fits its 16 KiB presentation budget |
| `icon`, `has-icon` | image, bool | validated existing/picked icon or placeholder |
| `raw-mode` | bool | false = quick/MOTD/icon, true = raw editor |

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
(plus inode/ctime on Unix, invalidating atomic replacements and root ABA). Native DnD
is unsupported by pinned winit; no drop target is claimed. No icon chooser UI is
claimed tested by MCP until the portal checkpoint; its production completion and
root-epoch cancellation paths are injected in headless tests.

IDs: `ConfigTab::{save,reload,raw-mode,raw,pick-icon,motd,body}`,
`QuickPropertyRow::{label,toggle,value}`. The 20 keys map to the old human-friendly
`@tr` labels (Server port, Max players, Online mode (auth), Whitelist, etc.).
Boolean rows have one human label inside the checkbox, not a duplicate raw key
beside it. Quick input/checkbox accessible labels are `<localized label> · <key>`;
callbacks still receive the unchanged key. Non-boolean visible label text has
its own row-qualified ID. Color
buttons have their literal `&code` accessible labels.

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
loaders expose loader controls. **Custom inputs always exist**, even after a
catalog failure. Opening never does HTTP: catalogs are deliberately deferred
to explicit Load buttons (intentional offline-first change from old Wizard).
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
The scrollable form body keeps Back/EULA/submit/progress reachable at both
940×620 and 1280×820. The public stage5e_ui integration checks RU/EN text fit,
all ten core presentations, full paths, editable consent and disabled Back.
Real production callbacks join the single existing headless chain after 5d,
including actual FS/ZIP/hash/transaction/list-before-routing/cancel guards;
only external catalog/discovery/chooser/core I/O are injected. Native GUI/portal,
network and real Java coverage must be recorded separately; see
`docs/stage5e-gui-check.md`. No GUI or native Minecraft installer was run by
the implementation agent.
## 17. Desktop lifecycle, tray and notifications (stage 6)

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
The existing running-map serialization and independent pipe readers are kept:
final stdout/stderr tails, retained console scope and exactly one final EOF
remain covered by the previous production regressions.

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
always the harmless `MC Server Manager`, not an invented lifecycle event.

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
are unchanged. The workspace Cargo version is authoritative (currently **2.0.0**);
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
