# Cúpula Central (`cup` / `CC`)

**Panel de Control Global del PC (System Cockpit)** en terminal, escrito en **Rust** (`ratatui` + `crossterm`) con estética clásica **TempleOS VGA** (`#00AAAA` azul real, bordes dobles dorados `#FFFF55`, acentos cyan `#55FFFF` y doble logo 3D de **TempleOS** —espada y balanza— en Braille reactivo a la carga del sistema).

Diseñado como centro de mando instantáneo para **NixOS + KDE Plasma 6 Wayland + ASUS ROG Strix G16 (AMD Ryzen 9 + NVIDIA RTX)**, manteniendo un consumo mínimo:

| Métrica | Valor real medido |
| :--- | :--- |
| **Binario release** | `3.4 MB` (ejecutable único nativo, sin runtimes) |
| **RAM en uso (RSS)** | `~6.1 MB` con todos los módulos y carátula activos |
| **CPU abierto** | `~1.5%` (2 hilos: UI + worker asíncrono) |
| **Cerrado (`q`)** | `0 MB RAM / 0% CPU` (no deja daemons residentes ni detiene servicios) |

---

## Capturas

### Pantalla de Inicio (Splash 3D — Logo TempleOS Espada & Balanza)
![Splash 3D con logo de TempleOS en Cúpula Central](docs/screenshots/splash.png)

### Menú Principal (Bento 2×2 + Mini Media Player + Oráculos)
![Menú principal de Cúpula Central](docs/screenshots/home.png)

### Media Player (Pear Desktop API + MPRIS2 + Carátula Pixel-Art Truecolor)
![Media Player con carátula pixel-art en Cúpula Central](docs/screenshots/media-player.jpg)

### Hardware, CPU & Ventiladores ASUS ROG
![Panel de CPU, Energía ROG, Temperaturas y Ventiladores](docs/screenshots/hardware.png)

### Paleta de Comandos Fuzzy (`/`)
![Paleta de comandos fuzzy en Cúpula Central](docs/screenshots/palette.png)

---

## Arquitectura de Módulos (4 Dominios → 19 Sub-temas)

### `[1]` SISTEMA
* **CPU & Energía ROG:** Perfil ASUS (`Quiet` / `Balanced` / `Performance`), límite de carga de batería (`60%` / `80%` / `100%`), límite de frecuencia máxima de CPU (`±0.2 GHz`), Turbo Boost, Governor (`performance` / `powersave`), restauración por defecto, medidor de batería/GPU watts, sensores térmicos y RPM de ventiladores ROG (`hwmon`).
* **ROG G614 Control (`rog-g614d`):** Módulo nativo de 3 pestañas vía `/run/rog-g614d.sock` (sin `sudo`): **Aura RGB & 8 LEDs TrueColor** (brillo HID `0x5a`, sliders R/G/B en vivo y 3 presets compartidos en `~/.config/rog-g614/rgb_presets.json`), **Potencia Armoury & GPU MUX** (`CPU PL1/PL2`, `GPU TGP`, `Dynamic Boost`, `Temp Target`, `Panel Overdrive`, `Boot Sound`, `MUX`), y **Curvas de Ventilador** (`CPU`/`GPU`/`MID` con gráfica Braille en vivo + `Auto EC`).
* **NixOS Manager:** Acciones directas sobre `~/nixos-config` (`nh os switch`, `test`, `boot`, `nix flake update`, `nh clean`, `nix store optimise`, `git status`), lista de generaciones y acceso directo en la terminal integrada.
* **System Radar:** Uso de discos (`/` y `/mnt/data`), tráfico de red en vivo (`↓/↑` desde `/proc/net/dev`) y procesos con mayor consumo de VRAM/RAM con terminación segura (`SIGTERM` bajo confirmación `[y/N]`).
* **Puertos & Tailscale:** Puertos TCP en escucha (`ss -tln`) y estado de pares en la malla Tailscale.
* **Discos & USB:** Dispositivos de bloque (`lsblk`) con montaje/desmontaje seguro (`udisksctl`), protegiendo particiones críticas del sistema.

### `[2]` SERVICIOS & IA
* **Local AI:** Control de ComfyUI, Gemma 4, Qwen 3.8, Ollama y OC Gateway (toggle, abrir Web UI con `o`, ver logs cacheados con `l`).
* **DSH Suite:** DSH (`au`), DSH (`main`, mutuamente excluyente en puerto `3080`) y DSH Pet (`GTK4`).
* **System Daemons:** EC Telemetry, GPU Screen Recorder y OpenTabletDriver.
* **Systemd Explorer:** Unidades fallidas (system + user) y servicios activos con reinicio confirmado y visor `journalctl`.

### `[3]` ESCRITORIO
* **Audio:** Volumen PipeWire (`wpctl`), mute y selector de dispositivo de salida.
* **Media Player:** Reproductor estilo teléfono con **carátula pixel-art real (`48×48` Lanczos3 → half-blocks `▀` truecolor)**, soporte nativo para **Pear Desktop API** (`127.0.0.1:26538/api/v1`) y **MPRIS2 universal** (Zen Browser, Spotify, VLC, mpv), barra de progreso en vivo, seek `±10s`, selector de reproductor (`Tab`) y lanzador directo de Pear Desktop (`o`).
* **Pantalla:** Brillo de pantalla (`brightnessctl`/`sysfs`) y tasa de refresco por monitor KDE Wayland (`60/120/180Hz` vía `kscreen-doctor`).
* **Conectividad:** Wi-Fi (`nmcli`), Bluetooth (`bluetoothctl`), dispositivos Bluetooth emparejados y Tailscale VPN (con fallback automático a `sudo` estilizado cuando se requiere elevación).

### `[4]` ACCIONES
* **Escenas (1 Tecla):** Presets configurables (*Modo Gaming*, *Modo IA / Dev*, *Modo Silencio* y escenas personalizadas en TOML).
* **Herramientas & Backups:** *Stop All AI*, *Free VRAM*, *VRAM Context*, *Restic Backup* y herramientas del usuario.
* **Terminal Integrada (`:`):** Shell interactiva con salida en streaming, `cd` persistente, historial (`↑/↓`), cancelación (`Ctrl+C`) y modo `!cmd` para abrir apps TUI completas (`!btop`, `!nvim`).
* **Energía & Sesión:** Bloquear sesión, suspender, reiniciar, reiniciar a BIOS/UEFI y apagar (todas con confirmación `[y/N]`).
* **Notas Rápidas:** Bloc de notas persistente en `~/.local/share/cupula/notes.md`.

### Extras TempleOS
* **Motor nativo en HolyC (`holyc/god_oracle.HC`) enlazado en `cup`:** `build.rs` compila el `GodFifo` circular de TempleOS (`GodFifoInit`, `GodBitsIns`, `GodBits`, `GodPick`) a código máquina `x86_64` real con `hcc -c -fPIC` y lo enlaza estáticamente dentro de `cup` para impulsar **`F7` (Biblia)** y **`F8` (*Tractatus*)** exactamente como en TempleOS (sin PRNG, solo bits hardware `RDTSC`).
* **Módulo JIT (`holyc/cupula_temple.HC`) + REPL interactivo (`hcc -repl`):** accesibles desde **`[4] ACCIONES → Herramientas & Backups`** o la **Paleta (`/`)** buscando `holyc`.
* **Oráculos bilingües alimentados por `RDTSC` (`GodFifo` en HolyC, sin PRNG):**
  * `F7` / `Ctrl+F7`: Biblia bilingüe (Reina-Valera 1960 + KJV — 31,102 versículos).
  * `F8` / `Ctrl+F8`: Wittgenstein *Tractatus Logico-Philosophicus* (526 proposiciones ES + EN).

---

## Instalación y Uso

```bash
# Compilar e instalar en ~/.local/bin/cup
cargo test
cargo build --release
ln -sf "$(pwd)/target/release/cup" ~/.local/bin/cup

# Comandos
cup               # Abrir el panel de control interactivo
cup --self-test   # Diagnóstico rápido (GPU, CPU/RAM, Hardware, Desktop, Discos, Servicios)
cup --init-config # Generar plantilla ~/.config/cupula/config.toml
```

### Integración recomendada en KDE Plasma 6 (tecla física ROG M5)
La aplicación está pensada para lanzarse en una ventana **Kitty sin bordes** (`132×38`, fondo `#00AAAA`) vinculada a un atajo global (por ejemplo la tecla **M5 / `Launch (1)`** en portátiles ASUS ROG):

```bash
kitty --class cupula-central \
  -o remember_window_size=no \
  -o initial_window_width=132c \
  -o initial_window_height=38c \
  -o hide_window_decorations=yes \
  -o background=#00AAAA \
  -o window_padding_width=0 \
  ~/.local/bin/cup
```

---

## Atajos Principales

| Tecla | Acción |
| :--- | :--- |
| `1`–`4` | Abrir cualquiera de los 4 dominios desde el Inicio |
| `5` (en Inicio) | Abrir directo el **Media Player** completo |
| `↑` `↓` `←` `→` / `h j k l` / **Mouse** | Navegar tarjetas, listas, sliders y botones |
| `/` o `Ctrl+K` | Abrir **Paleta de Comandos** fuzzy |
| `:` o `` ` `` | Abrir **Terminal Integrada** |
| `p` / `s` / `[` / `]` | Control multimedia (Play/Pause, Stop, Anterior, Siguiente) |
| `o` | Abrir Web UI del servicio activo (o lanzar Pear Desktop en Media Player) |
| `l` | Mostrar/ocultar logs cacheados del servicio (`PgUp`/`PgDn` o rueda para scroll) |
| `F7` / `F8` | Oráculo Biblia / *Tractatus* (`Ctrl+F7/F8` cita completa) |
| `r` | Refrescar telemetría inmediatamente |
| `?` | Mostrar ayuda de atajos |
| `Esc` / `m` | Volver al dominio anterior / Menú Principal |
| `q` | Salir de **CC** (mantiene todos los servicios en ejecución) |

---

## Estructura del Crate (`cupula-central`)

El proyecto expone tanto el binario `cup` como la librería `cupula_central`:

* `src/catalog.rs` — Dominios, sub-temas, servicios y herramientas.
* `src/config.rs` — Carga y generación de `~/.config/cupula/config.toml`.
* `src/control.rs` — Control de servicios, procesos y acciones.
* `src/extras.rs` — Media Player (Pear Desktop API + MPRIS2 + carátula Lanczos3), discos USB, energía y notas.
* `src/nixos.rs` — Integración con `~/nixos-config`, `nh` y generaciones.
* `src/oracle.rs` — `GodFifo` (`x86_64::_rdtsc()`) y oráculos bilingües.
* `src/radar.rs` — Discos, tráfico de red, puertos TCP, Tailscale y procesos VRAM/RAM.
* `src/rog_g614.rs` — Cliente nativo de `/run/rog-g614d.sock`, Armoury Power/MUX, 8 LEDs TrueColor, presets compartidos y gráfica Braille de curvas fan.
* `src/shell.rs` — Terminal integrada con streaming y `!cmd`.
* `src/star.rs` — Logo 3D de TempleOS (espada y balanza) en Braille reactivo e intro animada.
* `src/system.rs` — ASUS ROG (`asusctl`), AMD CPU, PipeWire, brillo, `kscreen-doctor`, Wi-Fi, Bluetooth y Tailscale.
* `src/systemd_explorer.rs` — Explorador de unidades systemd y `journalctl`.
* `src/telemetry.rs` & `src/worker.rs` — Telemetría asíncrona no bloqueante.
* `src/theme.rs` & `src/tui.rs` — Paleta TempleOS VGA y UI `ratatui`.

La implementación original en Python se conserva archivada en `legacy/ai_tui.py`.
