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
  # Not under strata: its home module routes the portals itself
  # (programs.strata.portals) and installs the gtk and hyprland backends and
  # its own. It warns about xdg-desktop-portal-wlr, which its routes never
  # pick, and the config packages below are read by nothing once
  # XDG_CURRENT_DESKTOP is strata:Hyprland.
  config = lib.mkIf (cfg.enable && pkgs.stdenv.hostPlatform.isLinux && cfg.shell != "strata") {
    xdg.portal = {
      enable = true;

      configPackages = with pkgs; [
        xdg-desktop-portal-wlr
        xdg-desktop-portal-gtk
        xdg-desktop-portal-hyprland
      ];

      extraPortals = with pkgs; [
        xdg-desktop-portal-wlr
        xdg-desktop-portal-gtk
        xdg-desktop-portal-hyprland
      ];
    };
  };
}
