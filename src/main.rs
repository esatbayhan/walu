use std::env;
use std::fs;
use std::io::BufReader;
use std::path::{Path, PathBuf};

type Rgb = [u8; 3];

#[derive(Clone)]
struct Colors {
    bg: Rgb,
    fg: Rgb,
    cols: [Rgb; 16],
}

struct TemplateMapping {
    source: PathBuf,
    destination: PathBuf,
}

struct Config {
    templates: Vec<TemplateMapping>,
}

enum ThemeMode {
    Auto,
    Light,
    Dark,
}

const MAX_SAMPLES: usize = 40_000;

const ANSI_DEFAULTS: [Rgb; 16] = [
    [0x00, 0x00, 0x00],
    [0xCD, 0x00, 0x00],
    [0x00, 0xCD, 0x00],
    [0xCD, 0xCD, 0x00],
    [0x00, 0x00, 0xEE],
    [0xCD, 0x00, 0xCD],
    [0x00, 0xCD, 0xCD],
    [0xE5, 0xE5, 0xE5],
    [0x7F, 0x7F, 0x7F],
    [0xFF, 0x00, 0x00],
    [0x00, 0xFF, 0x00],
    [0xFF, 0xFF, 0x00],
    [0x5C, 0x5C, 0xFF],
    [0xFF, 0x00, 0xFF],
    [0x00, 0xFF, 0xFF],
    [0xFF, 0xFF, 0xFF],
];

// ---- Image loading ----

fn load_png(path: &Path) -> Result<Vec<Rgb>, String> {
    let data = fs::read(path).map_err(|e| format!("Cannot read {}: {}", path.display(), e))?;

    if data.len() < 8 || data[0..8] != [137, 80, 78, 71, 13, 10, 26, 10] {
        return Err("Not a valid PNG file".into());
    }

    let mut pos: usize = 8;
    let mut width: u32 = 0;
    let mut height: u32 = 0;
    let mut bit_depth: u8 = 0;
    let mut color_type: u8 = 0;
    let mut idat: Vec<u8> = Vec::new();
    let mut palette: Vec<Rgb> = Vec::new();

    loop {
        if pos + 12 > data.len() {
            break;
        }
        let chunk_len = u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]) as usize;
        let chunk_type = &data[pos + 4..pos + 8];
        if pos + 8 + chunk_len + 4 > data.len() {
            return Err("Truncated PNG chunk".into());
        }
        let chunk_data = &data[pos + 8..pos + 8 + chunk_len];
        pos += 12 + chunk_len; // skip len(4) + type(4) + data + crc(4)

        match chunk_type {
            b"IHDR" if chunk_data.len() >= 13 => {
                width = u32::from_be_bytes([chunk_data[0], chunk_data[1], chunk_data[2], chunk_data[3]]);
                height = u32::from_be_bytes([chunk_data[4], chunk_data[5], chunk_data[6], chunk_data[7]]);
                bit_depth = chunk_data[8];
                color_type = chunk_data[9];
            }
            b"IDAT" => idat.extend_from_slice(chunk_data),
            b"PLTE" => {
                for c in chunk_data.chunks(3) {
                    if c.len() == 3 {
                        palette.push([c[0], c[1], c[2]]);
                    }
                }
            }
            b"IEND" => break,
            _ => {}
        }
    }

    if idat.is_empty() {
        return Err("No IDAT chunks found".into());
    }

    // Decompress IDAT data (zlib stream)
    let raw = fdeflate::decompress_to_vec(&idat)
        .map_err(|e| format!("PNG decompress: {:?}", e))?;

    // Determine bytes-per-pixel for filter reconstruction
    let bpp: usize = match (color_type, bit_depth) {
        (0, 8) => 1,   // grayscale
        (0, 16) => 2,
        (2, 8) => 3,   // RGB
        (2, 16) => 6,
        (3, _) => 1,   // indexed (palette)
        (4, 8) => 2,   // grayscale + alpha
        (4, 16) => 4,
        (6, 8) => 4,   // RGBA
        (6, 16) => 8,
        _ => return Err(format!("Unsupported PNG: color_type={} bit_depth={}", color_type, bit_depth)),
    };

    // Filter reconstruction: each row is [filter_byte] + [pixel_data]
    let row_data_len = width as usize * bpp;
    let stride = 1 + row_data_len;
    if raw.len() < height as usize * stride {
        return Err("Incomplete PNG image data".into());
    }

    let mut prev_row = vec![0u8; row_data_len];
    let mut pixels: Vec<Rgb> = Vec::with_capacity(width as usize * height as usize);

    for row in 0..height as usize {
        let row_start = row * stride;
        let filter = raw[row_start];
        let filtered = &raw[row_start + 1..row_start + stride];

        // Reconstruct this row
        let mut recon = Vec::with_capacity(row_data_len);
        for i in 0..row_data_len {
            let left = if i >= bpp { recon[i - bpp] as i32 } else { 0i32 };
            let up = prev_row[i] as i32;
            let up_left = if i >= bpp { prev_row[i - bpp] as i32 } else { 0i32 };
            let f = filtered[i] as i32;

            let val = match filter {
                0 => f,
                1 => (f + left) & 0xFF,
                2 => (f + up) & 0xFF,
                3 => (f + ((left + up) >> 1)) & 0xFF,
                4 => {
                    let p = left + up - up_left;
                    let pa = (p - left).abs();
                    let pb = (p - up).abs();
                    let pc = (p - up_left).abs();
                    let pred = if pa <= pb && pa <= pc { left } else if pb <= pc { up } else { up_left };
                    (f + pred) & 0xFF
                }
                _ => return Err(format!("Unknown PNG filter type: {}", filter)),
            };
            recon.push(val as u8);
        }

        // Downscale 16-bit to 8-bit by taking MSB, then extract RGB pixels
        match (color_type, bit_depth) {
            (0, 8) => for &g in &recon { pixels.push([g, g, g]); },
            (0, 16) => for pair in recon.chunks(2) { let g = pair[0]; pixels.push([g, g, g]); },
            (2, 8) => for c in recon.chunks(3) { pixels.push([c[0], c[1], c[2]]); },
            (2, 16) => for c in recon.chunks(6) { pixels.push([c[0], c[2], c[4]]); },
            (3, _) => for &idx in &recon { if let Some(&c) = palette.get(idx as usize) { pixels.push(c); } },
            (4, 8) => for pair in recon.chunks(2) { pixels.push([pair[0], pair[0], pair[0]]); },
            (4, 16) => for q in recon.chunks(4) { pixels.push([q[0], q[0], q[0]]); },
            (6, 8) => for c in recon.chunks(4) { pixels.push([c[0], c[1], c[2]]); },
            (6, 16) => for c in recon.chunks(8) { pixels.push([c[0], c[2], c[4]]); },
            _ => unreachable!(),
        }

        prev_row = recon;
    }

    Ok(pixels)
}

fn load_jpeg(path: &Path) -> Result<Vec<Rgb>, String> {
    let file = fs::File::open(path).map_err(|e| format!("Cannot open {}: {}", path.display(), e))?;
    let mut decoder =
        jpeg_decoder::Decoder::new(BufReader::new(file));
    let pixels = decoder
        .decode()
        .map_err(|e| format!("JPEG decode error: {}", e))?;
    Ok(pixels.chunks(3).map(|c| [c[0], c[1], c[2]]).collect())
}

fn load_image(path: &Path) -> Result<Vec<Rgb>, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    match ext.as_str() {
        "png" => load_png(path),
        "jpg" | "jpeg" => load_jpeg(path),
        _ => Err(format!("Unsupported format: {}", ext)),
    }
}

fn sample_pixels(pixels: &[Rgb]) -> Vec<Rgb> {
    if pixels.len() <= MAX_SAMPLES {
        pixels.to_vec()
    } else {
        let step = pixels.len() / MAX_SAMPLES;
        (0..pixels.len())
            .step_by(step)
            .map(|i| pixels[i])
            .collect()
    }
}

// ---- Color utilities ----

fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;

    let h = if delta == 0.0 {
        0.0
    } else if max == rf {
        60.0 * (((gf - bf) / delta) % 6.0)
    } else if max == gf {
        60.0 * (((bf - rf) / delta) + 2.0)
    } else {
        60.0 * (((rf - gf) / delta) + 4.0)
    };
    let h = if h < 0.0 { h + 360.0 } else { h };

    let s = if max == 0.0 { 0.0 } else { delta / max };
    let v = max;

    (h, s, v)
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(rgb: &Rgb) -> f32 {
    let r = srgb_to_linear(rgb[0] as f32 / 255.0);
    let g = srgb_to_linear(rgb[1] as f32 / 255.0);
    let b = srgb_to_linear(rgb[2] as f32 / 255.0);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn contrast_ratio(l1: f32, l2: f32) -> f32 {
    let lighter = l1.max(l2);
    let darker = l1.min(l2);
    (lighter + 0.05) / (darker + 0.05)
}

fn blend(a: &Rgb, b: &Rgb, t: f32) -> Rgb {
    [
        (a[0] as f32 * (1.0 - t) + b[0] as f32 * t).round() as u8,
        (a[1] as f32 * (1.0 - t) + b[1] as f32 * t).round() as u8,
        (a[2] as f32 * (1.0 - t) + b[2] as f32 * t).round() as u8,
    ]
}

fn brighten(c: &Rgb, amount: f32) -> Rgb {
    [
        (c[0] as f32 + (255.0 - c[0] as f32) * amount).round().min(255.0) as u8,
        (c[1] as f32 + (255.0 - c[1] as f32) * amount).round().min(255.0) as u8,
        (c[2] as f32 + (255.0 - c[2] as f32) * amount).round().min(255.0) as u8,
    ]
}

fn darken(c: &Rgb, amount: f32) -> Rgb {
    [
        (c[0] as f32 * (1.0 - amount)).round() as u8,
        (c[1] as f32 * (1.0 - amount)).round() as u8,
        (c[2] as f32 * (1.0 - amount)).round() as u8,
    ]
}

fn avg_color(pixels: &[Rgb]) -> Rgb {
    if pixels.is_empty() {
        return [0, 0, 0];
    }
    let (mut sr, mut sg, mut sb) = (0u64, 0u64, 0u64);
    for p in pixels {
        sr += p[0] as u64;
        sg += p[1] as u64;
        sb += p[2] as u64;
    }
    let n = pixels.len() as u64;
    [(sr / n) as u8, (sg / n) as u8, (sb / n) as u8]
}

fn is_dark_theme(pixels: &[Rgb]) -> bool {
    let avg_lum: f32 = pixels.iter().map(relative_luminance).sum::<f32>() / pixels.len() as f32;
    avg_lum < 0.3
}

// ---- HSV hue-histogram palette ----

fn hue_bucket(h: f32) -> usize {
    if !(30.0..330.0).contains(&h) {
        0 // red
    } else if h < 90.0 {
        1 // yellow
    } else if h < 150.0 {
        2 // green
    } else if h < 210.0 {
        3 // cyan
    } else if h < 270.0 {
        4 // blue
    } else {
        5 // magenta
    }
}

fn palette_hsv(pixels: &[Rgb], theme_mode: ThemeMode) -> Colors {
    let dark_bg = match theme_mode {
        ThemeMode::Auto => is_dark_theme(pixels),
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
    };

    let mut buckets: [[f32; 4]; 6] = [[0.0; 4]; 6];
    let mut darks: Vec<Rgb> = Vec::new();
    let mut lights: Vec<Rgb> = Vec::new();

    for &p in pixels {
        let (h, s, v) = rgb_to_hsv(p[0], p[1], p[2]);
        if v < 0.15 {
            darks.push(p);
        } else if v > 0.85 && s < 0.25 {
            lights.push(p);
        } else if s > 0.05 {
            let idx = hue_bucket(h);
            let w = s * v;
            buckets[idx][0] += p[0] as f32 * w;
            buckets[idx][1] += p[1] as f32 * w;
            buckets[idx][2] += p[2] as f32 * w;
            buckets[idx][3] += w;
        }
    }

    let darkest = avg_color(&darks);
    let lightest = avg_color(&lights);

    let mut colors = if dark_bg {
        Colors {
            bg: if darks.is_empty() { [0x10, 0x10, 0x10] } else { darkest },
            fg: if lights.is_empty() { [0xE0, 0xE0, 0xE0] } else { lightest },
            cols: ANSI_DEFAULTS,
        }
    } else {
        Colors {
            bg: if lights.is_empty() { [0xF0, 0xF0, 0xF0] } else { lightest },
            fg: if darks.is_empty() { [0x20, 0x20, 0x20] } else { darkest },
            cols: ANSI_DEFAULTS,
        }
    };

    colors.cols[0] = if dark_bg { darkest } else { lightest };
    colors.cols[7] = if dark_bg { lightest } else { darkest };
    colors.cols[8] = blend(&colors.cols[0], &colors.cols[7], 0.5);
    colors.cols[15] = colors.cols[7];

    for (i, bucket) in buckets.iter().enumerate() {
        if bucket[3] > 0.0 {
            let c: Rgb = [
                (bucket[0] / bucket[3]) as u8,
                (bucket[1] / bucket[3]) as u8,
                (bucket[2] / bucket[3]) as u8,
            ];
            colors.cols[i + 1] = c;
            colors.cols[i + 9] = brighten(&c, 0.35);
        }
    }

    colors
}

// ---- Contrast checking ----

fn adjust_for_contrast(c: Rgb, bg_lum: f32, min_ratio: f32) -> Rgb {
    if contrast_ratio(relative_luminance(&c), bg_lum) >= min_ratio {
        return c;
    }
    // Try both directions fully, pick the better final ratio
    let mut c_up = c;
    let mut r_up = 0.0;
    for _ in 0..40 {
        r_up = contrast_ratio(relative_luminance(&c_up), bg_lum);
        if r_up >= min_ratio {
            break;
        }
        c_up = brighten(&c_up, 0.06);
    }
    let mut c_down = c;
    let mut r_down = 0.0;
    for _ in 0..40 {
        r_down = contrast_ratio(relative_luminance(&c_down), bg_lum);
        if r_down >= min_ratio {
            break;
        }
        c_down = darken(&c_down, 0.06);
    }
    if r_up >= r_down {
        c_up
    } else {
        c_down
    }
}

fn ensure_contrast(colors: &mut Colors) {
    let bg_lum = relative_luminance(&colors.bg);
    let min_ratio = 4.5;

    for slot in 0..16 {
        colors.cols[slot] = adjust_for_contrast(colors.cols[slot], bg_lum, min_ratio);
    }
    colors.fg = adjust_for_contrast(colors.fg, bg_lum, min_ratio);
}

// ---- Template rendering ----

fn hex_color(rgb: &Rgb) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

fn render_template(template: &str, colors: &Colors, wallpaper: &str) -> String {
    let mut result = String::new();
    let mut rest = template;

    while let Some(start) = rest.find("{{") {
        result.push_str(&rest[..start]);
        rest = &rest[start + 2..];

        if let Some(end) = rest.find("}}") {
            let var_part = &rest[..end];
            rest = &rest[end + 2..];

            let (varname, strip_hash) = var_part
                .strip_suffix("[1:]")
                .map(|s| (s, true))
                .unwrap_or((var_part, false));

            let hex = match varname.trim() {
                "wallpaper" => wallpaper.to_string(),
                "bg" | "background" => hex_color(&colors.bg),
                "fg" | "foreground" => hex_color(&colors.fg),
                name if name.starts_with("color") => {
                    if let Ok(n) = name[5..].parse::<usize>() {
                        if n < 16 {
                            hex_color(&colors.cols[n])
                        } else {
                            format!("{{{{{}}}}}", var_part)
                        }
                    } else {
                        format!("{{{{{}}}}}", var_part)
                    }
                }
                _ => format!("{{{{{}}}}}", var_part),
            };

            result.push_str(if strip_hash { &hex[1..] } else { &hex });
        } else {
            result.push_str("{{");
            break;
        }
    }
    result.push_str(rest);
    result
}

// ---- Config parsing ----

fn expand_path(s: &str) -> PathBuf {
    let s = s.trim();
    if s.starts_with('~') {
        if let Ok(home) = env::var("HOME") {
            PathBuf::from(s.replacen('~', &home, 1))
        } else {
            PathBuf::from(s)
        }
    } else {
        PathBuf::from(s)
    }
}

fn parse_config_str(content: &str, config_dir: &Path) -> Result<Config, String> {
    let mut templates: Vec<TemplateMapping> = Vec::new();
    let mut section = "";

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }

        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = &trimmed[1..trimmed.len() - 1];
            continue;
        }

        if section == "templates" {
            if let Some((src, dst)) = trimmed.split_once('=') {
                let source = config_dir.join(src.trim());
                let destination = expand_path(dst.trim());
                templates.push(TemplateMapping { source, destination });
            }
        }
    }

    if templates.is_empty() {
        return Err("No templates defined in config".into());
    }

    Ok(Config { templates })
}

fn parse_config(config_path: &Path) -> Result<Config, String> {
    let content =
        fs::read_to_string(config_path).map_err(|e| format!("Cannot read config: {}", e))?;
    let config_dir = config_path
        .parent()
        .unwrap_or_else(|| Path::new("."));
    parse_config_str(&content, config_dir)
}

// ---- Pipeline ----

fn format_palette(colors: &Colors) -> String {
    let mut out = String::new();
    out.push('\n');
    out.push_str("  ");
    for slot in 0..8 {
        let c = colors.cols[slot];
        out.push_str(&format!("\x1b[48;2;{};{};{}m  \x1b[0m", c[0], c[1], c[2]));
    }
    out.push('\n');
    out.push_str("  ");
    for slot in 8..16 {
        let c = colors.cols[slot];
        out.push_str(&format!("\x1b[48;2;{};{};{}m  \x1b[0m", c[0], c[1], c[2]));
    }
    out.push('\n');
    out.push('\n');
    out.push_str(&format!("  BG: {}  FG: {}\n", hex_color(&colors.bg), hex_color(&colors.fg)));
    out.push('\n');
    for (i, c) in colors.cols.iter().enumerate() {
        out.push_str(&format!("  {:>2}: {}  ", i, hex_color(c)));
        if i % 4 == 3 {
            out.push('\n');
        }
    }
    out.push('\n');
    out
}

fn apply_templates(templates: &[TemplateMapping], colors: &Colors, wallpaper: &str) -> Result<(), String> {
    for mapping in templates {
        let template_src = fs::read_to_string(&mapping.source)
            .map_err(|e| format!("Cannot read template {}: {}", mapping.source.display(), e))?;
        let rendered = render_template(&template_src, colors, wallpaper);

        if let Some(parent) = mapping.destination.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(&mapping.destination, rendered)
            .map_err(|e| format!("Cannot write to {}: {}", mapping.destination.display(), e))?;
        println!("  Wrote: {}", mapping.destination.display());
    }
    Ok(())
}

fn run_pipeline(wallpaper: &Path, config: &Config, theme_mode: ThemeMode) -> Result<(), String> {
    let pixels = load_image(wallpaper)?;
    let sampled = sample_pixels(&pixels);
    if sampled.is_empty() {
        return Err("No pixels extracted from image".into());
    }

    let mut colors = palette_hsv(&sampled, theme_mode);
    ensure_contrast(&mut colors);

    print!("{}", format_palette(&colors));

    let wallpaper_str = wallpaper.to_string_lossy();
    apply_templates(&config.templates, &colors, &wallpaper_str)?;

    Ok(())
}

// ---- Main ----

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn print_help() {
    println!(
        "walu {VERSION}
Usage: walu [OPTIONS] <wallpaper>

Generates a 16-color ANSI palette from an image and renders it
into application config templates.

Arguments:
  wallpaper    Path to PNG or JPEG image

Options:
  --light            Force a palette with a light background
  --dark             Force a palette with a dark background
  --auto             Detect light/dark from the image (default)
  --dry              Print palette without applying templates
  -h, --help         Show this help
  -V, --version      Show version

Config:
  ~/.config/walu/walu.ini    Template mappings
  WALU_CONFIG env var        Override config path"
    );
}

fn run_dry(wallpaper: &Path, theme_mode: ThemeMode) -> Result<(), String> {
    let pixels = load_image(wallpaper)?;
    let sampled = sample_pixels(&pixels);
    if sampled.is_empty() {
        return Err("No pixels extracted from image".into());
    }
    let mut colors = palette_hsv(&sampled, theme_mode);
    ensure_contrast(&mut colors);
    print!("{}", format_palette(&colors));
    Ok(())
}

fn main() -> Result<(), String> {
    let args: Vec<String> = env::args().collect();

    let mut dry = false;
    let mut theme_mode: Option<ThemeMode> = None;
    let mut wallpaper_arg: Option<&str> = None;

    for arg in &args[1..] {
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(());
            }
            "-V" | "--version" => {
                println!("walu {VERSION}");
                return Ok(());
            }
            "--dry" => dry = true,
            "--light" => {
                if theme_mode.is_some() {
                    return Err("Theme mode specified more than once".into());
                }
                theme_mode = Some(ThemeMode::Light);
            }
            "--dark" => {
                if theme_mode.is_some() {
                    return Err("Theme mode specified more than once".into());
                }
                theme_mode = Some(ThemeMode::Dark);
            }
            "--auto" => {
                if theme_mode.is_some() {
                    return Err("Theme mode specified more than once".into());
                }
                theme_mode = Some(ThemeMode::Auto);
            }
            s if s.starts_with('-') => {
                return Err(format!("Unknown option: {s}"));
            }
            _ => {
                if wallpaper_arg.is_some() {
                    return Err(format!("Unexpected argument: {arg}"));
                }
                wallpaper_arg = Some(arg);
            }
        }
    }

    let wallpaper_arg = wallpaper_arg.ok_or_else(|| {
        print_help();
        "Missing wallpaper argument".to_string()
    })?;

    let wallpaper = Path::new(wallpaper_arg);
    if !wallpaper.exists() {
        return Err(format!("File not found: {}", wallpaper_arg));
    }

    let theme_mode = theme_mode.unwrap_or(ThemeMode::Auto);

    if dry {
        return run_dry(wallpaper, theme_mode);
    }

    let config_path = env::var("WALU_CONFIG").ok().map(PathBuf::from).unwrap_or_else(|| {
        let home = env::var("HOME").unwrap_or_default();
        PathBuf::from(home).join(".config/walu/walu.ini")
    });

    let config = if config_path.exists() {
        parse_config(&config_path)?
    } else {
        return Err(format!("Config not found: {}", config_path.display()));
    };

    run_pipeline(wallpaper, &config, theme_mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_contrast_ok(colors: &Colors) {
        let bg_lum = relative_luminance(&colors.bg);
        for slot in 0..16 {
            let ratio = contrast_ratio(relative_luminance(&colors.cols[slot]), bg_lum);
            assert!(ratio >= 4.5, "slot {} ratio {:.2} < 4.5", slot, ratio);
        }
        let fg_ratio = contrast_ratio(relative_luminance(&colors.fg), bg_lum);
        assert!(fg_ratio >= 4.5, "fg ratio {:.2} < 4.5", fg_ratio);
    }

    #[test]
    fn palette_empty_pixels() {
        let mut colors = palette_hsv(&[], ThemeMode::Auto);
        ensure_contrast(&mut colors);
        all_contrast_ok(&colors);
    }

    #[test]
    fn palette_uniform_dark_bg() {
        let pixels: Vec<Rgb> = (0..500).map(|_| [0x18, 0x18, 0x20]).collect();
        let mut colors = palette_hsv(&pixels, ThemeMode::Auto);
        ensure_contrast(&mut colors);
        all_contrast_ok(&colors);
    }

    #[test]
    fn palette_uniform_light_bg() {
        let pixels: Vec<Rgb> = (0..500).map(|_| [0xF4, 0xF0, 0xE8]).collect();
        let mut colors = palette_hsv(&pixels, ThemeMode::Auto);
        ensure_contrast(&mut colors);
        all_contrast_ok(&colors);
    }

    #[test]
    fn palette_saturated_hues() {
        let hues: [Rgb; 6] = [
            [0xFF, 0x00, 0x00],
            [0xFF, 0xFF, 0x00],
            [0x00, 0xFF, 0x00],
            [0x00, 0xFF, 0xFF],
            [0x00, 0x00, 0xFF],
            [0xFF, 0x00, 0xFF],
        ];
        let mut pixels = Vec::new();
        for &h in &hues {
            for _ in 0..200 {
                pixels.push(h);
            }
        }
        let mut colors = palette_hsv(&pixels, ThemeMode::Auto);
        ensure_contrast(&mut colors);
        all_contrast_ok(&colors);
    }

    #[test]
    fn palette_dark_theme_swaps_bg_fg() {
        let pixels: Vec<Rgb> = (0..500).map(|_| [0x10, 0x10, 0x10]).collect();
        let dark = palette_hsv(&pixels, ThemeMode::Auto);
        assert!(relative_luminance(&dark.bg) < relative_luminance(&dark.fg));
        // light theme: uniform bright pixels → bg should be light, fg dark
        let bright: Vec<Rgb> = (0..500).map(|_| [0xF4, 0xF0, 0xE8]).collect();
        let light = palette_hsv(&bright, ThemeMode::Auto);
        assert!(relative_luminance(&light.bg) > relative_luminance(&light.fg));
    }

    #[test]
    fn palette_forced_light_overrides_dark_image() {
        let pixels: Vec<Rgb> = (0..500).map(|_| [0x10, 0x10, 0x10]).collect();
        let light = palette_hsv(&pixels, ThemeMode::Light);
        assert!(relative_luminance(&light.bg) > relative_luminance(&light.fg));
    }

    #[test]
    fn palette_forced_dark_overrides_light_image() {
        let pixels: Vec<Rgb> = (0..500).map(|_| [0xF4, 0xF0, 0xE8]).collect();
        let dark = palette_hsv(&pixels, ThemeMode::Dark);
        assert!(relative_luminance(&dark.bg) < relative_luminance(&dark.fg));
    }

    #[test]
    fn hue_bucket_boundaries() {
        assert_eq!(hue_bucket(0.0), 0);
        assert_eq!(hue_bucket(29.0), 0);
        assert_eq!(hue_bucket(30.0), 1);
        assert_eq!(hue_bucket(60.0), 1);
        assert_eq!(hue_bucket(120.0), 2);
        assert_eq!(hue_bucket(150.0), 3);
        assert_eq!(hue_bucket(180.0), 3);
        assert_eq!(hue_bucket(240.0), 4);
        assert_eq!(hue_bucket(270.0), 5);
        assert_eq!(hue_bucket(300.0), 5);
        assert_eq!(hue_bucket(330.0), 0);
        assert_eq!(hue_bucket(359.0), 0);
    }

    #[test]
    fn hex_color_format() {
        assert_eq!(hex_color(&[0x00, 0x00, 0x00]), "#000000");
        assert_eq!(hex_color(&[0xFF, 0xFF, 0xFF]), "#FFFFFF");
        assert_eq!(hex_color(&[0xAB, 0xCD, 0xEF]), "#ABCDEF");
    }

    #[test]
    fn render_template_variables() {
        let colors = Colors {
            bg: [0x10, 0x20, 0x30],
            fg: [0xA0, 0xB0, 0xC0],
            cols: [[0x00; 3]; 16],
        };
        let out = render_template("bg={{bg}} fg={{fg}}", &colors, "/w.png");
        assert_eq!(out, "bg=#102030 fg=#A0B0C0");
    }

    #[test]
    fn render_template_strip_hash() {
        let colors = Colors {
            bg: [0x10, 0x20, 0x30],
            fg: [0x00; 3],
            cols: [[0x00; 3]; 16],
        };
        let out = render_template("{{bg[1:]}}", &colors, "");
        assert_eq!(out, "102030");
    }

    #[test]
    fn render_template_wallpaper() {
        let colors = Colors {
            bg: [0x00; 3],
            fg: [0x00; 3],
            cols: [[0x00; 3]; 16],
        };
        let out = render_template("{{wallpaper}}", &colors, "/home/wall.png");
        assert_eq!(out, "/home/wall.png");
    }

    #[test]
    fn parse_config_basic() {
        let input = "[templates]\nsrc.txt = ~/out.txt\n";
        let dir = Path::new("/cfg");
        let config = parse_config_str(input, dir).unwrap();
        assert_eq!(config.templates.len(), 1);
        assert_eq!(config.templates[0].source, PathBuf::from("/cfg/src.txt"));
    }

    #[test]
    fn parse_config_multiple_templates() {
        let input = "[templates]\na.ini = ~/a\nb.ini = ~/b\n";
        let config = parse_config_str(input, Path::new("/d")).unwrap();
        assert_eq!(config.templates.len(), 2);
    }

    #[test]
    fn parse_config_skips_comments_and_blanks() {
        let input = "# top comment\n\n[templates]\n; inline comment\nsrc.txt = ~/out\n\n";
        let config = parse_config_str(input, Path::new("/d")).unwrap();
        assert_eq!(config.templates.len(), 1);
    }

    #[test]
    fn parse_config_ignores_other_sections() {
        let input = "[settings]\nfoo = bar\n[templates]\nsrc.txt = ~/out\n";
        let config = parse_config_str(input, Path::new("/d")).unwrap();
        assert_eq!(config.templates.len(), 1);
    }

    #[test]
    fn parse_config_no_templates_error() {
        let result = parse_config_str("[templates]\n", Path::new("/d"));
        assert!(result.is_err());
    }

    #[test]
    fn parse_config_no_section_error() {
        let result = parse_config_str("src.txt = ~/out\n", Path::new("/d"));
        assert!(result.is_err());
    }

    #[test]
    fn format_palette_contains_hex() {
        let colors = Colors {
            bg: [0x10, 0x20, 0x30],
            fg: [0xA0, 0xB0, 0xC0],
            cols: [[0x00; 3]; 16],
        };
        let out = format_palette(&colors);
        assert!(out.contains("BG: #102030"), "missing bg hex");
        assert!(out.contains("FG: #A0B0C0"), "missing fg hex");
    }

    #[test]
    fn format_palette_contains_color_slots() {
        let colors = Colors {
            bg: [0x00; 3],
            fg: [0x00; 3],
            cols: [[0x00; 3]; 16],
        };
        let out = format_palette(&colors);
        for i in 0..16 {
            assert!(out.contains(&format!("{:>2}: #000000", i)), "missing slot {}", i);
        }
    }
}
