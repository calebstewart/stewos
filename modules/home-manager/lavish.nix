# Lavish (github:kunchenguid/lavish-axi), the HTML artifact editor for coding
# agents: the CLI, plus its `lavish` skill linked into each agent that should
# know about it.
#
# Deliberately `programs.lavish` rather than `stewos.lavish`: nothing here is
# StewOS-specific beyond the package default, so it is written the way a
# home-manager program module would be.
#
# The skill comes from the package, not from `npx skills add`, so it always
# matches the installed CLI. pkgs/lavish-axi rewrites it to call `lavish-axi`
# instead of `npx -y lavish-axi`; it is a stub that defers to the CLI's own
# `--help`, `design` and `playbook` output for the actual guidance.
#
# Each agent's skill directory follows that agent's own relocation variable
# (CLAUDE_CONFIG_DIR, CODEX_HOME, COPILOT_HOME) when something in the home --
# home-manager's own program modules included -- sets it in
# `home.sessionVariables`, so the skill lands where the agent will look. Only
# the `lavish` entry is linked; the directory itself stays a plain directory
# so skills installed by hand or by other modules coexist.
#
# Not covered: upstream's session hook (`lavish-axi setup hooks`), which edits
# each agent's settings file in place, and the Agent Plugin registration for
# VS Code and Cursor. Both bring the same skill.
{
  lib,
  config,
  pkgs,
  ...
}:
let
  inherit (lib) mkOption types;
  cfg = config.programs.lavish;
  home = config.home.homeDirectory;
  vars = config.home.sessionVariables;

  mkAgent =
    {
      name,
      default ? false,
      defaultText ? "false",
      skillsDir,
      skillsDirText,
    }:
    {
      enable = mkOption {
        type = types.bool;
        inherit default;
        defaultText = lib.literalExpression defaultText;
        description = "Whether to install the `lavish` skill for ${name}.";
      };

      skillsDir = mkOption {
        type = types.str;
        default = skillsDir;
        defaultText = lib.literalExpression skillsDirText;
        description = ''
          The directory ${name} reads user-level skills from. The skill is
          linked to `<skillsDir>/lavish`.
        '';
      };
    };
in
{
  options.programs.lavish = {
    enable = lib.mkEnableOption "Lavish, an editor for agent-written HTML artifacts";

    package = lib.mkPackageOption pkgs [ "stewos" "lavish-axi" ] { };

    agents = {
      claude-code = mkAgent {
        name = "Claude Code";
        default = config.programs.claude-code.enable or false;
        defaultText = "config.programs.claude-code.enable";
        skillsDir = "${vars.CLAUDE_CONFIG_DIR or "${home}/.claude"}/skills";
        skillsDirText = ''"''${config.home.sessionVariables.CLAUDE_CONFIG_DIR or "~/.claude"}/skills"'';
      };

      codex = mkAgent {
        name = "Codex";
        default = config.programs.codex.enable or false;
        defaultText = "config.programs.codex.enable";
        skillsDir = "${vars.CODEX_HOME or "${home}/.codex"}/skills";
        skillsDirText = ''"''${config.home.sessionVariables.CODEX_HOME or "~/.codex"}/skills"'';
      };

      opencode = mkAgent {
        name = "OpenCode";
        default = config.programs.opencode.enable or false;
        defaultText = "config.programs.opencode.enable";
        skillsDir = "${config.xdg.configHome}/opencode/skills";
        skillsDirText = ''"''${config.xdg.configHome}/opencode/skills"'';
      };

      copilot = mkAgent {
        name = "GitHub Copilot CLI";
        skillsDir = "${vars.COPILOT_HOME or "${home}/.copilot"}/skills";
        skillsDirText = ''"''${config.home.sessionVariables.COPILOT_HOME or "~/.copilot"}/skills"'';
      };
    };
  };

  config = lib.mkIf cfg.enable {
    home.packages = [ cfg.package ];

    home.file = lib.mapAttrs' (
      _: agent: lib.nameValuePair "${agent.skillsDir}/lavish" { source = cfg.package.skill; }
    ) (lib.filterAttrs (_: agent: agent.enable) cfg.agents);
  };
}
