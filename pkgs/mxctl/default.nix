{
  lib,
  rustPlatform,
}:
rustPlatform.buildRustPackage {
  pname = "mxctl";
  version = "0.1.0";

  # An explicit file set rather than lib.cleanSource, which would keep target/.
  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./Cargo.toml
      ./Cargo.lock
      ./src
      ./udev
    ];
  };
  cargoLock.lockFile = ./Cargo.lock;

  # The hidraw access the daemon needs, for the NixOS side of stewos.mxctl to
  # hand to services.udev.packages.
  postInstall = ''
    install -Dm644 udev/70-mxctl.rules -t $out/lib/udev/rules.d
  '';

  meta = {
    description = "Device daemon and CLI for Logitech HID++ mice with haptic feedback";
    longDescription = ''
      `mxctl daemon` finds a Logitech HID++ 2.0 mouse with the haptic feature
      (the MX Master 4) behind a Bolt or Unifying receiver, on Bluetooth or on
      a cable, keeps its configuration applied across reconnects, and serves
      `io.github.calebstewart.mxctl` on the session bus. It never plays a
      haptic by itself: `PlayHaptic` is there for the shell, the compositor or
      a script to call, and `mxctl haptic play <waveform>` is the same call
      from a terminal.
    '';
    homepage = "https://github.com/calebstewart/stewos";
    license = lib.licenses.mit;
    # hidraw and sysfs.
    platforms = lib.platforms.linux;
    mainProgram = "mxctl";
  };
}
