{
  lib,
  config,
  pkgs,
  ...
}:
let
  cfg = config.stewos.user;
in
{
  imports = [ ../common/user.nix ];

  config = lib.mkIf (cfg.username != null) {
    # Setup extra user groups
    users.users.${cfg.username} = {
      description = cfg.fullname;
      group = cfg.username;
      extraGroups = [
        "wheel"
        "dialout"
      ]
      ++ cfg.groups;
      shell = pkgs.zsh;
      createHome = true;
      isNormalUser = true;
    };

    # Create the user group
    users.groups.${cfg.username} = { };

    # Enable our default shell
    programs.zsh.enable = true;

    # Allow the user to manage nix
    nix.settings.trusted-users = [ cfg.username ];

    # Set the default location for the flake repository
    programs.nh.flake = lib.mkDefault "${config.users.users.${cfg.username}.home}/git/stewos";

    # Allow the default user to use 'doas' for privesc (the setuid OpenDoas;
    # stewos.elevate's doas asks polkit instead).
    security.doas.extraRules = lib.mkIf config.security.doas.enable [
      {
        users = [ cfg.username ];
        keepEnv = true;
        persist = true;
      }
    ];

    # Allow SSH inbound
    services.openssh.settings.AllowUsers = [ cfg.username ];
  };
}
