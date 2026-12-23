<p align="center">
  <img src="web/assets/mako-logo-512.png" alt="Mako Client" width="120">
</p>

<h1 align="center">Mako Client</h1>

<p align="center">
  A free, open-source PvP client for Minecraft: Java Edition 1.8.9, written in Rust from scratch.<br>
  <a href="https://makoclient.com">Website</a> ·
  <a href="https://github.com/makoclient/makoclient/releases">Download</a> ·
  <a href="https://discord.gg/nRaSdfs26F">Discord</a> ·
  <a href="LICENSE">GPL-3.0</a>
</p>

<p align="center">
  <img src="docs/images/readme/title.webp" alt="Mako Client title screen" width="720">
</p>

Mako is its own engine, not a mod for the Java game. It joins 1.8.9 servers (offline mode and Microsoft accounts), has a singleplayer world built into the client, and comes with its own launcher. Game assets are read at run time from your own Minecraft install; none are in this repository.

It is a beta. Expect bugs, and please [report them](https://github.com/makoclient/makoclient/issues).

## Showcase

| Mod menu (Right Shift) | Launcher |
| --- | --- |
| <img src="docs/images/readme/mods.webp" alt="The mod menu with its sidebar open" width="420"> | <img src="docs/images/readme/launcher.webp" alt="Mako Launcher Play page" width="420"> |
| **Themes** | **Settings and accent colours** |
| <img src="docs/images/readme/theme-sakura.webp" alt="The mod menu in the Sakura theme" width="420"> | <img src="docs/images/readme/settings.webp" alt="Theme, wallpaper and accent colour settings" width="420"> |

- **Plays like vanilla 1.8.9.** Movement and combat are checked tick for tick against more than 1,400 scenes recorded with the real 1.8.9 client (`crates/mako-difftest`), and a Grim anticheat suite runs on every change that touches movement or combat.
- **Fast.** No JVM: on our test laptop Mako reaches the main menu in about half a second and uses about half the memory of a Java client. Side-by-side launch recordings are on [the website](https://makoclient.com/#speed).
- **63 built-in mods**: keystrokes, CPS, FPS, armour and potion status, toggle sprint, freelook, zoom, a crosshair editor, themes and more. Every feature can be turned off by servers.
- **Fair.** No reach, aim assist, autoclicker, X-ray or ESP, and no ads or third-party trackers.
- **Mods from others** through [Peakstone](https://peakstone.app): Rust mods compiled to WebAssembly that run in a sandbox with declared permissions.

## Download

Windows 10 and 11: get the installer from [makoclient.com/download](https://makoclient.com/download) or [Releases](https://github.com/makoclient/makoclient/releases). The launcher updates itself.

Linux (x86_64, any distro): run this to install or update:

```
curl -fsSL https://makoclient.com/install.sh | sh
```

It downloads the newest AppImage from Releases, checks its SHA-256 and adds Mako Launcher to your app menu. Only download Mako from makoclient.com or this repository.

## What is in this repository

| Path | What |
| --- | --- |
| `crates/mako-client` | The game client |
| `crates/mako-launcher`, `launcher/` | The launcher (Tauri 2: Rust backend, HTML/JS front end) |
| `crates/mako-protocol`, `mako-physics`, `mako-world`, `mako-render`, ... | Protocol 47, vanilla physics, world, renderer and the other engine parts |
| `crates/mako-integrated-server` | The singleplayer world inside the client |
| `crates/mako-difftest` | Differential tests against the real 1.8.9 client |
| `tools/` | Oracle mods that record the real game, the Grim test harness, packaging scripts |
| `web/` | The website |
| `docs/` | Architecture, decisions and the vanilla checklist |

## Build from source

Rust stable (`rust-toolchain.toml`). On Linux you need `libxkbcommon`, `wayland`, ALSA, GTK 3, WebKitGTK 4.1 and OpenSSL development packages (Fedora: `libxkbcommon-devel wayland-devel alsa-lib-devel gtk3-devel webkit2gtk4.1-devel openssl-devel`).

To play, build both programs in release mode and start the launcher (it looks for `mako-client` next to itself, so build the client too):

```
cargo build --release -p mako-client -p mako-launcher
./target/release/mako-launcher
```

Sign in and press Play once: the launcher downloads the Minecraft 1.8.9 files from Mojang and starts the client with your account. A plain `cargo run` is a development build. It is much slower, and started without the launcher it has no account (online servers refuse it) and, until the launcher has run once, no Minecraft textures.

For development:

```
cargo build -p mako-client -p mako-launcher
cargo run -p mako-launcher                                 # the launcher
cargo run -p mako-client                                   # the client alone, offline, title screen
cargo run -p mako-client -- --connect localhost:25565 --name Steve
```

GNOME app menu entry: `python tools/install-launcher.py` (`--release` for optimized binaries). Tests: `cargo test --workspace`; the `mako-difftest` comparisons need a Java 17+ JDK on `PATH`. Launcher details: [launcher/README.md](launcher/README.md). Architecture: [docs/03-architecture.md](docs/03-architecture.md).

## Contributing

Bug reports, ideas and pull requests are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first. Using AI tools is fine, as long as you say so in the pull request, review what they wrote and run the checks yourself.

## Contributors

Everyone who helped is in the [contributors list](https://github.com/makoclient/makoclient/graphs/contributors). Mako is built by one developer with a lot of help from AI coding tools. Every movement and combat change is checked against the real 1.8.9 client with automated tests before it lands.

## License

[GPL-3.0](LICENSE). Third-party notices: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

Mako Client is not an official Minecraft product and is not approved by or associated with Mojang or Microsoft.
