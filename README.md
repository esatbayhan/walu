# walu

Minimal wallpaper color scheme generator. Extracts a 16-color ANSI palette from an image and renders it into application config templates.

## Install

```sh
cargo install walu
```

## Quick start

```sh
# Preview palette without any config
walu --dry ~/path/to/wallpaper.jpg

# Override automatic light/dark detection when the intended mode is known
walu --light --dry ~/path/to/light-wallpaper.jpg
walu --dark --dry ~/path/to/dark-wallpaper.jpg

# Set up config directory
mkdir -p ~/.config/walu
cp templates/foot.ini ~/.config/walu/
cp templates/fuzzel.ini ~/.config/walu/
```

Create `~/.config/walu/walu.ini`:

```ini
[templates]
foot.ini   = ~/.config/foot/colors.ini
fuzzel.ini = ~/.config/fuzzel/colors.ini
```

Then run:

```sh
walu ~/path/to/wallpaper.jpg
```

## CLI

```
walu [OPTIONS] <wallpaper>

Options:
  --light         Force a palette with a light background
  --dark          Force a palette with a dark background
  --auto          Detect light/dark from the image (default)
  --dry           Print palette preview without applying templates
  -h, --help      Show help
  -V, --version   Show version
```

## Configuration

`~/.config/walu/walu.ini`:

```ini
[templates]
foot.ini = ~/.config/foot/colors.ini
fuzzel.ini = ~/.config/fuzzel/colors.ini
```

### `[templates]`

Each line is `source = target`:

- **source** — template file path, resolved relative to the config file directory (e.g. `foot.ini` means `~/.config/walu/foot.ini`)
- **target** — output file path, `~` is expanded to `$HOME` (e.g. `~/.config/foot/colors.ini`)

## Templates

A template is a plain text file with `{{variable}}` placeholders. When walu runs, it replaces each placeholder with the generated hex color and writes the result to the target file.

### Where files live

```
~/.config/walu/
├── walu.ini          ← config (this file)
├── foot.ini          ← template (source)
└── fuzzel.ini        ← template (source)

~/.config/foot/
└── colors.ini        ← rendered output (target)
```

### Template file example (`~/.config/walu/foot.ini`)

```ini
[colors]
background={{background[1:]}}
foreground={{foreground[1:]}}
regular0={{color0[1:]}}
regular1={{color1[1:]}}
```

Variables reference:

```
{{background}}       →  #05092C     (hex with # prefix)
{{background[1:]}}   →  05092C      (strip first char — the #)
{{foreground}}ff     →  #F6B7C1ff   (appended text after }})
```

### Rendered output (`~/.config/foot/colors.ini`)

```ini
[colors]
background=05092C
foreground=F6B7C1
regular0=747B90
regular1=747F99
```

### Available variables

| Variable | Example value |
|---|---|
| `background` | `#05092C` |
| `foreground` | `#F6B7C1` |
| `color0` – `color15` | `#747B90` |
| `wallpaper` | `/home/ubuntu/wallpaper.jpg` |

### Adding a new application

1. Create a template file in `~/.config/walu/` (e.g. `sway.ini`):
   ```ini
   client.background {{background}}
   ```
2. Add a line to `walu.ini`:
   ```ini
   sway.ini = ~/.config/sway/colors
   ```
3. In the application config, include the generated file:
   ```ini
   include ~/.config/sway/colors
   ```

## Credits

Inspired by [wallust](https://codeberg.org/explosion-mental/wallust), a more feature-rich wallpaper color scheme generator. walu borrows its template syntax and overall approach while stripping down to the essentials.

## How it works

1. Reads image (PNG or JPEG), samples up to 40k pixels
2. Auto-detects dark/light theme from average luminance, unless explicitly overridden
3. Generates HSV-based palette with hue histogram
4. Applies WCAG contrast checking on all colors
5. Renders each template
