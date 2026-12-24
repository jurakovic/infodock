//! The resolved bar theme (INTERNALS.md, Theme and skins): theme defaults, user settings and the OS
//! appearance combined into the values all bar drawing reads.

use super::skins::SkinSpec;
use crate::config::model::{
    BackgroundColorMode, InactiveMode, LIGHT_BAR_BACKGROUND, LIGHT_SENSOR_TEXT, Material, Settings,
    ThemeDefaults, ThemeId,
};
use crate::platform::{Color, Font, OsAppearance, RectF, SizeF};

/// How inactive sensors draw their icon or graphic.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Inactive {
    /// Drawn with this opacity (0–1).
    Opacity(f32),
    /// Tinted with this color.
    Colorize(Color),
}

/// The colors that say how something is doing: how much charge a battery has left, how close to
/// full a Dynamic meter is. They are Fluent's status colors (success, caution, critical) for a
/// dark and for a light background, the light caution a little darker, so that each has a
/// contrast of 3:1 or more with the themes' own bar colors, opaque, also through the empty part
/// of the Battery's icon. Over a translucent bar it depends on what is behind it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StatusColors {
    pub good: Color,
    pub caution: Color,
    pub critical: Color,
}

impl StatusColors {
    pub const ON_DARK: Self = Self {
        good: Color::rgba(0x6C, 0xCB, 0x5F, 1.0),
        caution: Color::rgba(0xFC, 0xE1, 0x00, 1.0),
        critical: Color::rgba(0xFF, 0x99, 0xA4, 1.0),
    };
    pub const ON_LIGHT: Self = Self {
        good: Color::rgba(0x0F, 0x7B, 0x0F, 1.0),
        caution: Color::rgba(0x9A, 0x5A, 0x00, 1.0),
        critical: Color::rgba(0xC4, 0x2B, 0x1C, 1.0),
    };

    /// The set to use beside text in `text`: light text means a dark bar.
    pub fn beside(text: Color) -> Self {
        if text.black_or_white() == Color::BLACK {
            Self::ON_DARK
        } else {
            Self::ON_LIGHT
        }
    }
}

/// The step of the spacing grid, logical px: the theme's own spaces are whole steps. A step is
/// whole physical px at every scale Windows offers, which go up by 25 %, so such a space moves
/// nothing off a whole px: the first sensor starts on one, as the bar does, and so does what a
/// popup shows, as the bubble does: the shadow and the pointer beside it, which are not on the
/// grid, take whole physical px.
pub const GRID: f32 = 4.0;

/// How opaque a graph's columns are unless its settings say otherwise, percent: those of a graph
/// with one series, the faintest there are.
pub const GRAPH_OPACITY: u32 = 55;
/// The contrast WCAG asks of graphics, and of text.
const GRAPHICS_CONTRAST: f32 = 3.0;
const TEXT_CONTRAST: f32 = 4.5;

/// What Standard means for the parts of a graph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GraphColors {
    /// The columns of a graph's only series, or of a dual graph's top one: the accent color,
    /// made lighter or darker where it would not show on the bar at [`GRAPH_OPACITY`].
    pub first: Color,
    /// The columns of a dual graph's bottom series: the sensor text color, which shows on the
    /// bar because the text does, and from which most accent colors differ in lightness too.
    pub second: Color,
    /// The grid: the sensor text color, neutral behind either series.
    pub grid: Color,
    /// The background, when it shows: black under light sensor text, white under dark, so that
    /// the other colors show on it as they do on a bar the text suits.
    pub background: Color,
}

impl GraphColors {
    fn of(accent: Color, text: Color, bar: Color) -> Self {
        let opacity = GRAPH_OPACITY as f32 / 100.0;
        Self {
            first: accent.standing_out(bar, opacity, GRAPHICS_CONTRAST),
            second: text,
            grid: text,
            background: text.black_or_white(),
        }
    }
}

/// The band behind the one row, or sensor, that is meant among others: their text color, faint,
/// over their `background`, opaque. Only the band says which it is, so it is as strong as gives
/// it a contrast of 3:1 with the background; less where the text on it would fall under 4.5:1,
/// but never too faint to see.
fn marking_band(text: Color, background: Color) -> Color {
    const FAINTEST: u32 = 15;
    let band = |percent: u32| text.with_alpha(percent as f32 / 100.0);
    let readable = |percent: &u32| text.contrast(band(*percent).over(background)) >= TEXT_CONTRAST;
    let mut percent = FAINTEST;
    for stronger in (FAINTEST..=100).take_while(readable) {
        percent = stronger;
        if band(percent).over(background).contrast(background) >= GRAPHICS_CONTRAST {
            break;
        }
    }
    band(percent)
}

/// How strong a sensor is drawn while it is pressed, 0–1. The press has to show against how the
/// sensor looked before, and the sensor against the bar, where it stays while it is dragged; so
/// its text goes halfway, in contrast, from its color to the bar's `background`, opaque.
fn pressed_opacity(text: Color, background: Color) -> f32 {
    let halfway = |strength: &f32| {
        let drawn = text.with_alpha(*strength).over(background);
        text.contrast(drawn) >= drawn.contrast(background)
    };
    (0..=100).rev().map(percent).find(halfway).unwrap_or(1.0)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub id: ThemeId,
    /// Logical px.
    pub bar_height: u32,
    /// The strip the sensors draw in, logical px: its top and its height, the bar's less the
    /// space above and below (`bar.sensorPadding`). Icons are sized to its height.
    pub sensor_top: f32,
    pub sensor_height: u32,
    /// Tint with the configured opacity as alpha.
    pub bar_background: Color,
    /// The classic bar's skin, drawn with `bar_background`'s alpha; `None` on the
    /// modern bar, which fills its background.
    pub skin: Option<SkinSpec>,
    /// 1 px line on the edge facing the screen center (modern only).
    pub hairline: Option<Color>,
    pub material: Material,
    /// The space at the bar's ends and between a hint or popup and the monitor's edges, so that
    /// one with no room to be centered on a docked bar's first or last sensor lines up with it.
    /// It is twice as far as a popup's shadow reaches, so that shows whole, with room beside it.
    pub pad: f32,
    /// The space between sensors.
    pub gap: f32,
    pub sensor_text: Color,
    /// Behind the sensor that takes what is dragged over it.
    pub drop_target: Color,
    /// The opacity of a pressed sensor.
    pub pressed: f32,
    /// The status colors that suit the sensor text.
    pub status: StatusColors,
    pub graph: GraphColors,
    pub sensor_font: Font,
    pub small_size: f32,
    /// The day and the clock: the largest step of Windows' type ramp whose line, 24 px, fits in
    /// both themes' bars.
    pub large_size: f32,
    /// Background with the configured opacity as alpha.
    pub popup_background: Color,
    pub popup_text: Color,
    /// Weekends in the calendar, the line under a menu's title: the accent color, made lighter
    /// or darker where text in it would not read on the popup, unless the user set another.
    pub popup_strong_text: Color,
    /// Behind the row the pointer or the keyboard is on.
    pub popup_highlight: Color,
    pub popup_font: Font,
    pub popup_font_size: f32,
    pub popup_radius: f32,
    /// The space around a hint's text in its bubble: at each side, and above and below, where a
    /// step less looks as wide, since a line of text has some space of its own there.
    pub hint_pad: SizeF,
    /// The space around a popup's content in its bubble, on every side. It is no less than the
    /// corners' radius, so a band across a whole row stays as far from them as from the sides.
    pub popup_pad: f32,
    pub popup_shadow: bool,
    /// Focus ring and drop placer.
    pub accent: Color,
    pub inactive: Inactive,
}

/// A configured `#RRGGBB`, or `fallback` if it does not parse (settings are sanitized on load).
fn color(hex: &str, fallback: Color) -> Color {
    Color::from_hex(hex).unwrap_or(fallback)
}

fn percent(value: u32) -> f32 {
    value.min(100) as f32 / 100.0
}

impl Theme {
    /// The top and bottom of what a sensor draws beside its text, or alone, in its `rect`: a
    /// step of the grid from the bar's edges. The space the user keeps above and below the
    /// sensors counts toward it, and a larger one is all there is.
    pub fn graphic(&self, rect: RectF) -> (f32, f32) {
        let space = (GRID - self.sensor_top).max(0.0);
        (rect.top + space, rect.bottom - space)
    }

    pub fn resolve(s: &Settings, os: OsAppearance) -> Self {
        let d = ThemeDefaults::of(s.theme);
        let modern = s.theme == ThemeId::Modern;
        let custom_background =
            s.background.color_mode == BackgroundColorMode::Custom && s.background.color.is_some();
        // The light look follows `colorScheme`.
        let light = s.light_bar(os.dark);

        let theme_background = if light {
            color(LIGHT_BAR_BACKGROUND, Color::WHITE)
        } else {
            color(&d.background_color, Color::BLACK)
        };
        let background = match (s.background.color_mode, &s.background.color) {
            (BackgroundColorMode::Custom, Some(c)) => color(c, theme_background),
            _ => theme_background,
        };
        let white = Color::WHITE;
        let sensor_text = if light {
            color(LIGHT_SENSOR_TEXT, Color::BLACK)
        } else {
            color(&s.sensors.text_color, white)
        };
        let hairline = modern.then(|| {
            if light {
                Color::rgba(0, 0, 0, 0.08)
            } else {
                Color::rgba(255, 255, 255, 0.08)
            }
        });
        let material = if os.transparency {
            s.background.material.unwrap_or(d.background_material)
        } else {
            Material::None
        };
        let popup_background = color(
            s.popups
                .background
                .as_deref()
                .unwrap_or(&d.popup_background),
            Color::BLACK,
        );
        let popup_text = color(&s.popups.text_color, white);
        let accent_text = os.accent.standing_out(popup_background, 1.0, TEXT_CONTRAST);
        let popup_strong_text = s
            .popups
            .strong_text_color
            .as_deref()
            .map_or(accent_text, |c| color(c, accent_text));

        let skin = (!modern).then(|| SkinSpec {
            id: s.classic.skin.clone(),
            custom_image: s.classic.custom_skin.clone(),
            base: background,
            tint: custom_background.then_some(background),
        });

        let bar_height = s.bar_height();
        // The space above and below the sensors leaves them at least this much.
        const MIN_SENSOR_HEIGHT: u32 = 12;
        let padding = s
            .bar
            .sensor_padding
            .min(bar_height.saturating_sub(MIN_SENSOR_HEIGHT) / 2);
        Self {
            id: s.theme,
            bar_height,
            sensor_top: padding as f32,
            sensor_height: bar_height - 2 * padding,
            // The opacity applies with transparency effects off too, only without the material
            // behind it.
            bar_background: background.with_alpha(percent(
                s.background.opacity.unwrap_or(d.background_opacity),
            )),
            skin,
            hairline,
            material,
            pad: 3.0 * GRID,
            gap: s.sensor_spacing as f32,
            sensor_text,
            drop_target: marking_band(sensor_text, background),
            pressed: pressed_opacity(sensor_text, background),
            status: StatusColors::beside(sensor_text),
            graph: GraphColors::of(os.accent, sensor_text, background),
            sensor_font: Font::new(
                s.sensors.font.as_deref().unwrap_or(&d.sensor_font),
                s.sensors.font_style.unwrap_or(d.sensor_font_style),
            ),
            small_size: if modern { 10.0 } else { 9.0 },
            large_size: 18.0,
            popup_background: popup_background
                .with_alpha(percent(s.popups.opacity.unwrap_or(d.popup_opacity))),
            popup_text,
            popup_highlight: marking_band(popup_text, popup_background),
            popup_strong_text,
            popup_font: Font::new(
                s.popups.font.as_deref().unwrap_or(&d.popup_font),
                s.popups.font_style.unwrap_or(d.popup_font_style),
            ),
            popup_font_size: s.popups.font_size as f32,
            popup_radius: if modern { 8.0 } else { 6.0 },
            hint_pad: SizeF::new(3.0 * GRID, 2.0 * GRID),
            popup_pad: 2.0 * GRID,
            popup_shadow: s.popups.shadow,
            accent: os.accent,
            inactive: match s.sensors.inactive_mode {
                InactiveMode::Opacity => Inactive::Opacity(percent(s.sensors.inactive_opacity)),
                InactiveMode::Colorize => Inactive::Colorize(color(
                    &s.sensors.inactive_color,
                    Color::rgba(0x55, 0x55, 0x55, 1.0),
                )),
            },
        }
    }

    /// Whether the bar's background is dark: white stands out on it more than black does
    /// (relative luminance under 0.18), so a material with a light and a dark look takes the
    /// dark one.
    pub fn dark_backdrop(&self) -> bool {
        self.bar_background.luminance() < 0.18
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::model::FontStyle;

    const ACCENT: Color = Color::rgba(0x00, 0x78, 0xD4, 1.0);
    const DARK: OsAppearance = OsAppearance {
        dark: true,
        transparency: true,
        accent: ACCENT,
        animations: true,
    };
    const LIGHT: OsAppearance = OsAppearance {
        dark: false,
        transparency: true,
        accent: ACCENT,
        animations: true,
    };

    fn hex(s: &str) -> Color {
        Color::from_hex(s).expect("valid color")
    }

    #[test]
    fn modern_defaults() {
        let t = Theme::resolve(&Settings::modern(), DARK);
        assert_eq!(t.bar_height, 28);
        assert_eq!(t.bar_background, hex("#1C1C1F").with_alpha(0.5));
        assert_eq!(t.hairline, Some(Color::rgba(255, 255, 255, 0.08)));
        assert_eq!(t.material, Material::Acrylic);
        assert_eq!(t.sensor_text, hex("#FFFFFF"));
        assert_eq!(
            t.sensor_font,
            Font::new("Segoe UI Variable Text", FontStyle::Semibold)
        );
        assert_eq!(t.sensor_font.weight, 600);
        assert_eq!(t.small_size, 10.0);
        assert_eq!(t.popup_background, hex("#202024").with_alpha(0.92));
        assert_eq!(t.popup_radius, 8.0);
        assert_eq!((t.pad, t.gap), (12.0, 1.0));
        assert_eq!(t.accent, ACCENT);
        assert_eq!(t.inactive, Inactive::Opacity(0.78));
    }

    #[test]
    fn classic_defaults() {
        let s = Settings {
            theme: ThemeId::Classic,
            ..Settings::default()
        };
        let t = Theme::resolve(&s, DARK);
        assert_eq!(t.bar_height, 25);
        assert_eq!(t.bar_background, hex("#2A2A2E").with_alpha(0.5));
        assert_eq!(t.sensor_font.family, "Arial");
        assert_eq!(t.sensor_font.weight, 700);
        assert_eq!(t.small_size, 9.0);
        assert_eq!((t.pad, t.gap), (12.0, 1.0));
        assert_eq!(t.popup_background, hex("#000000").with_alpha(0.78));
        assert_eq!(t.popup_radius, 6.0);
        assert_eq!(t.hairline, None);
        assert_eq!(t.material, Material::None);
        assert_eq!(
            t.skin,
            Some(SkinSpec {
                id: "glass".into(),
                custom_image: String::new(),
                base: hex("#2A2A2E"),
                tint: None,
            })
        );
        assert_eq!(Theme::resolve(&Settings::modern(), DARK).skin, None);
    }

    #[test]
    fn the_spaces_are_whole_px_at_every_scale_windows_offers() {
        for settings in [Settings::modern(), Settings::default()] {
            let t = Theme::resolve(&settings, DARK);
            for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5, 3.0, 3.5] {
                for space in [t.pad, t.hint_pad.width, t.hint_pad.height, t.popup_pad] {
                    assert_eq!((space * scale).fract(), 0.0, "{space} at {scale}");
                }
            }
            assert!(t.popup_pad >= t.popup_radius, "clear of the corners");
        }
    }

    #[test]
    fn classic_skin_takes_the_background_color_as_its_base() {
        let mut s = Settings {
            theme: ThemeId::Classic,
            ..Settings::default()
        };
        s.classic.skin = "carbon".into();
        s.background.color = Some("#3A6EA5".into());
        s.background.opacity = Some(70);
        let t = Theme::resolve(&s, LIGHT);
        let skin = t.skin.expect("classic has a skin");
        assert_eq!((skin.id.as_str(), skin.base), ("carbon", hex("#3A6EA5")));
        // Packs and the custom image are tinted with a color the user set.
        assert_eq!(skin.tint, Some(hex("#3A6EA5")));
        // The opacity stays with the background, which the bar draws the skin with.
        assert_eq!(t.bar_background, hex("#3A6EA5").with_alpha(0.7));
        // Standard color mode: the theme's color.
        s.background.color_mode = BackgroundColorMode::Standard;
        let skin = Theme::resolve(&s, DARK).skin.expect("classic has a skin");
        assert_eq!((skin.base, skin.tint), (hex("#2A2A2E"), None));
    }

    #[test]
    fn user_overrides() {
        let mut s = Settings::default();
        s.bar.height = Some(33);
        s.background.color = Some("#102030".into());
        s.background.opacity = Some(55);
        s.background.material = Some(Material::Mica);
        s.sensors.font = Some("Consolas".into());
        s.sensors.font_style = Some(FontStyle::BoldItalic);
        s.popups.font_size = 14;
        let t = Theme::resolve(&s, DARK);
        assert_eq!(t.bar_height, 33);
        assert_eq!(t.bar_background, hex("#102030").with_alpha(0.55));
        assert_eq!(t.material, Material::Mica);
        assert_eq!(
            t.sensor_font,
            Font {
                family: "Consolas".into(),
                weight: 700,
                italic: true
            }
        );
        assert_eq!(t.popup_font_size, 14.0);
    }

    #[test]
    fn standard_background_ignores_the_custom_color() {
        let mut s = Settings::modern();
        s.background.color_mode = BackgroundColorMode::Standard;
        s.background.color = Some("#FF0000".into());
        assert_eq!(
            Theme::resolve(&s, DARK).bar_background,
            hex("#1C1C1F").with_alpha(0.5)
        );
    }

    #[test]
    fn follows_light_mode_only_when_colors_are_not_customized() {
        let t = Theme::resolve(&Settings::modern(), LIGHT);
        assert_eq!(t.bar_background, hex("#F3F3F3").with_alpha(0.5));
        assert_eq!(t.sensor_text, hex("#1A1A1A"));
        assert_eq!(t.hairline, Some(Color::rgba(0, 0, 0, 0.08)));

        let mut custom = Settings::modern();
        custom.background.color = Some("#1C1C1F".into());
        let t = Theme::resolve(&custom, LIGHT);
        assert_eq!(t.bar_background, hex("#1C1C1F").with_alpha(0.5));
        assert_eq!(t.sensor_text, hex("#FFFFFF"));

        let mut text = Settings::modern();
        text.sensors.text_color = "#FFCC00".into();
        assert_eq!(Theme::resolve(&text, LIGHT).sensor_text, hex("#FFCC00"));

        let classic = Settings {
            theme: ThemeId::Classic,
            ..Settings::default()
        };
        assert_eq!(
            Theme::resolve(&classic, LIGHT).bar_background,
            hex("#2A2A2E").with_alpha(0.5)
        );
    }

    #[test]
    fn color_scheme_overrides_the_os() {
        use crate::config::model::ColorScheme;
        let light = Settings {
            color_scheme: ColorScheme::Light,
            ..Settings::modern()
        };
        let t = Theme::resolve(&light, DARK);
        assert_eq!(t.bar_background, hex("#F3F3F3").with_alpha(0.5));
        assert_eq!(t.sensor_text, hex("#1A1A1A"));
        let dark = Settings {
            color_scheme: ColorScheme::Dark,
            ..Settings::modern()
        };
        let t = Theme::resolve(&dark, LIGHT);
        assert_eq!(t.bar_background, hex("#1C1C1F").with_alpha(0.5));
        assert_eq!(t.sensor_text, hex("#FFFFFF"));
        assert_eq!(t.hairline, Some(Color::rgba(255, 255, 255, 0.08)));
        // `system` follows the OS.
        assert!(Settings::default().dark_scheme(true));
        assert!(!Settings::default().dark_scheme(false));
        // The classic bar has no light look.
        let classic = Settings {
            theme: ThemeId::Classic,
            ..light
        };
        assert_eq!(
            Theme::resolve(&classic, DARK).bar_background,
            hex("#2A2A2E").with_alpha(0.5)
        );
    }

    #[test]
    fn sensors_draw_in_the_bar_less_the_space_above_and_below() {
        let mut s = Settings::modern();
        let t = Theme::resolve(&s, DARK);
        assert_eq!((t.sensor_top, t.sensor_height), (0.0, 28));
        s.bar.sensor_padding = 3;
        let t = Theme::resolve(&s, DARK);
        assert_eq!((t.bar_height, t.sensor_top, t.sensor_height), (28, 3.0, 22));
        // At least 12 px stay: 5 px on a 22 px bar.
        s.bar.height = Some(22);
        s.bar.sensor_padding = 6;
        let t = Theme::resolve(&s, DARK);
        assert_eq!((t.sensor_top, t.sensor_height), (5.0, 12));
    }

    #[test]
    fn graphics_keep_a_step_from_the_bars_edges() {
        let mut t = Theme::resolve(&Settings::modern(), DARK);
        for (sensor_top, expected) in [(0.0, (4.0, 24.0)), (3.0, (4.0, 24.0)), (6.0, (6.0, 22.0))] {
            t.sensor_top = sensor_top;
            let rect = RectF::new(0.0, sensor_top, 40.0, 28.0 - sensor_top);
            assert_eq!(t.graphic(rect), expected);
        }
    }

    #[test]
    fn status_colors_suit_the_sensor_text() {
        assert_eq!(
            Theme::resolve(&Settings::modern(), DARK).status,
            StatusColors::ON_DARK
        );
        assert_eq!(
            Theme::resolve(&Settings::modern(), LIGHT).status,
            StatusColors::ON_LIGHT
        );
        let mut s = Settings::default();
        s.sensors.text_color = "#202020".into();
        assert_eq!(Theme::resolve(&s, DARK).status, StatusColors::ON_LIGHT);
    }

    /// WCAG's 3:1 for graphics at the opacity graphs have by default, over the themes' own bar
    /// colors, opaque, and with their own background on, faint or opaque, whatever accent color
    /// Windows has: some of those it offers, and black and white.
    #[test]
    fn graphs_show_on_dark_and_light_bars_in_any_accent_color() {
        let bars = [
            (Settings::modern(), DARK),
            (Settings::modern(), LIGHT),
            (Settings::default(), DARK),
        ];
        for (settings, os) in bars {
            for accent in [
                "#0078D4", "#FFB900", "#E81123", "#107C10", "#744DA9", "#00B7C3", "#4A5459",
                "#000000", "#FFFFFF",
            ] {
                let os = OsAppearance {
                    accent: hex(accent),
                    ..os
                };
                let t = Theme::resolve(&settings, os);
                let bar = t.bar_background.with_alpha(1.0);
                for behind in [0.0, 0.4, 1.0] {
                    let under = t.graph.background.with_alpha(behind).over(bar);
                    for color in [t.graph.first, t.graph.second] {
                        let drawn = color.with_alpha(GRAPH_OPACITY as f32 / 100.0).over(under);
                        let contrast = drawn.contrast(under);
                        assert!(
                            contrast >= 3.0,
                            "{accent} on {under:?}: {color:?} {contrast}"
                        );
                    }
                    let StatusColors {
                        good,
                        caution,
                        critical,
                    } = t.status;
                    for color in [good, caution, critical] {
                        let contrast = color.contrast(under);
                        assert!(contrast >= 3.0, "{color:?} on {under:?}: {contrast}");
                    }
                }
                assert_eq!(
                    (t.graph.second, t.graph.grid),
                    (t.sensor_text, t.sensor_text)
                );
            }
        }
    }

    #[test]
    fn a_popups_strong_color_is_the_accent_color_as_text() {
        let strong = |s: &Settings, accent: &str| {
            let os = OsAppearance {
                accent: hex(accent),
                ..DARK
            };
            let t = Theme::resolve(s, os);
            let contrast = t.popup_strong_text.contrast(t.popup_background);
            assert!(contrast >= 4.5, "{accent}: {contrast}");
            t.popup_strong_text.to_hex()
        };
        let mut s = Settings::modern();
        assert_eq!(strong(&s, "#0078D4"), "#3A8ADB", "3.7:1 as it is");
        assert_eq!(strong(&s, "#FFB900"), "#FFB900");
        assert_eq!(strong(&Settings::default(), "#0078D4"), "#0078D4");
        s.popups.background = Some("#F3F3F3".into());
        assert_eq!(strong(&s, "#FFB900"), "#8F6600", "darker on a light popup");
        s.popups.strong_text_color = Some("#123456".into());
        assert_eq!(strong(&s, "#FFB900"), "#123456");
    }

    /// Over an opaque popup: the band stands out from the other rows, and its text reads.
    #[test]
    fn the_current_row_stands_out_and_its_text_reads() {
        let of = |s: &Settings| {
            let t = Theme::resolve(s, DARK);
            let background = t.popup_background.with_alpha(1.0);
            let band = t.popup_highlight.over(background);
            let (rows, text) = (band.contrast(background), t.popup_text.contrast(band));
            (t.popup_highlight.to_hex(), rows, text)
        };
        let popup = |text: &str, background: &str| {
            let mut s = Settings::modern();
            s.popups.text_color = text.into();
            s.popups.background = Some(background.into());
            s
        };
        let (band, rows, text) = of(&Settings::modern());
        assert_eq!(band, "#FFFFFF/34%");
        assert!(rows >= 3.0 && text >= 4.5, "{rows} {text}");
        let (band, rows, text) = of(&Settings::default());
        assert_eq!(band, "#FFFFFF/35%", "the classic theme's black");
        assert!(rows >= 3.0 && text >= 4.5, "{rows} {text}");
        let (band, rows, text) = of(&popup("#1A1A1A", "#F3F3F3"));
        assert_eq!(band, "#1A1A1A/48%", "dark text on a light popup");
        assert!(rows >= 3.0 && text >= 4.5, "{rows} {text}");
        // Colors with less contrast between them: the text stays readable.
        let (_, rows, text) = of(&popup("#FFCC00", "#202024"));
        assert!((2.0..3.0).contains(&rows) && text >= 4.5, "{rows} {text}");
        assert_eq!(of(&popup("#FFFFFF", "#777777")).0, "#FFFFFF/15%");
    }

    /// Over the themes' own bars, opaque, as a popup's current row does over a popup.
    #[test]
    fn the_target_of_a_drop_stands_out_and_what_it_shows_reads() {
        for (settings, os, band) in [
            (Settings::modern(), DARK, "#FFFFFF/33%"),
            (Settings::modern(), LIGHT, "#1A1A1A/48%"),
            (Settings::default(), DARK, "#FFFFFF/35%"),
        ] {
            let t = Theme::resolve(&settings, os);
            let bar = t.bar_background.with_alpha(1.0);
            let target = t.drop_target.over(bar);
            assert_eq!(t.drop_target.to_hex(), band);
            assert!(target.contrast(bar) >= 3.0);
            assert!(t.sensor_text.contrast(target) >= 4.5);
        }
    }

    /// Over the themes' own bars, opaque: WCAG's 3:1, both to how the text looked before the
    /// press and to the bar.
    #[test]
    fn a_press_shows_and_so_does_the_pressed_sensor() {
        for (settings, os, pressed) in [
            (Settings::modern(), DARK, 0.42),
            (Settings::modern(), LIGHT, 0.56),
            (Settings::default(), DARK, 0.41),
        ] {
            let t = Theme::resolve(&settings, os);
            assert_eq!(t.pressed, pressed);
            let bar = t.bar_background.with_alpha(1.0);
            let text = t.sensor_text.with_alpha(t.pressed).over(bar);
            let (before, behind) = (text.contrast(t.sensor_text), text.contrast(bar));
            assert!(before >= 3.0 && behind >= 3.0, "{before} {behind}");
        }
        // Colors with little contrast between them share what there is.
        let mut s = Settings::modern();
        s.background.color_mode = BackgroundColorMode::Custom;
        s.background.color = Some("#777777".into());
        let t = Theme::resolve(&s, DARK);
        assert!(t.pressed > 0.0 && t.pressed < 1.0, "{}", t.pressed);
    }

    #[test]
    fn dark_backdrop_follows_the_background() {
        assert!(Theme::resolve(&Settings::modern(), DARK).dark_backdrop());
        assert!(Theme::resolve(&Settings::default(), LIGHT).dark_backdrop());
        assert!(!Theme::resolve(&Settings::modern(), LIGHT).dark_backdrop());
        let mut light = Settings::default();
        light.background.color = Some("#E0E0E0".into());
        assert!(!Theme::resolve(&light, DARK).dark_backdrop());
    }

    #[test]
    fn inactive_style() {
        let mut s = Settings::default();
        s.sensors.inactive_mode = InactiveMode::Colorize;
        s.sensors.inactive_color = "#123456".into();
        assert_eq!(
            Theme::resolve(&s, DARK).inactive,
            Inactive::Colorize(hex("#123456"))
        );
    }

    #[test]
    fn follows_the_accent_color() {
        let os = OsAppearance {
            accent: hex("#FFB900"),
            ..DARK
        };
        let t = Theme::resolve(&Settings::default(), os);
        assert_eq!(t.accent, hex("#FFB900"));
        assert_eq!(t.graph.first, hex("#FFB900"), "light enough as it is");
        // The default blue is not: a graph takes it lighter on a dark bar, darker on a light one.
        let first = |s: &Settings, os| Theme::resolve(s, os).graph.first.to_hex();
        assert_eq!(first(&Settings::default(), DARK), "#82B3EA");
        assert_eq!(first(&Settings::modern(), DARK), "#70A9E6");
        assert_eq!(first(&Settings::modern(), LIGHT), "#004076");
    }

    #[test]
    fn no_material_but_the_opacity_without_transparency_effects() {
        let os = OsAppearance {
            transparency: false,
            ..DARK
        };
        let mut s = Settings::modern();
        let theme = Theme::resolve(&s, os);
        assert_eq!(theme.material, Material::None);
        assert_eq!(theme.bar_background, hex("#1C1C1F").with_alpha(0.5));
        s.background.opacity = Some(40);
        assert_eq!(Theme::resolve(&s, os).bar_background.a, 0.4);
    }
}
