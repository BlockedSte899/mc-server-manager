# Core-type implementation attempt: exact publication safety blocker

**Historical strict-contract checkpoint, superseded 2026-11-28:** the user
explicitly accepted the residual final-check/rename race with non-cooperating
external writers and the requirement to stop external file editors. The real
limited Paper↔Purpur transaction is now described in `docs/ui-contract.md`.
These six probes remain investigative evidence of that residual risk, not an
active unconditional-CAS release requirement or proof that practical switching
must be blocked. The new backend does not reuse the unsafe path-only save.

## Status

No existing-server core-type operation or picker has been enabled. This is a
specific **publication-contract stop**, not a claim that architecture complexity
alone excuses the requested feature, and not completion of the core-type task.
The existing working application/service code remains unchanged.

**Смена типа ядра не включена.** Проверяется конкретное препятствие: обычный
atomic rename не умеет заменить `server.json` **только если по этому имени всё
ещё находится проверенный файл**. Резервация stopped-сервера блокирует операции
приложения, но не сторонний редактор/процесс. Нельзя молча подменить это требование
предположением, что других писателей нет, и затем назвать операцию безопасной.

## Exact requirement at the stop

The task requires stopped admission, target identity/freshness, no replacement
of unverified user paths, fail-before-commit errors and durable previous runtime/
history/reopen semantics. For an existing server the current authority is the
existing `server.json`; all its known/unknown fields must remain coherent with
the published runtime. The problematic boundary is:

1. Read/pin the exact directory and original metadata, confirm a plan.
2. Prepare and sync isolated generation/history with fake IO in tests.
3. Recheck the expected metadata inode/content and directory identity.
4. **Another writer replaces/edits the destination after step3.**
5. Publish the new metadata without replacing an unverified file or changing
   the wrong server directory.

Step5 requires a name+expected-identity/content conditional update, or a proven
writer-exclusion/authoritative metadata redesign. The existing primitives do not
provide it. Repeating the check immediately before rename does not close that
window. A normal stopped-server reservation is not an OS-enforced writer lock.

## Concrete local evidence / reproducible synthetic probes

`app/tests/core_publication_safety.rs` contains six Linux-only, deterministic
counterexamples/refusals, not a fake successful migration. Every path, original
world/config/mod/plugin/eula/runtime and "external" replacement is created under
fresh `tempfile::TempDir`. There is no real server, resolver/download, Java,
installer, UI, native picker or network. Publication-only fake preparer output
is deliberately not represented as an executable/validated Minecraft runtime.

The tests assert observed limitations; **test PASS is not feature PASS**:

| Test | Boundary / observation |
|---|---|
| `existing_metadata_save_is_not_conditional_even_under_stopped_reservation` | With the real ProcessManager reservation held, call real `manager::save_meta` after an external fixture edit. Typed metadata from the stale plan replaces the edit; extension merging is not CAS. |
| `tempfile_atomic_replace_has_no_expected_destination_identity_argument` | Pin/read/hash/inode-check the original, deterministically replace its name, then use the same `NamedTempFile::persist` primitive as production. Persist replaces the new occupant; the pinned old descriptor still reads the old bytes. |
| `no_clobber_publication_preserves_existing_metadata_but_cannot_switch_it` | `persist_noclobber` returns AlreadyExists for a legitimate existing server.json. Safe refusal alone is not a working core change. |
| `descriptor_relative_exchange_is_not_compare_and_swap_or_fail_before_commit` | Actual Linux `renameat2(RENAME_EXCHANGE)` under pinned parent descriptors exchanges a late-changed metadata file. Validation of exchanged bytes discovers staleness only after changing the active name; retained bytes do not make this fail-before-commit. |
| `path_based_save_can_target_a_replacement_directory_despite_a_live_lease` | Rename only a synthetic server directory, replace it with another synthetic occupant, retain the original lease; real path-based save writes into the replacement. Existing caller admission does not turn a path-only commit helper into a directory capability. |
| `injected_post_publication_sync_failure_cannot_be_reported_as_unchanged` | Inject EIO after actual atomic metadata publication. Reopen sees changed metadata despite Err. This is a sync-boundary injection, **not** a real crash/power-loss/durability experiment. |

Protected fixture file names/content hashes/inodes/modes (worlds, configs, mods,
plugins, eula, properties, original runtime and canaries) are checked unchanged.
Only the synthetic metadata/pathname under test is deliberately replaced.
These are counterexamples to candidate commit steps; they are not a proof that
a new production workflow preserves arbitrary user trees.

Source anchors:
- `server/runtime.rs::{reserve,Reservation,ExactDirectory,apply}`: app operation
  admission and directory identity; current worker does not receive a metadata
  conditional-write capability.
- `server/manager.rs::save_meta`: `NamedTempFile::new_in`, file `sync_all`, then
  `persist(meta_path(dir))`, with no expected inode/hash argument.
- The locally cached, pinned `tempfile3.27.0` Unix implementation `persist`
  delegates overwrite=true to rename. No-clobber uses NOREPLACE (or hardlink
  fallback), not "replace if target still equals this checked file".
- `server/runtime/delete_linux.rs` pins directory/entry identities; that is
  useful for descriptor-relative addressing but does not add destination CAS.
- Backup restore's Linux directory exchange offers a different whole-tree
  transaction, not metadata-only fail-before-commit or a license to exchange
  worlds/configs. It must not be reused as silent runtime Undo.

## Why the apparently small alternatives do not discharge this contract

- **Check then rename:** deterministic late-name replacement still wins.
- **Keep a metadata FD / pin the parent:** pins an object/location, not exclusive
  ownership of the mutable destination name or its content.
- **NOREPLACE:** cannot switch a pre-existing metadata authority.
- **Exchange then verify and roll back:** mutates the active name before stale
  rejection. Another uncooperative writer can also race the rollback. A saved
  copy prevents byte loss but does not prove no unverified-path replacement.
- **Write the pinned metadata inode in place:** loses atomic whole-file JSON
  replacement and can leave truncated/partial metadata after a fault.
- **Private0700 generation directories or advisory flock:** useful for owned
  history/cooperative processes, but cannot exclude another process of the same
  user that does not participate. Silently assuming universal cooperation would
  weaken the requested race contract.
- **Post-rename fsync failure = ordinary failure:** visible commit already
  happened. A correct design needs explicit applied/uncertain-durability recovery
  states; a generic "failed, unchanged" is false. No automatic backup is implied.
- **Separate active pointer while leaving old server.json:** potentially viable
  only after all metadata readers/writers, export/import/backup/start paths agree
  on one authority. A hidden overlay that leaves raw server.json stale is not
  coherent metadata, and would be an unapproved data-format/protocol change.

This does **not** prove core switching is impossible in all architectures, nor
does an injected failure prove actual disk behavior after power loss. It proves
that the existing commit/admission contract cannot simply be extended while
making the stronger unconditional target-freshness claims in this task.

## Specific next architecture decision

Before a real limited Paper↔Purpur same-MC implementation, explicitly choose and
prove a writer model/metadata authority:

1. **Coordinated writer model:** all processes that may edit server metadata
   participate in a cross-process exclusion protocol. Clearly scope protection
   against uncooperative external writers; do not claim this is unchanged
   arbitrary-writer CAS. Add identity checks and fail-closed unsupported-platform
   behavior; retained immutable generations/receipts + fsync + recovery admission
   still need full implementation/tests.
2. **Authoritative versioned metadata protocol:** approve a compatible schema/
   reader-writer migration across all raw metadata consumers, so owned generation
   publication—not overwriting a user-controlled legacy destination—is the
   authority. Specify legacy external-edit handling and history ownership before
   adding UI. This is a separate architecture migration, not a fake picker.
3. A different demonstrated OS/filesystem conditional-update/exclusion primitive
   that really satisfies the exact destination contract; do not substitute
   repeated stat or a post-mutation rollback for that proof.

After that decision the concrete generation/history/Undo design and fake IO/
cancel/race/reopen matrix in `core-migration-feasibility.md` remain applicable.
Restrict the first pair, exclude proxy crossings and loaders until their
semantics are proved, keep protected user files untouched, explicitly warn
about compatibility and post-start world mutation, never promise automatic
backup or world rollback. No MC/core/loader UI is exposed before that backend.

**Escalation:** preserve the current working373-test application; request this
specific writer/metadata-authority decision rather than perform an operation
whose strict publication claims are not justified. The original feature stays
open. Runtime/core metadata, worlds/configs/mods/plugins and existing UI behavior
are not changed by this safety checkpoint.
