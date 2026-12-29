# Temporary fixes for nixpkgs packages that fail to build. Each entry says what
# broke and when it can go; delete it once nixpkgs carries the fix itself.
#
# Applied by flake.nix next to the StewOS overlay, but deliberately not part of
# overlays.default: consumers of StewOS should not inherit our workarounds.
_final: prev: {
  pythonPackagesExtensions = prev.pythonPackagesExtensions ++ [
    (_pyfinal: pyprev: {
      # hid-parser 0.1.0 (Solaar's dependency, so hardware.logitech.wireless)
      # declares `flit_core >=3.2,<4`, and nixpkgs moved flit-core to 4.x in
      # December 2026. Nothing hid-parser uses changed in flit_core 4, so the
      # bound is just lifted. --replace-fail makes the build fail when upstream
      # changes the line, which is the signal to drop this.
      hid-parser = pyprev.hid-parser.overridePythonAttrs (old: {
        postPatch = (old.postPatch or "") + ''
          substituteInPlace pyproject.toml \
            --replace-fail "'flit_core >=3.2,<4'" "'flit_core >=3.2'"
        '';
      });
    })
  ];
}
