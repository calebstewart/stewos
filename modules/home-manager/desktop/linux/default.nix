# The Linux desktop: Hyprland, plus the shell and session services around it.
#
# Every file here guards its own config on "cfg.enable && isLinux" rather than
# being imported conditionally, because deciding what to import from
# pkgs.stdenv risks a recursion the module system cannot see through.
{
  inputs,
  pkgs,
  lib,
  config,
  ...
}:
let
  cfg = config.stewos.desktop;
  isCaelestia = cfg.shell == "caelestia";
in
{
  imports = [
    # The `_file` is load-bearing for the option documentation. The upstream
    # module is a function, so it carries no position of its own and everything
    # it declares -- `programs.caelestia.*` -- would be attributed to this file
    # and rendered as StewOS's own, with its package defaults showing as opaque
    # `<derivation caelestia-shell-1.0.0>`. Naming the real file keeps upstream's
    # options in upstream's documentation.
    {
      _file = "${inputs.caelestia-shell}/nix/hm-module.nix";
      imports = [ inputs.caelestia-shell.homeManagerModules.default ];
    }

    ./hyprland.nix
    ./style.nix
    ./bindings.nix
    ./theme.nix
    ./polkit.nix
    ./xdg.nix
    ./strata.nix
  ];

  config = lib.mkIf (cfg.enable && pkgs.stdenv.hostPlatform.isLinux) {
    # caelestia by default. The other shell this backend runs is "strata"
    # (./strata.nix), which brings its own bar, palette, notifications and
    # locker; everything in this file that is caelestia's is guarded on
    # isCaelestia, and strata.nix fills the gaps caelestia leaves.
    stewos.desktop.shell = lib.mkDefault "caelestia";
    assertions = [
      {
        assertion = lib.elem cfg.shell [
          "caelestia"
          "strata"
        ];
        message = ''
          stewos.desktop.shell = ${
            if cfg.shell == null then "null" else ''"${cfg.shell}"''
          } is not supported on Linux, which runs "caelestia" or
          "strata": the session's locker and idle handling are part of the shell.
        '';
      }
    ];

    # caelestia owns the pieces a Hyprland setup would otherwise wire up one at
    # a time: the locker, idle handling, notifications, the bar and the
    # wallpaper daemon.
    programs.caelestia = lib.mkIf isCaelestia {
      enable = true;
      systemd.enable = true;
      cli.enable = true;

      # Our build of the shell, which adds pam_gnome_keyring to the locker's PAM
      # stack so unlocking the screen also unlocks the login keyring. Autologin
      # means the lock screen is the only place a password is entered.
      package = pkgs.stewos.caelestia-shell;

      settings = {
        paths.wallpaperDir = "~/Pictures/Wallpapers";

        # Defaults to IP location
        services.weatherLocation = lib.mkDefault "";

        # We run a single-user system, so logging out is just locking the screen.
        session.commands.logout = [
          "loginctl"
          "lock-session"
        ];
      };
    };

    # Hand stewos.desktop.wallpaper to caelestia.
    #
    # Linking the file into wallpaperDir only puts it in the picker. What the
    # shell actually draws is the path in its state file (wallpaper/path.txt),
    # written by `caelestia wallpaper -f`, which resolves symlinks first -- so
    # it always records a store path. Nothing used to set it, so every host was
    # on the shell's bundled fallback, recorded by the store path of whichever
    # caelestia-shell build first ran; once that build was collected the shell
    # drew nothing at all, and changing the option could not help.
    #
    # Applied when the option changes (tracked by a stamp symlink of our own) or when
    # the recorded wallpaper no longer exists, so a wallpaper picked by hand in
    # the shell survives an unrelated switch. The option's store path is a
    # dependency of this generation, so the recorded path cannot be collected
    # while it is in use. --no-smart: the scheme is config.colorScheme, never
    # derived from the image. Failure is a warning, not a failed activation.
    home.activation.caelestiaWallpaper = lib.mkIf isCaelestia (
      let
        wallpaper = "${cfg.wallpaper}";
        state = "${config.xdg.stateHome}/caelestia/wallpaper/path.txt";
        stamp = "${config.xdg.stateHome}/stewos/wallpaper";
      in
      lib.hm.dag.entryAfter [ "linkGeneration" ] ''
        current="$(cat ${lib.escapeShellArg state} 2>/dev/null || true)"
        applied="$(readlink ${lib.escapeShellArg stamp} 2>/dev/null || true)"
        if [[ "$applied" != ${lib.escapeShellArg wallpaper} || -z "$current" || ! -e "$current" ]]; then
          verboseEcho "Setting caelestia wallpaper to ${wallpaper}"
          if run ${lib.getExe' config.programs.caelestia.cli.package "caelestia"} \
              wallpaper -f ${lib.escapeShellArg wallpaper} --no-smart; then
            run mkdir -p ${lib.escapeShellArg (builtins.dirOf stamp)}
            run ln -sfn ${lib.escapeShellArg wallpaper} ${lib.escapeShellArg stamp}
          else
            warnEcho "caelestia could not set the wallpaper; it will be retried at the next switch"
          fi
        fi
      ''
    );

    # Never wake to an unlocked screen. hypridle here is a sleep guard only: no
    # listeners, because idle handling is caelestia's.
    #
    # caelestia does lock before sleep (general.idle.lockBeforeSleep, on by
    # default), but only by reacting to logind's PrepareForSleep signal. It takes
    # no delay inhibitor, so logind does not wait for it and the machine can
    # freeze before the lock surface is up, showing the desktop for a moment on
    # resume. hypridle holds a sleep delay inhibitor while the session is
    # unlocked. On PrepareForSleep it runs `loginctl lock-session`, which
    # caelestia already answers by locking, and with inhibit_sleep = 3 it
    # releases the inhibitor only once Hyprland reports the session locked
    # (hyprland-lock-notify-v1). logind caps the wait at InhibitDelayMaxSec
    # (5 s).
    #
    # lock_cmd stays empty: caelestia handles logind's Lock signal itself. Both
    # inhibit sources are ignored, so hypridle does not claim
    # org.freedesktop.ScreenSaver for idle inhibits it has no listeners to apply.
    # With no listeners it logs "Config has errors: No rules configured" at
    # startup and carries on; that line is expected.
    #
    # Under strata none of this applies: strata runs hypridle itself, with its
    # idle chain (programs.strata.idle), and strata-lockd holds its own sleep
    # inhibitor until the lock screen is up.
    services.hypridle = lib.mkIf isCaelestia {
      enable = true;
      settings.general = {
        before_sleep_cmd = "loginctl lock-session";
        inhibit_sleep = 3;
        ignore_dbus_inhibit = true;
        ignore_systemd_inhibit = true;
      };
    };

    # Restarting the shell must not take down what the shell launched.
    #
    # caelestia launches apps with Quickshell.execDetached, which forks but does
    # not move the child out of caelestia.service's cgroup -- Quickshell has no
    # systemd integration at all. Chromium then rescues *itself*: it calls
    # StartTransientUnit to move its own PID into `app-com.google.Chrome-<pid>.
    # scope`. Only its own PID. The crashpad handler and zygote are forked
    # before that, so they stay behind, and every renderer, GPU and utility
    # process the zygote later forks inherits the cgroup with them. The result
    # is a browser process alone in a scope while its whole process tree sits in
    # caelestia.service.
    #
    # With systemd's default KillMode=control-group, stopping the unit SIGTERMs
    # that whole cgroup. Chromium survives losing a renderer, but not losing the
    # GPU process and zygote at once: it takes SIGTRAP from its own fatal check
    # and dumps core, which is why Chrome and Discord die on every shell restart
    # and reopen with "didn't shut down correctly".
    #
    # KillMode=process kills only quickshell itself. The shell's genuine helpers
    # (an nmcli monitor and a couple of `cat`s on pipes) get EOF or SIGPIPE when
    # it goes and exit on their own, so nothing is leaked by not killing them.
    #
    # This is not a stale pin -- we track upstream main, and main does this.
    # Until caelestia 3d97d50 ("feat: support non-systemd systems", PR #1607,
    # 2026-06-23) the launcher went through app2unit, which starts each app in
    # its own systemd scope and makes this structurally impossible. That commit
    # dropped it deliberately, to run on distros without systemd: app2unit is
    # systemd-only. The tradeoff was not discussed on the PR, and nothing
    # replaced the scope placement it was providing.
    #
    # So this is upstream behaviour we are compensating for locally, not a bug
    # to fix by moving the input. If upstream reintroduces per-app scopes, this
    # override can go.
    # The mkIf sits above the unit name: on the leaf it would still declare an
    # empty caelestia.service when another shell runs.
    systemd.user.services = lib.mkIf isCaelestia { caelestia.Service.KillMode = "process"; };

    # Images and videos open in imv and mpv.
    stewos.media-viewer.enable = lib.mkDefault true;

    # Setup a volume control application
    home.packages = [ pkgs.pwvucontrol ];

    # Electron reads this natively to pick its Ozone backend, which is the
    # supported replacement for per-package "commandLineArgs" overrides. The
    # Hyprland module copies home.sessionVariables into the systemd user
    # environment, so the whole graphical session inherits it.
    home.sessionVariables = {
      ELECTRON_OZONE_PLATFORM_HINT = "auto";
    };
  };
}
