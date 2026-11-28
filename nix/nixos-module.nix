{ config, lib, pkgs, ... }:

let
  cfg = config.services.fuji-bridge;
in
{
  options.services.fuji-bridge = {
    enable = lib.mkEnableOption "Fuji Bridge NixOS USB/udev and NetworkManager polkit integration";

    preventGvfsClaim = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Prevent gvfs-gphoto2 from grabbing Fujifilm USB PTP interfaces (VID 0x04cb)
        so fuji-bridged can claim the Still Image bulk interface immediately with zero indexing lag.
      '';
    };

    allowTempWifiProfiles = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Allow members of the networkmanager group to add/activate temporary fuji-bridge-*
        Wi-Fi profiles (for FUJIFILM-xxxx APs) without an interactive polkit prompt.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    hardware.bluetooth.enable = lib.mkDefault true;

    services.udev.extraRules = ''
      # Fujifilm cameras (VID 0x04cb) — grant user-session access via uaccess for nusb raw PTP.
      SUBSYSTEM=="usb", ATTR{idVendor}=="04cb", TAG+="uaccess"${lib.optionalString cfg.preventGvfsClaim '', ENV{ID_GPHOTO2}="0", ENV{GPHOTO2_DRIVER}=""''}
    '';

    security.polkit.extraConfig = lib.mkIf cfg.allowTempWifiProfiles ''
      polkit.addRule(function(action, subject) {
        if ((action.id == "org.freedesktop.NetworkManager.network-control" ||
             action.id == "org.freedesktop.NetworkManager.settings.modify.system" ||
             action.id == "org.freedesktop.NetworkManager.settings.modify.own") &&
            subject.isInGroup("networkmanager")) {
          return polkit.Result.YES;
        }
      });
    '';
  };
}
