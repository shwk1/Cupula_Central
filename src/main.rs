use std::env;
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use cupula_central::catalog::{DOMAINS, DomainId, SectionId, TOOLS, build_services_with_config, subtopics_in_domain};
use cupula_central::config::{init_sample_config, load_config};
use cupula_central::radar::{NetMonitor, format_rate_kbps, sample_radar};
use cupula_central::scenes::load_scenes;
use cupula_central::status::get_service_status;
use cupula_central::system::{sample_desktop, sample_hardware};
use cupula_central::telemetry::{SystemMonitor, format_gpu_line, format_sys_line, get_gpu_stats};
use cupula_central::tui::run_tui;

fn print_help() {
    println!("Cúpula Central — Global PC Control Panel TUI (AI, DSH, ROG Hardware, Desktop, Radar & Scenes).");
    println!();
    println!("Usage:");
    println!("  cup               Open interactive TUI");
    println!("  cup --self-test   Check GPU, CPU/RAM, Hardware, Desktop, Disks, and Services");
    println!("  cup --init-config Create sample ~/.config/cupula/config.toml if missing");
    println!("  cup --help        Show this help message");
}

fn self_test() -> ExitCode {
    let cfg = load_config();
    let services = build_services_with_config(&cfg);
    let scenes = load_scenes(&cfg);
    let mut sys_mon = SystemMonitor::new();
    let mut net_mon = NetMonitor::new();
    thread::sleep(Duration::from_millis(60));
    let sys_stats = sys_mon.sample();
    let gpu = get_gpu_stats();
    let hw = sample_hardware();
    let desk = sample_desktop();
    let radar = sample_radar(&mut net_mon);

    println!("Cúpula Central (Rust TUI) self-test:");
    println!("  {}", format_gpu_line(gpu.as_ref()));
    println!("  {}", format_sys_line(&sys_stats));
    println!(
        "  HW: Profile={} | Bat={} ({}) | Limit={}",
        hw.asus_profile.as_deref().unwrap_or("—"),
        hw.battery_pct.map(|v| format!("{v}%")).unwrap_or_else(|| "—".into()),
        hw.battery_status.as_deref().unwrap_or("—"),
        hw.charge_limit_pct.map(|v| format!("{v}%")).unwrap_or_else(|| "—".into()),
    );
    println!(
        "  Desktop: Vol={}{} | Bright={} | Wi-Fi={} | BT={} | Tailscale={}",
        desk.volume_pct.map(|v| format!("{v}%")).unwrap_or_else(|| "—".into()),
        if desk.muted { " [MUTED]" } else { "" },
        desk.brightness_pct.map(|v| format!("{v}%")).unwrap_or_else(|| "—".into()),
        desk.wifi_ssid.as_deref().unwrap_or(if desk.wifi_enabled == Some(false) { "OFF" } else { "—" }),
        match desk.bt_powered { Some(true) => "ON", Some(false) => "OFF", None => "—" },
        match desk.tailscale_online { Some(true) => "ON", Some(false) => "OFF", None => "—" },
    );
    for d in &radar.disks {
        println!("  Disk {}: {}/{} GiB ({}%)", d.mount, d.used_gb, d.total_gb, d.pct);
    }
    println!(
        "  Net: ↓{} ↑{} | VRAM procs: {} | Top RAM procs: {}",
        format_rate_kbps(radar.net.rx_kbps),
        format_rate_kbps(radar.net.tx_kbps),
        radar.vram_procs.len(),
        radar.ram_procs.len(),
    );

    for dom in DOMAINS {
        println!("\n  [{}] {} {}", dom.key, dom.icon, dom.title);
        if dom.id == DomainId::Services {
            for sec in [SectionId::Ai, SectionId::Dsh, SectionId::Sys] {
                println!("      -- {} --", sec.as_str());
                for &svc in services.iter().filter(|s| s.category == sec) {
                    let st = get_service_status(svc);
                    let ep = if svc.url.is_empty() { "—" } else { svc.url };
                    println!(
                        "      {} {:<11} | {} {:<24} | {}",
                        svc.icon,
                        svc.name,
                        st.state.dot(),
                        st.detail,
                        ep
                    );
                }
            }
        } else {
            for sub in subtopics_in_domain(dom.id) {
                println!("      {} {}", sub.icon, sub.name);
            }
            if dom.id == DomainId::Actions {
                println!(
                    "      ({} scenes, {} tools)",
                    scenes.len(),
                    TOOLS.len() + cfg.extra_tools.len()
                );
            }
        }
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print_help();
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--init-config") {
        return match init_sample_config() {
            Ok(path) => {
                println!("Config ready at: {}", path.display());
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("Failed to initialize config: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if args.iter().any(|a| a == "--self-test") {
        return self_test();
    }

    match run_tui() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("cup TUI error: {e}");
            ExitCode::FAILURE
        }
    }
}
