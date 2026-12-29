# The Mote bridge, the local BitTorrent helper the Mote web page
# (https://jaminb.github.io/mote) pairs with, as a systemd user unit.
#
# Upstream's own way to start at login is to copy itself into
# ~/.local/bin and write an XDG autostart entry; pkgs.stewos.mote-bridge sets
# MOTE_NO_INSTALL, so it never does either, and never updates itself. This
# unit is the only thing that starts it.
#
# Pairing: run `mote-bridge` by hand while the unit is up. A second copy does
# not start a second bridge; it opens the running one's pairing link in the
# browser. The unit runs with `--autostart`, which keeps the link (and its
# token) out of the journal. The token is kept in ~/.local/share/mote, so the
# page stays paired across restarts and logins until the page rotates it.
#
# Deliberately `services.mote-bridge`, not a `stewos.*` module: like
# `programs.yasb` it only knows the program, in home-manager's shape. The one
# StewOS-specific part is the `package` default.
{
  lib,
  config,
  pkgs,
  ...
}:
let
  cfg = config.services.mote-bridge;
in
{
  options.services.mote-bridge = {
    enable = lib.mkEnableOption "the Mote bridge as a systemd user service";

    package = lib.mkOption {
      type = lib.types.package;
      default = pkgs.stewos.mote-bridge;
      defaultText = lib.literalExpression "pkgs.stewos.mote-bridge";
      description = "The mote-bridge package. It must not install or update itself (MOTE_NO_INSTALL).";
    };

    cacheLimit = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      example = "50GB";
      description = ''
        Size limit of the download cache (`--cache-limit`). `null` leaves it
        to the bridge: 20 GB, or whatever the page's bridge settings saved.
        Set, it is fixed and the page can no longer change it.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = pkgs.stdenv.hostPlatform.isLinux;
        message = "services.mote-bridge runs under systemd; it is Linux only.";
      }
    ];

    # On PATH for pairing (see above) and `mote-bridge --version`.
    home.packages = [ cfg.package ];

    systemd.user.services.mote-bridge = {
      Unit.Description = "Mote bridge";
      Service = {
        ExecStart = lib.escapeShellArgs (
          [
            (lib.getExe cfg.package)
            "--autostart"
          ]
          ++ lib.optionals (cfg.cacheLimit != null) [
            "--cache-limit"
            cfg.cacheLimit
          ]
        );
        # "Restart" on the page makes the bridge start a fresh copy of itself
        # and exit 0. That copy is in this unit's cgroup and dies with the
        # main process, so systemd has to do the restart instead: the new
        # start reads the saved port and token (including a just-rotated one)
        # from the data directory. The cost is that "Quit" on the page also
        # comes back; stop it with `systemctl --user stop mote-bridge`.
        Restart = "always";
        RestartSec = 2;
      };
      Install.WantedBy = [ "default.target" ];
    };
  };
}
