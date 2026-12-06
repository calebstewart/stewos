# The mxctl device daemon, for Logitech HID++ mice with haptic feedback (the
# MX Master 4).
#
# The daemon only manages the device: it finds the mouse, pushes the settings
# below to it whenever it (re)appears, and serves `io.github.calebstewart.mxctl`
# on the session bus. Nothing here plays a haptic -- when one plays is the
# caller's business, through `PlayHaptic` or `mxctl haptic play`.
#
# The daemon opens the mouse's hidraw node as the user, so the system needs
# udev rules granting the seat that access; `hardware.logitech.wireless.enable`
# installs them. A home cannot see its system's configuration, so this is not
# asserted -- the daemon logs a permission error naming the option instead.
{
  lib,
  config,
  pkgs,
  ...
}:
let
  cfg = config.stewos.mxctl;

  settings = {
    haptics = lib.filterAttrs (_: v: v != null) { inherit (cfg.haptics) level; };
  };
  configFile = (pkgs.formats.json { }).generate "mxctl.json" settings;
in
{
  options.stewos.mxctl = {
    enable = lib.mkEnableOption "the mxctl daemon for Logitech HID++ mice with haptic feedback";

    package = lib.mkOption {
      type = lib.types.package;
      default = pkgs.stewos.mxctl;
      defaultText = lib.literalExpression "pkgs.stewos.mxctl";
      description = "The mxctl package, which provides both the daemon and the CLI.";
    };

    haptics.level = lib.mkOption {
      type = lib.types.nullOr (lib.types.ints.between 0 100);
      default = null;
      example = 60;
      description = ''
        Strength of haptic feedback, 0-100; `0` turns it off, in the mouse
        and for `PlayHaptic` alike. Applied every time the mouse connects.
        `null` leaves whatever the mouse already has.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = pkgs.stdenv.hostPlatform.isLinux;
        message = "stewos.mxctl reads hidraw and runs under systemd; it is Linux only.";
      }
    ];

    home.packages = [ cfg.package ];

    # The configuration is a store path on the command line rather than a
    # file in ~/.config: a change rewrites the unit, so a switch restarts the
    # daemon and the mouse gets the new settings at once.
    systemd.user.services.mxctl = {
      Unit.Description = "Logitech HID++ mouse daemon (mxctl)";
      Service = {
        Type = "dbus";
        BusName = "io.github.calebstewart.mxctl";
        ExecStart = "${lib.getExe cfg.package} daemon --config ${configFile}";
        Restart = "on-failure";
        RestartSec = 2;
      };
      Install.WantedBy = [ "default.target" ];
    };
  };
}
