{ config, lib, pkgs, ... }:

let
  cfg = config.programs.fuji-bridge;
in
{
  options.programs.fuji-bridge = {
    enable = lib.mkEnableOption "Fuji Bridge v2 desktop & CLI for Fujifilm cameras";

    package = lib.mkOption {
      type = lib.types.package;
      default = pkgs.fuji-bridge;
      description = "Fuji Bridge package providing fuji-bridged, fuji-bridge-cli, and FujiDesktop.";
    };

    photosDir = lib.mkOption {
      type = lib.types.str;
      default = "${config.home.homeDirectory}/Pictures/Fuji Bridge";
      description = "Destination directory for imported JPEG and RAF files.";
    };

    wifiInterface = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = "Optional Wi-Fi interface name (e.g. wlan0) pinned via SO_BINDTODEVICE for 192.168.0.1.";
    };

    b2 = {
      enable = lib.mkEnableOption "Opt-in Backblaze B2 archival via rclone with dated SHA256SUMS manifests";
      remote = lib.mkOption {
        type = lib.types.str;
        default = "b2:th0rgal-archives/pictures/fuji";
        description = "rclone remote and prefix for cold archival.";
      };
    };

    daemon.enable = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Run fuji-bridged as a systemd user service on graphical sessions.";
    };
  };

  config = lib.mkIf cfg.enable {
    home.packages = [ cfg.package ];

    home.sessionVariables = {
      FUJI_BRIDGE_PHOTOS_DIR = cfg.photosDir;
    }
    // lib.optionalAttrs (cfg.wifiInterface != null) {
      FUJI_BRIDGE_WIFI_IFACE = cfg.wifiInterface;
    }
    // lib.optionalAttrs cfg.b2.enable {
      FUJI_BRIDGE_B2_REMOTE = cfg.b2.remote;
    };

    systemd.user.services.fuji-bridged = lib.mkIf cfg.daemon.enable {
      Unit = {
        Description = "Fuji Bridge local camera daemon (USB PTP, BLE, Wi-Fi, B2)";
        After = [ "graphical-session.target" ];
      };
      Service = {
        ExecStart = "${cfg.package}/bin/fuji-bridged --photos-dir ${lib.escapeShellArg cfg.photosDir}";
        Environment =
          [ "FUJI_BRIDGE_PHOTOS_DIR=${cfg.photosDir}" ]
          ++ lib.optional (cfg.wifiInterface != null) "FUJI_BRIDGE_WIFI_IFACE=${cfg.wifiInterface}"
          ++ lib.optional cfg.b2.enable "FUJI_BRIDGE_B2_REMOTE=${cfg.b2.remote}";
        Restart = "on-failure";
        RestartSec = 3;
      };
      Install = {
        WantedBy = [ "graphical-session.target" ];
      };
    };
  };
}
