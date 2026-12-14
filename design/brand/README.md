# Portero brand assets

The SVG files are the editable, resolution-independent brand masters. They share one mark geometry and use flat fills only.

| File | Use |
|---|---|
| `portero-mark.svg` | Primary mark with the active green port indicator |
| `portero-mark-stopped.svg` | Mark with the stopped red port indicator |
| `portero-mark-dark.svg` | White mark and green indicator on a dark presentation tile |
| `portero-mark-dark-ui.svg` | White mark and green indicator on a transparent background for dark UI |
| `portero-mark-monochrome.svg` | Single-color mark |
| `portero-mark-outline.svg` | Outline presentation |
| `portero-app-icon.svg` | Square source for the macOS app icon; macOS applies the rounded icon mask |
| `portero-menu.svg` | Monochrome source for the menu bar template image |

Raster previews for each presentation live in `exports/`. The app icon exports live in `app/Portero/Assets.xcassets/AppIcon.appiconset`. The menu bar and popover image exports live in their image sets in the same asset catalog. Run `swift scripts/export-brand-assets.swift` from the repository root to regenerate the raster exports from the SVG masters.

## Palette

- Ink: `#15171A`
- Active: `#20B77A`
- Stopped: `#E5484D`
- Dark presentation tile: `#202124`
- App icon background: `#F2F4F6`
