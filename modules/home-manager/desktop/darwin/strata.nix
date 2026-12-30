# strata as the macOS desktop (stewos.desktop.shell = "strata", the default
# here): the project daemon, Strata.app with the palette and the status line,
# and AeroSpace with its settings and keymap.
#
# As on Linux (../linux/strata.nix, which also imports the module), strata owns
# how the desktop behaves; this file only hands it what is this machine's or
# this user's.
{
  pkgs,
  lib,
  config,
  ...
}:
let
  cfg = config.stewos.desktop;

  # Nothing renders these on macOS, so they are an error rather than keys that
  # silently never fire.
  ignoredBindings = lib.attrNames (
    lib.filterAttrs (_: b: b.enable && lib.elem "darwin" b.platforms) cfg.bindings
  );
in
{
  config = lib.mkIf (cfg.enable && pkgs.stdenv.hostPlatform.isDarwin) {
    assertions = [
      {
        assertion = ignoredBindings == [ ];
        message = ''
          macOS uses strata's keymap, so these stewos.desktop.bindings would
          never be bound there: ${lib.concatStringsSep ", " ignoredBindings}.
          Set them as programs.strata.binds instead, or restrict them with
          platforms = [ "linux" "windows" ].
        '';
      }
    ];

    stewos.desktop.shell = lib.mkDefault "strata";

    programs.strata = lib.mkIf (cfg.shell == "strata") {
      enable = true;
      modifier = cfg.modifier;
      colors = config.colorScheme.palette;
      terminal.package = cfg.terminal;
    };
  };
}
