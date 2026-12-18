# lavish-axi (github:kunchenguid/lavish-axi): an editor for agent-written HTML
# artifacts. The agent writes a page, `lavish-axi page.html` opens it in the
# browser, the user annotates it and the agent reads the notes back.
#
# Built from source rather than the npm tarball, the way the README's "From
# source" section does it. Source builds have no telemetry: the Umami website
# ID is only baked in by upstream's release build (scripts/build.js reads it
# from the environment), and without one the client is a no-op.
#
# The skill is rewritten to call the installed `lavish-axi`. Upstream's tells
# the agent to run everything through `npx -y lavish-axi` so it works with
# nothing installed, which would fetch a second, unpinned copy from npm. The
# replacements are `--replace-fail`, so a regenerated skill breaks the build
# instead of silently going back to npx. The CLI's own output never says npx;
# only the skill does.
{
  lib,
  stdenv,
  fetchFromGitHub,
  fetchPnpmDeps,
  nodejs_22,
  pnpm_11,
  pnpmConfigHook,
  makeWrapper,
}:
stdenv.mkDerivation (finalAttrs: {
  pname = "lavish-axi";
  version = "0.1.100";

  src = fetchFromGitHub {
    owner = "kunchenguid";
    repo = "lavish-axi";
    tag = "lavish-axi-v${finalAttrs.version}";
    hash = "sha256-vOiGY3eMXWhtCnTBYVBD1Nj1g+29TbDK2E+D7WaVMOk=";
  };

  # Upstream's pnpm-workspace.yaml sets `trustPolicy: no-downgrade`, and the
  # pnpm in nixpkgs (newer than the 11.1.1 upstream pins) rejects two entries
  # in the lockfile as a "trust downgrade": an older release published without
  # the provenance a newer one had. Those two are exempted by exact version,
  # leaving the policy on for the rest. The lockfile's integrity hashes and
  # this derivation's own `hash` pin every tarball regardless. Both the fetch
  # and the offline install read the file, so both get the exemption.
  #
  # After a version bump, drop an entry once the fetch passes without it.
  trustPolicyExclude = ''
    cat >> pnpm-workspace.yaml <<'YAML'
    trustPolicyExclude:
      - chokidar@4.0.3
      - langium@3.3.1
    YAML
  '';

  pnpmDeps = fetchPnpmDeps {
    inherit (finalAttrs) pname version src;
    postPatch = finalAttrs.trustPolicyExclude;
    pnpm = pnpm_11;
    fetcherVersion = 5;
    hash = "sha256-f/EKJXUPpLRtu6zleyFQTaWHHvrY1TxTq7jHxxrUwZs=";
  };

  nativeBuildInputs = [
    nodejs_22
    pnpm_11
    pnpmConfigHook
    makeWrapper
  ];

  postPatch = finalAttrs.trustPolicyExclude + ''
    substituteInPlace skills/lavish/SKILL.md \
      --replace-fail \
        'You do not need lavish-axi installed globally - invoke it with `npx -y lavish-axi <html-file>`.'$'\n' "" \
      --replace-fail \
        'If lavish-axi output shows a follow-up command starting with `lavish-axi`, run it as `npx -y lavish-axi ...` instead.'$'\n' "" \
      --replace-fail 'npx -y lavish-axi' 'lavish-axi'
  '';

  buildPhase = ''
    runHook preBuild
    pnpm build
    runHook postBuild
  '';

  installPhase = ''
    runHook preInstall
    # Everything the browser needs (excalidraw, mermaid, react) is bundled into
    # dist/ by the build, so only the runtime dependencies are kept.
    pnpm prune --prod --ignore-scripts

    dir=$out/lib/node_modules/lavish-axi
    mkdir -p $dir $out/bin
    cp -r dist skills node_modules package.json plugin.json LICENSE THIRD-PARTY-NOTICES.md $dir/
    makeWrapper ${lib.getExe nodejs_22} $out/bin/lavish-axi \
      --add-flags "$dir/dist/cli.mjs"
    runHook postInstall
  '';

  passthru.skill = "${finalAttrs.finalPackage}/lib/node_modules/lavish-axi/skills/lavish";

  meta = {
    description = "Editor for agent-written HTML artifacts: review, annotate and send feedback";
    homepage = "https://github.com/kunchenguid/lavish-axi";
    changelog = "https://github.com/kunchenguid/lavish-axi/blob/lavish-axi-v${finalAttrs.version}/CHANGELOG.md";
    license = lib.licenses.mit;
    mainProgram = "lavish-axi";
    platforms = nodejs_22.meta.platforms;
  };
})
