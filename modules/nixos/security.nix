{ lib, ... }:
{
  config = {
    # We do not use sudo
    security.sudo.enable = false;

    # doas is the privilege escalation, unless stewos.elevate replaces it
    # (which sets this itself; see modules/nixos/elevate.nix).
    security.doas.enable = lib.mkDefault true;

    # Enable polkit
    security.polkit = {
      enable = true;
    };
  };
}
