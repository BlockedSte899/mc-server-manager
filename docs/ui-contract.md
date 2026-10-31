# UI contract (Slint, этап 2 — Servers)

Источник истины для интерфейса, генерируемого из `src-tauri/ui/*.slint` через
`slint::include_modules!()` (`src-tauri/src/lib.rs`, lib-крейт
`mc_server_manager_lib`). Имена в `.slint` — kebab-case, на стороне Rust —
snake_case (геттеры `get_*`, сеттеры `set_*`, коллбеки `on_*`/`invoke_*`).
Документ частичный: этапы 3–5 добавят остальные экраны сюда же.

Компиляция UI: `src-tauri/build.rs` → `slint_build::compile_with_config` с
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

Коллбеков на root нет: все действия идут через коллбеки глобалов (§2).

Разметка: две `if`-ветки — `ServersScreen` при `current-screen == "servers"`,
иначе `PlaceholderScreen` (выводит имя текущего экрана, а для `"server"` ещё и
`server-id`; GhostButton «Back to Servers» возвращает на серверы). Поверх всего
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

Навигационных кнопок (меню Servers/Settings) пока нет — появится на
этапе 4; навигация сейчас: кнопки-действия, переходы плейсхолдера, Rust.

### ServersModel

| Элемент | Тип/сигнатура | Комментарий |
|---|---|---|
| `items` (in-out) | `[ServerItem]` | модель карточек; заливается в bridge.rs (refresh 4 с + точечные патчи событий) |
| `start(id)` | callback string | прямое действие: `process::start` |
| `stop(id)` | callback string | прямое действие: `process::stop` |
| `restart(id)` | callback string | вызывается ПОСЛЕ подтверждения диалогом; порядок stop → fresh meta → start |
| `delete(id)` | callback string | ПОСЛЕ подтверждения: `manager::delete_server`; успех — тост + refresh |
| `open-server(id)` | callback string | `Nav.server-id = id; Nav.current-screen = "server"` |

Реализация всех коллбеков — `src-tauri/src/bridge.rs::connect` (tokio-задачи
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
  `wizard`/`import` (плейсхолдеры до этапа 5e).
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

- Контракт этапа **2 — частичный**: остальные экраны (Server-табы, Settings,
  Wizard, Import, консоль, logs, …) будут добавлены в этот документ на
  этапах 3–5.
- `Nav`-меню (кнопки Servers/Settings) пока не существует — навигация идёт
  через кнопки-действия, плейсхолдер и Rust; появление навигационных кнопок
  расширит этот документ.
- Контракт описывает только UI-слой: соответствие полей `ServerItem`
  сервисному слою см. в `src-tauri/src/bridge.rs` (`build_items`).
