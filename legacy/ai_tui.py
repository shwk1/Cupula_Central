#!/usr/bin/env python3
"""Cúpula Central — Minimalist TUI (stdlib curses) to manage local AI models, DSH, and workstation services.

Features:
- 3D spinning Braille Star of David emblem
- Live GPU, VRAM, CPU & RAM telemetry with sparkline history
- 2x2 Bento Card Main Menu with live active-service previews
- Switchable color themes ('t') and [y/N] confirmation for heavy actions

Closing the TUI ('q') does NOT stop running services.
"""

import argparse
import curses
import math
import os
import shutil
import signal
import socket
import subprocess
import sys
import time
from collections import deque
from dataclasses import dataclass
from pathlib import Path
from typing import Deque, Dict, List, Optional, Tuple

STATE_DIR = Path.home() / ".local" / "state" / "ai-tui"
BIN_DIR = Path.home() / ".local" / "bin"

# Lightweight 3D Braille engine (2x4 subpixels/cell) for the spinning Star of David
_BRAILLE_BITS: Tuple[Tuple[int, int], ...] = (
    (0x01, 0x08),
    (0x02, 0x10),
    (0x04, 0x20),
    (0x40, 0x80),
)
STAR_MINI_FRAMES: Tuple[str, ...] = ("✶", "✴", "✦", "✧", "│", "✧", "✦", "✴")
SPARK_CHARS = "▁▂▃▄▅▆▇█"
ANIM_INTERVAL_MS = 70
POLL_INTERVAL_SEC = 1.5


@dataclass(frozen=True)
class Theme:
    name: str
    ok: int
    err: int
    primary: int
    warn: int
    accent: int
    muted: int


THEMES: Tuple[Theme, ...] = (
    Theme("Cyber", curses.COLOR_GREEN, curses.COLOR_RED, curses.COLOR_CYAN, curses.COLOR_YELLOW, curses.COLOR_MAGENTA, curses.COLOR_WHITE),
    Theme("Matrix", curses.COLOR_GREEN, curses.COLOR_RED, curses.COLOR_GREEN, curses.COLOR_YELLOW, curses.COLOR_CYAN, curses.COLOR_WHITE),
    Theme("Amber", curses.COLOR_GREEN, curses.COLOR_RED, curses.COLOR_YELLOW, curses.COLOR_YELLOW, curses.COLOR_RED, curses.COLOR_WHITE),
    Theme("Mono", curses.COLOR_WHITE, curses.COLOR_RED, curses.COLOR_WHITE, curses.COLOR_WHITE, curses.COLOR_WHITE, curses.COLOR_WHITE),
)


def apply_theme(theme: Theme) -> None:
    curses.init_pair(1, theme.ok, -1)
    curses.init_pair(2, theme.err, -1)
    curses.init_pair(3, theme.primary, -1)
    curses.init_pair(4, theme.warn, -1)
    curses.init_pair(5, theme.accent, -1)
    curses.init_pair(6, theme.muted, -1)


def _build_star_segments() -> List[Tuple[Tuple[float, float, float], Tuple[float, float, float]]]:
    """3D geometry of the Star of David (double prism + inner stroke)."""
    segs: List[Tuple[Tuple[float, float, float], Tuple[float, float, float]]] = []
    for r, dz in ((1.0, 0.10), (1.0, -0.10), (0.82, 0.0)):
        for offset in (-math.pi / 2, math.pi / 2):
            pts = [
                (
                    r * math.cos(offset + k * 2 * math.pi / 3),
                    r * math.sin(offset + k * 2 * math.pi / 3),
                    dz,
                )
                for k in range(3)
            ]
            for k in range(3):
                segs.append((pts[k], pts[(k + 1) % 3]))
    for offset in (-math.pi / 2, math.pi / 2):
        for k in range(3):
            a = offset + k * 2 * math.pi / 3
            x, y = math.cos(a), math.sin(a)
            segs.append(((x, y, 0.10), (x, y, -0.10)))
    return segs


def precompute_star_frames(
    w_cells: int = 15,
    h_cells: int = 7,
    num_frames: int = 36,
    tilt_x: float = 0.22,
) -> List[List[List[Tuple[str, int]]]]:
    """Precompute Braille frames with Z-depth level (0=back, 1=mid, 2=front)."""
    segs = _build_star_segments()
    pw, ph = w_cells * 2, h_cells * 4
    cx, sx = math.cos(tilt_x), math.sin(tilt_x)
    frames: List[List[List[Tuple[str, int]]]] = []

    for f in range(num_frames):
        ang = (2.0 * math.pi * f) / num_frames
        cy, sy = math.cos(ang), math.sin(ang)
        mask = [[0] * w_cells for _ in range(h_cells)]
        zmax = [[-9.0] * w_cells for _ in range(h_cells)]

        def proj(p: Tuple[float, float, float]) -> Tuple[float, float, float]:
            x, y, z = p
            x1 = x * cy + z * sy
            z1 = -x * sy + z * cy
            y2 = y * cx - z1 * sx
            z2 = y * sx + z1 * cx
            dist = 3.4
            scale = dist / (dist - z2)
            px = (x1 * scale) * (pw * 0.44) + (pw - 1) / 2.0
            py = (y2 * scale) * (ph * 0.44) + (ph - 1) / 2.0
            return px, py, z2

        for p0, p1 in segs:
            x0, y0, z0 = proj(p0)
            x1, y1, z1 = proj(p1)
            steps = max(1, int(math.hypot(x1 - x0, y1 - y0) * 1.5))
            for i in range(steps + 1):
                t = i / steps
                px = int(round(x0 + (x1 - x0) * t))
                py = int(round(y0 + (y1 - y0) * t))
                if 0 <= px < pw and 0 <= py < ph:
                    r, c = py // 4, px // 2
                    mask[r][c] |= _BRAILLE_BITS[py % 4][px % 2]
                    zz = z0 + (z1 - z0) * t
                    if zz > zmax[r][c]:
                        zmax[r][c] = zz

        frame_rows: List[List[Tuple[str, int]]] = []
        for r in range(h_cells):
            row_cells: List[Tuple[str, int]] = []
            for c in range(w_cells):
                ch = chr(0x2800 | mask[r][c])
                z = zmax[r][c]
                depth = 2 if z > 0.22 else (1 if z >= -0.22 else 0)
                row_cells.append((ch, depth))
            frame_rows.append(row_cells)
        frames.append(frame_rows)
    return frames


STAR_FRAMES_HD = precompute_star_frames(w_cells=15, h_cells=7, num_frames=36)
STAR_FRAMES_MD = precompute_star_frames(w_cells=11, h_cells=5, num_frames=36)


@dataclass
class Service:
    id: str
    name: str
    category: str  # "AI" | "DSH" | "SYS"
    icon: str
    kind: str  # "daemon" | "systemd_user" | "systemd_system"
    unit_or_cmd: str
    port: int = 0
    url: str = ""
    web_url: str = ""
    note: str = ""
    pkill_pattern: str = ""
    exclusive_with: str = ""


@dataclass
class ToolAction:
    id: str
    name: str
    icon: str
    summary: str
    note: str
    confirm: bool = False


@dataclass
class SectionDef:
    id: str  # "AI" | "DSH" | "SYS" | "TOOLS"
    key: str
    icon: str
    title: str
    line1: str
    line2: str


@dataclass
class GpuStats:
    name: str
    vram_used: int
    vram_total: int
    util: int
    temp: Optional[float] = None


@dataclass
class SysStats:
    cpu_pct: int
    ram_used_mb: int
    ram_total_mb: int
    load_1m: float


SECTIONS: List[SectionDef] = [
    SectionDef("AI", "1", "✦", "LOCAL AI", "ComfyUI · Gemma 4 · Qwen 3.8", "Ollama · OC Gateway"),
    SectionDef("DSH", "2", "⬢", "DSH SUITE", "DSH (au) · DSH (main)", "DSH Pet (GTK4)"),
    SectionDef("SYS", "3", "◉", "SYSTEM SERVICES", "EC Telemetry · GPU Recorder", "OpenTabletDriver"),
    SectionDef("TOOLS", "4", "⚡", "QUICK TOOLS", "Stop All AI · Free VRAM", "VRAM Context · Restic Backup"),
]

SERVICES: List[Service] = [
    Service(
        id="comfyui",
        name="ComfyUI",
        category="AI",
        icon="✦",
        kind="daemon",
        unit_or_cmd=str(BIN_DIR / "comfy"),
        port=8188,
        url="http://127.0.0.1:8188",
        web_url="http://127.0.0.1:8188",
        note="Image/Video generation (background)",
        pkill_pattern="/mnt/data/ai/comfyui.*main.py",
    ),
    Service(
        id="gemma",
        name="Gemma 4",
        category="AI",
        icon="◈",
        kind="systemd_user",
        unit_or_cmd="gemma.service",
        port=8080,
        url="http://127.0.0.1:8080/v1",
        web_url="http://127.0.0.1:8080",
        note="Local LLM (shares :8080 with Qwen)",
        exclusive_with="qwen",
    ),
    Service(
        id="qwen",
        name="Qwen 3.8",
        category="AI",
        icon="◆",
        kind="systemd_system",
        unit_or_cmd="llm-server",
        port=8080,
        url="http://127.0.0.1:8080/v1",
        web_url="http://127.0.0.1:8080",
        note="Local LLM (sudo; shares :8080)",
        exclusive_with="gemma",
    ),
    Service(
        id="ollama",
        name="Ollama",
        category="AI",
        icon="⬡",
        kind="systemd_user",
        unit_or_cmd="ollama.service",
        port=11434,
        url="http://127.0.0.1:11434",
        note="Local Ollama model server",
    ),
    Service(
        id="oc-gateway",
        name="OC Gateway",
        category="AI",
        icon="❖",
        kind="systemd_user",
        unit_or_cmd="oc-gateway.service",
        port=6446,
        url="http://127.0.0.1:6446",
        note="OpenCode Zen TLS gateway",
    ),
    Service(
        id="dsh-au",
        name="DSH (au)",
        category="DSH",
        icon="⬢",
        kind="daemon",
        unit_or_cmd=str(BIN_DIR / "dsh-au"),
        port=3080,
        url="http://127.0.0.1:3080",
        web_url="http://127.0.0.1:3080",
        note="Autoupgrade profile (dsh-au)",
        pkill_pattern="bin/dsh --profile autoupgrade",
        exclusive_with="dsh-main",
    ),
    Service(
        id="dsh-main",
        name="DSH (main)",
        category="DSH",
        icon="⬣",
        kind="daemon",
        unit_or_cmd=str(BIN_DIR / "dsh-main"),
        port=3080,
        url="http://127.0.0.1:3080",
        web_url="http://127.0.0.1:3080",
        note="Main profile (dsh-main; shares :3080)",
        pkill_pattern="bin/dsh --profile main",
        exclusive_with="dsh-au",
    ),
    Service(
        id="dshpet",
        name="DSH Pet",
        category="DSH",
        icon="✧",
        kind="daemon",
        unit_or_cmd=str(BIN_DIR / "dshpet"),
        port=0,
        url="",
        note="Desktop pet (GTK4)",
        pkill_pattern="dshpet_app.py",
    ),
    Service(
        id="ec-telemetry",
        name="EC Telem.",
        category="SYS",
        icon="◉",
        kind="systemd_user",
        unit_or_cmd="ec-telemetry.service",
        port=0,
        url="",
        note="ROG board & EC telemetry sampler",
    ),
    Service(
        id="gpu-recorder",
        name="GPU Rec.",
        category="SYS",
        icon="◎",
        kind="systemd_user",
        unit_or_cmd="gpu-screen-recorder.service",
        port=0,
        url="",
        note="GPU screen recorder (NVENC/VRAM)",
    ),
    Service(
        id="tablet",
        name="Tablet",
        category="SYS",
        icon="◇",
        kind="systemd_user",
        unit_or_cmd="opentabletdriver.service",
        port=0,
        url="",
        note="OpenTabletDriver daemon",
    ),
]

TOOLS: List[ToolAction] = [
    ToolAction("stop-ai", "Stop All AI", "✗", "Stop ComfyUI, Gemma 4, Qwen 3.8 & Ollama", "Stops all AI models + frees VRAM", confirm=True),
    ToolAction("vram", "Free VRAM", "♻", "Run ~/.local/bin/liberar_vram", "Reclaims GPU memory"),
    ToolAction("ctx", "VRAM Context", "⊞", "Run ~/.local/bin/vram_context_manager", "Calculates safe LLM context from live VRAM"),
    ToolAction("backup", "Restic Backup", "⛁", "Run ~/.local/bin/restic-home-backup.sh", "Encrypted home backup to /mnt/data & USB", confirm=True),
]

AI_STOP_ALL_IDS = ("comfyui", "gemma", "qwen", "ollama")


def get_service(service_id: str) -> Optional[Service]:
    for svc in SERVICES:
        if svc.id == service_id:
            return svc
    return None


def services_in_section(section_id: str) -> List[Service]:
    return [svc for svc in SERVICES if svc.category == section_id]


def daemon_pid_file(svc: Service) -> Path:
    return STATE_DIR / f"{svc.id}.pid"


def daemon_log_file(svc: Service) -> Path:
    return STATE_DIR / f"{svc.id}.log"


def port_open(port: int, host: str = "127.0.0.1", timeout: float = 0.2) -> bool:
    if port <= 0:
        return False
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.settimeout(timeout)
        return s.connect_ex((host, port)) == 0


def pid_alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
        return True
    except OSError:
        return False


def pgrep_matches(pattern: str) -> bool:
    if not pattern:
        return False
    res = subprocess.run(["pgrep", "-f", pattern], capture_output=True)
    return res.returncode == 0


def read_daemon_pid(svc: Service) -> Optional[int]:
    pid_file = daemon_pid_file(svc)
    if not pid_file.exists():
        return None
    try:
        pid = int(pid_file.read_text(encoding="utf-8").strip())
        return pid if pid_alive(pid) else None
    except Exception:
        return None


def get_service_status(svc: Service) -> Tuple[str, str]:
    """Return (state, detail) where state is 'active' | 'starting' | 'stopped'."""
    if svc.kind == "daemon":
        pid = read_daemon_pid(svc)
        matched = (pid is not None) or pgrep_matches(svc.pkill_pattern)
        if svc.port > 0:
            if port_open(svc.port) and (matched or not svc.pkill_pattern):
                suffix = f", PID {pid}" if pid else ""
                return "active", f"ACTIVE (:{svc.port}{suffix})"
            if matched:
                return "starting", f"STARTING (PID {pid})" if pid else "STARTING..."
            return "stopped", "STOPPED"
        if matched:
            return "active", f"ACTIVE (PID {pid})" if pid else "ACTIVE"
        return "stopped", "STOPPED"

    cmd = ["systemctl"]
    if svc.kind == "systemd_user":
        cmd.append("--user")
    cmd += ["is-active", svc.unit_or_cmd]
    res = subprocess.run(cmd, capture_output=True, text=True)
    state = res.stdout.strip() or "inactive"
    if state == "active":
        return "active", f"ACTIVE (:{svc.port})" if svc.port > 0 else "ACTIVE"
    if state == "activating":
        return "starting", "STARTING..."
    return "stopped", f"STOPPED ({state})"


def get_gpu_stats() -> Optional[GpuStats]:
    try:
        res = subprocess.run(
            [
                "nvidia-smi",
                "--query-gpu=name,memory.used,memory.total,utilization.gpu,temperature.gpu",
                "--format=csv,noheader,nounits",
            ],
            capture_output=True,
            text=True,
            timeout=1.5,
        )
        if res.returncode == 0 and res.stdout.strip():
            parts = [p.strip() for p in res.stdout.strip().splitlines()[0].split(",")]
            if len(parts) >= 4:
                name = parts[0]
                used = int(float(parts[1]))
                total = max(1, int(float(parts[2])))
                util = int(float(parts[3]))
                temp = float(parts[4]) if len(parts) >= 5 else None
                return GpuStats(name=name, vram_used=used, vram_total=total, util=util, temp=temp)
    except Exception:
        pass
    return None


class SystemMonitor:
    """Non-blocking CPU & RAM telemetry reader via /proc."""

    def __init__(self) -> None:
        self._prev_total = 0
        self._prev_idle = 0
        self._read_cpu_raw()

    def _read_cpu_raw(self) -> Tuple[int, int]:
        try:
            with open("/proc/stat", "r", encoding="utf-8") as f:
                parts = f.readline().split()
            if parts and parts[0] == "cpu":
                vals = [int(x) for x in parts[1:]]
                idle = vals[3] + (vals[4] if len(vals) > 4 else 0)
                return sum(vals), idle
        except Exception:
            pass
        return 0, 0

    def sample(self) -> SysStats:
        total, idle = self._read_cpu_raw()
        dt = total - self._prev_total
        di = idle - self._prev_idle
        self._prev_total, self._prev_idle = total, idle
        cpu_pct = int(round(100.0 * (dt - di) / dt)) if dt > 0 else 0
        cpu_pct = max(0, min(100, cpu_pct))

        mem_total = 1
        mem_avail = 0
        try:
            with open("/proc/meminfo", "r", encoding="utf-8") as f:
                for line in f:
                    if line.startswith("MemTotal:"):
                        mem_total = max(1, int(line.split()[1]) // 1024)
                    elif line.startswith("MemAvailable:"):
                        mem_avail = int(line.split()[1]) // 1024
        except Exception:
            pass
        mem_used = max(0, mem_total - mem_avail)

        try:
            load_1m = os.getloadavg()[0]
        except OSError:
            load_1m = 0.0

        return SysStats(cpu_pct=cpu_pct, ram_used_mb=mem_used, ram_total_mb=mem_total, load_1m=load_1m)


def format_gpu_line(stats: Optional[GpuStats]) -> str:
    if not stats:
        return "GPU: nvidia-smi unavailable"
    temp_str = f" | Temp: {stats.temp:.0f}°C" if stats.temp is not None else ""
    return f"GPU: {stats.name} | VRAM: {stats.vram_used}/{stats.vram_total} MiB | Load: {stats.util}%{temp_str}"


def format_sys_line(sys_stats: SysStats) -> str:
    return (
        f"CPU: {sys_stats.cpu_pct}% (load {sys_stats.load_1m:.2f}) | "
        f"RAM: {sys_stats.ram_used_mb / 1024:.1f}/{sys_stats.ram_total_mb / 1024:.1f} GiB"
    )


def make_sparkline(values: Deque[int], width: int) -> str:
    if width <= 0:
        return ""
    if not values:
        return "▁" * width
    tail = list(values)[-width:]
    pad = " " * max(0, width - len(tail))
    chars = []
    for v in tail:
        idx = int(round(max(0, min(100, v)) / 100.0 * (len(SPARK_CHARS) - 1)))
        chars.append(SPARK_CHARS[idx])
    return pad + "".join(chars)


def start_daemon(svc: Service) -> Tuple[str, str]:
    STATE_DIR.mkdir(parents=True, exist_ok=True)
    if get_service_status(svc)[0] != "stopped":
        return "info", f"{svc.name} is already running."
    cmd_path = Path(svc.unit_or_cmd)
    if not cmd_path.exists():
        return "err", f"Not found: {cmd_path}"
    log_path = daemon_log_file(svc)
    with open(log_path, "a", encoding="utf-8") as log_f:
        log_f.write(f"\n=== Start {svc.name} {time.strftime('%Y-%m-%d %H:%M:%S')} ===\n")
        log_f.flush()
        proc = subprocess.Popen(
            [str(cmd_path)],
            stdin=subprocess.DEVNULL,
            stdout=log_f,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
    daemon_pid_file(svc).write_text(str(proc.pid), encoding="utf-8")
    return "ok", f"{svc.name} started in background (PID {proc.pid}). Log: {log_path}"


def stop_daemon(svc: Service) -> Tuple[str, str]:
    pid = read_daemon_pid(svc)
    stopped = False
    if pid is not None:
        try:
            os.killpg(os.getpgid(pid), signal.SIGTERM)
            stopped = True
        except OSError:
            pass
    if not stopped and svc.pkill_pattern:
        res = subprocess.run(["pkill", "-f", svc.pkill_pattern], capture_output=True)
        stopped = res.returncode == 0
    pid_file = daemon_pid_file(svc)
    if pid_file.exists():
        pid_file.unlink(missing_ok=True)
    if stopped:
        return "ok", f"{svc.name} stopped."
    return "info", f"{svc.name} was not running."


def run_interactive_cmd(stdscr, cmd: List[str], pause: bool = False, banner: str = "") -> int:
    """Suspend curses for interactive tools, sudo prompts, or readable command output."""
    curses.def_prog_mode()
    curses.endwin()
    try:
        if banner:
            print(f"\n{banner}\n", flush=True)
        res = subprocess.run(cmd)
        if pause:
            try:
                input("\nPress Enter to return to Cúpula Central...")
            except EOFError:
                pass
        return res.returncode
    finally:
        curses.reset_prog_mode()
        stdscr.refresh()


def stop_service_now(stdscr, svc: Service) -> bool:
    if svc.kind == "daemon":
        return stop_daemon(svc)[0] == "ok"
    if svc.kind == "systemd_user":
        res = subprocess.run(["systemctl", "--user", "stop", svc.unit_or_cmd], capture_output=True)
        return res.returncode == 0
    if svc.kind == "systemd_system":
        return run_interactive_cmd(stdscr, ["sudo", "systemctl", "stop", svc.unit_or_cmd]) == 0
    return False


def toggle_service(stdscr, svc: Service) -> Tuple[str, str]:
    state, _ = get_service_status(svc)
    active = state in ("active", "starting")

    if not active and svc.exclusive_with:
        other = get_service(svc.exclusive_with)
        if other and get_service_status(other)[0] != "stopped":
            stop_service_now(stdscr, other)

    if svc.kind == "daemon":
        return stop_daemon(svc) if active else start_daemon(svc)

    if svc.kind == "systemd_user":
        action = "stop" if active else "start"
        cmd = ["systemctl", "--user", action]
        if action == "start":
            cmd.append("--no-block")
        cmd.append(svc.unit_or_cmd)
        res = subprocess.run(cmd, capture_output=True, text=True)
        if res.returncode != 0:
            return "err", f"Failed to {action} {svc.name}: {res.stderr.strip() or res.stdout.strip()}"
        if action == "start":
            return "ok", f"{svc.name}: starting in background..."
        return "ok", f"{svc.name}: stopped."

    if svc.kind == "systemd_system":
        action = "stop" if active else "start"
        cmd = ["sudo", "systemctl", action]
        if action == "start":
            cmd.append("--no-block")
        cmd.append(svc.unit_or_cmd)
        banner = f"{'Stopping' if active else 'Starting'} {svc.name} ({svc.unit_or_cmd}) — sudo password may be required:"
        rc = run_interactive_cmd(stdscr, cmd, banner=banner)
        if rc == 0:
            if action == "start":
                return "ok", f"{svc.name}: starting in background (verifying model, wait ~20-40s)..."
            return "ok", f"{svc.name}: stopped."
        return "err", f"Failed to {action} {svc.name} (rc={rc})."

    return "err", "Unsupported service type."


def stop_all_ai(stdscr) -> Tuple[str, str]:
    stopped_names: List[str] = []
    for sid in AI_STOP_ALL_IDS:
        svc = get_service(sid)
        if svc and get_service_status(svc)[0] != "stopped":
            if stop_service_now(stdscr, svc):
                stopped_names.append(svc.name)
    vram_script = BIN_DIR / "liberar_vram"
    vram_note = ""
    if vram_script.exists():
        rc = run_interactive_cmd(stdscr, [str(vram_script)])
        vram_note = " + VRAM freed" if rc == 0 else f" (liberar_vram rc={rc})"
    if stopped_names:
        return "ok", f"Stopped {', '.join(stopped_names)}{vram_note}."
    return "info", f"No AI models were running{vram_note}."


def run_tool_action(stdscr, tool: ToolAction) -> Tuple[str, str]:
    if tool.id == "stop-ai":
        return stop_all_ai(stdscr)
    if tool.id == "vram":
        script = BIN_DIR / "liberar_vram"
        if not script.exists():
            return "err", f"Not found: {script}"
        rc = run_interactive_cmd(stdscr, [str(script)])
        return ("ok", "VRAM freed.") if rc == 0 else ("err", f"liberar_vram exited with code {rc}.")
    if tool.id == "ctx":
        script = BIN_DIR / "vram_context_manager"
        if not script.exists():
            return "err", f"Not found: {script}"
        rc = run_interactive_cmd(stdscr, [str(script)], pause=True)
        return ("ok", "VRAM context check finished.") if rc == 0 else ("err", f"vram_context_manager exited with code {rc}.")
    if tool.id == "backup":
        script = BIN_DIR / "restic-home-backup.sh"
        if not script.exists():
            return "err", f"Not found: {script}"
        rc = run_interactive_cmd(stdscr, [str(script)], pause=True)
        return ("ok", "Restic backup completed.") if rc == 0 else ("err", f"Backup exited with code {rc}.")
    return "err", f"Unknown tool: {tool.id}"


def open_service_url(svc: Service) -> Tuple[str, str]:
    if not svc.web_url:
        return "info", f"{svc.name} has no web UI."
    state, _ = get_service_status(svc)
    if state != "active":
        return "info", f"{svc.name} is not active yet — press Enter to start it first."
    opener = shutil.which("xdg-open")
    if not opener:
        return "err", "xdg-open not found in PATH."
    try:
        subprocess.Popen(
            [opener, svc.web_url],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        return "ok", f"Opening {svc.name} web UI ({svc.web_url}) in browser..."
    except OSError as exc:
        return "err", f"Failed to open {svc.web_url}: {exc}"


def get_logs(svc: Service, lines: int = 18) -> List[str]:
    if svc.kind == "daemon":
        log_path = daemon_log_file(svc)
        if not log_path.exists():
            return [f"(No logs yet in {log_path})"]
        content = log_path.read_text(encoding="utf-8", errors="replace").splitlines()
        return content[-lines:] if content else ["(Empty log)"]

    cmd = ["journalctl", "-n", str(lines), "--no-pager"]
    if svc.kind == "systemd_user":
        cmd += ["--user", "-u", svc.unit_or_cmd]
    else:
        cmd += ["-u", svc.unit_or_cmd]
    res = subprocess.run(cmd, capture_output=True, text=True)
    out = res.stdout.strip().splitlines()
    return out if out else [res.stderr.strip() or "(No log entries)"]


def safe_addnstr(stdscr, y: int, x: int, text: str, max_len: int, attr: int = 0) -> None:
    """Write to curses safely without overflowing edges or the bottom-right cell."""
    h, w = stdscr.getmaxyx()
    if y < 0 or y >= h or x < 0 or x >= w:
        return
    avail = (w - x - 1) if y == h - 1 else (w - x)
    n = min(max_len, avail)
    if n <= 0:
        return
    try:
        stdscr.addnstr(y, x, text, n, attr)
    except curses.error:
        pass


def draw_box(
    stdscr,
    y: int,
    x: int,
    h: int,
    w: int,
    title: str = "",
    right_title: str = "",
    border_attr: int = 0,
    title_attr: int = 0,
    right_attr: Optional[int] = None,
    heavy: bool = False,
) -> None:
    """Draw a rounded (or heavy highlighted) Unicode box panel."""
    if h < 2 or w < 4:
        return
    tl, tr, bl, br, hz, vt = ("┏", "┓", "┗", "┛", "━", "┃") if heavy else ("╭", "╮", "╰", "╯", "─", "│")
    inner_w = w - 2
    safe_addnstr(stdscr, y, x, tl + hz * inner_w + tr, w, border_attr)
    if title:
        label = f" {title} "
        safe_addnstr(stdscr, y, x + 2, label, max(1, inner_w - 2), title_attr)
    if right_title:
        rlabel = f" {right_title} "
        rx = x + w - 2 - len(rlabel)
        if rx > x + len(title) + 4:
            safe_addnstr(stdscr, y, rx, rlabel, len(rlabel), right_attr if right_attr is not None else title_attr)
    for row in range(y + 1, y + h - 1):
        safe_addnstr(stdscr, row, x, vt, 1, border_attr)
        safe_addnstr(stdscr, row, x + w - 1, vt, 1, border_attr)
    safe_addnstr(stdscr, y + h - 1, x, bl + hz * inner_w + br, w, border_attr)


def make_bar(ratio: float, width: int) -> str:
    clamped = max(0.0, min(1.0, ratio))
    filled = int(round(clamped * width))
    return "█" * filled + "░" * (width - filled)


def usage_color(ratio: float) -> int:
    if ratio >= 0.85:
        return curses.color_pair(2)
    if ratio >= 0.60:
        return curses.color_pair(4)
    return curses.color_pair(1)


def draw_tui(stdscr) -> None:
    curses.curs_set(0)
    curses.use_default_colors()
    theme_idx = 0
    apply_theme(THEMES[theme_idx])

    stdscr.nodelay(True)
    stdscr.timeout(ANIM_INTERVAL_MS)

    view = "HOME"  # "HOME" | "AI" | "DSH" | "SYS" | "TOOLS"
    menu_idx = 0
    item_idx = 0
    show_logs = False
    pending_confirm: Optional[ToolAction] = None
    status_kind = "info"
    status_msg = "Use arrows + Enter (or 1-4) to open a section. 't' cycles theme. 'q' quits."

    c_green = curses.color_pair(1)
    c_red = curses.color_pair(2)
    c_primary = curses.color_pair(3)
    c_yellow = curses.color_pair(4)
    c_accent = curses.color_pair(5)
    c_dim = curses.color_pair(6) | curses.A_DIM

    sys_mon = SystemMonitor()
    gpu_hist: Deque[int] = deque(maxlen=20)
    cpu_hist: Deque[int] = deque(maxlen=20)

    frame_idx = 0
    last_poll = 0.0
    force_poll = True
    statuses: Dict[str, Tuple[str, str]] = {svc.id: ("stopped", "...") for svc in SERVICES}
    gpu: Optional[GpuStats] = None
    sys_stats = sys_mon.sample()

    section_titles = {sec.id: sec.title for sec in SECTIONS}

    while True:
        now = time.monotonic()
        if force_poll or (now - last_poll) >= POLL_INTERVAL_SEC:
            statuses = {svc.id: get_service_status(svc) for svc in SERVICES}
            gpu = get_gpu_stats()
            sys_stats = sys_mon.sample()
            if gpu:
                gpu_hist.append(gpu.util)
            cpu_hist.append(sys_stats.cpu_pct)
            last_poll = now
            force_poll = False

        stdscr.erase()
        h, w = stdscr.getmaxyx()

        active_total = sum(1 for st, _ in statuses.values() if st == "active")
        margin = 1 if w >= 60 else 0
        box_w = max(20, w - margin * 2)
        y = 0

        # --- Header with spinning 3D Star of David ---
        depth_attrs = (c_accent, c_primary, c_primary | curses.A_BOLD)
        breadcrumb = "Main Menu" if view == "HOME" else f"Main Menu  ›  {section_titles.get(view, view)}"
        theme_tag = f"Theme: {THEMES[theme_idx].name}"

        if h >= 25 and box_w >= 58:
            draw_box(stdscr, y, margin, 9, box_w, border_attr=c_primary)
            for r_idx, row_cells in enumerate(STAR_FRAMES_HD[frame_idx]):
                for c_idx, (ch_cell, depth) in enumerate(row_cells):
                    if ch_cell != "⠀":
                        safe_addnstr(stdscr, y + 1 + r_idx, margin + 2 + c_idx, ch_cell, 1, depth_attrs[depth])

            title_x = margin + 19
            title_avail = max(1, margin + box_w - 2 - title_x)
            safe_addnstr(stdscr, y + 2, title_x, "◈ CÚPULA CENTRAL", title_avail, c_primary | curses.A_BOLD)
            if box_w >= 76:
                tx = margin + box_w - 2 - len(theme_tag)
                if tx > title_x + 20:
                    safe_addnstr(stdscr, y + 2, tx, theme_tag, len(theme_tag), c_dim)
            safe_addnstr(stdscr, y + 3, title_x, "Local AI, DSH & Workstation Control Center", title_avail, c_dim)
            safe_addnstr(stdscr, y + 4, title_x, "─" * min(42, title_avail), title_avail, c_dim)
            pill = f"● {active_total}/{len(SERVICES)} active  │  {time.strftime('%H:%M:%S')}"
            pill_attr = (c_green if active_total > 0 else c_dim) | curses.A_BOLD
            safe_addnstr(stdscr, y + 5, title_x, pill, title_avail, pill_attr)
            safe_addnstr(stdscr, y + 6, title_x, breadcrumb, title_avail, c_accent | curses.A_BOLD)
            y += 9
        elif h >= 20 and box_w >= 52:
            draw_box(stdscr, y, margin, 7, box_w, border_attr=c_primary)
            for r_idx, row_cells in enumerate(STAR_FRAMES_MD[frame_idx]):
                for c_idx, (ch_cell, depth) in enumerate(row_cells):
                    if ch_cell != "⠀":
                        safe_addnstr(stdscr, y + 1 + r_idx, margin + 2 + c_idx, ch_cell, 1, depth_attrs[depth])

            title_x = margin + 15
            title_avail = max(1, margin + box_w - 2 - title_x)
            safe_addnstr(stdscr, y + 2, title_x, "◈ CÚPULA CENTRAL", title_avail, c_primary | curses.A_BOLD)
            safe_addnstr(stdscr, y + 3, title_x, breadcrumb, title_avail, c_accent | curses.A_BOLD)
            pill = f"● {active_total}/{len(SERVICES)} active  │  {time.strftime('%H:%M:%S')}"
            pill_attr = (c_green if active_total > 0 else c_dim) | curses.A_BOLD
            safe_addnstr(stdscr, y + 4, title_x, pill, title_avail, pill_attr)
            y += 7
        elif h >= 14 and box_w >= 46:
            draw_box(stdscr, y, margin, 3, box_w, border_attr=c_primary)
            mini = STAR_MINI_FRAMES[frame_idx % len(STAR_MINI_FRAMES)]
            safe_addnstr(stdscr, y + 1, margin + 2, mini, 1, c_accent | curses.A_BOLD)
            safe_addnstr(stdscr, y + 1, margin + 4, f"CÚPULA CENTRAL · {breadcrumb}", max(1, box_w - 28), c_primary | curses.A_BOLD)
            pill = f"● {active_total}/{len(SERVICES)} │ {time.strftime('%H:%M:%S')}"
            pill_x = margin + box_w - 2 - len(pill)
            if pill_x > margin + 22:
                pill_attr = (c_green if active_total > 0 else c_dim) | curses.A_BOLD
                safe_addnstr(stdscr, y + 1, pill_x, pill, len(pill), pill_attr)
            y += 3
        else:
            mini = STAR_MINI_FRAMES[frame_idx % len(STAR_MINI_FRAMES)]
            title = f" {mini} CÚPULA CENTRAL · {breadcrumb} ({active_total}/{len(SERVICES)}) "
            safe_addnstr(stdscr, 0, 0, title.ljust(w), w, c_primary | curses.A_REVERSE | curses.A_BOLD)
            y += 1

        # --- Side-by-Side Telemetry: GPU + SYSTEM (CPU/RAM + Sparklines) ---
        if h >= 18 and box_w >= 86:
            tel_h = 5
            gap = 2
            gpu_w = int((box_w - gap) * 0.56)
            sys_w = box_w - gap - gpu_w
            sys_x = margin + gpu_w + gap

            temp_label = f"{gpu.temp:.0f}°C" if (gpu and gpu.temp is not None) else ""
            draw_box(stdscr, y, margin, tel_h, gpu_w, title="GPU", right_title=temp_label, border_attr=c_dim, title_attr=c_primary | curses.A_BOLD)
            if gpu:
                safe_addnstr(stdscr, y + 1, margin + 2, gpu.name, gpu_w - 4, curses.A_BOLD)
                vram_r = gpu.vram_used / gpu.vram_total
                util_r = gpu.util / 100.0
                vram_gb = f"{gpu.vram_used / 1024:.1f}/{gpu.vram_total / 1024:.1f} GiB"
                bw = max(8, min(18, gpu_w - 26))
                safe_addnstr(stdscr, y + 2, margin + 2, "VRAM ", 5, c_dim)
                safe_addnstr(stdscr, y + 2, margin + 7, make_bar(vram_r, bw), bw, usage_color(vram_r))
                safe_addnstr(stdscr, y + 2, margin + 8 + bw, vram_gb, max(1, gpu_w - 10 - bw), curses.A_NORMAL)

                safe_addnstr(stdscr, y + 3, margin + 2, "LOAD ", 5, c_dim)
                safe_addnstr(stdscr, y + 3, margin + 7, make_bar(util_r, bw), bw, usage_color(util_r))
                pct_str = f"{gpu.util:>3}%"
                safe_addnstr(stdscr, y + 3, margin + 8 + bw, pct_str, 4, curses.A_NORMAL)
                sp_x = margin + 13 + bw
                sp_w = min(14, margin + gpu_w - 2 - sp_x)
                if sp_w >= 4:
                    safe_addnstr(stdscr, y + 3, sp_x, make_sparkline(gpu_hist, sp_w), sp_w, c_primary)
            else:
                safe_addnstr(stdscr, y + 2, margin + 2, "nvidia-smi unavailable", gpu_w - 4, c_dim)

            load_label = f"load {sys_stats.load_1m:.2f}"
            draw_box(stdscr, y, sys_x, tel_h, sys_w, title="SYSTEM", right_title=load_label, border_attr=c_dim, title_attr=c_accent | curses.A_BOLD)
            cpu_r = sys_stats.cpu_pct / 100.0
            ram_r = sys_stats.ram_used_mb / max(1, sys_stats.ram_total_mb)
            ram_gb = f"{sys_stats.ram_used_mb / 1024:.1f}/{sys_stats.ram_total_mb / 1024:.1f}G"
            sbw = max(6, min(14, sys_w - 22))
            safe_addnstr(stdscr, y + 1, sys_x + 2, "CPU  ", 5, c_dim)
            safe_addnstr(stdscr, y + 1, sys_x + 7, make_bar(cpu_r, sbw), sbw, usage_color(cpu_r))
            safe_addnstr(stdscr, y + 1, sys_x + 8 + sbw, f"{sys_stats.cpu_pct:>3}%", 4, curses.A_NORMAL)

            safe_addnstr(stdscr, y + 2, sys_x + 2, "RAM  ", 5, c_dim)
            safe_addnstr(stdscr, y + 2, sys_x + 7, make_bar(ram_r, sbw), sbw, usage_color(ram_r))
            safe_addnstr(stdscr, y + 2, sys_x + 8 + sbw, ram_gb, max(1, sys_w - 10 - sbw), curses.A_NORMAL)

            sp_w2 = max(4, min(20, sys_w - 10))
            safe_addnstr(stdscr, y + 3, sys_x + 2, "HIST ", 5, c_dim)
            safe_addnstr(stdscr, y + 3, sys_x + 7, make_sparkline(cpu_hist, sp_w2), sp_w2, c_accent)
            y += tel_h
        elif h >= 16 and box_w >= 54:
            gpu_h = 4
            temp_label = f"{gpu.temp:.0f}°C" if (gpu and gpu.temp is not None) else ""
            draw_box(stdscr, y, margin, gpu_h, box_w, title="GPU & SYSTEM", right_title=temp_label, border_attr=c_dim, title_attr=c_primary | curses.A_BOLD)
            safe_addnstr(stdscr, y + 1, margin + 2, format_gpu_line(gpu), box_w - 4, curses.A_BOLD)
            safe_addnstr(stdscr, y + 2, margin + 2, format_sys_line(sys_stats), box_w - 4, c_dim)
            y += gpu_h
        else:
            safe_addnstr(stdscr, y, margin + 1, f"{format_gpu_line(gpu)} | CPU {sys_stats.cpu_pct}%", max(1, box_w - 2), c_primary)
            y += 1

        # --- Body: 2x2 Bento Grid Main Menu OR Active Section ---
        if view == "HOME":
            avail_h = h - 2 - y
            if box_w >= 64 and avail_h >= 10:
                gap_x = 2
                card_w = (box_w - gap_x) // 2
                card_h = min(6, max(5, avail_h // 2))
                sec_colors = {"AI": c_primary, "DSH": c_accent, "SYS": c_yellow, "TOOLS": c_green}

                for idx, sec in enumerate(SECTIONS):
                    grid_r, grid_c = divmod(idx, 2)
                    cx = margin + grid_c * (card_w + gap_x)
                    cy = y + grid_r * card_h
                    if cy + card_h > h - 2:
                        break
                    is_sel = idx == menu_idx
                    sc = sec_colors.get(sec.id, c_primary)

                    if sec.id == "TOOLS":
                        badge = f"{len(TOOLS)} tools"
                        badge_attr = (sc if is_sel else c_dim) | curses.A_BOLD
                        preview = "Enter or 4 to open tools"
                        preview_attr = c_primary if is_sel else c_dim
                    else:
                        sec_svcs = services_in_section(sec.id)
                        act_names = [s.name for s in sec_svcs if statuses[s.id][0] == "active"]
                        start_names = [s.name for s in sec_svcs if statuses[s.id][0] == "starting"]
                        dot = "●" if act_names else ("◐" if start_names else "○")
                        badge = f"{dot} {len(act_names)}/{len(sec_svcs)}"
                        badge_attr = (c_green if act_names else (c_yellow if start_names else c_dim)) | curses.A_BOLD
                        if act_names:
                            preview = "  ".join(f"● {n}" for n in act_names)
                            preview_attr = c_green | curses.A_BOLD
                        elif start_names:
                            preview = "  ".join(f"◐ {n}" for n in start_names)
                            preview_attr = c_yellow | curses.A_BOLD
                        else:
                            preview = "Idle · no active services"
                            preview_attr = c_dim

                    b_attr = (sc | curses.A_BOLD) if is_sel else c_dim
                    t_attr = (sc | curses.A_BOLD) if is_sel else (c_dim | curses.A_BOLD)
                    title_str = f"[{sec.key}] {sec.icon} {sec.title}"
                    draw_box(
                        stdscr,
                        cy,
                        cx,
                        card_h,
                        card_w,
                        title=title_str,
                        right_title=badge,
                        border_attr=b_attr,
                        title_attr=t_attr,
                        right_attr=badge_attr,
                        heavy=is_sel,
                    )
                    inner = max(1, card_w - 4)
                    safe_addnstr(stdscr, cy + 1, cx + 2, sec.line1, inner, curses.A_BOLD if is_sel else c_dim)
                    safe_addnstr(stdscr, cy + 2, cx + 2, sec.line2, inner, c_dim)
                    prev_y = cy + card_h - 2
                    if prev_y > cy + 2:
                        safe_addnstr(stdscr, prev_y, cx + 2, preview, inner, preview_attr)
                y += card_h * 2
            else:
                for idx, sec in enumerate(SECTIONS):
                    if y >= h - 2:
                        break
                    is_sel = idx == menu_idx
                    line = f"{'▸' if is_sel else ' '} [{sec.key}] {sec.icon} {sec.title}"
                    safe_addnstr(stdscr, y, 1, line, w - 2, (curses.A_REVERSE if is_sel else 0) | curses.A_BOLD)
                    y += 1

        elif view == "TOOLS":
            item_idx = max(0, min(item_idx, len(TOOLS) - 1))
            t_box_h = len(TOOLS) + 3
            if y + t_box_h <= h - 2 and box_w >= 46:
                draw_box(
                    stdscr,
                    y,
                    margin,
                    t_box_h,
                    box_w,
                    title="QUICK TOOLS",
                    right_title="Enter: run · Esc: menu",
                    border_attr=c_dim,
                    title_attr=c_green | curses.A_BOLD,
                )
                safe_addnstr(stdscr, y + 1, margin + 4, "TOOL", 18, c_dim | curses.A_BOLD)
                safe_addnstr(stdscr, y + 1, margin + 24, "ACTION", 36, c_dim | curses.A_BOLD)
                if box_w >= 86:
                    safe_addnstr(stdscr, y + 1, margin + 62, "DETAILS", box_w - 64, c_dim | curses.A_BOLD)

                for idx, tool in enumerate(TOOLS):
                    row = y + 2 + idx
                    is_sel = idx == item_idx
                    row_attr = curses.A_REVERSE if is_sel else curses.A_NORMAL
                    if is_sel:
                        safe_addnstr(stdscr, row, margin + 1, " " * (box_w - 2), box_w - 2, curses.A_REVERSE)
                    ptr = "▸" if is_sel else " "
                    safe_addnstr(stdscr, row, margin + 2, ptr, 1, (c_accent | curses.A_REVERSE | curses.A_BOLD) if is_sel else c_dim)
                    i_col = c_red if tool.confirm else c_green
                    safe_addnstr(stdscr, row, margin + 4, tool.icon, 1, i_col | curses.A_BOLD | (curses.A_REVERSE if is_sel else 0))
                    tag = f"{tool.name}" + (" *" if tool.confirm else "")
                    safe_addnstr(stdscr, row, margin + 6, f"{tag:<17}", 17, row_attr | curses.A_BOLD)
                    safe_addnstr(stdscr, row, margin + 24, tool.summary, min(36, max(1, box_w - 26)), row_attr)
                    if box_w >= 86:
                        safe_addnstr(stdscr, row, margin + 62, tool.note, max(1, box_w - 64), row_attr if is_sel else c_dim)
                y += t_box_h
            else:
                for idx, tool in enumerate(TOOLS):
                    if y >= h - 2:
                        break
                    is_sel = idx == item_idx
                    safe_addnstr(stdscr, y, 1, f"{'▸' if is_sel else ' '} {tool.icon} {tool.name}", w - 2, (curses.A_REVERSE if is_sel else 0) | curses.A_BOLD)
                    y += 1

        else:
            sec_svcs = services_in_section(view)
            item_idx = max(0, min(item_idx, max(0, len(sec_svcs) - 1)))
            svc_box_h = len(sec_svcs) + 3
            if y + svc_box_h <= h - 2 and box_w >= 46:
                draw_box(
                    stdscr,
                    y,
                    margin,
                    svc_box_h,
                    box_w,
                    title=section_titles.get(view, view),
                    right_title="Enter: toggle · o: web · Esc: menu",
                    border_attr=c_dim,
                    title_attr=c_primary | curses.A_BOLD,
                )
                hdr_y = y + 1
                safe_addnstr(stdscr, hdr_y, margin + 4, "SERVICE", 12, c_dim | curses.A_BOLD)
                safe_addnstr(stdscr, hdr_y, margin + 18, "STATUS", 22, c_dim | curses.A_BOLD)
                if box_w >= 68:
                    safe_addnstr(stdscr, hdr_y, margin + 42, "ENDPOINT", 24, c_dim | curses.A_BOLD)
                if box_w >= 92:
                    safe_addnstr(stdscr, hdr_y, margin + 68, "NOTE", box_w - 70, c_dim | curses.A_BOLD)

                for idx, svc in enumerate(sec_svcs):
                    row = y + 2 + idx
                    state, detail = statuses[svc.id]
                    is_sel = idx == item_idx
                    row_attr = curses.A_REVERSE if is_sel else curses.A_NORMAL
                    if is_sel:
                        safe_addnstr(stdscr, row, margin + 1, " " * (box_w - 2), box_w - 2, curses.A_REVERSE)

                    ptr = "▸" if is_sel else " "
                    safe_addnstr(stdscr, row, margin + 2, ptr, 1, (c_accent | curses.A_REVERSE | curses.A_BOLD) if is_sel else c_dim)
                    safe_addnstr(stdscr, row, margin + 4, svc.icon, 1, (c_primary | curses.A_REVERSE | curses.A_BOLD) if is_sel else c_primary)
                    safe_addnstr(stdscr, row, margin + 6, f"{svc.name:<11}", 11, row_attr | curses.A_BOLD)

                    if state == "active":
                        dot, st_color = "●", c_green
                    elif state == "starting":
                        dot, st_color = "◐", c_yellow
                    else:
                        dot, st_color = "○", c_red
                    st_attr = st_color | curses.A_BOLD | (curses.A_REVERSE if is_sel else 0)
                    safe_addnstr(stdscr, row, margin + 18, f"{dot} {detail:<20}", 22, st_attr)

                    if box_w >= 68:
                        ep = svc.url if svc.url else "—"
                        url_attr = (c_primary | curses.A_REVERSE) if is_sel else (c_primary if svc.url else c_dim)
                        safe_addnstr(stdscr, row, margin + 42, f"{ep:<24}", min(24, box_w - 44), url_attr)
                    if box_w >= 92:
                        safe_addnstr(stdscr, row, margin + 68, svc.note, max(1, box_w - 70), row_attr if is_sel else c_dim)
                y += svc_box_h
            else:
                for idx, svc in enumerate(sec_svcs):
                    if y >= h - 2:
                        break
                    state, detail = statuses[svc.id]
                    is_sel = idx == item_idx
                    dot = "●" if state == "active" else ("◐" if state == "starting" else "○")
                    st_color = c_green if state == "active" else (c_yellow if state == "starting" else c_red)
                    prefix = f"{'▸' if is_sel else ' '} {svc.name:<10} "
                    safe_addnstr(stdscr, y, 1, prefix, w - 2, (curses.A_REVERSE if is_sel else 0) | curses.A_BOLD)
                    safe_addnstr(stdscr, y, 1 + len(prefix), f"{dot} {detail}", max(1, w - 2 - len(prefix)), st_color | curses.A_BOLD)
                    y += 1

            # --- Logs Panel ---
            if show_logs and sec_svcs and y < h - 4:
                svc = sec_svcs[item_idx]
                log_box_h = max(3, h - 2 - y)
                draw_box(
                    stdscr,
                    y,
                    margin,
                    log_box_h,
                    box_w,
                    title=f"LOGS · {svc.name}",
                    border_attr=c_yellow,
                    title_attr=c_yellow | curses.A_BOLD,
                )
                max_log_lines = max(1, log_box_h - 2)
                for i, line in enumerate(get_logs(svc, lines=max_log_lines)):
                    if i >= max_log_lines:
                        break
                    safe_addnstr(stdscr, y + 1 + i, margin + 2, line, max(1, box_w - 4), c_dim)

        # --- Status / Confirmation Bar & Context-Aware Footer ---
        if h >= 3:
            if pending_confirm is not None:
                prompt = f"⚠ Confirm '{pending_confirm.name}'? Press [y] to run, any other key to cancel."
                safe_addnstr(stdscr, h - 2, margin + 1, prompt, max(1, w - margin - 2), c_red | curses.A_BOLD)
            else:
                if status_kind == "ok":
                    s_icon, s_attr = "✓", c_green
                elif status_kind == "err":
                    s_icon, s_attr = "✗", c_red
                else:
                    s_icon, s_attr = "ℹ", c_yellow
                safe_addnstr(stdscr, h - 2, margin + 1, f"{s_icon} {status_msg}", max(1, w - margin - 2), s_attr)

            if view == "HOME":
                keys = [
                    ("↑↓←→", "Navigate"),
                    ("Enter", "Open"),
                    ("1-4", "Jump"),
                    ("t", "Theme"),
                    ("r", "Refresh"),
                    ("q", "Quit"),
                ]
            elif view == "TOOLS":
                keys = [
                    ("↑/↓", "Move"),
                    ("Enter", "Run"),
                    ("Esc/←", "Menu"),
                    ("t", "Theme"),
                    ("q", "Quit"),
                ]
            else:
                keys = [
                    ("↑/↓", "Move"),
                    ("Enter", "Toggle"),
                    ("o", "Web"),
                    ("l", "Logs"),
                    ("Esc/←", "Menu"),
                    ("t", "Theme"),
                    ("r", "Refresh"),
                    ("q", "Quit"),
                ]
            kx = margin + 1
            for k, desc in keys:
                chip = f"[{k}]"
                label = f" {desc}  "
                if kx + len(chip) + len(label) >= w:
                    break
                safe_addnstr(stdscr, h - 1, kx, chip, len(chip), c_primary | curses.A_BOLD)
                kx += len(chip)
                safe_addnstr(stdscr, h - 1, kx, label, len(label), c_dim)
                kx += len(label)

        stdscr.refresh()
        ch = stdscr.getch()
        if ch == -1:
            frame_idx = (frame_idx + 1) % len(STAR_FRAMES_HD)
            continue
        if ch == curses.KEY_RESIZE:
            continue

        # Handle pending [y/N] confirmation first
        if pending_confirm is not None:
            tool_to_run = pending_confirm
            pending_confirm = None
            if ch in (ord("y"), ord("Y")):
                status_kind, status_msg = run_tool_action(stdscr, tool_to_run)
                force_poll = True
            else:
                status_kind, status_msg = "info", f"Cancelled '{tool_to_run.name}'."
            continue

        if ch in (ord("q"), ord("Q")):
            break
        elif ch in (ord("t"), ord("T")):
            theme_idx = (theme_idx + 1) % len(THEMES)
            apply_theme(THEMES[theme_idx])
            status_kind, status_msg = "info", f"Theme switched to {THEMES[theme_idx].name}."
        elif ch in (ord("r"), ord("R")):
            status_kind, status_msg = "info", "Status refreshed."
            force_poll = True
        elif ch in (ord("1"), ord("2"), ord("3"), ord("4")):
            sec = SECTIONS[ch - ord("1")]
            view = sec.id
            menu_idx = ch - ord("1")
            item_idx = 0
            show_logs = False
            status_kind, status_msg = "info", f"Section: {sec.title}."
        elif view == "HOME":
            row, col = divmod(menu_idx, 2)
            if ch in (curses.KEY_UP, ord("k"), curses.KEY_DOWN, ord("j")):
                menu_idx = (row ^ 1) * 2 + col
            elif ch in (curses.KEY_LEFT, ord("h"), curses.KEY_RIGHT, ord("l")):
                menu_idx = row * 2 + (col ^ 1)
            elif ch in (10, 13, curses.KEY_ENTER, ord(" ")):
                sec = SECTIONS[menu_idx]
                view = sec.id
                item_idx = 0
                show_logs = False
                status_kind, status_msg = "info", f"Section: {sec.title}."
        elif view == "TOOLS":
            if ch in (27, curses.KEY_LEFT, curses.KEY_BACKSPACE, 127, ord("m"), ord("M")):
                view = "HOME"
                status_kind, status_msg = "info", "Main Menu."
            elif ch in (curses.KEY_UP, ord("k")):
                item_idx = (item_idx - 1) % len(TOOLS)
            elif ch in (curses.KEY_DOWN, ord("j")):
                item_idx = (item_idx + 1) % len(TOOLS)
            elif ch in (10, 13, curses.KEY_ENTER, ord(" ")):
                chosen = TOOLS[item_idx]
                if chosen.confirm:
                    pending_confirm = chosen
                else:
                    status_kind, status_msg = run_tool_action(stdscr, chosen)
                    force_poll = True
        else:
            sec_svcs = services_in_section(view)
            if ch in (27, curses.KEY_LEFT, curses.KEY_BACKSPACE, 127, ord("m"), ord("M")):
                view = "HOME"
                show_logs = False
                status_kind, status_msg = "info", "Main Menu."
            elif sec_svcs and ch in (curses.KEY_UP, ord("k")):
                item_idx = (item_idx - 1) % len(sec_svcs)
            elif sec_svcs and ch in (curses.KEY_DOWN, ord("j")):
                item_idx = (item_idx + 1) % len(sec_svcs)
            elif sec_svcs and ch in (10, 13, curses.KEY_ENTER, ord(" ")):
                status_kind, status_msg = toggle_service(stdscr, sec_svcs[item_idx])
                force_poll = True
            elif sec_svcs and ch in (ord("o"), ord("O")):
                status_kind, status_msg = open_service_url(sec_svcs[item_idx])
            elif ch in (ord("l"), ord("L")):
                show_logs = not show_logs


def self_test() -> int:
    sys_mon = SystemMonitor()
    time.sleep(0.05)
    sys_stats = sys_mon.sample()
    print("Cúpula Central (TUI) self-test:")
    print(" ", format_gpu_line(get_gpu_stats()))
    print(" ", format_sys_line(sys_stats))
    for sec in SECTIONS:
        if sec.id == "TOOLS":
            print(f"\n  [{sec.key}] {sec.icon} {sec.title} ({len(TOOLS)} tools)")
            continue
        sec_svcs = services_in_section(sec.id)
        print(f"\n  [{sec.key}] {sec.icon} {sec.title}")
        for svc in sec_svcs:
            state, detail = get_service_status(svc)
            dot = "●" if state == "active" else ("◐" if state == "starting" else "○")
            ep = svc.url if svc.url else "—"
            print(f"      {svc.icon} {svc.name:<11} | {dot} {detail:<24} | {ep}")
    return 0


def main() -> int:
    os.environ.setdefault("ESCDELAY", "25")
    ap = argparse.ArgumentParser(description="Cúpula Central — TUI to manage local AI models, DSH, and workstation services.")
    ap.add_argument("--self-test", action="store_true", help="Check service, GPU, CPU and RAM status without opening curses.")
    args = ap.parse_args()
    if args.self_test:
        return self_test()
    curses.wrapper(draw_tui)
    return 0


if __name__ == "__main__":
    sys.exit(main())
