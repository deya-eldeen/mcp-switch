# Releasing

1. Update the version in `Cargo.toml` (`[workspace.package]`), `package.json` and `src-tauri/tauri.conf.json`.
2. Move the **Unreleased** entries in `CHANGELOG.md` under the new version.
3. Tag and push: `git tag v0.2.0 && git push origin v0.2.0`.

The **Release packages** workflow builds every platform, then publishes one GitHub release containing:

| File | Platforms |
|---|---|
| `MCP-Switch_<version>_<platform>.dmg` | macOS arm64, macOS x64 (cross-compiled on Apple silicon) |
| `MCP-Switch_<version>_<platform>.AppImage`, `.deb` | Linux x64, Linux arm64 |
| `MCP-Switch_<version>_windows-x64-setup.exe`, `.msi` | Windows x64 |
| `mcp-switch-cli_<version>_<target>.tar.gz` | all of the above |
| `*.app.tar.gz`, `*.sig`, `latest.json` | updater artifacts (macOS, Linux) when the updater key is configured |
| `SHA256SUMS`, `signing-status-<platform>.txt` | all |

Every file also gets a GitHub build provenance attestation.

Run the workflow manually (**Actions → Release packages → Run workflow**) to test packaging without publishing. Manual runs may be unsigned; tag builds may not.

## macOS signing and notarization (required for tags)

Tagged releases fail unless the macOS app is Developer ID signed and notarized. Add these repository secrets:

| Secret | Value |
|---|---|
| `APPLE_CERTIFICATE` | base64-encoded Developer ID Application `.p12` |
| `APPLE_CERTIFICATE_PASSWORD` | password of the `.p12` |
| `APPLE_SIGNING_IDENTITY` | e.g. `Developer ID Application: Name (TEAMID)` |
| `APPLE_API_PRIVATE_KEY` | contents of an App Store Connect API `.p8` key |
| `APPLE_API_KEY_ID` | that key's ID |
| `APPLE_API_ISSUER` | the issuer ID |

The workflow imports the certificate into a temporary keychain with a random password. Tauri signs and notarizes the `.app` (so updater packages are notarized too), and the workflow then notarizes and staples each DMG. `signing-status-<platform>.txt` records what actually happened.

## Automatic updates

The desktop app checks `https://github.com/<owner>/<repo>/releases/latest/download/latest.json`. Updates are verified against a public key compiled into the app, so set this up **before** the first release you want to be updatable:

1. Generate a key pair once: `npx tauri signer generate -w ~/.tauri/mcp-switch.key`. Back up the private key and its password somewhere safe. Losing them means existing installs can never be updated automatically.
2. Add repository **secrets** `TAURI_SIGNING_PRIVATE_KEY` (contents of the private key file) and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.
3. Add a repository **variable** (not a secret) `TAURI_UPDATER_PUBKEY` with the contents of the `.pub` file.

When both are present, release builds embed the public key and endpoint, produce signed `.app.tar.gz` and `.AppImage` updates, and publish `latest.json`. Builds without them still work; the app shows that updates aren't configured. Windows builds are not wired into the updater yet.

## Not yet covered

- Windows packages are not Authenticode-signed, so SmartScreen warns on first run.
- Linux packages are not signed beyond the updater signature and provenance attestation.
