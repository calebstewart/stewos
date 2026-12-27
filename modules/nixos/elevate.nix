# doas and run0 through polkit, with a prompt that names the command.
#
# `doas` and `run0` (pkgs/elevate) are an unprivileged client. It connects to
# stewos-elevate.socket, which starts one stewos-elevate@ helper (root) per
# request. The helper reads who is asking from the kernel, asks polkit about
# the `art.calebstew.stewos.elevate` action with the exact command line, the
# directory and the requester as details, and on a yes starts that same
# command as a transient unit with run0's properties. Nothing is setuid, and
# because the helper builds both the prompt and the unit from one parsed
# request, the prompt cannot describe a different command from the one that
# runs.
#
# Why a helper rather than a run0 wrapper: systemd checks polkit for
# StartTransientUnit before it reads the unit's properties and passes only the
# unit's name, and polkitd takes details only from root. So nothing short of a
# root process can put the command in the prompt.
{
  lib,
  config,
  pkgs,
  ...
}:
let
  cfg = config.stewos.elevate;
in
{
  options.stewos.elevate = {
    enable = lib.mkEnableOption ''
      `doas` and `run0` that start the command as a transient unit after a
      polkit prompt naming the command, the target user, the directory and
      the requester, in place of the setuid `doas`. Only members of `wheel`
      can reach the helper, and only with an administrator's password (kept
      for polkit's five minutes)'';

    package = lib.mkPackageOption pkgs [ "stewos" "elevate" ] { };

    keepSetuidFallback = lib.mkEnableOption ''
      the setuid OpenDoas as well, renamed `doas-setuid`, for while this is
      being tried. Without it, the way in when the helper is broken is
      `systemd-run --pty bash`, with systemd's generic prompt'';

    path = lib.mkOption {
      type = lib.types.str;
      default = "/run/wrappers/bin:/etc/profiles/per-user/@user@/bin:/run/current-system/sw/bin";
      description = ''
        The `PATH` the command runs with, and the one argv[0] is resolved on
        (the prompt shows the file it found). `@user@` is the target user.
        The caller's own `PATH` is never used: it would make the prompt's
        `nixos-rebuild` whatever comes first in a user-writable directory.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    # The polkit action comes with the package's share/polkit-1. hiPrio: the
    # package's doas and run0 win over OpenDoas's and systemd's in the
    # system profile.
    environment.systemPackages = [ (lib.hiPrio cfg.package) ];

    # security.nix leaves doas on at mkDefault; this is the one place that
    # decides. The fallback keeps nixpkgs' doas whole (doas.conf, PAM) and
    # only renames its wrapper, which would otherwise shadow ours from
    # /run/wrappers/bin.
    security.doas.enable = cfg.keepSetuidFallback;
    security.wrappers = lib.mkIf cfg.keepSetuidFallback {
      doas.program = "doas-setuid";
    };

    # Pipe mode hands the command the caller's own terminal as its stdin;
    # with TIOCSTI a root command could type into the caller's shell after
    # it exits. Kernels since 6.2 can turn that off, and nothing here needs it.
    boot.kernel.sysctl."dev.tty.legacy_tiocsti" = lib.mkDefault 0;

    systemd.sockets.stewos-elevate = {
      description = "doas and run0 requests";
      wantedBy = [ "sockets.target" ];
      socketConfig = {
        ListenSequentialPacket = "/run/stewos-elevate.sock";
        Accept = true;
        # Only wheel can even ask. polkit still decides.
        SocketUser = "root";
        SocketGroup = "wheel";
        SocketMode = "0660";
        MaxConnections = 64;
        # Per uid: one user cannot take every slot from the others.
        MaxConnectionsPerSource = 16;
      };
    };

    systemd.services."stewos-elevate@" = {
      description = "doas and run0 request from %I";
      environment.ELEVATE_PATH = cfg.path;

      # A switch must not touch a helper that is serving a request: the
      # request may be the `doas nixos-rebuild switch` doing the switch, and
      # stopping the helper stops the command.
      restartIfChanged = false;
      stopIfChanged = false;
      unitConfig."X-StopOnRemoval" = false;

      serviceConfig = {
        ExecStart = "${cfg.package}/libexec/stewos-elevated";
        StandardInput = "null";
        StandardOutput = "journal";
        StandardError = "journal";

        # uid 0 is what systemd and polkit trust it for. Without
        # CAP_DAC_OVERRIDE root is held to mode bits like anyone, so it keeps
        # DAC_READ_SEARCH, to stat through directories another user has
        # closed when it resolves argv[0] and checks the working directory,
        # and KILL, because a pidfd liveness check (signal 0) to another
        # user's process is a kill(2) permission check. Nothing else.
        CapabilityBoundingSet = [
          "CAP_DAC_READ_SEARCH"
          "CAP_KILL"
        ];
        NoNewPrivileges = true;
        ProtectSystem = "strict";
        ProtectHome = "read-only";
        # No PrivateTmp: argv[0] and the working directory are resolved by
        # path, and the command runs in the real /tmp.
        PrivateNetwork = true;
        IPAddressDeny = "any";
        RestrictAddressFamilies = [ "AF_UNIX" ];
        RestrictNamespaces = true;
        RestrictRealtime = true;
        RestrictSUIDSGID = true;
        LockPersonality = true;
        MemoryDenyWriteExecute = true;
        ProtectClock = true;
        ProtectControlGroups = true;
        ProtectHostname = true;
        ProtectKernelLogs = true;
        ProtectKernelModules = true;
        ProtectKernelTunables = true;
        SystemCallArchitectures = "native";
        SystemCallFilter = [ "@system-service" ];
        UMask = "0077";
        # A handful of threads and a 192 KiB request at most.
        MemoryMax = "64M";
        TasksMax = 32;
      };
    };
  };
}
