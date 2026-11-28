use std::env;
use std::path::PathBuf;

use fuji_core::ImportFormat;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub photos_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub diagnostics_dir: PathBuf,
    pub backups_dir: PathBuf,
    pub socket_path: PathBuf,
    pub default_wifi_format: ImportFormat,
    pub default_usb_format: ImportFormat,
    pub b2_remote: Option<String>,
    pub wifi_interface: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        let home = env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        let xdg_cache = env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".cache"));
        let xdg_data = env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"));
        let runtime_dir = env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| xdg_cache.join("fuji-bridge"));

        let photos_dir = env::var_os("FUJI_BRIDGE_PHOTOS_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("Pictures/Fuji Bridge"));
        let cache_dir = env::var_os("FUJI_BRIDGE_CACHE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| xdg_cache.join("fuji-bridge"));
        let data_dir = env::var_os("FUJI_BRIDGE_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| xdg_data.join("fuji-bridge"));
        let socket_path = env::var_os("FUJI_BRIDGE_SOCKET")
            .map(PathBuf::from)
            .unwrap_or_else(|| runtime_dir.join("fuji-bridged.sock"));
        let b2_remote = env::var("FUJI_BRIDGE_B2_REMOTE")
            .ok()
            .filter(|s| !s.trim().is_empty());
        let wifi_interface = env::var("FUJI_BRIDGE_WIFI_IFACE")
            .ok()
            .filter(|s| !s.trim().is_empty());

        Self {
            photos_dir,
            cache_dir,
            diagnostics_dir: data_dir.join("diagnostics"),
            backups_dir: data_dir.join("backups"),
            socket_path,
            default_wifi_format: ImportFormat::JpgOnly,
            default_usb_format: ImportFormat::JpgAndRaw,
            b2_remote,
            wifi_interface,
        }
    }
}
