# Contributing to Water

Thanks for helping! A few things keep the project easy to work on.

## Pull requests

- Start your PR title with a type and describe the change.
  - `feat: show player counts on game pages`
  - `fix: friends list no longer jumps when someone comes online`
  - `perf:`, `ui:`, `i18n:` (translations), `docs:`, `chore:`, `ci:`, `refactor:`, `test:`
  - Add `!` for breaking changes: `feat!: …`
- For an optional test build, open [Actions → Build](https://github.com/Autowaffle/Water/actions/workflows/build.yml),
  click **Run workflow**, and select the PR's branch.
- The workflow cross-compiles the [Proton libraries](docs/steam-compatibility.md#building-the-proton-libraries),
  builds and tests Water, and uploads a Linux tarball to the run's page.

## Releases (maintainers)

Releases are manual. Prepare the workspace version in `Cargo.toml`, refresh
`Cargo.lock` with `cargo check`, and add a matching `## [X.Y.Z]` section to
`CHANGELOG.md`. Merge those changes into `main`.

Open [Actions → Release](https://github.com/Autowaffle/Water/actions/workflows/release.yml),
select `main`, and click **Run workflow** with **Test build** unchecked.
If the version tag already exists, the workflow skips the build and publication.

Checking **Test build** or selecting another branch publishes a public
prerelease tagged `vX.Y.Z-test.N`. Use **Build** for a tarball without a release.

## Code

- Rust 2024, stable toolchain (see `rust-toolchain.toml`). `cargo run -p water -- --demo`
  runs the app with sample data, no sign-in needed.
- Every user-visible string goes through `t!("…")`, with a Russian line in
  `crates/i18n/locales/ru.toml`. `cargo test -p i18n` lists missing ones.
- Never add anything that touches games' anti-cheat. Games with VAC, EAC or
  BattlEye always run through the official Steam client.
- Payments stay on Steam's website.

## Translations

Copy `crates/i18n/locales/ru.toml`, translate the right-hand side, and add a
`Lang` variant in `crates/i18n/src/lib.rs`.
