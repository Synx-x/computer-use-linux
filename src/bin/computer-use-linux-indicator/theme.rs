//! The desktop's look, read from the files Ryoku Settings writes.
//!
//! The overlay keeps no style or colour choice of its own. It reads the
//! design (`lithic`, `material`, `adwaita`, `fluent`), the colour source (Ryoku's
//! own or the wallpaper's), light or dark, contrast and tint from
//! `$XDG_CONFIG_HOME/ryoku/{shell,matugen,theme}.json` and
//! `$XDG_CACHE_HOME/ryoku/colors.json`, and turns them into Lithic's colour roles
//! the way Ryoku's Lithic library does. The numbers come from
//! `theme_data.rs`, which `scripts/gen-overlay-theme.py` writes from Ryoku's
//! own token and style files.

use std::{
    env,
    path::{Path, PathBuf},
    time::SystemTime,
};

use serde_json::Value;
use tiny_skia::Color;

use crate::theme_data as data;

/// One colour, straight (non-premultiplied) RGBA in 0..1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    fn from_u32(value: u32) -> Self {
        let byte = |shift: u32| ((value >> shift) & 0xff) as f32 / 255.0;
        Self::new(byte(24), byte(16), byte(8), byte(0))
    }

    fn from_hex(text: &str) -> Option<Self> {
        let hex = text.trim().trim_start_matches('#');
        let value = match hex.len() {
            6 => u32::from_str_radix(hex, 16).ok()? << 8 | 0xff,
            8 => u32::from_str_radix(hex, 16).ok()?,
            _ => return None,
        };
        Some(Self::from_u32(value))
    }

    pub fn with_alpha(self, alpha: f32) -> Self {
        Self { a: self.a * alpha.clamp(0.0, 1.0), ..self }
    }

    pub fn color(self) -> Color {
        Color::from_rgba(self.r, self.g, self.b, self.a.clamp(0.0, 1.0)).unwrap_or(Color::BLACK)
    }

    fn mix(self, other: Self, amount: f32) -> Self {
        let lerp = |a: f32, b: f32| a + (b - a) * amount;
        Self::new(lerp(self.r, other.r), lerp(self.g, other.g), lerp(self.b, other.b), lerp(self.a, other.a))
    }

    fn luma(self) -> f32 {
        0.2126 * self.r + 0.7152 * self.g + 0.0722 * self.b
    }
}

/// Lithic's colour roles for one look.
#[derive(Debug, Clone, PartialEq)]
pub struct Palette {
    pub ground: Rgba,
    pub stone1: Rgba,
    pub stone2: Rgba,
    pub slab: Rgba,
    pub stone3: Rgba,
    pub stone4: Rgba,
    pub field: Rgba,
    pub vein: Rgba,
    pub edge: Rgba,
    pub fg: Rgba,
    pub fg2: Rgba,
    pub fg3: Rgba,
    pub sel: Rgba,
    pub on_sel: Rgba,
    pub gold: Rgba,
    pub on_gold: Rgba,
    pub jasper: Rgba,
    /// A chosen thing: the accent at a low alpha in Lithic, the secondary container in the round styles.
    pub container: Rgba,
    /// A surface that stands apart, for a snackbar or tooltip in the round styles.
    pub inverse: Rgba,
    pub on_inverse: Rgba,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Design {
    Lithic,
    Material,
    Adwaita,
    Fluent,
}

impl Design {
    fn parse(text: &str) -> Self {
        match text {
            "material" => Self::Material,
            "adwaita" => Self::Adwaita,
            "fluent" => Self::Fluent,
            _ => Self::Lithic,
        }
    }

    fn parts(self) -> &'static data::StyleParts {
        let name = match self {
            Self::Lithic => "lithic",
            Self::Material => "material",
            Self::Adwaita => "adwaita",
            Self::Fluent => "fluent",
        };
        data::STYLES.iter().find(|style| style.name == name).unwrap_or(&data::STYLES[0])
    }
}

/// Which surface of the overlay a part belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// A keycap.
    Key,
    /// The keycap panel and the status pill.
    Snackbar,
    /// The typing line.
    Tooltip,
}

/// Shape and paint of one part, resolved to colours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Resolved {
    /// Corner in px, or a cut when `cut` is set. `f32::MAX` means half the height.
    pub corner: f32,
    pub cut: bool,
    pub fill: Rgba,
    /// A fine line around the part, from the ink at a low alpha.
    pub line: Rgba,
    /// Drop, blur and strength of a shadow; zero strength means none.
    pub shadow: (f32, f32, f32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub design: Design,
    pub dark: bool,
    pub palette: Palette,
    /// Bumps on every change so that drawn panels know to redraw.
    pub generation: u32,
}

impl Theme {
    /// The accent: what marks a thing as on, chosen or pressed.
    pub fn accent(&self) -> Rgba {
        self.palette.sel
    }

    /// Readable ink on a fill: the palette's ink or its inverse, whichever contrasts more.
    pub fn ink_on(&self, fill: Rgba) -> Rgba {
        let base = self.palette.ground.mix(Rgba { a: 1.0, ..fill }, fill.a);
        let (ink, inverse) = (self.palette.fg, self.palette.on_inverse);
        if (ink.luma() - base.luma()).abs() >= (inverse.luma() - base.luma()).abs() {
            ink
        } else {
            inverse
        }
    }

    /// Shape and colours of a part under the desktop's style.
    pub fn part(&self, part: Part) -> Resolved {
        let style = self.design.parts();
        let spec = match part {
            Part::Key => &style.key,
            Part::Snackbar => &style.snackbar,
            Part::Tooltip => &style.tooltip,
        };
        let fill = self.paint(spec.paint);
        // Lithic rings what floats with a vein hairline. The round styles use a
        // fine line only where their tone steps are too close to read.
        let line = if style.cut {
            self.palette.vein
        } else {
            self.palette.fg.with_alpha(0.12)
        };
        Resolved {
            corner: if spec.corner >= 999.0 { f32::MAX } else { spec.corner },
            cut: style.cut,
            fill,
            line,
            shadow: spec.shadow,
        }
    }

    /// A paint from a style file: a role, a share of one (`fg@0.1`), `none`, or
    /// `dark|light` for a different choice in each mode.
    pub fn paint(&self, text: &str) -> Rgba {
        let choice = match text.split_once('|') {
            Some((dark, light)) => {
                if self.dark {
                    dark
                } else {
                    light
                }
            }
            None => text,
        };
        let (role, share) = match choice.split_once('@') {
            Some((role, share)) => (role, share.parse::<f32>().unwrap_or(1.0)),
            None => (choice, 1.0),
        };
        self.role(role).with_alpha(share)
    }

    fn role(&self, name: &str) -> Rgba {
        let p = &self.palette;
        match name {
            "ground" => p.ground,
            "stone1" => p.stone1,
            "stone2" => p.stone2,
            "slab" => p.slab,
            "stone3" => p.stone3,
            "stone4" => p.stone4,
            "field" => p.field,
            "vein" => p.vein,
            "edge" => p.edge,
            "fg" => p.fg,
            "fg2" => p.fg2,
            "fg3" => p.fg3,
            "sel" => p.sel,
            "gold" => p.gold,
            "container" => p.container,
            "inverse" => p.inverse,
            "none" => Rgba::new(0.0, 0.0, 0.0, 0.0),
            _ => p.stone4,
        }
    }
}

/// Where the desktop keeps its choice.
#[derive(Debug, Clone)]
pub struct Sources {
    pub shell: PathBuf,
    pub matugen: PathBuf,
    pub theme: PathBuf,
    pub colors: PathBuf,
}

impl Sources {
    pub fn desktop() -> Self {
        let home = env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let config = env::var_os("XDG_CONFIG_HOME")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        let cache = env::var_os("XDG_CACHE_HOME")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".cache"));
        Self {
            shell: config.join("ryoku/shell.json"),
            matugen: config.join("ryoku/matugen.json"),
            theme: config.join("ryoku/theme.json"),
            colors: cache.join("ryoku/colors.json"),
        }
    }

    /// Modification times of the four files, to notice a change.
    pub fn stamp(&self) -> [Option<SystemTime>; 4] {
        let mtime = |path: &Path| std::fs::metadata(path).and_then(|meta| meta.modified()).ok();
        [mtime(&self.shell), mtime(&self.matugen), mtime(&self.theme), mtime(&self.colors)]
    }
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// Reads the desktop's look. A missing or unreadable file gives the default:
/// Lithic on Ryoku's own colours, dark.
pub fn read(sources: &Sources, generation: u32) -> Theme {
    let shell = read_json(&sources.shell);
    let look = shell.as_ref().and_then(|value| value.get("theme"));
    let text = |key: &str| look.and_then(|look| look.get(key)).and_then(Value::as_str);
    // Three variables override the files for one run, as in Ryoku's own library:
    // `LITHIC_DESIGN`, `LITHIC_MODE` (`dark`, `light` or `follow`) and
    // `LITHIC_PALETTE_JSON` (a palette file). They exist for previews and tests.
    let forced = |name: &str| env::var(name).ok().filter(|value| !value.trim().is_empty());
    let forced_mode = forced("LITHIC_MODE");
    let forced_palette = forced("LITHIC_PALETTE_JSON").and_then(|path| read_json(Path::new(&path)));
    let design = Design::parse(
        forced("LITHIC_DESIGN").as_deref().unwrap_or_else(|| text("design").unwrap_or("lithic")),
    );
    let wallpaper_source = match forced_mode.as_deref() {
        Some("dark" | "light") => false,
        Some("follow") => true,
        _ => text("colours") == Some("wallpaper") || (forced_palette.is_some() && forced_mode.is_none()),
    };
    let high = text("contrast") == Some("high");
    let tint = match text("tint") {
        Some("low") => data::TINT_LOW,
        Some("medium") => data::TINT_MEDIUM,
        _ => 1.0,
    };
    let follow_wallpaper = read_json(&sources.theme)
        .and_then(|value| value.get("followWallpaper").and_then(Value::as_bool))
        .unwrap_or(true);
    let mode = match forced_mode.as_deref() {
        Some(mode @ ("dark" | "light")) => mode.to_string(),
        _ => read_json(&sources.matugen)
            .and_then(|value| value.get("mode").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| "smart".to_string()),
    };

    // A fixed scheme the reader named wins over the wallpaper's own palette.
    let roles = if wallpaper_source && forced_palette.is_some() {
        forced_palette
    } else if wallpaper_source && follow_wallpaper {
        shell
            .as_ref()
            .and_then(|value| value.get("themePalette"))
            .filter(|value| value.as_object().is_some_and(|map| !map.is_empty()))
            .cloned()
            .or_else(|| read_json(&sources.colors))
    } else {
        None
    };
    // Automatic and Sun follow the wallpaper palette's paper even on Ryoku's own
    // colours, so the palette is read for its lightness whichever source paints.
    let surface_luma = roles
        .clone()
        .or_else(|| read_json(&sources.colors))
        .as_ref()
        .and_then(|roles| role_color(roles, "surface").or_else(|| role_color(roles, "background")))
        .map(Rgba::luma);
    let dark = if wallpaper_source {
        surface_luma.is_none_or(|luma| luma <= 0.5)
    } else {
        match mode.as_str() {
            "dark" => true,
            "light" => false,
            _ => surface_luma.is_none_or(|luma| luma <= 0.5),
        }
    };

    let palette = match (&roles, design.parts().desktop_palette) {
        (Some(roles), true) => material_palette(roles, dark),
        (Some(roles), false) => lithic_dyed(roles, dark, high, tint),
        (None, _) => signature(dark, high),
    };
    Theme { design, dark, palette, generation }
}

fn role_color(roles: &Value, name: &str) -> Option<Rgba> {
    Rgba::from_hex(roles.get(name)?.as_str()?)
}

fn signature(dark: bool, high: bool) -> Palette {
    let sig = match (dark, high) {
        (true, false) => &data::SIGNATURE_DARK,
        (true, true) => &data::SIGNATURE_DARK_HIGH,
        (false, false) => &data::SIGNATURE_LIGHT,
        (false, true) => &data::SIGNATURE_LIGHT_HIGH,
    };
    let c = Rgba::from_u32;
    let sel = c(sig.sel);
    let container = sel.with_alpha(if dark { data::CONTAINER_ALPHA_DARK } else { data::CONTAINER_ALPHA_LIGHT });
    Palette {
        ground: c(sig.ground),
        stone1: c(sig.stone1),
        stone2: c(sig.stone2),
        slab: c(sig.slab),
        stone3: c(sig.stone3),
        stone4: c(sig.stone4),
        field: c(sig.field),
        vein: c(sig.vein),
        edge: c(sig.edge),
        fg: c(sig.fg),
        fg2: c(sig.fg2),
        fg3: c(sig.fg3),
        sel,
        on_sel: c(sig.on_sel),
        gold: c(sig.gold),
        on_gold: c(sig.on_gold),
        jasper: c(sig.jasper),
        container,
        inverse: c(sig.fg),
        on_inverse: c(sig.ground),
    }
}

/// The round styles take the wallpaper's Material roles as they are.
fn material_palette(roles: &Value, dark: bool) -> Palette {
    let fallback = signature(dark, false);
    let get = |name: &str, default: Rgba| role_color(roles, name).unwrap_or(default);
    let surface = get("surface", fallback.ground);
    let on_variant = get("onSurfaceVariant", fallback.fg2);
    Palette {
        ground: surface,
        stone1: get("surfaceContainerLow", fallback.stone1),
        stone2: surface,
        slab: surface,
        stone3: get("surfaceContainer", fallback.stone3),
        stone4: get("surfaceContainerHigh", fallback.stone4),
        field: get("surfaceContainerHighest", fallback.field),
        vein: get("outlineVariant", fallback.vein),
        edge: get("outline", fallback.edge),
        fg: get("onSurface", fallback.fg),
        fg2: on_variant,
        fg3: on_variant.mix(surface, 0.35),
        sel: get("primary", fallback.sel),
        on_sel: get("onPrimary", fallback.on_sel),
        gold: get("tertiary", fallback.gold),
        on_gold: get("onTertiary", fallback.on_gold),
        jasper: get("error", fallback.jasper),
        container: get("secondaryContainer", fallback.container),
        inverse: get("inverseSurface", fallback.inverse),
        on_inverse: get("inverseOnSurface", fallback.on_inverse),
    }
}

/// Lithic keeps its tone ladder and takes only hue and chroma from the wallpaper.
fn lithic_dyed(roles: &Value, dark: bool, high: bool, tint: f32) -> Palette {
    let tone = match (dark, high) {
        (true, false) => &data::TONE_DARK,
        (true, true) => &data::TONE_DARK_HIGH,
        (false, false) => &data::TONE_LIGHT,
        (false, true) => &data::TONE_LIGHT_HIGH,
    };
    let fallback = signature(dark, high);
    let hue_chroma = |name: &str| role_color(roles, name).map(|color| oklch(color)).map(|(_, c, h)| (h, c));
    let neutral = hue_chroma("surfaceVariant").or_else(|| hue_chroma("surface"));
    let neutral_hue = neutral.map_or(data::FALLBACK_NEUTRAL_HUE, |(hue, _)| hue);
    let ink_source = hue_chroma("onSurface");
    let ink_hue = ink_source.map_or(neutral_hue, |(hue, _)| hue);
    let primary = hue_chroma("primary");
    let gold_hue = primary.map_or(data::FALLBACK_GOLD_HUE, |(hue, _)| hue);
    let error_source = hue_chroma("error");
    let jasper_hue = error_source.map_or(data::FALLBACK_JASPER_HUE, |(hue, _)| hue);
    let cap = |source: Option<f32>, limit: f32| source.map_or(limit, |c| c.min(limit));
    let neutral_chroma = neutral.map(|(_, chroma)| chroma);
    let stone = |l: f32| dye(l, neutral_hue, cap(neutral_chroma, data::CHROMA_STONE * tint));
    let ground = dye(
        tone.ground,
        neutral_hue,
        cap(neutral_chroma, data::CHROMA_GROUND * data::BOOST_GROUND * tint),
    );
    let vein_of = |l: f32| dye(l, neutral_hue, cap(neutral_chroma, data::CHROMA_STONE * data::BOOST_VEIN * tint));
    let ink = |l: f32| dye(l, ink_hue, cap(ink_source.map(|(_, chroma)| chroma), data::CHROMA_INK));
    let gold_chroma = primary.map(|(_, chroma)| chroma);
    let gold = dye(tone.gold, gold_hue, cap(gold_chroma, data::CHROMA_GOLD * data::BOOST_GOLD));
    let sel = dye(tone.sel, gold_hue, cap(gold_chroma, data::CHROMA_SEL));
    let on_sel = dye(tone.on_sel, gold_hue, data::CHROMA_ON_SEL);
    let container =
        sel.with_alpha(if dark { data::CONTAINER_ALPHA_DARK } else { data::CONTAINER_ALPHA_LIGHT });
    Palette {
        ground,
        stone1: stone(tone.stone1),
        stone2: stone(tone.stone2),
        slab: stone(tone.slab),
        stone3: stone(tone.stone3),
        stone4: stone(tone.stone4),
        field: stone(tone.field),
        vein: vein_of(tone.vein),
        edge: vein_of(tone.edge),
        fg: ink(tone.fg),
        fg2: ink(tone.fg2),
        fg3: ink(tone.fg3),
        sel,
        on_sel,
        gold,
        on_gold: dye(tone.on_gold, gold_hue, data::CHROMA_ON_GOLD),
        jasper: dye(tone.jasper, jasper_hue, data::CHROMA_JASPER),
        container,
        inverse: fallback.fg,
        on_inverse: fallback.ground,
    }
}

// ---- OKLCH -----------------------------------------------------------------

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Lightness, chroma and hue (degrees) of a colour in OKLCH.
pub fn oklch(color: Rgba) -> (f32, f32, f32) {
    let (r, g, b) = (srgb_to_linear(color.r), srgb_to_linear(color.g), srgb_to_linear(color.b));
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let lightness = 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s;
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let b2 = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    let chroma = a.hypot(b2);
    let hue = b2.atan2(a).to_degrees().rem_euclid(360.0);
    (lightness, chroma, hue)
}

fn from_oklch(lightness: f32, chroma: f32, hue: f32) -> Option<Rgba> {
    let (sin, cos) = hue.to_radians().sin_cos();
    let (a, b) = (chroma * cos, chroma * sin);
    let l = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    let r = 4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s;
    let g = -1.268_438 * l + 2.609_757_4 * m - 0.341_319_4 * s;
    let bl = -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s;
    let inside = |c: f32| (-0.000_5..=1.000_5).contains(&c);
    if inside(r) && inside(g) && inside(bl) {
        Some(Rgba::new(
            linear_to_srgb(r.clamp(0.0, 1.0)),
            linear_to_srgb(g.clamp(0.0, 1.0)),
            linear_to_srgb(bl.clamp(0.0, 1.0)),
            1.0,
        ))
    } else {
        None
    }
}

/// A colour at this lightness and hue, with the chroma lowered until it fits sRGB.
fn dye(lightness: f32, hue: f32, chroma: f32) -> Rgba {
    let mut c = chroma.max(0.0);
    for _ in 0..24 {
        if let Some(color) = from_oklch(lightness, c, hue) {
            return color;
        }
        c *= 0.9;
    }
    from_oklch(lightness, 0.0, hue).unwrap_or(Rgba::new(lightness, lightness, lightness, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, body).unwrap();
        path
    }

    fn sources(dir: &Path, shell: &str, colors: Option<&str>) -> Sources {
        Sources {
            shell: write(dir, "shell.json", shell),
            matugen: write(dir, "matugen.json", r#"{"mode":"dark"}"#),
            theme: write(dir, "theme.json", r#"{"followWallpaper":true}"#),
            colors: colors.map_or_else(|| dir.join("none.json"), |body| write(dir, "colors.json", body)),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("cul-theme-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    const WALLPAPER: &str = r##"{"surface":"#14110f","surfaceVariant":"#4f4539","onSurface":"#ebe0d9",
        "primary":"#ffb68a","onPrimary":"#4f2500","error":"#ffb4ab","onSurfaceVariant":"#d3c4b4",
        "surfaceContainerLow":"#1d1b19","surfaceContainer":"#211f1d","surfaceContainerHigh":"#2b2927",
        "surfaceContainerHighest":"#363432","outline":"#9c8e80","outlineVariant":"#4f4539",
        "secondaryContainer":"#5a4332","inverseSurface":"#ebe0d9","inverseOnSurface":"#32302e"}"##;

    #[test]
    fn default_is_lithic_on_the_signature() {
        let dir = scratch("default");
        let theme = read(&sources(&dir, "{}", None), 0);
        assert_eq!(theme.design, Design::Lithic);
        assert!(theme.dark);
        // The signature's orange sun, from Ryoku's tokens.
        assert_eq!(theme.palette.sel, Rgba::from_hex("#ce5e32").unwrap());
        assert_eq!(theme.palette.ground, Rgba::from_hex("#0e0a07").unwrap());
    }

    #[test]
    fn ryoku_colours_ignore_the_wallpaper() {
        let dir = scratch("ryoku");
        let shell = r#"{"theme":{"design":"lithic","colours":"ryoku"}}"#;
        let theme = read(&sources(&dir, shell, Some(WALLPAPER)), 0);
        assert_eq!(theme.palette.sel, Rgba::from_hex("#ce5e32").unwrap());
    }

    #[test]
    fn lithic_on_the_wallpaper_keeps_the_ladder_and_takes_the_hue() {
        let dir = scratch("dye");
        let shell = r#"{"theme":{"design":"lithic","colours":"wallpaper"}}"#;
        let theme = read(&sources(&dir, shell, Some(WALLPAPER)), 0);
        let (l_ground, _, _) = oklch(theme.palette.ground);
        let (l_slab, _, _) = oklch(theme.palette.slab);
        assert!((l_ground - 0.15).abs() < 0.01, "ground keeps its lightness: {l_ground}");
        assert!((l_slab - 0.28).abs() < 0.01, "slab keeps its lightness: {l_slab}");
        // The accent takes the wallpaper's primary hue, not the signature orange.
        assert_ne!(theme.palette.sel, Rgba::from_hex("#ce5e32").unwrap());
        let (_, _, hue) = oklch(theme.palette.sel);
        let (_, _, want) = oklch(Rgba::from_hex("#ffb68a").unwrap());
        assert!((hue - want).abs() < 6.0, "accent hue {hue} against the wallpaper's {want}");
    }

    #[test]
    fn round_styles_take_the_matugen_roles_as_they_are() {
        let dir = scratch("material");
        let shell = r#"{"theme":{"design":"material","colours":"wallpaper"}}"#;
        let theme = read(&sources(&dir, shell, Some(WALLPAPER)), 0);
        assert_eq!(theme.design, Design::Material);
        assert_eq!(theme.palette.stone4, Rgba::from_hex("#2b2927").unwrap());
        assert_eq!(theme.palette.sel, Rgba::from_hex("#ffb68a").unwrap());
        assert_eq!(theme.palette.inverse, Rgba::from_hex("#ebe0d9").unwrap());
    }

    #[test]
    fn a_light_wallpaper_reads_as_light() {
        let dir = scratch("light");
        let shell = r#"{"theme":{"design":"lithic","colours":"wallpaper"}}"#;
        let light = WALLPAPER.replace("#14110f", "#fff8f5");
        let theme = read(&sources(&dir, shell, Some(&light)), 0);
        assert!(!theme.dark);
    }

    #[test]
    fn automatic_mode_follows_the_wallpaper_even_on_ryokus_own_colours() {
        let shell = r#"{"theme":{"design":"lithic","colours":"ryoku"}}"#;
        let light = WALLPAPER.replace("#14110f", "#fff8f5");
        for (mode, colors, want_dark) in [
            ("smart", WALLPAPER, true),
            ("smart", light.as_str(), false),
            ("sun", light.as_str(), false),
            ("dark", light.as_str(), true),
            ("light", WALLPAPER, false),
        ] {
            let dir = scratch(&format!("auto-{mode}-{want_dark}"));
            let s = sources(&dir, shell, Some(colors));
            write(&dir, "matugen.json", &format!(r#"{{"mode":"{mode}"}}"#));
            let theme = read(&s, 0);
            assert_eq!(theme.dark, want_dark, "{mode} over a {} wallpaper", if colors == WALLPAPER { "dark" } else { "light" });
            // Ryoku's own colours stay the signature either way.
            assert_eq!(theme.palette.sel, Rgba::from_hex("#ce5e32").unwrap());
        }
    }

    #[test]
    fn paints_resolve_roles_shares_and_mode_pairs() {
        let dir = scratch("paint");
        let theme = read(&sources(&dir, "{}", None), 0);
        assert_eq!(theme.paint("field"), theme.palette.field);
        assert_eq!(theme.paint("stone4|ground"), theme.palette.stone4);
        assert!((theme.paint("fg@0.1").a - 0.1).abs() < 1e-6);
        assert_eq!(theme.paint("none").a, 0.0);
    }

    #[test]
    fn stamp_changes_when_a_file_changes() {
        let dir = scratch("stamp");
        let s = sources(&dir, "{}", None);
        let before = s.stamp();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&s.shell, r#"{"theme":{"design":"fluent"}}"#).unwrap();
        assert_ne!(before, s.stamp());
        assert_eq!(read(&s, 1).design, Design::Fluent);
    }

    #[test]
    fn oklch_round_trips() {
        for hex in ["#ce5e32", "#0e0a07", "#ebe0d9", "#7ab8a0"] {
            let color = Rgba::from_hex(hex).unwrap();
            let (l, c, h) = oklch(color);
            let back = from_oklch(l, c, h).unwrap();
            assert!((back.r - color.r).abs() < 0.01 && (back.g - color.g).abs() < 0.01 && (back.b - color.b).abs() < 0.01, "{hex}");
        }
    }

    #[test]
    fn generated_signature_matches_ryokus_tokens_when_they_are_installed() {
        let tokens = env::var_os("HOME")
            .map(|home| PathBuf::from(home).join(".local/share/ryoku/vault/wiki/styles/lithic/tokens.json"))
            .and_then(|path| read_json(&path));
        let Some(tokens) = tokens else { return };
        let dark = &tokens["signature"]["dark"];
        assert_eq!(signature(true, false).sel, Rgba::from_hex(dark["sel"].as_str().unwrap()).unwrap());
        assert_eq!(signature(true, false).stone2, Rgba::from_hex(dark["stone2"].as_str().unwrap()).unwrap());
    }

    /// Prints the palette for the current LITHIC_* environment, to compare with Ryoku's own QML module.
    #[test]
    #[ignore = "a manual comparison against Ryoku's Lithic module"]
    fn print_palette_for_comparison() {
        let theme = read(&Sources::desktop(), 0);
        let hex = |c: Rgba| format!("#{:02x}{:02x}{:02x}", (c.r * 255.0).round() as u8, (c.g * 255.0).round() as u8, (c.b * 255.0).round() as u8);
        let p = &theme.palette;
        for (name, color) in [("ground", p.ground), ("stone1", p.stone1), ("stone2", p.stone2), ("slab", p.slab), ("stone3", p.stone3),
            ("stone4", p.stone4), ("field", p.field), ("vein", p.vein), ("edge", p.edge), ("fg", p.fg), ("fg2", p.fg2),
            ("fg3", p.fg3), ("sel", p.sel), ("onSel", p.on_sel), ("gold", p.gold), ("onGold", p.on_gold), ("jasper", p.jasper)] {
            println!("ROLE {name} {}", hex(color));
        }
    }
}
