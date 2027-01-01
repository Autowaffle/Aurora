# Water

Water — неофициальный клиент Steam для Linux на Rust и egui.
В нём можно просматривать библиотеку, управлять загрузками, запускать игры и общаться с друзьями.

## Запуск без входа в аккаунт

Установите [Rust](https://rustup.rs/). Также понадобятся [зависимости для сборки](.github/workflows/build.yml).

```sh
git clone https://github.com/Autowaffle/Water.git
cd Water
cargo run --locked -p water -- --demo
```

Чтобы войти в аккаунт, уберите `--demo`. Для управления с геймпада добавьте `--bigpicture`.

## Запуск игр

В Linux оставьте Steam установленным для работы Proton и Steam Host.
Чтобы собрать клиент с оверлеем и вспомогательными программами, выполните в каталоге проекта следующие команды.

```sh
cargo build --release --locked
./target/release/water
```

Игры для Windows запускаются через Proton. В архив для Linux входят обе игровые библиотеки. Их также можно [собрать из исходников](docs/steam-compatibility.md#building-the-proton-libraries).

[Темы](docs/THEMING.md) · [Плагины](docs/plugins.md) · [English](README.md)

Water — форк [Aurora](https://github.com/mollie2999/Aurora) на основе [SteamInRust](https://github.com/madonchik123/SteamInRust).
[Лицензия MIT](LICENSE). Проект не связан с Valve.
