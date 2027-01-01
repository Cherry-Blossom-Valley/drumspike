# Releasing Drum Spike

A release is one `.dmg` file per listed architecture (see "Architectures of a release"), each signed
with a Developer ID and notarized by Apple, plus `SHA256SUMS` and release notes on the GitHub release page. Only maintainers with
the signing Mac release; contributors and agents run `--dry-run` only.

| Architecture | Macs | File |
|---|---|---|
| `arm64` | Apple silicon (M1 and newer) | `target/aarch64-apple-darwin/release/bundle/dmg/Drum Spike_<version>_aarch64.dmg` |
| `x86_64` | Intel | `target/x86_64-apple-darwin/release/bundle/dmg/Drum Spike_<version>_x86_64.dmg` |

The Apple Silicon Mac builds both (the Intel app is a cross build). The app bundles no dynamic
libraries; `build-dmg.sh` checks that. The scripts handle two names only (the
signing identity and the notary profile); they never read a password, a certificate or a key.

## Architectures of a release

`apps/desktop/scripts/release-archs` is one tracked line: `arm64` now, `arm64 x86_64` to bring
Intel back. `arm64` is always listed. `DRUMSPIKE_RELEASE_ARCHS` overrides the file for a test or a
manual run. `release.sh` stops on an unknown value, on a list without `arm64`, and on `--arch`
with an unlisted architecture.

While only `arm64` is listed, these are skipped: the Intel build, signing and notarization; the
x86_64 `.dmg`, its line in `SHA256SUMS`, its upload and its asset in the release; the job
`intel-check` and "Check the Intel app" below. The sections below that speak of both files apply
when `x86_64` is listed. Before you add `x86_64` again, make sure the Intel runner (label `x86-mac`)
is online. The plugin installer is not affected: it stays universal.

## Release by tag (the normal way)

`.github/workflows/release.yml` runs on the self-hosted signing runner that the repository
variable `DRUMSPIKE_RELEASE_RUNNER` selects (Settings, Actions, Variables). With the variable
unset, the jobs `check`, `build` and `publish` run on the default signing runner (label
`arm64-mac`). With the variable set to another self-hosted runner label (for example
`studio-mac`), those three jobs run there. The job `intel-check` always runs on the Intel runner
(label `x86-mac`). The key never leaves the signing Mac's keychain. The workflow reads the
signing identity from the repository variable `DRUMSPIKE_SIGN_IDENTITY` (Settings, Actions,
Variables); it holds the name of the "Developer ID Application" certificate, never a secret. Job
`check` stops before any build when the variable does not hold a Developer ID Application
identity:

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
   message), runs `release.sh` for the listed architectures and uploads their `.dmg` files and
   `SHA256SUMS`.
5. Job `intel-check` runs the Intel check (below) on the Intel runner (label `x86-mac`), only when
   `x86_64` is listed.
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

## What a signing host needs

Every Mac that acts as the signing runner (the default one or a second one) needs:

1. A "Developer ID Application" certificate **with its private key** in the login keychain:
   `security find-identity -v -p codesigning`.
2. The notary profile `drumspike-notary` (`xcrun notarytool store-credentials drumspike-notary`).
3. `gh` logged in as a maintainer (`gh auth status`): the draft release is made with that login.
4. The runner service with `SessionCreate` set to **false** in its launchd plist, so it can use
   the login keychain (see "Errors", `errSecInternalComponent`).
5. Both Rust targets: `rustup target add aarch64-apple-darwin x86_64-apple-darwin` (the signing
   host builds both architectures).

## Switch the signing host for one release

1. On the second host: install the runner, then work through the list above ("What a signing
   host needs").
2. Set the repository variable `DRUMSPIKE_RELEASE_RUNNER` (Settings, Actions, Variables) to the
   label of that runner, for example `studio-mac`. The next release run (tag push or
   workflow_dispatch) runs `check`, `build` and `publish` there; `intel-check` stays on
   `x86-mac`.
3. Switch back: set the variable back to the default host's label, or delete the variable:
   unset, the workflow uses the default signing runner (`arm64-mac`). No file changes are needed
   for either direction.

## The plugin installer (#511)

A release can carry a third file, `Drum-Spike-Plugin_<version>.pkg`: one signed and notarized
installer for the DAW plugin (universal by default). `build_plugin_pkg.sh --app <Drum Spike.app>` adds
the standalone app and names the file `Drum-Spike_<version>.pkg`: one installer for everything. Each
bundle is its own component with its own choice on the Customize page, all on by default:

| Choice | Bundle | Install location | In the package |
|---|---|---|---|
| Drum Spike app | `Drum Spike.app` | `/Applications` | only with `--app <app>` |
| Plugin for Pro Tools (AAX) | `DrumSpikeAra.aaxplugin` | `/Library/Application Support/Avid/Audio/Plug-Ins` | only with `--aax <bundle>` |
| Plugin for VST3 hosts | `DrumSpikeAra.vst3` | `/Library/Audio/Plug-Ins/VST3` | always (with `--app`: when there is one) |
| Plugin for Logic (AU) | `DrumSpikeAra.component` | `/Library/Audio/Plug-Ins/Components` | when `.deps/delivery` has it, or `--au <bundle>` |

The app (signed, notarized and stapled by `release.sh`) and the AAX bundle arrive already signed; the
script never signs or changes them. The installer shows a short readme with the locations and how to
remove each part. The package has no install script, no plugin writes into the app, and each part
works without the others (the standalone rule). The app replaces an installed copy of any version.
The plugin has the version of the app: `tools/release/cut.py bump`
sets `plugins/ara/Cargo.toml` and `plugins/ara/Cargo.lock` together with the four app files.
`--arch arm64` (or `DRUMSPIKE_PLUGIN_ARCHS=arm64`) on both scripts makes and checks an Apple silicon
package: each binary must contain arm64. No binary is thinned. `release.sh` does not pass `--app` yet.

Needs, once, on the signing Mac: a "Developer ID Installer" certificate (next to the "Developer ID
Application" one) and the third-party parts of `plugins/ara/check.sh deps`. Then
`release.sh` reads one more name:

```sh
DRUMSPIKE_INSTALLER_IDENTITY="Developer ID Installer: <name> (<team id>)"
```

- Order: `release.sh` builds, notarizes and checks both `.dmg` files first. Then it runs
  `tools/release/build_plugin_pkg.sh --build`: `plugins/ara/check.sh build`, then it signs the CLAP
  inside and then the bundle, for VST3 and AU (hardened runtime, secure timestamp), makes the
  package with `pkgbuild` and `productbuild`, signs it, notarizes, staples and runs the strict check.
- At publish the package must pass `tools/release/check_plugin_pkg.sh --version <version>`; it then
  goes into `SHA256SUMS` and the release. After the upload, `release.sh --draft` downloads the
  package and `SHA256SUMS` from the draft and checks them again (checksum, signature, staple, version).
- A failing plugin build or check prints a `WARNING` and the release goes on with the app files
  only. It never fails the app release. A draft check that fails prints the command that deletes the
  package from the draft.
- The one switch: `DRUMSPIKE_PLUGIN_PKG=off` (also `0`, `no`, `false`) builds and ships no package.
  Without `DRUMSPIKE_INSTALLER_IDENTITY` the plugin step is skipped with a message.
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
- Workflow: `release.yml` must upload and download the package between the `build` and the `publish`
  job. The change is a proposal for the owner: `docs/release-plugin-pkg-workflow.diff` (maintainers
  only change `.github/workflows`).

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
export DRUMSPIKE_NOTARY_PROFILE=<profile>
apps/desktop/scripts/release.sh --dry-run            # prints every command, runs none
apps/desktop/scripts/release.sh                      # the listed architectures: build, sign, notarize, staple
```

Then run the checks below, and the Intel check when `x86_64` is listed. Publish only when they pass:

```sh
uv run --no-project python tools/release/cut.py check-midi   # the full MIDI timing corpus (#174; the pytest run keeps the quick corpus only)
apps/desktop/scripts/release.sh --publish-only --dry-run
apps/desktop/scripts/release.sh --publish-only
```

For each architecture the script: checks that the identity and the profile exist; builds and signs
the `.app` with the hardened runtime and a secure timestamp; sends a zip of the `.app` to Apple,
staples and validates the ticket; makes the `.dmg` of the stapled `.app` and signs it; sends the
`.dmg` to Apple, staples and validates it; mounts the `.dmg` and checks that the `.app` inside has
its ticket (so a copied app starts offline). `--arch arm64` or `--arch x86_64` limits a run to one
architecture.

`--publish-only` checks that `gh` is logged in, the work tree is clean and `HEAD` is pushed; stops
when the tag or the release exists (`--replace` deletes them first); copies the files with names
without spaces (`Drum-Spike_<version>_<arch>.dmg`); writes `SHA256SUMS` and the notes
(`DRUMSPIKE_RELEASE_NOTES=<file>` for your own text); and runs `gh release create`.
`DRUMSPIKE_GH_REPO=<owner>/<name>` selects another repository (default
`Cherry-Blossom-Valley/drumspike`).

## Check the Intel app

Under the hardened runtime, library validation needs a Team ID, which only the Developer ID build
has. On an Intel Mac:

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
spctl -a -t open --context context:primary-signature -v "<file>.dmg"   # accepted, source=Notarized Developer ID
xcrun stapler validate "<file>.dmg"                                    # The validate action worked!
shasum -a 256 -c SHA256SUMS                                            # every file: OK
```

## Check on a second Mac

Use a Mac without the build tools, the `aarch64` file on Apple silicon and the `x86_64` file on
Intel. Download the `.dmg` (a download sets the quarantine flag, so Gatekeeper checks it), drag
"Drum Spike" to Applications and start it: no "cannot be opened" dialog, Drum Spike > About Drum
Spike shows the version and the licence notice. Offline test: turn Wi-Fi off, copy the app from the `.dmg` again,
start it.

## Entitlements

The file is `apps/desktop/src-tauri/entitlements.plist`. It is empty on purpose. The app needs no
exception to the hardened runtime: audio is output only (no microphone key); no plug-ins are
loaded; no App Sandbox (the app opens
project folders anywhere). The comment in the file explains each key that was left
out. Add a key only when a test shows the need, and say why in the file.

## Errors

Read Apple's reason first: `xcrun notarytool log <submission-id> --keychain-profile drumspike-notary`.
The script prints it when a submission is not accepted. The submission ID is in
`target/release-notary-<arch>-app.log` (the `.app`) or `target/release-notary-<arch>-dmg.log`
(the `.dmg`); `DRUMSPIKE_RELEASE_LOG=<path>.log` moves them to `<path>-<arch>-<app|dmg>.log`.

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
| Status `Invalid` for another reason | See the `issues` list in the log | Fix the cause. The dmg is rebuilt on each run. |
| `Package Invalid` after a long wait, or no answer | Apple service is slow | Run `xcrun notarytool history --keychain-profile drumspike-notary`, wait, and read the log by ID. |
| `stapler staple` says "Could not find base64 encoded ticket" or error 65 | Ticket not ready yet | Wait one minute and run `xcrun stapler staple` again on the same file (the `.app` or the `.dmg`). |
| `the app inside ... has no stapled ticket` | The `.dmg` was made from an `.app` without a ticket (an old `.dmg`, or `build-dmg.sh` run by hand without `--dmg-only`) | Run the script again. It staples the `.app` before it makes the `.dmg`. |
| `no app at ... (run build-dmg.sh --app-only first)` | `build-dmg.sh --dmg-only` found no `.app` | Run the script again; it runs `--app-only` first. |
| `Rust target missing: rustup target add x86_64-apple-darwin` | The Intel target is not installed | Run the command it prints. Never run `rustup default`. |
| `release or tag v<version> exists on github.com/...: stop` | The version was published before | Raise `"version"` in `tauri.conf.json`, commit, push, run again. Or, to publish the same version again, add `--replace`. |
| `gh is not logged in` | No `gh` login on the signing Mac | `gh auth login`. |
| `HEAD ... is not pushed` or `the work tree is not clean` | The release commit is not on GitHub | Commit, `git push`, run again. |
| `--publish needs a notarized .dmg` | The two variables are not set | Export them (section "Procedure"). |
| `spctl` says `rejected` and `source=Unnotarized Developer ID` | The `.dmg` was not stapled, or an old file is used | Run the script again and use the new file. |
| Second Mac still shows the dialog | The file came from the ad hoc build, or a different copy | Check `codesign -dvv` shows the Developer ID authority and `TeamIdentifier=2NZX5Q2ESG`. |

## Rules

- Never put a password, a certificate or a key in a file, a commit or a chat.
- The app has no updater.
- No dynamic library is committed or bundled; `build-dmg.sh` stops when the bundle would contain one.
- Tags and releases are made by maintainers only.
