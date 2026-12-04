# Release protocol

Detailed release steps referenced from [`AGENTS.md`](../AGENTS.md).

- **Who**: the agent on the owner's go.
- **Kind**: installer (`install.sh` — full, `--host-only`, `--app-only`), 4 host and 4 app archives for macOS and Linux, unsigned Windows setup (`headquarter-setup-x86_64.exe`), and the signed Android APK (`headquarter-android.apk`).
- **Trigger**: pushing a `v*` tag on `main` runs `release.yml` (`dist`). Its `custom-build-android` job (`build-android.yml`, environment `android-release`) builds and signs the APK, and `custom-build-windows-installer` (`build-windows-installer.yml`) builds the Windows setup. After changing either job, dry-run it from its branch first (the command is in the workflow header).
- **Versions**: `vMAJOR.MINOR.PATCH`, one version across every workspace crate and the APK (desktop and phone release together). A `-rc.N` pre-release goes first only when the release pipeline changed; an `-alpha.N` pre-release only on the owner's request (first: `v0.2.0-alpha.1`, 2026-11-02).
- **Notes**: a `## X.Y.Z (YYYY-MM-DD)` section at the top of `CHANGELOG.md`, user-facing, which `dist` uses as the GitHub release's notes.
- **Before**: a `chore/release-X.Y.Z` pull request bumps `version` and every `hq-*` path dependency in `crates/*/Cargo.toml`, updates `Cargo.lock` (`cargo update -w`), and updates `CHANGELOG.md`. `./scripts/check` passes on it, then the owner merges it.
- **Steps**: from `main` equal to `origin/main` at the merge commit, run `git tag vX.Y.Z <merge commit>`, `git push origin vX.Y.Z`, and watch `release.yml` until every job succeeds.
- **Staging and soak**: none.
- **Verify**:
  1. Every job in `release.yml` succeeded.
  2. `releases/latest` points to the new tag (skipped for pre-releases).
  3. All assets (4 host and 4 app archives, `install.sh`, `source.tar.gz`, `sha256.sum`, the APK, the Windows setup, and their `.sha256` sidecars) match their checksums, and no app archive contains `hq`.
  4. `apksigner verify --print-certs` shows `CN=Headquarter`, SHA-256 `7c64a1f2b6ba540fda5e93dc663b23dc6fb3e5bd19811b09dae1293e25ed5f64`, and the expected `versionName` and `versionCode`.
  5. The released `hq --version` prints the exact version.
- **After (owner, 2026-11-16)**: remove debug builds on the owner's phone and their host pairings, sandbox hosts and folders, verification downloads, and scratch files holding pairing codes or captures. Keep `research/evidence/`.
- **Rollback**: never move or reuse a published tag; fix forward with the next patch release. Marking a broken release as a pre-release (so the app's update check skips it) needs the owner.
