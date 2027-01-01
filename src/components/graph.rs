use ratatui::style::{Color, Style};
use ratatui::text::Span;
use std::str::FromStr;

// Same red -> green gradient used by both the battery and CPU bars.
const BAR_COLORS: [&str; 10] = [
    "#d86453", "#d57b59", "#d19260", "#cea966", "#cbc06c", "#bac276", "#a9c47f", "#98c689",
    "#87c892", "#77ca9b",
];
const BAR_EMPTY_COLOR: &str = "#404040";

/// Renders `percentage` as `width` colored block characters (btop-style
/// meter): filled blocks follow a red-green gradient up to the
/// percentage, the rest are dimmed. `width` can vary call to call (e.g.
/// following the terminal's size), unlike a fixed-length history graph.
/// `reverse_gradient` flips the gradient so the low (left) end is green
/// and the high end is red (a high CPU load should look alarming, unlike
/// a low battery charge, which should).
pub fn block_bar(percentage: f64, width: usize, reverse_gradient: bool) -> Vec<Span<'static>> {
    if width == 0 {
        return Vec::new();
    }
    let filled = ((percentage / 100.0 * width as f64).round() as usize).min(width);
    (0..width)
        .map(|i| {
            let color_idx = (i * BAR_COLORS.len() / width).min(BAR_COLORS.len() - 1);
            let color_idx = if reverse_gradient {
                BAR_COLORS.len() - 1 - color_idx
            } else {
                color_idx
            };
            let color = if i < filled {
                BAR_COLORS[color_idx]
            } else {
                BAR_EMPTY_COLOR
            };
            Span::styled("■", Style::default().fg(Color::from_str(color).unwrap()))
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
    let height = ((pct / 100.0).clamp(0.0, 1.0) * 4.0).round() as usize;
    if height == 0 && pct > 0.0 {
        1
    } else {
        height
    }
}

/// A character's color: grey at-or-below 1%, the same red-green gradient
/// as [`block_bar`] from just above 1% up to 100%-and-beyond (low is
/// green, high is alarming red, matching `block_bar`'s `reverse_gradient`
/// used for CPU/disk).
fn gradient_color(pct: f64) -> Color {
    if pct <= 1.0 {
        return Color::from_str(BAR_EMPTY_COLOR).unwrap();
    }
    let fraction = ((pct - 1.0) / 99.0).clamp(0.0, 1.0);
    let idx = (BAR_COLORS.len() - 1) - (fraction * (BAR_COLORS.len() - 1) as f64).round() as usize;
    Color::from_str(BAR_COLORS[idx]).unwrap()
}

fn colored_dot(ch: char, pct: f64) -> Span<'static> {
    Span::styled(ch.to_string(), Style::default().fg(gradient_color(pct)))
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
pub fn braille_graph(history: &[f64]) -> Vec<Span<'static>> {
    let (lone, rest) = if history.len() % 2 == 1 {
        let (oldest, rest) = history.split_first().unwrap();
        let right = RIGHT_DOTS[dot_height(*oldest)];
        let ch = char::from_u32(0x2800 | right as u32).unwrap();
        (Some(colored_dot(ch, *oldest)), rest)
    } else {
        (None, history)
    };
    lone.into_iter()
        .chain(rest.chunks(2).map(|pair| {
            let left = LEFT_DOTS[dot_height(pair[0])];
            let right = RIGHT_DOTS[dot_height(pair[1])];
            let ch = char::from_u32(0x2800 | left as u32 | right as u32).unwrap();
            colored_dot(ch, (pair[0] + pair[1]) / 2.0)
        }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_bar_fills_blocks_proportionally_to_percentage() {
        assert_eq!(block_bar(0.0, 10, false).len(), 10);
        assert_eq!(
            block_bar(50.0, 10, false)
                .iter()
                .filter(|s| s.style.fg != Some(Color::from_str(BAR_EMPTY_COLOR).unwrap()))
                .count(),
            5
        );
        assert_eq!(block_bar(100.0, 10, false).len(), 10);
    }

    #[test]
    fn block_bar_follows_the_requested_width() {
        assert_eq!(block_bar(42.0, 37, false).len(), 37);
        assert!(block_bar(42.0, 0, false).is_empty());
    }

    #[test]
    fn block_bar_reverse_gradient_makes_the_first_filled_block_green_not_red() {
        let normal = block_bar(10.0, 10, false)[0].style.fg;
        let reversed = block_bar(10.0, 10, true)[0].style.fg;

        assert_eq!(normal, Some(Color::from_str(BAR_COLORS[0]).unwrap()));
        assert_eq!(
            reversed,
            Some(Color::from_str(BAR_COLORS[BAR_COLORS.len() - 1]).unwrap())
        );
    }

    fn graph_text(graph: &[Span]) -> String {
        graph.iter().map(|span| span.content.as_ref()).collect()
    }

    #[test]
    fn braille_graph_renders_a_full_pair_at_the_extremes() {
        let graph = braille_graph(&[0.0, 100.0]);

        assert_eq!(
            graph_text(&graph),
            char::from_u32(0x28B8).unwrap().to_string()
        );
    }

    #[test]
    fn braille_graph_renders_mid_range_levels() {
        let graph = braille_graph(&[25.0, 75.0]);

        assert_eq!(
            graph_text(&graph),
            char::from_u32(0x28F0).unwrap().to_string()
        );
    }

    #[test]
    fn braille_graph_shows_a_dot_for_a_very_low_but_nonzero_percentage() {
        let graph = braille_graph(&[0.5]);

        assert_eq!(
            graph_text(&graph),
            char::from_u32(0x2880).unwrap().to_string()
        );
    }

    #[test]
    fn braille_graph_renders_a_leading_unpaired_sample_with_only_its_right_dot() {
        let graph = braille_graph(&[50.0]);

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
        let graph = braille_graph(&[25.0, 50.0, 75.0]);

        let lone = char::from_u32(0x2880).unwrap();
        let pair = char::from_u32(0x28F4).unwrap();
        assert_eq!(graph_text(&graph), format!("{lone}{pair}"));
    }

    #[test]
    fn braille_graph_with_5_samples_produces_a_lone_leading_char_then_two_pairs() {
        // Heights 1,2,3,4,3 (as dot heights): the oldest sample stays
        // unpaired and leading; the rest form 2 ordinary pairs.
        let graph = braille_graph(&[25.0, 50.0, 75.0, 100.0, 75.0]);

        let lone = char::from_u32(0x2880).unwrap();
        let pair_1 = char::from_u32(0x28F4).unwrap();
        let pair_2 = char::from_u32(0x28F7).unwrap();
        assert_eq!(graph_text(&graph), format!("{lone}{pair_1}{pair_2}"));
    }

    #[test]
    fn braille_graph_colors_load_at_or_below_1_percent_grey() {
        let graph = braille_graph(&[1.0]);

        assert_eq!(
            graph[0].style.fg,
            Some(Color::from_str(BAR_EMPTY_COLOR).unwrap())
        );
    }

    #[test]
    fn braille_graph_colors_just_above_1_percent_green() {
        let graph = braille_graph(&[1.1]);

        assert_eq!(
            graph[0].style.fg,
            Some(Color::from_str(BAR_COLORS[BAR_COLORS.len() - 1]).unwrap())
        );
    }

    #[test]
    fn braille_graph_colors_100_percent_red() {
        let graph = braille_graph(&[100.0]);

        assert_eq!(
            graph[0].style.fg,
            Some(Color::from_str(BAR_COLORS[0]).unwrap())
        );
    }

    #[test]
    fn braille_graph_colors_a_pair_by_its_average_percentage() {
        // (0.0 + 100.0) / 2 = 50%, not 0% or 100%.
        let graph = braille_graph(&[0.0, 100.0]);

        assert_eq!(graph.len(), 1);
        assert_eq!(graph[0].style.fg, Some(gradient_color(50.0)));
    }
}
