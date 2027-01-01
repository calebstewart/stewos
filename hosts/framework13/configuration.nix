# Framework Laptop 13 Pro, Intel Core Ultra Series 3 ("Panther Lake") mainboard.
#
# Framework's own Linux docs for this board come down to "import the
# nixos-hardware profile and run a recent kernel" (linux-docs/framework13/
# FW-13-Pro-NixOS-all-Intel-Core-Ultra-Series-3.md), and that profile is written
# by Framework staff. It handles fwupd, fprintd, the EC kernel module, the
# `nvme.noacpi=1` power tweak and the IIO sensor proxy. What is left here is the
# policy the profile leaves to the host.
{
  inputs,
  pkgs,
  ...
}:
{
  imports = [
    ../common/workstation.nix
    inputs.nixos-hardware.nixosModules.framework-intel-core-ultra-series3
    inputs.strata.nixosModules.default
    inputs.defenestrate.nixosModules.default
  ];

  # Temporary settings for plymouth testing
  hardware.intelgpu.driver = "xe";
  boot.kernelParams = [
    "drm.debug=0x14"
    "log_buf_len=16M"
  ];

  # doas and run0 through polkit (modules/nixos/elevate.nix), tried here
  # first. The setuid OpenDoas stays as `doas-setuid` until the trial is
  # over; then this moves to hosts/common/workstation.nix without the
  # fallback.
  stewos.elevate = {
    enable = true;
    keepSetuidFallback = true;
  };

  # strata's boot splash, handed straight to the session, as on
  # framework-desktop: greetd deactivates Plymouth instead of waiting for it to
  # exit, and strata quits it once Hyprland is DRM master, so the splash's last
  # frame stays up until Hyprland's first modeset. hideConsole keeps fbcon off
  # tty1, where greetd's clear-screen would otherwise bring up a text console
  # between the two; it also makes an emergency shell on tty1 invisible. See
  # "A text console flashes between Plymouth and the desktop" in CLAUDE.md,
  # and strata's nix/nixos-module.nix.
  #
  # The system cannot see the home's palette (home-manager is standalone), so
  # the splash names the same scheme as home.nix's colorScheme.
  programs.strata.plymouth = {
    enable = true;
    hideConsole = true;
    colors = inputs.nix-colors.colorSchemes.catppuccin-mocha.palette;
  };

  # A second desktop on the login screen. The machine still boots straight
  # into strata (greetd's initial_session, modules/nixos/autologin.nix); log
  # out of it and pick Defenestrate there.
  programs.defenestrate.enable = true;

  # The NixOS release this machine was first installed from. Per-machine on
  # purpose: it must not follow whatever the shared modules were written for.
  # Set it to whatever the installer's generated configuration.nix says the
  # first time, then DO NOT CHANGE.
  system.stateVersion = "26.05";

  environment.systemPackages = [ pkgs.git ];

  # The kernel is the workstation profile's linuxPackages_latest, which is what
  # Framework asks for on this board (minimum 6.19, recommended 7.0+, "best
  # experience: latest"). 7.0 is also where the internal microphone stopped
  # clipping: the kernel used to pick the highest mic boost, and Framework's
  # `limit-mic-boost` quirk landed there. Do not pin this host to an LTS kernel.

  # This is a laptop, so S4 is worth having, as on framework16. It only works if
  # the swap partition can hold the hibernation image, so size swap at least as
  # large as RAM (see hardware-configuration.nix). The board offers s2idle only
  # -- /sys/power/mem_sleep has no "deep" -- which suspend-then-hibernate is
  # fine with. Nothing here relaxes security.protectKernelImage; it already
  # defaults to false, so `nohibernate` is not on the command line.
  systemd.sleep.settings.Sleep = {
    AllowHibernation = true;
    AllowSuspendThenHibernate = true;
    AllowHybridSleep = true;
  };

  # Closing the lid suspends, then hibernates once the battery runs low.
  # HibernateDelaySec is left unset on purpose: systemd then estimates the
  # discharge rate and hibernates before the battery gets low, and never
  # hibernates on AC. The external-power variant falls back to this value, and
  # the docked one stays "ignore". Plain "suspend" is the fallback if s2idle
  # resets bite (#274 in README.md).
  services.logind.settings.Login.HandleLidSwitch = "suspend-then-hibernate";

  # Power management is power-profiles-daemon, stated explicitly because it is
  # not what we would get by default: nixos-hardware's laptop profile turns TLP
  # on whenever PPD is off, and NixOS only enables PPD implicitly for GNOME and
  # KDE, not for a Hyprland session. Framework's guidance is PPD on every
  # current board, and on Panther Lake specifically PPD leaves intel_pstate on
  # powersave with EPP "performance", which measured better performance per
  # watt than tuned-ppd's performance governor. caelestia's power-profile
  # toggle also talks to PPD. thermald keeps the CPU inside the DPTF envelope,
  # which is what Framework's Ubuntu images run alongside it.
  services.power-profiles-daemon.enable = true;
  services.thermald.enable = true;

  # The fingerprint reader (Goodix MOC, in the power button) is fprintd's, which
  # the hardware profile enables; libfprint's goodixmoc driver knows this part.
  # With autologin there is no greeter password. strata's lock screen carries
  # its own PAM stack, and home.nix turns fingerprint unlock on there; doas and
  # polkit take a fingerprint through the system stacks. Enrol with
  # `fprintd-enroll`.
  #
  # The reader is reported to drop off USB across a resume ("Cannot run while
  # suspended"), the same fault Framework's Fingerprint-Wake-Workaround exists
  # for on the AMD board's identical sensor. Keeping it out of USB autosuspend
  # is the usual mitigation. The IDs are from Framework's issue tracker; check
  # them against `lsusb` and this rule is a no-op if they differ. (They match:
  # 27c6:609c.) On its own it is not enough; see the restart below.
  services.udev.extraRules = ''
    ACTION=="add", SUBSYSTEM=="usb", ATTR{idVendor}=="27c6", ATTR{idProduct}=="609c", ATTR{power/control}="on"
  '';

  # fprintd 1.94 is left stuck if a scan is running when the machine sleeps
  # (the lock screen scans while locked): it cancels the scan ("Cannot run
  # while suspended"), refuses the PAM client's release ("still busy"), and
  # every scan after resume fails until the process exits. A fresh fprintd
  # works, so restart it on every resume. try-restart does nothing when it is
  # not running; the next scan starts it.
  powerManagement.resumeCommands = ''
    ${pkgs.systemd}/bin/systemctl try-restart fprintd.service
  '';

  # hidraw access for the MX Master 4's daemon (stewos.mxctl in home.nix).
  stewos.mxctl.enable = true;

  # nixos-hardware's speaker tuning (hardware.framework.laptop13.audioEnhancement)
  # stays off: its own description says it is tuned for the classic chassis and
  # that the Pro needs different tuning, which nobody has published yet.

  # Default to Eastern
  time.timeZone = "America/New_York";

  users.users.caleb.openssh.authorizedKeys.keys = [
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIG2dLD+ZJV0GA2bLTiyJPaRiS2FapDQEHUulbJ4mSTqM caleb@framework-desktop"
  ];
}
