# Releasing Portinel

How a version becomes a signed, notarized DMG on GitHub. The pipeline is [`release.yml`](../.github/workflows/release.yml); the work happens in [`scripts/package-release.sh`](../scripts/package-release.sh), which you can also run on your own machine.

## What a release contains

- `Portinel-<version>.dmg`: the universal (arm64 and x86_64) app, signed with a Developer ID Application certificate, notarized and stapled, next to an `Applications` link.
- Inside the app, `Contents/Resources`: `LICENSE-MIT`, `LICENSE-APACHE` and `THIRD-PARTY-LICENSES.txt`, the notices of the bundled crates (the packaging script refuses to run without them).
- `SHA256SUMS`: the checksum of the DMG.
- `portinel.rb`: the Homebrew cask for this version, generated from `SHA256SUMS` (see "Publishing the Homebrew cask").
- Inside the app, `Contents/Helpers/portinel`: the universal CLI, signed with the app. Settings links it into `/usr/local/bin`; the Homebrew cask links it into Homebrew's `bin` directory.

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

1. In a pull request, set the workspace version in `Cargo.toml` (`[workspace.package] version`) to `X.Y.Z` and merge it. The tag must be `vX.Y.Z`; the workflow refuses a tag that disagrees with the crate version or whose commit is not on `main`, and refuses to build while a dependency has a published advisory (`cargo deny check advisories`; the Audit workflow also checks weekly).
2. Before tagging, run the workflow by hand on `main`: *Actions → Release → Run workflow*. It signs and notarizes exactly as a release does and attaches the DMG to the run as an artifact (kept 7 days), but creates no release. This is also how to check new secrets.
3. Tag the merge commit and push the tag:

```bash
git switch main && git pull --ff-only
git tag -a vX.Y.Z -m "Portinel X.Y.Z"
git push origin vX.Y.Z
```

The tag is annotated but not signed. What protects the release is who can create the tag (the ruleset in the setup above), the on-`main` check in the workflow and the approval of the `release` environment; the workflow never verifies a tag signature. If you later sign tags with an SSH key, use `git tag -s` and upload the key to GitHub as a signing key so the tag shows as *Verified*.

4. The workflow creates a draft release with the DMG and `SHA256SUMS`. Download the DMG on a clean Mac, check it (below), edit the notes and publish.

## Publishing the Homebrew cask

The cask lives in its own repository, `ohurtadon/homebrew-tap` (decision D8 in the design): Homebrew only treats a repository whose name starts with `homebrew-` as a tap. This repository keeps the template (`packaging/homebrew/portinel.rb.in`) and the generator (`scripts/make-cask.sh`), and every release carries the finished cask as the `portinel.rb` asset.

**Once**, create the public repository `ohurtadon/homebrew-tap` with a README, and protect `main` as in this repository. Create it before the first release, so the pull request with the cask can follow right after publishing: the cask downloads the DMG from the published release.

**For each release**, after you publish it:

1. Download `portinel.rb` from the release and, in a branch of the tap, copy it to `Casks/portinel.rb`.
2. In the tap, run `brew style Casks/portinel.rb` and `brew audit --cask ohurtadon/tap/portinel`, and open a pull request. Do not add `--new`: it also checks that the GitHub repository is notable (30 forks, 30 watchers or 75 stars), a rule for the official `homebrew-cask` repository that a personal tap always fails. `brew audit` only loads a cask from a tap, so add the branch as a tap (`brew tap ohurtadon/tap <path to the clone>`) and trust it. To leave your own trust list alone, set `XDG_CONFIG_HOME` to a throwaway folder for the trust and audit commands, then `brew untap ohurtadon/tap`.
3. On a clean Mac, after merging: `brew install --cask ohurtadon/tap/portinel`. Portinel must open with no Gatekeeper warning, and `portinel ls` must work from a new terminal (`portinel --version` joins the check once [#43](https://github.com/ohurtadon/portinel/issues/43) lands). Then `brew uninstall --cask ohurtadon/tap/portinel` must quit the app and remove the link.

Things to check the first time:

- Homebrew 7 asks you to trust the cask the first time: after tapping it prints `Do you want to proceed with the trust change? [y/n]`, and `y` records `Trusted cask ohurtadon/tap/portinel`. Where it cannot ask (a script, `brew audit`) it refuses with `Refusing to load cask ... from untrusted tap` and suggests `brew trust ohurtadon/tap`. The tap's README says so; the install instructions in this repository's README and on the site must say so too, and the plan item stays open until they do.
- The cask has no `verified:` argument in its `url`: Homebrew 7 deprecates it and warns on every install. The template and the cask in the tap must not bring it back.
- A second macOS user cannot share your Homebrew: `/opt/homebrew/var/homebrew/locks` and `Library/Taps` belong to the user who installed it and the group cannot write to them. For the clean-Mac check, give that user its own prefix (`git clone https://github.com/Homebrew/brew ~/homebrew`, then `eval "$(~/homebrew/bin/brew shellenv)"` in its `~/.zprofile`). The app still goes to `/Applications`, which the `admin` group can write, and the link to `portinel` lands in `~/homebrew/bin`. Homebrew prints `Tier 3` and bottle warnings for that prefix; they are not failures. Delete the user when done.
- The cask links `portinel` into Homebrew's `bin` (`/opt/homebrew/bin` on Apple silicon). A graphical app that launches an agent may not have it on its `PATH`; the agent guide covers registering the absolute path.
- Settings can also link `portinel` into `/usr/local/bin`. Both links point at the same helper, so having both does no harm.

Updating the tap by hand costs one small pull request per release. Automating it would need a token that lets a workflow here write to the tap, which is a new secret and a new trust boundary; do not add it without the owner deciding it.

## Checking a DMG

```bash
shasum -a 256 -c SHA256SUMS
xcrun stapler validate Portinel-X.Y.Z.dmg
spctl --assess --type open --context context:primary-signature --verbose=2 Portinel-X.Y.Z.dmg
```

After copying the app to `/Applications`, `spctl --assess --type execute --verbose=2 /Applications/Portinel.app` must say `accepted` with `source=Notarized Developer ID`, and opening it must show no Gatekeeper warning.

## Building on your own machine

Without any variable the script produces an ad-hoc signed DMG that works on the machine that built it and that Gatekeeper rejects elsewhere. It is the way to test the packaging itself:

```bash
scripts/package-release.sh 0.0.0 /tmp/portinel-dist
```

To sign and notarize locally, export `PORTINEL_SIGN_IDENTITY` (for example `Developer ID Application: Your Name (TEAMID)`) and `NOTARY_KEY_PATH`, `NOTARY_KEY_ID` and `NOTARY_ISSUER`. The script reads them from the environment only. It prints the identity's name, which is public in every signature, and never the key, its ID or the issuer.

## If notarization fails

The script prints Apple's log for the submission. The usual causes are a binary without the hardened runtime or without a secure timestamp (the script sets both on everything it signs), or a nested executable added to the app without being signed first.
