# doas and run0 that start the command as a transient unit, authorised by
# polkit with a prompt naming the command. See modules/nixos/elevate.nix for
# the socket and the helper unit, and the "stewos.elevate" section of
# CLAUDE.md for why it is built this way.
{
  lib,
  rustPlatform,
  polkit,
}:
rustPlatform.buildRustPackage {
  pname = "stewos-elevate";
  version = "0.1.0";

  # An explicit file set rather than lib.cleanSource, which would keep target/.
  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./Cargo.toml
      ./Cargo.lock
      ./src
    ];
  };
  cargoLock.lockFile = ./Cargo.lock;

  # The text agent the client starts for a session no graphical agent serves
  # (SSH, a console), as run0 does.
  env.ELEVATE_PKTTYAGENT = "${lib.getBin polkit}/bin/pkttyagent";

  # One binary; the name it is run by picks doas's command line, run0's, or
  # the helper.
  postInstall = ''
    ln -s stewos-elevate $out/bin/doas
    ln -s stewos-elevate $out/bin/run0
    mkdir -p $out/libexec $out/share/polkit-1/actions
    ln -s ../bin/stewos-elevate $out/libexec/stewos-elevated
    cp ${./art.calebstew.stewos.elevate.policy} $out/share/polkit-1/actions/art.calebstew.stewos.elevate.policy
  '';

  meta = {
    description = "doas and run0 through polkit, with a prompt that names the command";
    longDescription = ''
      `doas` and `run0` hand the command to `stewos-elevated`, a root helper
      started per connection by a socket unit. The helper reads who is asking
      from the kernel, asks polkit with the exact command line, the directory
      and the requester as details, and then starts that same command as a
      transient unit with run0's properties. Nothing is setuid, and the prompt
      cannot describe a different command from the one that runs.
    '';
    homepage = "https://github.com/calebstewart/stewos";
    license = lib.licenses.mit;
    # polkit, systemd, ptys, SO_PEERPIDFD.
    platforms = lib.platforms.linux;
    mainProgram = "doas";
  };
}
