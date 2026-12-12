# GATE-MKP — Local-first diagnostic saving (11 December 2026)

## Decision and scope

In the Tauri prototype, Untersuchungsstelle, Kernbohrung, Chloridanalyse and their shared Bohrkern/Probe records are created and edited through the existing local SeaORM repositories regardless of connectivity. The abstract Django `Untersuchungsverfahren` is not a standalone table: creating the investigation creates the concrete procedure record, so the create dialog is included in this rule. Measurements, Schichtaufbau, personnel assignments, material assignments and the two forms' existing image/report features follow that route. Existing positive IDs are retained when editing previously downloaded records; newly created records get temporary negative IDs. The existing pending-change registration remains responsible for recording edits.

Bauwerk, Projekt, Material and Person reference data remain server-managed. Catalogue GETs, login, building editing, downloads and connectivity checks may still access the server. Material selection uses the existing local catalogue; creating a new catalogue Material still requires an online connection and successful local mirroring. Cached stale material references may require catalogue reconciliation before sync. No material IDs are silently remapped in this release. The other concrete investigation types retain their previous routing; shared Stelle, Bohrkern and Probe are local-first even if referenced by another type, and an unsynchronized parent may therefore require local saving for a dependent record.

## Code changes

- `diagnosticSavingPolicy.ts`: explicit scope and browser/unsupported delete guard.
- `ApiConnector.ts`: early local-first routing before any reachability probe; no normal server diagnostic fallback. The two forms' attachment upload and metadata/link methods use the local IPC commands. Direct server-child recovery is disabled for diagnostic children; Material recovery remains available.
- Kernbohrung: create and automatically link a Bohrkern with the existing atomic local command. No manual server Bohrkern ID entry. Editing a core uses the same local route as the form.
- Chloridanalyse: create and edit Probe locally, with the existing selection/linking workflow. A new Probe is persisted immediately; its association is committed when the form is saved. Attachments are also saved/linked immediately. Cancel does not undo previously committed local attachment or child operations.
- Creation and detail views: text explains the new rule. Whole-record diagnostic deletion is unavailable until deletion synchronization is implemented (attachment unlinking remains supported).
- Browser preview: local-first diagnostic writes reject rather than bypass SQLite; use Tauri for testing.
- Existing Rust, Django, authentication, connectivity and synchronization engine code unchanged; no schema migration or database cleanup. Existing server-only records and legacy collisions (e.g. Bohrkern IDs 11/14) are not repaired or removed by this patch.

## Integration blocker

The existing `syncService.ts` has a five-procedure `SYNCED_RESOURCES` list. It does not by itself provide the complete dependency-ordered transfer of Untersuchungsstelle, Bohrkern, Probe, Media and many-to-many links. **Do not run the legacy Synchronisieren workflow for these newly saved records until the teammate integrates and verifies that contract.** Local data should remain unsynced until all required changes are acknowledged. The teammate must handle reference catalogue consistency, dependency ordering, temporary-ID reconciliation, binary file transfer, relation changes, conflicts and retries. The existing UI sync action is unchanged; this patch does not implement or test end-to-end synchronization.

## Verification on the Mac

1. Apply the incremental ZIP from the project root using `unzip -o`. Stop Tauri first; back up independent edits. Do not copy/replace the App folder through Finder.
2. `npm --workspace App run type-check` and `npm --workspace App run test`.
3. `node App/tests/release/local-first-diagnostic-routing.cjs` from the repository root (requires installed TypeScript).
4. Start Django and Tauri. With Django available, create a new Stelle and both selected procedures. Add core, probe, materials, measurements, PDF and pictures. New records should appear only in local SQLite with temporary IDs, even online. Check the dashboard for pending/unsynced state. Read-only SQL and the Network tab can distinguish diagnostic writes from reference GETs.
5. Edit an already downloaded positive-ID investigation while online. Local values should change; server values should stay unchanged before sync.
6. Stop Django; repeat the diagnostic operations. Restart Tauri offline and verify persistence, including opening attachments. Restart Django; pending data should remain local and unsynced without a manual sync.
7. Verify Bauwerk edit/create and Material creation are online-only, and cached material selection works offline. Do not reset either database.

## Executed in the packaging environment

- Actual TypeScript ApiConnector executed with mocked Tauri/HTTP: 32 scenarios passed (`local-first-diagnostic-routing.cjs`). These are routing tests, not native integration tests.
- Node core-ID precondition tests: 3 passed using `node --experimental-strip-types --test App/tests/release/kernbohrung-core-state.test.mjs` (Node 22.16).
- Existing Python SQLite migration/material-reference tests: 4 passed in isolated databases.
- Transpile syntax checks for 16 changed TypeScript/Vue script/test files: zero syntax diagnostics.
- Full Vue type-check, Vitest suite, Rust/Tauri build and real Mac UI/file/database tests not executed here: the project dependencies and Cargo are unavailable. Existing Rust source reused byte-for-byte; earlier user-reported successful offline tests apply to the prior version only.
