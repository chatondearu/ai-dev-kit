//! Settings tab: focusable typed field list editing `Config` in place.
//!
//! Thin consumer of `widgets`: maps `Config` fields to Select / Toggle /
//! TextInput / FieldList.

use crate::theme;
use crate::widgets::{
    checkbox, cycle, draw_field_list, draw_text_modal, edit_text, move_focus, select, text_field,
    text_modal_inner_width, FieldRow,
};
use cdamux_core::{
    agent_enabled, command_on_path, resolve_agent_command, save_config_to, AgentEntry, AgentsConfig, AttachMode, Config,
    DiscoverMode, Glyph, GroupBy, OpenApp, ProjectRoot, AGENT_IDS,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    layout::Rect,
    style::Style,
    text::{Line, Span, Text},
    widgets::ListItem,
    Frame,
};
use std::path::{Path, PathBuf};

const ATTACH_MODES: [AttachMode; 2] = [AttachMode::Mirror, AttachMode::Exclusive];
const GROUP_BYS: [GroupBy; 5] = [
    GroupBy::Project,
    GroupBy::Cwd,
    GroupBy::Agent,
    GroupBy::GroupPath,
    GroupBy::None,
];
const DISCOVER_MODES: [DiscoverMode; 3] =
    [DiscoverMode::Flat, DiscoverMode::GitOnly, DiscoverMode::Depth];

const OPEN_APPS: [OpenApp; 3] = [OpenApp::Fluffmind, OpenApp::System, OpenApp::Custom];

pub const SETTINGS_FOOTER: &str =
    "j/k move · ←→/Enter change · S save · Space toggle · a add root · d delete root · 1/2 tabs · q quit";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    AttachMode,
    GroupBy,
    PreviewMaxLines,
    AsciiIcons,
    OpenApp,
    OpenCommand,
    ListenTailnet,
    TailnetPort,
    IdleSeconds,
    Discover,
    MaxDepth,
    Root(usize),
    AddRoot,
    DoneHours,
    AgentDefault,
    /// Index into `AGENT_IDS`.
    Agent(usize),
}

const AGENTS_SECTION: &str = "[agents]  checked = offered in New session and agent pickers";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Enum,
    Bool,
    Scalar,
    Root,
    Action,
}

impl Field {
    fn kind(self) -> Kind {
        match self {
            Field::AttachMode | Field::GroupBy | Field::OpenApp | Field::Discover | Field::AgentDefault => {
                Kind::Enum
            }
            Field::AsciiIcons | Field::ListenTailnet | Field::Agent(_) => Kind::Bool,
            Field::PreviewMaxLines
            | Field::OpenCommand
            | Field::TailnetPort
            | Field::IdleSeconds
            | Field::MaxDepth
            | Field::DoneHours => Kind::Scalar,
            Field::Root(_) => Kind::Root,
            Field::AddRoot => Kind::Action,
        }
    }

    fn section(self) -> &'static str {
        match self {
            Field::AttachMode | Field::GroupBy => "[sessions]",
            Field::PreviewMaxLines | Field::AsciiIcons => "[ui]",
            Field::OpenApp | Field::OpenCommand => "[open]",
            Field::ListenTailnet | Field::TailnetPort | Field::IdleSeconds => "[daemon]",
            Field::Discover | Field::MaxDepth | Field::Root(_) | Field::AddRoot => "[projects]",
            Field::DoneHours => "[graph]",
            Field::AgentDefault | Field::Agent(_) => AGENTS_SECTION,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Field::AttachMode => "attach_mode",
            Field::GroupBy => "group_by",
            Field::PreviewMaxLines => "preview_max_lines",
            Field::AsciiIcons => "ascii_icons",
            Field::OpenApp => "app",
            Field::OpenCommand => "custom_command",
            Field::ListenTailnet => "listen_tailnet",
            Field::TailnetPort => "tailnet_port",
            Field::IdleSeconds => "idle_seconds_for_needs_input",
            Field::Discover => "discover",
            Field::MaxDepth => "max_depth",
            Field::Root(_) => "root",
            Field::AddRoot => "+ add root",
            Field::DoneHours => "done_hours",
            Field::AgentDefault => "default",
            // The checkbox row carries the id in its value (`[x] claude  claude  ok`).
            Field::Agent(_) => "",
        }
    }
}

pub fn fields(cfg: &Config) -> Vec<Field> {
    let mut out = vec![
        Field::AttachMode,
        Field::GroupBy,
        Field::PreviewMaxLines,
        Field::AsciiIcons,
        Field::OpenApp,
        Field::OpenCommand,
        Field::ListenTailnet,
        Field::TailnetPort,
        Field::IdleSeconds,
        Field::Discover,
        Field::MaxDepth,
    ];
    out.extend((0..cfg.projects.roots.len()).map(Field::Root));
    out.push(Field::AddRoot);
    out.push(Field::DoneHours);
    out.push(Field::AgentDefault);
    out.extend((0..AGENT_IDS.len()).map(Field::Agent));
    out
}

fn raw_value(cfg: &Config, field: Field) -> String {
    match field {
        Field::AttachMode => format!("{:?}", cfg.sessions.attach_mode).to_lowercase(),
        Field::GroupBy => format!("{:?}", cfg.sessions.group_by),
        Field::PreviewMaxLines => cfg.ui.preview_max_lines.to_string(),
        Field::OpenApp => format!("{:?}", cfg.open.app).to_lowercase(),
        Field::OpenCommand => cfg.open.custom_command.clone(),
        Field::AsciiIcons | Field::ListenTailnet => String::new(),
        Field::TailnetPort => cfg.daemon.tailnet_port.to_string(),
        Field::IdleSeconds => cfg.daemon.idle_seconds_for_needs_input.to_string(),
        Field::Discover => format!("{:?}", cfg.projects.discover),
        Field::MaxDepth => cfg.projects.max_depth.to_string(),
        Field::DoneHours => cfg.graph.done_hours.to_string(),
        Field::Root(i) => cfg
            .projects
            .roots
            .get(i)
            .map(|r| {
                if r.label.is_empty() {
                    r.path.display().to_string()
                } else {
                    format!("{} {} {}", r.label, Glyph::Arrow.ch(), r.path.display())
                }
            })
            .unwrap_or_default(),
        Field::AgentDefault => cfg.agents.default.clone(),
        Field::AddRoot | Field::Agent(_) => String::new(),
    }
}

/// Agent row: checkbox, id, resolved executable, PATH verdict (`cdamux doctor`).
fn agent_row(cfg: &Config, form: &SettingsForm, i: usize) -> (String, ratatui::style::Color) {
    let id = AGENT_IDS[i];
    let enabled = agent_enabled(&cfg.agents, id);
    let exe = crate::agent_executable_name(&cfg.agents, id);
    // Not probed yet (tests, first frame): no verdict rather than a guess.
    let status = form
        .agent_on_path
        .get(i)
        .map(|&on_path| crate::agent_path_status(enabled, on_path))
        .unwrap_or("");
    let color = match status {
        "ok" => theme::ok(),
        "MISSING on PATH" => theme::warn(),
        _ if enabled => theme::proj(),
        _ => theme::muted(),
    };
    (format!("{} {id:<12} {exe:<13} {status}", checkbox(enabled)).trim_end().to_string(), color)
}

fn bool_value(cfg: &Config, field: Field) -> bool {
    match field {
        Field::AsciiIcons => cfg.ui.ascii_icons,
        _ => cfg.daemon.listen_tailnet,
    }
}

fn display_value(cfg: &Config, field: Field) -> String {
    match field.kind() {
        Kind::Enum => select(&raw_value(cfg, field)),
        Kind::Bool => checkbox(bool_value(cfg, field)).into(),
        Kind::Scalar | Kind::Root => raw_value(cfg, field),
        Kind::Action => String::new(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Modal {
    Scalar { field: Field, input: String },
    /// `index = None` adds a new root; Tab switches label/path.
    Root { index: Option<usize>, label: String, path: String, on_path: bool },
    ConfirmDelete(usize),
}

#[derive(Debug, Default)]
pub struct SettingsForm {
    pub focus: usize,
    pub dirty: bool,
    pub status: String,
    pub modal: Option<Modal>,
    /// Save target; `None` (tests' default) never writes.
    pub path: Option<PathBuf>,
    /// PATH check per `AGENT_IDS` slot; empty until [`Self::refresh_agent_path`].
    pub agent_on_path: Vec<bool>,
}

/// Checks run before any write; the first failure is returned.
pub fn validate(cfg: &Config) -> Result<(), String> {
    if cfg.daemon.tailnet_port == 0 {
        return Err("tailnet_port must be 1-65535".into());
    }
    if cfg.projects.max_depth < 1 {
        return Err("max_depth must be >= 1".into());
    }
    if cfg.projects.roots.iter().any(|r| r.path.as_os_str().is_empty()) {
        return Err("root path must not be empty".into());
    }
    // No `[agents.*]` table at all keeps the legacy fallback (pickers offer `default`).
    let any_table = AGENT_IDS.iter().any(|id| resolve_agent_command(&cfg.agents, id).is_ok());
    if any_table && !agent_enabled(&cfg.agents, &cfg.agents.default) {
        return Err(format!("agents default `{}` must be checked", cfg.agents.default));
    }
    Ok(())
}

fn agent_slot<'a>(agents: &'a mut AgentsConfig, id: &str) -> &'a mut Option<AgentEntry> {
    match id {
        "antigravity" => &mut agents.antigravity,
        "codex" => &mut agents.codex,
        "factory" => &mut agents.factory,
        "gemini" => &mut agents.gemini,
        "grok" => &mut agents.grok,
        "claude" => &mut agents.claude,
        "cursor" => &mut agents.cursor,
        "opencode" => &mut agents.opencode,
        "pi" => &mut agents.pi,
        other => unreachable!("not an AGENT_IDS slot: {other}"),
    }
}

/// Check writes `[agents.<id>]` (empty `command`) or re-enables it; uncheck
/// writes `enabled = false` and keeps `command` / `resume` (ADR-022).
fn toggle_agent(agents: &mut AgentsConfig, id: &str) -> Result<(), String> {
    let is_default = agents.default == id;
    let slot = agent_slot(agents, id);
    match slot {
        None => *slot = Some(AgentEntry::default()),
        Some(e) if e.enabled && is_default => {
            return Err(format!("{id} is the default agent: change default first"));
        }
        Some(e) => e.enabled = !e.enabled,
    }
    Ok(())
}

impl SettingsForm {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self { path, ..Default::default() }
    }

    /// Probe PATH for every agent slot (spawns `sh`; call on refresh, not per frame).
    pub fn refresh_agent_path(&mut self, cfg: &Config) {
        self.agent_on_path = AGENT_IDS
            .iter()
            .map(|id| command_on_path(&crate::agent_executable_name(&cfg.agents, id)))
            .collect();
    }

    pub fn focused(&self, cfg: &Config) -> Field {
        let all = fields(cfg);
        all[self.focus.min(all.len() - 1)]
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.status.clear();
    }

    /// Returns true when the key was consumed.
    pub fn handle_key(&mut self, cfg: &mut Config, key: KeyEvent) -> bool {
        if self.modal.is_some() {
            self.modal_key(cfg, key);
            return true;
        }
        if !(key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT) {
            return false;
        }
        let field = self.focused(cfg);
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => {
                self.focus = move_focus(self.focus, fields(cfg).len(), 1);
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.focus = move_focus(self.focus, fields(cfg).len(), -1);
            }
            KeyCode::Left | KeyCode::Char('h') => self.step(cfg, field, -1),
            KeyCode::Right | KeyCode::Char('l') => self.step(cfg, field, 1),
            KeyCode::Char(' ') if field.kind() == Kind::Bool => self.step(cfg, field, 1),
            KeyCode::Enter => match field.kind() {
                Kind::Enum | Kind::Bool => self.step(cfg, field, 1),
                Kind::Scalar => {
                    self.modal = Some(Modal::Scalar { field, input: raw_value(cfg, field) });
                }
                Kind::Root | Kind::Action => self.open_root_modal(cfg, field),
            },
            KeyCode::Char('a') => self.open_root_modal(cfg, Field::AddRoot),
            KeyCode::Char('d') => {
                if let Field::Root(i) = field {
                    self.modal = Some(Modal::ConfirmDelete(i));
                } else {
                    self.status = "d: focus a root to delete".into();
                }
            }
            // Uppercase only: lowercase `s` is Board scope on Fleet and must not write.
            KeyCode::Char('S') => self.save(cfg),
            _ => return false,
        }
        true
    }

    fn step(&mut self, cfg: &mut Config, field: Field, delta: i32) {
        match field {
            Field::AttachMode => {
                cfg.sessions.attach_mode = cycle(&ATTACH_MODES, cfg.sessions.attach_mode, delta);
            }
            Field::GroupBy => {
                cfg.sessions.group_by = cycle(&GROUP_BYS, cfg.sessions.group_by, delta);
            }
            Field::OpenApp => cfg.open.app = cycle(&OPEN_APPS, cfg.open.app, delta),
            Field::Discover => {
                cfg.projects.discover = cycle(&DISCOVER_MODES, cfg.projects.discover, delta);
            }
            Field::AsciiIcons => cfg.ui.ascii_icons = !cfg.ui.ascii_icons,
            Field::ListenTailnet => cfg.daemon.listen_tailnet = !cfg.daemon.listen_tailnet,
            Field::AgentDefault => {
                // Cycles through checked kinds only (ADR-022).
                let checked: Vec<&str> =
                    AGENT_IDS.into_iter().filter(|id| agent_enabled(&cfg.agents, id)).collect();
                if checked.is_empty() {
                    self.status = "default: check an agent below first".into();
                    return;
                }
                cfg.agents.default = cycle(&checked, cfg.agents.default.as_str(), delta).into();
            }
            Field::Agent(i) => {
                if let Err(e) = toggle_agent(&mut cfg.agents, AGENT_IDS[i]) {
                    self.status = e;
                    return;
                }
            }
            _ => return,
        }
        self.changed();
    }

    fn open_root_modal(&mut self, cfg: &Config, field: Field) {
        let (index, label, path) = match field {
            Field::Root(i) => {
                let r = &cfg.projects.roots[i];
                (Some(i), r.label.clone(), r.path.display().to_string())
            }
            _ => (None, String::new(), String::new()),
        };
        self.modal = Some(Modal::Root { index, label, path, on_path: true });
    }

    fn modal_key(&mut self, cfg: &mut Config, key: KeyEvent) {
        let Some(modal) = self.modal.as_mut() else { return };
        if key.code == KeyCode::Esc {
            self.modal = None;
            return;
        }
        match modal {
            Modal::ConfirmDelete(i) => {
                let i = *i;
                if matches!(key.code, KeyCode::Char('y') | KeyCode::Enter) {
                    cfg.projects.roots.remove(i);
                    self.focus = self.focus.min(fields(cfg).len() - 1);
                    self.changed();
                }
                self.modal = None;
            }
            Modal::Scalar { field, input } => {
                if key.code == KeyCode::Enter {
                    let (field, input) = (*field, input.trim().to_string());
                    match set_scalar(cfg, field, &input) {
                        Ok(()) => {
                            self.modal = None;
                            self.changed();
                        }
                        Err(e) => self.status = e,
                    }
                } else {
                    edit_text(input, key, |_| true);
                }
            }
            Modal::Root { index, label, path, on_path } => match key.code {
                KeyCode::Tab | KeyCode::BackTab => *on_path = !*on_path,
                KeyCode::Enter => {
                    let path = path.trim();
                    if path.is_empty() {
                        self.status = "root path must not be empty".into();
                        return;
                    }
                    if !Path::new(path).is_absolute() {
                        self.status = "root path must be absolute".into();
                        return;
                    }
                    let root = ProjectRoot { path: PathBuf::from(path), label: label.trim().into() };
                    match *index {
                        Some(i) => cfg.projects.roots[i] = root,
                        None => {
                            cfg.projects.roots.push(root);
                            let new = Field::Root(cfg.projects.roots.len() - 1);
                            self.focus = fields(cfg).iter().position(|f| *f == new).unwrap_or(0);
                        }
                    }
                    self.modal = None;
                    self.changed();
                }
                _ => edit_text(if *on_path { path } else { label }, key, |_| true),
            },
        }
    }

    pub fn save(&mut self, cfg: &Config) {
        if let Err(e) = validate(cfg) {
            self.status = format!("not saved: {e}");
            return;
        }
        let Some(path) = &self.path else {
            self.status = "no config path".into();
            return;
        };
        match save_config_to(cfg, path) {
            Ok(()) => {
                self.dirty = false;
                self.status = "saved config".into();
            }
            Err(e) => self.status = e.to_string(),
        }
    }
}

fn set_scalar(cfg: &mut Config, field: Field, input: &str) -> Result<(), String> {
    let bad = |_| format!("{}: not a valid number", field.label());
    match field {
        Field::PreviewMaxLines => cfg.ui.preview_max_lines = input.parse().map_err(bad)?,
        Field::TailnetPort => cfg.daemon.tailnet_port = input.parse().map_err(bad)?,
        Field::IdleSeconds => cfg.daemon.idle_seconds_for_needs_input = input.parse().map_err(bad)?,
        Field::MaxDepth => cfg.projects.max_depth = input.parse().map_err(bad)?,
        Field::DoneHours => cfg.graph.done_hours = input.parse().map_err(bad)?,
        Field::OpenCommand => cfg.open.custom_command = input.into(),
        _ => {}
    }
    Ok(())
}

pub fn draw_settings(f: &mut Frame, area: Rect, cfg: &Config, form: &SettingsForm, config_path: &str) {
    let dirty_tag = if form.dirty { " *" } else { "" };
    let header = ListItem::new(Line::from(vec![
        Span::styled("config: ", Style::default().fg(theme::muted())),
        Span::styled(format!("{config_path}{dirty_tag}"), Style::default().fg(theme::text())),
    ]));
    let all = fields(cfg);
    let focus = form.focus.min(all.len() - 1);
    let rows = all
        .into_iter()
        .map(|field| {
            let kind = field.kind();
            let (value, value_color) = match field {
                Field::Agent(i) => agent_row(cfg, form, i),
                Field::AsciiIcons | Field::ListenTailnet if bool_value(cfg, field) => {
                    (display_value(cfg, field), theme::ok())
                }
                Field::AsciiIcons | Field::ListenTailnet | Field::AddRoot => {
                    (display_value(cfg, field), theme::muted())
                }
                _ => (display_value(cfg, field), theme::proj()),
            };
            FieldRow {
                section: field.section(),
                label: field.label(),
                value,
                value_color,
                // Agent rows have no `label = value` pair either.
                action: kind == Kind::Action || matches!(field, Field::Agent(_)),
                input_bg: matches!(kind, Kind::Scalar | Kind::Root),
            }
        })
        .collect();
    let status = if form.status.is_empty() { "S: save to disk" } else { form.status.as_str() };
    draw_field_list(f, area, "settings", header, rows, focus, status);

    if let Some(modal) = &form.modal {
        let inner_w = text_modal_inner_width(area);
        let (title, body) = modal_text(modal, cfg, inner_w);
        draw_text_modal(f, area, title, body);
    }
}

fn modal_text(modal: &Modal, cfg: &Config, inner_w: usize) -> (String, Text<'static>) {
    match modal {
        Modal::Scalar { field, input } => (
            format!(" {} ", field.label()),
            Text::from(vec![
                Line::from(vec![
                    Span::raw("value: "),
                    text_field(input, true, inner_w.saturating_sub(7)),
                ]),
                Line::from("Enter save · Esc cancel"),
            ]),
        ),
        Modal::Root { index, label, path, on_path } => {
            let label_w = inner_w.saturating_sub(7);
            let path_w = inner_w.saturating_sub(7);
            (
                if index.is_some() { " Edit root ".into() } else { " Add root ".into() },
                Text::from(vec![
                    Line::from(vec![
                        Span::raw("label: "),
                        text_field(label, !*on_path, label_w),
                    ]),
                    Line::from(vec![
                        Span::raw("path:  "),
                        text_field(path, *on_path, path_w),
                    ]),
                    Line::from("Tab switch field · Enter save · Esc cancel"),
                ]),
            )
        }
        Modal::ConfirmDelete(i) => (
            " Delete root ".into(),
            Text::from(format!(
                "delete {}?\ny/Enter confirm · Esc cancel",
                raw_value(cfg, Field::Root(*i))
            )),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cdamux_core::load_config_from;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn typ(form: &mut SettingsForm, cfg: &mut Config, text: &str) {
        for c in text.chars() {
            form.handle_key(cfg, key(KeyCode::Char(c)));
        }
    }

    fn focus_on(form: &mut SettingsForm, cfg: &Config, field: Field) {
        form.focus = fields(cfg).iter().position(|f| *f == field).unwrap();
    }

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("cdamux-settings-{}-{name}", std::process::id()))
            .join("config.toml")
    }

    #[test]
    fn focus_moves_and_clamps() {
        let mut cfg = Config::default();
        let mut form = SettingsForm::default();
        form.handle_key(&mut cfg, key(KeyCode::Char('k')));
        assert_eq!(form.focus, 0);
        form.handle_key(&mut cfg, key(KeyCode::Char('j')));
        assert_eq!(form.focused(&cfg), Field::GroupBy);
        for _ in 0..50 {
            form.handle_key(&mut cfg, key(KeyCode::Down));
        }
        assert_eq!(form.focused(&cfg), Field::Agent(AGENT_IDS.len() - 1));
    }

    fn agent_field(id: &str) -> Field {
        Field::Agent(AGENT_IDS.iter().position(|a| *a == id).unwrap())
    }

    #[test]
    fn agent_toggles_round_trip_and_default_stays_checked() {
        let path = temp_path("agents");
        let mut cfg = Config::default();
        cfg.agents.default = "claude".into();
        cfg.agents.cursor = Some(AgentEntry {
            command: "cursor-agent".into(),
            resume: Some("cursor-agent --resume {id}".into()),
            ..Default::default()
        });
        let mut form = SettingsForm::new(Some(path.clone()));

        // Check an absent kind → `[agents.claude]` with an empty command.
        focus_on(&mut form, &cfg, agent_field("claude"));
        form.handle_key(&mut cfg, key(KeyCode::Char(' ')));
        assert!(cfg.agents.claude.as_ref().is_some_and(|e| e.enabled && e.command.is_empty()));

        // Uncheck → `enabled = false`, overrides kept.
        focus_on(&mut form, &cfg, agent_field("cursor"));
        form.handle_key(&mut cfg, key(KeyCode::Enter));
        let cursor = cfg.agents.cursor.as_ref().unwrap();
        assert!(!cursor.enabled && cursor.command == "cursor-agent" && cursor.resume.is_some());

        // Unchecking the default is refused on the status line.
        focus_on(&mut form, &cfg, agent_field("claude"));
        form.handle_key(&mut cfg, key(KeyCode::Char(' ')));
        assert!(agent_enabled(&cfg.agents, "claude"));
        assert!(form.status.contains("default"), "{}", form.status);

        form.handle_key(&mut cfg, key(KeyCode::Char('S')));
        assert_eq!(form.status, "saved config");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("enabled = false"), "{text}");
        let loaded = load_config_from(&path).unwrap();
        assert_eq!(cdamux_core::configured_agent_ids(&loaded.agents), ["claude"]);
        assert_eq!(loaded.agents.cursor.unwrap().command, "cursor-agent");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn default_cycles_through_checked_agents_only() {
        let mut cfg = Config::default();
        let mut form = SettingsForm::default();
        focus_on(&mut form, &cfg, Field::AgentDefault);
        form.handle_key(&mut cfg, key(KeyCode::Right));
        assert_eq!(cfg.agents.default, "claude", "nothing checked: unchanged");
        assert!(form.status.contains("check an agent"));

        let on = || Some(AgentEntry::default());
        cfg.agents.claude = on();
        cfg.agents.pi = on();
        cfg.agents.opencode = Some(AgentEntry { enabled: false, ..on().unwrap() });
        let mut seen = Vec::new();
        for _ in 0..3 {
            form.handle_key(&mut cfg, key(KeyCode::Right));
            seen.push(cfg.agents.default.clone());
        }
        assert_eq!(seen, ["pi", "claude", "pi"]);
    }

    #[test]
    fn validate_rejects_an_unchecked_default() {
        let mut cfg = Config::default();
        // No agent table at all: legacy fallback, accepted.
        assert!(validate(&cfg).is_ok());
        cfg.agents.cursor = Some(AgentEntry::default());
        assert!(validate(&cfg).unwrap_err().contains("claude"));
        cfg.agents.default = "cursor".into();
        assert!(validate(&cfg).is_ok());
        cfg.agents.cursor.as_mut().unwrap().enabled = false;
        assert!(validate(&cfg).is_err());
    }

    #[test]
    fn agent_rows_show_exe_and_path_verdict() {
        let mut cfg = Config::default();
        cfg.agents.antigravity =
            Some(AgentEntry { command: "agy".into(), ..Default::default() });
        let mut form = SettingsForm::default();
        let i = |id| AGENT_IDS.iter().position(|a| *a == id).unwrap();
        assert_eq!(agent_row(&cfg, &form, i("antigravity")).0, "[x] antigravity  agy");
        form.agent_on_path = vec![false, true, false, false, false];
        assert_eq!(
            agent_row(&cfg, &form, i("antigravity")),
            ("[x] antigravity  agy           MISSING on PATH".into(), theme::warn())
        );
        assert_eq!(agent_row(&cfg, &form, i("claude")).0, "[ ] claude       claude        ok");
        assert_eq!(agent_row(&cfg, &form, i("pi")).1, theme::muted());
    }

    #[test]
    fn enum_cycles_and_bool_toggles() {
        let mut cfg = Config::default();
        let mut form = SettingsForm::default();
        focus_on(&mut form, &cfg, Field::GroupBy);
        form.handle_key(&mut cfg, key(KeyCode::Left));
        assert_eq!(cfg.sessions.group_by, GroupBy::None);
        form.handle_key(&mut cfg, key(KeyCode::Enter));
        assert_eq!(cfg.sessions.group_by, GroupBy::Project);
        assert!(form.dirty);

        focus_on(&mut form, &cfg, Field::ListenTailnet);
        let before = cfg.daemon.listen_tailnet;
        form.handle_key(&mut cfg, key(KeyCode::Char(' ')));
        assert_eq!(cfg.daemon.listen_tailnet, !before);
    }

    #[test]
    fn open_keys_edit_save_and_load_back() {
        let path = temp_path("open");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // A config written before `[open]` existed.
        std::fs::write(&path, "schema_version = 1\n").unwrap();
        let mut cfg = load_config_from(&path).unwrap();
        assert_eq!(cfg.open.app, OpenApp::Fluffmind);
        let mut form = SettingsForm::new(Some(path.clone()));
        focus_on(&mut form, &cfg, Field::OpenApp);
        form.handle_key(&mut cfg, key(KeyCode::Left));
        focus_on(&mut form, &cfg, Field::OpenCommand);
        form.handle_key(&mut cfg, key(KeyCode::Enter));
        typ(&mut form, &mut cfg, "code {path}");
        form.handle_key(&mut cfg, key(KeyCode::Enter));
        form.handle_key(&mut cfg, key(KeyCode::Char('S')));
        assert_eq!(form.status, "saved config");
        let loaded = load_config_from(&path).unwrap().open;
        assert_eq!((loaded.app, loaded.custom_command.as_str()), (OpenApp::Custom, "code {path}"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn scalar_modal_sets_value_and_rejects_garbage() {
        let mut cfg = Config::default();
        let mut form = SettingsForm::default();
        focus_on(&mut form, &cfg, Field::MaxDepth);
        form.handle_key(&mut cfg, key(KeyCode::Enter));
        // Modal captures digits and `q` instead of tab switch / quit.
        for _ in 0..5 {
            form.handle_key(&mut cfg, key(KeyCode::Backspace));
        }
        typ(&mut form, &mut cfg, "x");
        form.handle_key(&mut cfg, key(KeyCode::Enter));
        assert!(form.modal.is_some());
        assert!(form.status.contains("not a valid number"));
        form.handle_key(&mut cfg, key(KeyCode::Backspace));
        typ(&mut form, &mut cfg, "4");
        form.handle_key(&mut cfg, key(KeyCode::Enter));
        assert!(form.modal.is_none());
        assert_eq!(cfg.projects.max_depth, 4);
    }

    #[test]
    fn save_validates_then_writes() {
        let path = temp_path("validate");
        let _ = std::fs::remove_file(&path);
        let mut cfg = Config::default();
        let mut form = SettingsForm { dirty: true, ..SettingsForm::new(Some(path.clone())) };

        cfg.projects.max_depth = 0;
        form.save(&cfg);
        assert!(form.status.contains("max_depth"));
        assert!(form.dirty && !path.exists());

        cfg.projects.max_depth = 2;
        cfg.daemon.tailnet_port = 0;
        form.save(&cfg);
        assert!(form.status.contains("tailnet_port") && !path.exists());

        cfg.daemon.tailnet_port = 8787;
        // Lowercase `s` is not a save key; `n` (Fleet new session) is ignored here.
        assert!(!form.handle_key(&mut cfg, key(KeyCode::Char('s'))));
        assert!(!form.handle_key(&mut cfg, key(KeyCode::Char('n'))));
        assert!(form.dirty && !path.exists() && form.modal.is_none());
        form.save(&cfg);
        assert_eq!(form.status, "saved config");
        assert!(!form.dirty && path.exists());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn roots_add_edit_delete_round_trip() {
        let path = temp_path("roots");
        let mut cfg = Config::default();
        cfg.projects.roots.clear();
        let mut form = SettingsForm::new(Some(path.clone()));

        // Add: empty path rejected, then a valid one.
        form.handle_key(&mut cfg, key(KeyCode::Char('a')));
        form.handle_key(&mut cfg, key(KeyCode::Enter));
        assert!(form.status.contains("must not be empty"));
        assert!(cfg.projects.roots.is_empty());
        typ(&mut form, &mut cfg, "/src/one");
        form.handle_key(&mut cfg, key(KeyCode::Tab));
        typ(&mut form, &mut cfg, "one");
        form.handle_key(&mut cfg, key(KeyCode::Enter));
        assert_eq!(form.focused(&cfg), Field::Root(0));
        form.handle_key(&mut cfg, key(KeyCode::Char('a')));
        typ(&mut form, &mut cfg, "/src/two");
        form.handle_key(&mut cfg, key(KeyCode::Enter));
        assert_eq!(cfg.projects.roots.len(), 2);

        // Edit root 0 path.
        focus_on(&mut form, &cfg, Field::Root(0));
        form.handle_key(&mut cfg, key(KeyCode::Enter));
        typ(&mut form, &mut cfg, "-x");
        form.handle_key(&mut cfg, key(KeyCode::Enter));
        assert_eq!(cfg.projects.roots[0].path, PathBuf::from("/src/one-x"));
        assert_eq!(cfg.projects.roots[0].label, "one");

        // Delete root 1 (Esc cancels, y confirms).
        focus_on(&mut form, &cfg, Field::Root(1));
        form.handle_key(&mut cfg, key(KeyCode::Char('d')));
        form.handle_key(&mut cfg, key(KeyCode::Esc));
        assert_eq!(cfg.projects.roots.len(), 2);
        form.handle_key(&mut cfg, key(KeyCode::Char('d')));
        form.handle_key(&mut cfg, key(KeyCode::Char('y')));
        assert_eq!(cfg.projects.roots.len(), 1);

        form.handle_key(&mut cfg, key(KeyCode::Char('S')));
        assert_eq!(form.status, "saved config");
        let loaded = load_config_from(&path).unwrap();
        let roots: Vec<_> =
            loaded.projects.roots.iter().map(|r| (r.label.as_str(), r.path.clone())).collect();
        assert_eq!(roots, vec![("one", PathBuf::from("/src/one-x"))]);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn draws_modal_on_tiny_terminal() {
        let cfg = Config::default();
        let form = SettingsForm { modal: Some(Modal::ConfirmDelete(0)), ..Default::default() };
        let mut term =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(12, 4)).unwrap();
        term.draw(|f| draw_settings(f, f.area(), &cfg, &form, "/x")).unwrap();
    }

    #[test]
    fn relative_root_rejected() {
        let mut cfg = Config::default();
        let n = cfg.projects.roots.len();
        let mut form = SettingsForm::default();
        form.handle_key(&mut cfg, key(KeyCode::Char('a')));
        typ(&mut form, &mut cfg, "src");
        form.handle_key(&mut cfg, key(KeyCode::Enter));
        assert!(form.status.contains("absolute"));
        assert_eq!(cfg.projects.roots.len(), n);
    }
}
