# Automatic backlight from the ambient light sensor, through wluma.
#
# wluma reads the sensor straight from sysfs (`/sys/bus/iio/devices`, any
# device named `als`), sorts the reading into one of the named light levels
# in `thresholds`, and sets the brightness it has learned for that level. It
# learns by watching the backlight: any change it did not make itself -- the
# brightness keys, the shell's slider, `brightnessctl` -- is recorded, three
# seconds after the last step, as the brightness wanted at the current light
# level, and it is never undone. Predictions are drawn only from those
# recorded values, so wluma never goes darker than the darkest brightness
# that has been chosen by hand or seeded below.
#
# Writes go through logind's `Session.SetBrightness` when the user cannot
# write the sysfs node, which is the case unless they are in `video`; no
# system configuration is needed. The learned table is mutable state in
# `$XDG_DATA_HOME/wluma/<output>.yaml`.
#
# The idle chain needs nothing from here: blanking the screen and suspending
# leave the backlight's `brightness` value as it was, so wluma neither learns
# a zero nor has anything to restore afterwards.
{
  lib,
  config,
  pkgs,
  ...
}:
let
  cfg = config.stewos.auto-brightness;

  backlightPath = "/sys/class/backlight/${cfg.backlight}";
  dataFile = "${config.xdg.dataHome}/wluma/${cfg.output}.yaml";

  # The seed is written in raw backlight units, which only the running
  # machine knows, so the YAML is assembled by the activation script.
  seedEntries = lib.concatStrings (
    lib.mapAttrsToList (level: percent: ''
      raw=$(( max * ${toString percent} / 100 )); [ "$raw" -ge 1 ] || raw=1
      printf -- '- lux: %s\n  luma: 0\n  brightness: %s\n' ${lib.escapeShellArg level} "$raw"
    '') cfg.initialBrightness
  );
in
{
  options.stewos.auto-brightness = {
    enable = lib.mkEnableOption ''
      automatic backlight brightness from the ambient light sensor, through
      wluma, which learns from manual adjustments rather than overriding them
    '';

    backlight = lib.mkOption {
      type = lib.types.str;
      default = "intel_backlight";
      example = "amdgpu_bl1";
      description = ''
        The backlight to drive, as named under `/sys/class/backlight`.
      '';
    };

    output = lib.mkOption {
      type = lib.types.str;
      default = "eDP-1";
      description = ''
        The output the backlight belongs to, as the compositor names it.
        wluma uses it to pick the screen to sample when
        {option}`stewos.auto-brightness.screenContent` is on, and in every
        case to name its learned data file.
      '';
    };

    screenContent = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Whether to also sample what is on the screen, so that a mostly white
        window is learned and predicted separately from a mostly dark one.
        This captures the output about ten times a second and reduces it on
        the GPU, which costs battery; off, brightness depends on the light
        sensor alone.
      '';
    };

    thresholds = lib.mkOption {
      type = lib.types.attrsOf lib.types.str;
      default = {
        "0" = "night";
        "20" = "dark";
        "80" = "dim";
        "250" = "normal";
        "500" = "bright";
        "800" = "outdoors";
      };
      description = ''
        Light levels, keyed by the sensor reading (in lux) at which each one
        begins. wluma learns one brightness per level, and changes level only
        once a reading has stayed in it for about three seconds. The default
        is wluma's own.
      '';
    };

    initialBrightness = lib.mkOption {
      type = lib.types.attrsOf (lib.types.ints.between 1 100);
      default = {
        night = 5;
        dark = 15;
        dim = 25;
        normal = 35;
        bright = 60;
        outdoors = 100;
      };
      description = ''
        A starting brightness, in percent, for each light level in
        {option}`stewos.auto-brightness.thresholds`. wluma predicts nothing
        for a level until it has learned one, so without a seed the backlight
        would not follow the sensor until it had been set by hand once at
        every level.

        Written only when wluma has no learned data yet; after that, manual
        adjustments are the only thing that changes it. To reseed after
        editing this, stop `wluma.service`, delete
        `$XDG_DATA_HOME/wluma/<output>.yaml` and switch. `{ }` seeds
        nothing.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = pkgs.stdenv.hostPlatform.isLinux;
        message = "stewos.auto-brightness drives a sysfs backlight; it is Linux only.";
      }
      {
        assertion = lib.all (level: lib.elem level (lib.attrValues cfg.thresholds)) (
          lib.attrNames cfg.initialBrightness
        );
        message = "stewos.auto-brightness.initialBrightness names a light level that is not in thresholds.";
      }
    ];

    services.wluma = {
      enable = true;
      settings = {
        als.iio = {
          path = "/sys/bus/iio/devices";
          inherit (cfg) thresholds;
        };
        output.backlight = [
          {
            name = cfg.output;
            path = backlightPath;
            capturer = if cfg.screenContent then "wayland" else "none";
          }
        ];
      };
    };

    # Before reloadSystemd, which is what first starts wluma: it reads its
    # data file once, at startup.
    home.activation.stewosAutoBrightnessSeed = lib.mkIf (cfg.initialBrightness != { }) (
      lib.hm.dag.entryBetween [ "reloadSystemd" ] [ "writeBoundary" ] ''
        if [ ! -e ${lib.escapeShellArg dataFile} ] && [ -r ${backlightPath}/max_brightness ]; then
          max=$(cat ${backlightPath}/max_brightness)
          run mkdir -p ${lib.escapeShellArg (builtins.dirOf dataFile)}
          seed=$(
            printf 'output_name: %s\nentries:\n' ${lib.escapeShellArg cfg.output}
            ${seedEntries}
          )
          if [ -z "''${DRY_RUN:-}" ]; then
            printf '%s\n' "$seed" > ${lib.escapeShellArg dataFile}
          fi
          verboseEcho "Seeded wluma's brightness table at ${dataFile}"
        fi
      ''
    );
  };
}
