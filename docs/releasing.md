# Releasing bluekvm

A new stable tag such as `v0.5.1` starts the [Release workflow](https://github.com/fryn3/bluekvm/actions/workflows/release.yml). The tag must match the workspace version, point to a commit on `main` and be newer than the latest published release.

## Publish a version

From an up-to-date checkout of `main`, choose the next version. For example, to release 0.5.1 from 0.5.0, use Python 3.11 or later.

```sh
python .github/scripts/version.py --set 0.5.1
git diff
git add Cargo.toml Cargo.lock README.md android/README.md docs/setup.md
git add android/app/src/main/assets/NOTICES.txt bluekvm/packaging/NOTICES.txt
git commit -m "Prepare bluekvm 0.5.1"
git push origin main
git tag v0.5.1
git push origin refs/tags/v0.5.1
```

The helper updates the workspace version, the bluekvm lockfile entry, the download links and the bundled notices. Android reads the same version from `Cargo.toml`. Review the changes listed in `.github/release-notes.md.in` before tagging. If using a pull request, tag the resulting commit on `main` after it merges.

Push the tag once. GitHub builds and tests all three platforms, signs the APK, verifies the certificate and checks each upload against its SHA-256 digest. Only then does it publish the draft as the latest release. Each release includes the following files.

- A per-user Windows x64 installer
- An Ubuntu 24.04 amd64 Debian package
- A signed Android APK for ARM64 and x86-64
- The corresponding Android native sources and a SHA-256 checksum file

For a rehearsal, select **Actions → Release → Run workflow** on `main`. This checks signing with the real certificate. It leaves the tag list and the published files unchanged. Only the unsigned APK and ordinary build artifacts are uploaded during a rehearsal.

If a check fails, inspect the failed job before retrying. A failed upload can leave a draft. Check the tag, commit and attached files before removing an incomplete draft and rerunning the failed job. Never replace a published version.

## Signing on a new repository

The [release workflow](../.github/workflows/release.yml) is restricted to this repository. For a separate distribution, change the repository guard, release links and expected certificate fingerprint. Set up an environment named `android-release` with selected deployment refs for the branch `main` and tags matching `v*.*.*`. Limit write access to trusted maintainers.

The environment uses two secrets.

| Secret | Value |
| --- | --- |
| `ANDROID_KEYSTORE_BASE64` | Single-line Base64 of a PKCS#12 file with one Android signing key |
| `ANDROID_KEYSTORE_PASSWORD` | Password for that keystore and its key |

Only the signing step receives these values. The build jobs run without signing credentials. The publishing job receives a separate short-lived GitHub token with permission to write releases. Keep an encrypted backup of the original key offline so future updates can use the same certificate.
