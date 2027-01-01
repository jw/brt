use crate::config::Theme;
use ratatui::style::{Color, Style};
use ratatui::text::Span;

/// `color`'s `(r, g, b)` components, if it's an RGB color — the only
/// variant [`interpolate`] can blend between (a named/indexed color has
/// no inherent RGB value to lerp).
fn as_rgb(color: Color) -> Option<(u8, u8, u8)> {
    match color {
        Color::Rgb(r, g, b) => Some((r, g, b)),
        _ => None,
    }
}

/// Blends `low`/`mid`/`high` at `fraction` (0.0 = `low`, 0.5 = `mid`,
/// 1.0 = `high`) via two linear per-channel passes — `low` to `mid`
/// across the first half, `mid` to `high` across the second — the same
/// two-pass scheme btop's own `generateGradients` uses for its
/// `_start`/`_mid`/`_end` theme gradients. Falls back to a flat switch
/// at the midpoint, rather than panicking, when an anchor isn't
/// [`Color::Rgb`] (e.g. a named/indexed theme color).
fn interpolate(low: Color, mid: Color, high: Color, fraction: f64) -> Color {
    let fraction = fraction.clamp(0.0, 1.0);
    match (as_rgb(low), as_rgb(mid), as_rgb(high)) {
        (Some(low), Some(mid), Some(high)) => {
            let (a, b, t) = if fraction < 0.5 {
                (low, mid, fraction * 2.0)
            } else {
                (mid, high, (fraction - 0.5) * 2.0)
            };
            let lerp = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round() as u8;
            Color::Rgb(lerp(a.0, b.0), lerp(a.1, b.1), lerp(a.2, b.2))
        }
        _ => {
            if fraction < 0.5 {
                low
            } else {
                high
            }
        }
    }
}

/// Renders `percentage` as `width` colored block characters (btop-style
/// meter): filled blocks follow `theme`'s red-green gradient up to the
/// percentage, the rest are `theme.meter_bg`. `width` can vary call to
/// call (e.g. following the terminal's size), unlike a fixed-length
/// history graph. `reverse_gradient` flips the gradient so the low
/// (left) end is green and the high end is red (a high CPU load should
/// look alarming, unlike a low battery charge, which should).
pub fn block_bar(
    percentage: f64,
    width: usize,
    reverse_gradient: bool,
    theme: &Theme,
) -> Vec<Span<'static>> {
    if width == 0 {
        return Vec::new();
    }
    let filled = ((percentage / 100.0 * width as f64).round() as usize).min(width);
    let last = (width - 1).max(1) as f64;
    (0..width)
        .map(|i| {
            let position_fraction = i as f64 / last;
            let fraction = if reverse_gradient {
                position_fraction
            } else {
                1.0 - position_fraction
            };
            let color = if i < filled {
                interpolate(
                    theme.gradient_low,
                    theme.gradient_mid,
                    theme.gradient_high,
                    fraction,
                )
            } else {
                theme.meter_bg
            };
            Span::styled("■", Style::default().fg(color))
        })
        .collect()
}

// Unicode Braille Patterns: each codepoint is 0x2800 | bits, with dots
// arranged in a 2-wide x 4-tall grid:
//   row0: left=0x01  right=0x08
//   row1: left=0x02  right=0x10
//   row2: left=0x04  right=0x20
//   row3: left=0x40  right=0x80
// Indexed by a 0..=4 bar height, filling dots bottom-up (row3 first) so a
// column reads as a little bar chart rather than a single dot.
const LEFT_DOTS: [u8; 5] = [0x00, 0x40, 0x44, 0x46, 0x47];
const RIGHT_DOTS: [u8; 5] = [0x00, 0x80, 0xA0, 0xB0, 0xB8];

fn dot_height(pct: f64) -> usize {
    ((pct / 100.0).clamp(0.0, 1.0) * 4.0).round().max(1.0) as usize
}

/// A character's color: `theme.meter_bg` at-or-below 1%, the same
/// red-green gradient as [`block_bar`] from just above 1% up to
/// 100%-and-beyond (low is green, high is alarming red, matching
/// `block_bar`'s `reverse_gradient` used for CPU/disk).
fn gradient_color(pct: f64, theme: &Theme) -> Color {
    if pct <= 1.0 {
        return theme.meter_bg;
    }
    let fraction = ((pct - 1.0) / 99.0).clamp(0.0, 1.0);
    interpolate(
        theme.gradient_low,
        theme.gradient_mid,
        theme.gradient_high,
        fraction,
    )
}

fn colored_dot(ch: char, pct: f64, theme: &Theme) -> Span<'static> {
    Span::styled(
        ch.to_string(),
        Style::default().fg(gradient_color(pct, theme)),
    )
}

/// Renders a %-over-time history as Braille bar-graph characters, two
/// samples (older, newer) packed per character for double the horizontal
/// density of a one-sample-per-character scheme. Pairing is anchored to
/// the newest sample: with an odd sample count, it's the oldest one that
/// goes without a partner, shown alone with just its right dot (the
/// newest sample is always part of a full pair, flush against the right
/// edge), rather than the newest sample going unpaired. Each character is
/// colored by [`gradient_color`], using the average of its 1-2 samples
/// since a single glyph can't show two colors at once.
pub fn braille_graph(history: &[f64], theme: &Theme) -> Vec<Span<'static>> {
    let (lone, rest) = if history.len() % 2 == 1 {
        let (oldest, rest) = history.split_first().unwrap();
        let right = RIGHT_DOTS[dot_height(*oldest)];
        let ch = char::from_u32(0x2800 | right as u32).unwrap();
        (Some(colored_dot(ch, *oldest, theme)), rest)
    } else {
        (None, history)
    };
    lone.into_iter()
        .chain(rest.chunks(2).map(|pair| {
            let left = LEFT_DOTS[dot_height(pair[0])];
            let right = RIGHT_DOTS[dot_height(pair[1])];
            let ch = char::from_u32(0x2800 | left as u32 | right as u32).unwrap();
            colored_dot(ch, (pair[0] + pair[1]) / 2.0, theme)
        }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A theme with the same gradient/meter_bg values as the built-in
    /// `config.toml`, for tests that don't care about the other roles.
    fn test_theme() -> Theme {
        Theme {
            gradient_low: Color::Rgb(0x77, 0xca, 0x9b),
            gradient_mid: Color::Rgb(0xcb, 0xc0, 0x6c),
            gradient_high: Color::Rgb(0xdc, 0x4c, 0x4c),
            meter_bg: Color::Rgb(0x40, 0x40, 0x40),
            ..Default::default()
        }
    }

    #[test]
    fn block_bar_fills_blocks_proportionally_to_percentage() {
        let theme = test_theme();
        assert_eq!(block_bar(0.0, 10, false, &theme).len(), 10);
        assert_eq!(
            block_bar(50.0, 10, false, &theme)
                .iter()
                .filter(|s| s.style.fg != Some(theme.meter_bg))
                .count(),
            5
        );
        assert_eq!(block_bar(100.0, 10, false, &theme).len(), 10);
    }

    #[test]
    fn block_bar_follows_the_requested_width() {
        let theme = test_theme();
        assert_eq!(block_bar(42.0, 37, false, &theme).len(), 37);
        assert!(block_bar(42.0, 0, false, &theme).is_empty());
    }

    #[test]
    fn block_bar_reverse_gradient_makes_the_first_filled_block_green_not_red() {
        let theme = test_theme();
        let normal = block_bar(10.0, 10, false, &theme)[0].style.fg;
        let reversed = block_bar(10.0, 10, true, &theme)[0].style.fg;

        assert_eq!(normal, Some(theme.gradient_high));
        assert_eq!(reversed, Some(theme.gradient_low));
    }

    fn graph_text(graph: &[Span]) -> String {
        graph.iter().map(|span| span.content.as_ref()).collect()
    }

    #[test]
    fn braille_graph_renders_a_full_pair_at_the_extremes() {
        let graph = braille_graph(&[0.0, 100.0], &test_theme());

        // 0x28F8 = LEFT_DOTS[1] | RIGHT_DOTS[4]: even 0% load shows one dot,
        // matching btop, not a fully blank left side.
        assert_eq!(
            graph_text(&graph),
            char::from_u32(0x28F8).unwrap().to_string()
        );
    }

    #[test]
    fn braille_graph_renders_mid_range_levels() {
        let graph = braille_graph(&[25.0, 75.0], &test_theme());

        assert_eq!(
            graph_text(&graph),
            char::from_u32(0x28F0).unwrap().to_string()
        );
    }

    #[test]
    fn braille_graph_shows_a_dot_for_a_very_low_but_nonzero_percentage() {
        let graph = braille_graph(&[0.5], &test_theme());

        assert_eq!(
            graph_text(&graph),
            char::from_u32(0x2880).unwrap().to_string()
        );
    }

    #[test]
    fn braille_graph_renders_a_leading_unpaired_sample_with_only_its_right_dot() {
        let graph = braille_graph(&[50.0], &test_theme());

        assert_eq!(
            graph_text(&graph),
            char::from_u32(0x28A0).unwrap().to_string()
        );
    }

    #[test]
    fn braille_graph_with_an_odd_count_pairs_the_two_newest_samples_together() {
        // 3 samples: the oldest (25.0) goes unpaired (right dot only); the
        // two newest (50.0, 75.0) still pair up normally, proving the
        // pairing is anchored to the newest end, not just a flipped dot
        // side on a lone trailing sample.
        let graph = braille_graph(&[25.0, 50.0, 75.0], &test_theme());

        let lone = char::from_u32(0x2880).unwrap();
        let pair = char::from_u32(0x28F4).unwrap();
        assert_eq!(graph_text(&graph), format!("{lone}{pair}"));
    }

    #[test]
    fn braille_graph_with_5_samples_produces_a_lone_leading_char_then_two_pairs() {
        // Heights 1,2,3,4,3 (as dot heights): the oldest sample stays
        // unpaired and leading; the rest form 2 ordinary pairs.
        let graph = braille_graph(&[25.0, 50.0, 75.0, 100.0, 75.0], &test_theme());

        let lone = char::from_u32(0x2880).unwrap();
        let pair_1 = char::from_u32(0x28F4).unwrap();
        let pair_2 = char::from_u32(0x28F7).unwrap();
        assert_eq!(graph_text(&graph), format!("{lone}{pair_1}{pair_2}"));
    }

    #[test]
    fn braille_graph_colors_load_at_or_below_1_percent_grey() {
        let theme = test_theme();
        let graph = braille_graph(&[1.0], &theme);

        assert_eq!(graph[0].style.fg, Some(theme.meter_bg));
    }

    #[test]
    fn braille_graph_colors_just_above_1_percent_green() {
        let theme = test_theme();
        let graph = braille_graph(&[1.1], &theme);

        assert_eq!(graph[0].style.fg, Some(theme.gradient_low));
    }

    #[test]
    fn braille_graph_colors_100_percent_red() {
        let theme = test_theme();
        let graph = braille_graph(&[100.0], &theme);

        assert_eq!(graph[0].style.fg, Some(theme.gradient_high));
    }

    #[test]
    fn braille_graph_colors_a_pair_by_its_average_percentage() {
        // (0.0 + 100.0) / 2 = 50%, not 0% or 100%.
        let theme = test_theme();
        let graph = braille_graph(&[0.0, 100.0], &theme);

        assert_eq!(graph.len(), 1);
        assert_eq!(graph[0].style.fg, Some(gradient_color(50.0, &theme)));
    }
}
