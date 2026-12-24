# Korogame

All my games on one screen: Windows games through Proton, and PlayStation 1, 2 and 3, Nintendo 64 and Switch games through emulators that draw inside Korogame's own window. Also a music player, for the Xbox button. In English and Spanish. Rust, with the interface in [Servo](https://servo.org).

## Install on Arch Linux

```
git clone https://github.com/jose00735/korogame.git
cd korogame
./make-arch-package.sh --install
korogame-build setup
```

The first command compiles the package, which takes several minutes. `setup` asks for a folder for Korogame's data, installs what the cores need, and offers the login screen, the start menu (GRUB) and the controller driver. Then open Korogame from the menu: build the cores you want there. You bring your own games and the files of your own consoles.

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
| `./korogame-build duckstation` / `rpcs3` / `mupen64plus` / `eden` | the same for PlayStation, PlayStation 3, Nintendo 64 and Switch. RPCS3 compiles its own LLVM and takes the longest |
| `./korogame-build steam` | installs the Steam program; asks first |
| `./korogame-build xbox [zip or folder]` | downloads the latest Xbox 360 system update from Microsoft, or uses your copy, and takes the sounds, start sound, icons and buttons out |
| `./korogame-build controller` | installs the driver xpadneo for Xbox controllers over Bluetooth; asks first |
| `./korogame-build lights` / `lights remove` | lets Korogame light the keys of a ROCCAT Vulcan II Mini (the Arch package does this by itself); asks first |
| `./korogame-build bluetooth` / `bluetooth remove` | lets Korogame wake the Bluetooth adapter up without a password, and settings for controllers; asks first |
| `./korogame-build music` | builds the music player |
| `./korogame-build session` / `session remove` | adds Korogame to the login screen, to play without the desktop; asks first |
| `./korogame-build grub` / `grub remove` | adds Korogame to the start menu of the computer; shows the change and asks first |
| `./korogame-build saves export [folder]` / `show <file>` / `import <file>` | all saved games in one zip file, and back |
| `./korogame-build app` | compiles Korogame |
| `./korogame-build install` / `uninstall` | menu entry and icon, taken from your own Quake II |
| `./korogame-build run [--window]` | starts Korogame |

Needs clang, lld, cargo, curl, python and ImageMagick. Only `setup`, `controller`, `bluetooth`, `steam`, `session` and `grub` use root; mounting may ask for your password.

## Cores and skins

**Cores** (Start button, or System > Cores) downloads, patches and compiles what runs the games: Proton for PC, DuckStation for PlayStation, PCSX2 for PS2, RPCS3 for PS3, Mupen64Plus with GLideN64 for Nintendo 64, Eden for Switch. One is enough to begin. It opens by itself while there is none, shows all the output, and offers new versions. The full logs are in `build/*.log` and `umu/setup.log` in the image.

**Skins** (X on the home screen, or System > Skins): Metro and Blades, or your own in `data/skins/`. How to make one: `ui/skins/README.md`. Menu sounds, icons and buttons come from your own Xbox 360 system update (`./korogame-build xbox`, `core/src/xbox.rs`); without it the menus are silent. System > Settings > Sounds sets the volume and brings the usual sounds back. The files stay on your computer and are never part of this project.

**Language** (System > Settings > Language): English or Spanish, by default that of the system. The output of the builder stays in English.

**Platforms** (System > Settings > Platforms) hides what you do not use, such as PC. Nothing is deleted.

## Files from your consoles

**Import files** on a console's page says what is missing, checks each file and copies it to the right place:

| Console | Needs | Can have |
|---|---|---|
| PlayStation | BIOS, 512 KB | |
| PlayStation 2 | BIOS, 4 MB or more | |
| PlayStation 3 | firmware `PS3UPDAT.PUP` | games, updates and DLC `.pkg`, licences `.rap` |
| Nintendo 64 | nothing | |
| Switch | `prod.keys` | `title.keys`, firmware (a zip or folder with `.nca` files), updates and DLC `.nsp` |

## Controllers

Korogame takes every controller for itself and gives games its own ones, one for each player (`app/src/pad.rs`). So **only Korogame ever gets the Xbox button**: not Steam, not a game. It also means that games get nothing while a menu is open. For this the user has to be in the group `input` or may write to `/dev/uinput`. Korogame's controllers call themselves 045e:02a1 (an Xbox 360 controller at its wireless receiver), because xpadneo gives real ones the more common 045e:028e, and emulators are told to use only Korogame's.

The numbers at the bottom right are the players; each lights up while that controller is used. **System > Controllers** changes the order, lets a controller rumble, and has a test that shows every button, stick and trigger. A controller that falls asleep keeps its number.

**Settings from Windows:** the first time a PC game starts, its graphics settings come along from the Windows partition when it is open. Later changes are left alone. *Proton settings > Take the settings from Windows* does it again; what was here stays beside it as `*.before-korogame`.

**Vibration** (Xbox button > settings > Controllers, or *System > Controllers*) switches it off for single controllers; Korogame remembers them by their address. *Vibrate when a controller connects* is a setting of the driver xpadneo for all Xbox controllers over Bluetooth (`ff_connect_notify`). Only root may change that, so `system/welcome-rumble` does it: two services without any other input, which the player may start without a password.

**The keyboard** plays console games as a controller, on any keyboard: *Controllers > Set up the keyboard* (System, or Xbox button > settings) shows it with the buttons of each console on its keys. Choose a button and press its key, or let Korogame ask for all of them one after another. At the start: WASD left stick, IJKL the four buttons, arrows the directional pad, TFGH right stick. Emulators need no settings: Korogame turns the keys into its virtual controller. PC games keep their own keys.

**Player numbers** count for all console games and are kept: each controller has one, and the keyboard is player 1 to 4, together with player 1 (as at the start), or off. They are only changed with the mouse, so that nobody takes another's place by accident. The menu of the Xbox button (or Esc) obeys only the player who opened it, until it is closed or that controller is gone.

**Lights:** on a ROCCAT Vulcan II Mini the keys in use shine in the colours of the console while its game has the screen: *Console colours* (movement and Start breathe), *Tide* (a wave of light) or *Sparks* (dim keys that flare up, with a ring around). Afterwards the keyboard has its own lights again; one that does not tell what it showed before gets its built-in light, until it is plugged in again. If VulcanGlow has the lights, Korogame leaves them to it.

**System > Bluetooth** finds (when you ask it to), pairs, connects and forgets controllers, and **System > Wi-Fi** does the same with networks, both without a desktop. They talk to BlueZ and NetworkManager, which have to be installed; neither menu ever asks for a password of the system. Wi-Fi passwords are kept only by NetworkManager. Networks that ask for a user name are not supported. Text is written with the controller on a keyboard on the screen.

The Bluetooth menu has a part for each kind of device: controllers, speakers and headphones, keyboards and mice, and the rest. Korogame recognises them by what they say about themselves (device class, appearance, services) and by their name. Other people's phones and televisions only show up after *Search for all devices*. **Add a speaker or headphones** connects the first new one in pairing mode, and the sound moves there.

**Add a controller** waits for the first new controller in pairing mode and does the rest: pairs, connects, starts over once with fresh keys when that fails, and checks that Linux really made a controller of it.

**When the adapter stops answering**, Korogame repairs it by itself, or with *Repair Bluetooth*: `system/bluetooth-repair` switches the adapter's USB port off and on, and as a last step the USB controller behind it, if no keyboard, disk or other device hangs on that. It is a system service without any input, and a polkit rule lets the player at this computer start that one service without a password. Some adapters only come back after the computer's power supply was switched off for ten seconds; the menu says so. Known controllers connect faster after `korogame-build bluetooth` (BlueZ' `main.conf`).

**Not recognised:** some Xbox One controllers (firmware 9.03) send a broken description over Bluetooth. They connect, but Linux ignores them (`unbalanced collection` in the kernel log). Korogame tells you, and `./korogame-build controller` fixes it.

## Games

**Add a game** (PC or System page): a portable game's folder or its .exe, a folder with games of a console, or a Steam library. Files stay where they are.

Each game's menu has:
- **Proton settings**: a recommendation with its reasons, the program, Proton version, drivers, processor threads and the last log. Mark a game as *Runs well* and Korogame stops warning about launchers.
- **Game environment**: winecfg, extra components, and a fresh start that keeps the old environment.
- **Emulator settings**: for all games of a console; for PlayStation 1, 2 and 3 also for a single game.
- **Change cover**: covers found online for a similar name, own picture, kind of case, title, year.

Logs: `data/logs/<game>.log` in the image, and `.old.log` for the start before. They begin with the exact command and end with the known causes of a problem.

32-bit games run on the 64-bit graphics drivers (`PROTON_USE_WOW64=1`), because Arch has no 32-bit ones without multilib. Proton's own fixes need the plain Steam number in `GAMEID`.

**Steam** (System > Settings > Steam): games that need it start Steam in the background and wait until you are signed in. Korogame adds a game's library to Steam's own list if it is missing there, because Steam otherwise reports its DLC as not installed; that needs one restart of Steam, and the old list stays as `libraryfolders.vdf.before-korogame`. Korogame then starts Proton the way Steam does, without umu, which would cut the connection to Steam. The environment and saved games stay the same.

A game that hangs without a window blocks every later start of it. Its menu then shows **Stop game**.

Some copies bring an old `mf.dll` that crashes at the first video; Korogame uses Proton's instead.

## Pausing and changing games

### The Xbox 360's Guide

The **Xbox button** opens the console's own Guide, over the paused game or over Korogame: tabs *Games & Apps*, *Home*, *Media* and *Settings* (LB and RB), its animations and its sounds. B or the Xbox button closes it and the game goes on; Y goes to Korogame's menu and leaves the game paused. Korogame reads the layouts, pictures and sounds from your own Xbox 360 system update (`./korogame-build xbox`) and keeps them in `data/original/guide/` on your computer: nothing of them is in this project. The rows are Korogame's. The console's fonts are encrypted and stay closed: Selawik takes their place. `core/src/xui.rs` reads the layouts, thanks to the format's description in [XUIHelper](https://github.com/SGCSam/XUIHelper) (GPL 3), and `ui/guide.js` draws them.

Without these files there is a simpler menu:

The **Xbox button** (Esc on the keyboard for console games) pauses the game: its last picture stays, dims, and the menu comes over it. *Continue*, or the Xbox button from anywhere, goes back. *Korogame menu* (B) leaves the game paused and shows it first on Home.

**Running games** in the Xbox button's Guide lists every game that is paused or running, with the memory it uses: go to it, close it, or close all of them. A game that does not close in time (12 seconds, or 25 while it keeps your exact spot) is ended by force, so nothing can block the next one.

**Several games can wait.** Starting another one asks whether to leave the paused games in the background or to quit them, and warns when the memory gets tight. Only two games of the same console cannot wait together: their emulator keeps its files for itself.

- **PC games** run in a systemd scope of their own, which Linux freezes as a whole (`cgroup.freeze`, `core/src/run.rs`). KWin brings the windows forward and gives the last picture (`app/src/desktop.rs`). A frozen game stays in memory. When Korogame ends, even in a crash, a small guard process wakes the games.
- **PlayStation 1 and 2 and Nintendo 64 games** make room for another one of the same console: the emulator writes the exact spot to its own file, and the game's menu then offers *Continue where you left*. Your own save states are not touched.
- **PlayStation 3 and Switch games** can be paused, but their emulators cannot keep the exact spot. Korogame asks before it closes one for another game.
- **Online games** with anti-cheat keep running behind the menu. *Proton settings > Pause behind the menu* changes that for each game.
- While a PC game is in front, Korogame ignores the controller, except for the Xbox button.

## Music

With the Xbox files, the player is in the *Media* tab of the Guide: the song, play, previous, stop, next, order and volume. *Music player* there shows it on the whole screen. Without them, the **Xbox button** opens it while no game is paused.  Music goes on behind games. A pauses, LB and RB change the song, left and right move in it, up and down set the volume, X changes the picture, Y opens the lists.

- **Your music:** choose its folder in the player's menu. FLAC, MP3, and with ffmpeg also M4A, OGG, Opus, WAV and WMA; by song, artist, album or genre.
- **YouTube:** search, or paste a link to a video or playlist. [yt-dlp](https://github.com/yt-dlp/yt-dlp) finds the sound of the video and only that is played, so there are no advertisements and no video. When it stops working, update yt-dlp.
- **The pictures** are Windows Media Player's Battery.

The engine and the pictures come from [Kororythm](https://github.com/jose00735/Kororythm-), fetched at a fixed commit and built as a program of its own (`music/`).

## Saved games

**System > Save games** puts all saves into one zip file in `~/DATA/Korogame saves`: a folder for each game, the memory cards, saves and save states of all consoles, and `saves.json` with dates and checksums. Every file is read back after writing. Import shows the contents first, and what is replaced goes into `data/backups/saves`. A single game: *Game environment* or *Saved games and files*. Where games save comes from the open [Ludusavi list](https://github.com/mtkennerly/ludusavi-manifest) (`core/src/saves.rs`); a game that is not in it is left out.

**Windows:** before a PC game starts, Korogame looks for its saves on the Windows partition. It opens it for reading only and never writes there. When Windows and Korogame have different saves, you choose by date. The partition needs your password once after each start of the computer.

**Ubisoft Connect:** where Proton's fix for a game installs it, Korogame downloads the installer first and checks its size (`core/src/ubisoft.rs`), and adds the registry entries that Steam would.

## Without the desktop

`session` adds *Korogame* to the login screen: KWin with only Korogame in it. Closing Korogame leads back to the login screen. There Korogame always fills the screen. The storage image is then mounted when the computer starts, without a password. Messages: `~/.local/state/korogame-session.log`.

`grub` adds an entry that starts the same system with one more word, `korogame`. A small service reads it before the login screen: it either signs you in or only selects the session, as you chose. The next start without that entry is a normal one. The entry also switches Plymouth and other start videos off for that start: only Korogame's own start animation plays.

## Where things are

| Folder | Contents |
|---|---|
| `app/` | the window, the small Wayland server that the emulators draw to, controllers, Bluetooth, Wi-Fi |
| `core/` | finding games, covers, years, starting Proton; `core/src/console.rs` is the table of all consoles |
| `ui/` | the interface; `ui/skins/` the built-in skins |
| `pcsx2/frontend/` | what gets added to PCSX2: one folder and one line in its CMakeLists. `pcsx2/patches/*.patch` are applied too, if there are any |
| `emulators/` | the same for the other emulators; `emulators/common/korogame.h` is how they talk to Korogame |
| `music/` | the music player around Kororythm's engine |
| `system/` | the services for Bluetooth and for the vibration at the connection, their polkit rule and their test, and the rule for the keyboard's lights |
| `tools/words.js` | lists texts without a Spanish translation in `ui/es.js` |
| `tools/controller.py` | a pretended controller for those tests |
| `tools/nested.sh` | tests in an invisible desktop; `KG_SOUND=1` also records the sound, `KG_STRICT=1` uses the real rules for screenshots |
| `tools/radio.py` | pretended Bluetooth and Wi-Fi for those tests, so that they never touch the real radio |
| `packaging/arch/` | the Arch package, built by `make-arch-package.sh` |
| `storage/`, `cache/` | the disk image and downloads |

In the image: `data/sources.json` lists the game folders, `data/meta` what was added to each game, `data/prefixes` one Proton environment per game, `data/pcsx2`, `data/duckstation`, `data/rpcs3`, `data/mupen64plus` and `data/eden` the settings and saves of each console, `data/logs` the last start of each game.

DuckStation is built from its last version under the GPL (commit `aa955b8`). Later ones forbid changed versions.

PCSX2 (GPL 3) does not accept AI-written contributions: do not send them anything from `pcsx2/`.

The protocol of the keyboard's lights comes from VulcanGlow and from OpenRGB's RoccatVulcanKeyboardController by Mola19 and contributors (GPL 2 or later).

License: GPL 3 or later. The fonts Selawik and Barlow are under the SIL Open Font License, see `ui/fonts/`. Korogame is not connected to Microsoft, Sony, Nintendo, Valve or any of the emulator projects, and contains none of their files.
