//! Colors of sensor graphics: color modes, the dynamic ramp, and how an
//! inactive sensor's icon or graphic is drawn.

use super::{ColorChoice, ColorModeKind};
use crate::look::theme::{Inactive, StatusColors};
use crate::platform::Color;

/// The dynamic ramp's stops, by the share still free: at this much and above the color says
/// good, at the next caution, at the last and below critical. Each leaves half the room of the
/// one before it, and the last two are where the Battery's level changes color, so a full drive
/// and an empty battery look alike.
const GOOD_FROM: f32 = 0.4;
const CAUTION_AT: f32 = 0.2;
const CRITICAL_TO: f32 = 0.1;

/// The dynamic ramp: the color for a load of `value` (0..1), by how much is still free. It
/// stays the theme's good color while there is plenty of room, then changes evenly to caution
/// and on to critical. Values outside 0..1 are as 0 or 1; NaN counts as 0.
pub fn ramp(value: f32, status: StatusColors) -> Color {
    let free = if value.is_nan() { 1.0 } else { 1.0 - value };
    // How far `free` has come down from one stop to the next.
    let along = |from: f32, to: f32| (from - free) / (from - to);
    if free >= CAUTION_AT {
        status
            .good
            .mix(status.caution, along(GOOD_FROM, CAUTION_AT))
    } else {
        status
            .caution
            .mix(status.critical, along(CAUTION_AT, CRITICAL_TO))
    }
}

/// The color of a part that has no dynamic colors: `standard`, or the custom color.
pub fn fixed(choice: &ColorChoice, standard: Color) -> Color {
    match choice.mode {
        ColorModeKind::Custom => Color::from_hex(&choice.color).unwrap_or(standard),
        ColorModeKind::Standard | ColorModeKind::Dynamic => standard,
    }
}

/// The color a `colorMode` value draws with: `standard` (what Standard means for this part,
/// e.g. the sensor text color at 59 % for a meter's fill), the custom color, or the ramp's
/// color for `value` (0..1).
pub fn resolve(choice: &ColorChoice, standard: Color, value: f32, status: StatusColors) -> Color {
    match choice.mode {
        ColorModeKind::Dynamic => ramp(value, status),
        _ => fixed(choice, standard),
    }
}

/// `color` for an inactive sensor's graphic: faded, or the inactive color keeping
/// the graphic's own opacity. Labels keep their color.
pub fn inactive(color: Color, how: Inactive) -> Color {
    match how {
        Inactive::Opacity(opacity) => color.with_alpha(color.a * opacity),
        Inactive::Colorize(tint) => tint.with_alpha(color.a),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(mode: ColorModeKind, color: &str) -> ColorChoice {
        ColorChoice {
            mode,
            color: color.into(),
        }
    }

    #[test]
    fn the_ramp_turns_as_the_room_runs_out() {
        let status = StatusColors::ON_DARK;
        let at = |v| ramp(v, status).to_hex();
        assert_eq!([0.0, 0.37, 0.6].map(at), ["#6CCB5F"; 3]);
        assert_eq!(at(0.8), "#FCE100");
        assert_eq!([0.9, 0.95, 1.0].map(at), ["#FF99A4"; 3]);
        // Between two stops, a color on the way from one to the other.
        assert_eq!(at(0.7), "#BAD747");
        assert_eq!(at(0.85), "#FEBF78");
        assert_eq!(at(2.0), at(1.0));
        assert_eq!(at(-1.0), at(0.0));
        assert_eq!(at(f32::NAN), at(0.0));
    }

    /// WCAG's 3:1 for graphics, for every whole percent over the themes' own bar colors,
    /// opaque.
    #[test]
    fn the_ramp_stands_out_on_dark_and_light_bars() {
        for (bar, status) in [
            ("#1C1C1F", StatusColors::ON_DARK),
            ("#2A2A2E", StatusColors::ON_DARK),
            ("#F3F3F3", StatusColors::ON_LIGHT),
        ] {
            let bar = Color::from_hex(bar).expect("a color");
            for percent in 0..=100 {
                let contrast = ramp(percent as f32 / 100.0, status).contrast(bar);
                assert!(contrast >= 3.0, "{percent}% on {bar:?}: {contrast}");
            }
        }
    }

    #[test]
    fn color_modes() {
        let status = StatusColors::ON_DARK;
        let text = Color::rgba(255, 255, 255, 0.59);
        let standard = choice(ColorModeKind::Standard, "#FF0000");
        assert_eq!(resolve(&standard, text, 0.9, status), text);
        let custom = choice(ColorModeKind::Custom, "#4080C0");
        assert_eq!(
            resolve(&custom, text, 0.9, status),
            Color::rgba(0x40, 0x80, 0xC0, 1.0)
        );
        let dynamic = choice(ColorModeKind::Dynamic, "#4080C0");
        assert_eq!(resolve(&dynamic, text, 1.0, status), status.critical);
        let broken = choice(ColorModeKind::Custom, "nope");
        assert_eq!(resolve(&broken, text, 0.0, status), text);
        // A part without dynamic colors.
        assert_eq!(fixed(&custom, text), Color::rgba(0x40, 0x80, 0xC0, 1.0));
        assert_eq!(fixed(&standard, text), text);
    }

    #[test]
    fn inactive_graphics_fade_or_take_the_inactive_color() {
        let fill = Color::rgba(0, 255, 0, 0.5);
        assert_eq!(
            inactive(fill, Inactive::Opacity(0.78)),
            Color::rgba(0, 255, 0, 0.39)
        );
        let gray = Color::rgba(0x55, 0x55, 0x55, 1.0);
        assert_eq!(
            inactive(fill, Inactive::Colorize(gray)),
            Color::rgba(0x55, 0x55, 0x55, 0.5)
        );
    }
}
