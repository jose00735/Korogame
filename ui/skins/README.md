# Making a skin

A skin draws the home screen and sets the colours of everything else. Korogame keeps the library, buttons, menus, disc tray and Cores screen, so every skin gets new features by itself.

A skin is a folder. Built-in ones are here; your own go in `data/skins/<id>/` on Korogame's disk image and show up in **System > Skins** without compiling anything. `<id>` may have letters, digits, `-` and `_`. A skin of your own replaces a built-in one with the same id.

| File | Contents |
|---|---|
| `skin.json` | `{ "api": 1, "name": "...", "about": "...", "author": "..." }` |
| `skin.css` | styles; loaded after Korogame's own |
| `skin.js` | draws the home screen (below) |
| anything else | pictures and fonts, reached as `skins/<id>/<file>` |

## skin.js

```js
korogame.skin("my-skin", {
  // Fill the empty root. Runs again when the library changes.
  mount(root, sections, k) {},
  // Another section or item was chosen: move things.
  show(root, sectionNumber, item, k) {},
});
```

`sections` is `[{ id, name, items }]`, `home`, one for each platform that is shown (`pc`, `ps1`, `ps2`, `ps3`, `n64`, `switch`) and `system`: two to eight. Draw whatever you are given.
An item is `{ id, text, sub, icon, game?, tray? }`. `game` has `title, platform, year, cover`. `tray` marks the last game played.

| Tool | Does |
|---|---|
| `k.item(section, item, class)` | a button for an item, containing `.pic`, `.icon`, `.text` and `.sub`. Korogame moves between them by their place on the screen and gives the chosen one the class `on` |
| `k.go(number)` | opens a section |
| `k.box(game)` | the game's case with its platform band |
| `k.icon(name)` | a white icon: `disc grid clock chip brush window power plus pad note globe` |
| `k.original(name)` | address of a picture in `data/original/`, if the player has it |
| `k.player()`, `k.facts()` | the player's name, and `[[label, value]]` about the library |
| `k.el(tag, class, text)` | a new element |

An element with the class `clock` shows the time.

## Files from your own console

`./korogame-build xbox` takes the sounds, icons and buttons out of a system update you own. Everything goes to `data/original/firmware/`; what Korogame uses is copied to `data/original/` and stays on this computer. Never add it to the project. Encrypted files are left alone.

Pictures can also be put in `data/original/` by hand: `metro-background`, `blades-background`, `icon-<name>` and `button-<A B X Y LB RB>`, as png, jpg, webp or svg. With a skin's id in front (`metro-icon-disc`) only that skin uses it. In a skin: `k.original(name)`.

## Sounds and movement

Korogame plays the sounds by itself; without recordings it is silent. A skin may bring its own as `sound-<name>.wav`: `start blade-left blade-right move move-left move-right move-up move-down select back open close error ready`. PCM (16 bit) or float, any rate. The player's own choice comes first.

Move things with `transform` and `opacity` only, so it stays smooth in 4K. While another window is in front, Korogame pauses all animations.

## Colours for the shared screens

Set on `:root`: `--accent` (chosen item), `--ink` (text), `--back` (background of menus). Sizes are in `vh`, so they fit any screen.

If a skin fails, Korogame returns to Metro and says why. Skins are programs: only install ones you trust. `metro/` is the shortest example.
