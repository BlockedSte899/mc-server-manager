# Stage 4 GUI checkpoint — Settings + Launch

**Живой GUI ещё не запускался в 4a/4b.** Ниже безопасный рецепт для gui-tester после
Launch. Не менять настоящий HOME/XDG settings, не открывать существующие
серверы. Не использовать реальный CurseForge token в fixtures/скриншотах.

## Изоляция запуска

Сначала собрать из обычного devShell (не менять HOME при cargo/nix).
Изоляцию применять только к уже собранному бинарнику:

```sh
nix develop -c -- cargo build --features slint/mcp
ROOT="$PWD/.opencode/tmp/stage4-gui-fixture"
mkdir -p "$ROOT/home" "$ROOT/config/mc-server-manager" "$ROOT/data" \
  "$ROOT/servers" "$ROOT/fake-jdk/bin"
cat > "$ROOT/fake-jdk/bin/java" <<'JAVA'
#!/bin/sh
if [ "$1" = "-version" ]; then
  printf 'openjdk version "21.0.4" Temurin\n' >&2
  exit 0
fi
printf 'Fixture Java only; no Minecraft process started.\n' >&2
exit 1
JAVA
chmod +x "$ROOT/fake-jdk/bin/java"
cat > "$ROOT/config/mc-server-manager/settings.json" <<SETTINGS
{
  "servers_dir": "$ROOT/servers",
  "java_overrides": {"21":"$ROOT/fake-jdk/bin/java"},
  "min_ram_default": 2048, "max_ram_default": 4096,
  "console_max_lines": 7654, "ui_scale": 100,
  "theme": "dark", "lang": "en", "tray_enabled": true,
  "notify_desktop": false, "notify_on_start": false,
  "notify_on_stop": false, "notify_on_crash": false,
  "notify_on_backup": false,
  "future_fixture_key": {"preserve":true}
}
SETTINGS
# Preserve XDG_RUNTIME_DIR/session DBus and Wayland DISPLAY from test session.
# Autostart will write ONLY $ROOT/config/autostart/mc-server-manager.desktop.
env HOME="$ROOT/home" XDG_CONFIG_HOME="$ROOT/config" XDG_DATA_HOME="$ROOT/data" \
  JAVA_HOME="$ROOT/fake-jdk" SLINT_MCP_PORT=9223 SLINT_EMIT_DEBUG_INFO=1 \
  ./target/debug/mc-server-manager
```

GUI запускает только gui-tester. При отсутствии дисплея добавить
`SLINT_BACKEND=headless` (функциональный MCP, не desktop portal).
Не запускать ROOT/config/autostart desktop-файл; сам Save автозапуска только
создаёт файл и **не запускает** приложение. После прогона выключить startup,
проверить удаление **изолированного** файла, завершить fixture-процесс и убрать
fixture каталог. Не вызывать ни desktop-entry, ни настоящий session login.

Discovery в живом приложении включает fake JAVA_HOME и также штатные
read-only system/Nix/launcher candidates; только version probes, не серверы.
Headless автоматические тесты вместо system scanner inject explicit candidate
fake Java с тем же production probe и bounded timeout. Нет скачиваний.

## Settings checklist

Состояния читать через постоянные `AppWindow::probe-settings-*`,
`AppWindow::probe-theme-id`; ids полей и кнопок — docs/ui-contract.md §10.
Клики/ввод — по ids/actions, не по абсолютным координатам.

1. Servers → Settings; loading завершён, directory fixture, console lines7654.
2. Categories All/General/Servers/Java/Interface/Notifications; search `RAM`,
   `тема`, `язык`, `уведом`; category/query пересекаются.
3. Min64/invalid text, max<min → Save error, файл/core не изменились.
   Исправить1024/3072 → Save, Back/open → значения persisted.
4. Путь вручную, Choose folder: cancellation сохраняет draft. Не выбирать
   настоящий пользовательский каталог. Existing servers не перемещаются.
5. Java Re-scan → fake21 major/path/vendor/source; override add/replace/remove.
6. По очереди7 themes + Custom.10 HEX, swatches, #abc→#aabbcc при Save;
   невалидный цвет rejected; Reset to default; Back discards unsaved preview.
7. RU фактически меняет heading/save/categories/servers/console/log labels;
   EN восстанавливает. Back без Save возвращает committed language/theme.
8. UI scale75..200 select; restart-required явно виден; tray pending-stage6
   явно виден.5 notification switches сохраняются. Без изменения startup
   любые Save **не создают** autostart entry.
9. Явный startup ON + Save создаёт entry под isolated XDG; OFF+Save удаляет;
   Back до Save ничего не делает. Проверить корректную кавычку Exec.
10. Unknown future_fixture_key и console_max_lines сохраняются после Save.
    Password masked; не вводить реальный token, не читать token в probe.

Один screenshot Settings; после4b один screenshot Launch. Возможные сбои
фиксировать отдельно от результатов headless; не помечать этап4✅ заранее.

## Автоматическое покрытие

Гейт 4a (2026-11-01): `nix develop -c -- bash -c 'set -euo pipefail;
cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings;
cargo test --workspace; cargo build --features slint/mcp'` — PASS.
50 lib tests + 2 integration tests, 0 failed; production Settings сценарии
включены в общий lib GUI test с обязательным completed-marker (event loop
не может выйти раньше последнего assertion). Лог: `.opencode/tmp/stage4a-check.log`.
Дополнительно проверено:578/578 legacy dictionary keys присутствуют в PO
(672 уникальных msgid, включая header); `git diff --check` — PASS.

- Pure validation/serde/atomic write/mode, exact palettes/custom fallback,
  Linux escaping/idempotency/Hidden/disabled/FS errors.
- Production bridge headless (`server_view::tests` продолжает тем же event loop
  `settings_view::tests::checks`): real navigation, query keyboard/category,
  form key editing, Save/reopen, invalid RAM/custom, actual RU/EN text,
  theme/language discard, normalized HEX, override save, fake version probe,
  generation-guarded scan/picker, failed save leaves core old + startup rollback,
  late Save retains newer draft, unrelated Save never enables autostart.
- Pure core transaction test: running directory refusal, stale start snapshot
  refused before spawning. Все пути injected temporary roots.
- `tests/settings_ui.rs`: independent headless presentation, context,
  formatted multiline Java, real RU plural0/1/2/5/21, EN restore, no key probe.
- `tests/ui_smoke.rs` сохранён; placeholder navigation теперь использует
  Import, так как Settings больше не placeholder.

## Честные ограничения

- Linux rfd0.15.4 только `xdg-portal + tokio` (без gtk3 compile backend).
  Нужен FileChooser portal provider GTK/GNOME/KDE; один wlroots provider
  недостаточен. Headless не поднимает portal. rfd pick_folder API возвращает
  Option, поэтому dismiss и ошибка portal представлены как None (draft не
  меняется); отдельное нативное сообщение об ошибке не предоставляется rfd.
- macOS startup явно unsupported; Windows HKCU Run реализован, но здесь не
  проверен на ОС. Windows StartupApproved (ручное отключение через Task Manager)
  пока не учитывается.
- Нативные Slint scrollbar/window chrome остаются dark scheme, обычные поля,
  checkboxes, scale dropdown и content полностью используют Theme.
- ru.po содержит все578 ключей legacy dictionary плюс новые native строки;
  существующие named placeholders будущим табам нужно использовать либо
  осознанно переносить на позиционные Slint placeholders.
- UI scale restart-only; tray фактический lifecycle — этап6. Сети Minecraft,
  реальный логин/автозапуск, внешняя CurseForge web page в тестах не выполнялись.

## Launch fixture (4b)

К изолированному ROOT выше добавить **до запуска** два fixture server.json.
Никаких EULA/download/OS startup не требуется. Пустой jar — только marker,
fake Java откажется запускать Minecraft. Не нажимать Start в этом сценарии.

```sh
for ID in alpha beta; do
  mkdir -p "$ROOT/servers/$ID/logs"
  printf 'fixture-only; not a runnable jar\n' > "$ROOT/servers/$ID/server.jar"
  printf 'fixture world marker, do not change\n' > "$ROOT/servers/$ID/world-marker"
  printf 'fixture log\n' > "$ROOT/servers/$ID/logs/latest.log"
  cat > "$ROOT/servers/$ID/server.json" <<META
{
  "id":"$ID", "name":"Fixture $ID", "java":21,
  "core":"fabric", "mc_version":"1.20.4", "loader_version":"0.15.0",
  "jar":"server.jar", "min_ram":512, "max_ram":2048,
  "created_at":"2026-11-01T00:00:00Z", "is_proxy":false,
  "auto_start_on_boot":false, "auto_restart_on_crash":false,
  "auto_backup_days":0, "auto_backup_keep":0, "schedule":[],
  "future_fixture_field":{"preserve":true}
}
META
done
```

Для фактического saved-RU запуска в isolated settings выставить `"lang":"ru"`
и theme=nord/custom; не ограничиваться ручной select translation через MCP.
Ids не зависят от языка, root probes перечислены §11 ui-contract. Java21 Auto
должен разрешиться в fake override, не в пользовательскую Java. В fixture
не включать automation с реальными start rules на текущую минуту. Допустим
только stop rule04:00. Для проверки persistence ON startup/watchdog выключить
обратно до restart приложения (иначе штатный boot через3s запускает fake child).

### Launch checklist для gui-tester

1. Open Alpha → Launch. Loading=false, RAM512/2048, preset auto,
   Java Auto21 resolved fake path; command -Xms512M -Xmx2048M -jar …/server.jar
   nogui. Проверить реальные RU heading/buttons/Java labels после saved-RU boot.
2. Ввод garbage/64 в min либо max<min → Save error, server.json побайтно старый.
   Исправить768/3072, Custom args `-Dfixture=true`, Save. Console/Logs и обратно
   не теряют несохранённую редакцию. Back/open сохраняют только saved значения.
3. Add rule every04:00 stop, edit minute30, Save schedule, reopen; Remove rule,
   Save schedule, reopen →0. Неверные hour25/minute60 отклоняются без записи.
4. Manual fake-java path через поле, Save/reopen; затем Auto+Save снимает
   java_path override (`java_path:null` допустим как прежний serde Option
   формат; отсутствие ключа также читается), major21 остаётся. Missing path явно виден в preview-error,
   команда пустая, а не ложный default. Re-scan read-only, discovery не меняет
   выбор. Picker dismiss не меняет draft (headless portal не доступен).
5. Unsaved RAM, быстро Alpha→Beta→Alpha; final draft соответствует Alpha saved,
   поздние jobs не меняют selected-server. Header/Console/Logs работают как3.
6. Change version: current MC+loader initial values. Может обращаться к
   read-only remote catalogs; при сетевом сбое error **виден**, manual fields
   остаются доступны. Ввести MC1.21.1/loader0.16.0 только как draft.
7. I understand/change → **второе подтверждение**, Cancel-confirm возвращает
   к version dialog; Cancel-version закрывает. До/после byte-compare metadata,
   jar и world-marker. Ни запрос Apply, ни Cancel не должны скачивать core.
   В native fixture **не нажимать confirm-apply**: это реальная установка.
8. Один screenshot Launch при обычной ширине1280 (дополнительные screenshot
   каждого состояния не нужны). Для элементов вне viewport ScrollView scroll,
   не искать их по координатам. State — постоянные probe-launch-*.

### Offline apply: только production headless tests, не MCP fixture

Production binary не содержит скрытого env/backend swap. Отдельный test harness
binary не добавлен: полноценный offline Apply проверяется в
`launch_view::tests::checks`, подключённом к единому lib GUI event loop.
Injected Catalog/VersionBackend заменяют только network/download; real
controllers, service reservations, stopped recheck, atomic metadata writes,
EventSink adapter, confirmation clicks и root getters остаются production.
Counter: cancel0 calls; confirmed failure1, explicit retry2. Failure сохраняет
jar/meta, success обновляет card/command; нет реального Minecraft download.
Нативный manager staging/download/commit отдельно покрыт local HTTP partial
body/failure и complete body/success (loopback, не Minecraft internet).
Дополнительно fake installer executable проходит production Fabric/Quilt/
Forge branches: проверяются private runtime publish, Forge argfile library
prefix, Fabric/Quilt gameJarPath и сохранение world marker. Это не запуск
подлинных loader installers и не Minecraft boot. Java preview имеет отдельный
injected resolver barrier, который после release вызывает real server_java;
поздний invalid path не может затереть уже разрешённый более новый Auto.

MCP live GUI таким образом проверяет read-only catalog+warning+Cancel, **не**
всю offline установку. Отчёт gui-tester обязан разделить это с headless test
результатом, не выдавать mocked apply за реальную установку Fabric/Forge.

## Фактический гейт 4b (2026-11-01)

`nix develop -c -- bash -c 'set -euo pipefail; cargo fmt --all;
cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace;
cargo build --features slint/mcp'` — **PASS**, финальное дерево после добавления
scrollable version dialog. Лог `.opencode/tmp/stage4b-check.log`.
61 lib tests + 3 integration tests, 0 failed. Production Console/Logs/Settings/
Launch объединены в один lib GUI test с completed marker; presentation
integration tests: ui_smoke, settings_ui, launch_ui. Launch presentation также
проверяет доступность dialog footer при960×640 с длинной ошибкой каталога.
`git diff --check` — PASS. Все новые статические Launch @tr имеют RU entries;
каталог721 уникальный msgid (включая header). Stage4 остаётся pending GUI/review,
не ✅; реальные Minecraft downloads/installers/boot не выполнялись.

## Review fixes: автоматические регрессии

- Loading: production controllers + настоящие key events. Settings first-open
  с уже включённым startup блокирует OS read через Condvar; RAM edit/callbacks
  до baseline не меняют revision, unrelated Save оставляет startup ON,0 OS
  writes. Launch Alpha→Beta с max4096 блокирует real settings snapshot mutex;
  draft controls/focus отсутствуют, callbacks не меняют revision, после release
  редактирование только min + Save сохраняет Beta max4096. Новые барьеры без
  sleep; существующие late preview/picker/save и tab draft checks сохранены.
- Forge: characteristic1.20.1 argfile с modulepath/classpath/libraryDirectory,
  quoted values, spaces и Windows separators. Native fake installer проходит
  настоящий staging/publish в каталоге с пробелами; проверяются тот же `@file`
  в preview/Play, исходный cwd и неизменность world marker.
- Delete: single-thread blocking pool занят каналом, removal в очереди;
  abort async waiter сохраняет reservation, reserve/start/apply отклонены до
  освобождения worker и окончания удаления. Повторное удаление idempotent.
- Moved/malformed Alpha metadata с idBeta при reserved/running Beta: apply,
  save и fresh start отклонены до backend/spawn; counter0, spawn marker
  отсутствует, Beta metadata/jar/world побайтно прежние.
- Settings search height34–40px и usable content area проверяются headless
  при1280×820 и минимальном940×620; real search keys/filter checks сохранены.

API signatures и probes не переименованы; добавлен LaunchModel.ready,
root launch-ready и probe-launch-ready (форма/Save скрыты также после ошибки
baseline read). Новых @testable нет (Slint1.18.1, см. ui-contract §4).
Живой GUI в этом исправлении **не запускался**; review
baseline артефакты `.opencode/tmp/review4-baseline/` сохранены read-only.
Не изменены Option serialization, macOS unsupported, Windows untested,
portal-only file chooser и остальные перечисленные ограничения. Чекпоинт4
по-прежнему pending, migration-map не отмечен ✅.

Финальный review-fixes gate (2026-11-01): **PASS**, `cargo fmt --all`,
`cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`,
`cargo build --features slint/mcp` под `nix develop`. **64 lib +3 integration**,
0 failed (baseline61+3; добавлены3 отдельные service regressions, production
GUI/presentation regressions расширяют существующие tests). Лог:
`.opencode/tmp/stage4-review-fixes.log`; `git diff --check` — PASS.

Дополнительное доказательство чувствительности regressions: в отдельной
disposable source copy по одному возвращены7 старых дефектных patterns
(Launch loading, Settings loading, Forge replacement, delete guard lifetime,
apply identity, start identity, search stretch). Все7 variants скомпилировались
и упали на целевых assertions; production tree и review baseline не менялись.
Summary `.opencode/tmp/stage4-regression-mutations.log`, отдельные assertion
логи `.opencode/tmp/review4-mutation-proof/*.log`, воспроизводящий скрипт
`.opencode/tmp/review4-mutation-proof.py`. Geometry mutant воспроизводит
ровно прежние1232×313px при1280×820.

## Итог GUI/review checkpoint

Полный MCP-прогон production binary на изолированных HOME/XDG прошёл Settings
1–10 и Launch1–8. Проверены реальные RU-тексты и сохранённый RU после перезапуска,
семь тем/custom, validation/save/discard, Java/overrides, расписание и отмена смены
версии без изменений jar/metadata/world. `java_path:null` при Auto — совместимый
legacy-формат, а не ошибка. Настоящее применение версии/desktop portal/MC boot
не проверялись через MCP; offline apply покрыт автоматическими тестами выше.

После исправлений ревью проведён адресный повтор:

- Ревьюер подтвердил **resolved** для всех четырёх MAJOR и geometry MINOR.
- MCP: Search1232×36, ScrollView1232×606 при1280×820; поиск/category и RAM
  Save/reopen работают. Startup остался OFF, unrelated Save не создал entry.
- RU/theme preview и discard работают; Alpha512/2048 → Beta1024/4096 без
  старых значений, несохранённый Launch draft переживает Console/Logs.
- Блокировка формы во время быстрой загрузки проверена детерминированными
  production headless-тестами; MCP не успевал наблюдать промежуточное состояние.
- Финальный контрольный гейт: fmt/check, clippy `-D warnings`, **64 lib +3
  integration**, MCP build — PASS. `.opencode/tmp/stage4-final-check.log`.
- Nix-сборки снимка до review-fixes и финального снимка после фиксов — **PASS**.
  Git-flake не включает untracked файлы, поэтому используется
  source snapshot без изменения Git index. Лог `.opencode/tmp/stage4-final-nix-build.log`.

Артефакты: `.opencode/tmp/stage4-report.md`, `stage4-results.json`,
`stage4-fixed-results.json`, `stage4-settings-fixed.png`, `stage4-launch-fixed.png`.
Оба финальных скриншота просмотрены оркестратором. Fixtures и собственные app
процессы удалены/завершены, пользовательские данные и окна не изменены.

Платформенные ограничения из раздела выше остаются в силе. Коммитов нет.
