# Releasing Drum Spike

A release is one installer, `Drum-Spike_<version>.pkg` (the app and the DAW plugin choices), signed
with a Developer ID and notarized by Apple, plus `SHA256SUMS` and release notes on the GitHub release
page. A release has no disk image (#1021). Only maintainers with the signing Mac release; contributors
and agents run `--dry-run` only.

The installer holds the Apple silicon app (M1 and newer). The app bundles no dynamic libraries;
`build-dmg.sh` checks that. The scripts handle names and paths only (the two signing identities and the
notary profile); they never read a password, a certificate or a key.

## Architectures of a release

`apps/desktop/scripts/release-archs` is one tracked line: `arm64` now, `arm64 x86_64` to bring
Intel back. `arm64` is always listed. `DRUMSPIKE_RELEASE_ARCHS` overrides the file for a test or a
manual run. `release.sh` stops on an unknown value, on a list without `arm64`, and on `--arch`
with an unlisted architecture.

While only `arm64` is listed, these are skipped: the Intel build, signing and notarization, the job
`intel-check` and "Check the Intel app" below.

There is no Intel installer yet (#1021). With `x86_64` listed, a signed `release.sh` run that builds both
architectures or publishes stops with a message. `release.sh --arch x86_64` without `--publish` builds and
notarizes the Intel `.app` only. To release for Intel again, someone has to decide the form of the Intel
file first; the Intel steps of `release.sh` and `release.yml` are still there. The plugin bundles stay
universal.

## Release by tag (the normal way)

`.github/workflows/release.yml` runs on the self-hosted signing runner (label `arm64-mac`). The
key never leaves that Mac's keychain. The workflow reads the signing identity from the
repository variable `DRUMSPIKE_SIGN_IDENTITY` (Settings, Actions, Variables); it holds the name
of the "Developer ID Application" certificate, never a secret. Job `check` stops before any
build when the variable does not hold a Developer ID Application identity:

```
::error::the repository variable DRUMSPIKE_SIGN_IDENTITY does not hold a Developer ID
Application identity. Set it under Settings, Actions, Variables, then run this workflow again.
```

Set the variable or fix its value, then run the workflow again.

1. `ci` is green on the release commit. The version is set in `Cargo.toml` (workspace),
   `apps/desktop/src-tauri/tauri.conf.json`, `apps/desktop/package.json` and
   `apps/desktop/selftest/shell.json`, and `docs/release-notes/release-notes-X.Y.Z.md` exists.
   The lock files (`Cargo.lock`, `apps/desktop/package-lock.json`) carry the same version:
   `release.sh` runs `cargo metadata --locked`, and a stale `Cargo.lock` stops the build job.
   `tools/release/cut.py plan`, `notes` and `bump` prepare these steps (`bump` moves the lock
   files with the version).
2. Push the tag: `git tag vX.Y.Z && git push origin vX.Y.Z`.
3. Job `check` stops early when the tag differs from one of the four versions, the notes file is
   missing, or `ci` is not green on the commit (a docs-only commit has no `ci` run; the check then
   looks at its parents).
4. Job `build` tests that the signing key works (a locked keychain fails here with a clear
   message), runs `release.sh` and uploads the installer and `SHA256SUMS`.
5. Job `intel-check` runs on the Intel runner (label `x86-mac`) only when the build made an Intel
   `.dmg`. No build makes one now (#1021), so the job is skipped.
6. Job `publish` makes a DRAFT release (`release.sh --publish-only --draft`). A maintainer reads
   the draft and presses "Publish release"; deleting the draft publishes nothing.
   `tools/release/cut.py status vX.Y.Z` prints the job times and checks the assets against
   `SHA256SUMS`.

Dry run (everything except the publish), on any commit: Actions > release > Run workflow with
`dry_run`, or `gh workflow run release.yml -f dry_run=true`.

The signing runner needs: the login keychain unlocked, `gh` logged in as a maintainer (the draft is
made with that login), and the runner service in the login security session (see "Errors",
`errSecInternalComponent`). The first signature from the runner may ask once to let `codesign` use
the key: choose "Always Allow".

## The installer (#511, #1021)

`release.sh` builds, signs, notarizes, staples and checks the `.app` first. Then
`tools/release/build_plugin_pkg.sh` makes `target/installer/Drum-Spike_<version>.pkg`. Each bundle is its
own component with its own choice on the Customize page, all on by default:

| Part | Choice | Bundle | Install location |
|---|---|---|---|
| `app` | Drum Spike app | `Drum Spike.app` | `/Applications` |
| `vst3` | Plugin for VST3 hosts | `DrumSpikeAra.vst3` | `/Library/Audio/Plug-Ins/VST3` |
| `au` | Plugin for Logic (AU) | `DrumSpikeAra.component` | `/Library/Audio/Plug-Ins/Components` |
| `aax` | Plugin for Pro Tools (AAX) | `DrumSpikeAra.aaxplugin` | `/Library/Application Support/Avid/Audio/Plug-Ins` |

The app and the AAX bundle arrive already signed; the scripts never sign or change them. The installer
shows a short readme with the locations and how to remove each part. The package has no install script,
no plugin writes into the app, and each part works without the others (the standalone rule). The app
replaces an installed copy of any version. Every part has the release version: `tools/release/cut.py bump`
sets `plugins/ara/Cargo.toml` and `plugins/ara/Cargo.lock` together with the four app files.

### The variables of the installer

| Variable | Meaning | In `release.yml` |
|---|---|---|
| `DRUMSPIKE_INSTALLER_IDENTITY` | name of the "Developer ID Installer" certificate. A signed run stops without it | repository variable, must be set |
| `DRUMSPIKE_INSTALLER_PARTS` | the parts, default `app vst3 au aax`. `app` is always listed; `app` alone gives an app-only installer | repository variable, optional |
| `DRUMSPIKE_AAX_BUNDLE` | path of a signed AAX bundle at the release version, from outside the repository | repository variable; set this or the next one when `aax` is listed |
| `DRUMSPIKE_AAX_COMMAND` | executable (no arguments) whose last output line is the path of a signed bundle built for the current source. The path variable wins | repository variable |
| `DS_ARA_DEPS` | absolute path of the third-party parts of the plugin build (default `plugins/ara/.deps`) | repository variable; set it, outside the checkout (the checkout cleans ignored files) |
| `DRUMSPIKE_INSTALLER_DIR` | folder of the installer (default `target/installer`) | not passed |

Needs, once, on the signing Mac: a "Developer ID Installer" certificate (next to the "Developer ID
Application" one) and, for `vst3` and `au`, `plugins/ara/check.sh deps` (with the same `DS_ARA_DEPS`).

- Order: the app first. Then `plugins/ara/check.sh build` (for `vst3` and `au`), then the AAX bundle is
  taken and checked (version, `codesign --verify`), then `build_plugin_pkg.sh` signs the CLAP inside and
  then the bundle for VST3 and AU (hardened runtime, secure timestamp), makes the package with `pkgbuild`
  and `productbuild`, signs it, notarizes, staples and runs the strict check.
- A listed part that cannot be built or checked stops the run. The message names the part and the value
  of `DRUMSPIKE_INSTALLER_PARTS` for a rerun without it. No part is left out silently.
- At publish the installer must pass `check_plugin_pkg.sh --arch arm64 --version <version>` and hold
  exactly the listed parts. The release text lists them. After the upload, `release.sh --draft` downloads
  the installer and `SHA256SUMS` from the draft and checks them again; a failure stops the run.
- Before you publish a draft: `tools/release/check_release_draft.sh vX.Y.Z`. It downloads the assets and
  checks: a draft; exactly the `.pkg` and `SHA256SUMS`; the sums; the strict package check; the app is in
  the installer; the text names the version and the installer and passes `tools/check_private.py` (needs
  `DRUMSPIKE_PRIVATE_WORDS`). The last line is `PASS` or `FAIL`. It installs nothing.
- `tools/release/check_plugin_pkg.sh [--unsigned-ok] [--arch arm64] [--version X.Y.Z] [--sums SHA256SUMS] <pkg>`
  expands the package into a temp folder and never installs. It checks: the title, choices and
  `hostArchitectures` of the product definition; per component the install location, a payload of
  its bundle only, no install script, a not relocatable bundle (at least one component must be
  present); the Developer ID Installer
  certificate (`pkgutil --check-signature`), `spctl -a -t install`, `stapler validate`, the Developer ID
  Application signature of the VST3, AU and app, and the stapled ticket of the app; `codesign --verify --deep --strict` on each bundle;
  `lipo` names arm64 and x86_64 (at least arm64 with `--arch arm64`); the versions of the component
  packages, bundles, CLAPs and app are the same. `--unsigned-ok` skips ONLY the
  signature checks and says so; use it on a dev machine. A package built without the signing names
  (`build_plugin_pkg.sh` alone) passes only with that flag.

## Before the first manual run (once)

1. The keychain holds a "Developer ID Application" certificate with its private key:
   `security find-identity -v -p codesigning`.
2. The repository variable `DRUMSPIKE_SIGN_IDENTITY` (Settings, Actions, Variables) holds the
   name of that certificate; the release workflow reads it from there and refuses anything that
   is not a Developer ID Application identity. A manual run instead exports the name (section
   "Manual procedure").
3. The keychain holds a notary profile: `xcrun notarytool store-credentials <profile>` asks for the
   Apple ID, the team ID and an app-specific password. Type them into the tool, never into a file.
4. The Xcode command line tools (`xcrun --find notarytool`) and the Intel Rust target
   (`rustup target add x86_64-apple-darwin`) are installed.
5. `gh auth status` shows a maintainer login.

## Manual procedure (fallback when the runner is down)

```sh
export DRUMSPIKE_SIGN_IDENTITY="Developer ID Application: <name> (<team id>)"
export DRUMSPIKE_INSTALLER_IDENTITY="Developer ID Installer: <name> (<team id>)"
export DRUMSPIKE_NOTARY_PROFILE=<profile>
export DRUMSPIKE_AAX_BUNDLE=<path>                   # or DRUMSPIKE_AAX_COMMAND, or DRUMSPIKE_INSTALLER_PARTS="app vst3 au"
apps/desktop/scripts/release.sh --dry-run            # prints every command, runs none
apps/desktop/scripts/release.sh                      # the app, then the installer: build, sign, notarize, staple
```

Then run the checks below. Publish only when they pass:

```sh
uv run --no-project python tools/release/cut.py check-midi   # the full MIDI timing corpus (#174; the pytest run keeps the quick corpus only)
apps/desktop/scripts/release.sh --publish-only --dry-run
apps/desktop/scripts/release.sh --publish-only
```

The script checks that the identity and the profile exist; builds and signs the `.app` with the hardened
runtime and a secure timestamp; sends a zip of the `.app` to Apple, staples and validates the ticket; then
makes, signs, notarizes, staples and checks the installer (so a copied app starts offline).

`--publish-only` checks that `gh` is logged in, the work tree is clean and `HEAD` is pushed; stops
when the tag or the release exists (`--replace` deletes them first); checks the installer; writes
`SHA256SUMS` and the notes (`DRUMSPIKE_RELEASE_NOTES=<file>` for your own text); and runs
`gh release create` with the `.pkg` and `SHA256SUMS`. `DRUMSPIKE_GH_REPO=<owner>/<name>` selects another
repository (default `Cherry-Blossom-Valley/drumspike`).

## Check the Intel app

This applies to an Intel `.dmg`, which no release makes now (#1021). Under the hardened runtime, library
validation needs a Team ID, which only the Developer ID build has. On an Intel Mac:

```sh
v=X.Y.Z
mkdir -p ~/release-check && cd ~/release-check && rm -rf mnt app && mkdir mnt app
hdiutil attach -readonly -nobrowse -noautoopen -mountroot mnt "Drum Spike_${v}_x86_64.dmg"
ditto "mnt/Drum Spike/Drum Spike.app" "app/Drum Spike.app" && hdiutil detach "mnt/Drum Spike"
codesign -dvv "app/Drum Spike.app/Contents/MacOS/drumspike-desktop" 2>&1 | grep -E "Authority=Developer|TeamIdentifier"
"app/Drum Spike.app/Contents/MacOS/drumspike-desktop" --app-info
```

Pass: `Authority=Developer ID Application` and the team ID, `--app-info` exits 0 with `"ok":true`.

## What success looks like

```sh
spctl -a -t install -vv "Drum-Spike_<version>.pkg"   # accepted, source=Notarized Developer ID
xcrun stapler validate "Drum-Spike_<version>.pkg"     # The validate action worked!
shasum -a 256 -c SHA256SUMS                          # the installer: OK
```

## Check on a second Mac

Use an Apple silicon Mac without the build tools. Download the `.pkg` (a download sets the quarantine
flag, so Gatekeeper checks it), open it and install: no "cannot be opened" dialog. Start "Drum Spike" from
Applications; Drum Spike > About Drum Spike shows the version and the licence notice. Offline test: turn
Wi-Fi off, start the installed app again.

## Entitlements

The file is `apps/desktop/src-tauri/entitlements.plist`. It is empty on purpose. The app needs no
exception to the hardened runtime: audio is output only (no microphone key); no plug-ins are
loaded; no App Sandbox (the app opens
project folders anywhere). The comment in the file explains each key that was left
out. Add a key only when a test shows the need, and say why in the file.

## Errors

Read Apple's reason first: `xcrun notarytool log <submission-id> --keychain-profile drumspike-notary`.
The script prints it when a submission is not accepted. The submission ID is in
`target/release-notary-<arch>-app.log` (the `.app`) or `target/release-notary-plugin-pkg.log`
(the installer); `DRUMSPIKE_RELEASE_LOG=<path>.log` moves them to `<path>-<arch>-app.log` and
`<path>-plugin-pkg.log`.

| Message | Cause | Action |
|---|---|---|
| `errSecInternalComponent` from the runner's probe step (release.yml) | The runner service runs in its own security session (`SessionCreate` true in its plist) and cannot use the login keychain | Set `SessionCreate` to false in the runner's launchd plist, restart the runner service (`./svc.sh stop && ./svc.sh start`), run the workflow again. |
| `the repository variable DRUMSPIKE_SIGN_IDENTITY does not hold a Developer ID Application identity` (release.yml, job `check`) | The variable is unset, or it does not start with `Developer ID Application: ` | Set it under Settings, Actions, Variables to the name of the certificate, and run the workflow again. |
| `identity not found in the keychain` | Name differs from the certificate, or the certificate expired or has no private key | Run `security find-identity -v -p codesigning`. Copy the name exactly. Install the certificate again if it is missing. |
| `notary profile not usable` | Profile never made, made on another Mac or another user, or Apple refused the sign-in (run the check command it prints to see the reason) | Run `xcrun notarytool store-credentials drumspike-notary`. |
| `HTTP status code: 401` or "Invalid credentials" | App-specific password revoked, or Apple ID or team ID wrong | Make a new app-specific password at appleid.apple.com. Run `store-credentials` again. |
| "You must first sign the relevant contracts" (403) | New Apple developer agreement not accepted | Accept it at developer.apple.com (Account). Run the script again. |
| `The signature of the binary is invalid` or `is not signed with a valid Developer ID certificate` | Signed with the wrong certificate (for example "Apple Development") | Use the "Developer ID Application" certificate. |
| `The signature does not include a secure timestamp` | Signed without `--timestamp`, or the timestamp server was not reachable | Check the network. Run the script again; it always passes `--timestamp`. |
| `The executable does not have the hardened runtime enabled` | Signing step skipped or replaced | Run the script again. Do not sign by hand. |
| `The binary uses an SDK older than 10.9` or "the binary is not signed" for a nested file | A new nested binary in the bundle | Sign the nested file first, then the `.app`. Change `build-dmg.sh`. |
| Status `Invalid` for another reason | See the `issues` list in the log | Fix the cause. The installer is rebuilt on each run. |
| `Package Invalid` after a long wait, or no answer | Apple service is slow | Run `xcrun notarytool history --keychain-profile drumspike-notary`, wait, and read the log by ID. |
| `stapler staple` says "Could not find base64 encoded ticket" or error 65 | Ticket not ready yet | Wait one minute and run `xcrun stapler staple` again on the same file (the `.app` or the `.pkg`). |
| `installer part '...' failed` | A listed part could not be built or checked | Fix the cause, or rerun with the `DRUMSPIKE_INSTALLER_PARTS` value that the message names. |
| `DRUMSPIKE_INSTALLER_IDENTITY is not set` | The installer needs its certificate name | Set it (section "The installer"). |
| `there is no Intel installer` | `x86_64` is listed in `release-archs` | Set the file to `arm64` (section "Architectures of a release"). |
| `Rust target missing: rustup target add x86_64-apple-darwin` | The Intel target is not installed | Run the command it prints. Never run `rustup default`. |
| `release or tag v<version> exists on github.com/...: stop` | The version was published before | Raise `"version"` in `tauri.conf.json`, commit, push, run again. Or, to publish the same version again, add `--replace`. |
| `gh is not logged in` | No `gh` login on the signing Mac | `gh auth login`. |
| `HEAD ... is not pushed` or `the work tree is not clean` | The release commit is not on GitHub | Commit, `git push`, run again. |
| `--publish needs a notarized installer` | The two variables are not set | Export them (section "Procedure"). |
| `spctl` says `rejected` and `source=Unnotarized Developer ID` | The `.pkg` was not stapled, or an old file is used | Run the script again and use the new file. |
| Second Mac still shows the dialog | The file came from the ad hoc build, or a different copy | Check `codesign -dvv` shows the Developer ID authority and `TeamIdentifier=2NZX5Q2ESG`. |

## Rules

- Never put a password, a certificate or a key in a file, a commit or a chat.
- The app has no updater.
- No dynamic library is committed or bundled; `build-dmg.sh` stops when the bundle would contain one.
- Tags and releases are made by maintainers only.
