# Stage 5a — Files + Editor checkpoint

**Реальный GUI этим builder не запускался. GUI/review pending.** Не открывать
настоящие server folders, HOME/XDG settings/worlds/autostart. Stage3/4 changes
сохранены uncommitted; baseline для diff review —
`.opencode/tmp/stage5a-baseline/source.tar`, НЕ для восстановления рабочего дерева.

## Изолированный рецепт для gui-tester

Сборка — с обычным окружением. Изоляция только готового бинарника; не менять
HOME при cargo/nix (это нарушает доступ к toolchain/cache). Fixture-only пути:

```sh
nix develop -c -- cargo build --features slint/mcp
ROOT=$(mktemp -d "$PWD/.opencode/tmp/stage5a-gui.XXXXXX")
mkdir -p "$ROOT/home" "$ROOT/config/mc-server-manager" "$ROOT/data" \
  "$ROOT/cache" "$ROOT/servers" "$ROOT/uploads"
cat > "$ROOT/config/mc-server-manager/settings.json" <<EOF
{"servers_dir":"$ROOT/servers","lang":"en","theme":"dark","ui_scale":100,
 "tray_enabled":false,"notify_desktop":false,"notify_on_start":false,
 "notify_on_stop":false,"notify_on_crash":false,"notify_on_backup":false}
EOF
for ID in alpha beta; do
  mkdir -p "$ROOT/servers/$ID/nested/empty"
  cat > "$ROOT/servers/$ID/server.json" <<EOF
{"id":"$ID","name":"$ID","core":"vanilla","java":21,"mc_version":"fixture",
 "jar":"never-run.jar","min_ram":512,"max_ram":1024,"is_proxy":false,
 "created_at":"2026-11-01T00:00:00Z","auto_start_on_boot":false,
 "auto_restart_on_crash":false,"auto_backup_days":0,"schedule":[]}
EOF
  printf '%s original\nsecond line\n' "$ID" > "$ROOT/servers/$ID/a.txt"
  printf 'Other file\n' > "$ROOT/servers/$ID/b.txt"
  printf '\000\377binary\000' > "$ROOT/servers/$ID/binary.bin"
  printf '<svg xmlns="http://www.w3.org/2000/svg" width="24" height="16"><rect width="24" height="16" fill="red"/></svg>' > "$ROOT/servers/$ID/image.svg"
  printf 'upload fixture\n' > "$ROOT/uploads/$ID.txt"
done
# Produce fixture.zip through Files → select nested → Zip, then byte-check.
# No Java/start/export/backups/worlds actions are needed in this checkpoint.
# Preserve session XDG_RUNTIME_DIR/DBUS/WAYLAND_DISPLAY for native backend/portal.
env HOME="$ROOT/home" XDG_CONFIG_HOME="$ROOT/config" XDG_DATA_HOME="$ROOT/data" \
 XDG_CACHE_HOME="$ROOT/cache" SLINT_MCP_PORT=9223 SLINT_EMIT_DEBUG_INFO=1 \
 ./target/debug/mc-server-manager
```

GUI запускает только gui-tester. Для headless MCP можно добавить
`SLINT_BACKEND=headless`; это **не** проверка desktop portal/OS drops. Desktop
portal использует настоящий session service, поэтому выбирать только файлы
`$ROOT/uploads`; при любых действиях файлового менеджера не трогать иные пути.
Ни Launch/Java scans, ни Settings/autostart Save не нужны. После прогона завершить
только fixture process; удалить только напечатанный новый `$ROOT`.

## Checklist (проверять bytes после каждой mutation)

1. Alpha → Files: count/path/error/loading probes; root/up/breadcrumbs; list/grid,
   name/size/modified asc/desc, dirs first. Repeat at940×620 и1280×820.
2. Row click/deselect, Ctrl/Meta multi, checkboxes/Space, Select all toggle,
   selection count; Open/double-click directory; Refresh/empty/error recover.
3. New file/folder Enter; invalid `../escape`, slash, colon, dot — error, no write;
   existing name нельзя overwrite. Rename first selected, raw bytes preserved.
4. Delete multi → Cancel: byte-identical fixtures. Confirm: только зафиксированные
   targets; root недопустим, header/rows не кликаются сквозь модал.
5. Copy → nested Paste twice: suffix ` (1)`; Cut→Paste: consume only on success;
   Clear clipboard; Alpha→Beta/Back очищает root-bound clipboard.
6. Zip selection/all → named dialog; Cancel без output; ZIP не включает себя,
   nested empty directories сохраняются. Unzip в пустую папку; existing files
   conflict **не перезаписывает**, bad paths/symlinks/corruption error.
7. a.txt Editor: useful content area/toolbar bounds; Ctrl+S saves without closing,
   dirty baseline/linecount, edit+Esc→Cancel keeps edits, Close→Discard; Back/tab
   navigation callbacks with dirty требуют того же confirm. Binary error без
   TextEdit/Save. После external disk change Save показывает conflict, сохраняет
   draft и внешние bytes. Не менять server.json ради этого теста.
8. image.svg preview: name/size24×16; close/Esc. Broken image и >12MiB → error,
   файл неизменен. PNG/JPEG/GIF/WebP/BMP/ICO дополнительно по disposable fixtures.
9. Upload multi portal: только `$ROOT/uploads`; cancelled picker без writes.
   Picker после Back не импортирует в Beta/новый путь. Open folder должен открыть
   только текущую fixture папку (делать лишь в разрешённом native GUI checkpoint).
10. RU: Files/toolbar/confirmation/editor/image labels переведены; screenshots
    files/editor/image по одному на экран, `.opencode/tmp/stage5a-*.png`.

## Реальные native ограничения (не выдавать injection за OS smoke)

- Portal-only rfd0.15.4+tokio, без GTK fallback. В headless tests picker/opener
  инъецированы; реальный portal и OS opener **ещё не проверены**.
- Slint1.18.1 не содержит usable external-file DropArea. Использован exact
  `slint::winit_030::WinitWindowAccessor::on_winit_window_event`, feature
  `unstable-winit-030`; не форсируем backend. Других native window filters в
  проекте нет; unrelated events Propagate, будущие filters должны использовать
  этот общий hook, а не заменять его новым on_winit_window_event.
- Pinned winit0.30.13: X11 содержит Xdnd→DroppedFile, Wayland implementation
  **не эмитит DroppedFile/HoveredFile**. На niri/native Wayland внешний DnD
  недоступен upstream; пользоваться Upload. XWayland/X11 может дать Xdnd при
  соответствующем session/display, но live smoke не проводился. Windows/macOS
  wired через те же события и также не проверены здесь.
- Принимается batch DroppedFile на следующий UI turn, только активный Files без
  pending work/модалов/dirty editor; повторный snapshot guard до import. Тест
  вызывает тот же production handler и доказывает routing/cancellation, не
  доставку native Wayland событий.
- SVG: только standalone vector, no external/embedded image, filters/masks/clips/
  isolated layers/pattern fill or stroke; parsed-tree validation рекурсивно
  проверяет Path paints и Node.subroots до render/pixmap. Такие SVG явно error,
  не unchecked Slint decode. GIF первый
  frame. Raster≤8192/сторону,≤16Mi pixels, allocation128MiB; encoded≤12MiB.
- TextEdit — plain text без syntax/gutter; native control/scroll chrome остаётся
  Slint dark palette, Theme применяется к окружающему UI.
- Все symlinks запрещены (включая внутри root), не sandbox против внешнего
  adversarial TOCTOU. ZIP64 поддержан, multi-disk/trailing-data не поддержаны;
  cap10000 entries/512MiB extraction/16MiB declared directory/32MiB metadata reads.
  ZIP64 record_size/locator/physical bounds проверяются до ZipArchive allocation;
  extensible sector≤64KiB, EOCD32 comment≤65535, entry extra/comment≤65535 каждый.
  Bounded immutable metadata snapshot проверяет альтернативные ZIP64 candidates;
  fallback не читает payload (кроме fixed local headers30B для data_start).
  Prepended data и ambiguous oversized metadata candidates не поддержаны.
  No-clobber extraction may leave **new** files on publish I/O failure, никогда
  не повреждает existing files. Нет promises filesystem-wide transaction.

## Автоматическая проверка

Полная production цепочка headless: `server_view`→`settings_view`→`launch_view`
→`files_view::tests::checks`, один event loop + completion marker. Real pointer/
keyboard на fixture FS: sort/grid/selection/breadcrumbs/create/rename/Delete
Cancel+Confirm/copy/cut/paste/editor Ctrl+S/conflict/discard/image/binary,
picker/drop/opener seams, A→B→A reads/new document/late Save/new edits/rootchange.
Blocking barriers и cancellation test проверяют lifetime reservation; ни network,
Java, desktop programs, portal, HOME/XDG user files не запускаются/не меняются.
Pure tests покрывают confinement/nonexistent ancestors/links, collisions/self/
descendant guard, ZIP emptydirs/traversal/symlink/corrupt/conflicts/limits,
binary/2MiB/image12MiB/dimensions и atomic permissions/conflict Save.
`tests/files_ui.rs`: RU/probes, disabled controls, editor geometry min/default.

Gate command (лог — `.opencode/tmp/stage5a-check.log`):
```sh
nix develop -c -- bash -c 'set -euo pipefail; cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; cargo build --features slint/mcp' >.opencode/tmp/stage5a-check.log 2>&1
```
Nix snapshot build, real MCP/gui-tester и diff review — следующие шаги
оркестратора; 5a не отмечен ✅ до этих проверок.

Builder gate 2026-11-01: **fmt / clippy -D warnings / 74 lib + 4 integration /
MCP build / git diff --check PASS**. Baseline64lib+3integration сохранён;
новые9 filesystem/media tests +1 cancellation test, production GUI-chain
расширена Files-сценариями. Лог — stage5a-check.log. Nix build не запускался.

## Checkpoint: GUI и исправления ревью

- Полный MCP-прогон production binary:80 записей, filesystem bytes проверены
  после mutations/Cancel; CRUD, clipboard, ZIP, editor conflict/discard/Save,
  images и RU работают. Использованы только disposable HOME/XDG/fixture файлы.
- Найдены и исправлены F1/F2: выбор строки пересоздавал model/FocusScope,
  сбрасывая keyboard focus и double-click history. Selection/select-all теперь
  обновляют строки существующей модели. Адресный MCP-повтор list/grid: Space
  меняет selection, Enter открывает файл, Esc закрывает, double-click папки
  переходит в nested, реальные интервалы205/178мс. Save меняет только fixture.
- Ревью выявило два allocation-limit bypass: ZIP64 extensible data и SVG Pattern
  paints. До library parsing/render добавлены проверка ZIP64 record bounds и
  cap64KiB extensions, immutable metadata snapshot и запрет Pattern fill/stroke
  во всех parsed subroots. Маленький корректный ZIP64 с extensions работает.
  Регрессии выполняются в memory-limited subprocess: clean Err вместо abort,
  наблюдавшийся RSS21–24MiB. Запускать hostile allocation proofs без лимита нельзя.
- Rename теперь отвергает существующий dangling symlink destination, не заменяя
  его файлом. Источники и ссылки в regression byte-identical после отказа.
- Адресный code-review подтвердил resolved всех4findings; новых существенных
  замечаний нет. Один запуск общего GUI-test достиг timeout65с; повтор прошёл
  за24.77с. Финальный контрольный гейт оркестратора78lib+4integration прошёл,
  lib-suite21.60с. Повторяемый timing-дефект не подтверждён.
- fmt/check, clippy `-D warnings`, MCP build и `git diff --check` — PASS.
  `.opencode/tmp/stage5a-final-check.log`, `stage5a-review-fixes.log`.
- Финальная Nix-сборка source snapshot — **PASS**, лог
  `.opencode/tmp/stage5a-nix-build.log` (новые untracked входят без git add).
- Скриншоты: `.opencode/tmp/stage5a-files-fixed.png`, `stage5a-editor.png`,
  `stage5a-image.png`; просмотрены оркестратором. Отчёты `stage5a-report.md`,
  `stage5a-results.json`, `stage5a-fixed-results.json` и
  `stage5a-review-fixes-report.md` в той же ignored runtime directory.
- Exact own PIDs завершены, новые fixture roots удалены, MCP9223 свободен;
  server.json и protected marker не изменены. Коммитов нет.

Stage5b–e ещё не реализованы. Native Wayland DnD остаётся upstream unsupported;
Upload доступен через portal, но сам desktop portal/opener не проверялся live.

## Review fixes (не новый live GUI verdict)

Исходные evidence `.opencode/tmp/review5a-proof-results.log` и
`review5a-svg-proof-results.log`: sparse ZIP64 вызвал abort allocation1GiB при
RLIMIT_AS512MiB; SVG16×16 с pattern32768² — abort allocation4GiB; Rename
заменил dangling symlink. Исправлены pre-allocation ZIP64 bounds, recursive
parsed Pattern rejection и destination entry detection. Тест
`hostile_media_memory_limited_subprocesses` вызывает production services только
в subprocess с RLIMIT_AS512MiB/CPU10s/wall20s, exact helper+child-only env:
sparse ZIP641GiB, corrupt outer directory/fallback, SVG fill/stroke/nested/marker
patterns. Проверяет clean Err/exit0/no writes; печатает VmHWM, не создаёт giant
resident buffer. Small ZIP64 payload, sectors0/12/65536B и comment65535B извлекаются;
underflow/overflow/mismatched lengths отвергаются.

F1/F2 из `stage5a-report.md` исправлены stable VecModel/set_row_data для selection
и select-all. Unified production testing-backend chain проверяет list **и** grid:
реальный click→Space deselect→Enter editor без restore focus; model/old handle
живы после selection/all; два pointer-click с event-loop interval100ms и fresh
lookup второго handle открывают nested. Отдельные single-click тесты отделены от
doubleclick interval. Sort/checkbox/Ctrl/multi-select existing coverage сохранена.
Это автоматический production event-loop regression, **не** повтор MCP/OS smoke.
Контракт callback/property не менялся; pinned Slint1.18.1 по-прежнему использует
TestProbe, а не отсутствующий в этой версии @testable. Stage5a ещё не ✅:
нужны независимые review и повторный MCP F1/F2; native ограничения выше остаются.

Review-fix gate: **fmt / clippy --workspace --all-targets -D warnings /
78 lib +4 integration / build --features slint/mcp PASS**; исходные74lib+4integration
сохранены, добавлены4 lib tests (включая subprocess worker), production-chain
расширена F1/F2 regressions. Лог `.opencode/tmp/stage5a-review-fixes.log`.
Неизменённый reviewer `review5a-proof.rs` перелинкован с исправленным rlib:
ZIP/SVG/Rename теперь exit0 + Err, link/source/out bytes сохранены. Только
memory-limited запуск: `.opencode/tmp/review5a-fixed-proof-run.pl`;
proof +6 subprocess regression results — `review5a-proof-fixed-results.log`.
VmHWM regression workers21332–23688KiB (fallback самый большой), без abort/hang.
