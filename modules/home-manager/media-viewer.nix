# Opening an image or a video from a file manager, a browser's downloads or
# xdg-open: imv for images, mpv for videos, both little more than a window.
#
# The type lists are explicit rather than taken from the packages'
# desktop files (xdg.mimeApps.defaultApplicationPackages), which would hand
# mpv every audio type as well, and which miss the names that matter: files
# are looked up by shared-mime-info's canonical name, so an .mkv is
# "video/matroska" and an .avi "video/vnd.avi", not the x- aliases.
{
  lib,
  config,
  pkgs,
  ...
}:
let
  cfg = config.stewos.media-viewer;
  inherit (config.stewos.desktop) fonts;
  palette = config.colorScheme.palette;

  # Only what imv can decode. It has no backend for ICO, PNM, TGA, PSD, EXR
  # or camera raw, whatever else is installed.
  imageTypes = [
    "image/apng"
    "image/avif"
    "image/avif-sequence"
    "image/bmp"
    "image/gif"
    "image/heic"
    "image/heif"
    "image/jpeg"
    "image/jxl"
    "image/png"
    "image/qoi"
    "image/svg+xml"
    "image/tiff"
    "image/webp"
    "image/x-farbfeld"
  ];

  videoTypes = [
    "video/3gpp"
    "video/3gpp2"
    "video/avi"
    "video/dv"
    "video/flv"
    "video/matroska"
    "video/mp2t"
    "video/mp4"
    "video/mpeg"
    "video/ogg"
    "video/quicktime"
    "video/vnd.avi"
    "video/webm"
    "video/x-flv"
    "video/x-m4v"
    "video/x-matroska"
    "video/x-mjpeg"
    "video/x-ms-asf"
    "video/x-ms-wmv"
    "video/x-msvideo"
    "video/x-ogm+ogg"
    "video/x-theora+ogg"
  ];

  # Per type, so a host can point a single one elsewhere.
  openWith = desktopFile: types: lib.genAttrs types (_: lib.mkDefault desktopFile);
in
{
  options.stewos.media-viewer.enable = lib.mkEnableOption ''
    imv and mpv as the default applications for images and videos. This turns
    on `xdg.mimeApps`, so home-manager owns `mimeapps.list` and any other
    default application has to be declared there too. Linux only
  '';

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = pkgs.stdenv.hostPlatform.isLinux;
        message = "stewos.media-viewer sets XDG default applications; it is Linux only.";
      }
    ];

    programs.imv = {
      enable = true;
      settings.options = lib.mapAttrs (_: lib.mkDefault) {
        background = palette.base00;
        overlay_font = "${fonts.monospace.name}:${toString fonts.monospace.size}";
        overlay_text_color = palette.base05;
        overlay_background_color = palette.base01;
      };
    };

    # The bars around a video stay black; only what mpv draws over it is
    # themed.
    programs.mpv = {
      enable = true;
      config = lib.mapAttrs (_: lib.mkDefault) {
        osd-font = fonts.ui.name;
        osd-color = "#${palette.base05}";
        osd-outline-color = "#${palette.base00}";
      };
      scriptOpts.osc = lib.mapAttrs (_: lib.mkDefault) {
        background_color = "#${palette.base00}";
        timecode_color = "#${palette.base05}";
        title_color = "#${palette.base05}";
        time_pos_color = "#${palette.base05}";
        time_pos_outline_color = "#${palette.base00}";
        buttons_color = "#${palette.base05}";
        top_buttons_color = "#${palette.base05}";
        held_element_color = "#${palette.base0D}";
      };
    };

    # mpv's own desktop files list every audio type, and xdg-open falls back
    # to whatever lists a type when it has no default: installing mpv would
    # make it the audio player. These replace them, by name, in the profile.
    xdg.desktopEntries = {
      mpv = {
        name = "mpv Media Player";
        genericName = "Video player";
        icon = "mpv";
        exec = "mpv --player-operation-mode=pseudo-gui -- %U";
        categories = [
          "AudioVideo"
          "Video"
          "Player"
        ];
        mimeType = videoTypes;
        settings.StartupWMClass = "mpv";
      };
      umpv = {
        name = "umpv Media Player";
        icon = "mpv";
        exec = "umpv %U";
        noDisplay = true;
      };
    };

    xdg.mimeApps = {
      enable = lib.mkDefault true;

      # imv-dir rather than imv: given one file it opens the whole folder,
      # starting there, so the arrow keys walk through the rest.
      defaultApplications = openWith "imv-dir.desktop" imageTypes // openWith "mpv.desktop" videoTypes;
    };
  };
}
