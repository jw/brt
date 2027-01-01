//! Loads [`Config`]: built-in defaults from `.config/config.toml`
//! (compiled into the binary), with an optional user `brt.toml` from the
//! platform config dir layered on top. Also parses keybinding strings (e.g.
//! `"ctrl-c"`) and style strings (e.g. `"bold red on blue"`) from config
//! files into `crossterm`/`ratatui` types.

use std::{
    collections::HashMap,
    env,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use crate::{action::Action, app::Mode};
use color_eyre::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use derive_deref::{Deref, DerefMut};
use directories::ProjectDirs;
use ratatui::style::{Color, Modifier, Style};
use serde::{de::Deserializer, Deserialize};
use tracing::info;

const CONFIG: &str = include_str!("../.config/config.toml");

/// The top-level keys of `brt.toml`/`config.toml` (flattened into
/// [`Config`]): settings, as opposed to keybindings/styles.
#[derive(Clone, Debug, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub debug: bool,
    /// Data refresh interval in milliseconds. Always set: the built-in
    /// `config.toml` provides the default, and [`Config::new`] rejects `0`.
    #[serde(default)]
    pub update_ms: u64,
    /// Top-to-bottom stacking order of the visible movable rows (1=cpu,
    /// 2=mem, 3=disk, 4=net, 5=processes); any of `1..=5` left out starts
    /// hidden (same as toggling it off with its number key right after
    /// launch) — see `RowArrangement::from_component_order` in `app.rs`,
    /// which turns this into the full order plus the hidden set. Changed at
    /// runtime by move mode and the `1`-`5` keys (see `App`); this is just
    /// its starting point.
    #[serde(
        default = "default_component_order",
        deserialize_with = "deserialize_component_order"
    )]
    pub component_order: Vec<u8>,
    /// Which of the five numbered rows start hidden, by number. Absent
    /// (the default) means "derive hidden from `component_order`: any
    /// number it leaves out starts hidden" (the hand-authored shorthand
    /// described above). Present — even as `[]` — means `component_order`
    /// is instead the full stacking order including hidden rows, each at
    /// its own last-known position, and hidden is exactly this list; this
    /// is the round-trippable form `save_component_order` itself writes,
    /// so a hidden row reappears where it was, even across a restart.
    #[serde(default, deserialize_with = "deserialize_hidden_components")]
    pub hidden_components: Option<Vec<u8>>,
    /// Border color for the row currently picked up in move mode.
    #[serde(
        default = "default_move_highlight_color",
        deserialize_with = "deserialize_color"
    )]
    pub move_highlight_color: Color,
}

// Deriving `Default` would give `component_order` an empty `Vec` (via
// `Vec::default()`), breaking anything indexing into it on a bare
// `AppConfig::default()`/`Config::default()` (as many tests do) rather
// than going through `Config::new()`'s TOML-driven default.
impl Default for AppConfig {
    fn default() -> Self {
        Self {
            debug: false,
            // Matches the built-in `config.toml`'s `update_ms`, so the two defaults agree.
            update_ms: 1000,
            component_order: default_component_order(),
            hidden_components: None,
            move_highlight_color: default_move_highlight_color(),
        }
    }
}

fn default_component_order() -> Vec<u8> {
    vec![1, 2, 3, 4, 5]
}

fn default_move_highlight_color() -> Color {
    // Goes through `parse_color` (rather than `Color::Yellow` directly) so
    // this matches exactly what the built-in `config.toml`'s own
    // `move_highlight_color = "yellow"` resolves to (`Color::Indexed(3)`,
    // this codebase's ANSI-palette convention for named colors) — the two
    // defaults would otherwise silently disagree.
    parse_color("yellow").expect("\"yellow\" is a color parse_color recognizes")
}

/// Rejects anything `parse_color` doesn't recognize: a rich-style color
/// word such as `"yellow"`, `"bright_red"`, `"color(123)"`, `"rgb(1,2,3)"`,
/// `"#1a2b3c"`, or `"default"`. Shared by [`AppConfig::move_highlight_color`]
/// and every [`Theme`] field.
fn deserialize_color<'de, D>(deserializer: D) -> Result<Color, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = String::deserialize(deserializer)?;
    parse_color(&raw).ok_or_else(|| serde::de::Error::custom(format!("unrecognized color {raw:?}")))
}

/// Writes `order` as `brt.toml`'s `component_order` and `hidden` as its
/// `hidden_components`, under `config_dir`, creating the file (and
/// `config_dir`, if missing) when neither exists yet, and leaving
/// everything else already in the file — other keys, comments, formatting
/// — untouched. `order` should be the full stacking order (hidden rows
/// included, each at its own position), paired with `hidden_components`
/// naming which of them are hidden, so a hidden row reappears where it
/// was once shown again — see `AppConfig::hidden_components`'s doc
/// comment. Called when the user drops a row in move mode or hides/shows
/// one with its number key, so the result survives a restart.
pub fn save_component_order(order: &[u8], hidden: &[u8], config_dir: &Path) -> Result<()> {
    std::fs::create_dir_all(config_dir)?;
    let path = config_dir.join("brt.toml");
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let mut doc = existing.parse::<toml_edit::DocumentMut>()?;
    let to_array =
        |numbers: &[u8]| -> toml_edit::Array { numbers.iter().map(|&n| n as i64).collect() };
    doc["component_order"] = toml_edit::value(to_array(order));
    doc["hidden_components"] = toml_edit::value(to_array(hidden));
    std::fs::write(path, doc.to_string())?;
    Ok(())
}

/// Shared by `component_order` and `hidden_components`: both are lists of
/// row numbers where `App` assumes each of `1..=5` appears at most once.
fn reject_duplicate_or_out_of_range(numbers: &[u8]) -> std::result::Result<(), String> {
    let mut deduped = numbers.to_vec();
    deduped.sort_unstable();
    deduped.dedup();
    if deduped.len() != numbers.len() || deduped.iter().any(|n| !(1..=5).contains(n)) {
        return Err(format!(
            "must contain each of 1, 2, 3, 4 and 5 at most once, got {numbers:?}"
        ));
    }
    Ok(())
}

/// Rejects anything containing a number outside `1..=5` or more than once;
/// `App` indexes into this positionally and assumes each of those 5
/// numbers at most once. Accepts a short list (naming only some of
/// `1..=5`), or even an empty one, as-is — the numbers left out are
/// what `RowArrangement::from_component_order` (`app.rs`) hides by
/// default, not something this layer completes or judges.
fn deserialize_component_order<'de, D>(deserializer: D) -> Result<Vec<u8>, D::Error>
where
    D: Deserializer<'de>,
{
    let order = Vec::<u8>::deserialize(deserializer)?;
    reject_duplicate_or_out_of_range(&order)
        .map_err(|err| serde::de::Error::custom(format!("component_order {err}")))?;
    Ok(order)
}

/// Rejects anything containing a number outside `1..=5` or more than once,
/// same as `deserialize_component_order`. Only invoked when the key is
/// actually present — see `AppConfig::hidden_components`'s doc comment for
/// why that presence/absence distinction matters.
fn deserialize_hidden_components<'de, D>(deserializer: D) -> Result<Option<Vec<u8>>, D::Error>
where
    D: Deserializer<'de>,
{
    let hidden = Vec::<u8>::deserialize(deserializer)?;
    reject_duplicate_or_out_of_range(&hidden)
        .map_err(|err| serde::de::Error::custom(format!("hidden_components {err}")))?;
    Ok(Some(hidden))
}

/// The app's fully-resolved configuration; build with [`Config::new`].
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Config {
    #[serde(default, flatten)]
    pub config: AppConfig,
    #[serde(default)]
    pub keybindings: KeyBindings,
    #[serde(default)]
    pub styles: Styles,
    // Read by each component's `register_config_handler`, landing in the
    // following changesets of #15 — not yet wired up as of this one.
    #[allow(dead_code)]
    #[serde(default)]
    pub theme: Theme,
}

/// `CARGO_CRATE_NAME`, upper-cased (e.g. `BRT`): the prefix for this
/// project's env vars (`BRT_DATA`, `BRT_CONFIG`, `BRT_LOG_LEVEL`).
pub fn project_name() -> &'static str {
    static PROJECT_NAME: OnceLock<String> = OnceLock::new();
    PROJECT_NAME.get_or_init(|| env!("CARGO_CRATE_NAME").to_uppercase())
}

/// `$BRT_DATA`, cached for the rest of the process on first read.
fn data_folder() -> &'static Option<PathBuf> {
    static DATA_FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
    DATA_FOLDER.get_or_init(|| {
        env::var(format!("{}_DATA", project_name()))
            .ok()
            .map(PathBuf::from)
    })
}

/// `$BRT_CONFIG`, cached for the rest of the process on first read.
fn config_folder() -> &'static Option<PathBuf> {
    static CONFIG_FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
    CONFIG_FOLDER.get_or_init(|| {
        env::var(format!("{}_CONFIG", project_name()))
            .ok()
            .map(PathBuf::from)
    })
}

impl Config {
    /// Loads the built-in `config.toml` defaults, layers an optional
    /// `brt.toml` from the config dir on top, then fills in any
    /// keybinding/style the user's file doesn't override from the
    /// defaults, so `brt.toml` only needs to contain overrides.
    pub fn new() -> Result<Self, config::ConfigError> {
        Self::from_dir(&get_config_dir())
    }

    /// [`Config::new`] with an explicit config directory, so tests don't
    /// depend on (or share) the process-wide `BRT_CONFIG` lookup.
    fn from_dir(config_dir: &Path) -> Result<Self, config::ConfigError> {
        let default_config: Config = toml::from_str(CONFIG).unwrap();
        // The built-in defaults go in as the lowest-priority source, so
        // settings in `AppConfig` (not just keybindings/styles, which are
        // merged by hand below) get their defaults when `brt.toml` omits them.
        let mut builder = config::Config::builder()
            .add_source(config::File::from_str(CONFIG, config::FileFormat::Toml));

        let config_files = [("brt.toml", config::FileFormat::Toml)];
        let mut found_config = false;
        for (file, format) in &config_files {
            let source = config::File::from(config_dir.join(file))
                .format(*format)
                .required(false);
            builder = builder.add_source(source);
            if config_dir.join(file).exists() {
                found_config = true
            }
        }
        if !found_config {
            info!("No user configuration file found; using built-in defaults");
        }

        let mut cfg: Self = builder.build()?.try_deserialize()?;

        // A zero interval becomes an infinite update rate, and so a
        // zero-length `interval()` in tui.rs, which panics.
        if cfg.config.update_ms == 0 {
            return Err(config::ConfigError::Message(
                "update_ms must be greater than 0".to_string(),
            ));
        }

        for (mode, default_bindings) in default_config.keybindings.iter() {
            let user_bindings = cfg.keybindings.entry(*mode).or_default();
            for (key, cmd) in default_bindings.iter() {
                user_bindings
                    .entry(key.clone())
                    .or_insert_with(|| cmd.clone());
            }
        }
        for (mode, default_styles) in default_config.styles.iter() {
            let user_styles = cfg.styles.entry(*mode).or_default();
            for (style_key, style) in default_styles.iter() {
                user_styles.entry(style_key.clone()).or_insert(*style);
            }
        }

        Ok(cfg)
    }
}

/// `$BRT_DATA` if set, else the platform's standard data dir, else `./.data`.
pub fn get_data_dir() -> PathBuf {
    let directory = if let Some(s) = data_folder().clone() {
        s
    } else if let Some(proj_dirs) = project_directory() {
        proj_dirs.data_local_dir().to_path_buf()
    } else {
        PathBuf::from(".").join(".data")
    };
    directory
}

/// `$BRT_CONFIG` if set, else the platform's standard config dir, else `./.config`.
pub fn get_config_dir() -> PathBuf {
    let directory = if let Some(s) = config_folder().clone() {
        s
    } else if let Some(proj_dirs) = project_directory() {
        proj_dirs.config_local_dir().to_path_buf()
    } else {
        PathBuf::from(".").join(".config")
    };
    directory
}

fn project_directory() -> Option<ProjectDirs> {
    ProjectDirs::from("com", "elevenbits", env!("CARGO_PKG_NAME"))
}

/// Per-[`Mode`] map from a key sequence (e.g. `<ctrl-c>`, or `<g><g>` for a
/// multi-key chord) to the [`Action`] it triggers. Deserializes from the
/// string form via [`parse_key_sequence`].
#[derive(Clone, Debug, Default, Deref, DerefMut)]
pub struct KeyBindings(pub HashMap<Mode, HashMap<Vec<KeyEvent>, Action>>);

impl<'de> Deserialize<'de> for KeyBindings {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let parsed_map = HashMap::<Mode, HashMap<String, Action>>::deserialize(deserializer)?;

        let keybindings = parsed_map
            .into_iter()
            .map(|(mode, inner_map)| {
                let converted_inner_map = inner_map
                    .into_iter()
                    .map(|(key_str, cmd)| {
                        parse_key_sequence(&key_str)
                            .map(|keys| (keys, cmd))
                            .map_err(serde::de::Error::custom)
                    })
                    .collect::<Result<HashMap<_, _>, D::Error>>()?;
                Ok((mode, converted_inner_map))
            })
            .collect::<Result<HashMap<_, _>, D::Error>>()?;

        Ok(KeyBindings(keybindings))
    }
}

fn parse_key_event(raw: &str) -> Result<KeyEvent, String> {
    let raw_lower = raw.to_ascii_lowercase();
    let (remaining, modifiers) = extract_modifiers(&raw_lower);
    parse_key_code_with_modifiers(remaining, modifiers)
}

fn extract_modifiers(raw: &str) -> (&str, KeyModifiers) {
    let mut modifiers = KeyModifiers::empty();
    let mut current = raw;

    loop {
        match current {
            rest if rest.starts_with("ctrl-") => {
                modifiers.insert(KeyModifiers::CONTROL);
                current = &rest[5..];
            }
            rest if rest.starts_with("alt-") => {
                modifiers.insert(KeyModifiers::ALT);
                current = &rest[4..];
            }
            rest if rest.starts_with("shift-") => {
                modifiers.insert(KeyModifiers::SHIFT);
                current = &rest[6..];
            }
            _ => break, // break out of the loop if no known prefix is detected
        };
    }

    (current, modifiers)
}

fn parse_key_code_with_modifiers(
    raw: &str,
    mut modifiers: KeyModifiers,
) -> Result<KeyEvent, String> {
    let c = match raw {
        "esc" => KeyCode::Esc,
        "enter" => KeyCode::Enter,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        "backtab" => {
            modifiers.insert(KeyModifiers::SHIFT);
            KeyCode::BackTab
        }
        "backspace" => KeyCode::Backspace,
        "delete" => KeyCode::Delete,
        "insert" => KeyCode::Insert,
        "f1" => KeyCode::F(1),
        "f2" => KeyCode::F(2),
        "f3" => KeyCode::F(3),
        "f4" => KeyCode::F(4),
        "f5" => KeyCode::F(5),
        "f6" => KeyCode::F(6),
        "f7" => KeyCode::F(7),
        "f8" => KeyCode::F(8),
        "f9" => KeyCode::F(9),
        "f10" => KeyCode::F(10),
        "f11" => KeyCode::F(11),
        "f12" => KeyCode::F(12),
        "space" => KeyCode::Char(' '),
        "hyphen" => KeyCode::Char('-'),
        "minus" => KeyCode::Char('-'),
        "tab" => KeyCode::Tab,
        c if c.len() == 1 => {
            let mut c = c.chars().next().unwrap();
            if modifiers.contains(KeyModifiers::SHIFT) {
                c = c.to_ascii_uppercase();
            }
            KeyCode::Char(c)
        }
        _ => return Err(format!("Unable to parse {raw}")),
    };
    Ok(KeyEvent::new(c, modifiers))
}

/// Parses a chord string like `"<ctrl-c>"` or `"<g><g>"` into one or more
/// `KeyEvent`s, splitting on `><` for multi-key sequences.
pub fn parse_key_sequence(raw: &str) -> Result<Vec<KeyEvent>, String> {
    if raw.chars().filter(|c| *c == '>').count() != raw.chars().filter(|c| *c == '<').count() {
        return Err(format!("Unable to parse `{raw}`"));
    }
    let raw = if !raw.contains("><") {
        let raw = raw.strip_prefix('<').unwrap_or(raw);
        let raw = raw.strip_suffix('>').unwrap_or(raw);
        raw
    } else {
        raw
    };
    let sequences = raw
        .split("><")
        .map(|seq| {
            if let Some(s) = seq.strip_prefix('<') {
                s
            } else if let Some(s) = seq.strip_suffix('>') {
                s
            } else {
                seq
            }
        })
        .collect::<Vec<_>>();

    sequences.into_iter().map(parse_key_event).collect()
}

/// Per-[`Mode`] map from a UI element name to its [`Style`]. Deserializes
/// from the `"bold red on blue"`-style string form via [`parse_style()`].
///
/// Nothing reads `Config.styles` yet — this, [`parse_style()`], and
/// [`process_color_string()`] remain unused scaffolding, left in place
/// for a possible future per-element bold/underline/background style
/// feature, distinct from [`Theme`] (the color palette added for
/// [#15](https://github.com/jw/brt/issues/15)). Don't remove as dead
/// code. Note for whoever picks this up: [`parse_color()`] speaks the
/// `parse-style` crate's rich-style syntax (`"bright_red"`,
/// `"color(123)"`, `"rgb(10,20,30)"`, `"#1a2b3c"`, `"default"`), but
/// [`process_color_string()`] still strips the older btop-style
/// space-prefixed `"bold "`/`"underline "`/`"bright "` words before
/// calling it — so e.g. `"bright red"` (space, not underscore) no
/// longer resolves through that path. Decide whether to adopt
/// rich-style syntax end-to-end or keep the two-layer approach.
#[derive(Clone, Debug, Default, Deref, DerefMut)]
pub struct Styles(pub HashMap<Mode, HashMap<String, Style>>);

/// The color palette ([#15](https://github.com/jw/brt/issues/15)):
/// a flat `role-name -> color` map, deserialized straight from hex/
/// rich-style strings via [`deserialize_color()`]. Modeled on btop's own
/// theme format (`Default_theme` in btop's `btop_theme.cpp`), which is
/// colors only — no modifiers — so unlike [`Styles`] there's no
/// `"bold "`/`"on "` string layer to parse.
///
/// `gradient_low`/`gradient_mid`/`gradient_high` are the 3-stop
/// gradient every bar/braille meter interpolates across (see
/// [`crate::components::graph::block_bar()`] and
/// [`crate::components::graph::braille_graph()`]), matching btop's
/// `cpu_start`/`cpu_mid`/`cpu_end` (and its two-pass linear
/// interpolation in `generateGradients`). `meter_bg` is a meter's
/// near-idle grey, matching btop's `meter_bg`. `cpu_box`/`mem_box`/
/// `disk_box`/`net_box`/`proc_box` are each panel's unhighlighted
/// border color, matching btop's per-box theme roles (`disk_box` has
/// no btop equivalent — brt's disk panel doesn't exist in btop).
/// `proc_misc`/`kill_confirm_bg` are the process list's own highlight
/// and kill-confirmation colors (`proc_misc` also matches btop's role
/// of the same name).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Theme {
    #[serde(deserialize_with = "deserialize_color")]
    pub cpu_box: Color,
    #[serde(deserialize_with = "deserialize_color")]
    pub mem_box: Color,
    #[serde(deserialize_with = "deserialize_color")]
    pub disk_box: Color,
    #[serde(deserialize_with = "deserialize_color")]
    pub net_box: Color,
    #[serde(deserialize_with = "deserialize_color")]
    pub proc_box: Color,
    #[serde(deserialize_with = "deserialize_color")]
    pub proc_misc: Color,
    #[serde(deserialize_with = "deserialize_color")]
    pub kill_confirm_bg: Color,
    #[serde(deserialize_with = "deserialize_color")]
    pub meter_bg: Color,
    #[serde(deserialize_with = "deserialize_color")]
    pub gradient_low: Color,
    #[serde(deserialize_with = "deserialize_color")]
    pub gradient_mid: Color,
    #[serde(deserialize_with = "deserialize_color")]
    pub gradient_high: Color,
}

impl<'de> Deserialize<'de> for Styles {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let parsed_map = HashMap::<Mode, HashMap<String, String>>::deserialize(deserializer)?;

        let styles = parsed_map
            .into_iter()
            .map(|(mode, inner_map)| {
                let converted_inner_map = inner_map
                    .into_iter()
                    .map(|(str, style)| (str, parse_style(&style)))
                    .collect();
                (mode, converted_inner_map)
            })
            .collect();

        Ok(Styles(styles))
    }
}

/// Finds the byte offset of the first case-insensitive `"on "` in `line`,
/// matched directly against `line`'s own bytes (rather than a lowercased
/// copy, whose byte offsets can diverge from the original's — e.g. `"Å"`
/// lowercases to the shorter `"å"` — and aren't safe to reuse on it).
fn find_on_marker(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    line.char_indices().find_map(|(i, _)| {
        let end = i.checked_add(3)?;
        (end <= bytes.len() && bytes[i..end].eq_ignore_ascii_case(b"on ")).then_some(i)
    })
}

/// Parses a style string like `"underline red on blue"` into foreground
/// color, background color (after `"on "`), and modifiers.
pub fn parse_style(line: &str) -> Style {
    let (foreground, background) = line.split_at(find_on_marker(line).unwrap_or(line.len()));
    let foreground = process_color_string(foreground);
    let background = process_color_string(&background.replace("on ", ""));

    let mut style = Style::default();
    if let Some(fg) = parse_color(&foreground.0) {
        style = style.fg(fg);
    }
    if let Some(bg) = parse_color(&background.0) {
        style = style.bg(bg);
    }
    style = style.add_modifier(foreground.1 | background.1);
    style
}

fn process_color_string(color_str: &str) -> (String, Modifier) {
    let color = color_str
        .replace("grey", "gray")
        .replace("bright ", "")
        .replace("bold ", "")
        .replace("underline ", "")
        .replace("inverse ", "");

    let mut modifiers = Modifier::empty();
    if color_str.contains("underline") {
        modifiers |= Modifier::UNDERLINED;
    }
    if color_str.contains("bold") {
        modifiers |= Modifier::BOLD;
    }
    if color_str.contains("inverse") {
        modifiers |= Modifier::REVERSED;
    }

    (color, modifiers)
}

/// Parses a single rich-style color word (e.g. `"yellow"`, `"bright_red"`,
/// `"color(123)"`, `"rgb(10,20,30)"`, `"#1a2b3c"`, `"default"`) via the
/// `parse-style` crate's [`rich`-compatible syntax][syntax].
///
/// [syntax]: https://rich.readthedocs.io/en/stable/style.html
fn parse_color(s: &str) -> Option<Color> {
    s.trim().parse::<parse_style::Color>().ok().map(Color::from)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    // Config::new() resolves its config directory from the BRT_CONFIG env
    // var via config_folder(), cached for the rest of the process by an
    // OnceLock. Point it at an empty temp dir before either test below
    // calls Config::new(), so they don't depend on whatever real config
    // directory happens to exist on the machine running `cargo test`.
    fn use_isolated_config_dir() {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            let dir = std::env::temp_dir().join("brt-test-config");
            std::fs::create_dir_all(&dir).unwrap();
            std::env::set_var("BRT_CONFIG", dir);
        });
    }

    // Unlike `use_isolated_config_dir`'s single shared directory (fine for
    // read-only tests), a `save_component_order` test actually writes a
    // file, so each one gets its own throwaway directory to avoid stepping
    // on the others (or on anything `BRT_CONFIG` already points at).
    fn unique_temp_dir() -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("brt-test-save-{nanos}"))
    }

    #[test]
    fn test_parse_style_default() {
        let style = parse_style("");
        assert_eq!(style, Style::default());
    }

    // Regression test for https://github.com/jw/brt/issues/82: lowercasing
    // can change a string's byte length (U+212B "Å" lowercases to the
    // 2-byte "å", down from 3 bytes), so an index found in the lowercased
    // copy doesn't necessarily land on a char boundary in the original —
    // `split_at` panics instead of just parsing it wrong.
    #[test]
    fn parse_style_does_not_panic_on_unicode_that_shrinks_when_lowercased() {
        parse_style("\u{212B}on blue");
    }

    #[test]
    fn test_parse_style_foreground() {
        let style = parse_style("red");
        assert_eq!(style.fg, Some(Color::Indexed(1)));
    }

    #[test]
    fn test_parse_style_background() {
        let style = parse_style("on blue");
        assert_eq!(style.bg, Some(Color::Indexed(4)));
    }

    #[test]
    fn test_parse_style_modifiers() {
        let style = parse_style("underline red on blue");
        assert_eq!(style.fg, Some(Color::Indexed(1))); // red
        assert_eq!(style.bg, Some(Color::Indexed(4))); // blue
    }

    #[test]
    fn test_process_color_string() {
        let (color, modifiers) = process_color_string("underline bold inverse gray");
        assert_eq!(color, "gray");
        assert!(modifiers.contains(Modifier::UNDERLINED));
        assert!(modifiers.contains(Modifier::BOLD));
        assert!(modifiers.contains(Modifier::REVERSED));
    }

    #[test]
    fn parse_color_recognizes_color_index_syntax() {
        let color = parse_color("color(123)");
        assert_eq!(color, Some(Color::Indexed(123)));
    }

    #[test]
    fn parse_color_recognizes_rgb_syntax() {
        let color = parse_color("rgb(10,20,30)");
        assert_eq!(color, Some(Color::Rgb(10, 20, 30)));
    }

    #[test]
    fn parse_color_recognizes_hex_syntax() {
        let color = parse_color("#1a2b3c");
        assert_eq!(color, Some(Color::Rgb(0x1a, 0x2b, 0x3c)));
    }

    #[test]
    fn parse_color_treats_default_as_terminal_reset() {
        let color = parse_color("default");
        assert_eq!(color, Some(Color::Reset));
    }

    #[test]
    fn parse_color_is_case_insensitive() {
        let color = parse_color("RED");
        assert_eq!(color, Some(Color::Indexed(1)));
    }

    #[test]
    fn parse_color_recognizes_bright_named_colors() {
        let color = parse_color("bright_red");
        assert_eq!(color, Some(Color::Indexed(9)));
    }

    #[test]
    fn test_parse_color_unknown() {
        let color = parse_color("unknown");
        assert_eq!(color, None);
    }

    // Regression tests for https://github.com/jw/brt/issues/82: the old
    // hand-rolled parser indexed raw bytes and did unchecked `u8` arithmetic,
    // so a short or out-of-range value panicked instead of being rejected.

    #[test]
    fn parse_color_rejects_a_truncated_rgb_value_without_panicking() {
        assert_eq!(parse_color("rgb"), None);
        assert_eq!(parse_color("rgb12"), None);
    }

    #[test]
    fn parse_color_rejects_an_out_of_range_color_index() {
        assert_eq!(parse_color("color(999)"), None);
    }

    // Regression test for https://github.com/jw/brt/issues/84: the
    // old "bright colorN" syntax silently computed the wrong index
    // (`u8::wrapping_shl(8)` is always 0). It's no longer part of the
    // accepted syntax at all, so it's now rejected outright.
    #[test]
    fn parse_color_rejects_the_retired_bright_colorn_syntax() {
        assert_eq!(parse_color("bright color5"), None);
    }

    #[test]
    fn test_config() -> Result<()> {
        use_isolated_config_dir();
        let c = Config::new()?;
        assert_eq!(
            c.keybindings
                .get(&Mode::Home)
                .unwrap()
                .get(&parse_key_sequence("<q>").unwrap_or_default())
                .unwrap(),
            &Action::Quit
        );
        Ok(())
    }

    #[test]
    fn the_built_in_config_binds_the_2_key_to_toggling_component_2() {
        use_isolated_config_dir();
        let c = Config::new().unwrap();
        assert_eq!(
            c.keybindings
                .get(&Mode::Home)
                .unwrap()
                .get(&parse_key_sequence("<2>").unwrap_or_default())
                .unwrap(),
            &Action::ToggleComponent(2)
        );
    }

    #[test]
    fn the_built_in_config_binds_left_and_right_to_cycling_the_sort_column() {
        use_isolated_config_dir();
        let c = Config::new().unwrap();
        let home_keys = c.keybindings.get(&Mode::Home).unwrap();
        assert_eq!(
            home_keys.get(&parse_key_sequence("<left>").unwrap_or_default()),
            Some(&Action::PreviousProcessSortColumn)
        );
        assert_eq!(
            home_keys.get(&parse_key_sequence("<right>").unwrap_or_default()),
            Some(&Action::NextProcessSortColumn)
        );
    }

    #[test]
    fn the_built_in_config_binds_the_m_key_to_entering_move_mode() {
        use_isolated_config_dir();
        let c = Config::new().unwrap();
        assert_eq!(
            c.keybindings
                .get(&Mode::Home)
                .unwrap()
                .get(&parse_key_sequence("<m>").unwrap_or_default())
                .unwrap(),
            &Action::EnterMoveMode
        );
    }

    #[test]
    fn the_built_in_config_binds_the_f_key_to_entering_filter_mode() {
        use_isolated_config_dir();
        let c = Config::new().unwrap();
        assert_eq!(
            c.keybindings
                .get(&Mode::Home)
                .unwrap()
                .get(&parse_key_sequence("<f>").unwrap_or_default())
                .unwrap(),
            &Action::EnterFilterMode
        );
    }

    #[test]
    fn the_built_in_config_binds_filter_mode_keys() {
        use_isolated_config_dir();
        let c = Config::new().unwrap();
        let filter_keys = c.keybindings.get(&Mode::Filter).unwrap();
        assert_eq!(
            filter_keys.get(&parse_key_sequence("<esc>").unwrap_or_default()),
            Some(&Action::CancelFilter)
        );
        assert_eq!(
            filter_keys.get(&parse_key_sequence("<enter>").unwrap_or_default()),
            Some(&Action::ConfirmFilter)
        );
        assert_eq!(
            filter_keys.get(&parse_key_sequence("<backspace>").unwrap_or_default()),
            Some(&Action::FilterBackspace)
        );
    }

    #[test]
    fn the_built_in_config_binds_move_mode_keys() {
        use_isolated_config_dir();
        let c = Config::new().unwrap();
        let move_keys = c.keybindings.get(&Mode::Move).unwrap();
        assert_eq!(
            move_keys.get(&parse_key_sequence("<1>").unwrap_or_default()),
            Some(&Action::PickComponent(1))
        );
        assert_eq!(
            move_keys.get(&parse_key_sequence("<up>").unwrap_or_default()),
            Some(&Action::MoveComponentUp)
        );
        assert_eq!(
            move_keys.get(&parse_key_sequence("<down>").unwrap_or_default()),
            Some(&Action::MoveComponentDown)
        );
        assert_eq!(
            move_keys.get(&parse_key_sequence("<m>").unwrap_or_default()),
            Some(&Action::ExitMoveMode)
        );
        assert_eq!(
            move_keys.get(&parse_key_sequence("<enter>").unwrap_or_default()),
            Some(&Action::ExitMoveMode)
        );
        assert_eq!(
            move_keys.get(&parse_key_sequence("<space>").unwrap_or_default()),
            Some(&Action::ExitMoveMode)
        );
        assert_eq!(
            move_keys.get(&parse_key_sequence("<esc>").unwrap_or_default()),
            Some(&Action::CancelMoveMode)
        );
    }

    #[test]
    fn save_component_order_creates_brt_toml_when_none_exists() {
        let dir = unique_temp_dir();

        save_component_order(&[2, 1, 4, 3, 5], &[], &dir).unwrap();

        let written = std::fs::read_to_string(dir.join("brt.toml")).unwrap();
        let parsed: Config = toml::from_str(&written).unwrap();
        assert_eq!(parsed.config.component_order, vec![2, 1, 4, 3, 5]);
    }

    #[test]
    fn save_component_order_preserves_unrelated_existing_content() {
        let dir = unique_temp_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("brt.toml"),
            "# a comment the user wrote\n\
             [keybindings.home]\n\
             \"<x>\" = \"Quit\"\n",
        )
        .unwrap();

        save_component_order(&[3, 1, 2, 4, 5], &[], &dir).unwrap();

        let written = std::fs::read_to_string(dir.join("brt.toml")).unwrap();
        assert!(written.contains("# a comment the user wrote"));
        assert!(written.contains("\"<x>\" = \"Quit\""));
        let parsed: Config = toml::from_str(&written).unwrap();
        assert_eq!(parsed.config.component_order, vec![3, 1, 2, 4, 5]);
    }

    #[test]
    fn save_component_order_overwrites_an_existing_value_in_place() {
        let dir = unique_temp_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("brt.toml"), "component_order = [1, 2, 3, 4, 5]\n").unwrap();

        save_component_order(&[5, 4, 3, 2, 1], &[], &dir).unwrap();

        let written = std::fs::read_to_string(dir.join("brt.toml")).unwrap();
        assert_eq!(written.matches("component_order").count(), 1);
        let parsed: Config = toml::from_str(&written).unwrap();
        assert_eq!(parsed.config.component_order, vec![5, 4, 3, 2, 1]);
    }

    #[test]
    fn save_component_order_also_writes_hidden_components() {
        let dir = unique_temp_dir();

        save_component_order(&[2, 1, 3, 4, 5], &[2, 3], &dir).unwrap();

        let written = std::fs::read_to_string(dir.join("brt.toml")).unwrap();
        let parsed: Config = toml::from_str(&written).unwrap();
        assert_eq!(parsed.config.component_order, vec![2, 1, 3, 4, 5]);
        assert_eq!(parsed.config.hidden_components, Some(vec![2, 3]));
    }

    #[test]
    fn save_component_order_overwrites_an_existing_hidden_components_in_place() {
        let dir = unique_temp_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("brt.toml"),
            "component_order = [1, 2, 3, 4, 5]\nhidden_components = [1]\n",
        )
        .unwrap();

        save_component_order(&[5, 4, 3, 2, 1], &[4], &dir).unwrap();

        let written = std::fs::read_to_string(dir.join("brt.toml")).unwrap();
        assert_eq!(written.matches("hidden_components").count(), 1);
        let parsed: Config = toml::from_str(&written).unwrap();
        assert_eq!(parsed.config.hidden_components, Some(vec![4]));
    }

    #[test]
    fn component_order_defaults_to_1_2_3_4_5_when_no_config_file_is_present() {
        use_isolated_config_dir();
        let c = Config::new().unwrap();
        assert_eq!(c.config.component_order, vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn component_order_accepts_a_permutation_of_1_2_3_4_5() {
        let c: Config = toml::from_str("component_order = [2, 1, 4, 3, 5]").unwrap();
        assert_eq!(c.config.component_order, vec![2, 1, 4, 3, 5]);
    }

    #[test]
    fn component_order_rejects_a_duplicate_number() {
        let result: Result<Config, _> = toml::from_str("component_order = [1, 1, 3, 4, 5]");
        assert!(result.is_err());
    }

    #[test]
    fn component_order_rejects_a_number_outside_1_to_5() {
        let result: Result<Config, _> = toml::from_str("component_order = [1, 2, 3, 4, 6]");
        assert!(result.is_err());
    }

    #[test]
    fn component_order_accepts_a_short_list_naming_only_some_components() {
        // A number left out of `component_order` means "start hidden" (see
        // `RowArrangement::from_component_order` in `app.rs`) — this layer
        // just validates, it doesn't complete the list to all 5.
        let c: Config = toml::from_str("component_order = [1, 2, 5]").unwrap();
        assert_eq!(c.config.component_order, vec![1, 2, 5]);
    }

    #[test]
    fn component_order_rejects_a_duplicate_number_in_a_short_list() {
        let result: Result<Config, _> = toml::from_str("component_order = [1, 1, 3]");
        assert!(result.is_err());
    }

    #[test]
    fn component_order_rejects_a_number_outside_1_to_5_in_a_short_list() {
        let result: Result<Config, _> = toml::from_str("component_order = [1, 2, 6]");
        assert!(result.is_err());
    }

    #[test]
    fn component_order_accepts_an_empty_list() {
        let c: Config = toml::from_str("component_order = []").unwrap();
        assert_eq!(c.config.component_order, Vec::<u8>::new());
    }

    #[test]
    fn hidden_components_defaults_to_none_when_absent() {
        let c = Config::default();
        assert_eq!(c.config.hidden_components, None);
    }

    #[test]
    fn hidden_components_accepts_a_list_of_valid_numbers() {
        let c: Config = toml::from_str("hidden_components = [2, 4]").unwrap();
        assert_eq!(c.config.hidden_components, Some(vec![2, 4]));
    }

    #[test]
    fn hidden_components_rejects_a_duplicate_number() {
        let result: Result<Config, _> = toml::from_str("hidden_components = [2, 2]");
        assert!(result.is_err());
    }

    #[test]
    fn hidden_components_rejects_a_number_outside_1_to_5() {
        let result: Result<Config, _> = toml::from_str("hidden_components = [0]");
        assert!(result.is_err());
    }

    #[test]
    fn move_highlight_color_defaults_to_yellow_when_no_config_file_is_present() {
        use_isolated_config_dir();
        let c = Config::new().unwrap();
        assert_eq!(c.config.move_highlight_color, Color::Indexed(3)); // yellow
    }

    #[test]
    fn move_highlight_color_accepts_a_recognized_color_name() {
        let c: Config = toml::from_str("move_highlight_color = \"red\"").unwrap();
        assert_eq!(c.config.move_highlight_color, Color::Indexed(1));
    }

    #[test]
    fn move_highlight_color_rejects_an_unrecognized_color() {
        let result: Result<Config, _> = toml::from_str("move_highlight_color = \"zzz\"");
        assert!(result.is_err());
    }

    #[test]
    fn debug_defaults_to_false_when_no_config_file_is_present() {
        use_isolated_config_dir();
        let c = Config::new().unwrap();
        assert_eq!(
            c.config.debug, false,
            "no brt.toml exists in the test environment, so the built-in default should apply"
        );
    }

    #[test]
    fn update_ms_defaults_to_1000_when_no_config_file_is_present() {
        use_isolated_config_dir();
        let c = Config::new().unwrap();
        assert_eq!(c.config.update_ms, 1000);
    }

    // Each test gets its own directory, since they run in parallel.
    fn config_dir_with_brt_toml(name: &str, contents: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("brt-test-config-{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("brt.toml"), contents).unwrap();
        dir
    }

    #[test]
    fn update_ms_in_brt_toml_overrides_the_default() {
        let dir = config_dir_with_brt_toml("update-ms-override", "update_ms = 500\n");
        let c = Config::from_dir(&dir).unwrap();
        assert_eq!(c.config.update_ms, 500);
        // Keybindings still come from the built-in defaults.
        assert!(c
            .keybindings
            .get(&Mode::Home)
            .unwrap()
            .contains_key(&parse_key_sequence("<q>").unwrap()));
    }

    #[test]
    fn a_single_theme_key_in_brt_toml_overrides_just_that_color() {
        let dir = config_dir_with_brt_toml("theme-override", "[theme]\nproc_misc = \"blue\"\n");
        let c = Config::from_dir(&dir).unwrap();
        assert_eq!(c.theme.proc_misc, parse_color("blue").unwrap());
        // Every other theme color still comes from the built-in defaults.
        assert_eq!(c.theme.cpu_box, parse_color("#556d59").unwrap());
    }

    #[test]
    fn update_ms_of_zero_is_rejected_instead_of_crashing_later() {
        let dir = config_dir_with_brt_toml("update-ms-zero", "update_ms = 0\n");
        assert!(Config::from_dir(&dir).is_err());
    }

    #[test]
    fn an_unparsable_keybinding_in_brt_toml_is_rejected_instead_of_panicking() {
        let dir = config_dir_with_brt_toml(
            "bad-keybinding",
            "[keybindings.home]\n\"<ctrl-not-a-key>\" = \"Quit\"\n",
        );
        assert!(Config::from_dir(&dir).is_err());
    }

    #[test]
    fn test_simple_keys() {
        assert_eq!(
            parse_key_event("a").unwrap(),
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::empty())
        );

        assert_eq!(
            parse_key_event("enter").unwrap(),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::empty())
        );

        assert_eq!(
            parse_key_event("esc").unwrap(),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::empty())
        );
    }

    #[test]
    fn test_with_modifiers() {
        assert_eq!(
            parse_key_event("ctrl-a").unwrap(),
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL)
        );

        assert_eq!(
            parse_key_event("alt-enter").unwrap(),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT)
        );

        assert_eq!(
            parse_key_event("shift-esc").unwrap(),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::SHIFT)
        );
    }

    #[test]
    fn test_multiple_modifiers() {
        assert_eq!(
            parse_key_event("ctrl-alt-a").unwrap(),
            KeyEvent::new(
                KeyCode::Char('a'),
                KeyModifiers::CONTROL | KeyModifiers::ALT
            )
        );

        assert_eq!(
            parse_key_event("ctrl-shift-enter").unwrap(),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL | KeyModifiers::SHIFT)
        );
    }

    #[test]
    fn parse_key_sequence_parses_a_single_key() {
        assert_eq!(
            parse_key_sequence("<q>").unwrap(),
            vec![KeyEvent::new(KeyCode::Char('q'), KeyModifiers::empty())]
        );
    }

    #[test]
    fn parse_key_sequence_parses_a_single_modified_key() {
        assert_eq!(
            parse_key_sequence("<Ctrl-c>").unwrap(),
            vec![KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)]
        );
    }

    #[test]
    fn parse_key_sequence_parses_a_multi_key_combo() {
        let g = KeyEvent::new(KeyCode::Char('g'), KeyModifiers::empty());

        assert_eq!(parse_key_sequence("<g><g>").unwrap(), vec![g, g]);
    }

    #[test]
    fn parse_key_sequence_rejects_mismatched_angle_brackets() {
        assert!(parse_key_sequence("<q").is_err());
    }

    #[test]
    fn test_invalid_keys() {
        assert!(parse_key_event("invalid-key").is_err());
        assert!(parse_key_event("ctrl-invalid-key").is_err());
    }

    #[test]
    fn test_case_insensitivity() {
        assert_eq!(
            parse_key_event("CTRL-a").unwrap(),
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL)
        );

        assert_eq!(
            parse_key_event("AlT-eNtEr").unwrap(),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT)
        );
    }
}
