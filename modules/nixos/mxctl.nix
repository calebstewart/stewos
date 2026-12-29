# The system half of mxctl: the udev rule that lets the seat's user open a
# Logitech mouse's hidraw node. The daemon itself is a user unit, run by the
# home tree's stewos.mxctl; a home cannot see its system, so the two are
# enabled separately.
#
# This replaces hardware.logitech.wireless.enable, which installs the same
# access through Solaar's rules and so builds all of Solaar for them.
{
  lib,
  config,
  pkgs,
  ...
}:
let
  cfg = config.stewos.mxctl;
in
{
  options.stewos.mxctl = {
    enable = lib.mkEnableOption "hidraw access for the mxctl daemon (Logitech receivers and Bluetooth devices)";

    package = lib.mkOption {
      type = lib.types.package;
      default = pkgs.stewos.mxctl;
      defaultText = lib.literalExpression "pkgs.stewos.mxctl";
      description = "The mxctl package whose udev rules are installed.";
    };
  };

  config = lib.mkIf cfg.enable {
    services.udev.packages = [ cfg.package ];
  };
}
