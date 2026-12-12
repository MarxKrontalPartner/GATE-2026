# Bauwerk online-only creation — development step 1

Baseline: uploaded source archive GATE-MKP-latest.zip, reported local commit 60626a0.

## Behavior

- The dashboard only enables the Bauwerk creation action when its existing connectivity monitor reports authenticated server availability. The API also forces a fresh reachability check before the create request.
- Project choices are retrieved directly from the existing Django project endpoint, even in Tauri.
- The create request uses the existing authenticated Django REST POST and Django ORM. A rejected request never triggers a local create. The dialog keeps its fields on save errors while it remains mounted; authentication redirection behavior is unchanged.
- After server success, selected project references and the Bauwerk are copied through existing SeaORM mirror commands, preserving the server ID. The existing dashboard baseline validation checks the local record and its project associations against the server response.
- If local mirroring fails, the user is told that the server save succeeded, with a warning instead of retrying the POST. A pre-existing local Bauwerk with the newly returned server ID is not overwritten by this creation workflow; old identity collisions need separate review.
- Local user create/update calls for Bauwerk are blocked in `domain_service::prepare_for_save`. Imports and mirroring remain available. No new deletion/edit screen or deletion IPC refactor is included; the existing API connector continues to require online access for Bauwerk mutations.
- Django, SQL migrations, authentication, synchronization and diagnostic form implementations are unchanged. Existing local records are not automatically repaired or removed.

## Verification

The new Vitest regression file covers server-first order, rejected requests, cache failures, project associations, local identity collisions, browser mode and offline routing. Two Rust unit tests cover the local write policy. A separate mocked Node smoke check of the actual TypeScript saving service passed seven scenarios, and TypeScript syntax transpilation passed for the six changed TS/Vue script files. Full Vue type-check, Vitest and Rust tests could not be run in the editing environment (the locked npm registry was not available in the offline cache, and Cargo was not installed). No live Django/Keycloak/Tauri/database test was run there.

On the Mac, from the project root:

```sh
npm --workspace App run type-check
npm --workspace App run test
(cd App/src-tauri && cargo check && cargo test online_bauwerk_tests)
```

Start Django and Tauri in separate terminals as usual (`npm run server:dev`, `npm run dev`), with Keycloak running. Use a uniquely named test Bauwerk and an existing server project.

1. Create a Bauwerk online and check Django Admin/server DB (`Server/data/db.sqlite3`).
2. Confirm that the same ID and project links are present in client SQLite and the dashboard lists it as synced (unless there are pending diagnostic changes).
3. Stop Django while leaving Tauri running; verify the create button becomes disabled after the next connectivity probe. Existing Bauwerke should remain readable. An attempted save during a stale status must fail without creating a local row.
4. Restart Django; verify the action becomes available again. Check duplicate-name validation leaves the form open without writing a new local row.
5. Close and reopen Tauri offline and verify the newly cached building remains accessible.

Do not replace either live database or reset the Keycloak container. In case a POST response is lost, check Django before retrying to determine whether the server actually committed the record.
