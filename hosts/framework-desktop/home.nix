{
  inputs,
  lib,
  pkgs,
  config,
  ...
}:
{
  home.packages = with pkgs; [
    discord
    gimp
    signal-desktop
    spotify
    opencode
    nixfmt
    github-cli
    glow
  ];

  # Claude Code through home-manager's module rather than home.packages, so
  # strata can add the hooks it tracks agents with
  # (programs.strata.agents.claudeCode follows programs.claude-code.enable).
  # The package is llm-agents' rather than nixpkgs', which lags upstream
  # releases. mutableSettings merges the declared settings into a writable
  # ~/.claude/settings.json at each switch instead of linking a read-only one,
  # so Claude Code can still write to it and what it wrote there survives.
  programs.claude-code = {
    enable = true;
    package = inputs.llm-agents.packages.${pkgs.stdenv.hostPlatform.system}.claude-code;
    mutableSettings = true;
  };

  stewos = {
    # The MX Master 4. stewos.mxctl.enable in configuration.nix grants the
    # hidraw access the daemon needs.
    mxctl.enable = true;

    desktop = {
      enable = true;
      modifier = "ALT";
      startLocked = true;

      # strata in caelestia's place, as on framework13. Back to "caelestia"
      # (or delete the line) to return.
      shell = "strata";

      # wallpaper = pkgs.fetchurl {
      #   url = "https://i.redd.it/uhmtqleyl2sd1.jpeg";
      #   sha256 = "sha256-Kh1bYNBodOBN4PDnuO1ko4rB12xAOOdSNYUnDFb0z+0=";
      # };

      # wallpaper = pkgs.fetchurl {
      #   url = "https://lh3.googleusercontent.com/pw/AP1GczM8Zlkuq2_ccOHyjjfHodRhXjmujKWSwpy8_XOEMiOxvBOo2ZYNT4mN_LwiTHBWrvlcuU-db7uTTnhU6zODkIW3f85L2XErIfWNkuBru9Ws5sFyIos5nBPN_JWuFMCX9-j5gDnl6cXsUkBUR2pYdgfEAQ=w3468-h1951-s-no?authuser=0";
      #   hash = "sha256-uy0TQ+K15h6IMmv3Tbd15+nM3XR/rD/1GYZQxQUoRjQ=";
      #   # url = "https://lh3.googleusercontent.com/pw/AP1GczMFuTffAIDMFEND7odg-nmIPaEgPIPhGwv94oxhpFFe5CN4QunlA77wz4raxgTZ68Uje2SPmBhR1A5iluCevPDUSsueXyViocCrZUDVPYKAeazOJGgTYoGgH-6CqRohmh42vi7giZoUiAep4XHn8BjULg=w3591-h2020-s-no";
      #   # hash = "sha256-gAAV3OkG66ZonBjV0brY/Br6vsxIbws+lQRqyUN35Mg=";
      # };

      monitors =
        let
          # Unique names of monitors in the horizontal order they are
          # configured in the real world.
          orderedNames = [
            "Dell Inc. DELL U2723QE 55L01P3"
            "Dell Inc. DELL U2723QE HXJ01P3"
          ];

          # Resolution used for all monitors
          resolution = {
            width = 3840;
            height = 2160;
          };

          # Scale used for all monitors
          scale = 1.5;
        in
        # Configure all monitors in orderedNames and set their X positions
        # appropriately based on their index in the ordered list, the
        # resolution width and the scaling factor.
        lib.imap0 (i: description: {
          inherit resolution description scale;
          position.x = (builtins.floor (resolution.width / scale)) * i;
        }) orderedNames;
    };

    git.enable = true;
    delta.enable = true;
    alacritty.enable = true;
    bat.enable = true;
    firefox.enable = true;
    eza.enable = true;
    rofi.enable = true;
    zsh.enable = true;
    neovim.enable = true;
    zoxide.enable = true;
    direnv.enable = true;
  };

  services.nixos-update-manager.enable = true;

  # Enable automatically checking for updates
  services.nixos-update-manager = {
    checkInterval = "1h";
    autoBuild = false;
  };

  services.embermug-tray = {
    enable = true;
    frontend = "strata";
    sandbox.enable = true;
  };

  colorScheme = inputs.nix-colors.colorSchemes.catppuccin-mocha;

  programs.strata = {
    # Enable audio "ducking" during notification sounds
    notifications.sound.duckMedia.enable = true;

    # Use the integrated terminal scratch space for a better UI
    scratch.backend = "panel";

    # The comms space: these start at login, each in its own unit, and their
    # windows land in special:comms (Alt+C) by class.
    spaces.comms.apps = {
      signal = lib.getExe pkgs.signal-desktop;
      discord = lib.getExe pkgs.discord;
    };

    # Enable the media space (spotify by default)
    spaces.media.enable = true;

    # The research space (Alt+R) is the everyday browser: programs.chromium
    # below builds Google Chrome, and this is Chrome's default profile, with
    # its history and extensions, rather than a profile of its own.
    spaces.research.dataDir = "${config.xdg.configHome}/google-chrome";

    # Longer than strata's 180/300/600 defaults: this machine lives at home,
    # where an unattended screen is not much of a threat.
    #
    # idle.suspendCommand stays at strata's default, plain `systemctl
    # suspend`. Do not follow framework13 to suspend-then-hibernate here: the
    # hibernate leg cannot succeed on this machine and the abort takes amdgpu
    # with it (see configuration.nix). systemd would refuse the request, so the
    # machine would then never suspend at all.
    idle = {
      lockAfter = 600;
      screenOffAfter = 900;
      suspendAfter = 1200;
    };

    # Fade the lock screen in from the live desktop and back out, as on
    # framework13. The cost is Hyprland's session_lock_xray for the whole
    # session: wherever no lock surface is drawn (a crashed lock screen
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
    agents.design.enable = true;

    # Enable remote access through discord
    agents.remote.enable = true;

    # One side window visible at a time
    layout.sideVisible = 2;
  };

  # stewos.media-viewer has home-manager own mimeapps.list, so the defaults
  # that were set by hand on this machine are declared here.
  xdg.mimeApps.defaultApplications = {
    "text/html" = "google-chrome.desktop";
    "x-scheme-handler/http" = "google-chrome.desktop";
    "x-scheme-handler/https" = "google-chrome.desktop";
    "x-scheme-handler/about" = "google-chrome.desktop";
    "x-scheme-handler/unknown" = "google-chrome.desktop";
    "x-scheme-handler/sgnl" = "signal.desktop";
    "x-scheme-handler/signalcaptcha" = "signal.desktop";
    "x-scheme-handler/claude-cli" = "claude-code-url-handler.desktop";
  };

  # Setup Chrome
  programs.chromium = {
    enable = true;
    # No Wayland flags needed: the google-chrome wrapper already adds
    # "--ozone-platform-hint=auto --enable-features=WaylandWindowDecorations
    # --enable-wayland-ime=true" when NIXOS_OZONE_WL is set, which
    # stewos.desktop-services does system-wide.
    package = pkgs.google-chrome;

    # extensions =
    #   let
    #     lastpass.id = "hdokiejnpimakedhajhdlcegeplioahd";
    #   in
    #   [
    #     lastpass
    #   ];
  };
}
