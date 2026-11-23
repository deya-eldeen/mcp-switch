# Releasing

Tag a release with `git tag v0.1.0 && git push origin v0.1.0`, or run **Release packages** manually. CI produces separate macOS arm64/x64, Windows x64, and Linux x64 artifacts.

Optional Apple secrets:

- `APPLE_CERTIFICATE`: base64-encoded Developer ID `.p12`
- `APPLE_CERTIFICATE_PASSWORD`
- `APPLE_SIGNING_IDENTITY`: for example `Developer ID Application: Name (TEAMID)`
- `APPLE_API_PRIVATE_KEY`: App Store Connect API `.p8` contents
- `APPLE_API_KEY_ID`
- `APPLE_API_ISSUER`

The release job imports the certificate into a temporary keychain, builds, submits every DMG to `notarytool`, staples successful tickets, and removes the keychain. `signing-status.txt` in each artifact states whether Developer ID signing and notarization actually ran. Missing credentials produce unsigned/not-notarized status rather than a false success report.

Windows packages are not Authenticode-signed by this workflow. Linux packages are not signed. Add platform-specific signing only with a status report equivalent to the Apple check.
