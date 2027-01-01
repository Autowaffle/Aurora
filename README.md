# Water

Water is an unofficial Steam client for Linux and Windows, built with Rust and egui.
Browse your library, manage downloads, launch games, and chat with friends.

## Try it without signing in

Install [Rust](https://rustup.rs/). On Linux, install the [build dependencies](.github/workflows/build.yml) first.

```sh
git clone https://github.com/Autowaffle/Water.git
cd Water
cargo run --locked -p water -- --demo
```

Remove `--demo` to sign in. Add `--bigpicture` for the controller interface.

## Playing games

On Linux, keep Steam installed for Proton and the Steam host. To build Water with
the host, overlay, and web helpers, run the following from the project directory.

```sh
cargo build --release --locked -p water -p steamhost -p vk_overlay -p html_shim -p html_helper
./target/release/water
```

Some Proton games also need the Windows client DLLs. See the [packaging workflow](.github/workflows/release.yml) for how they are built and bundled.

[Themes](docs/THEMING.md) · [Plugins](docs/plugins.md) · [Русский](README.ru.md)

Water is a fork of [Aurora](https://github.com/mollie2999/Aurora), based on [SteamInRust](https://github.com/madonchik123/SteamInRust).
[MIT licensed](LICENSE). Unaffiliated with Valve.
