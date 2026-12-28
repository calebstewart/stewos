{
  inputs,
  lib,
  pkgs,
  config,
  ...
}:
{
  imports = [
    ../common/workstation.nix
    inputs.nur.modules.nixos.default
    inputs.nixos-hardware.nixosModules.framework-desktop-amd-ai-max-300-series
  ];

  # The NixOS release this machine was first installed from. Per-machine on
  # purpose: it must not follow whatever the shared modules were written for.
  # DO NOT CHANGE.
  system.stateVersion = "24.05";

  # doas and run0 through polkit (modules/nixos/elevate.nix), tried here
  # first. The setuid OpenDoas stays as `doas-setuid` until the trial is
  # over; then this moves to hosts/common/workstation.nix without the
  # fallback.
  stewos.elevate = {
    enable = true;
    keepSetuidFallback = true;
  };

  # Appended to the silent-boot parameters set by the workstation profile.
  boot.kernelParams = [
    "ttm.pages_limit=29360128"
    "ttm.page_pool_size=29360128"

    # Framebuffer console on tty1..tty6 only (the range is 1-based), so the
    # session's tty7 has none. See the Plymouth handoff below for why.
    "fbcon=vc:1-6"
  ];

  # Plymouth -> Hyprland with no text console in between.
  #
  # The text flash was never the initrd (amdgpu is already in it, and Plymouth
  # moves from simpledrm to amdgpu there). It was greetd: it sets tty1 to
  # KD_TEXT and writes a clear-screen to it before the session, then hands the
  # VT to the session as stdout. With fbcon's deferred takeover, that first
  # write is what makes fbcon take tty1 and modeset onto it. Plymouth had
  # already quit by then (plymouth-quit only waits for systemd-user-sessions),
  # and greetd's Type=idle then sat up to 5s on the job queue with the console
  # showing.
  #
  # Two halves, both needed:
  #
  #  - greetd runs on tty7, which fbcon never binds (above), so nothing written
  #    to it, by greetd or the session, is drawn. tty1 keeps its console, so an
  #    emergency shell (on /dev/console, which is tty1) is still visible.
  #    NixOS fixes greetd to VT1, hence the mkForce; its getty@tty1 conflict
  #    and disabled autovt@tty1 stay, which keeps a login prompt from being
  #    drawn on tty1 before greetd switches away. Ctrl+Alt+F2 is the login
  #    console. tty7 is past logind's NAutoVTs (6), so nothing else claims it.
  #  - Plymouth's last frame stays on screen until Hyprland is DRM master: the
  #    GDM handoff. greetd deactivates Plymouth (drop master, keep the fd and
  #    the frame) instead of waiting for it to exit, and plymouth-handoff quits
  #    it once another client is master. Quitting earlier would close
  #    Plymouth's fd, and the fbdev restore on the last close blanks the screen
  #    (one more modeset, and black until Hyprland is up).
  services.greetd.greeterManagesPlymouth = true;
  services.greetd.settings.terminal.vt = lib.mkForce 7;

  systemd.services.greetd = {
    wants = [ "plymouth-handoff.service" ];
    after = [ "plymouth-start.service" ];

    serviceConfig = {
      # Idle only kept boot messages off the VT, which no longer draws.
      Type = lib.mkForce "simple";
      ExecStartPre = "-${config.boot.plymouth.package}/bin/plymouth deactivate";
    };
  };

  systemd.services.plymouth-handoff = {
    description = "Quit Plymouth once the session is DRM master";
    after = [ "greetd.service" ];
    # The stock quit would otherwise run first and blank the screen.
    before = [ "plymouth-quit.service" ];
    path = [
      config.boot.plymouth.package
      pkgs.gawk
    ];

    serviceConfig = {
      Type = "oneshot";
      RemainAfterExit = true;
      ExecStart = pkgs.writeShellScript "plymouth-handoff" ''
        # debugfs lists each DRM client with a master flag (column 4). Wait
        # for one that is not Plymouth, at most 30s, so a session that never
        # comes up still gets the console back.
        for _ in $(seq 300); do
          if awk 'FNR > 1 && $4 == "y" && $1 != "plymouthd" { found = 1 }
                  END { exit !found }' /sys/kernel/debug/dri/*/clients 2>/dev/null; then
            break
          fi
          sleep 0.1
        done

        # --retain-splash: Plymouth is no longer master, so leave the display
        # and the VT alone on the way out.
        plymouth quit --retain-splash || true
      '';
    };
  };

  # Hibernation is off on this machine, and it is not a preference -- an S4
  # attempt here bricks the GPU until the PSU is unplugged. 128 GiB of RAM
  # against a 14.9 GiB swap partition means the image does not fit, and amdgpu
  # does not survive the aborted hibernate that follows. See "The desktop wakes
  # up with a dead GPU" in CLAUDE.md for the whole chain.
  #
  # Belt and braces. protectKernelImage puts `nohibernate` on the kernel
  # command line, so S4 is impossible no matter what asks for it; the sleep
  # settings stop systemd trying in the first place, so a request fails loudly
  # instead of getting halfway. Plain suspend (s2idle) is unaffected by either.
  # The kexec that protectKernelImage also disables is unused here.
  security.protectKernelImage = true;

  systemd.sleep.settings.Sleep = {
    AllowHibernation = false;
    AllowSuspendThenHibernate = false;
    AllowHybridSleep = false;
  };

  # DP-1 loses HPD across an s2idle resume. amdgpu comes back believing nothing
  # is plugged into that port, and because no hotplug interrupt ever arrives it
  # never revisits the question -- the resume is completely silent in the
  # journal. The sink is healthy the entire time: forcing the detect over
  # debugfs brings the link straight up, EDID and link training included. So
  # this is HPD sense alone, not the monitor, and Windows on this same hardware
  # is unaffected. HDMI-A-1 carries no equivalent link state and never fails.
  #
  # "trigger_hotplug" is the forced path and the reason this works.
  # "echo detect > .../status" is NOT a substitute: that route consults HPD, so
  # it agrees the port is empty and reports disconnected. Power-cycling the
  # monitor by hand works for the same reason this does -- it manufactures an
  # HPD edge -- which is why the monitor looked guilty for a long time.
  #
  # The poll runs first so a healthy resume is left completely alone; only a
  # connector still dark after ~10s is forced. Both numbers are globbed because
  # neither is stable: the DRM card index and the dri debugfs index are assigned
  # at probe.
  systemd.services.dp-resume-hotplug = {
    description = "Force a DRM hotplug on DP-1, which loses HPD across resume";
    after = [ "post-resume.target" ];
    wantedBy = [ "post-resume.target" ];
    path = [ pkgs.coreutils ];

    serviceConfig = {
      Type = "oneshot";
      ExecStart = pkgs.writeShellScript "dp-resume-hotplug" ''
        for connector in DP-1; do
          for status in /sys/class/drm/card*-$connector/status; do
            [ -e "$status" ] || continue

            attempts=5
            state=""

            while [ "$attempts" -gt 0 ]; do
              read -r state < "$status"

              if [ "$state" = connected ]; then
                break
              fi

              attempts=$((attempts - 1))

              if [ "$attempts" -gt 0 ]; then
                sleep 2
              fi
            done

            if [ "$state" = connected ]; then
              continue
            fi

            for trigger in /sys/kernel/debug/dri/*/$connector/trigger_hotplug; do
              [ -e "$trigger" ] || continue
              echo "$connector still disconnected after resume; forcing hotplug"
              echo 1 > "$trigger"
            done
          done
        done
      '';
    };
  };

  networking = {
    wireguard.enable = true;
    nftables.enable = true;

    firewall = {
      enable = true;
      checkReversePath = false;
      trustedInterfaces = [ "tailscale0" ];
      allowedTCPPorts = [ 443 ];
      allowedUDPPorts = [
        1194
        config.services.tailscale.port
      ];
    };
  };

  time.timeZone = "America/New_York";

  services = {
    # Enable printing
    printing = {
      enable = true;

      drivers = with pkgs; [
        cups-filters
        cups-browsed
      ];
    };

    # Enable network printer discovery
    avahi = {
      enable = true;
      nssmdns4 = true;
      openFirewall = true;
    };

    # Enable firmware upgrades
    fwupd.enable = true;

    ollama = {
      enable = true;
      package = pkgs.ollama-rocm;
    };

    nordvpn.enable = true;

    tailscale.enable = true;
  };

  # Force nftables usage for tailscale
  systemd.services.tailscaled.serviceConfig.Environment = [
    "TS_DEBUG_FIREWALL_MODE=nftables"
  ];

  hardware.logitech.wireless = {
    enable = true;
  };

  programs.steam = {
    enable = true;
    remotePlay.openFirewall = true;
    dedicatedServer.openFirewall = true;
  };

  # Speed up boot w/ a VPN
  systemd.network.wait-online.enable = true;
  boot.initrd.systemd.network.wait-online.enable = false;
}
