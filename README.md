<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="icons/logo-dark.svg">
    <img src="icons/logo-light.svg" alt="Infodock" width="280">
  </picture>
</p>

A compact system-information and launcher bar for the Windows desktop: a thin bar docked to the top or bottom of the screen with small live sensors (CPU, memory, network, date, time, battery…) and launchers.

<p align="center"><img src="docs/images/bar-first-run@1.5x.png" width="700" alt="The bar in the Modern theme with the sensors it starts with: a CPU graph, memory and network traffic on the left, the Infodock logo in the centre, the date and the time on the right"></p>

Status: early development.

[Download and install](#download-and-install) · [First run](#first-run) · [Using the bar](#using-the-bar) · [Sensors](#sensors) · [Ready-made layouts](#ready-made-layouts) · [Legacy layouts](#legacy-layouts) · [Skins](#skins) · [Where Infodock keeps its files](#where-infodock-keeps-its-files) · [Troubleshooting](#troubleshooting) · [Accessibility](#accessibility) · [Development](#development)

## Download and install

Infodock runs on Windows 10 and 11 (x64). Download it from the [releases](https://github.com/jurakovic/infodock/releases):

- `Infodock_v<version>_win-x64-setup.exe`: a per-user installer that does not need admin rights;
- `Infodock_v<version>_win-x64.zip`: `infodock.exe`, which runs as is, without installing.

Releases marked as pre-release are previews of the next version. `checksums.txt` in each release has the SHA-256 checksums of both files. Neither is code-signed yet, so SmartScreen may warn: *More info*, then *Run anyway*, starts it.

- **The installer** puts Infodock in `%LOCALAPPDATA%\Infodock` for the current user and adds it to the Start Menu, and to the desktop if you tick that on its last page. A newer installer updates it in place; it closes a running Infodock first, asking before it does. For deployments, `/S` installs silently, `/R` starts Infodock once installed and `/AUTOSTART` makes it start at sign-in.
- **The portable `infodock.exe`** runs from any folder. It keeps its settings in the same per-user folders as the installed app (see [Where Infodock keeps its files](#where-infodock-keeps-its-files)), so the two share them.
- **Uninstalling** (Windows Settings › Apps › Installed apps, or `uninstall.exe` in the install folder) removes the app, its shortcuts and its sign-in entry, and leaves your settings, skins and logs.

Every push to `master` that changes the app also builds the installer and the portable exe: open the latest successful [CI run](https://github.com/jurakovic/infodock/actions/workflows/ci.yml) and download `Infodock_v<version>_win-x64-setup.exe` or `Infodock_v<version>_win-x64` (the zipped `infodock.exe`) under *Artifacts*. Their version is the next release with the run number, e.g. `1.0.0-build.150`.

## First run

On its first start, Infodock shows a bar at the bottom of the screen, CPU Graph, Memory Meter and Network Graph on the left, the Infodock logo in the centre, Date and Time on the right, and opens Settings on its welcome page:

<p align="center"><img src="docs/images/settings-welcome-classic.png" width="600" alt="The welcome page: the Modern and Classic themes, the screen edge, Start with Windows, Import layout and four tips"></p>

- **Theme**: *Classic*, the default, is a compact bar drawn with a skin (see [Skins](#skins)); *Modern* follows Windows' look, light or dark, with Acrylic behind the bar.
- **Screen edge**: top or bottom.
- **Start with Windows**: on unless you turn it off.
- **Import layout…**: starts from a layout you have, an Infodock layout (`.infodock.json`, such as one of the [ready-made layouts](#ready-made-layouts)) or a [legacy XML layout](#legacy-layouts).

*Get started* closes Settings. Everything on the page can be changed later in Settings; the page shows only on the first run.

## Using the bar

The bar holds sensors in three zones: left, centre and right.

- **Point** at a sensor for a hint with its details, such as Date's month calendar. Hints show after a short delay (Settings › Popups), and *Popups* in the bar's menu turns them off.
- **Click** a sensor to open what it shows: the CPU and memory sensors open Task Manager, Date and Time the date and time settings, Network Graph the network connections, a Disk its drive, a Shortcut its program, file or address. Settings › Applications can choose another task manager and a calendar app for Date. A hint's last line says what a click does. Folder Menu, Start Menu and Eject USB open a list.
- **Drag** a sensor along the bar to move it: a line shows where it will go, and Esc cancels. *Lock* keeps the sensors where they are.
- **Drop** files, folders, drives or web links from Explorer or a browser onto the bar to add launchers: a drive becomes a Disk, a folder a Folder Menu, a file or a link a Shortcut. Where you drop them decides where they go. Dropped onto a Folder Menu, items go into its folder; files and folders dropped onto the Recycle Bin go to the Recycle Bin.
- **Right-click** for the [menus](#menus).

<p align="center"><img src="docs/images/hint-calendar@1.5x.png" width="255" alt="Date's hint: a month calendar with today marked, the week and the day of the year">&nbsp;&nbsp;&nbsp;&nbsp;<img src="docs/images/popup-folder@1.5x.png" width="260" alt="A Folder Menu's list of the folders in C:\Windows"></p>

A floating bar (Settings › Bar › Position) moves when you drag its background and resizes by its ends, while it is unlocked.

### Menus

**The bar's menu**, a right-click between sensors:

| Item | What it does |
|---|---|
| *New sensor* | Lists the sensor types by category; the chosen one is added where you right-clicked, and its *Properties…* open. With Settings › General › *“New sensor” in the bar’s menu* set to *Opens the sensor picker*, it is *New sensor…*, which opens the picker in Settings instead. |
| *Tools* › *Layout manager…* | Lists every sensor by zone, with buttons to move, change and remove them (Settings › Sensors). |
| *Tools* › *Import layout…* | Reads an Infodock layout file (`.infodock.json`) and asks whether to replace the bar's sensors with its own or to add its sensors to them. A file gives only sensors, never settings. |
| *Tools* › *Export layout…* | Saves the layout to a `.infodock.json` file, or the settings and the layout with the file type *Infodock settings and layout*. |
| *Tools* › *Import legacy XML layout…* | Reads a layout of the older XML format (see [Legacy layouts](#legacy-layouts)). |
| *Tools* › *Help* | Settings › Help: getting started, the keyboard, dropping onto the bar, the Folder Menu. |
| *Settings…* | Opens Settings. |
| *Lock* | Keeps the sensors in place. Settings › General › *Clicks while locked* can make a locked bar's sensors react only to a click with Alt held, so the bar is a display. |
| *Popups* | Turns the hints on or off. |
| *Quit Infodock* | |

**A sensor's menu**, a right-click on it: *New sensor* (the new sensor goes after this one), *Properties…* (its settings, shown on the bar as you change them and kept with *Save*), *Remove sensor*, the sensor's own items (*Eject* on a Disk of a USB drive or a disc, *Open Recycle Bin* and *Empty Recycle Bin*, *Open folder* on a Folder Menu or a Start Menu, *Open (all users) folder* on a Start Menu), then *Tools*, *Settings…*, *Lock* and *Popups* as in the bar's menu.

**The tray icon**: a click shows or hides the bar; its menu has *Show bar* or *Hide bar*, *Lock*, *Popups*, *Settings…* and *Quit Infodock*. Settings › General can hide the icon.

### Keyboard

- **The hotkey**, Ctrl+Alt+Shift+I unless you change it in Settings › General, brings the bar to the front from any app and gives it the keyboard; with *Hotkey action* set to *Show or hide the bar*, it shows and hides the bar instead.
- **Tab** and Shift+Tab, or the arrow keys, move a ring from sensor to sensor across the zones; Home and End go to the first and the last.
- **Enter** or Space clicks the sensor in the ring; a list it opens takes the keyboard.
- **Shift+F10** or the Menu key opens the ringed sensor's menu, or the bar's menu while no sensor is ringed.
- **Esc**, or a click elsewhere, gives the keyboard back to the window you were in.
- **In a list** (Folder Menu, Start Menu): the arrow keys move, Enter opens, → goes into a folder, ← or Backspace comes back, typing a name jumps to it, and Esc closes the list. Alt+click shows an item in Explorer instead of opening it.

Settings works entirely from the keyboard, and its Layout manager moves sensors without the mouse.

### Settings

Settings opens from the menus and the tray, and when you start Infodock while it runs. Its pages:

- **General**: the hotkey, starting with Windows, the tray icon, *Lock* and clicks while locked, the hints, the space between sensors, the bar menu's *New sensor*.
- **Bar**: the screen edge and the monitor, docked or floating, reserving screen space as the taskbar does, stacking (always on top, like other windows, or always behind them), full-screen apps, Show desktop, the height, the shadow, animations.
- **Appearance**: the theme, light or dark, the background colour, opacity and material (Acrylic, or Mica on Windows 11), the Classic theme's skin and skin packs.
- **Sensors**: the sensors' default text colour and font, how inactive sensors look, and the Layout manager.
- **Popups**: the hints' and lists' colours, text size, shadow and delays.
- **Applications**: what a click on Date and on the CPU and memory sensors opens.
- **Help**, and **About**: the version, the licences and *Open logs folder*.

Each page but Help and About has *Restore defaults…*, which puts its settings back as they were at first.

## Sensors

Add a sensor with *New sensor* in the bar's or a sensor's menu, or *Add…* in the Layout manager, which offer only the types this PC can show (no Battery without a battery, for example), or by dropping files and links on the bar. A sensor's *Properties…* set what it shows and how: its drive or connection, its interval, colours, fonts, title.

| Category | Sensor | What it does |
|---|---|---|
| General | Text | A line of text of your choice. |
| | Image | A picture, or the Infodock logo. |
| | Spacer | Empty space between sensors, with an optional divider line. |
| Info | Date | Today's date, with a month calendar when you point at it. |
| | Time | The current time, with seconds and a chime if you like. |
| | Uptime | How long the computer has been running, and its longest run. |
| System | CPU Meter, CPU Graph | How busy the processors are, as a meter or as a graph over time. |
| | CPU Graph (dual) | Two processors, or total and user time, as graphs above and below each other. |
| | Memory Meter, Memory Graph | How much of the memory (RAM) is in use, as a meter or as a graph. |
| | Swap Meter, Swap Graph | How much of the page file is in use, as a meter or as a graph. |
| | Disk Meter | How full a drive is, as a meter. |
| | Battery | The battery's charge and time left, and an alert when it has charged enough. |
| | Recycle Bin | What the Recycle Bin holds; opens and empties it. |
| Network | Network Graph | What a network connection receives and sends, as graphs above and below each other. |
| | Wi-Fi Signal | The Wi-Fi network and its signal strength. |
| Launchers | Shortcut | Opens a program, document, folder or web address. |
| | Disk | Opens a drive, and ejects a USB drive or a disc. |
| | Folder Menu | Opens the files and folders of a folder from a list. |
| | Start Menu | Opens the programs of the Start Menu from a list. |
| | Eject USB | Lists the USB drives and discs that can be ejected, and ejects them. |
| | Power | Locks, signs out, sleeps, shuts down or restarts the computer. |

A sensor with nothing to show, such as a drive that is not there or Wi-Fi that is not connected, is drawn faded. One whose data cannot be read is drawn faded as a whole, and its hint says *Could not read the data* with the reason, until a reading succeeds. A sensor of a type this PC cannot show, or that this version of Infodock does not know (from a newer version's layout), is drawn as a dimmed, outlined label whose hint says why; it stays in the layout.

## Ready-made layouts

[`layouts/`](layouts) holds layouts to start a bar from, rather than adding its sensors one by one. To use one:

1. Open its file below and download it (*Download raw file*), keeping its name, `<name>.infodock.json`.
2. Choose *Tools* › *Import layout…* in the bar's menu, or *Import layout…* on the welcome page, and choose the file.
3. *Replace the layout* swaps the bar's sensors for the layout's; *Add to the layout* adds them at the end of their zones.

A layout holds sensors only, so your theme, skin, edge and height stay as they are. What depends on the PC is filled in from yours: a Disk Meter shows your first fixed drive and a Disk your first drive, Time follows your 12- or 24-hour clock, and Network Graph follows the connection in use. Change any of them in the sensor's *Properties…*. The Shortcuts to Task Manager and Command Prompt point into `C:\Windows\System32`, so on a PC with Windows elsewhere they are drawn faded.

The pictures show each layout in the Modern theme on a bar 1000 px wide, with made-up readings.

**[minimal](layouts/minimal.infodock.json)**: Date and Time on the right, and nothing else.

<img src="docs/images/bar-layout-minimal@1.5x.png" width="1000" alt="The minimal layout: the date and the time at the right end of an empty bar">

**[system-monitor](layouts/system-monitor.infodock.json)**: CPU Graph (dual), Memory Graph and Swap Meter on the left, Network Graph in the centre, Disk Meter, Uptime and Time on the right.

<img src="docs/images/bar-layout-system-monitor@1.5x.png" width="1000" alt="The system-monitor layout: processor and memory graphs and the page file on the left, network traffic in the centre, the drive, the uptime and the time on the right">

**[laptop](layouts/laptop.infodock.json)**: Battery, Wi-Fi Signal, CPU Meter and Memory Meter on the left, Date and Time in the centre, Eject USB and Power (shut down) on the right.

<img src="docs/images/bar-layout-laptop@1.5x.png" width="1000" alt="The laptop layout: the battery, Wi-Fi, CPU and memory on the left, the date and the time in the centre, Eject USB and Power on the right">

**[launcher](layouts/launcher.infodock.json)**: Start Menu, Shortcuts to Task Manager, Command Prompt and Windows Settings, Disk and Recycle Bin on the left; Date, Time, Eject USB and Power (shut down) on the right.

<img src="docs/images/bar-layout-launcher@1.5x.png" width="1000" alt="The launcher layout: the Start Menu, three shortcuts, the drive and the Recycle Bin on the left, the date, the time, Eject USB and Power on the right">

**[clock](layouts/clock.infodock.json)**: Time and Date in the centre, CPU Meter and Memory Meter on the left, Network Graph and Recycle Bin on the right.

<img src="docs/images/bar-layout-clock@1.5x.png" width="1000" alt="The clock layout: CPU and memory on the left, the time and the date in the centre, network traffic and the Recycle Bin on the right">

**[showcase](layouts/showcase.infodock.json)**: one sensor of every type but Folder Menu, whose folder would be yours, on a bar 1800 px wide.

<img src="docs/images/bar-layout-showcase@1.5x.png" width="1800" alt="The showcase layout: a sensor of every type">

## Legacy layouts

Infodock imports layouts saved in an older XML format: a `<sensors>` element holding `<sensor side="left" type="DockCPUGraph">` entries with their `<property>` values. Choose *Tools* › *Import legacy XML layout…*, or *Import layout…* on the welcome page, then replace the bar's sensors or add to them as with any layout.

- Each sensor becomes its Infodock counterpart with its properties; the report after the import lists what was not imported and the values that were replaced by defaults.
- Feed, mail, hardware monitor and radio sensors (`DockRSSSensor`, `DockStandardMail`, `DockGMail`, `DockGMailForDomains`, `DockYMail`, `DockSpeedFan`, `DockRadio`) have no counterpart yet: they are kept in the config, without passwords, for a later version, and the report lists them as not supported yet.
- The file may be UTF-8, UTF-16, or in the code page its XML declaration names or else the system's; a `<sensors>` element inside other text is found. Paths are not checked: a sensor whose file is missing is drawn faded.

## Skins

The Classic theme draws the bar's background with a skin, chosen in Settings › Appearance:

- **Built-in**: Flat, Gloss, Brushed metal, Carbon and Glass (the default), drawn in the background colour.
- **Custom image**: a PNG or JPEG of at most 512 × 512 px and 1 MB, repeated across the bar.
- **Skin packs**: tiles drawn for Infodock, installed with *Install from folder…* or *Install from .zip…*. *Remove* moves a pack to the Recycle Bin. A pack that cannot be used is listed with the reason.

Packs and the custom image keep their own colours until you choose a background colour, which tints them. The background opacity applies to the skin, not to the sensors. [docs/skins.md](docs/skins.md) says how to make a skin pack.

## Where Infodock keeps its files

| What | Where |
|---|---|
| Settings and layout | `%APPDATA%\app.infodock.desktop\config.json` |
| Skin packs | `%APPDATA%\app.infodock.desktop\skins\`, a folder per pack |
| Logs | `%LOCALAPPDATA%\app.infodock.desktop\logs\`, a file a day (`infodock.YYYY-MM-DD.log`), kept 7 days |
| The installed app | `%LOCALAPPDATA%\Infodock` |

The installed and the portable app use the same folders, and uninstalling leaves them.

- `config.json.bak` beside `config.json` is the last good copy. When `config.json` cannot be read, Infodock moves it aside as `config.broken-<time>.json`, starts from the copy, or from its defaults, and a notification says so.
- Infodock writes `config.json` whenever a setting changes, so quit it before you edit or replace the file.
- To start afresh, quit Infodock and delete `config.json` and `config.json.bak`: the next start is a first run.
- To take your bar to another PC, *Export layout…* and import the file there. An import takes only the sensors, also from a file saved with *Infodock settings and layout*, so copy `config.json` to take the settings along.

## Troubleshooting

- **SmartScreen says Windows protected your PC**: Infodock is not code-signed yet. *More info*, then *Run anyway*, starts it; `checksums.txt` in the release checks the download.
- **The bar is gone**: a click on the tray icon shows it. With the tray icon hidden too, press the hotkey, or start Infodock again, which shows the bar and opens Settings.
- **Other windows cover the bar**: by default it stays behind other windows and comes forward over the desktop (Show desktop, Win+D); the hotkey brings it forward until you click elsewhere. Settings › Bar › *Stacking* can keep it *Always on top*, and *Reserve screen space* makes maximised windows stop at it, as they do at the taskbar.
- **The bar steps back in games and videos**: a bar that is always on top does so for a full-screen app on its monitor, unless *Step back for full-screen apps* (Settings › Bar) is off.
- **The hotkey does nothing**: another app may have taken it. Settings › General says so beside the hotkey; record another combination there.
- **A sensor is a dimmed, outlined label**: its type is one this PC cannot show (a Battery without a battery, Wi-Fi Signal without a wireless adapter) or one this version does not know; its hint says which. A Wi-Fi adapter plugged in after Infodock started is found at its next start.
- **Wi-Fi Signal shows "Wi-Fi" instead of the network's name**: Windows 11 24H2 and later give the name only to apps with location access. The hint says so, and a click opens the location settings, where location services and *Let desktop apps access your location* allow it.
- **A drive will not eject**: the notification names the program that has it open, when Windows says which; close it and eject again.
- **A notification says your settings could not be read**: the unreadable file is kept beside `config.json` (see [Where Infodock keeps its files](#where-infodock-keeps-its-files)).
- **The bar draws Gloss instead of the skin pack you chose**: the pack is missing or cannot be used; Settings › Appearance says why.
- **Something else**: the log records the start-up, the problems Infodock does not show and why it quit. Settings › About › *Open logs folder* opens it; attach the log when you report a problem in the [issues](https://github.com/jurakovic/infodock/issues). For more detail, quit Infodock and start it with `RUST_LOG` set to `debug`, e.g. in PowerShell: `$env:RUST_LOG = 'debug'; & "$env:LOCALAPPDATA\Infodock\infodock.exe"`.

## Accessibility

- **Keyboard**: the bar works from the keyboard (see [Keyboard](#keyboard)), and Settings › General can draw a ring around the whole bar while it has the keyboard. Settings works entirely from the keyboard.
- **Screen readers**: the bar is a UI Automation provider, so Narrator and other screen readers read each sensor's name and value, click it and open its popup; Settings exposes every control with a name.
- **Not followed**: Windows' high-contrast themes and the separate *Text size* setting apply neither to the bar nor to Settings (Slint 1.18, which draws Settings, follows neither); light and dark mode and the display scale are followed.

## Development

Requirements: Rust (stable). On Linux, `libfontconfig-dev` for the UI toolkit. The bar only appears on Windows; on other systems the app opens Settings only.

```sh
cargo run    # run the app
cargo test   # tests
cargo lint   # clippy
```

Local builds are version `0.0.0`; CI builds and releases carry theirs. [INTERNALS.md](INTERNALS.md) describes how the code is built.

### Screenshots

The pictures in this README and in `docs/` are CI's: `docs/images/` holds files of the `Infodock_v<version>_screenshots` artifact under their own names. Once a change to what they show has been built on `master`, `docs/screenshots.sh` replaces them with those of the latest successful CI run, or of the run whose id it is given; it needs the GitHub CLI, `gh`, signed in. To show another one, copy it from the artifact into `docs/images/` first.

### Release

Releases are made with the [Publish](.github/workflows/publish.yml) workflow (*Actions* → *Publish* → *Run workflow*), which runs the steps of `publish.sh`:

1. **Build**: runs the tests and builds `infodock.exe` and the installer with the version
2. **Package**: writes the installer, `infodock.exe` zipped and `checksums.txt` to `release/`
3. **Release**: tags the built commit `v<version>` and creates the GitHub release

The version is computed from the latest tag: `master` gives the next release (`1.0.0` first, then `1.0.1`), other branches the next preview (`1.0.1-preview.1`). *Bump Type* chooses the part that is increased; *Version* sets it outright. `publish.sh` also runs locally in Git Bash on Windows, see `./publish.sh --help`.

## Licence

MIT, see [LICENSE](LICENSE), except `ui/dropdown.slint`, which adapts the Fluent style's `ComboBox` from Slint and stays under Slint's licences, named in its header.

The Settings window is built with [Slint](https://slint.dev), used under the Slint Royalty-free License 2.0:

<a href="https://slint.dev"><img src="https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png" alt="Made with Slint" height="50"></a>
