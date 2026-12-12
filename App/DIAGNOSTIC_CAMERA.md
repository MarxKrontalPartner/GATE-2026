# GATE-MKP – Diagnostic photo capture

This incremental update is based on `GATE-MKP-local-first-diagnostic.zip` (the tested local-first milestone). It adds `Foto aufnehmen` to the shared image-add dialog, enabled only for Kernbohrung and Chloridanalyse. The normal image picker remains available. No database migration, Rust repository change, server write or synchronization engine change is included.

## User flow

1. Open a saved Kernbohrung or Chloridanalyse, enter edit mode and click `HINZUFÜGEN` in the image section.
2. Tap `Foto aufnehmen`. On Android the capture-enabled file input requests the device camera (rear camera preference; exact UI depends on the device). On desktop the dialog opens a live camera preview, if WebView/OS permission allows it.
3. Accept the image in the Android camera app or press `Aufnehmen` on desktop. The selected file and preview appear in the dialog. Change its name if desired. To retake, use `Foto aufnehmen` again; a cancelled capture keeps the previous selection.
4. Press `Speichern` to save locally. The standard image attachment handler links the file to the current investigation, writes the local Media record and registers pending changes. `Abbrechen` before saving discards the dialog draft. The desktop stream is stopped on capture, closing, switching investigation, leaving edit mode, app backgrounding, or component removal.

The native Android file bytes are passed unchanged. The desktop video preview captures a JPEG frame at the actual video stream dimensions (requested ideal 1920x1080, quality 0.95); it is for desktop testing and is not equivalent to the full sensor resolution of a tablet still photograph. The existing 96 MiB transfer limit applies. A file chooser may be offered instead on a WebView/device that cannot launch its camera. Wry/Android may create a temporary photo file in the app-specific Pictures directory before the app copies it to its managed local-media folder; cleanup of that OS/WebView temporary file has not been verified. No broad storage permission or microphone permission is added.

## Mac development

After applying the update from the repository root:

```sh
npm --workspace App run type-check
npm --workspace App run test
npm run dev
```

The supplied `App/src-tauri/Info.plist` contains `NSCameraUsageDescription` for macOS. If an existing local Info.plist contains additional settings, merge this key instead of replacing that file. Restart the application to pick up native configuration. If access is blocked, check System Settings > Privacy & Security > Camera. The packaged app and dev executable may be treated differently by macOS. The normal file picker remains available if the dev WebView cannot access the camera. No Rust package or API changes are required.

## Android setup (once the Android toolchain is installed)

The baseline ZIP does not contain `App/src-tauri/gen/android`; Tauri generates that project. Do not initialize again if the Android project already exists. From the repository root:

```sh
# Only if gen/android does not yet exist:
npm --workspace App run tauri -- android init

# After init, or on an existing Android project:
python3 App/src-tauri/scripts/configure_android_camera.py

# With a connected device and the Android development environment ready:
npm --workspace App run tauri -- android dev
```

The setup script adds Android's `IMAGE_CAPTURE` intent visibility query and ensures the existing non-exported FileProvider supports app-specific `Pictures/`. It preserves existing paths and permissions, and is idempotent. It deliberately does not add CAMERA permission: invoking the system camera via an intent does not require the calling app to hold that permission, unless the app already declares it. The script refuses an insecure existing provider. Review the generated manifest/resource changes before committing. For customized Android projects, pass `--main-dir` to point to the app's `src/main` directory. Android SDK/NDK/JDK, device setup and backend reachability remain prerequisites unrelated to this feature.

Test on the actual tablet: native camera launch, back-camera selection, take/retake, denial/cancellation, saved preview, restart, server-on and server-off. If `Foto aufnehmen` only opens a gallery picker, inspect the installed Wry `RustWebChromeClient.kt` capture handling and the generated Android manifest/merged FileProvider; native execution could not be verified in this environment.

## Persistence and acceptance

The existing path is unchanged: `AddImageDialog -> UntersuchungsImageCard.uploadImage -> ApiConnector.saveInvestigationAttachment -> saveLocalMedia -> Tauri local_save_media -> SeaORM attachment transaction`. No direct Django POST/PATCH is introduced. Captured bytes and metadata are saved only after confirmation, regardless of connectivity. Transfer to the server is the responsibility of the later synchronization integration, including binary file transfer.

With synchronization disabled, take uniquely named images in each form with Django running and stopped, verify that each appears in the form after restarting, and check `bauwerksdiagnostik_media` in local/server SQLite by name. Also confirm the original file picker and PDF path still work. Do not delete the existing local database.

## Verification in development environment

- 8 Node camera utility tests passed (mocked video/canvas, file handling, permission messages and track cleanup).
- 3 isolated Android XML configuration tests passed (existing provider preserved, private provider creation, insecure provider refusal and idempotence).
- All 36 mocked local-first routing tests passed, including 4 new camera File cases for both forms in both connectivity modes.
- Strict standalone TypeScript check of `cameraCapture.ts`, transpile syntax checks of the changed scripts, and XML/plist parsing passed.
- Full Vue build, live macOS capture and Android build/hardware test are pending; project dependencies, Cargo and Android SDK/device are not available in the authoring environment. Tests do not establish native camera behavior or production binary synchronization.

## References

- HTML capture attribute: https://developer.mozilla.org/en-US/docs/Web/HTML/Reference/Attributes/capture
- Android minimizing permissions: https://developer.android.com/privacy-and-security/minimize-permission-requests
- Android FileProvider: https://developer.android.com/reference/androidx/core/content/FileProvider
- Tauri macOS bundle plist: https://v2.tauri.app/distribute/macos-application-bundle/
