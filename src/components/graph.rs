use crate::config::Theme;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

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
// column reads as a little bar chart rather than a single dot. Used for
// [`braille_graph`] (always bottom-up) and for [`braille_graph_rows`]'s
// `invert: false` rows, whose baseline is the bottom row, growing up: a
// partial (transition) row must fill from its own bottom, to connect
// with the already-full row below it.
const LEFT_DOTS: [u8; 5] = [0x00, 0x40, 0x44, 0x46, 0x47];
const RIGHT_DOTS: [u8; 5] = [0x00, 0x80, 0xA0, 0xB0, 0xB8];

// The mirror image of [`LEFT_DOTS`]/[`RIGHT_DOTS`]: fills dots top-down
// (row0 first). Used for [`braille_graph_rows`]'s `invert: true` rows,
// whose baseline is the *top* row, growing down: a partial row must fill
// from its own top, to connect with the already-full row *above* it —
// using the bottom-up tables there would instead produce a row that
// looks disconnected from its neighbor.
const LEFT_DOTS_TOP_DOWN: [u8; 5] = [0x00, 0x01, 0x03, 0x07, 0x47];
const RIGHT_DOTS_TOP_DOWN: [u8; 5] = [0x00, 0x08, 0x18, 0x38, 0xB8];

fn dot_height(pct: f64) -> usize {
    ((pct / 100.0).clamp(0.0, 1.0) * 4.0).round().max(1.0) as usize
}

/// `pct`'s total filled vertical levels out of `rows * 4` — [`dot_height`]'s
/// single-row 0..=4 scale, generalized to a bar chart spanning `rows` text
/// rows (`rows == 1` reduces to exactly [`dot_height`]'s value). Still
/// shows at least 1 level for any `pct`, including 0, matching
/// [`dot_height`]'s own "show a dot at 0% too" floor.
fn sample_levels(pct: f64, rows: u16) -> usize {
    let max_levels = rows as f64 * 4.0;
    ((pct / 100.0).clamp(0.0, 1.0) * max_levels)
        .round()
        .max(1.0) as usize
}

/// One row's dot height (0..=4, a [`LEFT_DOTS`]/[`RIGHT_DOTS`] index) out
/// of a sample's total `levels`, for the row `row_from_baseline` rows away
/// from the baseline row (0 = the baseline row itself).
fn dot_height_at_level(levels: usize, row_from_baseline: u16) -> usize {
    levels.saturating_sub(row_from_baseline as usize * 4).min(4)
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

/// The multi-row analog of [`braille_graph`]: spreads each sample's
/// percentage across `rows` text rows (`rows * 4` total vertical levels
/// via [`sample_levels`], instead of [`dot_height`]'s fixed 4) instead of
/// just one. `invert` picks which end is the baseline row (the one
/// filled first as a sample's percentage rises from 0): `false` puts it
/// at the *last* returned row (bottom), `true` at the *first* (top) —
/// either way the rest of the rows fill outward from there. Same
/// pairing/coloring rules as `braille_graph` (2 samples/char, anchored to
/// the newest sample, colored by each character's average pct),
/// reapplied once per row. Returns an empty `Vec` for `rows == 0`.
pub fn braille_graph_rows(
    history: &[f64],
    rows: u16,
    invert: bool,
    theme: &Theme,
) -> Vec<Line<'static>> {
    if rows == 0 {
        return Vec::new();
    }

    let levels: Vec<usize> = history
        .iter()
        .map(|&pct| sample_levels(pct, rows))
        .collect();

    (0..rows)
        .map(|printed_row| {
            let row_from_baseline = if invert {
                printed_row
            } else {
                rows - 1 - printed_row
            };
            Line::from(braille_row_spans(
                history,
                &levels,
                row_from_baseline,
                invert,
                theme,
            ))
        })
        .collect()
}

/// One row's worth of [`braille_graph_rows`] output: identical pairing
/// structure to [`braille_graph`], but each dot height comes from
/// [`dot_height_at_level`] (row-local) instead of [`dot_height`] (whole
/// sample), while each character's color still uses the sample(s)' real
/// percentage, unaffected by which row is being drawn. `invert` picks
/// between the bottom-up ([`LEFT_DOTS`]/[`RIGHT_DOTS`]) and top-down
/// ([`LEFT_DOTS_TOP_DOWN`]/[`RIGHT_DOTS_TOP_DOWN`]) tables, so a partial
/// (transition) row fills from whichever of its own edges is nearest the
/// baseline, connecting cleanly with the already-full row next to it.
fn braille_row_spans(
    history: &[f64],
    levels: &[usize],
    row_from_baseline: u16,
    invert: bool,
    theme: &Theme,
) -> Vec<Span<'static>> {
    let (left_dots, right_dots) = if invert {
        (&LEFT_DOTS_TOP_DOWN, &RIGHT_DOTS_TOP_DOWN)
    } else {
        (&LEFT_DOTS, &RIGHT_DOTS)
    };
    let (lone, rest_history, rest_levels) = if history.len() % 2 == 1 {
        let right = right_dots[dot_height_at_level(levels[0], row_from_baseline)];
        let ch = char::from_u32(0x2800 | right as u32).unwrap();
        (
            Some(colored_dot(ch, history[0], theme)),
            &history[1..],
            &levels[1..],
        )
    } else {
        (None, history, levels)
    };
    lone.into_iter()
        .chain(rest_history.chunks(2).zip(rest_levels.chunks(2)).map(
            |(history_pair, levels_pair)| {
                let left = left_dots[dot_height_at_level(levels_pair[0], row_from_baseline)];
                let right = right_dots[dot_height_at_level(levels_pair[1], row_from_baseline)];
                let ch = char::from_u32(0x2800 | left as u32 | right as u32).unwrap();
                colored_dot(ch, (history_pair[0] + history_pair[1]) / 2.0, theme)
            },
        ))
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

    fn line_text(line: &Line) -> String {
        graph_text(&line.spans)
    }

    #[test]
    fn braille_graph_rows_with_one_row_matches_braille_graph() {
        let theme = test_theme();

        let rows = braille_graph_rows(&[0.0, 100.0], 1, false, &theme);

        assert_eq!(rows.len(), 1);
        assert_eq!(
            line_text(&rows[0]),
            char::from_u32(0x28F8).unwrap().to_string()
        );
    }

    #[test]
    fn braille_graph_rows_returns_an_empty_vec_for_zero_rows() {
        let theme = test_theme();

        assert!(braille_graph_rows(&[50.0], 0, false, &theme).is_empty());
    }

    #[test]
    fn braille_graph_rows_not_inverted_fills_the_bottom_row_first() {
        // 50% of 2 rows * 4 levels = 4 levels, exactly filling the bottom
        // (baseline) row and leaving the top row blank.
        let theme = test_theme();

        let rows = braille_graph_rows(&[50.0], 2, false, &theme);

        assert_eq!(rows.len(), 2);
        assert_eq!(
            line_text(&rows[0]),
            char::from_u32(0x2800).unwrap().to_string()
        );
        assert_eq!(
            line_text(&rows[1]),
            char::from_u32(0x28B8).unwrap().to_string()
        );
    }

    #[test]
    fn braille_graph_rows_inverted_fills_the_top_row_first() {
        // Same 50% value, but mirrored: the baseline (and so the first
        // levels filled) is now the top row, not the bottom.
        let theme = test_theme();

        let rows = braille_graph_rows(&[50.0], 2, true, &theme);

        assert_eq!(
            line_text(&rows[0]),
            char::from_u32(0x28B8).unwrap().to_string()
        );
        assert_eq!(
            line_text(&rows[1]),
            char::from_u32(0x2800).unwrap().to_string()
        );
    }

    #[test]
    fn braille_graph_rows_inverted_fills_a_partial_row_top_down_not_bottom_up() {
        // invert: true means the baseline is the *top* row, growing
        // downward. A transition row (partial dot height, neither fully
        // empty nor fully filled) must therefore fill from its own *top*
        // sub-position downward, to connect with the already-full row
        // above it — not from the bottom, which would instead connect
        // with (non-existent) fill below it.
        //
        // 37.5% of 4 rows * 4 levels = 6 levels: row_from_baseline 0 is
        // fully filled (4 levels used), row_from_baseline 1 gets the
        // remaining 2 — the partial/transition row this test targets.
        let theme = test_theme();

        let rows = braille_graph_rows(&[37.5, 0.0], 4, true, &theme);

        // 0x2803 = dots 1+2 (top 2 of the left/older-sample column) filled
        // top-down; the buggy bottom-up fill would instead produce 0x2844
        // (dots 3+7, the bottom 2).
        assert_eq!(
            line_text(&rows[1]),
            char::from_u32(0x2803).unwrap().to_string()
        );
    }

    #[test]
    fn braille_graph_rows_shows_a_dot_in_the_baseline_row_even_at_0_percent() {
        // Matches `braille_graph`'s single-row "0% still shows a dot"
        // behavior, scaled up: only the baseline row gets that one dot,
        // every other row stays blank.
        let theme = test_theme();

        let rows = braille_graph_rows(&[0.0], 2, false, &theme);

        assert_eq!(
            line_text(&rows[0]),
            char::from_u32(0x2800).unwrap().to_string()
        );
        assert_eq!(
            line_text(&rows[1]),
            char::from_u32(0x2880).unwrap().to_string()
        );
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
