use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::catalog::ServiceDef;
use crate::control::get_logs;
use crate::extras::{BlockDevice, MediaSnapshot, sample_block_devices, sample_media};
use crate::nixos::{NixOsSnapshot, sample_nixos};
use crate::radar::{NetMonitor, RadarSnapshot, sample_radar};
use crate::status::{ServiceStatus, get_service_status};
use crate::system::{DesktopSnapshot, HardwareSnapshot, sample_desktop, sample_hardware};
use crate::systemd_explorer::{SystemdUnit, sample_systemd_units};
use crate::telemetry::{GpuStats, SysStats, SystemMonitor, get_gpu_stats};

const POLL_INTERVAL: Duration = Duration::from_millis(1600);

#[derive(Debug, Clone)]
pub struct TelemetrySnapshot {
    pub statuses: HashMap<&'static str, ServiceStatus>,
    pub gpu: Option<GpuStats>,
    pub sys_stats: SysStats,
    pub hardware: HardwareSnapshot,
    pub desktop: DesktopSnapshot,
    pub radar: RadarSnapshot,
    pub nixos: NixOsSnapshot,
    pub systemd_units: Vec<SystemdUnit>,
    pub media: MediaSnapshot,
    pub block_devices: Vec<BlockDevice>,
}

#[derive(Debug, Clone)]
pub struct LogSnapshot {
    pub svc_id: &'static str,
    pub lines: Vec<String>,
}

#[derive(Debug)]
pub enum WorkerCmd {
    RefreshNow,
    FetchLogs { svc: &'static ServiceDef, max_lines: usize },
    SetPreferredMediaBus(Option<String>),
    Shutdown,
}

#[derive(Debug)]
pub enum WorkerEvent {
    Telemetry(Box<TelemetrySnapshot>),
    Logs(LogSnapshot),
}

pub struct WorkerHandle {
    tx: Sender<WorkerCmd>,
    rx: Receiver<WorkerEvent>,
    join: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    pub fn spawn(services: Vec<&'static ServiceDef>) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCmd>();
        let (ev_tx, ev_rx) = mpsc::channel::<WorkerEvent>();

        let join = thread::spawn(move || {
            let mut sys_mon = SystemMonitor::new();
            let mut net_mon = NetMonitor::new();
            let mut last_poll = Instant::now() - POLL_INTERVAL;
            let mut slow_tick: u32 = 0;
            let mut cached_hw = HardwareSnapshot::default();
            let mut cached_desktop = DesktopSnapshot::default();
            let mut cached_nixos = NixOsSnapshot::default();
            let mut cached_radar = RadarSnapshot::default();
            let mut cached_systemd = Vec::new();
            let mut cached_blocks = Vec::new();
            let mut preferred_media_bus: Option<String> = None;

            loop {
                let wait = POLL_INTERVAL.saturating_sub(last_poll.elapsed());
                let cmd = cmd_rx.recv_timeout(wait);
                let mut do_poll: bool;
                let mut force_full = false;

                match cmd {
                    Ok(WorkerCmd::Shutdown) => break,
                    Ok(WorkerCmd::RefreshNow) => {
                        do_poll = true;
                        force_full = true;
                    }
                    Ok(WorkerCmd::FetchLogs { svc, max_lines }) => {
                        let lines = get_logs(svc, max_lines);
                        let _ = ev_tx.send(WorkerEvent::Logs(LogSnapshot {
                            svc_id: svc.id,
                            lines,
                        }));
                        continue;
                    }
                    Ok(WorkerCmd::SetPreferredMediaBus(bus)) => {
                        preferred_media_bus = bus;
                        do_poll = true;
                        force_full = true;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        do_poll = true;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }

                // Drain queued commands so bursty refreshes collapse into one sample
                while let Ok(extra) = cmd_rx.try_recv() {
                    match extra {
                        WorkerCmd::Shutdown => return,
                        WorkerCmd::RefreshNow => {
                            do_poll = true;
                            force_full = true;
                        }
                        WorkerCmd::FetchLogs { svc, max_lines } => {
                            let lines = get_logs(svc, max_lines);
                            let _ = ev_tx.send(WorkerEvent::Logs(LogSnapshot {
                                svc_id: svc.id,
                                lines,
                            }));
                        }
                        WorkerCmd::SetPreferredMediaBus(bus) => {
                            preferred_media_bus = bus;
                            do_poll = true;
                            force_full = true;
                        }
                    }
                }

                if do_poll {
                    let mut statuses = HashMap::with_capacity(services.len());
                    for &svc in &services {
                        statuses.insert(svc.id, get_service_status(svc));
                    }
                    let gpu = get_gpu_stats();
                    let sys_stats = sys_mon.sample();

                    // Refresh slower external tools (asusctl/nmcli/bluetoothctl/tailscale) every 2nd tick or on demand
                    if force_full || slow_tick.is_multiple_of(2) {
                        cached_hw = sample_hardware();
                        cached_desktop = sample_desktop();
                        cached_nixos = sample_nixos();
                        cached_radar = sample_radar(&mut net_mon);
                        cached_systemd = sample_systemd_units();
                        cached_blocks = sample_block_devices();
                    } else {
                        // Keep live net rate fresh without rescanning all of /proc every 1.6s
                        cached_radar.net = net_mon.sample();
                    }
                    // Keep media playback state & timer responsive every tick (album art is cached by URL)
                    let cached_media = sample_media(preferred_media_bus.as_deref());
                    slow_tick = slow_tick.wrapping_add(1);
                    last_poll = Instant::now();

                    let snap = TelemetrySnapshot {
                        statuses,
                        gpu,
                        sys_stats,
                        hardware: cached_hw.clone(),
                        desktop: cached_desktop.clone(),
                        radar: cached_radar.clone(),
                        nixos: cached_nixos.clone(),
                        systemd_units: cached_systemd.clone(),
                        media: cached_media.clone(),
                        block_devices: cached_blocks.clone(),
                    };
                    if ev_tx.send(WorkerEvent::Telemetry(Box::new(snap))).is_err() {
                        break;
                    }
                }
            }
        });

        Self {
            tx: cmd_tx,
            rx: ev_rx,
            join: Some(join),
        }
    }

    pub fn request_refresh(&self) {
        let _ = self.tx.send(WorkerCmd::RefreshNow);
    }

    pub fn request_logs(&self, svc: &'static ServiceDef, max_lines: usize) {
        let _ = self.tx.send(WorkerCmd::FetchLogs { svc, max_lines });
    }

    pub fn set_preferred_media_bus(&self, bus: Option<String>) {
        let _ = self.tx.send(WorkerCmd::SetPreferredMediaBus(bus));
    }

    pub fn try_recv(&self) -> Option<WorkerEvent> {
        self.rx.try_recv().ok()
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        // Signal shutdown without blocking UI exit on slow external commands (nmcli/tailscale)
        let _ = self.tx.send(WorkerCmd::Shutdown);
        let _ = self.join.take();
    }
}
