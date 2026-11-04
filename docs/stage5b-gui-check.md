# Stage 5b — Worlds / Backups / Datapacks checkpoint

**Builder не запускал реальный GUI. GUI/MCP и code-review pending; 5b не ✅.**
Stage3/4/5a modified/untracked сохранены, commits/reset/stash не выполнялись.
Baseline `.opencode/tmp/stage5b-baseline/source.tar` только для read-only review,
не восстанавливать поверх рабочего дерева. `.opencode/agent/*.md` model/variant
настройки пользователя builder не меняет.

## Изолированный рецепт следующему gui-tester

Собрать с обычным окружением (не менять HOME при cargo/nix):

```sh
nix develop -c -- cargo build --features slint/mcp
ROOT=$(mktemp -d "$PWD/.opencode/tmp/stage5b-gui.XXXXXX")
printf 'Fixture root: %s\n' "$ROOT"
mkdir -p "$ROOT/home" "$ROOT/config/mc-server-manager" "$ROOT/data" \
 "$ROOT/cache" "$ROOT/servers" "$ROOT/uploads/folder-pack"
cat > "$ROOT/config/mc-server-manager/settings.json" <<EOF
{"servers_dir":"$ROOT/servers","lang":"en","theme":"dark","ui_scale":100,
 "tray_enabled":false,"notify_desktop":false,"notify_on_start":false,
 "notify_on_stop":false,"notify_on_crash":false,"notify_on_backup":false}
EOF
# Raw Java NBT: root/Data/{RandomSeed=1,Difficulty=normal,hardcore=false,
# allowCommands=false,GameRules/doDaylightCycle="true"}. No Python/Node needed.
printf '\012\000\000\012\000\004Data\004\000\012RandomSeed\000\000\000\000\000\000\000\001\001\000\012Difficulty\002\001\000\010hardcore\000\001\000\015allowCommands\000\012\000\011GameRules\010\000\017doDaylightCycle\000\004true\000\000\000' > "$ROOT/level-fixture.dat"
for ID in alpha beta; do
  mkdir -p "$ROOT/servers/$ID"
  cat > "$ROOT/servers/$ID/server.json" <<EOF
{"id":"$ID","name":"$ID","core":"vanilla","java":21,"mc_version":"1.20.4",
 "jar":"never-run.jar","min_ram":512,"max_ram":1024,"is_proxy":false,
 "created_at":"2026-11-02T00:00:00Z","auto_start_on_boot":false,
 "auto_restart_on_crash":false,"auto_backup_days":0,"auto_backup_keep":0,
 "schedule":[]}
EOF
  printf 'level-name=world\n' > "$ROOT/servers/$ID/server.properties"
  printf 'fixture editor original\n' > "$ROOT/servers/$ID/a.txt"
  for WORLD in world second; do
    mkdir -p "$ROOT/servers/$ID/$WORLD/region" \
      "$ROOT/servers/$ID/$WORLD/datapacks/fixture-pack"
    cp "$ROOT/level-fixture.dat" "$ROOT/servers/$ID/$WORLD/level.dat"
    printf '%s/%s old region\n' "$ID" "$WORLD" > "$ROOT/servers/$ID/$WORLD/region/r.0.mca"
    printf '{"pack":{"pack_format":15,"description":"isolated fixture"}}\n' \
      > "$ROOT/servers/$ID/$WORLD/datapacks/fixture-pack/pack.mcmeta"
  done
done
mkdir -p "$ROOT/servers/alpha/world_nether/DIM-1/region" \
 "$ROOT/servers/alpha/world_the_end/DIM1/region" \
 "$ROOT/servers/alpha/world/DIM-1/region" "$ROOT/servers/alpha/world/DIM1/region"
cp "$ROOT/level-fixture.dat" "$ROOT/servers/alpha/world_nether/level.dat"
cp "$ROOT/level-fixture.dat" "$ROOT/servers/alpha/world_the_end/level.dat"
printf 'nether fixture\n' > "$ROOT/servers/alpha/world_nether/DIM-1/region/r.mca"
printf 'end fixture\n' > "$ROOT/servers/alpha/world_the_end/DIM1/region/r.mca"
cp "$ROOT/servers/alpha/world/datapacks/fixture-pack/pack.mcmeta" \
 "$ROOT/uploads/folder-pack/pack.mcmeta"
# Keep this mktemp root only. Preserve session XDG_RUNTIME_DIR/Wayland/DBus.
env HOME="$ROOT/home" XDG_CONFIG_HOME="$ROOT/config" XDG_DATA_HOME="$ROOT/data" \
 XDG_CACHE_HOME="$ROOT/cache" SLINT_MCP_PORT=9223 SLINT_EMIT_DEBUG_INFO=1 \
 ./target/debug/mc-server-manager
```

GUI запускает только gui-tester. Не Start/Launch/Java/Wizard/downloads: jar
намеренно отсутствует, данные не настоящий Minecraft. Для headless MCP можно
`SLINT_BACKEND=headless`, но это не native portal smoke. Проверять только
напечатанный новый `$ROOT`; по окончании остановить только свой PID и удалить
только этот mktemp root. Не читать/не изменять default HOME/XDG/user worlds.

## MCP checklist (bytes проверять после mutations и Cancel)

1. Alpha→Worlds: cards world/second/nether/end с size/modified/has-backup,
   probes count/loading/ready/error. Выбор world открывает settings: seed `1`,
   normal, false/false, doDaylightCycle=true. Повторный выбор снимает; Space и
   Return после pointer focus сохраняют работоспособность строк. Refresh;
   10-second poll только на активном видимом Worlds, нет Toast spam.
2. Min940×620/default1280×820: scroll/cards/right panel usable, offscreen controls
   доступны scroll. Offline Apply difficulty/gamerule disabled + reason. NBT
   не меняется. Running commands **не пробовать на настоящем MC**; их production
   stdin path покрыт fake shell child в headless lib test.
   Review regression: RU + EN, очень длинное имя мира и human-renamed ZIP.
   WorldRow actions теперь отдельной строкой: видимые «Бэкап»/«Удалить»,
   backup actions «Переименовать»/«Восстановить»/«Удалить», имя отдельно elided.
   Для MCP искать **прежний полный accessible-label с target**, не короткий
   display-label. accessible-description содержит фактический видимый Text.text;
   `ActionButton::button-text` даёт его bounds. Проверить не только button
   rectangles, но text bounds/no overlap и доступность правой панели при обоих
   размерах. Space и настоящий `Key::Return` уже проходят production test из
   row pointer focus; MCP unknown key encoding не повод менять handler.
3. Backup world создаёт первый disposable backup fixture. Повтор в ту же
   секунду/быстро — отдельный ZIP, исходный byte-identical. Backups count/list
   для всех миров. world/DIM-1/DIM1 остаются main-relative; Bukkit siblings
   входят с prefix. Stop-only policy и UI hint. Снимок before для region,
   level.dat, server.properties, server.json, second и всего Beta.
4. Backups auto-days=`bad`, `-1`, overflow → error, metadata неизменна. days0 /
   keep14 → Save, Close/Reopen сохраняет0/14. Проверить auto enable не возникает
   от иных controls. days0/keep0 вернут fixture к disabled/keep-forever.
5. Rename→Cancel без writes; Rename→human name.zip, collision error без
   overwrite. Restore dropdown выбирает явно world: Cancel сохраняет все bytes. Затем
   изменить **только** fixture world/region/r.0.mca, Restore→Confirm: восстановлен
   именно world + siblings, second/Beta/serverfiles неизменны, root/level.dat и
   root/region не появляются. Human-renamed backup восстанавливается.
6. Delete backup Cancel/Confirm. Delete world Cancel/Confirm на Alpha:
   main+nether+end и matching timestamp archives удалены, selected очищен,
   second/Beta неизменны. Human-renamed backups без узнаваемого timestamp
   намеренно сохраняются; foo не сопоставляется с foo-bar.
7. Datapacks fixture-pack: Disable→`.disabled`, Enable→назад; Delete Cancel и
   Confirm конкретного variant. Local Install folder через portal **только**
   `$ROOT/uploads/folder-pack`; cancel ничего не пишет; collision suffix.
   Native portal smoke только если разрешён в этом изолированном checkpoint;
   headless injected picker не выдавать за desktop portal.
8. URL/Modrinth dialogs/query/errors/RU. Реальный external network/install НЕ
   выполнять без отдельного разрешения. Native HTTP bounds/status/partial body
   проверены localhost server; catalog/version/newest-compatible/icon/ZIP install
   — injected production dependencies. Это не живой Modrinth smoke.
9. Alpha→Beta→Alpha/Back с pending reads/picker/download, per-world late load,
   actual directory epoch A→B→A покрыты deterministic headless barriers;
   ручной GUI дополнительно проверяет очищение forms/models и disabled children
   при загрузке. Files a.txt dirty→Worlds не обходит Discard confirmation.
10. RU labels/dialogs/reasons, theme-bound controls. По одному screenshot для
    Worlds, Backups, confirm, Modrinth, в `.opencode/tmp/stage5b-*.png`.

## Safety policy / compatibility / ограничения

- Точные API/probes/IDs/defaults и лимиты — `docs/ui-contract.md §13`.
- Старый ZIP layout сохранён: flattened main + prefixed Bukkit dimensions;
  root-prefixed main также поддержан. Target явный; неоднозначные архивы
  отклоняются, не «угадываются» в server root. Existing worlds обязательны.
  Review fix: suffix сам по себе не dimension evidence: notes_nether/readme.txt,
  notes_the_end/readme.txt и bare suffix files остаются внутри main. Legacy
  требует соответствующий DIM-1/DIM1 directory либо level.dat[_old]+region;
  root-prefixed main допускает level.dat[_old] с тем же source prefix. Общий
  prefix dimensions обязателен; flat level.dat-only suffix folder неоднозначен
  и отвергается без замены старого мира. Точный mapping в ui-contract §13.
  Новые Backup добавляют **только optional стандартный ZIP comment**
  mcsm-world-layout-v1 с source и точным списком sibling dimensions. Это нужно
  для неотличимых flat mod/custom subworlds; members/layout не меняются,
  metadata/config не мигрируют, legacy ZIP без comment читаются как раньше
  с более строгой проверкой evidence. Human rename сохраняет ZIP comment.
  В fixture добавить main-relative notes_nether/notes_the_end и bare suffix
  files; Backup→human rename→Restore должен вернуть их в main, не sibling.
  Проверить также relative servers_dir (без process-wide cwd mutation);
  canonical-root normalization не разрешает symlink root.
  32GiB streamed extraction /100000 entries/64MiB directory/128MiB metadata
  reads, ZIP64 extension64KiB. Staging+CRC+rollback; I/O fail regression есть.
  Stored/Deflated поддержаны; прочие ZIP codecs явно error до decoder allocation
  (старые generated backups всегда Deflated). Files codec policy не менялась.
  Нет гарантий crash/power-loss atomicity и adversarial external TOCTOU.
- Symlinks/special files вообще не поддержаны, включая source folders,
  ancestors, .disabled и dangling destination links. Источники user picker
  допускаются вне server root, запись только в selected world/datapacks.
- Encoded datapack ZIP≤128MiB / unpack validation≤512MiB/10000 entries;
  folder root pack.mcmeta обязателен. HTTP(S) redirects≤5; timeouts15/180s;
  chunks bounded и без Content-Length. Cancel pending network/picker/queued
  admission, но уже начатую blocking transaction нельзя бросать посередине.
- Reload/restart подсказка явная; автоматический `/reload` не отправляется.
- Java NBT raw/gzip16/64MiB, depth64/tag budget1M, signed lengths/unsigned
  string length, exact i64 seed и Java modified UTF-8. Нет записи NBT офлайн.
- Icons идут через safe image decode Files (§12), не unbounded Slint decode;
  прежние SVG limitations сохраняются. JSON catalog≤8MiB.
- Native portal и live Modrinth **ещё не проверены**; реальные GUI/MCP/review
  и Nix snapshot checkpoint выполняет оркестратор после builder gate.

## Автоматические проверки

Production цепочка: server_view→settings→launch→files→worlds::tests::checks,
один backend/event loop с обязательным completion marker. Pointer/key, backup
dialogs/invalid-save/persistence, rename/delete/restore Cancel+Confirm и
snapshot target, local ZIP/folder/URL/fake Modrinth/icons, genuine fake-child
stdin commands, stale reads/searches/pickers/downloads и directory epoch.
Pure fixtures: roundtrip обоих legacy layouts + vanilla/Bukkit dimensions,
CRC/truncation/traversal/ambiguous archive без изменения original bytes,
publish I/O failure rollback, collisions/retention/strict matching/links,
bounded partial/status/chunked HTTP, compatible version/facets, raw/gzip/NBT.
Hostile ZIP64/NBT gzip/list/array/depth/actual-vs-declared проходят только в
512MiB-address-space/CPU/time-limited subprocess, не в unlimited parent.

Gate (запуск без real GUI):

```sh
nix develop -c -- bash -c 'set -euo pipefail; cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; cargo build --features slint/mcp' > .opencode/tmp/stage5b-check.log 2>&1
git diff --check
```

## Builder result — 2026-11-02

**fmt / clippy --workspace --all-targets -D warnings / 93 lib + 5 integration /
MCP build / git diff --check PASS.** Лог `.opencode/tmp/stage5b-check.log`.
Baseline78lib+4integration сохранён: +15lib, +1 integration; unified production
GUI-chain расширена (в том числе настоящий popup target selection, retry после
initial load error и cancel download), completion marker пройден.

Полный lib suite в финальном gate68.48s; предупреждение «running over60s» — не
timeout/пропуск. Предыдущий foreground gate был остановлен tool timeout600s на
MCP compile после успешных всех тестов; полный gate повторён без tool timeout и
завершился успешно. Не выдавать тот прерванный build за отдельный PASS.

Новых Cargo dependencies/lock changes относительно before5b нет. Nix snapshot
build, настоящий GUI/MCP и code-review — следующие шаги оркестратора;
migration-map5b остаётся pending, план/трекер не изменён, commits не делались.

Изменения5b: `src-tauri/src/worlds_view.rs`, `worlds_view/tests.rs`,
`services/server/worlds.rs`, `worlds/{archive,datapacks,tests}.rs`,
`world_config.rs`, shared `files.rs` safe_archive/decode_image helpers,
`runtime.rs` stopped reason, `services/api/modrinth.rs` bounded JSON/facet helper,
`app_core.rs`, `bridge.rs`, `lib.rs`, `server_view.rs` и его tests,
`ui/{worlds-model,worlds-tab,server-screen,appwindow,widgets}.slint`,
`tests/worlds_ui.rs`, RU PO, `docs/ui-contract.md §13`, migration-map и этот рецепт.
Пользовательские `.opencode/agent/{builder,gui-tester,code-reviewer}.md` model/
variant настройки не менялись и сохранены как есть. Baseline tar не изменён.

## Review/visual fixes — 2026-11-02 (повторный MCP/review pending)

Исправлены оба воспроизводимых service defects из
`.opencode/tmp/review5b-{layout-probe,probe}.log` и переполнение текстов из
`stage5b-worlds-ru.png` / `stage5b-results-rest.json`. Реальное приложение,
пользовательские миры и старый GUI fixture builder не запускал/не открывал.

Новый gate: **fmt / clippy workspace all-targets -D warnings / 98 lib +
5 integration / MCP build / git diff --check PASS**.
Лог `.opencode/tmp/stage5b-review-fixes.log`, финальный marker
`STAGE5B_REVIEW_FIXES_GATE_PASS`. Baseline 93+5 сохранён; +5 service regressions,
существующий Worlds presentation test расширен, не заменён. Unified production
GUI chain, включая Space и настоящий Return из row focus, осталась зелёной.

Новые regressions: generated backup custom/suffix/mod paths roundtrip через
human rename в world и cross-name target; оба legacy layouts с Bukkit + vanilla
DIM-1/DIM1; неоднозначные layouts и duplicate source members сохраняют старые
bytes; invalid optional ZIP layout comments; relative Settings.servers_dir и
прямой relative root имеют те же ZIP member names/bytes, что absolute, и
восстанавливаются. Root symlink остаётся запрещён. Presentation test проверяет
RU/EN long names на 940×620 и 1280×820, text bounds **и renderer glyph width**,
ARIA target identity, отсутствие overlap, видимость world/backup actions и
основных right-panel controls.

Неоднозначные legacy archives намеренно error до publish, не миграция и не
эвристическое перемещение данных. Optional ZIP comment нужен только чтобы
новые flattened backups не путали main-relative mod directories с siblings;
без него два таких источника в общем случае неразличимы. Member layout и
пользовательские JSON/config форматы не изменены.

Ограничения checkpoint прежние: новый настоящий MCP/screenshot pass ещё нужен,
native portal/live Modrinth не проверялись; migration-map5b не отмечен ✅.
User agent model settings, baseline tar, stage3/4/5a/5b изменения сохранены;
коммитов нет.

## Итоговые MCP/review проверки

- Первый MCP-прогон был частичным и не засчитан как полный checkpoint. Следующие
  прогоны дополнили его фактическими Save/reopen, Restore/Delete и byte checks.
- Проверены чтение seed/settings, backup create без overwrite, auto days/keep
  validation и persistence, rename/Cancel/collision, явный restore target,
  Restore Cancel и Confirm, Delete backup/world Cancel и Confirm. После restore
  region hash совпал с исходным; server root level.dat/region не появились,
  server files, second и весь Beta остались неизменны.
- Datapack Enable/Disable/Delete проверены на fixture. Native portal, внешний
  Modrinth/download и настоящий Minecraft намеренно не запускались; тестовые
  зависимости и loopback coverage не выдаются за native/live network smoke.
- Addressed MCP recheck после fix: main-relative notes_nether/readme.txt и
  notes_the_end/readme.txt восстановлены внутрь main, genuine siblings и прочие
  защищённые данные сохранили хеши. Return через MCP `\n` и Space переключают row.
- RU WorldRow/Backups с длинными world/ZIP names больше не перекрывают кнопки;
  полные target-bearing accessible labels сохранены. Размер940×620 проверен
  presentation tests, live MCP resize отсутствует.
- Dirty editor блокирует фоновый Worlds-click модальной подложкой (это ожидаемо).
  Close → Discard Cancel сохраняет правки; Discard затем разрешает переход.
  Valid metadata Save может добавить legacy default-поля в минимальный fixture;
  существующие поля, кроме целевых backup config, и extensions сохраняются.
- Независимый reviewer закрыл MAJOR layout mapping, MINOR relative roots и UI
  overlap; адресные18 service tests +worlds_ui PASS. Optional ZIP comment
  валидируется после bounded preflight и не задаёт destination вне chosen world.
- Финальный независимый gate: fmt/check, clippy `-D warnings`, **98 lib +5
  integration**, MCP build, diff-check PASS; lib suite64.01s. Лог
  `.opencode/tmp/stage5b-final-check.log`.
- Nix-сборка финального source snapshot — **PASS**. Лог:
  `.opencode/tmp/stage5b-nix-build.log`. Источник включает untracked без git add.

Артефакты в `.opencode/tmp/`: `stage5b-results.json` (частичный),
`stage5b-results-rest.json`, `stage5b-fixed-results.json`, `stage5b-fixed.log`,
`stage5b-worlds-fixed.png`, `stage5b-backups-fixed.png`. Финальные screenshots
просмотрены оркестратором. Собственные PID остановлены, fixtures удалены,
MCP9223 свободен; реальные пользовательские данные не затронуты. Коммитов нет.
