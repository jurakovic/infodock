<div align="center" markdown="1">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="icons/logo-dark.svg">
  <img src="icons/logo-light.svg" alt="Infodock" width="280">
</picture>

**A compact system-information and launcher bar for the Windows desktop**

[![Release](https://img.shields.io/github/v/release/jurakovic/infodock?include_prereleases)](https://github.com/jurakovic/infodock/releases)
[![Build](https://img.shields.io/github/actions/workflow/status/jurakovic/infodock/ci.yml?branch=master)](https://github.com/jurakovic/infodock/actions/workflows/ci.yml)
[![Windows 10 or 11 x64](https://img.shields.io/badge/Windows-10%20%7C%2011%20x64-0078D4)](#download)
[![License: MIT](https://img.shields.io/github/license/jurakovic/infodock)](LICENSE)

[<img src="https://img.shields.io/badge/Download-Windows-0078D4?style=for-the-badge" height="40" alt="Download for Windows">](https://github.com/jurakovic/infodock/releases)

</div>

Infodock is a thin bar at the top or bottom of your screen. It shows what your computer is doing with small live sensors, and opens your programs, folders and drives with a click.

<p align="center"><img src="docs/images/bar-first-run@1.5x.png" width="700" alt="The bar in the Modern theme with the sensors it starts with: a CPU graph, memory and network traffic on the left, the Infodock logo in the center, the date and the time on the right"></p>

## Highlights

- **Live sensors.** CPU, memory, page file, drives, battery, network traffic, Wi-Fi, uptime, date and time, as meters, graphs or text.
- **Launchers.** Programs, files, folders and web links, the Start Menu, the Recycle Bin, ejecting USB drives, and locking or shutting down the computer.
- **Arranged your way.** Drag sensors along the bar, drop files or links on it to add launchers, and choose each sensor's colors and font.
- **Two looks.** *Modern* follows Windows, light or dark; *Classic* is a compact bar drawn with a [skin](#skins).
- **Where you want it.** On any monitor, docked or floating, always on top or behind your windows.
- **Keyboard and screen readers.** Ctrl+Alt+Shift+I brings the bar to the front and gives it the keyboard, and Narrator reads its sensors.
- **Light.** A native app that takes less than 30 MB of memory in the background.

## Download

Get the latest version for Windows 10 or 11 (x64) from the [releases](https://github.com/jurakovic/infodock/releases):

- **Installer**, `Infodock_v<version>_win-x64-setup.exe`: installs for the current user, without admin rights. A newer one updates it in place.
- **Portable**, `Infodock_v<version>_win-x64.zip`: `infodock.exe`, which runs from any folder without installing.

Releases marked as pre-release are previews of the next version. `checksums.txt` in each release has the SHA-256 checksums.

> Infodock is not code-signed, so Windows SmartScreen may warn the first time you run it. Choose *More info*, then *Run anyway*.

## Getting started

On its first start, Infodock shows the bar at the bottom of the screen and a welcome page where you choose how it looks:

<p align="center"><img src="docs/images/settings-welcome-classic.png" width="500" alt="The welcome page: the Modern and Classic themes, the screen edge, Start with Windows, Import layout and four tips"></p>

After that, right-click the bar to add sensors or open *Settings…*, and right-click a sensor to change its *Properties…* or remove it. *Tools* › *Help* in the same menus explains the rest. If the bar is out of sight, press Ctrl+Alt+Shift+I or start Infodock again.

## Layouts

Rather than adding sensors one by one, start from a ready-made layout:

- [minimal](layouts/minimal.infodock.json): the date and the time, nothing else
- [system-monitor](layouts/system-monitor.infodock.json): CPU, memory, page file, network, drive, uptime and time
- [laptop](layouts/laptop.infodock.json): battery, Wi-Fi, CPU, memory, date and time, with buttons to eject USB drives and shut down
- [launcher](layouts/launcher.infodock.json): the Start Menu, shortcuts, a drive, the Recycle Bin, date and time, and the same two buttons
- [clock](layouts/clock.infodock.json): time and date in the center, CPU and memory on the left, network and the Recycle Bin on the right
- [showcase](layouts/showcase.infodock.json): every type of sensor but Folder Menu, for a wide screen

Open one, choose *Download raw file*, then pick the file with *Import layout…*, on the welcome page or under *Tools* in the bar's menu. Only the sensors change, not your settings.

*Tools* › *Import legacy XML layout…* is there for interoperability, so that you can bring your own layout with you: it reads layouts in an older XML format, a `<sensors>` element holding a `<sensor>` for each sensor, and lists what it could not bring along.

## Skins

The Classic theme draws the bar with a skin, which you choose in Settings › Appearance: a built-in one, an image of your own, or a skin pack, installed from a folder or a `.zip`. [docs/skins.md](docs/skins.md) says how to make one.

## Your files

| What | Where |
|---|---|
| Settings and layout | `%APPDATA%\app.infodock.desktop\config.json` |
| Skin packs | `%APPDATA%\app.infodock.desktop\skins` |
| Logs | `%LOCALAPPDATA%\app.infodock.desktop\logs` |

The installed and the portable app share them, and uninstalling leaves them in place. If something goes wrong, report it in the [issues](https://github.com/jurakovic/infodock/issues) and attach the latest log (Settings › About › *Open logs folder*).

## Documentation

- [INTERNALS.md](INTERNALS.md): building Infodock from source, how it works, the tests and releasing
- [docs/skins.md](docs/skins.md): making a skin pack

## License

Infodock is released under the MIT License, see [LICENSE](LICENSE), except `ui/dropdown.slint`, adapted from Slint and under the licenses its header names. [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) has the copyright and license of each work of others in the Windows build, and comes with the installer and the portable zip. The Settings window is built with [Slint](https://slint.dev), used under the Slint Royalty-free License 2.0:

<a href="https://slint.dev"><img src="https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png" alt="Made with Slint" height="40"></a>

Infodock is an independent project. It is not affiliated with or endorsed by the authors of any other software.
