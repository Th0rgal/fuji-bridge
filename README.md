<p align="center">
  <img src="docs/icon.png" width="128" alt="Fuji Bridge">
</p>

<h1 align="center">Fuji Bridge v2</h1>

<p align="center">
  Local-first photo transfer for Fujifilm X-series cameras on <b>NixOS</b> and <b>Android</b>.<br>
  Over <b>USB-C PTP</b>, <b>Wi-Fi (PTP/IP)</b>, and <b>Bluetooth LE</b> (wake, pairing, settings backup), with native <b>JPEG + RAF</b> pairs, MakerNote recipes, and opt-in <b>Backblaze B2</b> archival.
</p>

> **Looking for the original macOS / iOS Swift app?**  
> v1 is preserved on the [`apple`](https://github.com/Th0rgal/fuji-bridge/tree/apple) branch and the signed [`v1-apple`](https://github.com/Th0rgal/fuji-bridge/releases/tag/v1-apple) tag.

## Architecture

Fuji Bridge v2 shares one audited Rust protocol engine across NixOS and Android:

| Component | Path | Role |
|---|---|---|
| Protocol engine | [`crates/fuji-core`](crates/fuji-core) | Fuji PTP/IP (`192.168.0.1:55740`), raw USB PTP, 512 B realignment, `.part` resume, JPEG (`FF D8..FF D9`) & `.RAF` (`FUJIFILMCCD-RAW `) integrity, JPEG+RAF pair grouping, BLE wake/backup state machines, MakerNote `0x927C` recipe reader, virtual fault-injection body & diagnostics |
| Linux daemon & CLI | [`crates/fuji-daemon`](crates/fuji-daemon) | `fuji-bridged` + `fuji-bridge-cli`: direct `nusb` USB PTP (zero MTP indexing delay), BlueZ D-Bus BLE wake/backup, NetworkManager D-Bus auto-join/restore, `SO_BINDTODEVICE`, SQLite library index, RGBA8 thumbnails, UNIX socket JSON-RPC, opt-in Backblaze B2 archival via `rclone` with dated SHA-256 manifests |
| Pure Lean 4 desktop shell | [`desktop/lean`](desktop/lean) | `fuji-bridge-desktop` (`lean-ui` architecture, zero GTK/WebKit/Electron): Orb Dark (`starship-subtle`) + Quiet Ink Light themes, justified photo grid, `FujiDesktop.Spec` kernel-checked UI invariants (`0 sorryAx`), `--headless-golden` PNG verification |
| Android FFI & App | [`crates/fuji-ffi`](crates/fuji-ffi) + [`android`](android) | UniFFI Kotlin bindings + Jetpack Compose Orb app: `UsbManager` direct bulk PTP, serialized `BluetoothGatt` wake/backup, `WifiNetworkSpecifier` process-bound Wi-Fi, `connectedDevice` Foreground Service, MediaStore publishing, and **Razr 60 Ultra cover-screen** compact mode |
| NixOS & Home Manager | [`flake.nix`](flake.nix), [`nix/`](nix) | `nixosModules.default` (udev `0x04cb` `uaccess` + `ID_GPHOTO2=0` + NetworkManager polkit) and `homeManagerModules.default` (`programs.fuji-bridge` systemd user daemon) |

## Quick Start

### NixOS (`flake.nix`)

Add `fuji-bridge` to your flake inputs, then enable the NixOS udev/polkit module and the Home Manager user daemon:

```nix
# configuration.nix
services.fuji-bridge.enable = true;

# home.nix
programs.fuji-bridge = {
  enable = true;
  libraryDir = "~/Pictures/Fuji Bridge";
  defaultFormat = "jpg_and_raw"; # jpg_only | jpg_and_raw | raw_only
  b2 = {
    enable = true;
    remote = "b2:th0rgal-archives/pictures/fuji";
  };
};
```

CLI commands (communicating with `fuji-bridged` or direct):

```sh
fuji-bridge-cli status
fuji-bridge-cli import-usb --format jpg_and_raw --latest 25
fuji-bridge-cli import-wifi --host 192.168.0.1 --format jpg_and_raw
fuji-bridge-cli archive-b2 --dry-run
fuji-bridge-cli compare   # XApp vs Fuji Bridge fault benchmark
```

### Pure Lean 4 Desktop UI

```sh
turbo-lean cache pull --project-dir desktop/lean || true
cd desktop/lean
turbo-lean --max-memory-mb 6144 build --project-dir . FujiDesktop FujiDesktopSpec fuji-bridge-desktop
turbo-lean --json audit-spec FujiDesktop/Spec.lean
./.lake/build/bin/fuji-bridge-desktop --self-test
./.lake/build/bin/fuji-bridge-desktop --headless-golden /tmp/fuji-dark.png
```

### Android (Kotlin + Compose + UniFFI)

Requires `cargo-ndk`, `aarch64-linux-android` Rust target, Android NDK, and Android SDK 35:

```sh
./android/scripts/build-uniffi-android.sh
./android/scripts/sign-and-install-apk.sh --install
```

### Rehearsing Without a Camera

```sh
# Terminal 1: simulated X100VI with flaky init, size lie, and JPEG+RAF pairs
python3 tools/fakecam.py --flaky --lie --pairs

# Terminal 2: import over loopback
cargo run -p fuji-daemon --bin fuji-bridge-cli -- \
  import-wifi --host 127.0.0.1 --save-dir /tmp/fuji-test --format jpg_and_raw
```

Protocol details, hardware quirks, and the `lean-ui` live Wayland integration roadmap: [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

<sub>MIT licensed. Not affiliated with FUJIFILM Corporation.</sub>

## The Verity Lean Stack

`fuji-bridge` is part of **[The Verity Lean Stack](https://veritylabs.dev/tools)** — an open-source Lean 4 toolchain, runtime, compiler, and verified application ecosystem:

### Core Toolchain & Runtimes

| Repository | Role |
| --- | --- |
| [`Th0rgal/turbo-lean`](https://github.com/Th0rgal/turbo-lean) | Content-addressed incremental Lean 4 build DAG engine, rolling GitHub Release CAS sync (`turbo-lean cache pull` / `push`), shared-RAM CoW Zygote MCP workers, sandboxed `pr-verify` / `ci-verify` with `[verify] protected_paths`, and `audit-spec --proved-runs` / `spec-card` / CPU `fast-check` |
| [`Th0rgal/lean-native`](https://github.com/Th0rgal/lean-native) | Standalone formally verified optimizing compiler backend (`Lean.Compiler.LCNF` → `LNIR0` → `LLVMAst`, `--backend=lnir\|lake-llvm\|hybrid`, offline `lean-native optimize` with `@[csimp]` certs, plus opt-in Metal/CUDA/TPU/MCU targets) |
| [`Th0rgal/lean-sys`](https://github.com/Th0rgal/lean-sys) | Standalone `0 import Lean`, `libleanrt.a`-only verified systems & wire runtime (crash-atomic WAL/CAS/LSM storage, `ShmRing` IPC, zero-copy JSON/JSON-RPC 2.0, HTTP/1.1 Keep-Alive, Landlock sandboxing, and unboxed C-ABI safety gates) |
| [`Th0rgal/lean-ui`](https://github.com/Th0rgal/lean-ui) | Pure Lean 4 GPU-accelerated native UI engine (Wayland, Vulkan 1.3 SDF pipeline, HarfBuzz/FreeType) with `233/233` kernel-checked layout, damage, focus, glyph-atlas, and Shared Verified Widget Kit specifications |

### Verified Compilers, Platforms & Applications

| Repository | Role |
| --- | --- |
| [`Th0rgal/orb`](https://github.com/Th0rgal/orb) | Multi-agent orchestration platform (`OrbCore`, `OrbNode`, `OrbLocald`) backed by a formal Lean 4 decision kernel (`Orb/Kernel.lean`), native desktop shell, and Jetpack Compose Android client |
| [`lfglabs-dev/verity`](https://github.com/lfglabs-dev/verity) | Formally verified EVM smart-contract compiler and embedded DSL in Lean 4 with Solidity import and differential validation |
| [`Th0rgal/lean-ffmpeg`](https://github.com/Th0rgal/lean-ffmpeg) | Standalone in-process Lean 4 multimedia engine (`lffmpeg` / `LeanAV`) with formally verified demuxing, decoding, filters, and muxing |
| [`Th0rgal/folio-photos`](https://github.com/Th0rgal/folio-photos) + [`Th0rgal/fuji-bridge`](https://github.com/Th0rgal/fuji-bridge) *(this repo)* | Sovereign local-first photo library and Fujifilm X-series camera bridge built on `lean-sys`, `lean-ui` desktop shells, and Jetpack Compose Android clients |
| [`Th0rgal/scribe`](https://github.com/Th0rgal/scribe) | Local-first Markdown, LaTeX, and multi-speaker voice notes app with hybrid Lean 4 / `lean-ui` desktop chrome (`ScribeDesktop`), `scribe-locald`, and Android client |
| [`lfglabs-dev/lean-silicon`](https://github.com/lfglabs-dev/lean-silicon) | Traceable Lean 4-to-RTL hardware assurance chain for a physical scalar coprocessor for `leanVM-b` (`LSC-1` and Tiny Tapeout SKY130 `LSC-1µ`) |

<!-- thin-repo-kit:contributing -->
## Contributing

Pull requests are mechanically triaged into `tier:docs-only`, `tier:mechanical-only` (fast-tracked), and `tier:spec-or-tcb-delta` (30-second Spec Brief + `CODEOWNERS` review):

```bash
turbo-lean cache pull --project-dir desktop/lean && turbo-lean pr-verify --project-dir desktop/lean
```

See [**`CONTRIBUTING.md`**](CONTRIBUTING.md) for the PR lanes & rules, and [**`ROADMAP.md`**](ROADMAP.md) for active tracks to avoid overlapping and self-contained targets ready to grab.
