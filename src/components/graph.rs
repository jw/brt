use std::collections::VecDeque;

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
