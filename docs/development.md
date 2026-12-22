# Development

You need Rust 1.90+ and Node.js 24. On Linux, also install the native libraries listed in `.github/workflows/ci.yml`.

## Build from source

From the repository root, install the frontend dependencies, the pinned Moli browser and the pinned RTK shell compressor.

```sh
node scripts/prepare-moli.mjs
node scripts/prepare-rtk.mjs
npm ci
```

```sh
npx tauri build --config src-tauri/desktop/tauri.conf.json
```

## Local builds and performance

Run Cargo from the repository root or its subdirectories so it reads `.cargo/config.toml`. The desktop keeps its own lockfile and shares `src-tauri/target` with the daemon. Cargo only reuses artifacts with compatible features, versions, targets and profiles. Run builds sequentially when they use the same directory.

- Use `cargo check --manifest-path src-tauri/Cargo.toml -p lumen-core` for the turn coordinator. Use a package such as `-p lumen-orchestra` for an isolated scheduler change.
- Debug builds of the main application crates keep line tables. Use `cargo build --manifest-path src-tauri/Cargo.toml --config 'profile.dev.package.lumen-core.debug=2'` for full core symbols.
- Use `npm run build:daemon:local` for an optimized daemon with ThinLTO and 16 codegen units. The same `local-release` profile is available in the desktop manifest. Installer builds retain full LTO, one codegen unit and stripping.
- After fetching dependencies, run `npm run perf` twice on an idle machine. The first build uses the current cache. To compare incremental builds, make the same edit before each run and check which crates Cargo rebuilt in `src-tauri/target/cargo-timings/`. An unchanged build measures Cargo overhead. The script never cleans the target directory.
- The offline probe reports median microseconds over three passes after warmup. It reads 5,000 synthetic messages with 100 pending events, constructs a prompt and runs ten comparisons with 2,000 observations. It uses a temporary fixture without provider calls. On Windows run `npx playwright test tests/ui/performance.spec.ts` separately to measure the real daemon and Edge.

Run `npm run perf -- --startup` to include three launches against a temporary data directory. The harness polls readiness every 100 ms. The two debug profiles optimize the SHA-256 library used to verify the service executable on startup.

## Checks

Run the setup above before the checks.

```sh
cargo build --manifest-path src-tauri/Cargo.toml -p lumen-daemon --locked
node tests/daemon-smoke.mjs          # isolated data dir, offline CLI fixtures, real IPC
cargo test --manifest-path src-tauri/Cargo.toml --workspace --locked
cargo clippy --manifest-path src-tauri/Cargo.toml --workspace --all-targets --locked -- -D warnings
cargo fmt --manifest-path src-tauri/Cargo.toml --all --check
node tests/docs-check.mjs            # local links, anchors, crate versions, current release notes
```

The desktop client (React, in `src/`) and its shell (Tauri, in `src-tauri/desktop/`):

```sh
npm run typecheck && npm test        # Vitest
npx playwright test                  # the client against the real debug daemon and offline fixtures
cargo clippy --manifest-path src-tauri/desktop/Cargo.toml --all-targets --locked -- -D warnings
npx tauri build --debug --no-bundle --features webdriver --config src-tauri/desktop/tauri.conf.json
npm run test:app                     # the real app over WebDriver; opens a window for about a minute (Windows)
npx tauri dev --config src-tauri/desktop/tauri.conf.json   # the app with hot reload
node tests/package-lifecycle.mjs release   # installed-package lifecycle on packages built by release-builds.yml
```

CI runs the service checks on Windows, macOS and Linux, and the desktop checks on Windows. The release-builds workflow runs on [Avrea](https://docs.avrea.com/runners/) runners for tags and manual runs, and on GitHub-hosted runners for pull requests. It packages the Windows x64, macOS Apple silicon (no Intel build) and Linux x64 installers and runs `tests/package-lifecycle.mjs` against the real artifacts on each OS. The per-area evidence and gaps are tracked in [Certification](certification.md); screen reader acceptance is in the [accessibility checklist](accessibility.md). Use `npx tauri dev` for local hot reload.

## Manual harnesses

The scripts in `tests/manual/` are opt-in and never run in CI. Their output goes to `test-results/`.

| Script | Purpose |
| --- | --- |
| `protocol-probe.mjs` | Metadata from installed CLIs only: no prompt, login or inference |
| `live-routine-recognition.mjs` | Real Claude inference. Run only with an authorized budget |
| `bench/run.mjs` | Opt-in efficiency benchmark: hidden tasks, native vs Lumen, resumable campaign state; reads copies only |
| `transcript-5k.mjs` | Opens the app on 5,000 messages for screen reader checks |

Use synthetic data. Any test that contacts a real provider must be deliberate and budgeted.

## Releases

1. Bump the version in `package.json`, `package-lock.json`, the `Cargo.toml` files for desktop, daemon, core, commands and IPC, `src-tauri/desktop/tauri.conf.json` and the lockfiles. Prereleases such as `1.0.0-beta.1` are supported: the tag is `v1.0.0-beta.1` and the manifest script accepts the prerelease suffix. `release-builds.yml` publishes every release as the repository **Latest** non-prerelease with beta stated in the title and notes, so GitHub's `/releases/latest` and `latest.json` follow the current 1.0 line (on 17 Dec 2026 beta.1 was switched to latest after publishing it as a prerelease left 0.27 in front).
2. Write `docs/release-notes/<version>.md` and delete the previous one; GitHub Releases keeps the history.
3. Run `node tests/docs-check.mjs`. It fails if the crate versions disagree or the release notes are missing.
   Then merge the pull request. When CI passes on `main`, the [Auto release](../.github/workflows/auto-release.yml) workflow tags `v<version>` and starts the release builds. It does nothing when the tag already exists and fails when the release notes are missing.
4. Signed updates: the workflow signs the Windows setup and the macOS app archive when the repository secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` are set (never on pull requests). The public key is in `tauri.conf.json`. On a `v*` tag the workflow builds every package, runs the installed-package lifecycle job on Windows, macOS and Linux, writes `latest.json` and `SHA256SUMS.txt`, and creates or updates the GitHub Release with the changelog and all assets; the release waits for the lifecycle job. Store variables `LUMEN_POLAR_ORGANIZATION_ID`, `LUMEN_POLAR_BENEFIT_ID` and `LUMEN_POLAR_PURCHASE_URL` are read from repository `vars.*` at build time (empty in the beta, leaving Pro visible but not on sale). A local sandbox test build may also set `LUMEN_POLAR_API_BASE=https://sandbox-api.polar.sh` at compile time (only the official `api.polar.sh` and `sandbox-api.polar.sh` hosts are accepted; release builds leave it unset). Installed copies read `releases/latest/download/latest.json`, so releases are published as latest (non-prerelease) while beta remains in the title and notes. Keep the private key outside the repository and backed up: without it, installed copies cannot receive updates.
5. Run the [source build](#build-from-source). It bundles the release daemon and Moli. On Windows, find the installer in `src-tauri/target/release/bundle/nsis/`. The [release workflow](../.github/workflows/release-builds.yml) defines the packages for each platform and the lifecycle job that installs, reopens and reinstalls them.

Polar sandbox checks (17 Dec 2026): build a local debug daemon with `LUMEN_POLAR_API_BASE=https://sandbox-api.polar.sh` and sandbox values for the three store variables (never commit them; use isolated temporary data directories, which also select the debug `.test` keychain service). When operating refunds: one-time orders need **Revoke Benefits** (off by default in the Polar API and CLI), while subscription refunds do not revoke benefits, so cancel or revoke the subscription to end access. Evidence is in [Certification](certification.md#lumen-pro-sandbox-acceptance-17-dec-2026).
