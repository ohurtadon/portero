# Releasing Portero

How a version becomes a signed, notarized DMG on GitHub. The pipeline is [`release.yml`](../.github/workflows/release.yml); the work happens in [`scripts/package-release.sh`](../scripts/package-release.sh), which you can also run on your own machine.

## What a release contains

- `Portero-<version>.dmg`: the universal (arm64 and x86_64) app, signed with a Developer ID Application certificate, notarized and stapled, next to an `Applications` link.
- `SHA256SUMS`: the checksum of the DMG.
- Inside the app, `Contents/Helpers/portero`: the universal CLI, signed with the app. Settings links it into `/usr/local/bin`; the Homebrew cask will do the same (plan, M5.2).

The release is created as a **draft**. Nothing is public until the owner publishes it.

## One-time setup

1. **Certificate.** In the Apple Developer account, create a *Developer ID Application* certificate, export it with its private key from Keychain Access as a `.p12`, and encode it: `base64 -i certificate.p12 | pbcopy`.
2. **App Store Connect API key.** In App Store Connect, *Users and Access → Integrations → Team Keys*, create a key. Notarization needs no special role beyond access to notarization (the *Developer* role is enough). Download the `.p8` file once; note the key ID and the issuer ID. An API key is used instead of an Apple ID password, so no two-factor prompt can block CI.
3. **GitHub environment.** In the repository, *Settings → Environments*, create `release`. Under *Deployment branches and tags*, allow `main` and the tag pattern `v*`. Turn on *Required reviewers* and add the owner, so every run that reads the secrets, including a tag run, waits for an explicit approval.
4. **Tag ruleset.** The environment allows any ref that matches `v*`, and the workflow that runs is the one in the tagged commit, so someone with write access could tag an unreviewed commit that edits `release.yml`. In *Settings → Rules → Rulesets*, add a ruleset for tags matching `v*` that restricts creation, update and deletion to the owner. The workflow also refuses a tag whose commit is not on `main`, but that check lives in the same file and only guards against mistakes.
5. **Secrets**, added to that environment (not to the repository):

| Secret | Value |
|---|---|
| `MACOS_CERTIFICATE_P12` | The base64 text of the `.p12`. |
| `MACOS_CERTIFICATE_PASSWORD` | The password chosen when exporting it. |
| `APPLE_API_KEY_P8` | The full contents of the `.p8` file, including its `BEGIN` and `END` lines. |
| `APPLE_API_KEY_ID` | The API key's ID. |
| `APPLE_API_ISSUER_ID` | The issuer ID shown above the team keys. |

The signing identity is read from the certificate, so there is no secret for it. Never commit any of these files.

## Cutting a release

1. In a pull request, set the workspace version in `Cargo.toml` (`[workspace.package] version`) to `X.Y.Z` and merge it. The tag must be `vX.Y.Z`; the workflow refuses a tag that disagrees with the crate version or whose commit is not on `main`.
2. Before tagging, run the workflow by hand on `main`: *Actions → Release → Run workflow*. It signs and notarizes exactly as a release does and attaches the DMG to the run as an artifact (kept 7 days), but creates no release. This is also how to check new secrets.
3. Tag the merge commit and push the tag:

```bash
git switch main && git pull --ff-only
git tag -s vX.Y.Z -m "Portero X.Y.Z"
git push origin vX.Y.Z
```

4. The workflow creates a draft release with the DMG and `SHA256SUMS`. Download the DMG on a clean Mac, check it (below), edit the notes and publish.

## Checking a DMG

```bash
shasum -a 256 -c SHA256SUMS
xcrun stapler validate Portero-X.Y.Z.dmg
spctl --assess --type open --context context:primary-signature --verbose=2 Portero-X.Y.Z.dmg
```

After copying the app to `/Applications`, `spctl --assess --type execute --verbose=2 /Applications/Portero.app` must say `accepted` with `source=Notarized Developer ID`, and opening it must show no Gatekeeper warning.

## Building on your own machine

Without any variable the script produces an ad-hoc signed DMG that works on the machine that built it and that Gatekeeper rejects elsewhere. It is the way to test the packaging itself:

```bash
scripts/package-release.sh 0.0.0 /tmp/portero-dist
```

To sign and notarize locally, export `PORTERO_SIGN_IDENTITY` (for example `Developer ID Application: Your Name (TEAMID)`) and `NOTARY_KEY_PATH`, `NOTARY_KEY_ID` and `NOTARY_ISSUER`. The script reads them from the environment only. It prints the identity's name, which is public in every signature, and never the key, its ID or the issuer.

## If notarization fails

The script prints Apple's log for the submission. The usual causes are a binary without the hardened runtime or without a secure timestamp (the script sets both on everything it signs), or a nested executable added to the app without being signed first.
