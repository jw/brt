use ratatui::style::{Color, Style};
use ratatui::text::Span;
use std::collections::VecDeque;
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
    ((pct / 100.0).clamp(0.0, 1.0) * 4.0).round() as usize
}

/// Renders a %-over-time history as Braille bar-graph characters, two
/// samples (older, newer) packed per character for double the horizontal
/// density of a one-sample-per-character scheme.
pub fn braille_graph(history: &VecDeque<f64>) -> String {
    history
        .iter()
        .copied()
        .collect::<Vec<_>>()
        .chunks(2)
        .map(|pair| {
            let left = LEFT_DOTS[dot_height(pair[0])];
            let right = pair.get(1).map_or(0, |&p| RIGHT_DOTS[dot_height(p)]);
            char::from_u32(0x2800 | left as u32 | right as u32).unwrap()
        })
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

    #[test]
    fn braille_graph_renders_a_full_pair_at_the_extremes() {
        let history = VecDeque::from([0.0, 100.0]);

        let graph = braille_graph(&history);

        assert_eq!(graph, char::from_u32(0x28B8).unwrap().to_string());
    }

    #[test]
    fn braille_graph_renders_mid_range_levels() {
        let history = VecDeque::from([25.0, 75.0]);

        let graph = braille_graph(&history);

        assert_eq!(graph, char::from_u32(0x28F0).unwrap().to_string());
    }

    #[test]
    fn braille_graph_renders_a_trailing_unpaired_sample_with_only_its_left_dots() {
        let history = VecDeque::from([50.0]);

        let graph = braille_graph(&history);

        assert_eq!(graph, char::from_u32(0x2844).unwrap().to_string());
    }
}
