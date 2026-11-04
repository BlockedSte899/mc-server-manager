# Migration map: Tauri v2 + Svelte 5 → Slint

Источник истины для миграции исторической базы mc-server-manager v1.1.7. Ни одна позиция ниже не
должна остаться неперенесённой к этапу 8. Составлена по результатам полной
инвентаризации backend (все 79 `#[tauri::command]`, 8 событий, плагины, фоновые
задачи) и frontend (все страницы/табы, invoke-точки, i18n, темы).

После завершения миграции пользователь 2026-11-04 запросил версию **2.0.0**
и запуск CI на ветке `slint`. Текущая версия задаётся в workspace `Cargo.toml`;
исторические версии, пути и доказательства этапов 1–8 ниже не переписываются.

## 0. Правила миграции

- Форматы данных **не меняются**: `settings.json`, `<server>/server.json`,
  `velocity.toml`, `server.properties`, `backups/*.zip`, `logs/*.log`,
  `whitelist/banned/ops/usercache.json`, `exports/*.mrpack`. Существующие
  серверы пользователей подхватываются как есть.
- Пользователь 2026-11-04 разрешил `src-tauri/` → `app/` на этапе 7.
  Имя пакета/бинаря `mc-server-manager`, библиотеки `mc_server_manager_lib`,
  версия 1.1.7 и app ID `dev.mcsm.manager` не менялись в рамках миграции.
  Последующее согласованное повышение версии до 2.0.0 описано выше;
  имена и app ID остаются прежними.
- Сервисный слой (`services/`) — без зависимостей от UI-фреймворка, с
  юнит-тестами (существующие 11 тестов сохраняются и расширяются).
- Лицензия проекта меняется MIT → **GPL-3.0-only** (уточнение пользователя
  2026-11-04, не or-later) — правки
  лицензии/README на этапе 7.
- Сборки сохраняются все: AppImage, .deb, .rpm (Linux), NSIS, MSI (Windows) —
  через `cargo-packager` 0.11.8 (AppImage/deb/NSIS/WiX), отдельный rpmbuild
  (RPM не поддержан packager) + flake (этап 7).
- Консоль v1: strip ANSI, без цветов (согласовано).

## 1. Замены в стеке

| Было (Tauri v2) | Стало (Slint) |
|---|---|
| `#[tauri::command]` + IPC | прямые вызовы `services::*` из коллбеков Slint (один процесс) |
| События Tauri (emit/listen) | шина `tokio::mpsc` → dispatcher → `slint::invoke_from_event_loop` / `Weak::upgrade_in_event_loop` → Slint-модели |
| tauri-plugin-dialog (`open()`, 6 мест) | `rfd` (AsyncFileDialog; сначала portal-бэкенд, фолбэк GTK) |
| tauri-plugin-autostart | генерация `.desktop` в `~/.config/autostart` |
| tauri-plugin-shell (`open_url`) | `std::process::Command` → `xdg-open` (Linux) / `cmd /c start` (Win) / `open` (macOS) |
| tray libayatana/tauri-tray | Linux: **ksni** (уже работает, левый клик); Win/macOS: крейт `tray-icon` (этап 6, протестировать и спросить) |
| notify-rust | остаётся без изменений |
| xterm.js | TextEdit-модель строк + strip ANSI (поиск, ввод, история команд сохраняются) |
| CodeMirror (13 режимов) | TextEdit без подсветки синтаксиса (вне рамок v1) |
| lucide-svelte (~60 иконок) | SVG-файлы + `Image {}` |
| webview setZoom / ui_scale | `SLINT_SCALE_FACTOR` при старте; смена масштаба требует перезапуска (ограничение v1) |
| кастомный тайтлбар (decorations:false) | нативные декорации оконщика (решение зафиксировано в плане) |
| Svelte stores (`$state`) | Slint globals + Rust-модели (`VecModel`), поллинг через `slint::Timer` |
| i18n.svelte.ts (en/ru, 578 ключей) | gettext Slint: `slint::init_translations!` + `@tr()`, каталог `ru.po/mo` из словаря i18n |
| themes.ts (7 палитр + custom) | Slint-глобал `Theme { surface-0..magenta: brush }`, заливка из `settings.json` |
| hash-роутер | свойство `current-screen` AppWindow + navigate-коллбек |

## 2. Все 79 команд → цели

Историческая инвентаризация исходного frontend/backend, а не текущие build
инструкции. После этапа 7 все ссылки `src-tauri/...` в этой карте и старых
stage3–6 отчётах отображаются в `app/...`; удалённые Svelte/IPC точки — только
исторические ориентиры. Текущие команды/структура: README и ui-contract §18.

Все команды определены в `src-tauri/src/lib.rs`. Сокращения:
`S:` = сервисная функция в `services/`, `CB:` = коллбек/действие UI,
`DROP` = не переносится.

### Настройки и Java
| # | Команда | lib.rs | Цель |
|---|---|---|---|
| 1 | `get_settings` | 165 | `S:settings::load` + глобал Settings |
| 2 | `set_settings` | 170 | `CB:settings-save` → `S:settings::save` |
| 3 | `detect_java` | 181 | `S:server::java::detect` (Settings, Overview, Wizard) |
| 45 | `server_set_java` | 1045 | `CB:server-set-java` → `S:server::manager` |
| 49 | `server_java_resolve` | 1150 | `S:server::java::resolve` (Overview) |

### Серверы: список и жизненный цикл
| # | Команда | lib.rs | Цель |
|---|---|---|---|
| 4 | `list_servers` | 190 | глобал Servers (`VecModel<ServerItem>`), refresh `slint::Timer` |
| 5 | `get_server` | 223 | `S:server::manager::load_meta` |
| 6 | `server_status` | 232 | `S:server::process::status` (Overview-поллинг) |
| 7 | `start_server` | 240 | `CB:start-server(id)` → `S:process::start` |
| 8 | `stop_server` | 259 | `CB:stop-server(id)` |
| 9 | `restart_server` | 269 | `CB:restart-server(id)` |
| 10 | `kill_server` | 289 | `CB:kill-server(id)` (confirm) |
| 16 | `create_server` | 394 | Wizard submit → `S:manager::create_server` |
| 17 | `delete_server` | 404 | `CB:delete-server(id)` (confirm) |
| 18 | `fetch_core_versions` | 423 | `S:api::*` (Wizard, LaunchTab) |
| 19 | `fetch_loaders` | 436 | `S:api::*` (Wizard, LaunchTab) |
| 46 | `server_update_config` | 1081 | `CB:launch-save` → `S:manager` (jvm_preset/args, автостарт, watchdog, schedule, RAM) |
| 47 | `server_launch_command` | 1116 | `S:manager::launch_command` (LaunchTab) |
| 48 | `server_change_version` | 1132 | `CB:change-version` (LaunchTab, confirm + прогресс) |
| 44 | `server_backup_config_set` | 1030 | `CB:backup-config-save` (Worlds/Backups-диалог) |

### Консоль и логи
| # | Команда | lib.rs | Цель |
|---|---|---|---|
| 11 | `console_send` | 294 | `CB:console-send(id, line)` → `S:process::send_input` |
| 12 | `console_tail` | 299 | заливка модели при открытии вкладки |
| 13 | `console_clear` | 304 | `CB:console-clear` |
| 14 | `server_logs` | 310 | Logs-tab refresh → `S:logs::read` (streaming tail, `services/logs.rs`) |
| 15 | `server_ping` | 380 | Overview-поллинг → `S:utils::ping` |
| 23 | `run_command` | 513 | PlayersTab-действия (kick/ban/op/whitelist/…) |

### Properties, иконка, экспорт
| # | Команда | lib.rs | Цель |
|---|---|---|---|
| 20 | `server_properties_get` | 454 | ConfigTab refresh |
| 21 | `server_properties_set` | 464 | `CB:properties-save` |
| 24 | `server_icon_get` | 528 | карточки серверов + ConfigTab |
| 25 | `server_icon_set` | 542 | ConfigTab + rfd (png) |
| 71 | `export_server` | 1532 | `CB:export-server` (ConfigTab) |

### Игроки
| # | Команда | lib.rs | Цель |
|---|---|---|---|
| 22 | `get_players` | 481 | PlayersTab refresh |

### Моды/плагины
| # | Команда | lib.rs | Цель |
|---|---|---|---|
| 26 | `modrinth_search` | 564 | `S:api::modrinth` (ModsTab) |
| 27 | `modrinth_icon` | 580 | кэш иконок (`services` + HashMap) |
| 28 | `modrinth_project_versions` | 597 | `S:api::modrinth` — UI-потребителей нет, переносим сервисом |
| 29 | `install_mod` | 612 | ModsTab |
| 30 | `list_mods` | 666 | ModsTab model |
| 31 | `set_mod_enabled` | 697 | ModsTab toggle |
| 32 | `install_local_mod` | 734 | ModsTab + rfd (jar/zip) |
| 33 | `delete_mod` | 759 | ModsTab (confirm) |
| 34 | `mod_icon` | 782 | ModsTab (из JAR, ≤256 КБ) |
| 35 | `update_mod` | 809 | ModsTab |
| 36 | `curseforge_search` | 892 | ModsTab (`S:api::curseforge`) |
| 37 | `mods_gallery` | 907 | ModsTab expand-галерея |

### Миры, бэкапы, датапаки
| # | Команда | lib.rs | Цель |
|---|---|---|---|
| 38 | `worlds_list` | 949 | WorldsTab model |
| 39 | `worlds_backup` | 967 | WorldsTab |
| 40 | `worlds_list_backups` | 980 | WorldsTab backups-диалог |
| 41 | `worlds_restore` | 990 | WorldsTab (confirm) |
| 42 | `worlds_delete_backup` | 1003 | WorldsTab (confirm) |
| 43 | `worlds_rename_backup` | 1016 | WorldsTab |
| 50 | `worlds_delete` | 1227 | WorldsTab (confirm) |
| 51 | `worlds_datapacks` | 1240 | WorldsTab панель датапаков |
| 52 | `worlds_install_datapack` | 1253 | WorldsTab + rfd (zip) |
| 53 | `worlds_download_datapack` | 1267 | WorldsTab (URL) |
| 54 | `worlds_toggle_datapack` | 1279 | WorldsTab |
| 55 | `worlds_delete_datapack` | 1296 | WorldsTab (confirm) |
| 56 | `worlds_settings` | 1310 | WorldsTab config-карточка (level.dat NBT) |
| 57 | `worlds_install_datapack_modrinth` | 1323 | WorldsTab Modrinth-диалог |
| 58 | `worlds_datapack_search` | 1341 | WorldsTab Modrinth-диалог |

### Импорт/экспорт, файлы
| # | Команда | lib.rs | Цель |
|---|---|---|---|
| 59 | `import_pack` | 1360 | ImportPage submit → `S:importer::*` |
| 60 | `files_list` | 1374 | FilesTab model |
| 61 | `files_read` | 1387 | Editor/текстовое превью |
| 62 | `files_read_data_url` | 1400 | image-viewer (≤12 МБ) |
| 63 | `files_upload` | 1415 | FilesTab + rfd (multiple) + dnd |
| 64 | `files_write` | 1429 | Editor save |
| 65 | `files_create` | 1443 | FilesTab (файл/папка) |
| 66 | `files_delete` | 1457 | FilesTab (confirm) |
| 67 | `files_rename` | 1470 | FilesTab |
| 68 | `files_copy_move` | 1484 | FilesTab буфер copy/cut/paste |
| 69 | `files_zip` | 1501 | FilesTab |
| 70 | `files_unzip` | 1518 | FilesTab |

### Velocity
| # | Команда | lib.rs | Цель |
|---|---|---|---|
| 72 | `velocity_get` | 1550 | VelocityTab (proxy) |
| 73 | `velocity_save` | 1560 | VelocityTab |
| 74 | `velocity_generate_secret` | 1572 | VelocityTab |
| 75 | `velocity_candidates` | 1585 | VelocityTab Add-диалог |

### Системное
| # | Команда | lib.rs | Цель |
|---|---|---|---|
| 76 | `open_url` | 1615 | `S:platform::open_url` (замена shell-плагина) |
| 77 | `open_server_folder` | 1622 | `S:platform::open_path` |
| 78 | `ui_metrics` | 1648 | **DROP** — DPI-диагностика WebKitGTK не нужна; масштаб = SLINT_SCALE_FACTOR |
| 79 | `ui_log` | 1663 | **DROP** — Rust логирует в stdout напрямую |

## 3. События Tauri → шина Slint

Все события эмитились глобально; вместо них — единая шина `tokio::mpsc`
(продюсеры в сервисах через трейт `EventSink`), dispatcher в UI-потоке
обновляет Slint-модели через `slint::invoke_from_event_loop`.

| Событие | Продюсер | Payload | Получатель UI |
|---|---|---|---|
| `server-status` | `process.rs` (6 мест: start/stop/kill/exit) | `{id, state, code}` | глобал Servers (статусы карточек), Console «=== Server stopped ===», tray-логика |
| `server:{id}:console` | `process.rs` (stdout/stderr, EOF) | `{line}` | модель консоли вкладки (strip ANSI); EOF-строка `\x1b[2J-- EOF --` |
| `server-players` | `process.rs` (консоль-ридер) | `{id, names, max}` | PlayersTab, карточки серверов |
| `server-exit` | `process.rs` (watchdog) | `{id, code, expected:false}` | подсветка краша, тост |
| `server-metrics` | `process.rs` (1 с / 15 с при скрытом окне) | `{id, cpu, mem, sys_cpu, sys_mem}` | Overview-бары, карточки |
| `server-stage` | `manager.rs` (create/change_version/install_forge) | `{id, stage}` | Wizard, LaunchTab (текст стадии) |
| `download:progress` | `utils/download.rs` | `{key, received, total, percent}` | Wizard (`create:*`), LaunchTab, Import |
| `imp:progress` | `importer/mrpack.rs` | `{id, stage}` | ImportPage |

Поведенческие детали, которые нужно сохранить:
- throttle метрик при скрытом окне (`ui_visible` → `Arc<AtomicBool>`, 1 с → 15 с);
- watchdog: exit → notify Crash → при `auto_restart_on_crash` пауза 3 с и рестарт
  (перечитать свежие Settings + meta с диска);
- EOF-маркер консоли и строки-сводки `/list` отфильтровываются как сейчас.

Известные апстрим-особенности (перенос bug-for-bug, чинить осознанно на UI-этапах):
- `manager.rs`: при установке forge stage эмитится с `id = "install"` (литерал, не id
  сервера) — UI этапов 2/5e не сматчит это событие с сервером; при вёрстке UI
  прогресса установки показывать глобально или чинить id.
- `notify::Event::Stop` жил в командном слое (`stop_server` в lib.rs), а не в
  сервисах — при воссоздании команд UI не потерять (Start/Crash/Backup — на
  сервисном уровне сохранены).
- Структуры `StatusEvent/ConsoleLine/PlayersEvent/ExitEvent/DownloadProgress` в
  services остались как shapes для этапа 2 (сейчас не конструируются) —
  удалить либо задействовать при вёрстке шины; чистка обязательна на этапе 7.

## 4. Плагины и lifecycle Tauri → Slint

| Было | Стало |
|---|---|
| `tauri_plugin_dialog` | `rfd` (AsyncFileDialog; portal → GTK-фолбэк; 6 точек вызова, см. §6) |
| `tauri_plugin_shell` | `S:platform::open_url/open_path` |
| `tauri_plugin_autostart` | `services/autostart.rs`: запись/удаление `~/.config/autostart/mc-server-manager.desktop` (+ Windows HKCU Run через winreg, macOS LaunchAgent) |
| `.setup()`: create servers_dir | то же при старте UI |
| `.setup()`: setup_tray | этап 6: ksni (Linux) / `tray-icon` (Win/macOS) |
| `.setup()`: spawn авто-бэкап (interval 1 ч, `auto_backup_tick`) | tokio-task в main/lib до `slint::run_event_loop` |
| `.setup()`: spawn scheduler (20 с, `scheduler_tick`, guard по минуте) | то же |
| `.setup()`: spawn boot-autostart (3 с, `auto_start_on_boot`) | то же |
| `.on_window_event(CloseRequested)` → hide-to-tray | `close_requested` callback AppWindow: если tray_ok → hide, иначе настоящий выход |
| `RunEvent::ExitRequested/Exit` → `shutdown_servers` (stop_all) | после выхода из event loop: `block_on(stop_all)` |
| `RunEvent::ExitRequested` prevent_exit (tray) | окно только hide, event loop живёт |
| Quit из tray (`quitting=true`) | флаг + `slint::quit_event_loop()` |
| `Focused(true)` → ui_visible | callback `window-position/focus` (Slint window events) / фокус-хуки winit |
| window decorations false, drag-region | нативные декорации (v1) |

## 5. Фоновые задачи (сохранить все)

| Задача | Период | Логика |
|---|---|---|
| auto_backup_tick | 1 ч | для каждого сервера `auto_backup_days>0` и не-running: бэкап всех миров если новейший бэкап > N суток; retention `auto_backup_keep`; notify Backup |
| scheduler_tick | 20 с | `schedule[{day,hour,minute,action}]` → start/stop; guard от повторного срабатывания в течение минуты |
| boot_autostart | через 3 с | запуск всех серверов с `auto_start_on_boot` |
| watchdog (per server) | 1 с | `try_wait`; смерть → emit stopped+exit, notify Crash, авто-рестарт при флаге |
| console_readers ×2 | поток | stdout/stderr → RingBuffer(`settings.console_max_lines`) → событие консоли + парсинг игроков |
| spawn_metrics | 1 с / 15 с | sysinfo targeted refresh по PID |
| auto_backup стартовый тик | сразу | tokio interval тикает немедленно — поведение сохранить |

## 6. Экраны UI → Slint-компоненты

Роутинг: `AppWindow.current-screen: string` ∈ `servers|server|settings|wizard|import`,
`server-id: string`. Навигация коллбеком `navigate(screen, id)`.

| Было (Svelte) | Стало (.slint) | Команды/события (см. §2/§3) | Особенности |
|---|---|---|---|
| App.svelte + Header | `appwindow.slint` | все события §3, зум → scale | globals: Theme, Toasts, Servers, Downloads, Settings |
| ServersPage + ServerCard | `servers-screen.slint` | list_servers, start/stop/restart/delete, server_icon_get | сетка карточек, статус-точка, игроки/CPU/RAM, confirm-диалоги, пустое состояние, поллинг 4 с + события |
| ServerPage (дашборд+таббар) | `server-screen.slint` | stop/start/restart/kill/delete | состав табов от ядра: proxy → overview/launch/logs/config(players)/players/files; обычный → +mods/plugins +worlds |
| OverviewTab (+Console) | `overview-tab.slint` + `console.slint` | server_status, server_ping (3 с), detect_java, server_set_java, server_java_resolve, console_* | 4 карточки (Status/Memory/CPU/Java), Java-диалог (Auto + список), консоль 520px внизу |
| LogsTab | `logs-tab.slint` | server_logs (поллинг 2 с при running) | Follow-автоскролл, Copy (clipboard), счётчик строк/truncated |
| PlayersTab | `players-tab.slint` | get_players (5 с), run_command, server-players | онлайн-список (аватар mc-heads.net — Image с fallback), Kick/Ban/Op, whitelist/ops/bans + инпуты, proxy-команды |
| ConfigTab | `config-tab.slint` | properties_get/set, icon_get/set, export_server | Quick-настройки (20 ключей), Raw-текст, MOTD (текстовое превью без анимации &k), иконка 64×64 + rfd/dnd, «Unsaved changes», confirm при сбросе |
| LaunchTab | `launch-tab.slint` | launch_command, update_config, fetch_*, change_version | RAM, пресеты JVM (auto/aikar/vanilla/custom)+args, schedule-редактор, смена версии (confirm + прогресс скачивания) |
| ModsTab | `mods-tab.slint` | см. §2 моды | поиск Modrinth/CurseForge, карточки с иконками, expand-галерея (≤6), список установленных + toggle/update/delete |
| WorldsTab | `worlds-tab.slint` | см. §2 миры | карточки миров, бэкапы-диалог (auto days/keep, restore/rename/delete), датапаки (toggle/install/download/Modrinth-диалог), геймрулы/difficulty через run_command |
| FilesTab + CodeEditor | `files-tab.slint` + `editor-dialog.slint` | см. §2 файлы | breadcrumb, сортировка, list/grid, мультивыделение (ctrl/клик), буфер copy/cut/paste, zip/unzip, dnd-upload, image-viewer, текст-редактор (TextEdit, подсветка вне v1), binary-детект |
| VelocityTab | `velocity-tab.slint` | velocity_* | bind/motd, свитчи, forwarding mode, secret+generate, registered servers + Add-диалог |
| WizardPage | `wizard-screen.slint` | create_server, fetch_*, detect_java, download:progress, server-stage | одна форма: имя, ядро (10), версия (+snapshots), loader, Java major, RAM, EULA; прогресс + стадия |
| ImportPage | `import-screen.slint` | import_pack, imp:progress, rfd | дропзона + выбор файла, Java 21/17/8, RAM, EULA, стадия импорта |
| SettingsPage | `settings-screen.slint` | get/set_settings, detect_java, rfd, autostart | поиск-фильтр по категориям, язык en/ru, servers_dir + rfd, RAM-дефолты, CF-ключ, Java-оверрайды, ui_scale, tray-switch, автозапуск, 7 тем + custom (10 цветов), уведомления (5 свитчей) |
| Toasts.svelte | global `Toasts` | — | push(msg, kind), авто-скрытие 4.5 с, bottom-right |
| Dialog/ConfirmDialog | `dialog.slint` / `confirm-dialog.slint` | — | backdrop-клик, danger-вариант; нативные `confirm()` из Worlds/Config заменить на ConfirmDialog |

Консольные детали (Console.svelte): scrollback ≈8000 строк, история команд до 50
(↑/↓), автокомплит 34 slash-команд с хинтами (Tab/Ctrl+↑↓/Esc/клик), Clear,
индикатор booted, фильтр строк-сводок `/list`.

## 7. Точки развязки от tauri (размочка этапа 1a)

| Модуль | Что убрать | Как |
|---|---|---|
| `server/process.rs` | `&AppHandle` в start/stop/stop_all/kill; `app.state().ui_visible`; `tauri::async_runtime::spawn`; Emitter | `&dyn EventSink` (status/console/players/exit/metrics), `Arc<AtomicBool>` ui_visible, `tokio::spawn` |
| `server/manager.rs` | `&AppHandle` в create_server/change_version/install_forge (emit_stage) | `&dyn EventSink::stage` |
| `utils/download.rs` | `&AppHandle` + emit download:progress | `&dyn EventSink::progress` (Option — прогресс опционален) |
| `importer/{mod,mrpack,cfzip,loader}.rs` | `&AppHandle` проброс, emit imp:progress | `&dyn EventSink` |
| `tray_ksni.rs` | `tauri::AppHandle/Manager` | слабый канал/UI-handles (этап 6) |
| `lib.rs` | весь tauri Builder, 79 команд, window/run-события | точка входа Slint: коллбеки → сервисы, dispatcher шины |

Всё остальное (`settings`, `notify`, `server/{files,players,worlds,velocity,jvm,
installers,metrics,mod_icons,properties,world_config,export,java}`, `api/*`,
`utils/*`) — уже чистое, переносится без изменений (переезд в `services/`).

## 8. Хранение данных (не менять)

- `<config_dir>/mc-server-manager/settings.json` — глобальные настройки
  (`#[serde(default)]` на всех поздних полях — сохранить).
- `<settings.servers_dir>/<id>/server.json` — ServerMeta (21 поле, все
  поздние — `@default`); id = slug (транслитерация кириллицы, `-2/-3` коллизии).
- `<server>/`: `eula.txt`, `server.properties` (writer с `\uXXXX` 4-значными
  эскейпами — регрессия зафиксирована тестом), `velocity.toml` (TOML, точные
  ключи), `logs/latest.log`, `whitelist/banned-players/banned-ips/ops/usercache.json`,
  `server-icon.png`, `backups/<world>-YYYYmmdd-HHMMSS.zip`, `<world>/datapacks/` +
  `.disabled/`, `<servers_dir>/exports/*.mrpack`.
- Кэш иконок Modrinth и игроков — в памяти (не файлы).
- `settings.json` поля: servers_dir, java_overrides (BTreeMap<u32,String>),
  curseforge_api_key, min/max_ram_default, console_max_lines, ui_scale, theme,
  tray_enabled, lang, custom_theme (10 hex), notify_* (5 булевых).

## 9. Орфаны (не переносятся)

`VelocityPage.svelte`, `ConsoleTab.svelte`, `Sparkline.svelte`, `StatCard.svelte`,
`modsApi.versions` (без UI) — мёртвый код, в Slint не мигрируют. Сервисная
функция версий Modrinth сохраняется.

## 10. Платформенно-специфичное

| Что | Где | Судьба |
|---|---|---|
| ksni-трей (Linux), 64×64 ARGB `tray.argb` | tray_ksni.rs | остаётся, развязать от tauri (этап 6) |
| tauri::tray (Win/macOS) | lib.rs setup_tray | крейт `tray-icon` (этап 6) |
| winreg: Java в реестре | server/java.rs | остаётся |
| CREATE_NO_WINDOW для дочерних | utils/console.rs | остаётся |
| `WEBKIT_DISABLE_DMABUF_RENDERER`, `fix_xkb_data_path` | main.rs | DROP (WebKitGTK исчезает) |
| Nix store / Prism Launcher / Flatpak Java-кандидаты | server/java.rs | остаётся |
| exit-code из сигнала (`#[cfg(unix)]`) | process.rs | остаётся |
| SLINT_SCALE_FACTOR вместо ui_scale зума | — | новое (v1: применяется при старте) |

## 11. Тесты

Существующие 11 (`java` ×5, `worlds` ×3, `props` ×1, `slug` ×2) — сохранить
и перенести вместе с модулями. Добавить: тесты шины событий (EventSink →
канал), тесты развязанных progress-коллбеков, тест генерации autostart .desktop.

## 12. Статус переноса

| Этап | Объём | Статус |
|---|---|---|
| 0 | эта карта | ✅ |
| 1 | развязка + каркас Slint | ✅ |
| 2 | Servers | ✅ (MCP-прогон + ревью, тосты/delete-гврды исправлены по ревью) |
| 3 | Console + Logs | ✅ (44 lib + 1 GUI smoke, MCP-прогон и повторная проверка фиксов, ревью без блокирующих замечаний) |
| 4 | Settings + Launch | ✅ (64 lib + 3 integration, MCP, ревью и финальная Nix-сборка; ограничения — docs/stage4-gui-check.md) |
| 5a | Files + Editor | ✅ (78 lib + 4 integration, MCP, ревью и Nix; native Wayland DnD недоступен, загрузка через Upload) |
| 5b | Worlds + бэкапы + датапаки | ✅ (98 lib + 5 integration, MCP, ревью и финальная Nix-сборка; ограничения — stage5b-gui-check.md) |
| 5c | Mods/Plugins | ✅ (114 lib + 6 integration, fmt/clippy/MCP build, offline headless MCP, ревью с recheck и финальная Nix-сборка; ограничения — stage5c-gui-check.md) |
| 5d | Players + Config + Velocity | ✅ (142 lib + 7 integration, fmt/clippy/MCP build, offline headless MCP, ревью с rechecks и финальная Nix-сборка; ограничения — ui-contract §15 и stage5d-gui-check.md) |
| 5e | Wizard + Import + export | ✅ (181 lib + 8 integration, fmt/clippy/MCP build, offline headless MCP, независимая проверка архивов, ревью с recheck и финальная Nix-сборка; ограничения — ui-contract §16 и stage5e-gui-check.md) |
| 6 | Tray + notify | ✅ (197 lib + 9 integration, fmt/clippy/MCP build, native niri/SNI functional, ревью с recheck и финальная Nix-сборка. Визуальные tray/toast и Win/macOS не подтверждены — docs/stage6-gui-check.md) |
| 7 | демонтаж + flake + CI | ✅ (app/ + GPL-3.0-only, legacy cleanup, 199 lib + 9 GUI + 7 packaging, lint/audit, review/recheck, свежая Nix-сборка и native packaged GUI; standalone installers/Win/macOS не запускались — stage7-check.md) |
| 8 | финальная проверка | ✅ (согласованный combined offline scope):200 lib +9 GUI +7 packaging +18 Python, fmt/clippy/MCP/lints/schema/audit, ещё3 полных production-chain прогона, native Wayland semantic workflows всех основных экранов, независимые review/recheck без BLOCKER/MAJOR, свежая финальная Nix-сборка и actual release native smoke вне devShell PASS. Полная command/screen/event матрица, canary/ZIP/hash/legacy-format проверки и точные доказательства — docs/stage8-check.md. Native размер946×1035; EN/RU1280×820 и940×620 — automated presentation, не native. Standalone installers/Win/macOS/live services и tray/toast visuals остаются отдельными внешними checkpoint, не сертифицированы; release/commit/upload не выполнялись. |
