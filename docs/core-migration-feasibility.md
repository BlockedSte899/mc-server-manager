# Existing-server core migration: feasibility and design gate

**Historical analysis; practical implementation update 2026-11-28:** the user
accepted the external-writer micro-window. Linux Paper↔Purpur on the same
Minecraft release is now implemented with isolated retained runtime generations,
descriptor-relative publication, stopped reservations and explicit uncertainty.
Other transitions below remain design candidates, not supported features.
See the current `docs/ui-contract.md` contract and its limitations.

## Decision / решение

**Not implemented in this stage.** The user requested changing the core *type*,
not merely its Minecraft/loader version. The existing Launch version operation
does **not** satisfy that request. No fake Core picker, metadata-only reassignment
or claim of completed migration is introduced.

**Смена типа ядра существующего сервера пока не реализована.** Текущая операция
Launch меняет версию того же ядра. Нельзя обещать сохранность и полноценный Undo
между разными ядрами, просто изменив `server.json`. Существующие файлы миров,
конфигураций, mods/plugins в этом этапе не удаляются и не переименовываются:
исполняемый migration workflow вообще не добавлен.

Implementing a safe subset is architecturally possible, but the present runtime
transaction lacks the durable, ownership-checked generation/undo/recovery layer
and compatibility semantics required below. Extending it under the current
no-loss/no-renaming requirement would be more than wiring a catalog selector.
The safe outcome is this concrete design gate, the accurate Wizard hint, and
headless font-layout regressions—not a partially functional migration UI.

## What is available now

Creation/resolution supports these exact IDs (not a live upstream availability
claim; no catalogs were queried for this analysis):

| Mode | Core IDs | Artifact / selection |
|---|---|---|
| Minecraft, direct JAR | vanilla, paper, purpur, spigot, bukkit | Minecraft version; no loader |
| Minecraft, installer | fabric, quilt, forge, neoforge | Minecraft + compatible loader version |
| Proxy | velocity | Velocity release, not a Minecraft version |

Paper/Purpur use their existing latest-build resolution; vanilla uses the
official server URL. Spigot/CraftBukkit use **prebuilt GetBukkit JARs**, not local
BuildTools. Upstream availability for a chosen version is not guaranteed.
There is no Folia/Bungee/Waterfall resolver here, even if another screen or
capability recognizes additional labels.

Новый сервер: Vanilla, Paper, Purpur, Spigot, CraftBukkit, Fabric, Quilt, Forge,
NeoForge либо прокси Velocity. Это перечень backend, не гарантия доступности
каждой версии. Изменение версии текущего ядра уже есть; изменение типа — нет.

## Source-based architecture findings

These are read-only source findings, not new destructive/fault-injection tests
and not evidence that a real installer/server was run.

### 1. Catalog and async selection

- `services/catalog.rs::{version_source,core_versions,loaders,Catalog}` already
  provides injectable catalog futures. Spigot/Bukkit/Purpur **version lists**
  currently share Paper's catalog; that is not proof of a corresponding
  GetBukkit artifact. Fabric/Quilt use vanilla MC lists and core-specific loaders.
- `launch_view.rs::{open_versions,load_loaders,select_version,request,apply}`
  snapshots the *current* metadata core; generation/dialog/request/apply tickets
  reject stale UI results and protect newer draft revisions. There is no
  requested target-core field and no core-change compatibility decision.
- A future request key must include directory epoch/root identity, server ID
  and exact directory identity, baseline metadata revision/hash, target core,
  MC, loader and operation ID. Changing any target invalidates loader lists,
  confirmation and pending completion. Closing the UI must not release an
  in-progress worker's reservation.

### 2. Admission / stopped status / target identity

- `server/runtime.rs::{reserve,Reservation,ExactDirectory,apply}` uses
  configuration→operations→running lock ordering. `apply` requests
  `reserve(...,true)` and reloads matching-ID metadata. Reservations block
  same-ID app operations and directory settings switches; Drop releases them.
- This protects app-mediated concurrency, **not external filesystem writers**.
  `ExactDirectory::recheck` and Linux descriptor-relative identity machinery
  exist, notably for delete/backup restore, but the version manager's
  path-based commit does not consume that pinned directory capability or
  recheck it at every artifact/metadata publication boundary.
- New migration must own the reservation through staging, cancellation cleanup,
  commit/undo and crash-recovery admission. Watchdog/autostart/scheduled/manual
  Start and same-ID Save/Delete/restore/import must all refuse a reserved target.
  UI status alone is never admission. Unexpected external identity/content
  changes must abort rather than follow a replacement/symlink.

### 3. Staging / publication / metadata

- `server/manager.rs::{change_version_cancellable,
  change_version_resolved_with_cancel}` stages inside `.core-staging-*`,
  installs away from live runtime, renames to `.runtime-<uuid>` and then
  `save_meta` replaces `server.json` via a synced temporary file.
- `save_meta` preserves unknown JSON extension fields. That is useful; a
  cross-core change must also deliberately update core, mode, MC/loader/build,
  Java requirement/runtime descriptor and source provenance coherently, while
  preserving ID/name/created_at/RAM/schedules/user flags and unknown fields.
  Reusing `updated = meta.clone()` without a target-core plan is insufficient.
- Current version commit checks `safe_relative` and `is_file`; it does not
  fully validate every installed artifact ancestor/tree, symlink/reparse/hardlink
  ownership, target collisions and same-mount identity. `is_file` follows links.
  Cleanup of the old `meta.jar` is path-based and removes a regular contained
  file; it is not a persistent app-owned artifact inventory. Broadening that
  cleanup to a different core could delete a user-selected path.
- File `sync_all` plus rename is not a demonstrated durable transaction for
  runtime files, their directories and metadata directory across power loss.
  There is no migration recovery journal or compare-and-swap on the confirmed
  metadata bytes. A current operation can detect cancellation before commit,
  but a new contract must define the non-cancellable commit boundary explicitly.
- `services/provision.rs::{CoreIo,NativeCoreIo,validate_tree,publish_directory}`
  has a useful injectable resolve/download/install seam and stricter artifact
  validation, archive integrity/limits, metadata-last no-clobber publication.
  It publishes **new server directories** and writes default eula/properties
  or Velocity config: calling it on an existing server is not a safe migration.
  Its new-directory transaction must not be mistaken for an existing-tree
  merge/rollback capability. Native installers may themselves write more than
  their declared artifacts; staging cwd is not a security sandbox.

### 4. Launcher, worlds/configs/mods/plugins and mode

- `server/jvm.rs::{runtime_args,full_command}` keeps server cwd unchanged;
  staged Fabric/Quilt explicitly point at the private new game JAR, and
  manager rewrites Forge library argfile paths. Correct loader-specific
  launch arguments must follow target core, not previous metadata.
- `ServerMeta::is_proxy()` is `is_proxy || core=="velocity"`; changing just one
  field can leave inconsistent behavior. Proxy↔Minecraft transitions are
  **excluded**, not a checkbox hidden behind a warning. Proxy listeners,
  forwarding secrets, player state, configs and nonexistent world semantics
  require a separate design/consent.
- Preserving bytes is not semantic compatibility. Vanilla and Bukkit-family
  dimension layouts may differ; loaders share a `mods` directory but accept
  incompatible artifacts; plugins/config formats and world data versions may
  change. Keeping everything and starting the new runtime can still load the
  wrong world, fail or irreversibly upgrade data.
- A migration service must never delete, move or rename any existing worlds,
  configs, mods/plugins, properties, eula, icon or unrelated root files. No
  auto-loader conversion, "disable by renaming", dimension relocation or
  implicit config regeneration. If safe startup needs any such operation,
  reject the transition and explain why; do not reinterpret no-loss consent.
  Runtime rollback cannot undo world/config mutation after the new server runs.

### 5. Undo is not presently a runtime transaction

- The version manager deletes the old JAR after metadata publication and stores
  neither the old metadata bytes nor a migration receipt. It cannot promise Undo.
- `server/backups.rs::restore_with` has substantial **Linux-only** descriptor,
  inventory, recovery snapshot and `RENAME_EXCHANGE` logic, plus durability/
  cleanup warnings. It replaces the entire live tree and may clean the old
  tree: that conflicts with this task's never-rename-worlds requirement and
  could revert later user data. It is not reusable as a silent runtime Undo.
- Undo must be a narrow, admission-checked metadata/runtime-generation switch,
  preserving later unrelated metadata edits where possible or refusing a stale
  receipt. Never restore old worlds/configs as "Undo core".

## Proposed implementation strategy (not active behavior)

1. **Explicit support policy first.** Candidate smallest subset:
   Paper↔Purpur on the *same MC version*, after verified identical world-layout
   expectations, deliberate plugin/config warning and explicit confirmation.
   This is a candidate, **not currently supported migration**. Same-core
   version change remains the existing operation. Cross-loader transitions,
   vanilla↔Bukkit layout changes and MC downgrades stay unsupported until their
   no-file-move/no-startup-mutation semantics are decided. Proxy crossing stays
   excluded. A generic "I understand" cannot establish compatibility.
2. Introduce a service-only `CoreChangePlan` with immutable old identity/hash,
   target core/MC/loader/Java/mode and policy evidence; injectable catalogs and
   a preparation seam equivalent to `CoreIo`, not fake UI success callbacks.
   Never construct a "new server" request that regenerates live files.
3. Stage a new **owned immutable runtime generation** in a fresh private
   no-clobber directory, isolated from user paths. Validate bounded nonempty
   regular artifacts/JARs/argfiles, all ancestors/tree entries, relative paths,
   no links/reparse points/mount escapes and exact launch dependencies.
   Keep old runtime and raw metadata receipt; no old-JAR cleanup in migration.
   External installers are trusted-code execution, not file-preservation proof;
   restrict the initial subset to direct JARs or provide an appropriate sandbox.
4. Publish/sync the generation and ownership receipt, then atomically switch
   the existing complete `server.json` to the new coherent runtime descriptor.
   Recheck exact directory identity, confirmed metadata bytes and admission at
   commit; preserve unknown fields. Sync files and parent directories; define
   supported filesystems/platform primitives and fail closed when unavailable.
   A pre-commit error/cancel leaves live metadata/runtime and protected
   inventories unchanged. Post-commit outcomes must report applied/warning,
   never pretend that an already-published operation was cancelled.
5. Journal/recovery: prepared→published→committed receipts with owned names,
   hashes and generation IDs. On restart, before any Start, reconcile raw
   metadata pointer with receipt. Remove only provably owned *unreferenced*
   staging generations; never follow links or clean foreign occupants.
   Crash before metadata switch leaves old runnable state; after switch leaves
   new runnable state. Prove each failure/sync boundary with injected ops.
6. Undo: while stopped and reserved, verify receipt identity/current metadata
   and both runtime generations; atomically switch runtime fields back without
   touching user data. Refuse stale/replaced/missing/corrupt generations.
   Explain that post-start world upgrades cannot be undone this way.
   Retention/cleanup needs explicit policy and must never delete user artifacts.
7. Only then add actual UI: target core→MC→loader, exact supported policy
   explanation, preflight summary, explicit target-bound confirmation, busy/
   progress/cancel/error/applied states; generation/epoch-safe completions.
   No "core picker" until the real service transaction is available.

## Required proof before enabling any transition

All future tests must use temp fixtures, fake catalog/preparer/installers and
injected filesystem faults; no actual downloads, real server roots, Java or
installer launch:

- Supported/rejected pairs, unknown IDs, proxy crossings and malformed mode;
  exact target MC/loader/Java requirement and source provenance.
- Hash/inode/name inventories of nested worlds (including custom level-name
  and dimension siblings), configs, mods, plugins, eula/properties/icons and
  unknown files before/after success, cancel, failure and Undo: unchanged.
- Original `server.json` unknown extensions and unrelated settings preserved;
  atomic coherent target core/loader/runtime pointer and correct launch argv.
- Pending/running/stopping/starting/watchdog/autostart/scheduled operations,
  same-ID edits/delete/restore, directory switches/retargets and external
  replacement; no leaked reservation after failure/cancel/worker lifetime.
- Late catalog/loader/prepare completions, target changes during confirmation,
  same-version different-core plans, stale metadata and second windows.
- Traversal/absolute paths, symlinked ancestors/files/runtime, reparse/mount/
  hardlink cases, generated-name collisions, foreign occupant replacement,
  oversized/invalid/empty artifacts and forged installer output.
- Failure at every stage/rename/write/fsync boundary; restart reconciliation
  before/after publication and pointer switch; no missing active runtime.
- Undo before/after unrelated metadata edits or new user files, missing
  generation, repeated Undo, unsupported filesystem and durability warning.
  No whole-directory restore; data written after startup must never be erased.
- EN/RU small/normal UI, exact compatibility acknowledgment, keyboard/focus,
  cancel/progress/failure, changed server selection and captured native review.

**Next decision needed:** agree the first allowed pair/MC/Java/world-layout
policy and durable generation/Undo/platform design. Until that is approved and
tested, only the listed creation types and current-core version operation are
available. This document does not close the user's original core-type request.
