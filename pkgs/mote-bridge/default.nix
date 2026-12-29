{
  lib,
  rustPlatform,
  fetchFromGitHub,
  pkg-config,
  makeWrapper,
  aws-lc,
}:
rustPlatform.buildRustPackage (finalAttrs: {
  pname = "mote-bridge";
  version = "0.7.2";

  # The whole Mote project (the web page, its plugins, the bridge); the bridge
  # is the Rust crate under bridge/. Bridge releases are tagged bridge-vX.Y.Z,
  # apart from the page's own vX.Y.Z tags.
  src = fetchFromGitHub {
    owner = "JaminB";
    repo = "mote";
    tag = "bridge-v${finalAttrs.version}";
    hash = "sha256-4GNoLLybayn4Cxj7At2UK1eJKW04XjuFidAoiC4+O8w=";
  };
  sourceRoot = "${finalAttrs.src.name}/bridge";

  cargoHash = "sha256-YvQz+aU944o0IB4D/FAvcU1cy9SSMMddhlzLgyLIHBs=";

  # aws-lc-sys (the rustls crypto backend, and the bridge's own SHA-256) links
  # nixpkgs' aws-lc: the cargo setup hook sets AWS_LC_SYS_USE_SYSTEM=1 rather
  # than let it build its vendored copy.
  nativeBuildInputs = [
    pkg-config
    makeWrapper
  ];
  buildInputs = [ aws-lc ];

  # The test binary asserts at compile time that it is a debug build: only a
  # debug build is guaranteed never to install, register or replace anything.
  checkType = "debug";

  # The page the bridge pairs with and accepts requests from is baked in at
  # build time (`option_env!`); without it a build pairs with
  # http://localhost:8137. This is the value upstream's release workflow uses.
  env.MOTE_SITE = "https://jaminb.github.io/mote";

  # A release build installs itself on first run: it copies its own program
  # file to ~/.local/bin/mote-bridge, writes an XDG autostart entry pointing
  # at that copy, and from then on replaces the copy from GitHub releases when
  # the page asks it to update. Under Nix every one of those is wrong (a copy
  # of a store path that the store will never update, an autostart entry
  # alongside the systemd unit). MOTE_NO_INSTALL makes every start "portable":
  # it runs where it is, never touches the install place or the autostart
  # entry, and refuses self-updates ("not installed"). The variable is used
  # rather than the --no-install flag because any flag other than --no-open /
  # --autostart stops a second, hand-started copy from simply opening the
  # running bridge's pairing link.
  postInstall = ''
    wrapProgram $out/bin/mote-bridge --set MOTE_NO_INSTALL 1
  '';

  meta = {
    description = "Local bridge that opens real BitTorrent connections for the Mote web page";
    longDescription = ''
      Mote is a web page (https://jaminb.github.io/mote) that pairs with this
      bridge running on the same machine; the bridge does the BitTorrent
      networking the browser cannot, and serves the page over a token-guarded
      local HTTP API. Data is cached under the XDG cache directory (20 GB by
      default) and kept files go to ~/Downloads/Mote.

      This build never installs itself, registers an autostart entry or
      updates itself: run it from a service (`services.mote-bridge`) or by hand.
      Starting it by hand while one is running opens the running bridge's
      pairing link.
    '';
    homepage = "https://github.com/JaminB/mote";
    changelog = "https://github.com/JaminB/mote/releases/tag/bridge-v${finalAttrs.version}";
    license = lib.licenses.mit;
    # Upstream also builds macOS and Windows; only Linux is wired up and tested here.
    platforms = lib.platforms.linux;
    mainProgram = "mote-bridge";
  };
})
