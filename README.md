# Korogame

All my games on one screen: Windows games through Proton, PS2 games through a patched PCSX2 that draws inside Korogame's own window. Rust, with the interface in [Servo](https://servo.org).

## Install on Arch Linux

```
git clone https://github.com/jose00735/korogame.git
cd korogame
./make-arch-package.sh --install
korogame-build setup
```

The first command compiles the package, which takes several minutes. `setup` asks for a folder for Korogame's data, installs what the cores need, and offers the login screen, the start menu (GRUB) and the controller driver. Then open Korogame from the menu: it builds its PC and PlayStation 2 cores there. You bring your own games and PS2 BIOS.

An existing storage is used with `korogame-build folder <path>`. `sudo pacman -R korogame` removes the program, the login session and the GRUB entry again; games, saves and settings stay in your folder.

Without the package, `./korogame-build setup` does the same inside the project folder. With it, leave the `./` out of the commands below.

## Commands

| Command | Does |
|---|---|
| `./korogame-build setup` | on a new Arch computer: everything below in one go, except the cores and Steam |
| `korogame-build folder [path]` | package only: shows or chooses the folder for the data |
| `./korogame-build storage` | creates and mounts the Linux disk image (NTFS cannot hold Proton's files) |
| `./korogame-build proton` | installs Proton, umu-launcher and the game runtime |
| `./korogame-build pcsx2 [stable, nightly or a tag]` | downloads, patches and compiles PCSX2; if it fails, the installed version stays |
| `./korogame-build steam` | installs the Steam program; asks first |
| `./korogame-build xbox [zip or folder]` | downloads the latest Xbox 360 system update from Microsoft, or uses your copy, and takes the sounds, start sound, icons and buttons out |
| `./korogame-build controller` | installs the driver xpadneo for Xbox controllers over Bluetooth; asks first |
| `./korogame-build session` / `session remove` | adds Korogame to the login screen, to play without the desktop; asks first |
| `./korogame-build grub` / `grub remove` | adds Korogame to the start menu of the computer; shows the change and asks first |
| `./korogame-build saves export [folder]` / `show <file>` / `import <file>` | all saved games in one zip file, and back |
| `./korogame-build app` | compiles Korogame |
| `./korogame-build install` / `uninstall` | menu entry and icon, taken from your own Quake II |
| `./korogame-build run [--window]` | starts Korogame |

Needs clang, lld, cargo, curl, python and ImageMagick. Only `setup`, `controller`, `steam`, `session` and `grub` use root; mounting may ask for your password.

## Cores and skins

**Cores** (Start button, or System > Cores) downloads, patches and compiles what runs the games: Proton for PC, PCSX2 for PS2. It opens by itself while one is missing, shows all the output, and offers new versions. The full logs are in `build/*.log` and `umu/setup.log` in the image.

**Skins** (X on the home screen, or System > Skins): Metro and Blades, or your own in `data/skins/`. How to make one: `ui/skins/README.md`. Menu sounds, icons and buttons come from your own Xbox 360 system update (`./korogame-build xbox`, `core/src/xbox.rs`); without it the menus are silent. System > Sounds sets the volume. The files stay on your computer and are never part of this project.

**Controllers:** some Xbox One controllers (firmware 9.03) send a broken description over Bluetooth. They connect, but Linux ignores them (`unbalanced collection` in the kernel log). Korogame tells you, and `./korogame-build controller` fixes it.

## Games

**Add a game** (PC or System page): a portable game's folder or its .exe, a folder of PS2 discs, or a Steam library. Files stay where they are.

Each game's menu has:
- **Proton settings**: a recommendation with its reasons, the program, Proton version, drivers, processor threads and the last log. Mark a game as *Runs well* and Korogame stops warning about launchers.
- **Game environment**: winecfg, extra components, and a fresh start that keeps the old environment.
- **PCSX2 settings**: for one game or for all.
- **Change cover**: covers found online for a similar name, own picture, kind of case, title, year.

Logs: `data/logs/<game>.log` in the image, and `.old.log` for the start before. They begin with the exact command and end with the known causes of a problem.

32-bit games run on the 64-bit graphics drivers (`PROTON_USE_WOW64=1`), because Arch has no 32-bit ones without multilib. Proton's own fixes need the plain Steam number in `GAMEID`.

**Steam** (System > Steam): games that need it start Steam in the background and wait until you are signed in. Korogame then starts Proton the way Steam does, without umu, which would cut the connection to Steam. The environment and saved games stay the same.

A game that hangs without a window blocks every later start of it. Its menu then shows **Stop game**.

Some copies bring an old `mf.dll` that crashes at the first video; Korogame uses Proton's instead.

## Pausing and changing games

The **Xbox button** (Esc on the keyboard for PS2) pauses the game: its last picture stays, dims, and the menu comes over it. *Continue*, or the Xbox button from anywhere, goes back. *Korogame menu* (B) leaves the game paused and shows it first on Home.

- **PC games** run in a systemd scope of their own, which Linux freezes as a whole (`cgroup.freeze`, `core/src/run.rs`). KWin brings the windows forward and gives the last picture (`app/src/desktop.rs`). A frozen game stays in memory, so only one can wait. When Korogame ends, even in a crash, a small guard process wakes the game.
- **PS2 games** make room for another one: PCSX2 writes the exact spot to its own file (`.resume.p2s`), and the game's menu then offers *Continue where you left*. Your own save states are not touched.
- **Online games** with anti-cheat keep running behind the menu. *Proton settings > Pause behind the menu* changes that for each game.
- While a PC game is in front, Korogame ignores the controller, except for the Xbox button.

## Saved games

**System > Save games** puts all saves into one zip file in `~/DATA/Korogame saves`: a folder for each game, all PS2 memory cards and save states, and `saves.json` with dates and checksums. Every file is read back after writing. Import shows the contents first, and what is replaced goes into `data/backups/saves`. A single game: *Game environment* or *Save states and memory cards*. Where games save comes from the open [Ludusavi list](https://github.com/mtkennerly/ludusavi-manifest) (`core/src/saves.rs`); a game that is not in it is left out.

**Windows:** before a PC game starts, Korogame looks for its saves on the Windows partition. It opens it for reading only and never writes there. When Windows and Korogame have different saves, you choose by date. The partition needs your password once after each start of the computer.

**Ubisoft Connect:** where Proton's fix for a game installs it, Korogame downloads the installer first and checks its size (`core/src/ubisoft.rs`), and adds the registry entries that Steam would.

## Without the desktop

`session` adds *Korogame* to the login screen: KWin with only Korogame in it. Closing Korogame leads back to the login screen. The storage image is then mounted when the computer starts, without a password. Messages: `~/.local/state/korogame-session.log`.

`grub` adds an entry that starts the same system with one more word, `korogame`. A small service reads it before the login screen: it either signs you in or only selects the session, as you chose. The next start without that entry is a normal one.

## Where things are

| Folder | Contents |
|---|---|
| `app/` | the window, the small Wayland server that PCSX2 draws to, controllers |
| `core/` | finding games, covers, years, starting Proton |
| `ui/` | the interface; `ui/skins/` the built-in skins |
| `pcsx2/frontend/` | what gets added to PCSX2: one folder and one line in its CMakeLists. `pcsx2/patches/*.patch` are applied too, if there are any |
| `tools/nested.sh` | tests in an invisible desktop; `KG_SOUND=1` also records the sound, `KG_STRICT=1` uses the real rules for screenshots |
| `packaging/arch/` | the Arch package, built by `make-arch-package.sh` |
| `storage/`, `cache/` | the disk image and downloads |

In the image: `data/sources.json` lists the game folders, `data/meta` what was added to each game, `data/prefixes` one Proton environment per game, `data/pcsx2` PS2 settings, memory cards and saves, `data/logs` the last start of each game.

PCSX2 (GPL 3) does not accept AI-written contributions: do not send them anything from `pcsx2/`.

License: GPL 3 or later. The fonts Selawik and Barlow are under the SIL Open Font License, see `ui/fonts/`. Korogame is not connected to Microsoft, Sony, Valve or the PCSX2 project, and contains none of their files.
