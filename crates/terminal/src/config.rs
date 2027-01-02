//! Configuration loading and validation for the completion UI.
//!
//! The configuration surface is deliberately small. Keeping validation here
//! means the renderer can assume values read from disk are bounded while still
//! remaining defensive for callers that construct a [`Config`] directly.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

const MAX_ROWS: usize = 100;
const MAX_WIDTH: usize = 512;
const MAX_RESULTS: usize = 1_000;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct DiagnosticsConfig {
    pub project: bool,
}
impl Default for DiagnosticsConfig {
    fn default() -> Self {
        Self { project: true }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct QuickFixConfig {
    pub observe: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct TriggerConfig {
    pub vscode_light: bool,
    pub command: bool,
    pub subcommand: bool,
    pub option: bool,
    pub path: bool,
    pub environment: bool,
    pub history: bool,
    pub delay_ms: u64,
    pub min_chars: usize,
    pub characters: String,
}
impl Default for TriggerConfig {
    fn default() -> Self {
        Self {
            vscode_light: false,
            command: true,
            subcommand: true,
            option: true,
            path: true,
            environment: true,
            history: true,
            delay_ms: 0,
            min_chars: 0,
            characters: String::new(),
        }
    }
}
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct TriggerOverride {
    pub command: Option<bool>,
    pub subcommand: Option<bool>,
    pub option: Option<bool>,
    pub path: Option<bool>,
    pub environment: Option<bool>,
    pub history: Option<bool>,
    pub delay_ms: Option<u64>,
    pub min_chars: Option<usize>,
    pub characters: Option<String>,
}
fn validate_trigger(delay: u64, min: usize, chars: &str) -> Result<()> {
    if delay > 2000
        || min > 128
        || chars.chars().count() > 64
        || chars.chars().any(char::is_control)
    {
        bail!(
            "trigger requires delay_ms <= 2000, min_chars <= 128 and up to 64 printable characters"
        )
    }
    Ok(())
}

/// Top-level Blueberry configuration.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Absent on 0.5 installations; only an explicit migration stamps a version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema_version: Option<u32>,
    pub history: HistoryConfig,
    pub ui: UiConfig,
    pub completion: CompletionConfig,
    pub trigger: TriggerConfig,
    pub unix: UnixConfig,
    pub diagnostics: DiagnosticsConfig,
    pub quick_fix: QuickFixConfig,
    /// Offline overrides keyed by the full canonical command context.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub descriptions: BTreeMap<String, String>,
    pub keys: KeyBindings,
    pub learning: LearningConfig,
    pub specs: SpecsConfig,
    pub help: HelpConfig,
    pub resources: ResourceConfig,
    pub workbench: WorkbenchConfig,
    pub tools: BTreeMap<String, ToolConfig>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ToolConfig {
    pub language: Option<Language>,
    pub trigger: Option<TriggerOverride>,
    pub dynamic: Option<bool>,
    /// Explicit consent for live ROS graph discovery. Never implied by dynamic.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live_discovery: Option<bool>,
    pub help: Option<bool>,
    pub resources: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct KeyBindings {
    pub trigger: String,
    pub native: String,
    pub search: String,
    pub details: String,
    pub refresh: String,
    pub reload: String,
    pub resources: String,
    pub hub: String,
    pub protocol_prefix: String,
}
impl Default for KeyBindings {
    fn default() -> Self {
        Self {
            trigger: "Ctrl+Space".into(),
            native: "Ctrl+Alt+Space".into(),
            search: "Ctrl+Alt+F".into(),
            details: "F1".into(),
            refresh: "Ctrl+Alt+C".into(),
            reload: "Ctrl+Alt+R".into(),
            resources: "Ctrl+Alt+D".into(),
            hub: "Ctrl+Alt+P".into(),
            protocol_prefix: "F12".into(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResourceConfig {
    pub local_automatic: bool,
    pub remote_on_demand: bool,
    pub cache_seconds: u64,
}
impl Default for ResourceConfig {
    fn default() -> Self {
        Self {
            local_automatic: true,
            remote_on_demand: true,
            cache_seconds: 30,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct WorkbenchConfig {
    pub history_limit: usize,
    pub suggestions: bool,
    pub suggestion_limit: usize,
}
impl Default for WorkbenchConfig {
    fn default() -> Self {
        Self {
            history_limit: 2_000,
            suggestions: true,
            suggestion_limit: 6,
        }
    }
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct LearningConfig {
    pub enabled: bool,
}
impl Default for LearningConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SpecsConfig {
    pub directory: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct HelpConfig {
    pub enabled: bool,
}
impl Default for HelpConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum Language {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "zh-CN")]
    Chinese,
    #[serde(rename = "en-US")]
    English,
}
impl Language {
    pub fn english(self) -> bool {
        match self {
            Self::Chinese => false,
            Self::English => true,
            Self::Auto => {
                static LOCALE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
                *LOCALE.get_or_init(|| {
                    for var in ["BLUEBERRY_LANG", "LC_ALL", "LC_MESSAGES", "LANG"] {
                        if let Ok(s) = env::var(var)
                            && !s.is_empty()
                        {
                            let lang = s.split(['_', '-', '.']).next().unwrap_or_default();
                            if matches!(lang, "C" | "POSIX") {
                                return false;
                            }
                            return !lang.eq_ignore_ascii_case("zh");
                        }
                    }
                    #[cfg(windows)]
                    {
                        #[link(name = "kernel32")]
                        unsafe extern "system" {
                            fn GetUserDefaultUILanguage() -> u16;
                        }
                        // The API takes no user-controlled pointers.
                        unsafe { GetUserDefaultUILanguage() & 0x3ff != 4 }
                    }
                    #[cfg(not(windows))]
                    false
                })
            }
        }
    }
}
impl Config {
    pub fn english(&self, command: &str) -> bool {
        let tool = command.split_whitespace().next().unwrap_or_default();
        self.tools
            .get(tool)
            .or_else(|| self.tools.get(&tool.to_ascii_lowercase()))
            .and_then(|v| v.language)
            .unwrap_or(self.ui.language)
            .english()
    }
}
/// Presentation settings for the completion menu.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct UiConfig {
    pub language: Language,
    pub max_rows: usize,
    pub width: usize,
    pub descriptions: bool,
    /// One of `rounded`, `square`, or `none`.
    pub border: String,
    pub icons: bool,
    pub icon_style: String,
    pub foreground: String,
    pub background: String,
    pub selected_foreground: String,
    pub selected_background: String,
    pub border_color: String,
    pub description_color: String,
    pub match_color: String,
    pub theme: String,
    pub status_bar: bool,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct HistoryConfig {
    /// Optional, device-local, filtered journal, independent of PSReadLine.
    pub record: bool,
    pub private: bool,
    /// Allow the filtered journal without reading or saving PSReadLine history.
    pub ignore_psreadline: bool,
    pub native: bool,
    pub inline: bool,
}
impl HistoryConfig {
    pub fn use_native(&self) -> bool {
        self.native && !self.is_private() && !self.ignore_psreadline
    }
    pub fn is_private(&self) -> bool {
        self.private || std::env::var_os("BLUEBERRY_NO_HISTORY").is_some_and(|v| v == "1")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Boundary {
    Wait,
    #[default]
    Wrap,
    Exit,
}
impl Boundary {
    /// None dismisses the list. The caller gives the key back to the editor.
    pub fn step(self, index: usize, len: usize, forward: bool) -> Option<usize> {
        if len == 0 || index >= len {
            return None;
        }
        if forward && index + 1 < len {
            return Some(index + 1);
        }
        if !forward && index > 0 {
            return Some(index - 1);
        }
        match self {
            Self::Wait => Some(index),
            Self::Wrap => Some(if forward { 0 } else { len - 1 }),
            Self::Exit => None,
        }
    }
}

/// Completion collection settings.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct CompletionConfig {
    pub boundary: Boundary,
    pub max_results: usize,
    pub auto_trigger: bool,
    pub fuzzy: bool,
    pub dynamic: bool,
    pub append_space: bool,
    pub up_arrow_history: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            language: Language::Auto,
            max_rows: 8,
            width: 0,
            descriptions: true,
            border: "rounded".to_owned(),
            icons: true,
            icon_style: "unicode".into(),
            foreground: "default".to_owned(),
            background: "default".to_owned(),
            selected_foreground: "#ffffff".to_owned(),
            selected_background: "#264f78".to_owned(),
            border_color: "#6688aa".to_owned(),
            // On Unix the same executable may be started under a white or a
            // dark terminal. Use its normal foreground without querying the
            // tty (an OSC reply could otherwise land in the editable line).
            description_color: if cfg!(unix) { "default" } else { "#8f9baa" }.into(),
            match_color: if cfg!(unix) { "default" } else { "#ffcc66" }.into(),
            theme: if cfg!(unix) { "terminal" } else { "dark" }.into(),
            status_bar: true,
        }
    }
}

impl Default for CompletionConfig {
    fn default() -> Self {
        Self {
            boundary: Boundary::default(),
            max_results: 100,
            auto_trigger: true,
            fuzzy: true,
            dynamic: true,
            append_space: true,
            up_arrow_history: true,
        }
    }
}

impl Config {
    fn tool_override(&self, command: &str) -> Option<&ToolConfig> {
        let name = Path::new(command)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(command)
            .to_ascii_lowercase();
        self.tools.get(&name).or_else(|| self.tools.get(command))
    }
    pub fn ros_discovery(&self) -> bool {
        self.dynamic_for("ros2")
            && self.tools.get("ros2").is_some_and(|t| {
                t.live_discovery == Some(true) && t.resources.as_deref() != Some("off")
            })
    }
    pub fn dynamic_for(&self, command: &str) -> bool {
        self.tool_override(command)
            .and_then(|tool| tool.dynamic)
            .unwrap_or(self.completion.dynamic)
    }
    pub fn help_for(&self, command: &str) -> bool {
        self.tool_override(command)
            .and_then(|tool| tool.help)
            .unwrap_or(self.help.enabled)
    }
    pub fn resources_for(&self, command: &str) -> &str {
        self.tool_override(command)
            .and_then(|tool| tool.resources.as_deref())
            .unwrap_or("inherit")
    }
    /// Validate all bounded and enumerated configuration values.
    pub fn validate(&self) -> Result<()> {
        if self.schema_version.is_some_and(|n| !(1..=2).contains(&n)) {
            bail!("不支持此配置版本")
        }
        validate_ui(&self.ui)?;
        validate_completion(&self.completion)?;
        validate_trigger(
            self.trigger.delay_ms,
            self.trigger.min_chars,
            &self.trigger.characters,
        )?;
        let mut seen = std::collections::HashSet::new();
        for (name, chord) in [
            ("trigger", &self.keys.trigger),
            ("native", &self.keys.native),
            ("search", &self.keys.search),
            ("details", &self.keys.details),
            ("refresh", &self.keys.refresh),
            ("reload", &self.keys.reload),
            ("resources", &self.keys.resources),
            ("hub", &self.keys.hub),
        ] {
            let parsed = crate::input::parse_chord(chord)
                .map_err(|error| anyhow!("keys.{name}: {error}"))?;
            if !seen.insert(parsed) {
                bail!("keys.{name}: duplicate shortcut '{chord}'");
            }
        }
        if !matches!(
            self.keys.protocol_prefix.as_str(),
            "F5" | "F6" | "F7" | "F8" | "F9" | "F10" | "F11" | "F12"
        ) {
            bail!("keys.protocol_prefix must be F5 through F12");
        }
        if self.descriptions.len() > 10_000 {
            bail!("descriptions must contain at most 10000 entries");
        }
        if !(1..=86_400).contains(&self.resources.cache_seconds) {
            bail!("resources.cache_seconds must be 1 through 86400");
        }
        if !(1..=20_000).contains(&self.workbench.history_limit) {
            bail!("workbench.history_limit must be 1 through 20000");
        }
        if !(1..=50).contains(&self.workbench.suggestion_limit) {
            bail!("workbench.suggestion_limit must be 1 through 50");
        }
        for (name, tool) in &self.tools {
            if let Some(t) = &tool.trigger {
                validate_trigger(
                    t.delay_ms.unwrap_or_default(),
                    t.min_chars.unwrap_or_default(),
                    t.characters.as_deref().unwrap_or_default(),
                )?;
            }
            if name.trim().is_empty() {
                bail!("tool names must not be empty")
            }
            if tool.live_discovery.is_some() && name != "ros2" {
                bail!("live_discovery is supported only for tools.ros2")
            }
            if let Some(policy) = tool.resources.as_deref()
                && !matches!(policy, "inherit" | "automatic" | "manual" | "off")
            {
                bail!("tools.{name}.resources must be inherit, automatic, manual, or off")
            }
        }
        for (key, value) in &self.descriptions {
            if key.trim().is_empty() || key.chars().count() > 512 {
                bail!("description keys must contain 1 to 512 characters");
            }
            if value.trim().is_empty() || value.chars().count() > 2_048 {
                bail!("descriptions.{key} must contain 1 to 2048 characters");
            }
        }
        Ok(())
    }
}

/// Load a configuration file.
///
/// When `path` is omitted, the platform default path is used. A missing
/// default file means "use defaults"; an explicitly supplied missing path is
/// reported as an error so a typo cannot silently disable a user's settings.
pub fn load(path: Option<&Path>) -> Result<Config> {
    let explicit_path = path.is_some();
    let path = path.map(Path::to_path_buf).unwrap_or_else(default_path);

    let contents = match fs::read_to_string(&path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && !explicit_path => {
            let mut config = Config::default();
            if config.history.is_private() {
                config.learning.enabled = false;
            }
            return Ok(config);
        }
        Err(error) => {
            return Err(error).with_context(|| {
                format!("unable to read configuration file '{}'", path.display())
            });
        }
    };

    let mut config: Config = toml::from_str(&contents).map_err(|error| {
        anyhow!(
            "unable to parse configuration file '{}': {error}",
            path.display()
        )
    })?;

    let raw: toml::Value = toml::from_str(&contents)?;
    config.apply_theme(raw.get("ui").and_then(toml::Value::as_table));
    config
        .validate()
        .map_err(|error| anyhow!("invalid configuration in '{}': {error}", path.display()))?;

    if config.history.is_private() {
        config.learning.enabled = false;
        config.history.inline = false;
        config.history.record = false;
    }
    Ok(config)
}

/// Return the platform-specific path used when no configuration path is
/// supplied to [`load`].
pub fn default_path() -> PathBuf {
    config_root().join("config.toml")
}

pub fn specs_dir(config: &Config, config_path: Option<&Path>) -> PathBuf {
    config.specs.directory.clone().unwrap_or_else(|| {
        config_path
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_else(config_root)
            .join("specs")
    })
}
pub fn journal_path(path: Option<&Path>) -> PathBuf {
    path.map(|p| p.with_extension("history.json"))
        .unwrap_or_else(|| config_root().join("history.json"))
}
pub fn statistics_path() -> PathBuf {
    config_root().join("usage.json")
}
pub fn state_path() -> PathBuf {
    config_root().join("state.toml")
}
pub fn commands_path() -> PathBuf {
    config_root().join("commands.toml")
}
pub fn project_packs_path() -> PathBuf {
    config_root().join("project-packs.json")
}

impl Config {
    pub fn apply_theme(&mut self, explicit: Option<&toml::Table>) {
        let palette = match self.ui.theme.as_str() {
            "terminal" => [
                "default", "default", "#ffffff", "#264f78", "#6688aa", "default", "default",
            ],
            "dark" => [
                "default", "default", "#ffffff", "#264f78", "#6688aa", "#8f9baa", "#ffcc66",
            ],
            "light" => [
                "#202020", "#ffffff", "#ffffff", "#005fb8", "#657585", "#505050", "#9c3600",
            ],
            "high_contrast" => [
                "#ffffff", "#000000", "#000000", "#ffff00", "#ffffff", "#ffffff", "#00ffff",
            ],
            _ => return,
        };
        for ((key, field), value) in [
            ("foreground", &mut self.ui.foreground),
            ("background", &mut self.ui.background),
            ("selected_foreground", &mut self.ui.selected_foreground),
            ("selected_background", &mut self.ui.selected_background),
            ("border_color", &mut self.ui.border_color),
            ("description_color", &mut self.ui.description_color),
            ("match_color", &mut self.ui.match_color),
        ]
        .into_iter()
        .zip(palette)
        {
            if !explicit.is_some_and(|table| table.contains_key(key)) {
                *field = value.into();
            }
        }
    }
}

/// The side-by-side candidate keeps all mutable state next to its own executable.
/// No process-wide APPDATA or PATH overrides are needed by the child shell.
pub fn development_root() -> Option<&'static Path> {
    static ROOT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        let path = std::env::current_exe().ok()?;
        let name = path.file_stem()?;
        if !name.eq_ignore_ascii_case("blueberry-dev")
            && !name.eq_ignore_ascii_case("blueberry-next")
        {
            return None;
        }
        Some(path.parent()?.to_owned())
    })
    .as_deref()
}

/// Return the platform-specific cache directory used by Blueberry.
pub fn cache_dir() -> PathBuf {
    if let Some(root) = development_root() {
        return root.join("cache");
    }
    #[cfg(windows)]
    {
        if let Some(root) = env::var_os("LOCALAPPDATA") {
            return PathBuf::from(root).join("Blueberry").join("cache");
        }
        if let Some(root) = env::var_os("APPDATA") {
            return PathBuf::from(root).join("Blueberry").join("cache");
        }
        PathBuf::from("blueberry").join("cache")
    }

    #[cfg(not(windows))]
    {
        if let Some(root) = env::var_os("XDG_CACHE_HOME") {
            return PathBuf::from(root).join("Blueberry");
        }
        if let Some(root) = env::var_os("HOME") {
            return PathBuf::from(root).join(".cache").join("Blueberry");
        }
        PathBuf::from(".cache").join("Blueberry")
    }
}

/// Return a TOML example suitable for writing as a starting point for a
/// user's configuration.
pub fn example() -> &'static str {
    include_str!("../../../config.example.toml")
}

fn config_root() -> PathBuf {
    if let Some(root) = development_root() {
        return root.join("config");
    }
    #[cfg(windows)]
    {
        if let Some(root) = env::var_os("APPDATA") {
            return PathBuf::from(root).join("Blueberry");
        }
        if let Some(root) = env::var_os("USERPROFILE") {
            return PathBuf::from(root)
                .join("AppData")
                .join("Roaming")
                .join("Blueberry");
        }
        PathBuf::from("blueberry")
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(root) = env::var_os("HOME") {
            return PathBuf::from(root)
                .join("Library")
                .join("Application Support")
                .join("Blueberry");
        }
        PathBuf::from("blueberry")
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        if let Some(root) = env::var_os("XDG_CONFIG_HOME") {
            return PathBuf::from(root).join("Blueberry");
        }
        if let Some(root) = env::var_os("HOME") {
            return PathBuf::from(root).join(".config").join("Blueberry");
        }
        PathBuf::from(".config").join("Blueberry")
    }
}

fn validate_ui(ui: &UiConfig) -> Result<()> {
    if !matches!(ui.icon_style.as_str(), "nerd" | "unicode") {
        bail!("ui.icon_style must be nerd or unicode");
    }
    if !(1..=MAX_ROWS).contains(&ui.max_rows) {
        bail!(
            "ui.max_rows must be between 1 and {MAX_ROWS} (got {})",
            ui.max_rows
        );
    }
    if ui.width > MAX_WIDTH {
        bail!(
            "ui.width must be between 0 (automatic) and {MAX_WIDTH} columns (got {})",
            ui.width
        );
    }

    if !matches!(
        ui.theme.as_str(),
        "dark" | "light" | "high_contrast" | "terminal"
    ) {
        bail!("ui.theme must be dark, light, high_contrast, or terminal");
    }

    match ui.border.as_str() {
        "rounded" | "square" | "none" => {}
        _ => bail!(
            "ui.border must be one of 'rounded', 'square', or 'none' (got '{}')",
            ui.border
        ),
    }

    for (field, value) in [
        ("ui.foreground", &ui.foreground),
        ("ui.background", &ui.background),
        ("ui.selected_foreground", &ui.selected_foreground),
        ("ui.selected_background", &ui.selected_background),
        ("ui.border_color", &ui.border_color),
        ("ui.description_color", &ui.description_color),
        ("ui.match_color", &ui.match_color),
    ] {
        if !is_valid_color(value) {
            bail!(
                "{field} must be 'default' or a six-digit #RRGGBB color (got '{}')",
                value
            );
        }
    }

    Ok(())
}

fn validate_completion(completion: &CompletionConfig) -> Result<()> {
    if !(1..=MAX_RESULTS).contains(&completion.max_results) {
        bail!(
            "completion.max_results must be between 1 and {MAX_RESULTS} (got {})",
            completion.max_results
        );
    }
    Ok(())
}

pub(crate) fn is_valid_color(value: &str) -> bool {
    value == "default"
        || (value.len() == 7
            && value.as_bytes()[0] == b'#'
            && value.as_bytes()[1..]
                .iter()
                .all(|byte| byte.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn ros2_requires_a_separate_live_opt_in() {
        assert!(!Config::default().ros_discovery());
        for (field, expected) in [
            ("", true),
            ("dynamic=false", false),
            ("resources='off'", false),
        ] {
            let c: Config =
                toml::from_str(&format!("[tools.ros2]\nlive_discovery=true\n{field}")).unwrap();
            c.validate().unwrap();
            assert_eq!(c.ros_discovery(), expected);
        }
        let c: Config = toml::from_str("[tools.git]\nlive_discovery=true").unwrap();
        assert!(c.validate().is_err());
    }

    #[test]
    fn defaults_are_valid_and_example_round_trips() {
        let config = Config::default();
        config.validate().expect("defaults should validate");

        let parsed: Config = toml::from_str(example()).expect("example should parse");
        assert_eq!(parsed.ui.max_rows, config.ui.max_rows);
        assert_eq!(parsed.completion.max_results, config.completion.max_results);
    }

    #[test]
    fn terminal_palette_respects_legacy_themes_and_color_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("theme.toml");
        for (theme, muted, accent) in [
            ("terminal", "default", "default"),
            ("dark", "#8f9baa", "#ffcc66"),
            ("light", "#505050", "#9c3600"),
            ("high_contrast", "#ffffff", "#00ffff"),
        ] {
            let contents = format!("[ui]\ntheme = '{theme}'\n");
            fs::write(&path, &contents).unwrap();
            let ui = load(Some(&path)).unwrap().ui;
            assert_eq!(ui.description_color, muted);
            assert_eq!(ui.match_color, accent);
            fs::write(&path, contents + "description_color = '#123456'\n").unwrap();
            assert_eq!(load(Some(&path)).unwrap().ui.description_color, "#123456");
        }
    }

    #[test]
    fn load_validates_bounds_and_colors() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("config.toml");
        fs::write(&path, "[ui]\nmax_rows = 0\nmatch_color = \"#12345\"\n").expect("write config");

        let error = load(Some(&path)).expect_err("invalid config should fail");
        let message = error.to_string();
        assert!(message.contains("ui.max_rows"), "{message}");
        assert!(message.contains("between 1"), "{message}");
    }

    #[test]
    fn unknown_fields_are_rejected_with_their_name() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("config.toml");
        fs::write(&path, "[ui]\nwat = true\n").expect("write config");

        let error = load(Some(&path)).expect_err("unknown field should fail");
        assert!(error.to_string().contains("wat"));
    }

    #[test]
    fn explicit_missing_path_is_actionable() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("missing.toml");

        let error = load(Some(&path)).expect_err("missing explicit path should fail");
        assert!(
            error
                .to_string()
                .contains("unable to read configuration file")
        );
        assert!(error.to_string().contains("missing.toml"));
    }

    #[test]
    fn colors_accept_default_and_hex_only() {
        assert!(is_valid_color("default"));
        assert!(is_valid_color("#abcdef"));
        assert!(is_valid_color("#ABCDEF"));
        assert!(!is_valid_color("#12345"));
        assert!(!is_valid_color("123456"));
        assert!(!is_valid_color("#1234567"));
    }

    #[test]
    fn description_overrides_are_optional_validated_and_reloaded() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        fs::write(&path, "[ui]\nwidth = 60\n").unwrap();
        assert!(load(Some(&path)).unwrap().descriptions.is_empty());
        fs::write(
            &path,
            "[descriptions]\n\"git log --oneline\" = \"逐行查看提交\"\n",
        )
        .unwrap();
        assert_eq!(
            load(Some(&path)).unwrap().descriptions["git log --oneline"],
            "逐行查看提交"
        );
        fs::write(
            &path,
            "[descriptions]\n\"git log --oneline\" = \"查看精简历史\"\n",
        )
        .unwrap();
        assert_eq!(
            load(Some(&path)).unwrap().descriptions["git log --oneline"],
            "查看精简历史"
        );
        fs::write(&path, "[descriptions]\n\"git\" = \" \"\n").unwrap();
        assert!(load(Some(&path)).is_err());
    }
}

#[cfg(test)]
mod boundary_tests {
    use super::*;
    #[test]
    fn both_edges_and_single_row() {
        for (boundary, top, bottom) in [
            (Boundary::Wrap, Some(2), Some(0)),
            (Boundary::Wait, Some(0), Some(2)),
            (Boundary::Exit, None, None),
        ] {
            assert_eq!(boundary.step(0, 3, false), top);
            assert_eq!(boundary.step(2, 3, true), bottom);
            assert_eq!(boundary.step(1, 3, true), Some(2));
            assert_eq!(boundary.step(0, 0, true), None);
        }
        assert_eq!(Boundary::Exit.step(0, 1, true), None)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct UnixConfig {
    pub trigger: String,
    pub hub: String,
    pub automatic: bool,
}
impl Default for UnixConfig {
    fn default() -> Self {
        Self {
            trigger: "F6".into(),
            hub: "F7".into(),
            automatic: true,
        }
    }
}
