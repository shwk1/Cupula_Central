use std::collections::{HashMap, VecDeque};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
    MouseButton, MouseEvent, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};

use crate::catalog::{
    DOMAINS, DomainId, SUBTOPICS, SectionId, ServiceDef, SubTopicId, TOOLS, ToolAction,
    build_services_with_config, domain_by_id, home_dir, subtopics_in_domain,
};
use crate::config::{CupulaConfig, CustomToolConfig, load_config};
use crate::control::{ActionFeedback, FeedbackKind, open_service_url, run_tool_action, toggle_service};
use crate::extras::{
    AlbumArt, BlockDevice, MediaAction, MediaSnapshot, MediaSource, POWER_ACTIONS, PowerAction,
    format_duration_mmss, launch_pear_desktop, load_notes, run_media_action, run_power_action,
    save_notes, toggle_mount_device,
};
use crate::nixos::{NIX_ACTIONS, NIXOS_DIR, NixAction, NixOsSnapshot, run_nix_action};
use crate::oracle::{GodFifo, HOLYC_ORACLE_ACTIVE, Oracle, OracleError};
use crate::radar::{ProcessEntry, RadarSnapshot, format_rate_kbps, kill_process};
use crate::rog_g614::{
    AuraTarget, ROG_AURA_MODES, ROG_AURA_SPEEDS, ROG_AURA_ZONES, ROG_FAN_CHANNELS,
    ROG_QUICK_COLORS, RogControlState, RogTab, render_fan_curve_braille, send_daemon_cmd,
};
use crate::scenes::{SceneDef, load_scenes, run_scene};
use crate::shell::{
    RunningCommand, ShellEvent, ShellLine, ShellLineKind, format_short_cwd, resolve_cd_target,
};
use crate::star::{
    STAR_MINI_FRAMES, StarAlert, StarFrame, compute_star_alert, precompute_star_frames,
    reactive_frame_step,
};
use crate::status::{ServiceState, ServiceStatus};
use crate::system::{
    DesktopSnapshot, HardwareSnapshot, adjust_brightness, adjust_volume, cycle_asus_profile,
    cycle_audio_sink, cycle_charge_limit, cycle_display_refresh, reset_cpu_defaults,
    set_asus_profile, set_charge_limit, set_cpu_boost, set_cpu_governor, set_cpu_max_freq_mhz,
    toggle_bluetooth, toggle_bt_device, toggle_mute, toggle_tailscale, toggle_wifi,
};
use crate::systemd_explorer::{SystemdUnit, fetch_unit_logs, restart_systemd_unit};
use crate::telemetry::{
    GpuStats, SysStats, current_local_hms, format_gpu_line, format_sys_line, make_bar,
    make_sparkline,
};
use crate::theme::{TEMPLE_OS, Theme};
use crate::worker::{WorkerEvent, WorkerHandle};

const ANIM_INTERVAL: Duration = Duration::from_millis(45);
const INTRO_FRAME_INTERVAL: Duration = Duration::from_millis(25);
const SPLASH_LOAD_DURATION: Duration = Duration::from_millis(750);
const TRANSITION_DURATION: Duration = Duration::from_millis(380);
const VIEW_TRANSITION_DURATION: Duration = Duration::from_millis(170);
const LOG_POLL_INTERVAL: Duration = Duration::from_millis(2000);

#[derive(Debug, Clone, Copy)]
struct ViewTransition {
    started_at: Instant,
    /// true = drilling deeper (slide in from right), false = going back (slide in from left)
    forward: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IntroStage {
    Splash { started_at: Instant },
    Transition { started_at: Instant },
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Home,
    Domain(DomainId),
    Sub(SubTopicId),
}

#[derive(Debug, Clone)]
enum ConfirmAction {
    BuiltInTool(&'static ToolAction),
    CustomTool(CustomToolConfig),
    Scene(SceneDef),
    NixAction(&'static NixAction),
    PowerAction(&'static PowerAction),
    RestartUnit(SystemdUnit),
    KillProcess { pid: u32, name: String },
}

impl ConfirmAction {
    fn label(&self) -> String {
        match self {
            ConfirmAction::BuiltInTool(t) => t.name.to_string(),
            ConfirmAction::CustomTool(t) => t.name.clone(),
            ConfirmAction::Scene(s) => s.name.clone(),
            ConfirmAction::NixAction(a) => format!("NixOS: {}", a.name),
            ConfirmAction::PowerAction(p) => format!("Power: {}", p.name),
            ConfirmAction::RestartUnit(u) => format!("Restart {}", u.name),
            ConfirmAction::KillProcess { pid, name } => format!("Kill {name} (PID {pid})"),
        }
    }
}

#[derive(Debug, Clone)]
enum PaletteAction {
    JumpDomain(DomainId),
    JumpSub(SubTopicId),
    RunNixAction(&'static NixAction),
    RunPowerAction(&'static PowerAction),
    MediaPlayPause,
    ToggleService(&'static ServiceDef),
    RunBuiltInTool(&'static ToolAction),
    RunCustomTool(CustomToolConfig),
    RunScene(SceneDef),
    SetAsusProfile(&'static str),
    SetChargeLimit(u8),
    ToggleMute,
    ToggleWifi,
    ToggleBluetooth,
    ToggleTailscale,
}

#[derive(Debug, Clone)]
struct PaletteEntry {
    label: String,
    category: &'static str,
    action: PaletteAction,
}

#[derive(Debug, Default)]
struct HitRegions {
    bento_cards: Vec<(Rect, usize)>,
    list_rows: Vec<(Rect, usize)>,
    log_area: Option<Rect>,
    oracle_area: Option<Rect>,
    home_media_box: Option<Rect>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PendingOracle {
    source: u8, // 7 = Bible, 8 = Tractatus
    full_quote: bool,
    needed_bits: usize,
}

struct AppState {
    intro: IntroStage,
    view: View,
    view_trans: Option<ViewTransition>,
    menu_idx: usize,
    item_idx: usize,
    show_logs: bool,
    log_scroll: usize,
    cached_logs_svc: Option<&'static str>,
    cached_logs: Vec<String>,
    last_log_req: Instant,
    show_help: bool,
    palette_open: bool,
    palette_query: String,
    palette_idx: usize,
    frame_idx: usize,
    pending_confirm: Option<ConfirmAction>,
    feedback: ActionFeedback,
    services: Vec<&'static ServiceDef>,
    scenes: Vec<SceneDef>,
    extra_tools: Vec<CustomToolConfig>,
    statuses: HashMap<&'static str, ServiceStatus>,
    gpu: Option<GpuStats>,
    sys_stats: SysStats,
    hardware: HardwareSnapshot,
    rog: RogControlState,
    desktop: DesktopSnapshot,
    radar: RadarSnapshot,
    nixos: NixOsSnapshot,
    systemd_units: Vec<SystemdUnit>,
    unit_logs: Vec<String>,
    media: MediaSnapshot,
    media_synced_at: Instant,
    preferred_media_bus: Option<String>,
    block_devices: Vec<BlockDevice>,
    notes_lines: Vec<String>,
    notes_cursor: usize,
    gpu_hist: VecDeque<u8>,
    cpu_hist: VecDeque<u8>,
    net_hist: VecDeque<u8>,
    clock_str: String,
    star_xl: Vec<StarFrame>,
    star_hd: Vec<StarFrame>,
    star_md: Vec<StarFrame>,
    shell_cwd: PathBuf,
    shell_input: String,
    shell_history: Vec<String>,
    shell_hist_idx: Option<usize>,
    shell_lines: Vec<ShellLine>,
    shell_scroll: usize,
    shell_running: Option<RunningCommand>,
    god_fifo: GodFifo,
    bible_oracle: Oracle,
    witt_oracle: Oracle,
    oracle_source: u8, // 0 = none, 7 = bible, 8 = wittgenstein
    oracle_title: String,
    oracle_modal_open: bool,
    pending_oracle: Option<PendingOracle>,
    oracle_scroll: u16,
    god_words_es: Vec<String>,
    god_words_en: Vec<String>,
    oracle_banner: Option<(String, String)>,
    hits: HitRegions,
}

impl AppState {
    fn new(cfg: &CupulaConfig) -> Self {
        let services = build_services_with_config(cfg);
        let scenes = load_scenes(cfg);
        let mut statuses = HashMap::with_capacity(services.len());
        for &svc in &services {
            statuses.insert(
                svc.id,
                ServiceStatus {
                    state: ServiceState::Stopped,
                    detail: "...".to_string(),
                },
            );
        }
        Self {
            intro: IntroStage::Splash {
                started_at: Instant::now(),
            },
            view: View::Home,
            view_trans: None,
            menu_idx: 0,
            item_idx: 0,
            show_logs: false,
            log_scroll: 0,
            cached_logs_svc: None,
            cached_logs: Vec::new(),
            last_log_req: Instant::now() - LOG_POLL_INTERVAL,
            show_help: false,
            palette_open: false,
            palette_query: String::new(),
            palette_idx: 0,
            frame_idx: 0,
            pending_confirm: None,
            feedback: ActionFeedback::info(
                "Arrows/Mouse + Enter (1-4) · ':' Terminal · '/' Palette · '?' Help · 'q' Quit",
            ),
            services,
            scenes,
            extra_tools: cfg.extra_tools.clone(),
            statuses,
            gpu: None,
            sys_stats: SysStats {
                cpu_pct: 0,
                ram_used_mb: 0,
                ram_total_mb: 1,
                load_1m: 0.0,
            },
            hardware: HardwareSnapshot::default(),
            rog: RogControlState::new(),
            desktop: DesktopSnapshot::default(),
            radar: RadarSnapshot::default(),
            nixos: NixOsSnapshot::default(),
            systemd_units: Vec::new(),
            unit_logs: Vec::new(),
            media: MediaSnapshot::default(),
            media_synced_at: Instant::now(),
            preferred_media_bus: None,
            block_devices: Vec::new(),
            notes_lines: load_notes(),
            notes_cursor: 0,
            gpu_hist: VecDeque::with_capacity(24),
            cpu_hist: VecDeque::with_capacity(24),
            net_hist: VecDeque::with_capacity(24),
            clock_str: current_local_hms(),
            star_xl: precompute_star_frames(42, 18, 36, 0.16),
            star_hd: precompute_star_frames(21, 7, 36, 0.16),
            star_md: precompute_star_frames(13, 5, 36, 0.16),
            shell_cwd: std::env::current_dir().unwrap_or_else(|_| home_dir()),
            shell_input: String::new(),
            shell_history: Vec::new(),
            shell_hist_idx: None,
            shell_lines: vec![ShellLine {
                text: "Integrated Shell ready · Type any command, 'cd <dir>', 'clear', 'exit', or '!cmd' for interactive TTY (e.g. !btop, !nvim).".to_string(),
                kind: ShellLineKind::Meta,
            }],
            shell_scroll: 0,
            shell_running: None,
            god_fifo: GodFifo::new(),
            bible_oracle: Oracle::bible(),
            witt_oracle: Oracle::wittgenstein(),
            oracle_source: 0,
            oracle_title: if HOLYC_ORACLE_ACTIVE {
                "+ BIBLE (F7) & :: TRACTATUS (F8) · HolyC".to_string()
            } else {
                "+ BIBLE (F7) & :: TRACTATUS (F8)".to_string()
            },
            oracle_modal_open: false,
            pending_oracle: None,
            oracle_scroll: 0,
            god_words_es: Vec::new(),
            god_words_en: Vec::new(),
            oracle_banner: None,
            hits: HitRegions::default(),
        }
    }

    fn theme(&self) -> Theme {
        TEMPLE_OS
    }

    fn go_view(&mut self, next: View, forward: bool) {
        if self.view != next {
            self.view = next;
            self.view_trans = Some(ViewTransition {
                started_at: Instant::now(),
                forward,
            });
        }
    }

    fn services_in(&self, sec: SectionId) -> Vec<&'static ServiceDef> {
        self.services
            .iter()
            .copied()
            .filter(|s| s.category == sec)
            .collect()
    }

    fn active_total(&self) -> usize {
        self.statuses
            .values()
            .filter(|s| s.state == ServiceState::Active)
            .count()
    }

    fn has_failed_service(&self) -> bool {
        self.statuses
            .values()
            .any(|s| s.detail.contains("failed"))
    }

    fn peak_load_pct(&self) -> u8 {
        let gpu_u = self.gpu.as_ref().map(|g| g.util).unwrap_or(0);
        gpu_u.max(self.sys_stats.cpu_pct)
    }

    fn radar_processes(&self) -> Vec<ProcessEntry> {
        let mut all = Vec::with_capacity(self.radar.vram_procs.len() + self.radar.ram_procs.len());
        all.extend(self.radar.vram_procs.iter().cloned());
        all.extend(self.radar.ram_procs.iter().cloned());
        all
    }

    fn live_media_position(&self) -> Option<u64> {
        let base = self.media.position_sec?;
        let pos = if self.media.status == "Playing" {
            base.saturating_add(self.media_synced_at.elapsed().as_secs())
        } else {
            base
        };
        Some(match self.media.duration_sec {
            Some(dur) if dur > 0 => pos.min(dur),
            _ => pos,
        })
    }

    fn apply_worker_event(&mut self, ev: WorkerEvent) {
        match ev {
            WorkerEvent::Telemetry(snap) => {
                self.statuses = snap.statuses;
                self.gpu = snap.gpu;
                self.sys_stats = snap.sys_stats;
                self.hardware = snap.hardware;
                self.desktop = snap.desktop;
                self.radar = snap.radar;
                self.nixos = snap.nixos;
                self.systemd_units = snap.systemd_units;
                self.media = snap.media;
                self.media_synced_at = Instant::now();
                self.block_devices = snap.block_devices;

                if let Some(g) = &self.gpu {
                    if self.gpu_hist.len() >= 24 {
                        self.gpu_hist.pop_front();
                    }
                    self.gpu_hist.push_back(g.util);
                }
                if self.cpu_hist.len() >= 24 {
                    self.cpu_hist.pop_front();
                }
                self.cpu_hist.push_back(self.sys_stats.cpu_pct);

                let total_kbps = self.radar.net.rx_kbps.saturating_add(self.radar.net.tx_kbps);
                // Logarithmic-ish scale capped at 10 MiB/s -> 100
                let net_score = ((total_kbps as f64 / 102.4).min(100.0)).round() as u8;
                if self.net_hist.len() >= 24 {
                    self.net_hist.pop_front();
                }
                self.net_hist.push_back(net_score);
            }
            WorkerEvent::Logs(log_snap) => {
                self.cached_logs_svc = Some(log_snap.svc_id);
                self.cached_logs = log_snap.lines;
            }
        }
    }

    fn build_palette_entries(&self) -> Vec<PaletteEntry> {
        let mut items = Vec::new();
        for dom in DOMAINS {
            items.push(PaletteEntry {
                label: format!("Open [{}] {}", dom.key, dom.title),
                category: "DOMAIN",
                action: PaletteAction::JumpDomain(dom.id),
            });
        }
        for sub in SUBTOPICS {
            items.push(PaletteEntry {
                label: format!("{} {} — {}", sub.icon, sub.name, sub.summary),
                category: "SECTION",
                action: PaletteAction::JumpSub(sub.id),
            });
        }
        for act in NIX_ACTIONS {
            items.push(PaletteEntry {
                label: format!("{} NixOS: {} — {}", act.icon, act.name, act.summary),
                category: "NIXOS",
                action: PaletteAction::RunNixAction(act),
            });
        }
        for act in POWER_ACTIONS {
            items.push(PaletteEntry {
                label: format!("{} Power: {} — {}", act.icon, act.name, act.summary),
                category: "POWER",
                action: PaletteAction::RunPowerAction(act),
            });
        }
        items.push(PaletteEntry {
            label: "> Media: Play / Pause (MPRIS)".to_string(),
            category: "MEDIA",
            action: PaletteAction::MediaPlayPause,
        });
        for &svc in &self.services {
            let st = self
                .statuses
                .get(svc.id)
                .map(|s| s.state.dot())
                .unwrap_or("○");
            items.push(PaletteEntry {
                label: format!("{st} Toggle {} ({})", svc.name, svc.id),
                category: "SERVICE",
                action: PaletteAction::ToggleService(svc),
            });
        }
        for sc in &self.scenes {
            items.push(PaletteEntry {
                label: format!("{} Scene: {} — {}", sc.icon, sc.name, sc.summary),
                category: "SCENE",
                action: PaletteAction::RunScene(sc.clone()),
            });
        }
        for tool in TOOLS {
            items.push(PaletteEntry {
                label: format!("{} Tool: {} — {}", tool.icon, tool.name, tool.summary),
                category: "TOOL",
                action: PaletteAction::RunBuiltInTool(tool),
            });
        }
        for tool in &self.extra_tools {
            items.push(PaletteEntry {
                label: format!("{} Tool: {}", tool.icon, tool.name),
                category: "TOOL",
                action: PaletteAction::RunCustomTool(tool.clone()),
            });
        }
        for prof in ["Quiet", "Balanced", "Performance"] {
            items.push(PaletteEntry {
                label: format!("ASUS Profile -> {prof}"),
                category: "ROG",
                action: PaletteAction::SetAsusProfile(prof),
            });
        }
        for lim in [60u8, 80, 100] {
            items.push(PaletteEntry {
                label: format!("Battery Charge Limit -> {lim}%"),
                category: "ROG",
                action: PaletteAction::SetChargeLimit(lim),
            });
        }
        items.push(PaletteEntry {
            label: "Toggle Audio Mute".to_string(),
            category: "DESKTOP",
            action: PaletteAction::ToggleMute,
        });
        items.push(PaletteEntry {
            label: "Toggle Wi-Fi Radio".to_string(),
            category: "DESKTOP",
            action: PaletteAction::ToggleWifi,
        });
        items.push(PaletteEntry {
            label: "Toggle Bluetooth Power".to_string(),
            category: "DESKTOP",
            action: PaletteAction::ToggleBluetooth,
        });
        items.push(PaletteEntry {
            label: "Toggle Tailscale VPN".to_string(),
            category: "DESKTOP",
            action: PaletteAction::ToggleTailscale,
        });
        items
    }

    fn filtered_palette(&self) -> Vec<PaletteEntry> {
        let all = self.build_palette_entries();
        filter_palette_entries(all, &self.palette_query)
    }
}

pub fn matches_fuzzy(haystack: &str, query: &str) -> bool {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    let h = haystack.to_ascii_lowercase();
    q.split_whitespace().all(|tok| h.contains(tok))
}

fn filter_palette_entries(entries: Vec<PaletteEntry>, query: &str) -> Vec<PaletteEntry> {
    entries
        .into_iter()
        .filter(|e| matches_fuzzy(&format!("{} {}", e.category, e.label), query))
        .collect()
}

fn usage_color(ratio: f64, theme: Theme) -> Color {
    if ratio >= 0.85 {
        theme.err
    } else if ratio >= 0.60 {
        theme.warn
    } else {
        theme.ok
    }
}

fn domain_color(dom: DomainId, theme: Theme) -> Color {
    match dom {
        DomainId::System => theme.primary,
        DomainId::Services => theme.accent,
        DomainId::Desktop => theme.warn,
        DomainId::Actions => theme.ok,
    }
}

fn sub_to_service_section(sub: SubTopicId) -> Option<SectionId> {
    match sub {
        SubTopicId::ServicesAi => Some(SectionId::Ai),
        SubTopicId::ServicesDsh => Some(SectionId::Dsh),
        SubTopicId::ServicesSys => Some(SectionId::Sys),
        _ => None,
    }
}

fn run_suspended_command(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    cmd: &[&str],
    pause: bool,
    banner: &str,
) -> i32 {
    if cmd.is_empty() {
        return 1;
    }
    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), DisableMouseCapture, LeaveAlternateScreen);
    let _ = terminal.show_cursor();

    let styled = !banner.is_empty();
    if styled {
        // TempleOS VGA cyan canvas (#00AAAA) + full-width centered gold double-border header (#FFFF55)
        let w = crossterm::terminal::size()
            .map(|(cols, _)| cols as usize)
            .unwrap_or(84)
            .max(40);
        let inner_w = w.saturating_sub(2);
        let border = "═".repeat(inner_w);
        let title = "::  CÚPULA CENTRAL · SYSTEM EXECUTION  ::";
        let title_trimmed: String = title.chars().take(inner_w).collect();
        let title_pad = inner_w.saturating_sub(title_trimmed.chars().count());
        let title_l = title_pad / 2;
        let title_r = title_pad - title_l;

        let sub = format!("> {banner}");
        let sub_trimmed: String = sub.chars().take(inner_w).collect();
        let sub_pad = inner_w.saturating_sub(sub_trimmed.chars().count());
        let sub_l = sub_pad / 2;
        let sub_r = sub_pad - sub_l;

        print!("\x1b[48;2;0;170;170m\x1b[38;2;255;255;255m\x1b[2J\x1b[H");
        println!("\x1b[1;38;2;255;255;85m╔{border}╗");
        println!("║{}{title_trimmed}{}║", " ".repeat(title_l), " ".repeat(title_r));
        println!(
            "║\x1b[38;2;85;255;255m{}{sub_trimmed}{}\x1b[38;2;255;255;85m║",
            " ".repeat(sub_l),
            " ".repeat(sub_r)
        );
        println!("╚{border}╝\x1b[0m\x1b[48;2;0;170;170m\x1b[38;2;255;255;255m\n");
        let _ = io::stdout().flush();
    }

    let rc = Command::new(cmd[0])
        .args(&cmd[1..])
        .status()
        .ok()
        .and_then(|s| s.code())
        .unwrap_or(1);

    if pause {
        if styled {
            if rc == 0 {
                println!("\n\x1b[1;38;2;85;255;85m [OK] Finished cleanly (exit 0)\x1b[0m\x1b[48;2;0;170;170m");
            } else {
                println!("\n\x1b[1;38;2;255;85;85m [ERR] Exited with code {rc}\x1b[0m\x1b[48;2;0;170;170m");
            }
            print!("\x1b[1;38;2;255;255;85m > Press [Enter] to return to Cúpula Central...\x1b[0m\x1b[48;2;0;170;170m ");
        } else {
            print!("\nPress Enter to return to Cúpula Central...");
        }
        let _ = io::stdout().flush();
        let mut buf = String::new();
        let _ = io::stdin().read_line(&mut buf);
    }

    if styled {
        print!("\x1b[0m");
        let _ = io::stdout().flush();
    }

    let _ = enable_raw_mode();
    let _ = execute!(terminal.backend_mut(), EnterAlternateScreen, EnableMouseCapture);
    let _ = terminal.hide_cursor();
    let _ = terminal.clear();
    rc
}

fn run_custom_tool(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    tool: &CustomToolConfig,
) -> ActionFeedback {
    let banner = format!("Running custom tool: {}", tool.name);
    let rc = run_suspended_command(terminal, &["sh", "-c", &tool.command], tool.pause, &banner);
    if rc == 0 {
        ActionFeedback::ok(format!("{} finished.", tool.name))
    } else {
        ActionFeedback::err(format!("{} exited with code {rc}.", tool.name))
    }
}

pub fn run_tui() -> io::Result<()> {
    // Restore the terminal before the default hook prints, or a panic leaves the shell in raw mode.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let mut out = io::stdout();
        let _ = execute!(out, DisableMouseCapture, LeaveAlternateScreen, crossterm::cursor::Show);
        default_hook(info);
    }));

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    terminal.hide_cursor()?;

    let res = run_event_loop(&mut terminal);

    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), DisableMouseCapture, LeaveAlternateScreen);
    let _ = terminal.show_cursor();
    res
}

fn run_event_loop(terminal: &mut Terminal<CrosstermBackend<io::Stdout>>) -> io::Result<()> {
    let cfg = load_config();
    let mut app = AppState::new(&cfg);
    let worker = WorkerHandle::spawn(app.services.clone());
    worker.request_refresh();

    let mut last_clock = Instant::now();
    let mut last_anim = Instant::now();

    loop {
        while let Some(ev) = worker.try_recv() {
            app.apply_worker_event(ev);
        }

        // Drain streaming output from any running integrated-terminal command
        let mut cmd_finished = false;
        if let Some(running) = &app.shell_running {
            while let Some(ev) = running.try_recv() {
                match ev {
                    ShellEvent::Line(line) => {
                        app.shell_lines.push(line);
                        if app.shell_lines.len() > 600 {
                            let drop_n = app.shell_lines.len() - 600;
                            app.shell_lines.drain(0..drop_n);
                        }
                    }
                    ShellEvent::Finished { code } => {
                        let tag = if code == 0 {
                            "[OK] exited (0)".to_string()
                        } else {
                            format!("[ERR] exited ({code})")
                        };
                        app.shell_lines.push(ShellLine {
                            text: tag,
                            kind: ShellLineKind::Meta,
                        });
                        cmd_finished = true;
                        break;
                    }
                }
            }
        }
        if cmd_finished {
            app.shell_running = None;
            worker.request_refresh();
        }

        if let Some(res) = app.rog.flush_live_rgb_if_due() {
            app.feedback = match res {
                Ok(msg) => ActionFeedback::ok(if msg.is_empty() { "RGB actualizado.".into() } else { msg }),
                Err(err) => ActionFeedback::err(err),
            };
        }

        if last_clock.elapsed() >= Duration::from_secs(1) {
            app.clock_str = current_local_hms();
            last_clock = Instant::now();
        }

        // Request cached logs periodically only when the log pane is visible
        if app.show_logs
            && let View::Sub(sub) = app.view
            && let Some(sec_id) = sub_to_service_section(sub)
        {
            let svcs = app.services_in(sec_id);
            if let Some(&svc) = svcs.get(app.item_idx.min(svcs.len().saturating_sub(1))) {
                let svc_changed = app.cached_logs_svc != Some(svc.id);
                if svc_changed || app.last_log_req.elapsed() >= LOG_POLL_INTERVAL {
                    if svc_changed {
                        app.log_scroll = 0;
                    }
                    worker.request_logs(svc, 120);
                    app.last_log_req = Instant::now();
                }
            }
        }

        if let IntroStage::Transition { started_at } = app.intro
            && started_at.elapsed() >= TRANSITION_DURATION
        {
            app.intro = IntroStage::Done;
        }
        if let Some(vt) = app.view_trans
            && vt.started_at.elapsed() >= VIEW_TRANSITION_DURATION
        {
            app.view_trans = None;
        }

        if last_anim.elapsed() >= Duration::from_millis(65) {
            let step = reactive_frame_step(app.peak_load_pct());
            app.frame_idx = (app.frame_idx + step) % app.star_hd.len();
            last_anim = Instant::now();
        }

        app.hits = HitRegions::default();
        terminal.draw(|f| render_ui(f, &mut app))?;

        let poll_dur = if app.intro == IntroStage::Done && app.view_trans.is_none() {
            ANIM_INTERVAL
        } else {
            INTRO_FRAME_INTERVAL
        };
        if event::poll(poll_dur)? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    app.god_fifo.feed_event();
                    if handle_key(terminal, &mut app, key.code, key.modifiers, &worker) {
                        break;
                    }
                }
                Event::Mouse(mouse) => {
                    app.god_fifo.feed_event();
                    if let Some(pending) = app.pending_oracle {
                        if app.god_fifo.len() >= pending.needed_bits {
                            app.pending_oracle = None;
                            trigger_oracle(&mut app, pending.source, pending.full_quote);
                        }
                    } else {
                        handle_mouse(terminal, &mut app, mouse, &worker);
                    }
                }
                Event::Resize(_, _) => {}
                _ => {}
            }
        }
    }
    Ok(())
}

fn execute_confirm_action(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut AppState,
    action: ConfirmAction,
    worker: &WorkerHandle,
) {
    let mut runner = |cmd: &[&str], pause: bool, banner: &str| {
        run_suspended_command(terminal, cmd, pause, banner)
    };
    app.feedback = match action {
        ConfirmAction::BuiltInTool(tool) => run_tool_action(tool, &mut runner),
        ConfirmAction::CustomTool(tool) => run_custom_tool(terminal, &tool),
        ConfirmAction::Scene(scene) => run_scene(&scene, &app.services, &mut runner),
        ConfirmAction::NixAction(act) => run_nix_action(act, app.nixos.has_nh, &mut runner),
        ConfirmAction::PowerAction(act) => run_power_action(act),
        ConfirmAction::RestartUnit(unit) => restart_systemd_unit(&unit, &mut runner),
        ConfirmAction::KillProcess { pid, name } => kill_process(pid, &name),
    };
    worker.request_refresh();
}

fn execute_palette_action(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut AppState,
    action: PaletteAction,
    worker: &WorkerHandle,
) {
    match action {
        PaletteAction::JumpDomain(dom_id) => {
            app.go_view(View::Domain(dom_id), true);
            app.item_idx = 0;
            app.show_logs = false;
            if let Some(idx) = DOMAINS.iter().position(|d| d.id == dom_id) {
                app.menu_idx = idx;
            }
            app.feedback = ActionFeedback::info(format!("Domain: {}.", dom_id.as_str()));
        }
        PaletteAction::JumpSub(sub_id) => {
            app.go_view(View::Sub(sub_id), true);
            app.item_idx = 0;
            app.show_logs = false;
            app.feedback = ActionFeedback::info(format!("Section: {}.", sub_id.title()));
        }
        PaletteAction::RunNixAction(act) => {
            if act.id == "open-shell" {
                app.shell_cwd = PathBuf::from(NIXOS_DIR);
                app.go_view(View::Sub(SubTopicId::Terminal), true);
                app.feedback = ActionFeedback::info("Terminal opened in ~/nixos-config.");
            } else if act.confirm {
                app.pending_confirm = Some(ConfirmAction::NixAction(act));
            } else {
                let mut runner = |cmd: &[&str], pause: bool, banner: &str| {
                    run_suspended_command(terminal, cmd, pause, banner)
                };
                app.feedback = run_nix_action(act, app.nixos.has_nh, &mut runner);
                worker.request_refresh();
            }
        }
        PaletteAction::RunPowerAction(act) => {
            if act.confirm {
                app.pending_confirm = Some(ConfirmAction::PowerAction(act));
            } else {
                app.feedback = run_power_action(act);
            }
        }
        PaletteAction::MediaPlayPause => {
            app.feedback = run_media_action(&app.media, MediaAction::PlayPause);
            worker.request_refresh();
        }
        PaletteAction::ToggleService(svc) => {
            let mut runner = |cmd: &[&str], pause: bool, banner: &str| {
                run_suspended_command(terminal, cmd, pause, banner)
            };
            app.feedback = toggle_service(svc, &mut runner);
            worker.request_refresh();
        }
        PaletteAction::RunBuiltInTool(tool) => {
            if tool.confirm {
                app.pending_confirm = Some(ConfirmAction::BuiltInTool(tool));
            } else {
                let mut runner = |cmd: &[&str], pause: bool, banner: &str| {
                    run_suspended_command(terminal, cmd, pause, banner)
                };
                app.feedback = run_tool_action(tool, &mut runner);
                worker.request_refresh();
            }
        }
        PaletteAction::RunCustomTool(tool) => {
            if tool.confirm {
                app.pending_confirm = Some(ConfirmAction::CustomTool(tool));
            } else {
                app.feedback = run_custom_tool(terminal, &tool);
                worker.request_refresh();
            }
        }
        PaletteAction::RunScene(scene) => {
            if scene.confirm {
                app.pending_confirm = Some(ConfirmAction::Scene(scene));
            } else {
                let mut runner = |cmd: &[&str], pause: bool, banner: &str| {
                    run_suspended_command(terminal, cmd, pause, banner)
                };
                app.feedback = run_scene(&scene, &app.services, &mut runner);
                worker.request_refresh();
            }
        }
        PaletteAction::SetAsusProfile(p) => {
            app.feedback = set_asus_profile(p);
            worker.request_refresh();
        }
        PaletteAction::SetChargeLimit(lim) => {
            app.feedback = set_charge_limit(lim);
            worker.request_refresh();
        }
        PaletteAction::ToggleMute => {
            app.feedback = toggle_mute();
            worker.request_refresh();
        }
        PaletteAction::ToggleWifi => {
            app.feedback = toggle_wifi(app.desktop.wifi_enabled);
            worker.request_refresh();
        }
        PaletteAction::ToggleBluetooth => {
            app.feedback = toggle_bluetooth(app.desktop.bt_powered);
            worker.request_refresh();
        }
        PaletteAction::ToggleTailscale => {
            let mut runner = |cmd: &[&str], pause: bool, banner: &str| {
                run_suspended_command(terminal, cmd, pause, banner)
            };
            app.feedback = toggle_tailscale(app.desktop.tailscale_online, &mut runner);
            worker.request_refresh();
        }
    }
}

fn handle_mouse(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut AppState,
    mouse: MouseEvent,
    worker: &WorkerHandle,
) {
    if app.intro != IntroStage::Done {
        if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
            app.intro = match app.intro {
                IntroStage::Splash { .. } => IntroStage::Transition {
                    started_at: Instant::now(),
                },
                IntroStage::Transition { .. } | IntroStage::Done => IntroStage::Done,
            };
        }
        return;
    }

    if app.pending_confirm.is_some()
        || app.palette_open
        || app.show_help
        || app.oracle_modal_open
    {
        if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Right)) {
            app.pending_confirm = None;
            app.palette_open = false;
            app.show_help = false;
            app.oracle_modal_open = false;
        }
        return;
    }

    let pos = ratatui::layout::Position {
        x: mouse.column,
        y: mouse.row,
    };

    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            if app.view == View::Home {
                if app.hits.home_media_box.is_some_and(|r| r.contains(pos)) {
                    app.go_view(View::Sub(SubTopicId::DesktopMedia), true);
                    app.item_idx = 1;
                    app.show_logs = false;
                    app.feedback = ActionFeedback::info("Section: Media Player.");
                    return;
                }
                for &(rect, idx) in &app.hits.bento_cards {
                    if rect.contains(pos) {
                        app.menu_idx = idx;
                        let dom = &DOMAINS[idx];
                        app.go_view(View::Domain(dom.id), true);
                        app.item_idx = 0;
                        app.show_logs = false;
                        app.feedback = ActionFeedback::info(format!("Domain: {}.", dom.title));
                        return;
                    }
                }
            } else {
                let rows = app.hits.list_rows.clone();
                for (rect, idx) in rows {
                    if rect.contains(pos) {
                        if app.item_idx == idx {
                            let _ = handle_key(
                                terminal,
                                app,
                                KeyCode::Enter,
                                KeyModifiers::NONE,
                                worker,
                            );
                        } else {
                            app.item_idx = idx;
                        }
                        return;
                    }
                }
            }
        }
        MouseEventKind::ScrollUp => {
            if app.oracle_modal_open || app.hits.oracle_area.is_some_and(|r| r.contains(pos)) {
                app.oracle_scroll = app.oracle_scroll.saturating_sub(2);
            } else if app.view == View::Sub(SubTopicId::Terminal) {
                app.shell_scroll = app.shell_scroll.saturating_add(3);
            } else if app.show_logs && app.hits.log_area.is_some_and(|r| r.contains(pos)) {
                app.log_scroll = app.log_scroll.saturating_add(3);
            } else if app.view != View::Home {
                let _ = handle_key(terminal, app, KeyCode::Up, KeyModifiers::NONE, worker);
            }
        }
        MouseEventKind::ScrollDown => {
            if app.oracle_modal_open || app.hits.oracle_area.is_some_and(|r| r.contains(pos)) {
                app.oracle_scroll = app.oracle_scroll.saturating_add(2);
            } else if app.view == View::Sub(SubTopicId::Terminal) {
                app.shell_scroll = app.shell_scroll.saturating_sub(3);
            } else if app.show_logs && app.hits.log_area.is_some_and(|r| r.contains(pos)) {
                app.log_scroll = app.log_scroll.saturating_sub(3);
            } else if app.view != View::Home {
                let _ = handle_key(terminal, app, KeyCode::Down, KeyModifiers::NONE, worker);
            }
        }
        _ => {}
    }
}

/// Returns `true` when the user requests to quit.
fn handle_key(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut AppState,
    code: KeyCode,
    modifiers: KeyModifiers,
    worker: &WorkerHandle,
) -> bool {
    // 0. Intro Splash / Transition
    match app.intro {
        IntroStage::Splash { .. } => match code {
            KeyCode::Enter | KeyCode::Char(' ') => {
                app.intro = IntroStage::Transition {
                    started_at: Instant::now(),
                };
                return false;
            }
            KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc => return true,
            _ => return false,
        },
        IntroStage::Transition { .. } => {
            if matches!(code, KeyCode::Char('q') | KeyCode::Char('Q')) {
                return true;
            }
            // Any other key during transition jumps straight into the cockpit
            app.intro = IntroStage::Done;
            return false;
        }
        IntroStage::Done => {}
    }

    // 1. Confirm modal
    if let Some(action) = app.pending_confirm.take() {
        if matches!(code, KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter) {
            execute_confirm_action(terminal, app, action, worker);
        } else {
            app.feedback = ActionFeedback::info(format!("Cancelled '{}'.", action.label()));
        }
        return false;
    }

    // 2. Help modal
    if app.show_help {
        if matches!(code, KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') | KeyCode::Enter) {
            app.show_help = false;
        }
        return false;
    }

    // 3. Command Palette modal
    if app.palette_open {
        let filtered = app.filtered_palette();
        match code {
            KeyCode::Esc => {
                app.palette_open = false;
            }
            KeyCode::Up => {
                if !filtered.is_empty() {
                    app.palette_idx = (app.palette_idx + filtered.len() - 1) % filtered.len();
                }
            }
            KeyCode::Down => {
                if !filtered.is_empty() {
                    app.palette_idx = (app.palette_idx + 1) % filtered.len();
                }
            }
            KeyCode::Backspace => {
                app.palette_query.pop();
                app.palette_idx = 0;
            }
            KeyCode::Enter => {
                if let Some(entry) = filtered.get(app.palette_idx.min(filtered.len().saturating_sub(1))) {
                    let act = entry.action.clone();
                    app.palette_open = false;
                    execute_palette_action(terminal, app, act, worker);
                } else {
                    app.palette_open = false;
                }
            }
            KeyCode::Char(c) if !modifiers.contains(KeyModifiers::CONTROL) => {
                app.palette_query.push(c);
                app.palette_idx = 0;
            }
            _ => {}
        }
        return false;
    }

    // TempleOS "Press keys for God" modal: every key/mouse event feeds 1 pure RDTSC bit
    if let Some(pending) = app.pending_oracle {
        if code == KeyCode::Esc {
            app.pending_oracle = None;
            app.feedback = ActionFeedback::info("Oracle cancelled.");
        } else if app.god_fifo.len() >= pending.needed_bits {
            app.pending_oracle = None;
            trigger_oracle(app, pending.source, pending.full_quote);
        }
        return false;
    }

    // Global Oracles: F7/Ctrl+F7 = Bible (RV60+KJV), F8/Ctrl+F8 = Wittgenstein (Tractatus ES+EN)
    if matches!(code, KeyCode::F(7) | KeyCode::F(8)) {
        let src_id = if code == KeyCode::F(8) { 8 } else { 7 };
        trigger_oracle(app, src_id, modifiers.contains(KeyModifiers::CONTROL));
        return false;
    }
    if app.oracle_modal_open {
        match code {
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => app.oracle_modal_open = false,
            KeyCode::PageDown | KeyCode::Down | KeyCode::Char('j') => {
                app.oracle_scroll = app.oracle_scroll.saturating_add(2);
            }
            KeyCode::PageUp | KeyCode::Up | KeyCode::Char('k') => {
                app.oracle_scroll = app.oracle_scroll.saturating_sub(2);
            }
            _ => {}
        }
        return false;
    }
    if !app.god_words_es.is_empty() {
        app.god_words_es.clear();
        app.god_words_en.clear();
    }

    // Global shortcuts
    if modifiers.contains(KeyModifiers::CONTROL) && matches!(code, KeyCode::Char('k') | KeyCode::Char('p')) {
        app.palette_open = true;
        app.palette_query.clear();
        app.palette_idx = 0;
        return false;
    }

    // 4. Integrated Terminal & Notes editor capture normal typing before global single-letter shortcuts
    if app.view == View::Sub(SubTopicId::Terminal) {
        return handle_terminal_key(terminal, app, code, modifiers, worker);
    }
    if app.view == View::Sub(SubTopicId::Notes) {
        return handle_notes_key(app, code, modifiers);
    }

    match code {
        KeyCode::Char('q') | KeyCode::Char('Q') => return true,
        KeyCode::Char(':') | KeyCode::Char('`') => {
            app.go_view(View::Sub(SubTopicId::Terminal), true);
            app.show_logs = false;
            app.feedback = ActionFeedback::info("Integrated Terminal — type any command, '!cmd' for TTY, Esc for Menu.");
            return false;
        }
        KeyCode::Char('/') => {
            app.palette_open = true;
            app.palette_query.clear();
            app.palette_idx = 0;
            return false;
        }
        KeyCode::Char('?') => {
            app.show_help = true;
            return false;
        }
        KeyCode::Char('r') | KeyCode::Char('R') => {
            app.feedback = ActionFeedback::info("Refreshing telemetry...");
            worker.request_refresh();
            return false;
        }
        KeyCode::Char('5') if app.view == View::Home => {
            app.go_view(View::Sub(SubTopicId::DesktopMedia), true);
            app.item_idx = 1;
            app.show_logs = false;
            app.feedback = ActionFeedback::info("Section: Media Player.");
            return false;
        }
        KeyCode::Char(c @ '1'..='4') if app.view == View::Home => {
            let idx = (c as usize) - ('1' as usize);
            if let Some(dom) = DOMAINS.get(idx) {
                app.go_view(View::Domain(dom.id), true);
                app.menu_idx = idx;
                app.item_idx = 0;
                app.show_logs = false;
                app.feedback = ActionFeedback::info(format!("Domain: {}.", dom.title));
            }
            return false;
        }
        _ => {}
    }

    match app.view {
        View::Home => {
            let row = app.menu_idx / 2;
            let col = app.menu_idx % 2;
            match code {
                KeyCode::Up | KeyCode::Char('k') | KeyCode::Down | KeyCode::Char('j') => {
                    app.menu_idx = (row ^ 1) * 2 + col;
                }
                KeyCode::Left | KeyCode::Char('h') | KeyCode::Right | KeyCode::Char('l') => {
                    app.menu_idx = row * 2 + (col ^ 1);
                }
                KeyCode::PageDown => {
                    app.oracle_scroll = app.oracle_scroll.saturating_add(2);
                }
                KeyCode::PageUp => {
                    app.oracle_scroll = app.oracle_scroll.saturating_sub(2);
                }
                KeyCode::Char('p') | KeyCode::Char('P') => {
                    app.feedback = run_media_action(&app.media, MediaAction::PlayPause);
                    worker.request_refresh();
                }
                KeyCode::Char('[') => {
                    app.feedback = run_media_action(&app.media, MediaAction::Previous);
                    worker.request_refresh();
                }
                KeyCode::Char(']') => {
                    app.feedback = run_media_action(&app.media, MediaAction::Next);
                    worker.request_refresh();
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    let dom = &DOMAINS[app.menu_idx];
                    app.go_view(View::Domain(dom.id), true);
                    app.item_idx = 0;
                    app.show_logs = false;
                    app.feedback = ActionFeedback::info(format!("Domain: {}.", dom.title));
                }
                _ => {}
            }
        }
        View::Domain(dom_id) => {
            let subs = subtopics_in_domain(dom_id);
            match code {
                KeyCode::Esc | KeyCode::Left | KeyCode::Backspace | KeyCode::Char('m') | KeyCode::Char('M') => {
                    app.go_view(View::Home, false);
                    app.feedback = ActionFeedback::info("Main Menu.");
                }
                KeyCode::Up | KeyCode::Char('k') if !subs.is_empty() => {
                    app.item_idx = (app.item_idx + subs.len() - 1) % subs.len();
                }
                KeyCode::Down | KeyCode::Char('j') if !subs.is_empty() => {
                    app.item_idx = (app.item_idx + 1) % subs.len();
                }
                KeyCode::Char(c @ '1'..='9') => {
                    let idx = (c as usize) - ('1' as usize);
                    if let Some(sub) = subs.get(idx) {
                        app.go_view(View::Sub(sub.id), true);
                        app.item_idx = 0;
                        app.show_logs = false;
                        app.feedback = ActionFeedback::info(format!("Section: {}.", sub.name));
                    }
                }
                KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Right | KeyCode::Char('l') if !subs.is_empty() => {
                    let sub = subs[app.item_idx.min(subs.len() - 1)];
                    app.go_view(View::Sub(sub.id), true);
                    app.item_idx = 0;
                    app.show_logs = false;
                    app.feedback = ActionFeedback::info(format!("Section: {}.", sub.name));
                }
                _ => {}
            }
        }
        View::Sub(sub @ (SubTopicId::ServicesAi | SubTopicId::ServicesDsh | SubTopicId::ServicesSys)) => {
            let sec_id = sub_to_service_section(sub).unwrap_or(SectionId::Ai);
            let svcs = app.services_in(sec_id);
            match code {
                KeyCode::Esc | KeyCode::Left | KeyCode::Backspace => {
                    app.go_view(View::Domain(sub.domain()), false);
                    app.item_idx = 0;
                    app.show_logs = false;
                    app.feedback = ActionFeedback::info(format!("Domain: {}.", sub.domain().as_str()));
                }
                KeyCode::Char('m') | KeyCode::Char('M') => {
                    app.go_view(View::Home, false);
                    app.show_logs = false;
                    app.feedback = ActionFeedback::info("Main Menu.");
                }
                KeyCode::Up | KeyCode::Char('k') if !svcs.is_empty() => {
                    app.item_idx = (app.item_idx + svcs.len() - 1) % svcs.len();
                }
                KeyCode::Down | KeyCode::Char('j') if !svcs.is_empty() => {
                    app.item_idx = (app.item_idx + 1) % svcs.len();
                }
                KeyCode::Enter | KeyCode::Char(' ') if !svcs.is_empty() => {
                    let svc = svcs[app.item_idx.min(svcs.len() - 1)];
                    let mut runner = |cmd: &[&str], pause: bool, banner: &str| {
                        run_suspended_command(terminal, cmd, pause, banner)
                    };
                    app.feedback = toggle_service(svc, &mut runner);
                    worker.request_refresh();
                }
                KeyCode::Char('o') | KeyCode::Char('O') if !svcs.is_empty() => {
                    let svc = svcs[app.item_idx.min(svcs.len() - 1)];
                    app.feedback = open_service_url(svc);
                }
                KeyCode::Char('l') | KeyCode::Char('L') => {
                    app.show_logs = !app.show_logs;
                    app.log_scroll = 0;
                }
                KeyCode::PageUp if app.show_logs => {
                    app.log_scroll = app.log_scroll.saturating_add(6);
                }
                KeyCode::PageDown if app.show_logs => {
                    app.log_scroll = app.log_scroll.saturating_sub(6);
                }
                _ => {}
            }
        }
        View::Sub(SubTopicId::Hardware) => {
            const HW_ITEMS: usize = 6; // 0: ROG Profile, 1: Battery Limit, 2: CPU Freq, 3: Boost, 4: Gov, 5: Reset
            match code {
                KeyCode::Esc | KeyCode::Backspace => {
                    app.go_view(View::Domain(DomainId::System), false);
                    app.item_idx = 0;
                    app.feedback = ActionFeedback::info("Domain: SISTEMA.");
                }
                KeyCode::Char('m') | KeyCode::Char('M') => {
                    app.go_view(View::Home, false);
                    app.feedback = ActionFeedback::info("Main Menu.");
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    app.item_idx = (app.item_idx + HW_ITEMS - 1) % HW_ITEMS;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    app.item_idx = (app.item_idx + 1) % HW_ITEMS;
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    let mut runner = |cmd: &[&str], pause: bool, banner: &str| {
                        run_suspended_command(terminal, cmd, pause, banner)
                    };
                    app.feedback = match app.item_idx {
                        0 => cycle_asus_profile(app.hardware.asus_profile.as_deref()),
                        1 => cycle_charge_limit(app.hardware.charge_limit_pct),
                        2 => reset_cpu_defaults(app.hardware.cpu_hw_max_mhz, &mut runner),
                        3 => set_cpu_boost(!app.hardware.cpu_boost.unwrap_or(true), &mut runner),
                        4 => {
                            let next = if app.hardware.cpu_governor.as_deref() == Some("performance") {
                                "powersave"
                            } else {
                                "performance"
                            };
                            set_cpu_governor(next, &mut runner)
                        }
                        5 => reset_cpu_defaults(app.hardware.cpu_hw_max_mhz, &mut runner),
                        _ => ActionFeedback::info("No action."),
                    };
                    worker.request_refresh();
                }
                KeyCode::Right | KeyCode::Char('l') => {
                    let mut runner = |cmd: &[&str], pause: bool, banner: &str| {
                        run_suspended_command(terminal, cmd, pause, banner)
                    };
                    app.feedback = match app.item_idx {
                        0 => cycle_asus_profile(app.hardware.asus_profile.as_deref()),
                        1 => cycle_charge_limit(app.hardware.charge_limit_pct),
                        2 => {
                            let min = app.hardware.cpu_hw_min_mhz.unwrap_or(800);
                            let max = app.hardware.cpu_hw_max_mhz.unwrap_or(5400);
                            let cur = app.hardware.cpu_cur_max_mhz.unwrap_or(max);
                            set_cpu_max_freq_mhz(cur.saturating_add(200), min, max, &mut runner)
                        }
                        3 => set_cpu_boost(true, &mut runner),
                        4 => set_cpu_governor("performance", &mut runner),
                        _ => ActionFeedback::info("Press Enter to reset CPU defaults."),
                    };
                    worker.request_refresh();
                }
                KeyCode::Left | KeyCode::Char('h') => {
                    let mut runner = |cmd: &[&str], pause: bool, banner: &str| {
                        run_suspended_command(terminal, cmd, pause, banner)
                    };
                    app.feedback = match app.item_idx {
                        0 => {
                            let cur = app.hardware.asus_profile.as_deref().unwrap_or("Balanced");
                            let prev = match cur {
                                "Quiet" => "Performance",
                                "Performance" => "Balanced",
                                _ => "Quiet",
                            };
                            set_asus_profile(prev)
                        }
                        1 => {
                            let prev = match app.hardware.charge_limit_pct {
                                Some(60) => 100,
                                Some(100) => 80,
                                _ => 60,
                            };
                            set_charge_limit(prev)
                        }
                        2 => {
                            let min = app.hardware.cpu_hw_min_mhz.unwrap_or(800);
                            let max = app.hardware.cpu_hw_max_mhz.unwrap_or(5400);
                            let cur = app.hardware.cpu_cur_max_mhz.unwrap_or(max);
                            set_cpu_max_freq_mhz(cur.saturating_sub(200), min, max, &mut runner)
                        }
                        3 => set_cpu_boost(false, &mut runner),
                        4 => set_cpu_governor("powersave", &mut runner),
                        _ => ActionFeedback::info("Press Enter to reset CPU defaults."),
                    };
                    worker.request_refresh();
                }
                _ => {}
            }
        }
        View::Sub(SubTopicId::RogKeyboard) => {
            let fast = modifiers.contains(KeyModifiers::SHIFT);
            let total = match app.rog.tab {
                RogTab::Aura => 10,
                RogTab::Power => app.rog.sliders.len() + 3,
                RogTab::Fans => 8,
            };
            match code {
                KeyCode::Esc | KeyCode::Backspace => {
                    app.go_view(View::Domain(DomainId::System), false);
                    app.item_idx = 1;
                    app.feedback = ActionFeedback::info("Domain: SISTEMA.");
                }
                KeyCode::Char('m') | KeyCode::Char('M') => {
                    app.go_view(View::Home, false);
                    app.feedback = ActionFeedback::info("Main Menu.");
                }
                KeyCode::Tab => {
                    app.rog.tab = app.rog.tab.next();
                    app.item_idx = 0;
                    app.rog.refresh_sysfs();
                }
                KeyCode::BackTab => {
                    app.rog.tab = app.rog.tab.prev();
                    app.item_idx = 0;
                    app.rog.refresh_sysfs();
                }
                KeyCode::F(1) => {
                    app.rog.tab = RogTab::Aura;
                    app.item_idx = 0;
                }
                KeyCode::F(2) => {
                    app.rog.tab = RogTab::Power;
                    app.item_idx = 0;
                    app.rog.refresh_sysfs();
                }
                KeyCode::F(3) => {
                    app.rog.tab = RogTab::Fans;
                    app.item_idx = 0;
                    app.rog.reload_fan_curve();
                }
                KeyCode::Char('1') => {
                    app.feedback = set_asus_profile("Quiet");
                    worker.request_refresh();
                }
                KeyCode::Char('2') => {
                    app.feedback = set_asus_profile("Balanced");
                    worker.request_refresh();
                }
                KeyCode::Char('3') => {
                    app.feedback = set_asus_profile("Performance");
                    worker.request_refresh();
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    app.item_idx = (app.item_idx + total - 1) % total;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    app.item_idx = (app.item_idx + 1) % total;
                }
                KeyCode::Left | KeyCode::Char('h') | KeyCode::Right | KeyCode::Char('l') => {
                    let dir: i32 = if matches!(code, KeyCode::Right | KeyCode::Char('l')) { 1 } else { -1 };
                    match app.rog.tab {
                        RogTab::Aura => {
                            let rgb_step: i32 = if fast { 16 } else { 5 };
                            match app.item_idx {
                                0 => {
                                    let next = (app.rog.kbd_brightness as i32 + dir).clamp(0, 3) as u8;
                                    app.rog.kbd_brightness = next;
                                    app.feedback = match send_daemon_cmd(&format!("aura brightness {next}")) {
                                        Ok(m) => ActionFeedback::ok(m),
                                        Err(e) => ActionFeedback::err(e),
                                    };
                                }
                                1 => {
                                    let cur: i32 = match app.rog.aura_target {
                                        AuraTarget::Global => 0,
                                        AuraTarget::Led(i) => (i as i32) + 1,
                                    };
                                    let next = (cur + dir).rem_euclid(9);
                                    app.rog.aura_target = if next == 0 {
                                        AuraTarget::Global
                                    } else {
                                        AuraTarget::Led((next - 1) as usize)
                                    };
                                }
                                2..=4 => {
                                    let ch = app.item_idx - 2;
                                    let rgb = app.rog.current_rgb_mut();
                                    rgb[ch] = (rgb[ch] as i32 + dir * rgb_step).clamp(0, 255) as u8;
                                    app.rog.schedule_live_rgb();
                                }
                                5 => {
                                    let n = ROG_AURA_MODES.len() as i32;
                                    app.rog.mode_idx = (app.rog.mode_idx as i32 + dir).rem_euclid(n) as usize;
                                    app.rog.aura_target = AuraTarget::Global;
                                    app.rog.schedule_live_rgb();
                                }
                                6 => {
                                    let n = ROG_AURA_SPEEDS.len() as i32;
                                    app.rog.speed_idx = (app.rog.speed_idx as i32 + dir).rem_euclid(n) as usize;
                                    app.rog.aura_target = AuraTarget::Global;
                                    app.rog.schedule_live_rgb();
                                }
                                7 => {
                                    let n = ROG_AURA_ZONES.len() as i32;
                                    app.rog.zone_idx = (app.rog.zone_idx as i32 + dir).rem_euclid(n) as usize;
                                    app.rog.aura_target = AuraTarget::Global;
                                    app.rog.schedule_live_rgb();
                                }
                                8 => {
                                    let n = ROG_QUICK_COLORS.len() as i32;
                                    app.rog.quick_color_idx = (app.rog.quick_color_idx as i32 + dir).rem_euclid(n) as usize;
                                    *app.rog.current_rgb_mut() = ROG_QUICK_COLORS[app.rog.quick_color_idx].1;
                                    app.rog.schedule_live_rgb();
                                }
                                9 => {
                                    app.rog.preset_slot_idx = (app.rog.preset_slot_idx as i32 + dir).rem_euclid(3) as usize;
                                }
                                _ => {}
                            }
                        }
                        RogTab::Power => {
                            let n_sl = app.rog.sliders.len();
                            if app.item_idx < n_sl {
                                let sl = &mut app.rog.sliders[app.item_idx];
                                let delta = dir * sl.step * if fast { 2 } else { 1 };
                                sl.value = (sl.value + delta).clamp(sl.min, sl.max);
                                let cmd = format!("power set {} {}", sl.attr, sl.value);
                                app.feedback = match send_daemon_cmd(&cmd) {
                                    Ok(m) => ActionFeedback::ok(m),
                                    Err(e) => ActionFeedback::err(e),
                                };
                            } else if app.item_idx == n_sl {
                                app.rog.panel_overdrive = !app.rog.panel_overdrive;
                                let v = if app.rog.panel_overdrive { 1 } else { 0 };
                                app.feedback = match send_daemon_cmd(&format!("power set panel_overdrive {v}")) {
                                    Ok(m) => ActionFeedback::ok(m),
                                    Err(e) => ActionFeedback::err(e),
                                };
                            } else if app.item_idx == n_sl + 1 {
                                app.rog.boot_sound = !app.rog.boot_sound;
                                let v = if app.rog.boot_sound { 1 } else { 0 };
                                app.feedback = match send_daemon_cmd(&format!("power set boot_sound {v}")) {
                                    Ok(m) => ActionFeedback::ok(m),
                                    Err(e) => ActionFeedback::err(e),
                                };
                            } else if app.item_idx == n_sl + 2 {
                                app.rog.gpu_mux_hybrid = !app.rog.gpu_mux_hybrid;
                                let mode = if app.rog.gpu_mux_hybrid { "hybrid" } else { "dedicated" };
                                app.feedback = match send_daemon_cmd(&format!("mux set {mode}")) {
                                    Ok(m) => ActionFeedback::ok(m),
                                    Err(e) => ActionFeedback::err(e),
                                };
                                app.rog.refresh_sysfs();
                            }
                        }
                        RogTab::Fans => {
                            let idx = app.item_idx.min(7);
                            let step: i32 = if fast { 10 } else { 5 };
                            let pct = (app.rog.fan_points[idx].1 as i32 + dir * step).clamp(0, 100) as u8;
                            app.rog.fan_points[idx].1 = pct;
                        }
                    }
                }
                KeyCode::Char('s') | KeyCode::Char('S') if app.rog.tab == RogTab::Aura => {
                    let slot = app.rog.preset_slot_idx;
                    app.feedback = match app.rog.save_preset(slot) {
                        Ok(m) => ActionFeedback::ok(m),
                        Err(e) => ActionFeedback::err(e),
                    };
                }
                KeyCode::Char('w') | KeyCode::Char('W') if app.rog.tab == RogTab::Aura => {
                    app.rog.last_rgb_kind = "leds8".into();
                    let cmd = app.rog.leds_cmd();
                    app.feedback = match send_daemon_cmd(&cmd) {
                        Ok(m) => ActionFeedback::ok(m),
                        Err(e) => ActionFeedback::err(e),
                    };
                }
                KeyCode::Char('f') | KeyCode::Char('F') if app.rog.tab == RogTab::Fans => {
                    app.rog.fan_channel_idx = (app.rog.fan_channel_idx + 1) % ROG_FAN_CHANNELS.len();
                    app.rog.reload_fan_curve();
                }
                KeyCode::Char('a') | KeyCode::Char('A') if app.rog.tab == RogTab::Fans => {
                    app.feedback = match send_daemon_cmd("fan auto") {
                        Ok(m) => ActionFeedback::ok(m),
                        Err(e) => ActionFeedback::err(e),
                    };
                    app.rog.reload_fan_curve();
                    worker.request_refresh();
                }
                KeyCode::Enter | KeyCode::Char(' ') => match app.rog.tab {
                    RogTab::Aura => {
                        if app.item_idx == 9 {
                            let slot = app.rog.preset_slot_idx;
                            app.feedback = match app.rog.load_preset(slot) {
                                Ok(m) => ActionFeedback::ok(m),
                                Err(e) => ActionFeedback::err(e),
                            };
                        } else {
                            let cmd = match app.rog.aura_target {
                                AuraTarget::Global => app.rog.aura_cmd(),
                                AuraTarget::Led(_) => app.rog.leds_cmd(),
                            };
                            app.feedback = match send_daemon_cmd(&cmd) {
                                Ok(m) => ActionFeedback::ok(m),
                                Err(e) => ActionFeedback::err(e),
                            };
                        }
                    }
                    RogTab::Power => {
                        let n_sl = app.rog.sliders.len();
                        if app.item_idx < n_sl {
                            let sl = &app.rog.sliders[app.item_idx];
                            app.feedback = match send_daemon_cmd(&format!("power set {} {}", sl.attr, sl.value)) {
                                Ok(m) => ActionFeedback::ok(m),
                                Err(e) => ActionFeedback::err(e),
                            };
                        } else if app.item_idx == n_sl {
                            app.rog.panel_overdrive = !app.rog.panel_overdrive;
                            let v = if app.rog.panel_overdrive { 1 } else { 0 };
                            app.feedback = match send_daemon_cmd(&format!("power set panel_overdrive {v}")) {
                                Ok(m) => ActionFeedback::ok(m),
                                Err(e) => ActionFeedback::err(e),
                            };
                        } else if app.item_idx == n_sl + 1 {
                            app.rog.boot_sound = !app.rog.boot_sound;
                            let v = if app.rog.boot_sound { 1 } else { 0 };
                            app.feedback = match send_daemon_cmd(&format!("power set boot_sound {v}")) {
                                Ok(m) => ActionFeedback::ok(m),
                                Err(e) => ActionFeedback::err(e),
                            };
                        } else if app.item_idx == n_sl + 2 {
                            app.rog.gpu_mux_hybrid = !app.rog.gpu_mux_hybrid;
                            let mode = if app.rog.gpu_mux_hybrid { "hybrid" } else { "dedicated" };
                            app.feedback = match send_daemon_cmd(&format!("mux set {mode}")) {
                                Ok(m) => ActionFeedback::ok(m),
                                Err(e) => ActionFeedback::err(e),
                            };
                            app.rog.refresh_sysfs();
                        }
                    }
                    RogTab::Fans => {
                        let cmd = app.rog.fan_curve_cmd();
                        app.feedback = match send_daemon_cmd(&cmd) {
                            Ok(m) => ActionFeedback::ok(m),
                            Err(e) => ActionFeedback::err(e),
                        };
                        worker.request_refresh();
                    }
                },
                _ => {}
            }
        }
        View::Sub(SubTopicId::DesktopAudio) => {
            const AUDIO_ITEMS: usize = 2; // 0: Volume, 1: Sink
            match code {
                KeyCode::Esc | KeyCode::Backspace => {
                    app.go_view(View::Domain(DomainId::Desktop), false);
                    app.item_idx = 0;
                    app.feedback = ActionFeedback::info("Domain: ESCRITORIO.");
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    app.item_idx = (app.item_idx + AUDIO_ITEMS - 1) % AUDIO_ITEMS;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    app.item_idx = (app.item_idx + 1) % AUDIO_ITEMS;
                }
                KeyCode::Char('m') | KeyCode::Char('M') => {
                    app.feedback = toggle_mute();
                    worker.request_refresh();
                }
                KeyCode::Left | KeyCode::Char('h') => match app.item_idx {
                    0 => {
                        app.feedback = adjust_volume(-5);
                        worker.request_refresh();
                    }
                    1 => {
                        app.feedback = cycle_audio_sink(&app.desktop.sinks, -1);
                        worker.request_refresh();
                    }
                    _ => {}
                },
                KeyCode::Right | KeyCode::Char('l') => match app.item_idx {
                    0 => {
                        app.feedback = adjust_volume(5);
                        worker.request_refresh();
                    }
                    1 => {
                        app.feedback = cycle_audio_sink(&app.desktop.sinks, 1);
                        worker.request_refresh();
                    }
                    _ => {}
                },
                KeyCode::Enter | KeyCode::Char(' ') => {
                    app.feedback = match app.item_idx {
                        0 => toggle_mute(),
                        1 => cycle_audio_sink(&app.desktop.sinks, 1),
                        _ => ActionFeedback::info("No action."),
                    };
                    worker.request_refresh();
                }
                _ => {}
            }
        }
        View::Sub(SubTopicId::DesktopMedia) => {
            const MEDIA_ITEMS: usize = 7; // 0: Prev, 1: Play/Pause, 2: Stop, 3: Next, 4: Seek, 5: Switch Player, 6: Pear Desktop
            let cycle_player = |app: &mut AppState, worker: &WorkerHandle| {
                if app.media.available_players.is_empty() {
                    app.preferred_media_bus = None;
                    worker.set_preferred_media_bus(None);
                    app.feedback = ActionFeedback::info("Auto mode (Pear Desktop API / active MPRIS).");
                    return;
                }
                let next_bus = match &app.preferred_media_bus {
                    None => Some(app.media.available_players[0].clone()),
                    Some(cur) => {
                        let pos = app.media.available_players.iter().position(|b| b == cur);
                        match pos {
                            Some(i) if i + 1 < app.media.available_players.len() => {
                                Some(app.media.available_players[i + 1].clone())
                            }
                            _ => None, // wrap back to Auto (Pear API priority)
                        }
                    }
                };
                let label = next_bus
                    .as_deref()
                    .unwrap_or("Auto (Pear API / Priority)")
                    .to_string();
                app.preferred_media_bus = next_bus.clone();
                worker.set_preferred_media_bus(next_bus);
                app.feedback = ActionFeedback::ok(format!("Media player source: {label}"));
            };
            match code {
                KeyCode::Esc | KeyCode::Backspace => {
                    app.go_view(View::Domain(DomainId::Desktop), false);
                    app.item_idx = 1;
                    app.feedback = ActionFeedback::info("Domain: ESCRITORIO.");
                }
                KeyCode::Char('m') | KeyCode::Char('M') => {
                    app.go_view(View::Home, false);
                    app.feedback = ActionFeedback::info("Main Menu.");
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    app.item_idx = (app.item_idx + MEDIA_ITEMS - 1) % MEDIA_ITEMS;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    app.item_idx = (app.item_idx + 1) % MEDIA_ITEMS;
                }
                KeyCode::Char('p') | KeyCode::Char('P') => {
                    app.feedback = run_media_action(&app.media, MediaAction::PlayPause);
                    worker.request_refresh();
                }
                KeyCode::Char('s') | KeyCode::Char('S') => {
                    app.feedback = run_media_action(&app.media, MediaAction::Stop);
                    worker.request_refresh();
                }
                KeyCode::Char('[') => {
                    app.feedback = run_media_action(&app.media, MediaAction::Previous);
                    worker.request_refresh();
                }
                KeyCode::Char(']') => {
                    app.feedback = run_media_action(&app.media, MediaAction::Next);
                    worker.request_refresh();
                }
                KeyCode::Char('o') | KeyCode::Char('O') => {
                    app.feedback = launch_pear_desktop();
                    worker.request_refresh();
                }
                KeyCode::Tab => {
                    cycle_player(app, worker);
                }
                KeyCode::Left | KeyCode::Char('h') => {
                    if app.item_idx == 5 {
                        cycle_player(app, worker);
                    } else {
                        app.feedback = run_media_action(&app.media, MediaAction::SeekDeltaSec(-10));
                        worker.request_refresh();
                    }
                }
                KeyCode::Right | KeyCode::Char('l') => {
                    if app.item_idx == 5 {
                        cycle_player(app, worker);
                    } else {
                        app.feedback = run_media_action(&app.media, MediaAction::SeekDeltaSec(10));
                        worker.request_refresh();
                    }
                }
                KeyCode::Enter | KeyCode::Char(' ') => match app.item_idx {
                    0 => {
                        app.feedback = run_media_action(&app.media, MediaAction::Previous);
                        worker.request_refresh();
                    }
                    1 => {
                        app.feedback = run_media_action(&app.media, MediaAction::PlayPause);
                        worker.request_refresh();
                    }
                    2 => {
                        app.feedback = run_media_action(&app.media, MediaAction::Stop);
                        worker.request_refresh();
                    }
                    3 => {
                        app.feedback = run_media_action(&app.media, MediaAction::Next);
                        worker.request_refresh();
                    }
                    4 => {
                        app.feedback = run_media_action(&app.media, MediaAction::SeekDeltaSec(10));
                        worker.request_refresh();
                    }
                    5 => cycle_player(app, worker),
                    6 => {
                        app.feedback = launch_pear_desktop();
                        worker.request_refresh();
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        View::Sub(SubTopicId::DesktopDisplay) => {
            let total = 1 + app.desktop.displays.len(); // 0: Brightness, 1..: Displays Hz
            match code {
                KeyCode::Esc | KeyCode::Backspace => {
                    app.go_view(View::Domain(DomainId::Desktop), false);
                    app.item_idx = 2;
                    app.feedback = ActionFeedback::info("Domain: ESCRITORIO.");
                }
                KeyCode::Char('m') | KeyCode::Char('M') => {
                    app.go_view(View::Home, false);
                    app.feedback = ActionFeedback::info("Main Menu.");
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    app.item_idx = (app.item_idx + total - 1) % total;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    app.item_idx = (app.item_idx + 1) % total;
                }
                KeyCode::Left | KeyCode::Char('h') => match app.item_idx {
                    0 => {
                        app.feedback = adjust_brightness(app.desktop.brightness_pct, -5);
                        worker.request_refresh();
                    }
                    idx if idx >= 1 => {
                        if let Some(disp) = app.desktop.displays.get(idx - 1) {
                            app.feedback = cycle_display_refresh(disp, -1);
                            worker.request_refresh();
                        }
                    }
                    _ => {}
                },
                KeyCode::Right | KeyCode::Char('l') => match app.item_idx {
                    0 => {
                        app.feedback = adjust_brightness(app.desktop.brightness_pct, 5);
                        worker.request_refresh();
                    }
                    idx if idx >= 1 => {
                        if let Some(disp) = app.desktop.displays.get(idx - 1) {
                            app.feedback = cycle_display_refresh(disp, 1);
                            worker.request_refresh();
                        }
                    }
                    _ => {}
                },
                KeyCode::Enter | KeyCode::Char(' ') => {
                    app.feedback = match app.item_idx {
                        0 => adjust_brightness(app.desktop.brightness_pct, 10),
                        idx if idx >= 1 => app
                            .desktop
                            .displays
                            .get(idx - 1)
                            .map(|d| cycle_display_refresh(d, 1))
                            .unwrap_or_else(|| ActionFeedback::info("No display.")),
                        _ => ActionFeedback::info("No action."),
                    };
                    worker.request_refresh();
                }
                _ => {}
            }
        }
        View::Sub(SubTopicId::DesktopNet) => {
            let total = 3 + app.desktop.bt_devices.len(); // 0: WiFi, 1: BT, 2: Tailscale, 3..: BT devices
            match code {
                KeyCode::Esc | KeyCode::Left | KeyCode::Backspace => {
                    app.go_view(View::Domain(DomainId::Desktop), false);
                    app.item_idx = 3;
                    app.feedback = ActionFeedback::info("Domain: ESCRITORIO.");
                }
                KeyCode::Char('m') | KeyCode::Char('M') => {
                    app.go_view(View::Home, false);
                    app.feedback = ActionFeedback::info("Main Menu.");
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    app.item_idx = (app.item_idx + total - 1) % total;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    app.item_idx = (app.item_idx + 1) % total;
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    let mut runner = |cmd: &[&str], pause: bool, banner: &str| {
                        run_suspended_command(terminal, cmd, pause, banner)
                    };
                    app.feedback = match app.item_idx {
                        0 => toggle_wifi(app.desktop.wifi_enabled),
                        1 => toggle_bluetooth(app.desktop.bt_powered),
                        2 => toggle_tailscale(app.desktop.tailscale_online, &mut runner),
                        idx if idx >= 3 => app
                            .desktop
                            .bt_devices
                            .get(idx - 3)
                            .map(toggle_bt_device)
                            .unwrap_or_else(|| ActionFeedback::info("No Bluetooth device.")),
                        _ => ActionFeedback::info("No action."),
                    };
                    worker.request_refresh();
                }
                _ => {}
            }
        }
        View::Sub(SubTopicId::PortsNet) => match code {
            KeyCode::Esc | KeyCode::Left | KeyCode::Backspace => {
                app.go_view(View::Domain(DomainId::System), false);
                app.item_idx = 4;
                app.feedback = ActionFeedback::info("Domain: SISTEMA.");
            }
            KeyCode::Char('m') | KeyCode::Char('M') => {
                app.go_view(View::Home, false);
                app.feedback = ActionFeedback::info("Main Menu.");
            }
            _ => {}
        },
        View::Sub(SubTopicId::SystemdExplorer) => {
            let total = app.systemd_units.len();
            match code {
                KeyCode::Esc | KeyCode::Left | KeyCode::Backspace => {
                    app.go_view(View::Domain(DomainId::Services), false);
                    app.item_idx = 3;
                    app.show_logs = false;
                    app.feedback = ActionFeedback::info("Domain: SERVICIOS & IA.");
                }
                KeyCode::Char('m') | KeyCode::Char('M') => {
                    app.go_view(View::Home, false);
                    app.show_logs = false;
                    app.feedback = ActionFeedback::info("Main Menu.");
                }
                KeyCode::Up | KeyCode::Char('k') if total > 0 => {
                    app.item_idx = (app.item_idx + total - 1) % total;
                    if app.show_logs {
                        app.unit_logs = fetch_unit_logs(&app.systemd_units[app.item_idx], 40);
                        app.log_scroll = 0;
                    }
                }
                KeyCode::Down | KeyCode::Char('j') if total > 0 => {
                    app.item_idx = (app.item_idx + 1) % total;
                    if app.show_logs {
                        app.unit_logs = fetch_unit_logs(&app.systemd_units[app.item_idx], 40);
                        app.log_scroll = 0;
                    }
                }
                KeyCode::Enter | KeyCode::Char(' ') if total > 0 => {
                    let u = app.systemd_units[app.item_idx.min(total - 1)].clone();
                    app.pending_confirm = Some(ConfirmAction::RestartUnit(u));
                }
                KeyCode::Char('l') | KeyCode::Char('L') if total > 0 => {
                    app.show_logs = !app.show_logs;
                    app.log_scroll = 0;
                    if app.show_logs {
                        let u = &app.systemd_units[app.item_idx.min(total - 1)];
                        app.unit_logs = fetch_unit_logs(u, 40);
                    }
                }
                KeyCode::PageUp if app.show_logs => {
                    app.log_scroll = app.log_scroll.saturating_add(5);
                }
                KeyCode::PageDown if app.show_logs => {
                    app.log_scroll = app.log_scroll.saturating_sub(5);
                }
                _ => {}
            }
        }
        View::Sub(SubTopicId::Radar) => {
            let procs = app.radar_processes();
            match code {
                KeyCode::Esc | KeyCode::Left | KeyCode::Backspace => {
                    app.go_view(View::Domain(DomainId::System), false);
                    app.item_idx = 3;
                    app.feedback = ActionFeedback::info("Domain: SISTEMA.");
                }
                KeyCode::Char('m') | KeyCode::Char('M') => {
                    app.go_view(View::Home, false);
                    app.feedback = ActionFeedback::info("Main Menu.");
                }
                KeyCode::Up | KeyCode::Char('k') if !procs.is_empty() => {
                    app.item_idx = (app.item_idx + procs.len() - 1) % procs.len();
                }
                KeyCode::Down | KeyCode::Char('j') if !procs.is_empty() => {
                    app.item_idx = (app.item_idx + 1) % procs.len();
                }
                KeyCode::Char('x') | KeyCode::Char('X') | KeyCode::Enter if !procs.is_empty() => {
                    let p = &procs[app.item_idx.min(procs.len() - 1)];
                    app.pending_confirm = Some(ConfirmAction::KillProcess {
                        pid: p.pid,
                        name: p.name.clone(),
                    });
                }
                _ => {}
            }
        }
        View::Sub(SubTopicId::Scenes) => {
            let total = app.scenes.len();
            match code {
                KeyCode::Esc | KeyCode::Left | KeyCode::Backspace => {
                    app.go_view(View::Domain(DomainId::Actions), false);
                    app.item_idx = 0;
                    app.feedback = ActionFeedback::info("Domain: ACCIONES.");
                }
                KeyCode::Char('m') | KeyCode::Char('M') => {
                    app.go_view(View::Home, false);
                    app.feedback = ActionFeedback::info("Main Menu.");
                }
                KeyCode::Up | KeyCode::Char('k') if total > 0 => {
                    app.item_idx = (app.item_idx + total - 1) % total;
                }
                KeyCode::Down | KeyCode::Char('j') if total > 0 => {
                    app.item_idx = (app.item_idx + 1) % total;
                }
                KeyCode::Enter | KeyCode::Char(' ') if total > 0 => {
                    let scene = app.scenes[app.item_idx.min(total - 1)].clone();
                    if scene.confirm {
                        app.pending_confirm = Some(ConfirmAction::Scene(scene));
                    } else {
                        let mut runner = |cmd: &[&str], pause: bool, banner: &str| {
                            run_suspended_command(terminal, cmd, pause, banner)
                        };
                        app.feedback = run_scene(&scene, &app.services, &mut runner);
                        worker.request_refresh();
                    }
                }
                _ => {}
            }
        }
        View::Sub(SubTopicId::Tools) => {
            let total = TOOLS.len() + app.extra_tools.len();
            match code {
                KeyCode::Esc | KeyCode::Left | KeyCode::Backspace => {
                    app.go_view(View::Domain(DomainId::Actions), false);
                    app.item_idx = 1;
                    app.feedback = ActionFeedback::info("Domain: ACCIONES.");
                }
                KeyCode::Char('m') | KeyCode::Char('M') => {
                    app.go_view(View::Home, false);
                    app.feedback = ActionFeedback::info("Main Menu.");
                }
                KeyCode::Up | KeyCode::Char('k') if total > 0 => {
                    app.item_idx = (app.item_idx + total - 1) % total;
                }
                KeyCode::Down | KeyCode::Char('j') if total > 0 => {
                    app.item_idx = (app.item_idx + 1) % total;
                }
                KeyCode::Enter | KeyCode::Char(' ') if total > 0 => {
                    let idx = app.item_idx.min(total - 1);
                    if idx < TOOLS.len() {
                        let tool = &TOOLS[idx];
                        if tool.confirm {
                            app.pending_confirm = Some(ConfirmAction::BuiltInTool(tool));
                        } else {
                            let mut runner = |cmd: &[&str], pause: bool, banner: &str| {
                                run_suspended_command(terminal, cmd, pause, banner)
                            };
                            app.feedback = run_tool_action(tool, &mut runner);
                            worker.request_refresh();
                        }
                    } else {
                        let tool = app.extra_tools[idx - TOOLS.len()].clone();
                        if tool.confirm {
                            app.pending_confirm = Some(ConfirmAction::CustomTool(tool));
                        } else {
                            app.feedback = run_custom_tool(terminal, &tool);
                            worker.request_refresh();
                        }
                    }
                }
                _ => {}
            }
        }
        View::Sub(SubTopicId::NixOs) => match code {
            KeyCode::Esc | KeyCode::Left | KeyCode::Backspace => {
                app.go_view(View::Domain(DomainId::System), false);
                app.item_idx = 2;
                app.feedback = ActionFeedback::info("Domain: SISTEMA.");
            }
            KeyCode::Char('m') | KeyCode::Char('M') => {
                app.go_view(View::Home, false);
                app.feedback = ActionFeedback::info("Main Menu.");
            }
            KeyCode::Up | KeyCode::Char('k') => {
                app.item_idx = (app.item_idx + NIX_ACTIONS.len() - 1) % NIX_ACTIONS.len();
            }
            KeyCode::Down | KeyCode::Char('j') => {
                app.item_idx = (app.item_idx + 1) % NIX_ACTIONS.len();
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                let act = &NIX_ACTIONS[app.item_idx.min(NIX_ACTIONS.len() - 1)];
                if act.id == "open-shell" {
                    app.shell_cwd = PathBuf::from(NIXOS_DIR);
                    app.go_view(View::Sub(SubTopicId::Terminal), true);
                    app.feedback = ActionFeedback::info("Terminal opened in ~/nixos-config.");
                } else if act.confirm {
                    app.pending_confirm = Some(ConfirmAction::NixAction(act));
                } else {
                    let mut runner = |cmd: &[&str], pause: bool, banner: &str| {
                        run_suspended_command(terminal, cmd, pause, banner)
                    };
                    app.feedback = run_nix_action(act, app.nixos.has_nh, &mut runner);
                    worker.request_refresh();
                }
            }
            _ => {}
        },
        View::Sub(SubTopicId::DisksUsb) => {
            let total = app.block_devices.len();
            match code {
                KeyCode::Esc | KeyCode::Left | KeyCode::Backspace => {
                    app.go_view(View::Domain(DomainId::System), false);
                    app.item_idx = 5;
                    app.feedback = ActionFeedback::info("Domain: SISTEMA.");
                }
                KeyCode::Char('m') | KeyCode::Char('M') => {
                    app.go_view(View::Home, false);
                    app.feedback = ActionFeedback::info("Main Menu.");
                }
                KeyCode::Up | KeyCode::Char('k') if total > 0 => {
                    app.item_idx = (app.item_idx + total - 1) % total;
                }
                KeyCode::Down | KeyCode::Char('j') if total > 0 => {
                    app.item_idx = (app.item_idx + 1) % total;
                }
                KeyCode::Enter | KeyCode::Char(' ') if total > 0 => {
                    let dev = &app.block_devices[app.item_idx.min(total - 1)];
                    app.feedback = toggle_mount_device(dev);
                    worker.request_refresh();
                }
                _ => {}
            }
        }
        View::Sub(SubTopicId::Power) => {
            let total = POWER_ACTIONS.len();
            match code {
                KeyCode::Esc | KeyCode::Left | KeyCode::Backspace => {
                    app.go_view(View::Domain(DomainId::Actions), false);
                    app.item_idx = 3;
                    app.feedback = ActionFeedback::info("Domain: ACCIONES.");
                }
                KeyCode::Char('m') | KeyCode::Char('M') => {
                    app.go_view(View::Home, false);
                    app.feedback = ActionFeedback::info("Main Menu.");
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    app.item_idx = (app.item_idx + total - 1) % total;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    app.item_idx = (app.item_idx + 1) % total;
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    let act = &POWER_ACTIONS[app.item_idx.min(total - 1)];
                    if act.confirm {
                        app.pending_confirm = Some(ConfirmAction::PowerAction(act));
                    } else {
                        app.feedback = run_power_action(act);
                    }
                }
                _ => {}
            }
        }
        View::Sub(SubTopicId::Terminal | SubTopicId::Notes) => {}
    }
    false
}

fn handle_notes_key(app: &mut AppState, code: KeyCode, modifiers: KeyModifiers) -> bool {
    if app.notes_lines.is_empty() {
        app.notes_lines.push(String::new());
    }
    let idx = app.notes_cursor.min(app.notes_lines.len() - 1);
    app.notes_cursor = idx;

    if modifiers.contains(KeyModifiers::CONTROL) && matches!(code, KeyCode::Char('s') | KeyCode::Char('S')) {
        app.feedback = match save_notes(&app.notes_lines) {
            Ok(p) => ActionFeedback::ok(format!("Notes saved to {}.", p.display())),
            Err(e) => ActionFeedback::err(format!("Failed to save notes: {e}")),
        };
        return false;
    }

    match code {
        KeyCode::Esc => {
            let _ = save_notes(&app.notes_lines);
            app.go_view(View::Domain(DomainId::Actions), false);
            app.item_idx = 4;
            app.feedback = ActionFeedback::ok("Notes saved automatically.");
        }
        KeyCode::Up => {
            app.notes_cursor = idx.saturating_sub(1);
        }
        KeyCode::Down => {
            if idx + 1 < app.notes_lines.len() {
                app.notes_cursor = idx + 1;
            }
        }
        KeyCode::Enter => {
            app.notes_lines.insert(idx + 1, String::new());
            app.notes_cursor = idx + 1;
        }
        KeyCode::Backspace => {
            if app.notes_lines[idx].is_empty() && app.notes_lines.len() > 1 {
                app.notes_lines.remove(idx);
                app.notes_cursor = idx.saturating_sub(1);
            } else {
                app.notes_lines[idx].pop();
            }
        }
        KeyCode::Char(c) if !modifiers.contains(KeyModifiers::CONTROL) => {
            app.notes_lines[idx].push(c);
        }
        _ => {}
    }
    false
}

fn handle_terminal_key(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut AppState,
    code: KeyCode,
    modifiers: KeyModifiers,
    worker: &WorkerHandle,
) -> bool {
    if modifiers.contains(KeyModifiers::CONTROL) {
        match code {
            KeyCode::Char('c') | KeyCode::Char('C') => {
                if let Some(running) = &app.shell_running {
                    running.cancel();
                    app.shell_lines.push(ShellLine {
                        text: "^C (sent SIGTERM)".to_string(),
                        kind: ShellLineKind::Stderr,
                    });
                } else {
                    app.shell_input.clear();
                }
                return false;
            }
            KeyCode::Char('l') | KeyCode::Char('L') => {
                app.shell_lines.clear();
                app.shell_scroll = 0;
                return false;
            }
            KeyCode::Char('d') | KeyCode::Char('D') => {
                app.view = View::Home;
                app.feedback = ActionFeedback::info("Main Menu.");
                return false;
            }
            _ => {}
        }
    }

    match code {
        KeyCode::Esc => {
            app.view = View::Home;
            app.feedback = ActionFeedback::info("Main Menu.");
        }
        KeyCode::PageUp => {
            app.shell_scroll = app.shell_scroll.saturating_add(6);
        }
        KeyCode::PageDown => {
            app.shell_scroll = app.shell_scroll.saturating_sub(6);
        }
        KeyCode::Up => {
            if !app.shell_history.is_empty() {
                let next = match app.shell_hist_idx {
                    None => app.shell_history.len() - 1,
                    Some(i) => i.saturating_sub(1),
                };
                app.shell_hist_idx = Some(next);
                app.shell_input = app.shell_history[next].clone();
            }
        }
        KeyCode::Down => {
            if let Some(i) = app.shell_hist_idx {
                if i + 1 < app.shell_history.len() {
                    let next = i + 1;
                    app.shell_hist_idx = Some(next);
                    app.shell_input = app.shell_history[next].clone();
                } else {
                    app.shell_hist_idx = None;
                    app.shell_input.clear();
                }
            }
        }
        KeyCode::Backspace => {
            app.shell_input.pop();
        }
        KeyCode::Enter => {
            let cmd = app.shell_input.trim().to_string();
            app.shell_input.clear();
            app.shell_hist_idx = None;
            app.shell_scroll = 0;
            if cmd.is_empty() {
                return false;
            }
            if app.shell_history.last().map(String::as_str) != Some(cmd.as_str()) {
                app.shell_history.push(cmd.clone());
            }

            let short_cwd = format_short_cwd(&app.shell_cwd, &home_dir());
            app.shell_lines.push(ShellLine {
                text: format!("{short_cwd} $ {cmd}"),
                kind: ShellLineKind::Prompt,
            });

            if cmd == "clear" {
                app.shell_lines.clear();
                return false;
            }
            if cmd == "exit" {
                app.view = View::Home;
                app.feedback = ActionFeedback::info("Main Menu.");
                return false;
            }
            if cmd == "cd" || cmd.starts_with("cd ") {
                let arg = cmd.strip_prefix("cd").unwrap_or("").trim();
                let target = resolve_cd_target(&app.shell_cwd, arg, &home_dir());
                match std::fs::canonicalize(&target) {
                    Ok(canon) if canon.is_dir() => {
                        app.shell_cwd = canon;
                    }
                    _ => {
                        app.shell_lines.push(ShellLine {
                            text: format!("cd: no such directory: {}", target.display()),
                            kind: ShellLineKind::Stderr,
                        });
                    }
                }
                return false;
            }

            // Interactive TTY mode when prefixed with '!' (e.g. !btop, !nvim, !sudo ...)
            if let Some(interactive_cmd) = cmd.strip_prefix('!') {
                let ic = interactive_cmd.trim();
                if ic.is_empty() {
                    return false;
                }
                let prev = std::env::current_dir().ok();
                let _ = std::env::set_current_dir(&app.shell_cwd);
                let rc = run_suspended_command(terminal, &["sh", "-c", ic], false, "");
                if let Some(p) = prev {
                    let _ = std::env::set_current_dir(p);
                }
                app.shell_lines.push(ShellLine {
                    text: format!("[OK] interactive command exited ({rc})"),
                    kind: ShellLineKind::Meta,
                });
                worker.request_refresh();
                return false;
            }

            if app.shell_running.is_some() {
                app.shell_lines.push(ShellLine {
                    text: "A command is still running — press Ctrl+C to cancel it first.".to_string(),
                    kind: ShellLineKind::Stderr,
                });
                return false;
            }

            match RunningCommand::spawn(&cmd, &app.shell_cwd) {
                Ok(running) => {
                    app.shell_running = Some(running);
                }
                Err(e) => {
                    app.shell_lines.push(ShellLine {
                        text: e,
                        kind: ShellLineKind::Stderr,
                    });
                }
            }
        }
        KeyCode::Char(c) if !modifiers.contains(KeyModifiers::CONTROL) => {
            app.shell_input.push(c);
        }
        _ => {}
    }
    false
}

fn render_ui(f: &mut ratatui::Frame<'_>, app: &mut AppState) {
    let area = f.area();
    if area.height < 4 || area.width < 20 {
        return;
    }

    let margin_x = if area.width >= 60 { 1 } else { 0 };
    let root = Rect {
        x: area.x + margin_x,
        y: area.y,
        width: area.width.saturating_sub(margin_x * 2),
        height: area.height,
    };

    match app.intro {
        IntroStage::Splash { started_at } => {
            render_intro_splash(f, root, app, started_at);
        }
        IntroStage::Transition { started_at } => {
            render_intro_transition(f, root, app, started_at);
        }
        IntroStage::Done => {
            let header_h = if app.show_logs && root.height < 30 && root.width >= 46 {
                3
            } else if root.height >= 26 && root.width >= 58 {
                9
            } else if root.height >= 20 && root.width >= 52 {
                7
            } else if root.height >= 14 && root.width >= 46 {
                3
            } else {
                1
            };

            let telemetry_h = if root.height >= 18 && root.width >= 86 {
                5
            } else if root.height >= 16 && root.width >= 54 {
                4
            } else {
                1
            };

            let footer_h = if root.height >= 4 { 2 } else { 1 };

            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(header_h),
                    Constraint::Length(telemetry_h),
                    Constraint::Min(1),
                    Constraint::Length(footer_h),
                ])
                .split(root);

            render_header(f, chunks[0], app);
            render_telemetry(f, chunks[1], app);
            render_body(f, chunks[2], app);
            if let Some(vt) = app.view_trans {
                apply_view_slide_pass(f.buffer_mut(), chunks[2], vt, app.theme());
            }
            render_footer(f, chunks[3], app);

            if let Some(pending) = app.pending_oracle {
                render_press_keys_for_god_modal(f, area, app, pending);
            } else if app.palette_open {
                render_palette_modal(f, area, app);
            } else if app.show_help {
                render_help_modal(f, area, app);
            } else if app.oracle_modal_open {
                render_oracle_modal(f, area, app);
            } else if let Some(action) = &app.pending_confirm {
                render_confirm_modal(f, area, app, action);
            }
        }
    }

    apply_surface_theme_pass(f.buffer_mut(), area, app.theme());
}

fn render_intro_splash(
    f: &mut ratatui::Frame<'_>,
    root: Rect,
    app: &AppState,
    started_at: Instant,
) {
    let theme = app.theme();
    let frame_block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, false))
        .border_style(Style::default().fg(theme.primary));
    let inner = frame_block.inner(root);
    f.render_widget(frame_block, root);

    let use_xl = inner.width >= 48 && inner.height >= 26;
    let frames = if use_xl { &app.star_xl } else { &app.star_hd };
    let star_frame = &frames[app.frame_idx % frames.len()];
    let star_h = star_frame.len() as u16;
    let star_w = (star_frame[0].len() as u16) + 2;

    let total_h = star_h + 6;
    let start_y = inner.y + inner.height.saturating_sub(total_h) / 2;
    let star_x = inner.x + inner.width.saturating_sub(star_w) / 2;

    let star_rect = Rect::new(
        star_x,
        start_y,
        star_w.min(inner.width),
        star_h.min(inner.height),
    );
    f.render_widget(
        Paragraph::new(build_star_lines(star_frame, theme.primary, theme.fg, theme.accent)),
        star_rect,
    );

    let load_ratio = (started_at.elapsed().as_secs_f64() / SPLASH_LOAD_DURATION.as_secs_f64())
        .clamp(0.0, 1.0);
    let loaded = load_ratio >= 1.0;

    let title = "::   C Ú P U L A   C E N T R A L   ::";
    let subtitle = "Global PC Control Panel · AI · ROG Hardware · Desktop · Radar";
    let bar_w = 28usize.min(inner.width.saturating_sub(14) as usize).max(10);
    let status_line = if !loaded {
        let pct = (load_ratio * 100.0).round() as u8;
        Line::from(vec![
            Span::styled("INITIALIZING ", Style::default().fg(theme.muted)),
            Span::styled(make_bar(load_ratio, bar_w), Style::default().fg(theme.primary)),
            Span::styled(format!(" {:>3}%", pct), Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
        ])
    } else {
        let pulse = (app.frame_idx / 4).is_multiple_of(2);
        let prompt_style = if pulse {
            Style::default().fg(theme.ok).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)
        };
        Line::from(vec![
            Span::styled("> Press ", prompt_style),
            Span::styled("[Enter]", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(" to enter cockpit <", prompt_style),
        ])
    };

    let text_y = (start_y + star_h + 1).min(inner.y + inner.height.saturating_sub(1));
    let text_h = (inner.y + inner.height).saturating_sub(text_y);
    if text_h >= 1 {
        let text_rect = Rect::new(inner.x, text_y, inner.width, text_h);
        let lines = vec![
            Line::from(Span::styled(
                title,
                Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
            ))
            .centered(),
            Line::from(Span::styled(subtitle, Style::default().fg(theme.muted))).centered(),
            Line::raw(""),
            status_line.centered(),
            Line::from(Span::styled(
                "[Enter / Space / Click] Continue  ·  [q / Esc] Quit",
                Style::default().fg(theme.muted),
            ))
            .centered(),
        ];
        f.render_widget(Paragraph::new(lines), text_rect);
    }
}

fn render_intro_transition(
    f: &mut ratatui::Frame<'_>,
    root: Rect,
    app: &AppState,
    started_at: Instant,
) {
    let theme = app.theme();
    let p = (started_at.elapsed().as_secs_f64() / TRANSITION_DURATION.as_secs_f64()).clamp(0.0, 1.0);
    // Ease-out cubic for snappy, smooth deceleration into the header slot
    let ease = 1.0 - (1.0 - p).powi(3);

    let header_h = if root.height >= 26 && root.width >= 58 {
        9
    } else if root.height >= 20 && root.width >= 52 {
        7
    } else {
        3
    };

    // Draw the emerging header frame so the star visually lands inside it
    let hdr_rect = Rect::new(root.x, root.y, root.width, header_h.min(root.height));
    let hdr_block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, false))
        .border_style(Style::default().fg(if p > 0.35 { theme.primary } else { theme.muted }));
    let hdr_inner = hdr_block.inner(hdr_rect);
    f.render_widget(hdr_block, hdr_rect);

    let is_hd = header_h >= 9 && root.width >= 58;
    let frames = if is_hd { &app.star_hd } else { &app.star_md };
    let star_left = &frames[app.frame_idx % frames.len()];
    let right_idx = (frames.len() - (app.frame_idx % frames.len())) % frames.len();
    let star_right = &frames[right_idx];
    let star_h = star_left.len() as u16;
    let star_w = (star_left[0].len() as u16) + 2;

    // Start at screen center, glide smoothly to exact left-header slot (hdr_inner.x, hdr_inner.y)
    let start_x = root.x as f64 + (root.width.saturating_sub(star_w) as f64) / 2.0;
    let start_y = root.y as f64 + (root.height.saturating_sub(star_h + 6) as f64) / 2.0;
    let target_left_x = hdr_inner.x as f64;
    let target_y = hdr_inner.y as f64;

    let cur_lx = (start_x + (target_left_x - start_x) * ease).round().max(root.x as f64) as u16;
    let cur_y = (start_y + (target_y - start_y) * ease).round().max(root.y as f64) as u16;

    let left_rect = Rect::new(
        cur_lx,
        cur_y,
        star_w.min(root.x + root.width - cur_lx),
        star_h.min(root.y + root.height - cur_y),
    );
    f.render_widget(
        Paragraph::new(build_star_lines(star_left, theme.primary, theme.fg, theme.accent)),
        left_rect,
    );

    // Symmetrically glide the twin right star into the right side of the header
    if hdr_inner.width >= star_w * 2 + 34 {
        let target_right_x = (hdr_inner.x + hdr_inner.width).saturating_sub(star_w) as f64;
        let cur_rx = (start_x + (target_right_x - start_x) * ease)
            .round()
            .min(target_right_x) as u16;
        let right_rect = Rect::new(
            cur_rx,
            cur_y,
            star_w.min(root.x + root.width - cur_rx),
            star_h.min(root.y + root.height - cur_y),
        );
        f.render_widget(
            Paragraph::new(build_star_lines(star_right, theme.primary, theme.fg, theme.accent)),
            right_rect,
        );
    }

    if p > 0.45 && hdr_inner.width > star_w + 20 {
        let title_x = hdr_inner.x + star_w + 1;
        let title_y = hdr_inner.y + 1;
        if title_y < hdr_inner.y + hdr_inner.height {
            let w = (hdr_inner.x + hdr_inner.width).saturating_sub(title_x);
            f.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    ":: CÚPULA CENTRAL",
                    Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
                ))),
                Rect::new(title_x, title_y, w, 1),
            );
        }
    }
}

fn border_kind(_theme: Theme, _selected: bool) -> BorderType {
    BorderType::Double
}

fn apply_view_slide_pass(
    buf: &mut ratatui::buffer::Buffer,
    body: Rect,
    vt: ViewTransition,
    theme: Theme,
) {
    let p = (vt.started_at.elapsed().as_secs_f64() / VIEW_TRANSITION_DURATION.as_secs_f64())
        .clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - p).powi(3);
    let max_shift = (body.width as f64 * 0.22).clamp(8.0, 26.0);
    let offset = ((1.0 - ease) * max_shift).round() as i32;
    if offset == 0 || body.width < 4 || body.height == 0 {
        return;
    }
    let dx = if vt.forward { offset } else { -offset };
    let w = body.width as usize;
    for y in body.y..body.y.saturating_add(body.height) {
        let row_copy: Vec<ratatui::buffer::Cell> = (0..w)
            .map(|i| buf[(body.x + i as u16, y)].clone())
            .collect();
        for i in 0..w {
            let src = i as i32 - dx;
            let cell = &mut buf[(body.x + i as u16, y)];
            if src >= 0 && (src as usize) < w {
                *cell = row_copy[src as usize].clone();
            } else {
                cell.set_symbol(" ");
                cell.set_bg(theme.bg);
                cell.set_fg(theme.fg);
            }
        }
    }
}

/// Paints every Reset cell with TempleOS VGA royal-blue background & crisp white ink.
fn apply_surface_theme_pass(buf: &mut ratatui::buffer::Buffer, area: Rect, theme: Theme) {
    for y in area.y..area.y.saturating_add(area.height) {
        for x in area.x..area.x.saturating_add(area.width) {
            let cell = &mut buf[(x, y)];
            if cell.bg == Color::Reset {
                cell.set_bg(theme.bg);
            }
            if cell.fg == Color::Reset {
                cell.set_fg(theme.fg);
            }
        }
    }
}

fn build_star_lines<'a>(
    star_frame: &StarFrame,
    front_col: Color,
    mid_col: Color,
    back_col: Color,
) -> Vec<Line<'a>> {
    star_frame
        .iter()
        .map(|row| {
            let mut spans = vec![Span::raw(" ")];
            for cell in row {
                let style = match cell.depth {
                    2 => Style::default().fg(front_col).add_modifier(Modifier::BOLD),
                    1 => Style::default().fg(mid_col).add_modifier(Modifier::BOLD),
                    _ => Style::default().fg(back_col),
                };
                spans.push(Span::styled(cell.ch.to_string(), style));
            }
            Line::from(spans)
        })
        .collect()
}

fn render_header(f: &mut ratatui::Frame<'_>, area: Rect, app: &AppState) {
    let theme = app.theme();
    let active_total = app.active_total();
    let alert = compute_star_alert(
        app.gpu.as_ref().and_then(|g| g.temp),
        app.has_failed_service(),
    );
    let breadcrumb = match app.view {
        View::Home => "Main Menu".to_string(),
        View::Domain(id) => format!("Main Menu  >  {}", id.as_str()),
        View::Sub(SubTopicId::Terminal) => format!(
            "ACCIONES  >  TERMINAL ({})",
            format_short_cwd(&app.shell_cwd, &home_dir())
        ),
        View::Sub(sub) => format!("{}  >  {}", sub.domain().as_str(), sub.title()),
    };
    let profile_chip = app
        .hardware
        .asus_profile
        .as_deref()
        .map(|p| format!("  │  {p}"))
        .unwrap_or_default();
    let bat_chip = app
        .hardware
        .battery_pct
        .map(|b| format!("  │  BAT {b}%"))
        .unwrap_or_default();
    let pill = format!(
        "● {active_total}/{} active{profile_chip}{bat_chip}  │  {}",
        app.services.len(),
        app.clock_str
    );
    let pill_style = Style::default()
        .fg(match alert {
            StarAlert::Critical => theme.err,
            StarAlert::Warn => theme.warn,
            StarAlert::Normal => {
                if active_total > 0 {
                    theme.ok
                } else {
                    theme.muted
                }
            }
        })
        .add_modifier(Modifier::BOLD);

    let border_col = match alert {
        StarAlert::Critical => theme.err,
        StarAlert::Warn => theme.warn,
        StarAlert::Normal => theme.primary,
    };

    if area.height >= 7 {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(border_kind(theme, false))
            .border_style(Style::default().fg(border_col));
        let inner = block.inner(area);
        f.render_widget(block, area);

        let is_hd = area.height >= 9 && area.width >= 58;
        let frames = if is_hd { &app.star_hd } else { &app.star_md };
        let star_left = &frames[app.frame_idx % frames.len()];
        let right_idx = (frames.len() - (app.frame_idx % frames.len())) % frames.len();
        let star_right = &frames[right_idx];
        let star_w = (star_left[0].len() as u16) + 2;
        let dual_stars = inner.width >= star_w * 2 + 34;

        let (left_rect, info_rect, right_rect) = if dual_stars {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([
                    Constraint::Length(star_w),
                    Constraint::Min(30),
                    Constraint::Length(star_w),
                ])
                .split(inner);
            (cols[0], cols[1], Some(cols[2]))
        } else {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Length(star_w), Constraint::Min(10)])
                .split(inner);
            (cols[0], cols[1], None)
        };

        let (front_col, mid_col, back_col) = match alert {
            StarAlert::Critical => (theme.err, theme.warn, theme.accent),
            StarAlert::Warn => (theme.warn, theme.fg, theme.accent),
            StarAlert::Normal => (theme.primary, theme.fg, theme.accent),
        };

        f.render_widget(
            Paragraph::new(build_star_lines(star_left, front_col, mid_col, back_col)),
            left_rect,
        );
        if let Some(r_rect) = right_rect {
            f.render_widget(
                Paragraph::new(build_star_lines(star_right, front_col, mid_col, back_col)),
                r_rect,
            );
        }

        let info_lines = if is_hd && info_rect.width >= 58 {
            let banner_style = Style::default().fg(theme.primary).add_modifier(Modifier::BOLD);
            let sub = format!("::  {breadcrumb}  ·  {}  ::", app.clock_str);
            vec![
                Line::raw(""),
                Line::from(Span::styled(
                    "╔═╗ ╦ ╦ ╔═╗ ╦ ╦ ╦   ╔═╗     ╔═╗ ╔═╗ ╔╗╔ ╔╦╗ ╦═╗ ╔═╗ ╦  ",
                    banner_style,
                ))
                .centered(),
                Line::from(Span::styled(
                    "║   ║ ║ ╠═╝ ║ ║ ║   ╠═╣     ║   ║╣  ║║║  ║  ╠╦╝ ╠═╣ ║  ",
                    banner_style,
                ))
                .centered(),
                Line::from(Span::styled(
                    "╚═╝ ╚═╝ ╩   ╚═╝ ╩═╝ ╩ ╩     ╚═╝ ╚═╝ ╝╚╝  ╩  ╩╚═ ╩ ╩ ╩═╝",
                    banner_style,
                ))
                .centered(),
                Line::raw(""),
                Line::from(Span::styled(
                    sub,
                    Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
                ))
                .centered(),
            ]
        } else {
            let sub = format!("{breadcrumb}  ·  {}", app.clock_str);
            vec![
                Line::raw(""),
                Line::from(Span::styled(
                    "::   C Ú P U L A   C E N T R A L   ::",
                    Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
                ))
                .centered(),
                Line::raw(""),
                Line::from(Span::styled(
                    sub,
                    Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
                ))
                .centered(),
            ]
        };
        f.render_widget(Paragraph::new(info_lines), info_rect);
    } else if area.height >= 3 {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(border_kind(theme, false))
            .border_style(Style::default().fg(border_col));
        let inner = block.inner(area);
        f.render_widget(block, area);
        let mini = STAR_MINI_FRAMES[app.frame_idx % STAR_MINI_FRAMES.len()];
        let line = Line::from(vec![
            Span::raw(" "),
            Span::styled(mini.to_string(), Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::raw(" "),
            Span::styled(format!("CÚPULA CENTRAL · {breadcrumb}  "), Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)),
            Span::styled(pill, pill_style),
            Span::raw("  "),
            Span::styled(mini.to_string(), Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
        ]);
        f.render_widget(Paragraph::new(line), inner);
    } else {
        let mini = STAR_MINI_FRAMES[app.frame_idx % STAR_MINI_FRAMES.len()];
        let title = format!(" {mini} CÚPULA CENTRAL · {breadcrumb} ({active_total}/{}) {mini} ", app.services.len());
        f.render_widget(
            Paragraph::new(title).style(
                Style::default()
                    .fg(theme.primary)
                    .add_modifier(Modifier::REVERSED | Modifier::BOLD),
            ),
            area,
        );
    }
}

fn render_telemetry(f: &mut ratatui::Frame<'_>, area: Rect, app: &AppState) {
    let theme = app.theme();
    if area.height >= 5 && area.width >= 86 {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(55), Constraint::Length(1), Constraint::Percentage(45)])
            .split(area);

        // GPU card
        let gpu_right = match &app.gpu {
            Some(g) => {
                let mut parts = Vec::new();
                if let Some(t) = g.temp {
                    parts.push(format!("{:.0}°C", t));
                }
                if let Some(w) = g.power_draw_w {
                    parts.push(format!("{:.0}W", w));
                }
                if parts.is_empty() {
                    String::new()
                } else {
                    format!(" {} ", parts.join(" · "))
                }
            }
            None => String::new(),
        };
        let gpu_block = Block::default()
            .borders(Borders::ALL)
            .border_type(border_kind(theme, false))
            .border_style(Style::default().fg(theme.muted))
            .title(Span::styled(" GPU ", Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)))
            .title_top(Line::from(Span::styled(gpu_right, Style::default().fg(theme.primary).add_modifier(Modifier::BOLD))).right_aligned());
        let gpu_inner = gpu_block.inner(cols[0]);
        f.render_widget(gpu_block, cols[0]);

        let gpu_lines = if let Some(g) = &app.gpu {
            let vram_r = g.vram_used as f64 / g.vram_total.max(1) as f64;
            let util_r = g.util as f64 / 100.0;
            let bw = (gpu_inner.width as usize).saturating_sub(24).clamp(8, 18);
            let vram_gb = format!(" {:.1}/{:.1} GiB", g.vram_used as f64 / 1024.0, g.vram_total as f64 / 1024.0);
            let sp_w = (gpu_inner.width as usize).saturating_sub(14 + bw).min(14);
            let spark = if sp_w >= 4 {
                format!(" {}", make_sparkline(&app.gpu_hist, sp_w))
            } else {
                String::new()
            };
            vec![
                Line::from(vec![Span::raw(" "), Span::styled(g.name.as_str(), Style::default().add_modifier(Modifier::BOLD))]),
                Line::from(vec![
                    Span::styled(" VRAM ", Style::default().fg(theme.muted)),
                    Span::styled(make_bar(vram_r, bw), Style::default().fg(usage_color(vram_r, theme))),
                    Span::raw(vram_gb),
                ]),
                Line::from(vec![
                    Span::styled(" LOAD ", Style::default().fg(theme.muted)),
                    Span::styled(make_bar(util_r, bw), Style::default().fg(usage_color(util_r, theme))),
                    Span::raw(format!(" {:>3}%", g.util)),
                    Span::styled(spark, Style::default().fg(theme.primary)),
                ]),
            ]
        } else {
            vec![
                Line::raw(""),
                Line::from(Span::styled(" nvidia-smi unavailable", Style::default().fg(theme.muted))),
            ]
        };
        f.render_widget(Paragraph::new(gpu_lines), gpu_inner);

        // SYSTEM card
        let load_title = format!(
            " load {:.2} · ↓{} ",
            app.sys_stats.load_1m,
            format_rate_kbps(app.radar.net.rx_kbps)
        );
        let sys_block = Block::default()
            .borders(Borders::ALL)
            .border_type(border_kind(theme, false))
            .border_style(Style::default().fg(theme.muted))
            .title(Span::styled(" SYSTEM ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)))
            .title_top(Line::from(Span::styled(load_title, Style::default().fg(theme.accent).add_modifier(Modifier::BOLD))).right_aligned());
        let sys_inner = sys_block.inner(cols[2]);
        f.render_widget(sys_block, cols[2]);

        let cpu_r = app.sys_stats.cpu_pct as f64 / 100.0;
        let ram_r = app.sys_stats.ram_used_mb as f64 / app.sys_stats.ram_total_mb.max(1) as f64;
        let sbw = (sys_inner.width as usize).saturating_sub(20).clamp(6, 14);
        let ram_gb = format!(
            " {:.1}/{:.1}G",
            app.sys_stats.ram_used_mb as f64 / 1024.0,
            app.sys_stats.ram_total_mb as f64 / 1024.0
        );
        let sp_w2 = (sys_inner.width as usize).saturating_sub(8).clamp(4, 20);
        let sys_lines = vec![
            Line::from(vec![
                Span::styled(" CPU  ", Style::default().fg(theme.muted)),
                Span::styled(make_bar(cpu_r, sbw), Style::default().fg(usage_color(cpu_r, theme))),
                Span::raw(format!(" {:>3}%", app.sys_stats.cpu_pct)),
            ]),
            Line::from(vec![
                Span::styled(" RAM  ", Style::default().fg(theme.muted)),
                Span::styled(make_bar(ram_r, sbw), Style::default().fg(usage_color(ram_r, theme))),
                Span::raw(ram_gb),
            ]),
            Line::from(vec![
                Span::styled(" HIST ", Style::default().fg(theme.muted)),
                Span::styled(make_sparkline(&app.cpu_hist, sp_w2), Style::default().fg(theme.accent)),
            ]),
        ];
        f.render_widget(Paragraph::new(sys_lines), sys_inner);
    } else if area.height >= 4 {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(border_kind(theme, false))
            .border_style(Style::default().fg(theme.muted))
            .title(Span::styled(" GPU & SYSTEM ", Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)));
        let inner = block.inner(area);
        f.render_widget(block, area);
        let lines = vec![
            Line::from(Span::styled(
                format!(" {}", format_gpu_line(app.gpu.as_ref())),
                Style::default().add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                format!(" {}", format_sys_line(&app.sys_stats)),
                Style::default().fg(theme.muted),
            )),
        ];
        f.render_widget(Paragraph::new(lines), inner);
    } else {
        let compact = format!(" {} | CPU {}%", format_gpu_line(app.gpu.as_ref()), app.sys_stats.cpu_pct);
        f.render_widget(Paragraph::new(compact).style(Style::default().fg(theme.primary)), area);
    }
}

fn render_body(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState) {
    match app.view {
        View::Home => render_home_bento(f, area, app),
        View::Domain(dom_id) => render_domain_view(f, area, app, dom_id),
        View::Sub(sub @ (SubTopicId::ServicesAi | SubTopicId::ServicesDsh | SubTopicId::ServicesSys)) => {
            let sec_id = sub_to_service_section(sub).unwrap_or(SectionId::Ai);
            render_services_view(f, area, app, sec_id);
        }
        View::Sub(SubTopicId::Hardware) => render_hardware_view(f, area, app),
        View::Sub(SubTopicId::RogKeyboard) => render_rog_keyboard_view(f, area, app),
        View::Sub(SubTopicId::DesktopAudio) => render_desktop_audio_view(f, area, app),
        View::Sub(SubTopicId::DesktopMedia) => render_desktop_media_view(f, area, app),
        View::Sub(SubTopicId::DesktopDisplay) => render_desktop_display_view(f, area, app),
        View::Sub(SubTopicId::DesktopNet) => render_desktop_net_view(f, area, app),
        View::Sub(SubTopicId::Radar) => render_radar_view(f, area, app),
        View::Sub(SubTopicId::PortsNet) => render_ports_view(f, area, app),
        View::Sub(SubTopicId::DisksUsb) => render_disks_usb_view(f, area, app),
        View::Sub(SubTopicId::SystemdExplorer) => render_systemd_explorer_view(f, area, app),
        View::Sub(SubTopicId::NixOs) => render_nixos_view(f, area, app),
        View::Sub(SubTopicId::Scenes) => render_scenes_view(f, area, app),
        View::Sub(SubTopicId::Tools) => render_tools_view(f, area, app),
        View::Sub(SubTopicId::Terminal) => render_terminal_view(f, area, app),
        View::Sub(SubTopicId::Power) => render_power_view(f, area, app),
        View::Sub(SubTopicId::Notes) => render_notes_view(f, area, app),
    }
}

fn render_domain_view(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState, dom_id: DomainId) {
    let theme = app.theme();
    let subs = subtopics_in_domain(dom_id);
    let dom = domain_by_id(dom_id);
    let dom_icon = dom.map(|d| d.icon).unwrap_or("*");
    let dom_title = dom.map(|d| d.title).unwrap_or(dom_id.as_str());

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(60), Constraint::Length(1), Constraint::Percentage(40)])
        .split(area);

    // Left: Sub-topics list (same clean pattern as NixOS Manager)
    let list_block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, true))
        .border_style(Style::default().fg(theme.primary))
        .title(Span::styled(
            format!(" {dom_icon} {dom_title} · SUB-TEMAS "),
            Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
        ))
        .title_top(
            Line::from(Span::styled(
                format!(" Enter/1-{}: open · Esc: menu ", subs.len()),
                Style::default().fg(theme.muted),
            ))
            .right_aligned(),
        );
    let inner = list_block.inner(cols[0]);
    f.render_widget(list_block, cols[0]);

    let sel = app.item_idx.min(subs.len().saturating_sub(1));
    let mut lines = vec![Line::raw("")];
    for (idx, sub) in subs.iter().enumerate() {
        let is_sel = idx == sel;
        let row_y = inner.y + 1 + idx as u16;
        if row_y < inner.y + inner.height {
            app.hits.list_rows.push((Rect::new(inner.x, row_y, inner.width, 1), idx));
        }
        let base = if is_sel {
            Style::default().bg(theme.highlight_bg)
        } else {
            Style::default()
        };
        lines.push(Line::from(vec![
            Span::styled(
                if is_sel { " > " } else { "   " },
                base.fg(theme.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("[{}] {} ", idx + 1, sub.icon),
                base.fg(theme.primary).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("{:<22} ", sub.name), base.add_modifier(Modifier::BOLD)),
            Span::styled(sub.summary, base.fg(theme.muted)),
        ]));
    }
    f.render_widget(Paragraph::new(lines), inner);

    // Right: Live summary for this domain
    let sum_block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, false))
        .border_style(Style::default().fg(theme.accent))
        .title(Span::styled(
            " LIVE SUMMARY ",
            Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
        ));
    let s_inner = sum_block.inner(cols[2]);
    f.render_widget(sum_block, cols[2]);

    let mut r_lines = vec![Line::raw("")];
    match dom_id {
        DomainId::System => {
            let prof = app.hardware.asus_profile.as_deref().unwrap_or("—");
            let cpu = app
                .hardware
                .cpu_cur_max_mhz
                .map(|m| format!("{:.2} GHz", m as f64 / 1000.0))
                .unwrap_or_else(|| "—".to_string());
            let boost = match app.hardware.cpu_boost {
                Some(true) => "ON",
                Some(false) => "OFF",
                None => "—",
            };
            let nix_gen = app
                .nixos
                .current_gen
                .map(|g| format!("#{g}"))
                .unwrap_or_else(|| "—".to_string());
            let data_disk = app
                .radar
                .disks
                .iter()
                .find(|d| d.mount == "/mnt/data")
                .map(|d| format!("{}% ({}/{}G)", d.pct, d.used_gb, d.total_gb))
                .unwrap_or_else(|| "—".to_string());
            r_lines.push(Line::from(vec![
                Span::styled(" ROG Profile ", Style::default().fg(theme.muted)),
                Span::styled(prof, Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)),
            ]));
            r_lines.push(Line::from(vec![
                Span::styled(" CPU Limit   ", Style::default().fg(theme.muted)),
                Span::styled(format!("{cpu} · Boost {boost}"), Style::default().fg(theme.ok).add_modifier(Modifier::BOLD)),
            ]));
            r_lines.push(Line::from(vec![
                Span::styled(" NixOS Gen   ", Style::default().fg(theme.muted)),
                Span::styled(format!("{nix_gen} ({})", app.nixos.kernel), Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
            ]));
            r_lines.push(Line::from(vec![
                Span::styled(" /mnt/data   ", Style::default().fg(theme.muted)),
                Span::styled(data_disk, Style::default()),
            ]));
            r_lines.push(Line::from(vec![
                Span::styled(" Network     ", Style::default().fg(theme.muted)),
                Span::styled(
                    format!("↓{}  ↑{}", format_rate_kbps(app.radar.net.rx_kbps), format_rate_kbps(app.radar.net.tx_kbps)),
                    Style::default().fg(theme.accent),
                ),
            ]));
        }
        DomainId::Services => {
            for sec in [SectionId::Ai, SectionId::Dsh, SectionId::Sys] {
                let svcs = app.services_in(sec);
                let act: Vec<&str> = svcs
                    .iter()
                    .filter(|s| app.statuses.get(s.id).is_some_and(|st| st.state == ServiceState::Active))
                    .map(|s| s.name)
                    .collect();
                let col = if act.is_empty() { theme.muted } else { theme.ok };
                let detail = if act.is_empty() {
                    "idle".to_string()
                } else {
                    act.join(", ")
                };
                r_lines.push(Line::from(vec![
                    Span::styled(format!(" {:<14} ", sec.as_str()), Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)),
                    Span::styled(format!("{}/{} · {detail}", act.len(), svcs.len()), Style::default().fg(col)),
                ]));
            }
        }
        DomainId::Desktop => {
            let vol = app.desktop.volume_pct.map(|v| format!("{v}%")).unwrap_or_else(|| "—".into());
            let br = app.desktop.brightness_pct.map(|b| format!("{b}%")).unwrap_or_else(|| "—".into());
            let wifi = app.desktop.wifi_ssid.as_deref().unwrap_or(if app.desktop.wifi_enabled == Some(false) { "OFF" } else { "—" });
            let bt = match app.desktop.bt_powered { Some(true) => "ON", Some(false) => "OFF", None => "—" };
            let ts = match app.desktop.tailscale_online { Some(true) => "CONNECTED", Some(false) => "OFF", None => "—" };
            r_lines.push(Line::from(vec![
                Span::styled(" Volume      ", Style::default().fg(theme.muted)),
                Span::styled(format!("{vol}{}", if app.desktop.muted { " [MUTED]" } else { "" }), Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)),
            ]));
            r_lines.push(Line::from(vec![
                Span::styled(" Brightness  ", Style::default().fg(theme.muted)),
                Span::styled(br, Style::default().fg(theme.ok).add_modifier(Modifier::BOLD)),
            ]));
            r_lines.push(Line::from(vec![
                Span::styled(" Wi-Fi       ", Style::default().fg(theme.muted)),
                Span::styled(wifi, Style::default().fg(theme.accent)),
            ]));
            r_lines.push(Line::from(vec![
                Span::styled(" Bluetooth   ", Style::default().fg(theme.muted)),
                Span::styled(bt, Style::default()),
            ]));
            r_lines.push(Line::from(vec![
                Span::styled(" Tailscale   ", Style::default().fg(theme.muted)),
                Span::styled(ts, Style::default().fg(theme.ok)),
            ]));
        }
        DomainId::Actions => {
            r_lines.push(Line::from(vec![
                Span::styled(" Scenes      ", Style::default().fg(theme.muted)),
                Span::styled(format!("{} presets", app.scenes.len()), Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)),
            ]));
            r_lines.push(Line::from(vec![
                Span::styled(" Tools       ", Style::default().fg(theme.muted)),
                Span::styled(format!("{} built-in + {} user", TOOLS.len(), app.extra_tools.len()), Style::default().fg(theme.ok)),
            ]));
            r_lines.push(Line::from(vec![
                Span::styled(" Shell CWD   ", Style::default().fg(theme.muted)),
                Span::styled(format_short_cwd(&app.shell_cwd, &home_dir()), Style::default().fg(theme.accent)),
            ]));
        }
    }
    f.render_widget(Paragraph::new(r_lines), s_inner);
}

fn render_nixos_view(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState) {
    let theme = app.theme();
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(62), Constraint::Length(1), Constraint::Percentage(38)])
        .split(area);

    // Left: NixOS actions
    let act_block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, true))
        .border_style(Style::default().fg(theme.primary))
        .title(Span::styled(
            " NIXOS MANAGER · ~/nixos-config ",
            Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
        ))
        .title_top(Line::from(Span::styled(" Enter: run · Esc: menu ", Style::default().fg(theme.muted))).right_aligned());
    let inner = act_block.inner(cols[0]);
    f.render_widget(act_block, cols[0]);

    let sel = app.item_idx.min(NIX_ACTIONS.len().saturating_sub(1));
    let mut lines = vec![Line::raw("")];
    for (idx, act) in NIX_ACTIONS.iter().enumerate() {
        let is_sel = idx == sel;
        let row_y = inner.y + 1 + idx as u16;
        if row_y < inner.y + inner.height {
            app.hits.list_rows.push((Rect::new(inner.x, row_y, inner.width, 1), idx));
        }
        let base = if is_sel {
            Style::default().bg(theme.highlight_bg)
        } else {
            Style::default()
        };
        let name_tag = if act.confirm {
            format!("{} *", act.name)
        } else {
            act.name.to_string()
        };
        lines.push(Line::from(vec![
            Span::styled(
                if is_sel { " > " } else { "   " },
                base.fg(theme.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{:<2} ", act.icon),
                base.fg(if act.confirm { theme.primary } else { theme.ok }).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("{name_tag:<20} "), base.add_modifier(Modifier::BOLD)),
            Span::styled(act.summary, base.fg(theme.muted)),
        ]));
    }
    f.render_widget(Paragraph::new(lines), inner);

    // Right: NixOS system & generations status
    let info_block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, false))
        .border_style(Style::default().fg(theme.accent))
        .title(Span::styled(
            " SYSTEM & GENERATIONS ",
            Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
        ));
    let info_inner = info_block.inner(cols[2]);
    f.render_widget(info_block, cols[2]);

    let cur_gen = app
        .nixos
        .current_gen
        .map(|g| format!("#{g}"))
        .unwrap_or_else(|| "—".to_string());
    let flake_tag = if app.nixos.has_flake { "flake.nix [OK]" } else { "no flake.nix" };
    let git_tag = app.nixos.git_summary.as_deref().unwrap_or("—");
    let tool_tag = if app.nixos.has_nh { "nh [OK]" } else { "nixos-rebuild" };

    let mut r_lines = vec![
        Line::raw(""),
        Line::from(vec![
            Span::styled(" Active Gen  ", Style::default().fg(theme.muted)),
            Span::styled(cur_gen, Style::default().fg(theme.ok).add_modifier(Modifier::BOLD)),
            Span::styled(format!("  ({tool_tag})"), Style::default().fg(theme.muted)),
        ]),
        Line::from(vec![
            Span::styled(" Kernel      ", Style::default().fg(theme.muted)),
            Span::styled(app.nixos.kernel.as_str(), Style::default().add_modifier(Modifier::BOLD)),
        ]),
        Line::from(vec![
            Span::styled(" Config      ", Style::default().fg(theme.muted)),
            Span::styled(format!("{flake_tag} · git: {git_tag}"), Style::default().fg(theme.accent)),
        ]),
        Line::raw(""),
        Line::from(Span::styled(
            " Recent Generations:",
            Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
        )),
    ];
    for g in app.nixos.generations.iter().take(8) {
        let (dot, col) = if g.is_current {
            ("●", theme.ok)
        } else {
            ("○", theme.muted)
        };
        r_lines.push(Line::from(vec![
            Span::styled(format!("  {dot} system-{}-link", g.number), Style::default().fg(col)),
            if g.is_current {
                Span::styled("  (current)", Style::default().fg(theme.primary).add_modifier(Modifier::BOLD))
            } else {
                Span::raw("")
            },
        ]));
    }
    f.render_widget(Paragraph::new(r_lines), info_inner);
}

fn render_terminal_view(f: &mut ratatui::Frame<'_>, area: Rect, app: &AppState) {
    let theme = app.theme();
    let short_cwd = format_short_cwd(&app.shell_cwd, &home_dir());
    let running_tag = if app.shell_running.is_some() {
        " ● RUNNING (Ctrl+C cancel) "
    } else {
        " Enter: run · !cmd: TTY · ↑/↓: hist · Esc: menu "
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, true))
        .border_style(Style::default().fg(theme.primary))
        .title(Span::styled(
            format!(" >_ TERMINAL · {short_cwd} "),
            Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
        ))
        .title_top(
            Line::from(Span::styled(
                running_tag,
                Style::default().fg(if app.shell_running.is_some() {
                    theme.warn
                } else {
                    theme.muted
                }),
            ))
            .right_aligned(),
        );
    let inner = block.inner(area);
    f.render_widget(block, area);

    if inner.height < 2 {
        return;
    }

    let out_h = inner.height.saturating_sub(2) as usize;
    let total = app.shell_lines.len();
    let end = total.saturating_sub(app.shell_scroll.min(total));
    let start = end.saturating_sub(out_h);

    let mut lines: Vec<Line<'_>> = Vec::with_capacity(out_h + 2);
    for sl in &app.shell_lines[start..end] {
        let style = match sl.kind {
            ShellLineKind::Prompt => Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
            ShellLineKind::Stdout => Style::default(),
            ShellLineKind::Stderr => Style::default().fg(theme.err),
            ShellLineKind::Meta => Style::default().fg(theme.muted),
        };
        lines.push(Line::from(Span::styled(format!(" {}", sl.text), style)));
    }
    while lines.len() < out_h {
        lines.push(Line::raw(""));
    }

    lines.push(Line::from(Span::styled(
        "─".repeat(inner.width as usize),
        Style::default().fg(theme.muted),
    )));
    lines.push(Line::from(vec![
        Span::styled(
            format!(" {short_cwd} $ "),
            Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
        ),
        Span::styled(app.shell_input.as_str(), Style::default().add_modifier(Modifier::BOLD)),
        Span::styled("█", Style::default().fg(theme.primary)),
    ]));

    f.render_widget(Paragraph::new(lines), inner);
}

fn domain_badge_and_preview(app: &AppState, dom_id: DomainId, is_sel: bool) -> (String, Color, String, Color) {
    let theme = app.theme();
    let dc = domain_color(dom_id, theme);
    match dom_id {
        DomainId::System => {
            let nix_gen = app
                .nixos
                .current_gen
                .map(|g| format!("Gen #{g}"))
                .unwrap_or_else(|| "NixOS".to_string());
            let prof = app.hardware.asus_profile.as_deref().unwrap_or("—");
            let cpu = app
                .hardware
                .cpu_cur_max_mhz
                .map(|m| format!("{:.2}GHz", m as f64 / 1000.0))
                .unwrap_or_else(|| "CPU".to_string());
            let disk = app
                .radar
                .disks
                .iter()
                .find(|d| d.mount == "/mnt/data")
                .map(|d| format!("/mnt/data {}%", d.pct))
                .unwrap_or_default();
            (
                nix_gen,
                if is_sel { dc } else { theme.ok },
                format!("{prof} · {cpu} · {disk}"),
                theme.accent,
            )
        }
        DomainId::Services => {
            let act: Vec<&str> = app
                .services
                .iter()
                .filter(|s| app.statuses.get(s.id).is_some_and(|st| st.state == ServiceState::Active))
                .map(|s| s.name)
                .collect();
            let col = if act.is_empty() { theme.muted } else { theme.ok };
            let prev = if act.is_empty() {
                "Idle · no active services".to_string()
            } else {
                act.iter().map(|n| format!("● {n}")).collect::<Vec<_>>().join("  ")
            };
            (format!("● {}/{}", act.len(), app.services.len()), col, prev, col)
        }
        DomainId::Desktop => {
            let vol = match (app.desktop.volume_pct, app.desktop.muted) {
                (Some(v), true) => format!("Vol {v}% MUTE"),
                (Some(v), false) => format!("Vol {v}%"),
                _ => "Vol —".to_string(),
            };
            let br = app.desktop.brightness_pct.map(|b| format!("Br {b}%")).unwrap_or_else(|| "Br —".into());
            let net = if app.desktop.wifi_enabled == Some(true) {
                app.desktop.wifi_signal.map(|s| format!("Wi-Fi {s}%")).unwrap_or_else(|| "Wi-Fi ON".into())
            } else {
                "Wi-Fi OFF".to_string()
            };
            let ts = if app.desktop.tailscale_online == Some(true) { " · TS ●" } else { "" };
            (
                net,
                if app.desktop.wifi_enabled == Some(true) { theme.ok } else { theme.muted },
                format!("{vol} · {br}{ts}"),
                if app.desktop.muted { theme.warn } else { theme.primary },
            )
        }
        DomainId::Actions => {
            let total_tools = TOOLS.len() + app.extra_tools.len();
            (
                format!("{}s · {}t", app.scenes.len(), total_tools),
                if is_sel { dc } else { theme.muted },
                "Gaming · IA/Dev · Silencio · Shell (:)".to_string(),
                if is_sel { theme.ok } else { theme.muted },
            )
        }
    }
}

fn render_home_bento(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState) {
    let theme = app.theme();
    if area.width >= 64 && area.height >= 10 {
        let card_h = if area.height >= 17 { 6 } else { (area.height / 2).clamp(5, 6) };
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(card_h),
                Constraint::Length(card_h),
                Constraint::Min(0),
            ])
            .split(area);

        for (r_idx, row_rect) in rows.iter().take(2).enumerate() {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([
                    Constraint::Percentage(50),
                    Constraint::Length(2),
                    Constraint::Percentage(50),
                ])
                .split(*row_rect);
            let card_rects = [cols[0], cols[2]];

            for (c_idx, &rect) in card_rects.iter().enumerate() {
                let idx = r_idx * 2 + c_idx;
                let dom = &DOMAINS[idx];
                let is_sel = idx == app.menu_idx;
                let dc = domain_color(dom.id, theme);
                app.hits.bento_cards.push((rect, idx));

                let (badge, badge_color, preview, preview_color) =
                    domain_badge_and_preview(app, dom.id, is_sel);

                let border_type = border_kind(theme, is_sel);
                let border_style = if is_sel {
                    Style::default().fg(dc).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.muted)
                };
                let title_style = if is_sel {
                    Style::default().fg(dc).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.muted).add_modifier(Modifier::BOLD)
                };
                let block = Block::default()
                    .borders(Borders::ALL)
                    .border_type(border_type)
                    .border_style(border_style)
                    .title(Span::styled(
                        format!(" [{}] {} {} ", dom.key, dom.icon, dom.title),
                        title_style,
                    ))
                    .title_top(
                        Line::from(Span::styled(
                            format!(" {badge} "),
                            Style::default().fg(badge_color).add_modifier(Modifier::BOLD),
                        ))
                        .right_aligned(),
                    );
                let inner = block.inner(rect);
                f.render_widget(block, rect);

                let mut lines = vec![
                    Line::from(vec![
                        Span::raw(" "),
                        Span::styled(
                            dom.line1,
                            if is_sel {
                                Style::default().add_modifier(Modifier::BOLD)
                            } else {
                                Style::default().fg(theme.muted)
                            },
                        ),
                    ]),
                    Line::from(vec![
                        Span::raw(" "),
                        Span::styled(dom.line2, Style::default().fg(theme.muted)),
                    ]),
                ];
                if inner.height >= 4 {
                    lines.push(Line::raw(""));
                }
                lines.push(Line::from(vec![
                    Span::raw(" "),
                    Span::styled(preview, Style::default().fg(preview_color).add_modifier(Modifier::BOLD)),
                ]));
                f.render_widget(Paragraph::new(lines), inner);
            }
        }

        if rows[2].height >= 9 {
            let bottom = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(5), Constraint::Min(4)])
                .split(rows[2]);
            render_home_media_bar(f, bottom[0], app);
            render_oracle_box(f, bottom[1], app, false);
        } else if rows[2].height >= 4 {
            render_oracle_box(f, rows[2], app, false);
        }
    } else {
        let lines: Vec<Line<'_>> = DOMAINS
            .iter()
            .enumerate()
            .map(|(idx, dom)| {
                let is_sel = idx == app.menu_idx;
                let style = if is_sel {
                    Style::default().bg(theme.highlight_bg).add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };
                Line::from(Span::styled(
                    format!(" {} [{}] {} {}", if is_sel { ">" } else { " " }, dom.key, dom.icon, dom.title),
                    style,
                ))
            })
            .collect();
        f.render_widget(Paragraph::new(lines), area);
    }
}

fn render_services_view(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState, sec_id: SectionId) {
    let theme = app.theme();
    let svcs = app.services_in(sec_id);
    let svc_box_h = (svcs.len() as u16 + 3).min(area.height);
    let (svc_rect, log_rect) = if app.show_logs && area.height >= svc_box_h + 3 {
        let split = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(svc_box_h), Constraint::Min(3)])
            .split(area);
        (split[0], Some(split[1]))
    } else {
        (Rect { height: svc_box_h, ..area }, None)
    };

    let sec_title = sec_id.as_str();
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, false))
        .border_style(Style::default().fg(theme.muted))
        .title(Span::styled(format!(" {sec_title} "), Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)))
        .title_top(Line::from(Span::styled(" Enter: toggle · o: web · l: logs · Esc: menu ", Style::default().fg(theme.muted))).right_aligned());
    let inner = block.inner(svc_rect);
    f.render_widget(block, svc_rect);

    let mut lines = Vec::with_capacity(svcs.len() + 1);
    let mut hdr = vec![
        Span::styled("   SERVICE      ", Style::default().fg(theme.muted).add_modifier(Modifier::BOLD)),
        Span::styled("STATUS                 ", Style::default().fg(theme.muted).add_modifier(Modifier::BOLD)),
    ];
    if inner.width >= 64 {
        hdr.push(Span::styled("ENDPOINT                 ", Style::default().fg(theme.muted).add_modifier(Modifier::BOLD)));
    }
    if inner.width >= 88 {
        hdr.push(Span::styled("NOTE", Style::default().fg(theme.muted).add_modifier(Modifier::BOLD)));
    }
    lines.push(Line::from(hdr));

    let sel = app.item_idx.min(svcs.len().saturating_sub(1));
    for (idx, svc) in svcs.iter().enumerate() {
        let is_sel = idx == sel;
        let row_y = inner.y + 1 + idx as u16;
        if row_y < inner.y + inner.height {
            app.hits.list_rows.push((Rect::new(inner.x, row_y, inner.width, 1), idx));
        }
        let base = if is_sel {
            Style::default().bg(theme.highlight_bg)
        } else {
            Style::default()
        };
        let st = app.statuses.get(svc.id);
        let state = st.map(|s| s.state).unwrap_or(ServiceState::Stopped);
        let detail = st.map(|s| s.detail.as_str()).unwrap_or("STOPPED");
        let st_col = match state {
            ServiceState::Active => theme.ok,
            ServiceState::Starting => theme.warn,
            ServiceState::Stopped => theme.err,
        };
        let mut spans = vec![
            Span::styled(
                if is_sel { " > " } else { "   " },
                base.fg(if is_sel { theme.accent } else { theme.muted }).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("{} ", svc.icon), base.fg(theme.primary).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{:<11} ", svc.name), base.add_modifier(Modifier::BOLD)),
            Span::styled(
                format!("{} {:<20} ", state.dot(), detail),
                base.fg(st_col).add_modifier(Modifier::BOLD),
            ),
        ];
        if inner.width >= 64 {
            let ep = if svc.url.is_empty() { "—" } else { svc.url };
            let ep_col = if svc.url.is_empty() { theme.muted } else { theme.primary };
            spans.push(Span::styled(format!("{ep:<24} "), base.fg(ep_col)));
        }
        if inner.width >= 88 {
            spans.push(Span::styled(svc.note, if is_sel { base } else { Style::default().fg(theme.muted) }));
        }
        lines.push(Line::from(spans));
    }
    f.render_widget(Paragraph::new(lines), inner);

    if let (Some(l_rect), Some(svc)) = (log_rect, svcs.get(sel)) {
        app.hits.log_area = Some(l_rect);
        let log_block = Block::default()
            .borders(Borders::ALL)
            .border_type(border_kind(theme, false))
            .border_style(Style::default().fg(theme.warn))
            .title(Span::styled(
                format!(" LOGS · {} (PgUp/PgDn scroll) ", svc.name),
                Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
            ));
        let log_inner = log_block.inner(l_rect);
        f.render_widget(log_block, l_rect);
        let max_lines = log_inner.height.max(1) as usize;
        let total = app.cached_logs.len();
        let end = total.saturating_sub(app.log_scroll.min(total));
        let start = end.saturating_sub(max_lines);
        let log_lines: Vec<Line<'_>> = if total == 0 {
            vec![Line::from(Span::styled(" Loading logs...", Style::default().fg(theme.muted)))]
        } else {
            app.cached_logs[start..end]
                .iter()
                .map(|l| {
                    let upper = l.to_ascii_uppercase();
                    let col = if upper.contains("ERROR") || upper.contains("FATAL") || upper.contains("PANIC") {
                        theme.err
                    } else if upper.contains("WARN") {
                        theme.warn
                    } else {
                        theme.muted
                    };
                    Line::from(Span::styled(format!(" {l}"), Style::default().fg(col)))
                })
                .collect()
        };
        f.render_widget(Paragraph::new(log_lines), log_inner);
    }
}

fn render_hardware_view(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState) {
    let theme = app.theme();
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(55), Constraint::Length(1), Constraint::Percentage(45)])
        .split(area);

    // Left: interactive controls
    let ctrl_block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, false))
        .border_style(Style::default().fg(theme.err))
        .title(Span::styled(" CPU & ENERGÍA ROG ", Style::default().fg(theme.err).add_modifier(Modifier::BOLD)))
        .title_top(Line::from(Span::styled(" ←/→/Enter: change · Esc: back ", Style::default().fg(theme.muted))).right_aligned());
    let inner = ctrl_block.inner(cols[0]);
    f.render_widget(ctrl_block, cols[0]);

    let prof = app.hardware.asus_profile.as_deref().unwrap_or("Unknown");
    let lim = app
        .hardware
        .charge_limit_pct
        .map(|v| format!("{v}%"))
        .unwrap_or_else(|| "—".to_string());
    let cpu_freq = match (app.hardware.cpu_cur_max_mhz, app.hardware.cpu_hw_max_mhz) {
        (Some(cur), Some(max)) if cur + 30 >= max => format!("{:.2} GHz (Max)", cur as f64 / 1000.0),
        (Some(cur), _) => format!("{:.2} GHz", cur as f64 / 1000.0),
        _ => "—".to_string(),
    };
    let cpu_boost = match app.hardware.cpu_boost {
        Some(true) => "● ON".to_string(),
        Some(false) => "○ OFF".to_string(),
        None => "—".to_string(),
    };
    let cpu_gov = app
        .hardware
        .cpu_governor
        .as_deref()
        .unwrap_or("—")
        .to_string();
    let rows_data = [
        ("ASUS Power Profile", format!("◀ {prof} ▶"), "Quiet / Balanced / Performance"),
        ("Battery Charge Limit", format!("◀ {lim} ▶"), "60% / 80% / 100% (rogctl)"),
        ("CPU Max Frequency", format!("◀ {cpu_freq} ▶"), "←/→ ±0.2 GHz · Enter max (sudo)"),
        ("CPU Boost (Turbo)", format!("◀ {cpu_boost} ▶"), "Enter/←/→ toggle (sudo)"),
        ("CPU Governor", format!("◀ {cpu_gov} ▶"), "performance / powersave (sudo)"),
        ("CPU Reset Default", "[R] Restore Max+Boost".to_string(), "Enter restores default (sudo)"),
    ];

    let mut lines = vec![Line::raw("")];
    for (idx, (label, val, hint)) in rows_data.iter().enumerate() {
        let is_sel = idx == app.item_idx;
        let row_y = inner.y + 1 + idx as u16;
        if row_y < inner.y + inner.height {
            app.hits.list_rows.push((Rect::new(inner.x, row_y, inner.width, 1), idx));
        }
        let base = if is_sel {
            Style::default().bg(theme.highlight_bg)
        } else {
            Style::default()
        };
        lines.push(Line::from(vec![
            Span::styled(if is_sel { " > " } else { "   " }, base.fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{label:<22} "), base.add_modifier(Modifier::BOLD)),
            Span::styled(format!("{val:<16} "), base.fg(theme.primary).add_modifier(Modifier::BOLD)),
            Span::styled(*hint, base.fg(theme.muted)),
        ]));
    }

    lines.push(Line::raw(""));
    let bat_pct = app.hardware.battery_pct.unwrap_or(0);
    let bat_st = app.hardware.battery_status.as_deref().unwrap_or("Unknown");
    let ac_str = match app.hardware.ac_online {
        Some(true) => "AC Connected",
        Some(false) => "On Battery",
        None => "Power: —",
    };
    lines.push(Line::from(vec![
        Span::styled("   Battery  ", Style::default().fg(theme.muted)),
        Span::styled(make_bar(bat_pct as f64 / 100.0, 14), Style::default().fg(theme.ok)),
        Span::raw(format!(" {bat_pct}% ({bat_st}) · {ac_str}")),
    ]));
    if let Some(g) = &app.gpu
        && let Some(draw) = g.power_draw_w
    {
        let lim_w = g.power_limit_w.unwrap_or(140.0).max(1.0);
        lines.push(Line::from(vec![
            Span::styled("   GPU Pwr  ", Style::default().fg(theme.muted)),
            Span::styled(make_bar(draw as f64 / lim_w as f64, 14), Style::default().fg(usage_color(draw as f64 / lim_w as f64, theme))),
            Span::raw(format!(" {:.1} / {:.0} W", draw, lim_w)),
        ]));
    }
    f.render_widget(Paragraph::new(lines), inner);

    // Right: thermals + ROG fan RPMs
    let th_block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, false))
        .border_style(Style::default().fg(theme.muted))
        .title(Span::styled(" THERMALS & ROG FANS ", Style::default().fg(theme.warn).add_modifier(Modifier::BOLD)));
    let th_inner = th_block.inner(cols[2]);
    f.render_widget(th_block, cols[2]);

    let mut t_lines = vec![Line::raw("")];
    if let Some(g) = &app.gpu
        && let Some(t) = g.temp
    {
        let r = (t as f64 / 95.0).clamp(0.0, 1.0);
        t_lines.push(Line::from(vec![
            Span::styled("   GPU      ", Style::default().fg(theme.muted)),
            Span::styled(make_bar(r, 12), Style::default().fg(usage_color(r, theme))),
            Span::raw(format!(" {:.0}°C", t)),
        ]));
    }
    for th in &app.hardware.thermals {
        let r = (th.temp_c as f64 / 95.0).clamp(0.0, 1.0);
        t_lines.push(Line::from(vec![
            Span::styled(format!("   {:<8} ", th.label), Style::default().fg(theme.muted)),
            Span::styled(make_bar(r, 12), Style::default().fg(usage_color(r, theme))),
            Span::raw(format!(" {}°C", th.temp_c)),
        ]));
    }
    if !app.hardware.fans.is_empty() {
        t_lines.push(Line::raw(""));
        for fan in &app.hardware.fans {
            let r = (fan.rpm as f64 / 6500.0).clamp(0.0, 1.0);
            t_lines.push(Line::from(vec![
                Span::styled(format!("   {:<8} ", fan.label), Style::default().fg(theme.accent)),
                Span::styled(make_bar(r, 12), Style::default().fg(theme.primary)),
                Span::raw(format!(" {:>4} RPM", fan.rpm)),
            ]));
        }
    }
    if t_lines.len() == 1 {
        t_lines.push(Line::from(Span::styled("   No hwmon sensors detected.", Style::default().fg(theme.muted))));
    }
    f.render_widget(Paragraph::new(t_lines), th_inner);
}

fn render_rog_keyboard_view(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState) {
    let theme = app.theme();
    let vchunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(6)])
        .split(area);

    // Top tab bar + daemon status
    let daemon_badge = if app.rog.daemon_online {
        Span::styled(" ● rog-g614d ONLINE ", Style::default().fg(theme.ok).add_modifier(Modifier::BOLD))
    } else {
        Span::styled(" ○ rog-g614d OFFLINE ", Style::default().fg(theme.err).add_modifier(Modifier::BOLD))
    };
    let tab_block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, false))
        .border_style(Style::default().fg(theme.primary))
        .title(Span::styled(
            " ROG G614 CONTROL (G614PR) ",
            Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
        ))
        .title_top(Line::from(daemon_badge).right_aligned());
    let tab_inner = tab_block.inner(vchunks[0]);
    f.render_widget(tab_block, vchunks[0]);

    let tabs = [
        (RogTab::Aura, "[F1] Aura & 8 LEDs"),
        (RogTab::Power, "[F2] Potencia & MUX"),
        (RogTab::Fans, "[F3] Curvas Fan"),
    ];
    let mut tab_spans = vec![Span::raw(" ")];
    for (t, lbl) in tabs {
        if t == app.rog.tab {
            tab_spans.push(Span::styled(
                format!(" > {lbl} "),
                Style::default()
                    .bg(theme.highlight_bg)
                    .fg(theme.primary)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            tab_spans.push(Span::styled(format!("   {lbl} "), Style::default().fg(theme.muted)));
        }
        tab_spans.push(Span::raw("  "));
    }
    let prof = app.hardware.asus_profile.as_deref().unwrap_or("—");
    tab_spans.push(Span::styled(
        format!("│  Perfil: {prof}  (1:Quiet · 2:Balanced · 3:Perf)"),
        Style::default().fg(theme.accent),
    ));
    f.render_widget(Paragraph::new(Line::from(tab_spans)), tab_inner);

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(60), Constraint::Length(1), Constraint::Percentage(40)])
        .split(vchunks[1]);

    match app.rog.tab {
        RogTab::Aura => {
            let left_block = Block::default()
                .borders(Borders::ALL)
                .border_type(border_kind(theme, false))
                .border_style(Style::default().fg(theme.primary))
                .title(Span::styled(
                    " AURA HID 0x5a/0x5d & LAMPARRAY 0x59 ",
                    Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
                ))
                .title_top(
                    Line::from(Span::styled(
                        " ←/→: adjust (Shift fast) · s: save · w: 8-LEDs ",
                        Style::default().fg(theme.muted),
                    ))
                    .right_aligned(),
                );
            let inner = left_block.inner(cols[0]);
            f.render_widget(left_block, cols[0]);

            let target_str = match app.rog.aura_target {
                AuraTarget::Global => "Global Aura (0x5d)".to_string(),
                AuraTarget::Led(i) => format!("LED #{i} (LampArray 0x59)"),
            };
            let [r, g, b] = app.rog.current_rgb();
            let qname = ROG_QUICK_COLORS[app.rog.quick_color_idx].0;
            let slot = app.rog.preset_slot_idx;
            let slot_state = match &app.rog.presets[slot] {
                Some(p) => format!("Slot {} ({} {})", slot + 1, p.kind, p.color),
                None => format!("Slot {} (vacío)", slot + 1),
            };

            let rows: [(&str, String, &str); 10] = [
                ("Brillo Teclado", format!("◀ {}/3 ▶", app.rog.kbd_brightness), "HID 0x5a (0..3)"),
                ("Target RGB", format!("◀ {target_str} ▶"), "Global o LED 0..7"),
                ("Canal Rojo (R)", format!("{} {:>3}", make_bar(r as f64 / 255.0, 14), r), "←/→ (Shift ±16)"),
                ("Canal Verde (G)", format!("{} {:>3}", make_bar(g as f64 / 255.0, 14), g), "←/→ (Shift ±16)"),
                ("Canal Azul (B)", format!("{} {:>3}", make_bar(b as f64 / 255.0, 14), b), "←/→ (Shift ±16)"),
                ("Modo Aura", format!("◀ {} ▶", ROG_AURA_MODES[app.rog.mode_idx]), "static/breathe/cycle/wave/pulse"),
                ("Velocidad", format!("◀ {} ▶", ROG_AURA_SPEEDS[app.rog.speed_idx]), "low / med / high"),
                ("Zona Aura", format!("◀ {} ▶", ROG_AURA_ZONES[app.rog.zone_idx]), "all / key1..4 / lightbar"),
                ("Color Rápido", format!("◀ {qname} ▶"), "Aplica al target"),
                ("Preset RGB", format!("◀ {slot_state} ▶"), "Enter load · [s] save"),
            ];

            let mut lines = vec![Line::raw("")];
            for (idx, (label, val, hint)) in rows.iter().enumerate() {
                let is_sel = idx == app.item_idx;
                let row_y = inner.y + 1 + idx as u16;
                if row_y < inner.y + inner.height {
                    app.hits.list_rows.push((Rect::new(inner.x, row_y, inner.width, 1), idx));
                }
                let base = if is_sel {
                    Style::default().bg(theme.highlight_bg)
                } else {
                    Style::default()
                };
                lines.push(Line::from(vec![
                    Span::styled(if is_sel { " > " } else { "   " }, base.fg(theme.accent).add_modifier(Modifier::BOLD)),
                    Span::styled(format!("{label:<17} "), base.add_modifier(Modifier::BOLD)),
                    Span::styled(format!("{val:<26} "), base.fg(theme.primary).add_modifier(Modifier::BOLD)),
                    Span::styled(*hint, base.fg(theme.muted)),
                ]));
            }
            f.render_widget(Paragraph::new(lines), inner);

            // Right: Live TrueColor swatch + 8-LED strip preview + shared presets status
            let info_block = Block::default()
                .borders(Borders::ALL)
                .border_type(border_kind(theme, false))
                .border_style(Style::default().fg(theme.accent))
                .title(Span::styled(
                    " LIVE TRUECOLOR & 8 LEDS ",
                    Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
                ));
            let info_inner = info_block.inner(cols[2]);
            f.render_widget(info_block, cols[2]);

            let mut led_spans = vec![Span::raw("   ")];
            for (i, &[lr, lg, lb]) in app.rog.led_rgb.iter().enumerate() {
                let is_cur = app.rog.aura_target == AuraTarget::Led(i);
                let marker = if is_cur { "██" } else { "▓▓" };
                led_spans.push(Span::styled(marker, Style::default().fg(Color::Rgb(lr, lg, lb))));
                led_spans.push(Span::raw(" "));
            }
            let mut r_lines = vec![
                Line::raw(""),
                Line::from(vec![
                    Span::styled("   Color Activo  ", Style::default().fg(theme.muted)),
                    Span::styled("██████", Style::default().fg(Color::Rgb(r, g, b))),
                    Span::styled(format!("  #{r:02x}{g:02x}{b:02x}"), Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)),
                ]),
                Line::raw(""),
                Line::from(Span::styled("   Tira 8 LEDs (LampArray 0x59):", Style::default().fg(theme.muted))),
                Line::from(led_spans),
                Line::from(Span::styled("    0  1  2  3  4  5  6  7", Style::default().fg(theme.muted))),
                Line::raw(""),
                Line::from(Span::styled("   Presets (~/.config/rog-g614/):", Style::default().fg(theme.primary).add_modifier(Modifier::BOLD))),
            ];
            for (i, slot_opt) in app.rog.presets.iter().enumerate() {
                let desc = match slot_opt {
                    Some(p) => format!("{} · {} ({})", p.kind, p.color, p.mode),
                    None => "(vacío)".to_string(),
                };
                r_lines.push(Line::from(vec![
                    Span::styled(format!("   [{}] ", i + 1), Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
                    Span::styled(desc, Style::default()),
                ]));
            }
            f.render_widget(Paragraph::new(r_lines), info_inner);
        }
        RogTab::Power => {
            let left_block = Block::default()
                .borders(Borders::ALL)
                .border_type(border_kind(theme, false))
                .border_style(Style::default().fg(theme.primary))
                .title(Span::styled(
                    " ASUS ARMOURY POWER & GPU MUX ",
                    Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
                ))
                .title_top(
                    Line::from(Span::styled(
                        " ←/→: change · Enter: apply/toggle ",
                        Style::default().fg(theme.muted),
                    ))
                    .right_aligned(),
                );
            let inner = left_block.inner(cols[0]);
            f.render_widget(left_block, cols[0]);

            let mut lines = vec![Line::raw("")];
            let n_sl = app.rog.sliders.len();
            for (idx, sl) in app.rog.sliders.iter().enumerate() {
                let is_sel = idx == app.item_idx;
                let row_y = inner.y + 1 + idx as u16;
                if row_y < inner.y + inner.height {
                    app.hits.list_rows.push((Rect::new(inner.x, row_y, inner.width, 1), idx));
                }
                let base = if is_sel { Style::default().bg(theme.highlight_bg) } else { Style::default() };
                let ratio = ((sl.value - sl.min) as f64 / (sl.max - sl.min).max(1) as f64).clamp(0.0, 1.0);
                let val_str = format!("{} {:>3}{}", make_bar(ratio, 14), sl.value, sl.unit);
                let bounds = format!("[{}..{}{}]", sl.min, sl.max, sl.unit);
                lines.push(Line::from(vec![
                    Span::styled(if is_sel { " > " } else { "   " }, base.fg(theme.accent).add_modifier(Modifier::BOLD)),
                    Span::styled(format!("{:<18} ", sl.label), base.add_modifier(Modifier::BOLD)),
                    Span::styled(format!("{val_str:<22} "), base.fg(theme.primary).add_modifier(Modifier::BOLD)),
                    Span::styled(bounds, base.fg(theme.muted)),
                ]));
            }
            let toggles: [(&str, String, &str); 3] = [
                ("Panel Overdrive", if app.rog.panel_overdrive { "● ON".into() } else { "○ OFF".into() }, "Reduce ghosting (3ms)"),
                ("Boot Sound", if app.rog.boot_sound { "● ON".into() } else { "○ OFF".into() }, "Sonido POST ASUS"),
                (
                    "GPU MUX Mode",
                    if app.rog.gpu_mux_hybrid { "◀ Hybrid (Optimus) ▶".into() } else { "◀ Dedicated (dGPU) ▶".into() },
                    "Requiere reinicio",
                ),
            ];
            for (off, (label, val, hint)) in toggles.iter().enumerate() {
                let idx = n_sl + off;
                let is_sel = idx == app.item_idx;
                let row_y = inner.y + 1 + idx as u16;
                if row_y < inner.y + inner.height {
                    app.hits.list_rows.push((Rect::new(inner.x, row_y, inner.width, 1), idx));
                }
                let base = if is_sel { Style::default().bg(theme.highlight_bg) } else { Style::default() };
                lines.push(Line::from(vec![
                    Span::styled(if is_sel { " > " } else { "   " }, base.fg(theme.accent).add_modifier(Modifier::BOLD)),
                    Span::styled(format!("{label:<18} "), base.add_modifier(Modifier::BOLD)),
                    Span::styled(format!("{val:<22} "), base.fg(theme.primary).add_modifier(Modifier::BOLD)),
                    Span::styled(*hint, base.fg(theme.muted)),
                ]));
            }
            f.render_widget(Paragraph::new(lines), inner);

            let info_block = Block::default()
                .borders(Borders::ALL)
                .border_type(border_kind(theme, false))
                .border_style(Style::default().fg(theme.accent))
                .title(Span::styled(
                    " ARMOURY STATUS ",
                    Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
                ));
            let info_inner = info_block.inner(cols[2]);
            f.render_widget(info_block, cols[2]);
            let mut r_lines = vec![
                Line::raw(""),
                Line::from(vec![
                    Span::styled("   Socket   ", Style::default().fg(theme.muted)),
                    Span::styled("/run/rog-g614d.sock", Style::default().fg(theme.primary)),
                ]),
                Line::from(vec![
                    Span::styled("   Sin sudo ", Style::default().fg(theme.muted)),
                    Span::styled("● Escritura vía daemon", Style::default().fg(theme.ok)),
                ]),
            ];
            if app.rog.pending_reboot {
                r_lines.push(Line::raw(""));
                r_lines.push(Line::from(Span::styled(
                    "   [!] CAMBIO PENDIENTE DE REINICIO (MUX)",
                    Style::default().fg(theme.err).add_modifier(Modifier::BOLD),
                )));
            }
            f.render_widget(Paragraph::new(r_lines), info_inner);
        }
        RogTab::Fans => {
            let (ch_id, ch_label) = ROG_FAN_CHANNELS[app.rog.fan_channel_idx.min(2)];
            let left_block = Block::default()
                .borders(Borders::ALL)
                .border_type(border_kind(theme, false))
                .border_style(Style::default().fg(theme.primary))
                .title(Span::styled(
                    format!(" CURVA VENTILADOR · {ch_label} ({ch_id}) "),
                    Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
                ))
                .title_top(
                    Line::from(Span::styled(
                        " ←/→: ±5% · f: fan · Enter: aplicar · a: Auto ",
                        Style::default().fg(theme.muted),
                    ))
                    .right_aligned(),
                );
            let inner = left_block.inner(cols[0]);
            f.render_widget(left_block, cols[0]);

            let mut lines = vec![Line::raw("")];
            for (idx, &(temp, pct)) in app.rog.fan_points.iter().enumerate() {
                let is_sel = idx == app.item_idx;
                let row_y = inner.y + 1 + idx as u16;
                if row_y < inner.y + inner.height {
                    app.hits.list_rows.push((Rect::new(inner.x, row_y, inner.width, 1), idx));
                }
                let base = if is_sel { Style::default().bg(theme.highlight_bg) } else { Style::default() };
                lines.push(Line::from(vec![
                    Span::styled(if is_sel { " > " } else { "   " }, base.fg(theme.accent).add_modifier(Modifier::BOLD)),
                    Span::styled(format!("Punto {}  {:>3}°C   ", idx + 1, temp), base.add_modifier(Modifier::BOLD)),
                    Span::styled(format!("{} {:>3}%", make_bar(pct as f64 / 100.0, 18), pct), base.fg(theme.primary).add_modifier(Modifier::BOLD)),
                ]));
            }
            f.render_widget(Paragraph::new(lines), inner);

            // Right: Live Braille curve chart + real RPMs
            let chart_block = Block::default()
                .borders(Borders::ALL)
                .border_type(border_kind(theme, false))
                .border_style(Style::default().fg(theme.accent))
                .title(Span::styled(
                    " GRÁFICA BRAILLE & RPMS ",
                    Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
                ));
            let c_inner = chart_block.inner(cols[2]);
            f.render_widget(chart_block, cols[2]);

            let cw = (c_inner.width as usize).saturating_sub(7).clamp(12, 34);
            let chart = render_fan_curve_braille(&app.rog.fan_points, cw, 6);
            let mut c_lines = vec![Line::raw("")];
            for (i, row) in chart.iter().enumerate() {
                let y_lbl = match i {
                    0 => "100%",
                    3 => " 50%",
                    5 => "  0%",
                    _ => "    ",
                };
                c_lines.push(Line::from(vec![
                    Span::styled(format!(" {y_lbl} "), Style::default().fg(theme.muted)),
                    Span::styled(row.clone(), Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)),
                ]));
            }
            c_lines.push(Line::from(Span::styled(
                format!("      25°C{}100°C", " ".repeat(cw.saturating_sub(9))),
                Style::default().fg(theme.muted),
            )));
            if !app.hardware.fans.is_empty() {
                c_lines.push(Line::raw(""));
                for fan in &app.hardware.fans {
                    c_lines.push(Line::from(vec![
                        Span::styled(format!("   {:<9} ", fan.label), Style::default().fg(theme.accent)),
                        Span::styled(format!("{:>4} RPM", fan.rpm), Style::default().fg(theme.fg).add_modifier(Modifier::BOLD)),
                    ]));
                }
            }
            f.render_widget(Paragraph::new(c_lines), c_inner);
        }
    }
}

fn render_album_art_lines(art: &AlbumArt, target_w: usize, target_h_rows: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::with_capacity(target_h_rows);
    let target_px_h = target_h_rows * 2;
    if art.width == 0 || art.height == 0 || art.pixels.is_empty() {
        return lines;
    }
    for row in 0..target_h_rows {
        let top_y = ((row * 2) * art.height / target_px_h).min(art.height - 1);
        let bot_y = ((row * 2 + 1) * art.height / target_px_h).min(art.height - 1);
        let mut spans = Vec::with_capacity(target_w);
        for col in 0..target_w {
            let x = (col * art.width / target_w).min(art.width - 1);
            let (tr, tg, tb) = art.pixels[top_y * art.width + x];
            let (br, bg, bb) = art.pixels[bot_y * art.width + x];
            spans.push(Span::styled(
                "▀",
                Style::default()
                    .fg(Color::Rgb(tr, tg, tb))
                    .bg(Color::Rgb(br, bg, bb)),
            ));
        }
        lines.push(Line::from(spans));
    }
    lines
}

fn render_home_media_bar(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState) {
    let theme = app.theme();
    app.hits.home_media_box = Some(area);

    let is_active = app.media.source != MediaSource::None;
    let is_playing = app.media.status == "Playing";
    let border_col = if is_playing { theme.accent } else { theme.muted };
    let src_tag = match app.media.source {
        MediaSource::PearApi => "Pear Desktop API",
        MediaSource::Mpris => app.media.player_label.as_str(),
        MediaSource::None => "Idle",
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, false))
        .border_style(Style::default().fg(border_col))
        .title(Span::styled(
            format!(" [5] MEDIA PLAYER · {src_tag} "),
            Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
        ))
        .title_top(
            Line::from(Span::styled(
                " [5]/Click: open · [p] >|| · [ |< · ] >| ",
                Style::default().fg(theme.muted),
            ))
            .right_aligned(),
        );
    let inner = block.inner(area);
    f.render_widget(block, area);

    if inner.height == 0 || inner.width < 20 {
        return;
    }

    let has_art = app.media.art.is_some() && inner.height >= 3 && inner.width >= 40;
    let text_area = if has_art {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(1), Constraint::Length(6), Constraint::Length(2), Constraint::Min(10)])
            .split(inner);
        if let Some(art) = &app.media.art {
            let art_lines = render_album_art_lines(art, 6, 3);
            f.render_widget(Paragraph::new(art_lines), cols[1]);
        }
        cols[3]
    } else {
        inner
    };

    let (icon, st_col) = match app.media.status.as_str() {
        "Playing" => ("▶", theme.ok),
        "Paused" => ("||", theme.warn),
        _ => ("■", theme.muted),
    };
    let track_line = if is_active {
        let title = if app.media.title.is_empty() {
            "(sin título)"
        } else {
            app.media.title.as_str()
        };
        let mut spans = vec![
            Span::styled(format!(" {icon} "), Style::default().fg(st_col).add_modifier(Modifier::BOLD)),
            Span::styled(title, Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)),
        ];
        if !app.media.artist.is_empty() {
            spans.push(Span::styled(" — ", Style::default().fg(theme.muted)));
            spans.push(Span::styled(app.media.artist.as_str(), Style::default().fg(theme.accent)));
        }
        if !app.media.album.is_empty() {
            spans.push(Span::styled(format!("  ({})", app.media.album), Style::default().fg(theme.muted)));
        }
        Line::from(spans)
    } else {
        Line::from(vec![
            Span::styled(" ■ ", Style::default().fg(theme.muted)),
            Span::styled(
                "Sin reproducción activa · Presiona [5] para abrir Media Player o lanzar Pear Desktop",
                Style::default().fg(theme.muted),
            ),
        ])
    };

    let pos_sec = app.live_media_position();
    let dur_sec = app.media.duration_sec;
    let bar_w = (text_area.width as usize).saturating_sub(36).clamp(10, 32);
    let progress_line = match (pos_sec, dur_sec) {
        (Some(p), Some(d)) if d > 0 => {
            let ratio = (p as f64 / d as f64).clamp(0.0, 1.0);
            let filled = (ratio * bar_w as f64).round() as usize;
            let bar = format!(
                "{}{}",
                "━".repeat(filled.min(bar_w)),
                "─".repeat(bar_w.saturating_sub(filled))
            );
            Line::from(vec![
                Span::styled(format!(" {} ", format_duration_mmss(p)), Style::default().fg(theme.fg)),
                Span::styled(bar, Style::default().fg(theme.accent)),
                Span::styled(format!(" {}   ", format_duration_mmss(d)), Style::default().fg(theme.muted)),
                Span::styled("[|<] [>||] [[]] [>|]", Style::default().fg(theme.primary)),
            ])
        }
        _ if is_active => Line::from(vec![
            Span::styled(" |< Prev  ", Style::default().fg(theme.muted)),
            Span::styled(
                if is_playing { "|| Pause" } else { "> Play " },
                Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
            ),
            Span::styled("  [] Stop  >| Next", Style::default().fg(theme.muted)),
            Span::styled("   (stream / sin duración reportada)", Style::default().fg(theme.muted)),
        ]),
        _ => Line::from(Span::styled(
            " |<  >||  []  >|   ·   Compatible con Pear Desktop (API/MPRIS), Zen, Spotify, VLC & mpv",
            Style::default().fg(theme.muted),
        )),
    };

    let mut lines = vec![track_line, progress_line];
    if text_area.height >= 3 {
        lines.insert(0, Line::raw(""));
    }
    f.render_widget(Paragraph::new(lines), text_area);
}

fn render_desktop_audio_view(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState) {
    let theme = app.theme();
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, false))
        .border_style(Style::default().fg(theme.warn))
        .title(Span::styled(
            " AUDIO (PIPEWIRE) ",
            Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
        ))
        .title_top(
            Line::from(Span::styled(
                " ←/→: vol/sink · Enter/m: mute · Esc: back ",
                Style::default().fg(theme.muted),
            ))
            .right_aligned(),
        );
    let inner = block.inner(area);
    f.render_widget(block, area);

    let vol = app.desktop.volume_pct.unwrap_or(0);
    let vol_val = format!(
        "{} {:>3}%{}",
        make_bar(vol as f64 / 100.0, 18),
        vol,
        if app.desktop.muted { " [MUTED]" } else { "" }
    );
    let sink = app
        .desktop
        .default_sink_name
        .as_deref()
        .unwrap_or("Default Sink");

    let items: [(&str, String, &str); 2] = [
        ("Volume (PipeWire)", vol_val, "←/→ ±5% · Enter/m mute"),
        ("Audio Output Sink", format!("◀ {sink} ▶"), "←/→/Enter cycle sink"),
    ];

    let mut lines = vec![Line::raw("")];
    for (idx, (label, val, hint)) in items.iter().enumerate() {
        let is_sel = idx == app.item_idx;
        let row_y = inner.y + 1 + idx as u16;
        if row_y < inner.y + inner.height {
            app.hits.list_rows.push((Rect::new(inner.x, row_y, inner.width, 1), idx));
        }
        let base = if is_sel {
            Style::default().bg(theme.highlight_bg)
        } else {
            Style::default()
        };
        lines.push(Line::from(vec![
            Span::styled(
                if is_sel { " > " } else { "   " },
                base.fg(theme.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("{label:<20} "), base.add_modifier(Modifier::BOLD)),
            Span::styled(format!("{val:<36} "), base.fg(theme.primary)),
            Span::styled(*hint, base.fg(theme.muted)),
        ]));
    }
    if app.desktop.sinks.len() > 1 {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            format!("   Detected PipeWire sinks: {}", app.desktop.sinks.len()),
            Style::default().fg(theme.muted),
        )));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn render_desktop_media_view(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState) {
    let theme = app.theme();
    let outer = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, true))
        .border_style(Style::default().fg(theme.accent))
        .title(Span::styled(
            " MEDIA PLAYER ",
            Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
        ))
        .title_top(
            Line::from(Span::styled(
                " p: play/pause · s: stop · [/]: track · ←/→: seek ±10s · Tab: player · o: Pear · Esc: back ",
                Style::default().fg(theme.muted),
            ))
            .right_aligned(),
        );
    let inner = outer.inner(area);
    f.render_widget(outer, area);

    // Dynamic square Cover Art box (exact fit: art_cols = art_rows * 2, centered vertically)
    let max_art_rows = inner.height.saturating_sub(2).min(20);
    let max_art_rows_by_w = inner.width.saturating_sub(44) / 2;
    let art_rows = max_art_rows.min(max_art_rows_by_w).max(6);
    let art_cols = art_rows * 2;
    let box_w = art_cols + 2;
    let box_h = art_rows + 2;

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(box_w),
            Constraint::Length(2),
            Constraint::Min(36),
        ])
        .split(inner);

    let top_pad = inner.height.saturating_sub(box_h) / 2;
    let art_rect = Rect::new(cols[1].x, cols[1].y + top_pad, box_w, box_h);
    let art_block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, false))
        .border_style(Style::default().fg(theme.primary))
        .title(Span::styled(
            " COVER ART ",
            Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
        ));
    let art_inner = art_block.inner(art_rect);
    f.render_widget(art_block, art_rect);

    if let Some(art) = &app.media.art {
        let w = art_inner.width as usize;
        let h = art_inner.height as usize;
        let art_lines = render_album_art_lines(art, w, h);
        f.render_widget(Paragraph::new(art_lines), art_inner);
    } else {
        let pad_top = (art_inner.height as usize).saturating_sub(11) / 2;
        let pad_left = " ".repeat((art_inner.width as usize).saturating_sub(24) / 2);
        let mut vinyl: Vec<Line<'_>> = (0..pad_top).map(|_| Line::raw("")).collect();
        vinyl.extend([
            Line::from(Span::styled(format!("{pad_left}       ▄▄▄▄▄▄▄▄▄▄       "), Style::default().fg(theme.accent))),
            Line::from(Span::styled(format!("{pad_left}     ▄█▀▀      ▀▀█▄     "), Style::default().fg(theme.accent))),
            Line::from(Span::styled(format!("{pad_left}    █▀   ▄▄▄▄▄▄   ▀█    "), Style::default().fg(theme.primary))),
            Line::from(Span::styled(format!("{pad_left}   █▌   █▀ == ▀█   ▐█   "), Style::default().fg(theme.primary))),
            Line::from(Span::styled(format!("{pad_left}   █▌   █▄    ▄█   ▐█   "), Style::default().fg(theme.primary))),
            Line::from(Span::styled(format!("{pad_left}    █▄   ▀▀▀▀▀▀   ▄█    "), Style::default().fg(theme.primary))),
            Line::from(Span::styled(format!("{pad_left}     ▀█▄▄      ▄▄█▀     "), Style::default().fg(theme.accent))),
            Line::from(Span::styled(format!("{pad_left}       ▀▀▀▀▀▀▀▀▀▀       "), Style::default().fg(theme.accent))),
            Line::raw(""),
            Line::from(Span::styled(format!("{pad_left}      No cover art      "), Style::default().fg(theme.muted))),
        ]);
        f.render_widget(Paragraph::new(vinyl), art_inner);
    }

    // Right: Track metadata + live progress bar + phone-style transport controls
    let r = cols[3];
    let is_active = app.media.source != MediaSource::None;
    let is_playing = app.media.status == "Playing";
    let (status_badge, status_col) = match app.media.status.as_str() {
        "Playing" => ("● PLAYING", theme.ok),
        "Paused" => ("|| PAUSED", theme.warn),
        "Stopped" => ("■ STOPPED", theme.muted),
        _ => ("○ IDLE", theme.muted),
    };
    let source_label = match app.media.source {
        MediaSource::PearApi => "Pear Desktop (API)".to_string(),
        MediaSource::Mpris => format!("{} (MPRIS)", app.media.player_label),
        MediaSource::None => "No player".to_string(),
    };

    let title_str = if !is_active {
        "Nada reproduciéndose"
    } else if app.media.title.is_empty() {
        "(sin título)"
    } else {
        app.media.title.as_str()
    };
    let artist_str = if !is_active {
        "Abre Pear Desktop, Zen Browser, Spotify o cualquier reproductor"
    } else if app.media.artist.is_empty() {
        "—"
    } else {
        app.media.artist.as_str()
    };
    let album_str = if app.media.album.is_empty() {
        "—"
    } else {
        app.media.album.as_str()
    };

    let pos_sec = app.live_media_position();
    let dur_sec = app.media.duration_sec;
    let bar_w = (r.width as usize).saturating_sub(20).clamp(14, 42);
    let progress_line = match (pos_sec, dur_sec) {
        (Some(p), Some(d)) if d > 0 => {
            let ratio = (p as f64 / d as f64).clamp(0.0, 1.0);
            let filled = (ratio * bar_w as f64).round() as usize;
            let bar = format!(
                "{}●{}",
                "━".repeat(filled.min(bar_w)),
                "─".repeat(bar_w.saturating_sub(filled))
            );
            Line::from(vec![
                Span::styled(format!(" {}  ", format_duration_mmss(p)), Style::default().fg(theme.fg).add_modifier(Modifier::BOLD)),
                Span::styled(bar, Style::default().fg(theme.primary)),
                Span::styled(format!("  {}", format_duration_mmss(d)), Style::default().fg(theme.muted)),
            ])
        }
        (Some(p), None) if is_active => Line::from(vec![
            Span::styled(format!(" {}  ", format_duration_mmss(p)), Style::default().fg(theme.fg).add_modifier(Modifier::BOLD)),
            Span::styled("─".repeat(bar_w), Style::default().fg(theme.muted)),
            Span::styled("  LIVE", Style::default().fg(theme.accent)),
        ]),
        _ => Line::from(vec![
            Span::styled(" 00:00  ", Style::default().fg(theme.muted)),
            Span::styled("─".repeat(bar_w), Style::default().fg(theme.muted)),
            Span::styled("  --:--", Style::default().fg(theme.muted)),
        ]),
    };

    let mut lines: Vec<Line<'_>> = vec![
        Line::from(vec![
            Span::styled(format!(" {status_badge} "), Style::default().fg(status_col).add_modifier(Modifier::BOLD)),
            Span::styled(format!("  ·  {source_label}"), Style::default().fg(theme.muted)),
        ]),
        Line::raw(""),
        Line::from(vec![
            Span::styled(" > ", Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)),
            Span::styled(title_str, Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)),
        ]),
        Line::from(vec![
            Span::styled("   ", Style::default()),
            Span::styled(artist_str, Style::default().fg(theme.accent)),
        ]),
        Line::from(vec![
            Span::styled("   Album: ", Style::default().fg(theme.muted)),
            Span::styled(album_str, Style::default().fg(theme.fg)),
        ]),
        Line::raw(""),
        progress_line,
        Line::raw(""),
    ];

    let play_label = if is_playing { "|| Pause" } else { ">  Play / Continue" };
    let players_count = app.media.available_players.len();
    let switch_val = match &app.preferred_media_bus {
        Some(_) => format!("Pinned ({players_count} MPRIS)"),
        None => format!("Auto ({players_count} MPRIS)"),
    };
    let pear_hint = if app.media.pear_installed {
        "Enter / [o] launch pear-desktop"
    } else {
        "pear-desktop not found in PATH"
    };

    let controls: [(&str, String, &str); 7] = [
        ("|< Previous Track", "Jump back".into(), "Enter / ["),
        (play_label, app.media.status.clone(), "Enter / [p]"),
        ("[] Stop Playback", "Stop / Pause".into(), "Enter / [s]"),
        (">| Next Track", "Skip forward".into(), "Enter / ]"),
        ("<</>> Seek ±10s", "← -10s  ·  → +10s".into(), "←/→ / Enter +10s"),
        ("<> Switch Player", switch_val, "Tab / ←/→ / Enter"),
        ("Open Pear Desktop", "YouTube Music app".into(), pear_hint),
    ];

    let header_rows = lines.len() as u16;
    for (idx, (label, val, hint)) in controls.iter().enumerate() {
        let is_sel = idx == app.item_idx;
        let row_y = r.y + header_rows + idx as u16;
        if row_y < r.y + r.height {
            app.hits.list_rows.push((Rect::new(r.x, row_y, r.width, 1), idx));
        }
        let base = if is_sel {
            Style::default().bg(theme.highlight_bg)
        } else {
            Style::default()
        };
        lines.push(Line::from(vec![
            Span::styled(
                if is_sel { " > " } else { "   " },
                base.fg(theme.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("{label:<22} "), base.add_modifier(Modifier::BOLD)),
            Span::styled(format!("{val:<20} "), base.fg(theme.primary)),
            Span::styled(*hint, base.fg(theme.muted)),
        ]));
    }

    if app.media.source != MediaSource::PearApi && app.media.pear_installed {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            " Tip: en Pear Desktop activa el plugin 'API Server' (puerto 26538) para duración exacta y carátula directa.",
            Style::default().fg(theme.muted),
        )));
    }
    f.render_widget(Paragraph::new(lines), r);
}

fn render_desktop_display_view(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState) {
    let theme = app.theme();
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, false))
        .border_style(Style::default().fg(theme.primary))
        .title(Span::styled(
            " PANTALLA & REFRESH RATE ",
            Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
        ))
        .title_top(
            Line::from(Span::styled(
                " ←/→: adjust · Enter: step · Esc: back ",
                Style::default().fg(theme.muted),
            ))
            .right_aligned(),
        );
    let inner = block.inner(area);
    f.render_widget(block, area);

    let br = app.desktop.brightness_pct.unwrap_or(0);
    let br_val = format!("{} {:>3}%", make_bar(br as f64 / 100.0, 18), br);

    let mut items: Vec<(String, String, String)> = vec![(
        "Screen Brightness".into(),
        br_val,
        "←/→ ±5% · Enter +10%".into(),
    )];
    for disp in &app.desktop.displays {
        items.push((
            format!("Display {}", disp.name),
            format!("◀ {} ▶", disp.active_label),
            format!("←/→/Enter Hz ({} modes)", disp.modes.len()),
        ));
    }

    let mut lines = vec![Line::raw("")];
    for (idx, (label, val, hint)) in items.iter().enumerate() {
        let is_sel = idx == app.item_idx;
        let row_y = inner.y + 1 + idx as u16;
        if row_y < inner.y + inner.height {
            app.hits.list_rows.push((Rect::new(inner.x, row_y, inner.width, 1), idx));
        }
        let base = if is_sel {
            Style::default().bg(theme.highlight_bg)
        } else {
            Style::default()
        };
        lines.push(Line::from(vec![
            Span::styled(
                if is_sel { " > " } else { "   " },
                base.fg(theme.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("{label:<20} "), base.add_modifier(Modifier::BOLD)),
            Span::styled(format!("{val:<36} "), base.fg(theme.primary)),
            Span::styled(hint.as_str(), base.fg(theme.muted)),
        ]));
    }
    if app.desktop.displays.is_empty() {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            "   No active KDE Wayland outputs reported by kscreen-doctor.",
            Style::default().fg(theme.muted),
        )));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn render_desktop_net_view(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState) {
    let theme = app.theme();
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, false))
        .border_style(Style::default().fg(theme.accent))
        .title(Span::styled(
            " CONECTIVIDAD ",
            Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
        ))
        .title_top(
            Line::from(Span::styled(
                " Enter: toggle · Esc: back ",
                Style::default().fg(theme.muted),
            ))
            .right_aligned(),
        );
    let inner = block.inner(area);
    f.render_widget(block, area);

    let wifi_val = match (app.desktop.wifi_enabled, &app.desktop.wifi_ssid, app.desktop.wifi_signal) {
        (Some(true), Some(ssid), Some(sig)) => format!("● ON  ({ssid} · {sig}%)"),
        (Some(true), Some(ssid), None) => format!("● ON  ({ssid})"),
        (Some(true), None, _) => "● ON  (disconnected)".to_string(),
        (Some(false), _, _) => "○ OFF".to_string(),
        _ => "— unavailable".to_string(),
    };
    let bt_val = match app.desktop.bt_powered {
        Some(true) => "● ON",
        Some(false) => "○ OFF",
        None => "— unavailable",
    };
    let ts_val = match (app.desktop.tailscale_online, &app.desktop.tailscale_ip) {
        (Some(true), Some(ip)) => format!("● CONNECTED ({ip})"),
        (Some(true), None) => "● CONNECTED".to_string(),
        (Some(false), _) => "○ DISCONNECTED".to_string(),
        _ => "— unavailable".to_string(),
    };

    let mut items: Vec<(String, String, String)> = vec![
        ("Wi-Fi Radio".into(), wifi_val, "Enter toggle (nmcli)".into()),
        ("Bluetooth".into(), bt_val.to_string(), "Enter toggle (bluetoothctl)".into()),
        ("Tailscale VPN".into(), ts_val, "Enter up/down (tailscale)".into()),
    ];
    for dev in &app.desktop.bt_devices {
        let st = if dev.connected {
            format!("● CONNECTED ({})", dev.mac)
        } else {
            format!("○ PAIRED    ({})", dev.mac)
        };
        items.push((
            format!("BT · {}", dev.name),
            st,
            if dev.connected { "Enter disconnect".into() } else { "Enter connect".into() },
        ));
    }

    let mut lines = vec![Line::raw("")];
    for (idx, (label, val, hint)) in items.iter().enumerate() {
        let is_sel = idx == app.item_idx;
        let row_y = inner.y + 1 + idx as u16;
        if row_y < inner.y + inner.height {
            app.hits.list_rows.push((Rect::new(inner.x, row_y, inner.width, 1), idx));
        }
        let base = if is_sel {
            Style::default().bg(theme.highlight_bg)
        } else {
            Style::default()
        };
        lines.push(Line::from(vec![
            Span::styled(if is_sel { " > " } else { "   " }, base.fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{label:<20} "), base.add_modifier(Modifier::BOLD)),
            Span::styled(format!("{val:<36} "), base.fg(theme.primary)),
            Span::styled(hint.as_str(), base.fg(theme.muted)),
        ]));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn render_radar_view(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState) {
    let theme = app.theme();
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(44), Constraint::Length(1), Constraint::Percentage(56)])
        .split(area);

    // Left: Disks + Net
    let left_block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, false))
        .border_style(Style::default().fg(theme.muted))
        .title(Span::styled(" DISKS & NETWORK ", Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)));
    let l_inner = left_block.inner(cols[0]);
    f.render_widget(left_block, cols[0]);

    let mut l_lines = vec![Line::raw("")];
    for d in &app.radar.disks {
        let r = d.pct as f64 / 100.0;
        l_lines.push(Line::from(vec![
            Span::styled(format!(" {:<10} ", d.mount), Style::default().add_modifier(Modifier::BOLD)),
            Span::styled(make_bar(r, 12), Style::default().fg(usage_color(r, theme))),
            Span::raw(format!(" {:>3}% ({}/{}G)", d.pct, d.used_gb, d.total_gb)),
        ]));
    }
    l_lines.push(Line::raw(""));
    l_lines.push(Line::from(vec![
        Span::styled(" NET RX/TX  ", Style::default().fg(theme.muted)),
        Span::styled(
            format!("↓{}  ↑{}", format_rate_kbps(app.radar.net.rx_kbps), format_rate_kbps(app.radar.net.tx_kbps)),
            Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
        ),
    ]));
    l_lines.push(Line::from(vec![
        Span::styled(" TRAFFIC    ", Style::default().fg(theme.muted)),
        Span::styled(make_sparkline(&app.net_hist, 22), Style::default().fg(theme.primary)),
    ]));
    f.render_widget(Paragraph::new(l_lines), l_inner);

    // Right: Top VRAM + RAM processes
    let right_block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, false))
        .border_style(Style::default().fg(theme.primary))
        .title(Span::styled(" TOP PROCESSES (VRAM & RAM) ", Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)))
        .title_top(Line::from(Span::styled(" x/Enter: kill · Esc: menu ", Style::default().fg(theme.muted))).right_aligned());
    let r_inner = right_block.inner(cols[2]);
    f.render_widget(right_block, cols[2]);

    let procs = app.radar_processes();
    let sel = app.item_idx.min(procs.len().saturating_sub(1));
    let mut r_lines = vec![Line::from(Span::styled(
        "   TYPE   PID      MEMORY     PROCESS",
        Style::default().fg(theme.muted).add_modifier(Modifier::BOLD),
    ))];
    for (idx, p) in procs.iter().enumerate() {
        let is_sel = idx == sel;
        let row_y = r_inner.y + 1 + idx as u16;
        if row_y < r_inner.y + r_inner.height {
            app.hits.list_rows.push((Rect::new(r_inner.x, row_y, r_inner.width, 1), idx));
        }
        let base = if is_sel {
            Style::default().bg(theme.highlight_bg)
        } else {
            Style::default()
        };
        let (tag, col) = if p.is_vram { ("VRAM", theme.err) } else { ("RAM ", theme.accent) };
        r_lines.push(Line::from(vec![
            Span::styled(if is_sel { " > " } else { "   " }, base.fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{tag}   "), base.fg(col).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{:<8} ", p.pid), base.fg(theme.muted)),
            Span::styled(format!("{:>6} MiB  ", p.mem_mb), base.add_modifier(Modifier::BOLD)),
            Span::styled(p.name.as_str(), base),
        ]));
    }
    if procs.is_empty() {
        r_lines.push(Line::from(Span::styled("   Sampling processes...", Style::default().fg(theme.muted))));
    }
    f.render_widget(Paragraph::new(r_lines), r_inner);
}

fn render_ports_view(f: &mut ratatui::Frame<'_>, area: Rect, app: &AppState) {
    let theme = app.theme();
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(46), Constraint::Length(1), Constraint::Percentage(54)])
        .split(area);

    let left = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(theme.primary))
        .title(Span::styled(" LISTENING TCP PORTS (ss) ", Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)));
    let l_inner = left.inner(cols[0]);
    f.render_widget(left, cols[0]);

    let mut l_lines = vec![Line::from(Span::styled(
        "  PORT     LOCAL ADDRESS",
        Style::default().fg(theme.muted).add_modifier(Modifier::BOLD),
    ))];
    for p in &app.radar.ports {
        l_lines.push(Line::from(vec![
            Span::styled(format!("  :{:<7} ", p.port), Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)),
            Span::styled(p.local_addr.as_str(), Style::default()),
        ]));
    }
    if app.radar.ports.is_empty() {
        l_lines.push(Line::from(Span::styled("  No listening ports sampled yet.", Style::default().fg(theme.muted))));
    }
    f.render_widget(Paragraph::new(l_lines), l_inner);

    let right = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(theme.accent))
        .title(Span::styled(" TAILSCALE MESH PEERS ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)))
        .title_top(Line::from(Span::styled(" r: refresh · Esc: back ", Style::default().fg(theme.muted))).right_aligned());
    let r_inner = right.inner(cols[2]);
    f.render_widget(right, cols[2]);

    let mut r_lines = vec![Line::from(Span::styled(
        "  ST  IP               HOST                  OS",
        Style::default().fg(theme.muted).add_modifier(Modifier::BOLD),
    ))];
    for peer in &app.radar.tailscale_peers {
        let (dot, col) = if peer.online { ("●", theme.ok) } else { ("○", theme.muted) };
        r_lines.push(Line::from(vec![
            Span::styled(format!("  {dot}   "), Style::default().fg(col).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{:<16} ", peer.ip), Style::default().fg(theme.primary)),
            Span::styled(format!("{:<21} ", peer.host.chars().take(20).collect::<String>()), Style::default().add_modifier(Modifier::BOLD)),
            Span::styled(peer.os.as_str(), Style::default().fg(theme.muted)),
        ]));
    }
    if app.radar.tailscale_peers.is_empty() {
        r_lines.push(Line::from(Span::styled("  Tailscale offline or no peers.", Style::default().fg(theme.muted))));
    }
    f.render_widget(Paragraph::new(r_lines), r_inner);
}

fn render_systemd_explorer_view(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState) {
    let theme = app.theme();
    let units = &app.systemd_units;
    let list_h = if app.show_logs && area.height >= 12 {
        (area.height / 2).max(6)
    } else {
        area.height
    };
    let (list_rect, log_rect) = if app.show_logs && area.height >= 12 {
        let sp = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(list_h), Constraint::Min(4)])
            .split(area);
        (sp[0], Some(sp[1]))
    } else {
        (area, None)
    };

    let failed_cnt = units.iter().filter(|u| u.is_failed()).count();
    let title = format!(" SYSTEMD EXPLORER (failed: {failed_cnt}) ");
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(if failed_cnt > 0 { theme.err } else { theme.primary }))
        .title(Span::styled(
            title,
            Style::default().fg(if failed_cnt > 0 { theme.err } else { theme.primary }).add_modifier(Modifier::BOLD),
        ))
        .title_top(Line::from(Span::styled(" Enter: restart · l: logs · Esc: back ", Style::default().fg(theme.muted))).right_aligned());
    let inner = block.inner(list_rect);
    f.render_widget(block, list_rect);

    let mut lines = vec![Line::from(Span::styled(
        "   SCOPE  STATE    UNIT                          DESCRIPTION",
        Style::default().fg(theme.muted).add_modifier(Modifier::BOLD),
    ))];
    let sel = app.item_idx.min(units.len().saturating_sub(1));
    let max_rows = inner.height.saturating_sub(1) as usize;
    let start = sel.saturating_sub(max_rows.saturating_sub(1));
    for (offset, u) in units.iter().skip(start).take(max_rows).enumerate() {
        let idx = start + offset;
        let is_sel = idx == sel;
        let row_y = inner.y + 1 + offset as u16;
        if row_y < inner.y + inner.height {
            app.hits.list_rows.push((Rect::new(inner.x, row_y, inner.width, 1), idx));
        }
        let base = if is_sel { Style::default().bg(theme.highlight_bg) } else { Style::default() };
        let st_col = if u.is_failed() { theme.err } else { theme.ok };
        let scope = if u.user_scope { "user " } else { "sys  " };
        lines.push(Line::from(vec![
            Span::styled(if is_sel { " > " } else { "   " }, base.fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{scope}  "), base.fg(theme.muted)),
            Span::styled(format!("{:<8} ", u.active), base.fg(st_col).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{:<29} ", u.name.chars().take(28).collect::<String>()), base.add_modifier(Modifier::BOLD)),
            Span::styled(u.description.as_str(), base.fg(theme.muted)),
        ]));
    }
    if units.is_empty() {
        lines.push(Line::from(Span::styled("   Sampling systemd units...", Style::default().fg(theme.muted))));
    }
    f.render_widget(Paragraph::new(lines), inner);

    if let (Some(l_rect), Some(u)) = (log_rect, units.get(sel)) {
        app.hits.log_area = Some(l_rect);
        let log_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Double)
            .border_style(Style::default().fg(theme.warn))
            .title(Span::styled(format!(" JOURNAL · {} ", u.name), Style::default().fg(theme.warn).add_modifier(Modifier::BOLD)));
        let l_inner = log_block.inner(l_rect);
        f.render_widget(log_block, l_rect);
        let max_l = l_inner.height.max(1) as usize;
        let total = app.unit_logs.len();
        let end = total.saturating_sub(app.log_scroll.min(total));
        let st = end.saturating_sub(max_l);
        let log_lines: Vec<Line<'_>> = app.unit_logs[st..end]
            .iter()
            .map(|l| Line::from(Span::styled(format!(" {l}"), Style::default().fg(theme.muted))))
            .collect();
        f.render_widget(Paragraph::new(log_lines), l_inner);
    }
}

fn render_disks_usb_view(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState) {
    let theme = app.theme();
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(theme.primary))
        .title(Span::styled(
            " DISCOS & USB (lsblk + udisksctl) ",
            Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
        ))
        .title_top(
            Line::from(Span::styled(" Enter: mount/unmount · Esc: back ", Style::default().fg(theme.muted)))
                .right_aligned(),
        );
    let inner = block.inner(area);
    f.render_widget(block, area);

    let mut lines = vec![Line::from(Span::styled(
        "   DEVICE       SIZE     FS       USB  LABEL            MOUNTPOINT",
        Style::default().fg(theme.muted).add_modifier(Modifier::BOLD),
    ))];
    let sel = app.item_idx.min(app.block_devices.len().saturating_sub(1));
    for (idx, d) in app.block_devices.iter().enumerate() {
        let is_sel = idx == sel;
        let row_y = inner.y + 1 + idx as u16;
        if row_y < inner.y + inner.height {
            app.hits.list_rows.push((Rect::new(inner.x, row_y, inner.width, 1), idx));
        }
        let base = if is_sel { Style::default().bg(theme.highlight_bg) } else { Style::default() };
        let usb_tag = if d.removable { "USB" } else { "   " };
        let fs = if d.fstype.is_empty() { "—" } else { d.fstype.as_str() };
        let lbl = if d.label.is_empty() { "—" } else { d.label.as_str() };
        let mp = if d.mountpoint.is_empty() { "(unmounted)" } else { d.mountpoint.as_str() };
        let mp_col = if d.is_mounted() { theme.ok } else { theme.muted };
        lines.push(Line::from(vec![
            Span::styled(if is_sel { " > " } else { "   " }, base.fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{:<12} ", d.name), base.add_modifier(Modifier::BOLD)),
            Span::styled(format!("{:<8} ", d.size), base.fg(theme.primary)),
            Span::styled(format!("{:<8} ", fs), base.fg(theme.muted)),
            Span::styled(format!("{:<4} ", usb_tag), base.fg(theme.warn).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{:<16} ", lbl.chars().take(15).collect::<String>()), base),
            Span::styled(mp, base.fg(mp_col)),
        ]));
    }
    if app.block_devices.is_empty() {
        lines.push(Line::from(Span::styled("   Sampling block devices...", Style::default().fg(theme.muted))));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn render_power_view(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState) {
    let theme = app.theme();
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(theme.err))
        .title(Span::styled(
            " ENERGÍA & SESIÓN ",
            Style::default().fg(theme.err).add_modifier(Modifier::BOLD),
        ))
        .title_top(
            Line::from(Span::styled(" Enter: run ([y/N] confirm) · Esc: back ", Style::default().fg(theme.muted)))
                .right_aligned(),
        );
    let inner = block.inner(area);
    f.render_widget(block, area);

    let sel = app.item_idx.min(POWER_ACTIONS.len().saturating_sub(1));
    let mut lines = vec![Line::raw("")];
    for (idx, act) in POWER_ACTIONS.iter().enumerate() {
        let is_sel = idx == sel;
        let row_y = inner.y + 1 + idx as u16;
        if row_y < inner.y + inner.height {
            app.hits.list_rows.push((Rect::new(inner.x, row_y, inner.width, 1), idx));
        }
        let base = if is_sel { Style::default().bg(theme.highlight_bg) } else { Style::default() };
        let name_tag = if act.confirm { format!("{} *", act.name) } else { act.name.to_string() };
        lines.push(Line::from(vec![
            Span::styled(if is_sel { " > " } else { "   " }, base.fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{} ", act.icon), base.fg(if act.confirm { theme.err } else { theme.ok }).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{:<24} ", name_tag), base.add_modifier(Modifier::BOLD)),
            Span::styled(act.summary, base.fg(theme.muted)),
        ]));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn render_notes_view(f: &mut ratatui::Frame<'_>, area: Rect, app: &AppState) {
    let theme = app.theme();
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(theme.primary))
        .title(Span::styled(
            " NOTAS RÁPIDAS · ~/.local/share/cupula/notes.md ",
            Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
        ))
        .title_top(
            Line::from(Span::styled(" Type freely · Ctrl+S: save · Esc: save & back ", Style::default().fg(theme.muted)))
                .right_aligned(),
        );
    let inner = block.inner(area);
    f.render_widget(block, area);

    let max_rows = inner.height.max(1) as usize;
    let cur = app.notes_cursor.min(app.notes_lines.len().saturating_sub(1));
    let start = cur.saturating_sub(max_rows.saturating_sub(1));
    let mut lines = Vec::with_capacity(max_rows);
    for (offset, line) in app.notes_lines.iter().skip(start).take(max_rows).enumerate() {
        let idx = start + offset;
        let is_cur = idx == cur;
        let num = format!(" {:>2} │ ", idx + 1);
        if is_cur {
            lines.push(Line::from(vec![
                Span::styled(num, Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
                Span::styled(line.as_str(), Style::default().bg(theme.highlight_bg).add_modifier(Modifier::BOLD)),
                Span::styled("█", Style::default().fg(theme.primary)),
            ]));
        } else {
            lines.push(Line::from(vec![
                Span::styled(num, Style::default().fg(theme.muted)),
                Span::raw(line.as_str()),
            ]));
        }
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn render_scenes_view(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState) {
    let theme = app.theme();
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, false))
        .border_style(Style::default().fg(theme.primary))
        .title(Span::styled(
            " ESCENAS (1 TECLA) ",
            Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
        ))
        .title_top(
            Line::from(Span::styled(" Enter: run · Esc: back ", Style::default().fg(theme.muted)))
                .right_aligned(),
        );
    let inner = block.inner(area);
    f.render_widget(block, area);

    let mut lines = vec![Line::from(vec![
        Span::styled("   SCENE                ", Style::default().fg(theme.muted).add_modifier(Modifier::BOLD)),
        Span::styled("ACTIONS", Style::default().fg(theme.muted).add_modifier(Modifier::BOLD)),
    ])];
    for (idx, sc) in app.scenes.iter().enumerate() {
        let is_sel = idx == app.item_idx;
        let row_y = inner.y + 1 + idx as u16;
        if row_y < inner.y + inner.height {
            app.hits.list_rows.push((Rect::new(inner.x, row_y, inner.width, 1), idx));
        }
        let base = if is_sel { Style::default().bg(theme.highlight_bg) } else { Style::default() };
        let name_tag = if sc.confirm { format!("{} *", sc.name) } else { sc.name.clone() };
        lines.push(Line::from(vec![
            Span::styled(if is_sel { " > " } else { "   " }, base.fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{} {:<19} ", sc.icon, name_tag), base.add_modifier(Modifier::BOLD)),
            Span::styled(sc.summary.as_str(), base.fg(theme.muted)),
        ]));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn render_tools_view(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState) {
    let theme = app.theme();
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, false))
        .border_style(Style::default().fg(theme.ok))
        .title(Span::styled(
            " HERRAMIENTAS & BACKUPS ",
            Style::default().fg(theme.ok).add_modifier(Modifier::BOLD),
        ))
        .title_top(
            Line::from(Span::styled(" Enter: run · Esc: back ", Style::default().fg(theme.muted)))
                .right_aligned(),
        );
    let inner = block.inner(area);
    f.render_widget(block, area);

    let mut lines = vec![Line::from(vec![
        Span::styled("   TOOL                 ", Style::default().fg(theme.muted).add_modifier(Modifier::BOLD)),
        Span::styled("ACTION / SUMMARY", Style::default().fg(theme.muted).add_modifier(Modifier::BOLD)),
    ])];

    let mut row_idx = 0usize;
    for tool in TOOLS {
        let is_sel = row_idx == app.item_idx;
        let row_y = inner.y + 1 + row_idx as u16;
        if row_y < inner.y + inner.height {
            app.hits.list_rows.push((Rect::new(inner.x, row_y, inner.width, 1), row_idx));
        }
        let base = if is_sel { Style::default().bg(theme.highlight_bg) } else { Style::default() };
        let icon_col = if tool.confirm { theme.err } else { theme.ok };
        let name_tag = if tool.confirm { format!("{} *", tool.name) } else { tool.name.to_string() };
        lines.push(Line::from(vec![
            Span::styled(if is_sel { " > " } else { "   " }, base.fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{} ", tool.icon), base.fg(icon_col).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{:<19} ", name_tag), base.add_modifier(Modifier::BOLD)),
            Span::styled(tool.summary, base.fg(theme.muted)),
        ]));
        row_idx += 1;
    }

    for tool in &app.extra_tools {
        let is_sel = row_idx == app.item_idx;
        let row_y = inner.y + 1 + row_idx as u16;
        if row_y < inner.y + inner.height {
            app.hits.list_rows.push((Rect::new(inner.x, row_y, inner.width, 1), row_idx));
        }
        let base = if is_sel { Style::default().bg(theme.highlight_bg) } else { Style::default() };
        let summary = if tool.summary.is_empty() { tool.command.as_str() } else { tool.summary.as_str() };
        lines.push(Line::from(vec![
            Span::styled(if is_sel { " > " } else { "   " }, base.fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{} ", tool.icon), base.fg(theme.warn).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{:<19} ", tool.name), base.add_modifier(Modifier::BOLD)),
            Span::styled(summary, base.fg(theme.muted)),
        ]));
        row_idx += 1;
    }

    f.render_widget(Paragraph::new(lines), inner);
}

fn centered_rect(area: Rect, pct_w: u16, height: u16) -> Rect {
    let w = ((area.width as u32 * pct_w as u32) / 100).clamp(36, area.width as u32) as u16;
    let h = height.min(area.height.saturating_sub(2)).max(5);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    Rect::new(x, y, w, h)
}

fn render_palette_modal(f: &mut ratatui::Frame<'_>, area: Rect, app: &AppState) {
    let theme = app.theme();
    let popup = centered_rect(area, 68, 16);
    f.render_widget(Clear, popup);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(theme.primary))
        .title(Span::styled(" COMMAND PALETTE (type to filter · Enter run · Esc close) ", Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)));
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let filtered = app.filtered_palette();
    let sel = app.palette_idx.min(filtered.len().saturating_sub(1));
    let mut lines = vec![
        Line::from(vec![
            Span::styled(" > ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(
                if app.palette_query.is_empty() {
                    "Search services, NixOS, scenes, ROG profiles, Wi-Fi, shell..."
                } else {
                    app.palette_query.as_str()
                },
                if app.palette_query.is_empty() {
                    Style::default().fg(theme.muted)
                } else {
                    Style::default().add_modifier(Modifier::BOLD)
                },
            ),
        ]),
        Line::from(Span::styled("─".repeat(inner.width as usize), Style::default().fg(theme.muted))),
    ];

    let max_rows = inner.height.saturating_sub(2) as usize;
    let start = sel.saturating_sub(max_rows.saturating_sub(1));
    for (offset, item) in filtered.iter().skip(start).take(max_rows).enumerate() {
        let idx = start + offset;
        let is_sel = idx == sel;
        let base = if is_sel { Style::default().bg(theme.highlight_bg) } else { Style::default() };
        lines.push(Line::from(vec![
            Span::styled(if is_sel { " > " } else { "   " }, base.fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(format!("[{:<7}] ", item.category), base.fg(theme.warn).add_modifier(Modifier::BOLD)),
            Span::styled(item.label.as_str(), base),
        ]));
    }
    if filtered.is_empty() {
        lines.push(Line::from(Span::styled("   No matching actions.", Style::default().fg(theme.muted))));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn render_confirm_modal(f: &mut ratatui::Frame<'_>, area: Rect, app: &AppState, action: &ConfirmAction) {
    let theme = app.theme();
    let popup = centered_rect(area, 56, 7);
    f.render_widget(Clear, popup);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(theme.err))
        .title(Span::styled(" [!] CONFIRM ACTION ", Style::default().fg(theme.err).add_modifier(Modifier::BOLD)));
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let lines = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw(" Execute: "),
            Span::styled(action.label(), Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)),
            Span::raw(" ?"),
        ]),
        Line::raw(""),
        Line::from(vec![
            Span::styled(" [y / Enter] ", Style::default().fg(theme.ok).add_modifier(Modifier::BOLD)),
            Span::raw("Confirm    "),
            Span::styled(" [n / Esc] ", Style::default().fg(theme.err).add_modifier(Modifier::BOLD)),
            Span::raw("Cancel"),
        ]),
    ];
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_help_modal(f: &mut ratatui::Frame<'_>, area: Rect, app: &AppState) {
    let theme = app.theme();
    let popup = centered_rect(area, 64, 15);
    f.render_widget(Clear, popup);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, false))
        .border_style(Style::default().fg(theme.accent))
        .title(Span::styled(" ? CÚPULA CENTRAL — SHORTCUTS ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)));
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let lines = vec![
        Line::from(Span::styled(" Navigation & Global", Style::default().fg(theme.primary).add_modifier(Modifier::BOLD))),
        Line::from("  1-4 / Click   Open any of the 4 Bento domains (with sub-topic lists)"),
        Line::from("  / or Ctrl+K   Open fuzzy Command Palette"),
        Line::from("  : or `        Open Integrated Terminal (!cmd for full interactive TTY)"),
        Line::from("  F7 / Ctrl+F7  Bible (ES+EN): random words / full verse"),
        Line::from("  F8 / Ctrl+F8  Wittgenstein Tractatus (ES+EN): random words / proposition"),
        Line::from("  r             Force immediate telemetry refresh"),
        Line::from("  Esc / q       Back to Main Menu / Quit (keeps services running)"),
        Line::raw(""),
        Line::from(Span::styled(" Inside Sections", Style::default().fg(theme.primary).add_modifier(Modifier::BOLD))),
        Line::from("  Enter / Space Toggle service, run scene/tool, or toggle radio"),
        Line::from("  ← / →         Adjust Volume, Brightness, ASUS Profile, Charge Limit"),
        Line::from("  o / l         Open Web UI / Toggle cached Logs (PgUp/PgDn scroll)"),
        Line::from("  x (Radar)     Send SIGTERM to selected VRAM/RAM process"),
    ];
    f.render_widget(Paragraph::new(lines), inner);
}

fn render_oracle_box(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState, is_modal: bool) {
    let theme = app.theme();
    app.hits.oracle_area = Some(area);
    let hint = if is_modal {
        " PgUp/PgDn/Wheel: scroll · F7/F8 · Esc: close "
    } else {
        " F7/F8: words · Ctrl+F7/F8: quote · PgUp/PgDn/Wheel: scroll "
    };
    let border_col = if app.oracle_banner.is_some() {
        theme.primary
    } else {
        theme.muted
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, is_modal))
        .border_style(Style::default().fg(border_col))
        .title(Span::styled(
            format!(" {} ", app.oracle_title),
            Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
        ))
        .title_top(Line::from(Span::styled(hint, Style::default().fg(theme.muted))).right_aligned());
    let inner = block.inner(area);
    f.render_widget(block, area);

    let lines = if let Some((es_line, en_line)) = &app.oracle_banner {
        vec![
            Line::from(Span::styled(
                format!(" {es_line}"),
                Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                format!(" {en_line}"),
                Style::default().fg(theme.accent),
            )),
        ]
    } else {
        vec![
            Line::from(Span::styled(
                " Press [F7] / [Ctrl+F7] for Bible (Reina-Valera + KJV · 31,102 verses)",
                Style::default().fg(theme.muted),
            )),
            Line::from(Span::styled(
                " Press [F8] / [Ctrl+F8] for Wittgenstein Tractatus Logico-Philosophicus (526 propositions)",
                Style::default().fg(theme.muted),
            )),
        ]
    };

    f.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((app.oracle_scroll, 0)),
        inner,
    );
}

fn trigger_oracle(app: &mut AppState, src_id: u8, full_quote: bool) {
    let is_witt = src_id == 8;
    let glyph = if is_witt { "::" } else { "+" };
    if app.oracle_source != src_id {
        app.god_words_es.clear();
        app.god_words_en.clear();
        app.oracle_source = src_id;
    }
    let oracle = if is_witt {
        &mut app.witt_oracle
    } else {
        &mut app.bible_oracle
    };
    if full_quote {
        match oracle.try_next_quote(&mut app.god_fifo) {
            Ok(v) => {
                app.god_words_es.clear();
                app.god_words_en.clear();
                let label = if is_witt { "TRACTATUS" } else { "BIBLE" };
                app.oracle_title = if v.ref_es == v.ref_en {
                    format!("{glyph} {label} · {}", v.ref_es)
                } else {
                    format!("{glyph} {label} · {} / {}", v.ref_es, v.ref_en)
                };
                app.oracle_banner = Some((
                    format!("[ES] {}", v.text_es),
                    format!("[EN] {}", v.text_en),
                ));
                app.oracle_scroll = 0;
                if app.view != View::Home {
                    app.oracle_modal_open = true;
                }
            }
            Err(OracleError::NeedsBits { needed, .. }) => {
                app.pending_oracle = Some(PendingOracle {
                    source: src_id,
                    full_quote,
                    needed_bits: needed,
                });
            }
        }
    } else {
        match oracle.try_next_word_pair(&mut app.god_fifo) {
            Ok((w_es, w_en)) => {
                if app.god_words_es.len() >= 14 {
                    app.god_words_es.remove(0);
                }
                if app.god_words_en.len() >= 14 {
                    app.god_words_en.remove(0);
                }
                app.god_words_es.push(w_es);
                app.god_words_en.push(w_en);
                let label = if is_witt {
                    "TRACTATUS · WORDS"
                } else {
                    "BIBLE · GODTALK"
                };
                app.oracle_title = format!("{glyph} {label}");
                app.oracle_banner = Some((
                    format!("[ES] {}", app.god_words_es.join(" ")),
                    format!("[EN] {}", app.god_words_en.join(" ")),
                ));
                app.oracle_scroll = 0;
                if app.view != View::Home {
                    app.oracle_modal_open = true;
                }
            }
            Err(OracleError::NeedsBits { needed, .. }) => {
                app.pending_oracle = Some(PendingOracle {
                    source: src_id,
                    full_quote,
                    needed_bits: needed,
                });
            }
        }
    }
}

fn render_press_keys_for_god_modal(
    f: &mut ratatui::Frame<'_>,
    area: Rect,
    app: &AppState,
    pending: PendingOracle,
) {
    let theme = app.theme();
    let popup = centered_rect(area, 64, 9);
    f.render_widget(Clear, popup);

    let engine = if HOLYC_ORACLE_ACTIVE { "HolyC GodFifo" } else { "GodFifo" };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_kind(theme, true))
        .border_style(Style::default().fg(theme.primary))
        .title(Span::styled(
            " + PRESS KEYS FOR GOD ",
            Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
        ))
        .title_top(
            Line::from(Span::styled(
                format!(" {engine} · Esc: cancel "),
                Style::default().fg(theme.muted),
            ))
            .right_aligned(),
        );
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let have = app.god_fifo.len().min(pending.needed_bits);
    let ratio = have as f64 / pending.needed_bits.max(1) as f64;
    let bar = make_bar(ratio, 28);
    let target = if pending.source == 8 { "Tractatus (F8)" } else { "Bible (F7)" };

    let lines = vec![
        Line::raw(""),
        Line::from(Span::styled(
            format!("  Press any keys or move mouse for {target}..."),
            Style::default().fg(theme.fg).add_modifier(Modifier::BOLD),
        )),
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(bar, Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(
                format!("  {:>2} / {} bits", have, pending.needed_bits),
                Style::default().fg(theme.primary).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::raw(""),
        Line::from(Span::styled(
            "  Zero PRNG · 1 pure hardware RDTSC bit per human event",
            Style::default().fg(theme.muted),
        )),
    ];
    f.render_widget(Paragraph::new(lines), inner);
}

fn render_oracle_modal(f: &mut ratatui::Frame<'_>, area: Rect, app: &mut AppState) {
    let popup = centered_rect(area, 80, 12);
    f.render_widget(Clear, popup);
    render_oracle_box(f, popup, app, true);
}

fn render_footer(f: &mut ratatui::Frame<'_>, area: Rect, app: &AppState) {
    let theme = app.theme();
    let (icon, col) = match app.feedback.kind {
        FeedbackKind::Ok => ("OK", theme.ok),
        FeedbackKind::Info => ("i", theme.warn),
        FeedbackKind::Err => ("X", theme.err),
    };
    let status_line = Line::from(Span::styled(
        format!(" {icon} {}", app.feedback.message),
        Style::default().fg(col),
    ));

    let keys: &[(&str, &str)] = match app.view {
        View::Home => &[
            ("1-4", "Domains"),
            (":", "Terminal"),
            ("/", "Palette"),
            ("F7", "Bible"),
            ("F8", "Tractatus"),
            ("?", "Help"),
            ("q", "Quit"),
        ],
        View::Domain(_) => &[
            ("↑/↓", "Move"),
            ("Enter/1-6", "Open"),
            ("Esc", "Menu"),
            (":", "Terminal"),
            ("/", "Palette"),
            ("q", "Quit"),
        ],
        View::Sub(SubTopicId::ServicesAi | SubTopicId::ServicesDsh | SubTopicId::ServicesSys) => &[
            ("Enter", "Toggle"),
            ("o", "Web"),
            ("l", "Logs"),
            ("Esc", "Back"),
            ("m", "Menu"),
            ("q", "Quit"),
        ],
        View::Sub(SubTopicId::Hardware) => &[
            ("←/→", "Change"),
            ("Enter", "Apply"),
            ("Esc", "Back"),
            ("m", "Menu"),
            ("q", "Quit"),
        ],
        View::Sub(SubTopicId::RogKeyboard) => &[
            ("Tab/F1-F3", "Tabs"),
            ("←/→", "Adjust"),
            ("1/2/3", "Profile"),
            ("s/w", "Preset/8LED"),
            ("f/a", "Fan/Auto"),
            ("Enter", "Apply"),
            ("Esc", "Back"),
        ],
        View::Sub(SubTopicId::DesktopAudio) => &[
            ("←/→", "Vol/Sink"),
            ("Enter/m", "Mute"),
            ("Esc", "Back"),
            ("m", "Menu"),
        ],
        View::Sub(SubTopicId::DesktopMedia) => &[
            ("p", "Play/Pause"),
            ("s", "Stop"),
            ("[/]", "Prev/Next"),
            ("←/→", "Seek ±10s"),
            ("Tab", "Player"),
            ("o", "Pear"),
            ("Esc", "Back"),
        ],
        View::Sub(SubTopicId::DesktopDisplay) => &[
            ("←/→", "Bright/Hz"),
            ("Enter", "Step"),
            ("Esc", "Back"),
            ("m", "Menu"),
        ],
        View::Sub(SubTopicId::DesktopNet) => &[
            ("Enter", "Toggle"),
            ("Esc", "Back"),
            ("m", "Menu"),
            ("q", "Quit"),
        ],
        View::Sub(SubTopicId::Radar) => &[
            ("↑/↓", "Select"),
            ("x", "Kill PID"),
            ("r", "Refresh"),
            ("Esc", "Back"),
            ("m", "Menu"),
        ],
        View::Sub(SubTopicId::PortsNet) => &[
            ("r", "Refresh"),
            ("Esc", "Back"),
            ("m", "Menu"),
            ("q", "Quit"),
        ],
        View::Sub(SubTopicId::DisksUsb) => &[
            ("↑/↓", "Select"),
            ("Enter", "Mount/Unmount"),
            ("r", "Refresh"),
            ("Esc", "Back"),
            ("m", "Menu"),
        ],
        View::Sub(SubTopicId::Power) => &[
            ("↑/↓", "Select"),
            ("Enter", "Run"),
            ("Esc", "Back"),
            ("m", "Menu"),
        ],
        View::Sub(SubTopicId::Notes) => &[
            ("Type", "Edit"),
            ("Enter", "New line"),
            ("Ctrl+S", "Save"),
            ("Esc", "Save & Back"),
        ],
        View::Sub(SubTopicId::SystemdExplorer) => &[
            ("↑/↓", "Select"),
            ("Enter", "Restart"),
            ("l", "Logs"),
            ("Esc", "Back"),
            ("m", "Menu"),
        ],
        View::Sub(SubTopicId::Scenes | SubTopicId::Tools) => &[
            ("↑/↓", "Move"),
            ("Enter", "Run"),
            ("Esc", "Back"),
            ("m", "Menu"),
        ],
        View::Sub(SubTopicId::NixOs) => &[
            ("↑/↓", "Move"),
            ("Enter", "Run"),
            ("r", "Refresh"),
            ("Esc", "Back"),
            ("m", "Menu"),
        ],
        View::Sub(SubTopicId::Terminal) => &[
            ("Enter", "Run"),
            ("!cmd", "Interactive"),
            ("↑/↓", "History"),
            ("Ctrl+C", "Cancel"),
            ("Ctrl+L", "Clear"),
            ("Esc", "Menu"),
        ],
    };

    let mut key_spans = vec![Span::raw(" ")];
    for (k, desc) in keys {
        key_spans.push(Span::styled(format!("[{k}]"), Style::default().fg(theme.primary).add_modifier(Modifier::BOLD)));
        key_spans.push(Span::styled(format!(" {desc}  "), Style::default().fg(theme.muted)));
    }
    let key_line = Line::from(key_spans);

    if area.height >= 2 {
        f.render_widget(Paragraph::new(vec![status_line, key_line]), area);
    } else {
        f.render_widget(Paragraph::new(key_line), area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_palette_matcher_supports_multi_token_queries() {
        assert!(matches_fuzzy("SCENE Modo Gaming — Performance", "gam perf"));
        assert!(matches_fuzzy("SERVICE Toggle ComfyUI", "comfy"));
        assert!(!matches_fuzzy("ROG Battery Charge Limit", "wifi"));
    }
}
