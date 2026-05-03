# walu — AGENTS.md

## Build

```sh
cargo build --release
```

## Test

```sh
# Run against a wallpaper (requires ~/.config/walu/walu.ini and templates)
cargo run --release -- ~/path/to/wallpaper.png

# Check generated output
cat ~/.config/foot/colors.ini
cat ~/.config/fuzzel/colors.ini
```

## Lint

```sh
cargo clippy
```

## Architecture

Single file: `src/main.rs`. Sections marked with `// ----` comments:

| Section | Purpose |
|---|---|
| Types | `Rgb`, `Colors`, `Config`, constants |
| Image loading | PNG parser (fdeflate), JPEG decoder, auto-detect format |
| Color utilities | RGB↔HSV, luminance, contrast ratio, blend/brighten/darken |
| Palette: HSV | Hue histogram with saturation-weighted averaging |
| Contrast checking | WCAG-inspired lighten/darken loop for readable text |
| Template rendering | `{{var}}` + `{{var[1:]}}` parser, hex output |
| Config parsing | INI-style config reader, `~` expansion |
| Main | Orchestration, palette preview |

## Design decisions

- **Zero macros, zero unsafe, zero feature flags.** Everything is simple function calls.
- **PNG parsing is hand-rolled** on top of `fdeflate` to avoid the `png` crate (pulls in `flate2`, `miniz_oxide`, etc.). Supports 8-bit and 16-bit, all color types. Skips CRC verification.
- **JPEG uses `jpeg-decoder`** with `default-features = false` (drops `rayon` and `crossbeam`).
- **Contrast checking uses WCAG relative luminance** with a 4.5:1 threshold, iteratively adjusting colors up to 20 steps.
- **Templates use the same `{{var}}` syntax as wallust** but are parsed by a simple 30-line loop (no regex crate, no minijinja).
- **No caching.** Processing is fast enough without it (40k pixel samples).
- **No hooks, no built-in themes, no pywal compat, no Windows/macOS support.** Linux only.


