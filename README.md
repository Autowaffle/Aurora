# Water
I'm certainly using AI.

Water is a fork of [Aurora](https://github.com/mollie2999/Aurora), based on [SteamInRust](https://github.com/madonchik123/SteamInRust).

Water is an unofficial Steam client for Linux, built with Rust and egui.
Browse your library, manage downloads, launch games, and chat with friends.

My main goal here is to test out features that I can push to Aurora.
Mostly starting with Steam Input parity.

## Portable Linux build

Extract the archive and run `./water`. Water sends its taskbar icon directly
to Wayland desktops that support it. Run `./water --install-desktop` to add
Water to your app menu or supply the icon on older desktops. Run that command
again if you move the folder.

Water keeps its own settings and sign-in so you can run it alongside Aurora.

## Try it without signing in

Install [Rust](https://rustup.rs/) and the [Linux build dependencies](.github/workflows/build.yml).

```sh
git clone https://github.com/Autowaffle/Water.git
cd Water
cargo run --locked -p water -- --demo
```

Remove `--demo` to sign in. Add `--bigpicture` for the controller interface.

## Playing games

Keep Steam installed for Proton and the Steam host. To build Water with
the host, overlay, and web helpers, run the following from the project directory.

```sh
cargo build --release --locked
./target/release/water
```

Water can run Windows games through Proton. The Linux tarball includes both game libraries. For source builds, see [Proton setup](docs/steam-compatibility.md#building-the-proton-libraries).

[Themes](docs/THEMING.md) · [Plugins](docs/plugins.md) · [Русский](README.ru.md)

[MIT licensed](LICENSE). Unaffiliated with Valve.
