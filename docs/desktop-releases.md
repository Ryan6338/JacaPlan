# Publish a signed JacaPlan desktop release

## Configure a public repository

The source and manual can be published independently of the desktop binaries. Ordinary pushes to `main` do not build or publish a release.

1. In [Ryan6338/JacaPlan](https://github.com/Ryan6338/JacaPlan), open **Settings → Secrets and variables → Actions → Variables**. Set the repository variable `JACAPLAN_UPDATE_REPOSITORY` to `Ryan6338/JacaPlan`. For a fork, use its own `owner/name` without a URL, leading slash or `.git` suffix.
2. Confirm that `packaging/desktop-release.pub` contains the base64 public key for your signing key. Both release paths compile this key into the planner. If you need a new pair, follow the instructions below before building the first release.
3. Protect `main`, the release branches and version tags. Review workflow changes and restrict who can publish releases. The workflow expects the default branch to be `main`.

Manual builds on public repositories need no signing secret or repository variable. Signing a draft, building a release branch and publishing a release require the repository variable to match `github.repository`. The workflow embeds the repository and sets `JACAPLAN_GITHUB_ISSUE_URL` to its new issue page. The crash dialog can copy a log and open a draft when the user chooses to do so. If you rename or transfer the repository, review this setting and build a new release. Existing copies retain the repository and public key used when they were built.

Local builds use the same `JACAPLAN_UPDATE_REPOSITORY` environment variable at compile time. Without a valid `owner/name`, the app shows offline notes and makes no update requests. A build with a repository but no `JACAPLAN_UPDATE_KEY` supports manual checks only. See [Update JacaPlan](../manual/src/updates.md).

## Build a commit from main

1. Open **Actions → Build desktop release → Run workflow** and select **main**.
2. Paste the commit SHA from the history of `main`, or leave it blank for the tip at dispatch. A unique prefix of at least seven hexadecimal characters also works.
3. Leave **Sign the builds and create a draft GitHub release** unchecked and choose **Run workflow**.
4. Check the full commit SHA, version and run ID in the run summary. Download the five `planner-*` artifacts and `checksums-<commit>` from that run. Extract the five installers, five portable executables and `SHA256SUMS` into one directory and run `sha256sum -c SHA256SUMS` there. The manual artifacts are retained for 14 days.

Each run tests and builds Windows x86-64, macOS Intel and Apple silicon, and Linux x86-64 and ARM64 from the same commit. The default run produces installers and portable builds for review without creating a tag or release. To release these exact files, follow [local signing](#publish-with-the-local-signing-key) before the artifacts expire. For [GitHub environment signing](#create-a-draft-with-github-environment-signing), select the signing option when starting the build.

## Installer checks

The workflow packages the original portable executable on its native runner. Each `planner-*` artifact contains the pair for one platform. [The download page](https://jacaplan.com/#download) reads the latest stable release. See [website deployment](website.md#desktop-downloads) for the one-time site update.

| Platform | Installer suffix | Checks in Actions |
| --- | --- | --- |
| Windows x86-64 | `windows-x86_64-setup.exe` | Compile with Inno Setup 6. Install into a clean user profile, check the Start shortcut, project open command and binary hash, then uninstall. |
| macOS Apple silicon and Intel | `macos-aarch64.pkg`, `macos-x86_64.pkg` | Check the native architecture, install the package on the runner and verify the bundle seal and version. |
| Debian and Ubuntu AMD64 and ARM64 | `linux-x86_64.deb`, `linux-aarch64.deb` | Calculate library dependencies, validate the desktop entry, extract and compare the payload and check MIME registration. |

For a local build, place the [matching portable file](../README.md#download) in `dist/` with its full versioned release name. From the repository root, use the matching command with the workspace version.

- **Windows** — Run `./packaging/windows.ps1 -Version 0.1.0` in PowerShell with Inno Setup 6 installed. Reserve `-TestInstall` for a disposable Windows profile.
- **macOS** — Run `bash packaging/macos.sh 0.1.0` with Xcode Command Line Tools installed.
- **Linux** — Run `bash packaging/linux.sh 0.1.0` with `dpkg-dev`, `desktop-file-utils` and `shared-mime-info` installed. The build host determines the minimum library versions.

Before publishing, test launch from the apps list, opening a sample `.jplan`, upgrades and removal on each target. Keep a second document open with unsaved changes when testing file associations. Follow [the Mac test plan](macos-test-plan.md#other-mac-integration-paths) for Finder and Gatekeeper.

**Platform trust** — The release key signs the downloads for verification with JacaPlan’s public key. Windows builds have no Authenticode signature. The Mac app receives an ad hoc signature inside its package. The workflow does not use Developer ID signing or notarization. Operating systems may warn or block these builds. If adding platform signing, complete it on the build runner before computing checksums. Changing a downloaded file invalidates its detached signature.

## Refresh embedded licences

The executable includes the project licences, notices, attributions, font terms and a [desktop dependency inventory](../licenses/desktop.json). Open **? → About JacaPlan → Licences** to inspect the bundled texts offline. **? → Report an issue**, the About window and the crash reporter all use the [public issue form](https://github.com/Ryan6338/JacaPlan/issues/new) unless `JACAPLAN_GITHUB_ISSUE_URL` overrides it at build time.

After changing dependencies or desktop targets, run `python3 scripts/desktop-licences.py` with Python 3.11 or later. Review the updated inventory and any extra notices in [ATTRIBUTION.md](../ATTRIBUTION.md). The tool reads locked Cargo packages for all five targets and uses the local copies of missing upstream notices. Run `python3 scripts/desktop-licences.py --check` to reproduce the release check. Ordinary builds use the checked-in inventory directly.

## Prepare a signing key

Keep the Ed25519 private key outside the checkout. Back it up securely. Never put it in a tag, artifact or commit. Keep the same key across releases. Changing it requires a new trusted installation for existing users.

If you already hold the matching private key, reuse it. Otherwise, run these commands with OpenSSL 3 in a private directory outside the repository. Choose an unused filename. Copy only the printed base64 public key into `packaging/desktop-release.pub` and commit that file.

```sh
umask 077
openssl genpkey -algorithm ED25519 -out release.pem
openssl pkey -in release.pem -pubout -outform DER | tail -c 32 | openssl base64 -A
```

Run `python3 scripts/test_release_artifacts.py` from the source root with Python 3.11 or later and OpenSSL 3 to check both signing paths using a disposable key.

## Publish with the local signing key

1. Update the stable workspace version in `Cargo.toml` and `Cargo.lock`. Add a matching `## v<version>` section to [the changelog](../CHANGELOG.md). That section becomes the GitHub release notes and the offline notes.
2. Use a successful [manual build](#build-a-commit-from-main) or push the reviewed source on a branch named `release-v<version>`. Keep a release branch until publication completes. Its artifacts expire after three days.
3. Review all ten downloads and `SHA256SUMS` from the same run. For a manual build, check out the exact commit printed in the run summary before tagging, even if `main` has advanced. For a release branch, merge the PR and check out the commit on `main` with the identical source tree.
4. On the signing machine, set `BUILD_COMMIT`, `RUN_ID` (the numeric Actions run ID), `VERSION` (without the leading v), `CHECKSUMS`, `SIGNING_KEY_FILE` and `TAG_MESSAGE` (an unused output path) to prepare an annotated tag. Review the tag and release notes before pushing. **Pushing this tag publishes the stable release** once the workflow verifies its contents.

```sh
git diff --exit-code "$BUILD_COMMIT" HEAD
python3 scripts/release-tag.py prepare "$RUN_ID" "$CHECKSUMS" "$SIGNING_KEY_FILE" > "$TAG_MESSAGE"
git tag -a "v$VERSION" -F "$TAG_MESSAGE" HEAD
git tag -n20 "v$VERSION"
git push origin "refs/tags/v$VERSION"
```

The tag carries only the run ID and the ten detached signatures. The publish job verifies that the tag is on `main`, checks the source tree against the build, and verifies every download with the pinned public key. It uploads all twenty files to a draft, publishes it as latest and checks the GitHub asset digests. Confirm that the publish job succeeded before distributing the release.

If publication fails before creating a draft, check that the original artifacts are still available. Push a branch named `publish-v<version>` to retry publication with the existing annotated tag. The job checks out the tagged commit and uses the signatures and run ID recorded there. Keep the original tag intact. If a draft already exists, inspect and verify its assets before completing publication.

## Create a draft with GitHub environment signing

Instead of local signing, you can create a draft from a manual workflow run. Create an environment named `desktop-release` and restrict it to `main`. Configure a reviewer where available. Store the matching private key’s complete PEM text as the **environment secret** `JACAPLAN_UPDATE_SIGNING_KEY`. Only the signing step needs this secret.

1. Set the stable workspace version in `Cargo.toml` and update `Cargo.lock`. Add a matching `## v<version>` section to [the changelog](../CHANGELOG.md) for offline release notes. Run the checks and merge to `main`. Use a new version for each release.
2. [Build the selected commit from main](#build-a-commit-from-main) with **Sign the builds and create a draft GitHub release** checked. The signing scripts run from the dispatch revision of `main`. The selected commit must use the same update public key.
3. The signing job checks the key pair, checks the ten expected filenames and signs each file. It creates a draft tagged `v<version>` for the selected commit. Review its notes, confirm twenty assets and test the builds before publishing a stable release marked latest. The published assets will be public.
4. Direct users to [JacaPlan downloads](https://jacaplan.com/#download) and the [installation guide](../manual/src/updates.md). Check all ten download links against the published version.
5. Validate the next release using an older build that supports in-app installation. Choose **Install Update** in the Updates window and approve the administrator prompt for the macOS or Debian package. Verify that **Restart** opens the new version and reopens the saved project. On Windows the previous executable is kept alongside the installation with the suffix `.exe.jacaplan-previous`.

Publishing a signed draft creates a lightweight tag. Its push starts a read-only tag check and skips the publish job. Only annotated tags from the local signing process can start publication. A `publish-v<version>` retry also requires an annotated tag.

## Verify the payload

Each installer and portable build is named `jacaplan-<version>-<suffix>` using the [release filenames](../README.md#download). Its signature is the 64-byte Ed25519 signature in the adjacent `.sig` asset. The signed message is the exact filename, a line feed, the standard base64 SHA-256 digest of the file, and a final line feed. This binds the update to the intended version and platform. The app ignores draft and prerelease versions and never installs an equal or older version.

To verify a downloaded pair independently with OpenSSL 3, set `JACAPLAN_UPDATE_KEY` to the trusted base64 value from `packaging/desktop-release.pub` and run this in a disposable directory with the original asset names.

```sh
file=jacaplan-0.1.0-linux-x86_64
python3 -c 'import os, base64, pathlib; pathlib.Path("public.der").write_bytes(bytes.fromhex("302a300506032b6570032100")+base64.b64decode(os.environ["JACAPLAN_UPDATE_KEY"], validate=True))'
printf '%s\n%s\n' "$file" "$(openssl dgst -sha256 -binary "$file" | openssl base64 -A)" > message
openssl pkeyutl -verify -pubin -keyform DER -inkey public.der -rawin -in message -sigfile "$file.sig"
```
