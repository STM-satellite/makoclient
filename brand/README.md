# Brand

- `logo/`: master logo files (`mako-logo-on-dark.svg` wordmark, `mako-shark.svg` shark only, `mako-favicon.svg`).
- `out/`: exported PNGs (backgrounds, banners for X, YouTube and Discord, social preview, avatar).
- `render.html`: renders the pixel-art scene (from `web/scene.js`) at any size, with or without the logo, and optionally a line of text under it (`tag`, with a `**bold**` part, plus a small `tag2` line). The social preview `og-image-1200x630.png` uses it; it is what Discord, X and others show when someone posts a makoclient.com link.
- `icons/`: our pixel icons, one per mod in the mod menu (SVG and PNG). `python brand/icons/generate.py` (needs Pillow) writes the SVGs of the icons defined in it and the PNGs of every SVG. The game embeds the 96 px PNGs.
- `export.ps1`: regenerates everything in `out/` with headless Edge or Chrome.
- The launcher's 4K ocean background is drawn by `tools/render-launcher-art.mjs` (Node only, no browser) into `launcher/assets/ocean.png`.

Font: Poppins 400/600, self-hosted in `web/assets/fonts/` (SIL OFL, see `OFL.txt`).

Colors: dark `#02060f` / `#060f1c`, white `#eef4fa`, blue `#0772fe`, light blue `#5aa2ff`.

All art here is our own. Never use Minecraft textures, logos or other Mojang assets.

Regenerate:

```powershell
./brand/export.ps1
```

Preview the website locally: `node tools/serve.mjs web 4321`, then open http://localhost:4321.
