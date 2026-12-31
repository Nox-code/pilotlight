# Themes

Pilotlight has thirteen built-in themes, ten dark and three light. Pick one in [Settings](pilotlight:go/settings) under **Theme**. The change applies straight away, to the window's title bar too.

![The Dashboard in each built-in theme](images/themes.webp)

| Theme | Look |
|---|---|
| Soot and glaze (the default) | Warm soot-black, amber heat, celadon glaze |
| Porcelain | Light: unglazed bisque with iron-oxide accents |
| Raku | Smoky charcoal, copper and turquoise crackle |
| Cobalt night | Deep ink blue with cobalt and mint |
| Blue and white | Light: cobalt on white porcelain |
| High contrast | Black and white with yellow, for maximum legibility |
| Monokai | The classic editor scheme: orange, lime and hot pink on olive-black |
| Darcula | JetBrains' dark classic: charcoal, keyword orange, soft blue |
| Dracula | Night purple with pink, green and cyan |
| Nord | Arctic slate with frost blue and aurora green |
| Gruvbox dark | Retro warm browns with orange and olive |
| Solarized light | Light: Ethan Schoonover's cream with blue and orange |
| Vice Sunset | Neon pink and teal over a purple night |

## Making your own

Themes are small JSON files with a name and nineteen colours. Four of them (`warn`, `warn-dim`, `focus` and `overlay`) are filled in from the others when a theme does not set them. Settings warns when a theme's text is too faint to read (below 4.5:1 on the cards). **Make an editable copy** in Settings writes the current theme to the themes folder with every colour spelled out, ready to change. **Import theme…** adds one someone shared, and **Reload** picks up your edits. A file named like a built-in theme replaces it. See [Settings](settings.md#theme).
