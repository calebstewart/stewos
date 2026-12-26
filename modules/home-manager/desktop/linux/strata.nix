# strata as the Linux desktop (stewos.desktop.shell = "strata"): its bar,
# palette, notifications, lock screen, idle chain, keymap and project daemon,
# in caelestia's place.
#
# strata's own home-manager module configures the desktop; this file only
# hands it what is this machine's or this user's -- the modifier, colours,
# terminal and wallpaper -- and adds the two keys that need StewOS packages.
# The rest of the Linux backend steps aside where strata owns something:
# ./default.nix guards everything caelestia's on the shell, ./style.nix leaves
# strata the gaps, borders and layout, ./bindings.nix renders no keymap and
# ./hyprland.nix loads no hyprsplit.
#
# The input is a local checkout for now; see the note on `strata` in flake.nix.
{
  inputs,
  pkgs,
  config,
  lib,
  ...
}:
let
  cfg = config.stewos.desktop;

  inherit (inputs.self.lib.desktop) mkCommandLine;

  # A strata bind that runs a command, in both of Hyprland's config formats.
  execBind =
    key: argv:
    let
      command = lib.escapeShellArgs argv;
    in
    {
      inherit key;
      lua = "hl.dsp.exec_cmd(${lib.generators.toLua { } command})";
      hyprlang = "exec, ${command}";
    };

  # stewos.desktop.bindings a host set for Linux. Nothing renders them under
  # strata, so they are an error rather than keys that silently never fire.
  ignoredBindings = lib.attrNames (
    lib.filterAttrs (_: b: b.enable && lib.elem "linux" b.platforms) cfg.bindings
  );
in
{
  imports = [
    # See the caelestia import in ./default.nix for why `_file` is set.
    {
      _file = "${inputs.strata}/nix/hm-module.nix";
      imports = [ inputs.strata.homeModules.default ];
    }
  ];

  config = lib.mkIf (cfg.enable && pkgs.stdenv.hostPlatform.isLinux && cfg.shell == "strata") {
    assertions = [
      {
        assertion = ignoredBindings == [ ];
        message = ''
          stewos.desktop.shell = "strata" uses strata's keymap, so these
          stewos.desktop.bindings would never be bound on Linux:
          ${lib.concatStringsSep ", " ignoredBindings}.
          Set them as programs.strata.binds instead, or restrict them with
          platforms = [ "darwin" "windows" ].
        '';
      }
    ];

    programs.strata = {
      enable = true;
      modifier = cfg.modifier;
      palette = config.colorScheme.palette;

      # strata starts it as `<exe> --working-directory <dir> [-e <command>]`,
      # Alacritty's interface, which is the desktop's default terminal.
      terminal.package = cfg.terminal;

      # Autologin leaves the lock screen as the only place a password is typed,
      # as it was under caelestia (see pkgs/caelestia-shell).
      lock.gnomeKeyring.enable = true;

      # greetd still execs ~/.wayland-session (./hyprland.nix), which does the
      # --locked-cmd handover itself. This keeps strata's own start command
      # (session.command, linked at ~/.config/strata/session) the same
      # session, so nothing that runs it lands on an unlocked desktop.
      session.startLocked = cfg.startLocked;

      # Keys strata cannot ship itself: they run StewOS packages.
      binds = {
        new-uuid = execBind "U" (mkCommandLine {
          package = pkgs.stewos.wl-gen-uuid;
        });
      };
    };

    # Hyprland's start-locked handover hands the session to strata's locker.
    stewos.desktop.lockCommand = config.programs.strata.lock.command;

    # strata draws no wallpaper. It only shows on an empty workspace, so a
    # plain swaybg under the session is all it needs.
    systemd.user.services.stewos-wallpaper = {
      Unit = {
        Description = "Desktop wallpaper";
        PartOf = [ "graphical-session.target" ];
        After = [ "graphical-session.target" ];
      };
      Service = {
        ExecStart = "${lib.getExe pkgs.swaybg} --mode fill --image ${cfg.wallpaper}";
        Restart = "on-failure";
      };
      Install.WantedBy = [ "graphical-session.target" ];
    };
  };
}
