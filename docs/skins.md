# Making a skin pack

The Classic theme draws the bar's background with a skin. Besides its built-in skins, Infodock takes skin packs: a folder with a `skin.json` and one or two tiles, PNG or JPEG images repeated across the bar, with an optional shadow beside it. This page says how to make one; the [README](../README.md#skins) says how to choose and install skins.

<img src="images/bar-classic-pack-band.png" width="400" alt="A blue pack on a bottom bar, its shadow band above the bar"><br>
<img src="images/bar-classic-pack-band-top.png" width="400" alt="The same pack on a top bar, its shadow band below the bar">

A pack with a 9 px shadow band, on a bar at the bottom of the screen and on one at the top, at the Classic theme's 50 % background opacity.

## The folder

```
Sunset\
  skin.json
  tile.png
```

The folder's name is the pack's name in the settings, so a renamed folder is another pack. It cannot start with a `.`, and cannot be the name of a built-in skin: `flat`, `gloss`, `brushed`, `carbon`, `glass` or `custom`. Installing copies `skin.json` and the files it names, and nothing else.

## skin.json

```json
{
  "name": "Sunset",
  "tile": "tile.png",
  "barHeight": 25,
  "shadowHeight": 4
}
```

| Key | Value | Default |
|---|---|---|
| `name` | The name Settings shows | the folder's name |
| `tile` | The tile for a bar on either edge, or one for each: `{ "top": "top.png", "bottom": "bottom.png" }` | |
| `barHeight` | The bar height the tiles are drawn for, in px | 25 |
| `shadowHeight` | How many px of shadow each tile has, on the side facing the middle of the screen | 0, no shadow |

A tile is given by its file's name in the pack's folder, without a path. `barHeight` and `shadowHeight` together are 1–512 px. The file is JSON without comments, at most 64 KiB; other keys are ignored.

Some packs have other names for these keys, and work as they are: `height` is `barHeight`, `shadowBand` is `shadowHeight`, and in place of `tile` there are `image`, for either edge, and `imageTop` and `imageBottom`, each for its own edge before `image`. Where a file has both names for one thing, the one in the table counts.

## Tiles

- PNG or JPEG, known by their content whatever their extension, at most 1 MiB and 512 × 512 px.
- As tall as `barHeight` and `shadowHeight` together, give or take 1 px, and taller than the band; any width up to 512 px.
- Repeated from the bar's left end to its right and never stretched sideways, so their left and right edges should meet without a seam.
- Drawn for 100 % display scale: at 150 % the bar draws them half as large again.

## The shadow band

A tile can carry a shadow, `shadowHeight` px of it, which the bar shows beside itself on the side facing the middle of the screen: above a bar at the bottom, below one at the top. It is drawn in a window of its own that clicks pass through, and it takes the place of the bar's own shadow (Settings › Bar › Shadow), whatever that is set to. Draw it in black with transparency, darkest next to the bar.

Where the band lies in a tile depends on the edge the tile is for:

```
for both edges, or "bottom"      "top"
+---------------------------+    +---------------------------+
| band (shadowHeight px)    |    | bar part (barHeight px)   |
+---------------------------+    +---------------------------+
| bar part (barHeight px)   |    | band (shadowHeight px)    |
+---------------------------+    +---------------------------+
```

When the tile for both edges serves a bar at the top, its bar part is drawn as it is and its band is turned upside down below it, so the band's darkest rows still touch the bar. Give the top a tile of its own when the bar part should look different there, such as a highlight on the edge facing the middle of the screen.

## How the bar draws a pack

- **Height**: the bar is as tall as Settings › Bar › Height says, 25 px by default in the Classic theme. When that differs from `barHeight`, the bar part is scaled to it, top to bottom; the band keeps its size. The sensors lay out in the bar's height, whatever the tiles were drawn for.
- **Opacity**: the bar part is drawn at the background opacity (Settings › Appearance › Background opacity, 50 % by default). With *Highlight on hover*, a half opaque layer lies under it while the pointer is over the bar, black, or white when the sensors' text is dark, also where the tile is transparent. The band keeps its own transparency.
- **Color**: the pack keeps its own colors until you set a color under *Background color* › *A color of your choice*, which shows the theme's color until then. Once one is set, every pixel, the band's too, takes that color at the pixel's own lightness (0.299 R + 0.587 G + 0.114 B), its transparency kept, so a tile drawn in grays tints best. *Use theme default* beside the color, or *The theme's color*, gives the pack its own colors back.
- **Text**: the sensors' text is white unless Settings › Sensors › Text color says otherwise, so keep the bar part dark enough behind it, also at half opacity over a light desktop.

## Testing a pack

1. In Settings › Appearance, set *Theme* to *Classic*, choose *Install from folder…* and pick the pack's folder. Its tile appears among the skins; choose it.
2. A pack that does not pass the checks is not installed: Settings shows *The skin pack could not be installed:* with the reason (see the table below), and a pack already installed under that name stays as it was. Fix it and install it again.
3. Keep the pack in a folder of your own, and install it again after each change: installing under the same name replaces the pack once the new version passes the checks, and the bar draws it again.
4. Look at it on both edges (Settings › Bar › Screen edge), at another height, at 100 % background opacity to see its own colors, tinted with a background color of your choice, and at another display scale.

If the bar cannot draw the pack it was given, because a file changed or went missing since it was installed, it draws Gloss instead, and Settings › Appearance and the log say why (Settings › About › Open logs folder).

These messages follow *The skin pack could not be installed:* after a failed install. A folder in the skins folder that does not pass, such as a pack whose files changed there or a folder copied there by hand, shows its message on its row under *Skin packs*.

| Message | What to change |
|---|---|
| There is no skin.json in it (in a .zip, at its top or in one folder). Under *Skin packs*: “skin.json” is missing. | Put `skin.json` in the pack's folder; in a `.zip`, at its top or in one folder at its top. |
| “…” cannot be the name of a skin pack. Rename the folder or file. | Use a name that does not start with a `.`. |
| skin.json is not valid: … | Make it valid JSON, without comments, with the keys above. |
| The folder has the name of a built-in skin. Rename the folder. | Rename the folder. |
| “tile” in skin.json must be a file name, or one each for “top” and “bottom”. | Write it as `"tile.png"`, or as `{ "top": "top.png", "bottom": "bottom.png" }`. |
| skin.json names no tile for one of the screen edges. | Give `tile` a file name, or one for both `top` and `bottom`. |
| A tile's bar part and shadow band together must be 1–512 px tall. | Give `barHeight` at least 1, and keep it and `shadowHeight` within 512 together. |
| “…” is not the name of a file in the skin's folder. | Name the file alone, without a folder or a drive. |
| “tile.png” is missing. | Put the file in the folder, named as `skin.json` names it. |
| “tile.png” is larger than 1 MiB. | Make it smaller; `skin.json` itself is at most 64 KiB. |
| “tile.png” is not a PNG or JPEG image. | Save it as a PNG or a JPEG. |
| “tile.png” is larger than 512 × 512 px. | Make it at most 512 px a side. |
| “tile.png” is 30 px tall; its bar part and shadow band need 34 px. | Make the tile as tall as `barHeight` and `shadowHeight` together, or change them. |

## Sharing a pack

Zip it, with `skin.json` either at the top of the `.zip`, which then names the pack after the `.zip` file, or in one folder at its top, which names it. *Install from .zip…* installs it as from a folder, with the messages above and these:

| Message | What to change |
|---|---|
| The zip file is larger than 32 MiB. | Leave out what the pack does not need. |
| The zip file is encrypted, larger than 4 GiB or compressed in a way Infodock cannot read. | Zip it without a password, its files stored or compressed with Deflate, as Windows' own zip files are. |
| It is not a zip file, or it is damaged. | Zip it again. |

Installed packs are folders in `%APPDATA%\app.infodock.desktop\skins\`, which *Open skins folder* opens.
