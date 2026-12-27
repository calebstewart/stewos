{
  inputs,
  pkgs,
  lib,
  config,
  ...
}:
{
  stewos = {
    desktop = {
      enable = true;
      modifier = "ALT";
      startLocked = true;

      # Trying strata in caelestia's place on this machine only. Back to
      # "caelestia" (or delete the line) to return.
      shell = "strata";

      wallpaper = ./wallpaper.jpg;

      monitors = [
        {
          # The built-in 13.5" 2880x1920 panel, 256 PPI. Hyprland matches on
          # the EDID description, so this string must be exactly what
          # `hyprctl monitors` prints for eDP-1; until it is, the panel falls
          # through to the "preferred mode, automatic scale" fallback and
          # nothing else breaks. The panel is CSOT's MND508ZB1-1, so expect
          # the vendor to read "CSO".
          description = "China Star Optoelectronics Technology Co. Ltd MND508ZB1-1";

          # 1.6 is Framework's own recommendation in effect (their guides say
          # 200% then a 0.8 font scale) and it divides the panel exactly, to a
          # 1800x1200 logical desktop. 2 is the integer choice but leaves a
          # 1440x960 desktop, which is cramped at 13.5".
          scale = 1.6;
        }
      ];

      # The built-in keyboard is reached through the EC and enumerates as its
      # own input device, which the session-wide keyboard settings do not
      # reach. The name is what every Framework 13 so far has reported; confirm
      # it with `hyprctl devices` if Caps Lock still acts as Caps Lock.
      keyboards."at-translated-set-2-keyboard".capsLockEscape = true;
    };

    git.enable = true;
    delta.enable = true;
    alacritty.enable = true;
    bat.enable = true;
    firefox.enable = false;
    eza.enable = true;
    rofi.enable = true;
    zsh.enable = true;
    neovim.enable = true;
    zoxide.enable = true;
    direnv.enable = true;
    mxctl.enable = true;

    # The panel follows the ambient light sensor (wluma). The brightness keys
    # and strata's slider still work: wluma learns what they set for the
    # current light level instead of undoing it.
    auto-brightness.enable = true;
  };

  programs.strata = {
    # Only one visible side window at a time
    layout.sideVisible = 1;

    # The comms space: these start at login, each in its own unit, and their
    # windows land in special:comms (Alt+C) by class.
    spaces.comms.apps = {
      signal = lib.getExe pkgs.signal-desktop;
      discord = lib.getExe pkgs.discord;
    };

    # The research space (Alt+R) is the everyday Chromium: the default
    # profile, with its history and extensions, rather than a profile of its
    # own. Every Chromium window then opens in special:research.
    spaces.research.dataDir = "${config.xdg.configHome}/chromium";

    # This machine opts into hibernation (configuration.nix), so idling ends
    # in suspend-then-hibernate rather than strata's plain suspend.
    idle.suspendCommand = "systemctl suspend-then-hibernate";

    # The power-button fingerprint reader (see configuration.nix) also
    # unlocks strata's lock screen. A fingerprint cannot unlock the login
    # keyring, so the first unlock after boot still wants the password.
    lock.fingerprint.enable = true;

    # Fade the lock screen in from the live desktop and back out, rather than
    # over a flat background. The cost is Hyprland's session_lock_xray for the
    # whole session: wherever no lock surface is drawn (a crashed lock screen
    # before it restarts, a screen plugged in while locked) the desktop shows.
    lock.desktopFade.enable = true;

    # Show weather predictions on desktop widgets
    weather.enable = true;

    # Location is used for night light sunrise/sunset and for weather
    location = {
      latitude = 41.3557;
      longitude = -72.0995;
    };

    # Night light from sunset to sunrise
    nightLight = {
      schedule = {
        from = "sunset";
        to = "sunrise";
      };
    };

    # Design mode: agents can show an HTML design beside the session and take
    # pinned notes on it.
    agents = {
      design.enable = true;
      remote.enable = true;
    };
  };

  services.nixos-update-manager.enable = true;
  services.mote-bridge.enable = true;

  # Claude Code through home-manager's module rather than home.packages, so
  # strata can add the hooks it tracks agents with
  # (programs.strata.agents.claudeCode follows programs.claude-code.enable).
  # mutableSettings merges the declared settings into a writable
  # ~/.claude/settings.json at each switch instead of linking a read-only one,
  # so Claude Code can still write to it and what it wrote there survives.
  programs.claude-code = {
    enable = true;
    package = inputs.llm-agents.packages.${pkgs.stdenv.hostPlatform.system}.claude-code;
    mutableSettings = true;
  };

  home.packages =
    (with pkgs; [
      discord
      signal-desktop
      btop
      opencode
      github-cli
    ])
    ++ [ inputs.llm-agents.packages.${pkgs.stdenv.hostPlatform.system}.claude-desktop ];

  xdg.mimeApps = {
    enable = true;

    defaultApplications = {
      "x-scheme-handler/discord" = "discord.desktop";
      "x-scheme-handler/sgnl" = "signal.desktop";
      "x-scheme-handler/signalcaptcha" = "signal.desktop";
      "x-scheme-handler/claude" = "claude-desktop.desktop";
      "x-scheme-handler/claude-cli" = "claude-code-url-handler.desktop";
    };
  };

  # Try the sidebar on hover rather than on drag, as on framework16. The
  # trigger is the right edge above `max(sidebar.minHoverThreshold, bottom of
  # the notification stack)` -- see Config.sidebar.showOnHover in the shell's
  # modules/drawers/Interactions.qml -- so it is the top-right corner, not the
  # whole right edge. Drag still works; this only adds the hover path.
  programs.caelestia.settings.sidebar.showOnHover = true;

  colorScheme = inputs.nix-colors.colorSchemes.catppuccin-mocha;

  # Setup Chrome
  programs.chromium = {
    enable = true;
    package = pkgs.chromium.override {
      enableWideVine = true;

      commandLineArgs = [
        "--ozone-platform-hint=auto"
        "--enable-features=UseOzonePlatform"
        "--ozone-platform=wayland"

        # Fullscreen video corrupts into black/white blocks on this machine
        # (Panther Lake, xe) when Chromium speaks wp_color_management: going
        # fullscreen lets Hyprland's `render.cm_auto_hdr` switch eDP-1 to
        # HDR, and Chromium's colour-managed video is then drawn as garbage.
        # Tested 2026-11-11: HDR on the plain desktop is clean (8- and
        # 10-bit), disabling VA-API decode does not help, disabling this
        # feature does. Turning it off keeps Chromium out of auto-HDR while
        # leaving HDR for every other client.
        "--disable-features=WaylandWpColorManagerV1"
      ];
    };

    extensions =
      let
        lastpass.id = "hdokiejnpimakedhajhdlcegeplioahd";
      in
      [
        lastpass
      ];
  };
}
