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

<!-- thin-repo-kit:contributing -->
## Contributing

Pull requests are mechanically triaged into `tier:docs-only`, `tier:mechanical-only` (fast-tracked), and `tier:spec-or-tcb-delta` (30-second Spec Brief + `CODEOWNERS` review):

```bash
turbo-lean cache pull --project-dir desktop/lean && turbo-lean pr-verify --project-dir desktop/lean
```

See [**`CONTRIBUTING.md`**](CONTRIBUTING.md) for the PR lanes & rules, and [**`ROADMAP.md`**](ROADMAP.md) for active tracks to avoid overlapping and self-contained targets ready to grab.
