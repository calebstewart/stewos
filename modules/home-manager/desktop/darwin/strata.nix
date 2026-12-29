# strata on the Mac (stewos.desktop.shell = "strata"): its daemon, which gives
# each project an Aerospace workspace, and the `strata` command.
#
# Unlike on Linux it draws nothing yet, so the rest of this backend stays: the
# keymap in ./aerospace.nix, and Raycast as the launcher. strata adds its own
# callback and keys through programs.aerospace.settings.
#
# strata's home-manager module is imported by ../linux/strata.nix. It serves
# both systems, and like every backend here that file is always imported.
{
  pkgs,
  lib,
  config,
  ...
}:
let
  cfg = config.stewos.desktop;
in
{
  config = lib.mkIf (cfg.enable && pkgs.stdenv.hostPlatform.isDarwin && cfg.shell == "strata") {
    programs.strata = {
      enable = true;
      modifier = cfg.modifier;
      terminal.package = cfg.terminal;
    };
  };
}
