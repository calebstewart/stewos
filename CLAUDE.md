# StewOS

A Nix flake managing NixOS, Nix-Darwin (macOS) and Home-Manager configurations
for several machines, along with the modules, packages and helper libraries they
are built from. All configuration lives under options named `stewos.*`.

## Project Structure

```
stewos/
├── flake.nix          # Inputs + every output, declared explicitly.
│                      # The only place flake inputs are captured.
├── overlays/          # The StewOS overlay (adds pkgs.stewos.*)
├── pkgs/              # Package definitions; plain callPackage derivations
│   └── default.nix    # Explicit list of every package in the scope
├── lib/               # Pure helpers: takes a nixpkgs lib, returns functions
│   ├── caelestia.nix  # The caelestia shell's colour scheme from a base16 palette
│   ├── desktop.nix    # Shared desktop helpers (command line construction)
│   ├── rofi.nix       # Rofi command line construction
│   ├── rasi/          # RASI DSL for Rofi theme generation
│   └── docs/          # Extraction half of the documentation generator
├── docs/              # This flake's own site: config + hand-written prose
├── modules/
│   ├── common/        # Options shared by NixOS and Home-Manager
│   ├── nixos/         # NixOS system modules (default.nix lists them)
│   ├── home-manager/  # Home-Manager user modules
│   └── nix-darwin/    # macOS system modules
├── hosts/             # Machine-specific configuration only
│   ├── common/        # Policy shared between machines
│   │   ├── workstation.nix # the Framework machines' NixOS side
│   │   └── windows/        # every Windows machine: configuration.nix + home.nix
│   ├── framework-desktop/  # AMD Framework desktop
│   ├── framework13/        # Framework Laptop 13 Pro (Intel Core Ultra Series 3)
│   ├── framework16/        # Framework 16 laptop
│   ├── framework16-win/    # Windows side of framework16's dual boot, via winpkgs
│   ├── huntress-mbp/       # Apple Silicon MacBook (work)
│   └── gaming-windows/     # Windows 11 desktop, via winpkgs: configuration.nix (system) + home.nix
└── templates/         # Flake templates for new systems
```

## Key Patterns

### Module Structure

Modules are ordinary module files, imported by path. `inputs` arrives through
`specialArgs`, which `flake.nix` sets once:

```nix
{
  inputs,
  lib,
  config,
  pkgs,
  ...
}:
let
  cfg = config.stewos.moduleName;
in
{
  options.stewos.moduleName = {
    enable = lib.mkEnableOption "feature description";
  };

  config = lib.mkIf cfg.enable {
    # configuration
  };
}
```

Take `inputs` only if you actually use it. Because modules are paths, the module
system deduplicates them, so importing the same one twice is harmless.

A module that needs several files gets a directory with a `default.nix`
(`modules/nixos/looking-glass/`, `modules/home-manager/desktop/`). Everything
else is a single `{name}.nix`.

### No Automatic Discovery

Nothing is discovered by scanning directories. To add a module, add a line to
the relevant `modules/{platform}/default.nix`; to add a package, add a line to
`pkgs/default.nix`. This keeps every import greppable.

### Host Configuration

`hosts/{hostname}/` holds configuration only. The outputs are declared in
`flake.nix` using the `mkNixOSHost` / `mkDarwinHost` / `mkWindowsHost` / `mkHome`
helpers defined there, so the full set of configurations is visible in one file.

Windows hosts come from the `winpkgs` input (`github:calebstewart/winpkgs`,
nix-darwin-shaped: Nix evaluates, PowerShell applies) and are split the way
NixOS + home-manager are:

- `windowsConfigurations.<host>` (`mkWindowsHost`, `hosts/<host>/configuration.nix`)
  is the *system* configuration -- `HKLM`, `%ProgramData%`, machine-scope
  packages -- applied elevated, plus the NixOS-WSL distro that evaluates and
  applies everything. winpkgs builds the distro as a deliberately slim system
  (NixOS-WSL, flakes, `git`; *not* a StewOS workstation, it does not import
  `modules/nixos`) and exposes it as `config.system.build.wsl`, which `flake.nix`
  also surfaces under `nixosConfigurations.<host>`. Extend it through
  `wsl.modules`.
- `windowsHomeConfigurations."<Windows user>@<host>"` (`mkHome` with a
  `*-windows` system and `hostname`, `hosts/<host>/home.nix`) is the *home*
  configuration -- `HKCU`, `%USERPROFILE%`, user-scope packages, the shell --
  applied as the user, never elevated. It speaks home-manager's names
  (`home.file`, `xdg.configFile`, `home.packages`, `home.sessionVariables`),
  so `mkHome` is one builder for every user@host. Kept out of
  `homeConfigurations` on purpose: it is not a home-manager object.

A resource in the wrong tree (an `HKLM` key in `home.nix`) is an evaluation
error naming the other tree. Each half is applied from a Windows terminal on
its own -- `winpkgs system switch` (WSL distro, then the system, with one UAC
prompt) and `winpkgs home switch` -- and each keeps its own generations. There
is no command that applies both. The docs generator does not yet build host
pages for either half.

`hosts/common/windows/configuration.nix` turns on Hyper-V and puts each
machine's home users (read off `winpkgs.homes`) in the built-in `Hyper-V
Administrators` group, which is what lets an unelevated session -- and the
steward units started from it -- control VMs. Two things winpkgs reports but
does not do: the feature needs a restart the first time it is enabled, and
group membership only reaches the logon token at the next sign-in, so a
fresh `Get-VM` right after the first apply still returns nothing. A VHDX
outside the user's own profile may also need NTFS access granted by hand;
VMMS only handles the ACLs on disks it attaches.

`hosts/common/workstation.nix` carries the policy the Framework machines
share. `system.stateVersion` deliberately stays per-host and must never move
into shared configuration.

### Packages and the Overlay

Packages under `pkgs/` never reference flake inputs. Anything that must come
from an input (a `flake = false` source tree, a colour scheme) is injected into
the scope by `overlays/default.nix` and resolved by argument name. Custom
packages are reached as `pkgs.stewos.<name>`.

The modules expect two overlays on `pkgs`: `stewos.overlays.default` and NUR
(the `firefox` module pulls addons from `pkgs.nur`). `flake.nix` applies both.

### Documentation

`nix build .#docs` generates a complete static site -- searchable options,
packages, hosts, `lib/`, outputs and inputs -- and `.github/workflows/pages.yml`
publishes it. It is two halves with a JSON document between them:

- **`lib/docs/`** evaluates the flake and writes one `docs.json`. It lives in
  `lib/` rather than under `docs/` so the generator documents its own entry
  point, and it keeps `lib/`'s contract: the *file* is pkgs-free, and `mkSite`
  takes `pkgs`, `self` and `inputs` as arguments the way `mkCommandLine` takes a
  package.
- **`pkgs/flakedoc/`** is the Rust renderer. Ordinary `callPackage`, no flake
  inputs, so splitting the pair into its own repository is a move rather than a
  rewrite.
- **`docs/`** is only this flake's site inputs: `flakedoc.toml` and `content/`.
  Both halves read the TOML.

Things that are the way they are on purpose:

- **Module trees are evaluated against a machine that does not exist.** A tree
  cannot be evaluated alone -- `modules/nixos/default.nix` imports stylix, whose
  nvf module probes `options.programs`, so `lib.evalModules` dies the moment
  `.options` is touched -- so each goes through its real evaluator with a stub
  host. Using one of the real hosts instead works and is wrong: an option whose
  default reads `config` then documents that host's value. `kvmfr.owner`
  documented itself as `"caleb"` before this was fixed. Keep the stub minimal
  for the same reason.
- **Options are recognised by declaration path, not by name prefix.** An option
  is ours when a declaration lives inside `self.outPath`. That needs no
  configuration and catches `programs.nh`, which is the *only* thing the darwin
  tree declares -- a `stewos.` prefix filter would document nothing there. Note
  the modules must be imported as `"${self}/modules/nixos"`; a relative
  `./modules/nixos` copies a second store path and the filter silently matches
  nothing.
- **A module imported as a value has no file, so give it one.** A bare
  `imports = [ inputs.embermug-tray.homeManagerModules.default ]` leaves the
  module system crediting upstream's `services.embermug-tray.*` to the StewOS
  file that imported it, and the declaration filter cannot tell the difference.
  Both such imports -- embermug-tray and caelestia -- are therefore wrapped:

  ```nix
  imports = [
    {
      _file = "${inputs.embermug-tray}/nix/hm-module.nix";
      imports = [ inputs.embermug-tray.homeManagerModules.default ];
    }
  ];
  ```

  Do not replace this with `excludeOptions` in `flakedoc.toml`. That list is
  the fallback for imports you do not control; `_file` fixes the attribution
  properly and improves the module's error messages too. Re-declaring the
  offending option with a `defaultText` does *not* work -- `mergeOptionDecls`
  folds with `opt.options // res`, so upstream's declaration wins.
  `nixos-update-manager` is the counter-example: its flake sets `_file` on
  the exported module itself, so `update-manager.nix` imports it bare.
- **Host pages are the reference's worked examples**, built from
  `definitionsWithLocations`, one entry per defining file so shared policy stays
  distinct from what a machine asked for itself. Definitions from `modules/` are
  dropped -- a module's own `mkDefault` is documented on the module's page.
  Every lookup is `tryEval`-guarded: an option can be perfectly documented and
  still refuse to evaluate on one host.
- **`warningsAreErrors = true`.** The docs build fails on an option with no
  description or no type, which is the cheapest way to keep every option
  documented.

## Build Commands

```bash
# Rebuild the system (NixOS or nix-darwin) and then this user's home
stewctl os switch
stewctl home switch

# What stewctl resolved -- flake, attribute, and where each came from
stewctl os status

# Update inputs (all, or one)
stewctl flake update
stewctl flake update nixpkgs

# Test in VM
nix run .#framework-desktop-vm

# Build the documentation site and serve it (port is optional, defaults to 8080)
nix run .#docs
nix run .#docs -- 9000

# Just the artifact
nix build .#docs

# Format and verify
nix fmt
nix flake check --all-systems
```

## Adding Components

### New Module

Create `/modules/{platform}/{name}.nix` and add it to that platform's
`default.nix`:
- Use the `stewos.{name}.enable` option pattern
- Wrap config in `lib.mkIf cfg.enable`

### New Package

Create `/pkgs/{name}/default.nix`:
```nix
{
  lib,
  stdenv,
}:
stdenv.mkDerivation {
  pname = "package-name";
  # ...
}
```
then add `{name} = self.callPackage ./{name} { };` to `/pkgs/default.nix`.

If it needs something from a flake input, add that value to the scope in
`/overlays/default.nix` and take it as an argument here. Set `meta.platforms` on
anything that is not cross-platform, or it will break the `packages` output on
darwin.

### New Host

Create `/hosts/{hostname}/` with `configuration.nix`, `home.nix` and (for NixOS)
`hardware-configuration.nix`, then declare the outputs in `flake.nix`.

## NixOS Modules

| Module | Purpose |
|--------|---------|
| `stewos.base` | Boot loader, Plymouth, Nix settings, `nh`. Enabled by default |
| `stewos.audio` | PipeWire/JACK/ALSA with realtime scheduling. `noiseCancellation` adds an rnnoise filter chain in front of the microphone, as a WirePlumber *smart filter* rather than a virtual source the user has to select -- see below |
| `stewos.autologin` | greetd + regreet, straight into a session |
| `stewos.containers` | Docker (Podman is present but commented out) |
| `stewos.desktop-services` | Portals, polkit, graphical session services |
| `stewos.elevate` | `doas` and `run0` through polkit, not setuid, with the command in the prompt -- see below. framework-desktop only so far, with `keepSetuidFallback` |
| `stewos.greeter` | Display manager; alternative to `autologin` |
| `stewos.looking-glass` | Looking Glass client; its config is modelled as options |
| `stewos.mxctl` | udev rule giving the seat hidraw access to Logitech devices, for the home tree's `stewos.mxctl` daemon -- see "mxctl" below |
| `stewos.sshd` | SSH server |
| `stewos.virtualisation` | KVM/QEMU/libvirt + VFIO hooks |
| `stewos.zsa` | udev rules for ZSA keyboards |

`networking.nix`, `security.nix` and `user.nix` have no enable flag and apply
unconditionally. `security.nix` is what disables `sudo` in favour of `doas`
(the setuid OpenDoas at `mkDefault`; `stewos.elevate` decides when it is on);
`user.nix` creates the account described by `stewos.user`.

### stewos.elevate

`stewos.elevate` (`modules/nixos/elevate.nix`, `pkgs/elevate/`, Rust) replaces
the setuid `doas` with one that asks polkit, and shadows systemd's `run0`
with the same thing. The point is the prompt: strata's card (and
hyprpolkitagent's dialog) shows the exact command line, the target user, the
directory and who asked, where real run0 can only say "start transient unit
'run-p…'".

How it fits together:

- `doas` / `run0` are one unprivileged client binary; argv[0] picks OpenDoas's
  command line (`-u -s -n -L`) or run0's subset (`-u -g -D --setenv --pty
  --pipe --no-ask-password`). Anything else is refused, never approximated.
- It connects to `stewos-elevate.socket` (`/run/stewos-elevate.sock`,
  `SOCK_SEQPACKET`, `Accept=yes`, group `wheel`, mode 0660), which starts one
  `stewos-elevate@` (root, sandboxed) per request.
- The helper reads who asked from `SO_PEERCRED`/`SO_PEERPIDFD`, resolves
  argv[0] on the *unit's* PATH (`stewos.elevate.path`), and calls polkit's
  `CheckAuthorization` for `art.calebstew.stewos.elevate` with
  `command_line`, `directory`, `from`, `environment` and `polkit.message`.
  On a yes it calls `StartTransientUnit` itself with run0's properties
  (`PAMName=systemd-run0`, `Type=exec`, `Description=[doas] …`), with the
  client's pty or stdin/stdout/stderr, waits, and returns the exit status.

Things that are the way they are on purpose:

- **There has to be a root helper.** systemd 262's `StartTransientUnit`
  checks `manage-units` before it reads the properties and passes polkit only
  `unit` and `verb`, and polkitd accepts details only from uid 0 (or an
  action's owner). A wrapper around `systemd-run` can only pick the unit's
  *name*, which the client controls and is therefore worse than nothing.
  strata#363 (patch systemd to pass the command) would make the helper
  shrinkable to a translator, not unnecessary today.
- **The helper both authorises and starts.** That is what makes the prompt
  honest: it is rendered from the same parsed request the unit is built from,
  and the request is a closed schema (`deny_unknown_fields`, no unit
  properties). Do not add a field that reaches the unit without also reaching
  the prompt.
- **The command is in the message**, not only in a detail:
  `polkit.message` is `Run as root: $(command_line) in $(directory)`, which
  polkitd expands, so pkttyagent (which shows nothing but the message) names
  the command too; strata's card shows it twice. The expansion is one pass --
  an inserted value is not rescanned, so an argument reading `$(from)` stays
  literal -- and only names that pass `plain_name` go into the template.
- **The command line is escaped, never truncated** (`src/quote.rs`):
  everything outside printable ASCII becomes `\uXXXX` inside `$'…'`, and so
  does a run of three or more spaces. Not a table of dangerous Unicode: bidi
  overrides, right-to-left letters, blanks, combining marks and homoglyphs
  (`/etc/p\u0430sswd`) are all just "not ASCII". `arguments` gives the count.
- **The polkit subject is the client itself**, by its `SO_PEERPIDFD` (no
  pid fallback, no parent), with `auth_admin_keep`. polkit counts another
  client as the same subject only when it has the same uid, the same living
  parent, cgroup and terminal, so a kept authorisation covers the next doas
  from the same shell (or nh) for five minutes, but not a doas run by a
  script that shell starts (a different parent). That is narrower than doas's
  `persist`, and it is not bound to the command: any doas from that shell in
  those five minutes runs without asking (it still logs). `doas -L` revokes
  the session's kept authorisations; one granted through pkttyagent is
  scoped to that client process and polkit lets nobody revoke it, so it
  lapses on its own, and `-L` says so.
- **`from` is informational.** It is the parent's comm (which the parent
  picks), its pid, the terminal and the client's cgroup leaf. Never decide on
  it.
- **The working directory is the caller's or an error.** One the target
  cannot enter (`doas -u bob` from a 0700 home) is refused before the prompt,
  rather than quietly replaced.
- **The environment is fresh** (target's HOME/USER/SHELL, the module's PATH,
  a fixed `TERMINFO_DIRS`, `DOAS_USER`/`SUDO_*`) plus `TERM`, `COLORTERM`,
  `LANG`, `LANGUAGE` and `LC_*` -- and those only when the value has no `/`
  or `%`, so none can name a file. Nothing that points root at a path
  (`TERMINFO`, `NIX_PATH`, `SSH_AUTH_SOCK`, `LD_PRELOAD`) is inherited,
  because inherited variables are not in the prompt. Pass it explicitly
  (`env VAR=… cmd`, which nh does, or `run0 --setenv`) and it is. The
  `systemd-run0` PAM session then applies `/etc/pam/environment`, so on
  NixOS `PATH` and `TERMINFO_DIRS` end up as the system profile's.
- **The helper is bounded**: 10 s to send a request, 16 connections per uid
  and 64 in all, `MemoryMax`/`TasksMax`, a bounded signal queue. systemd's
  signals are matched on its unique bus name, and a lost `JobRemoved` is
  caught by the unit's `Job` property. Whatever fails after the start, a
  guard stops the unit.
- **Some things are accepted, not fixed.** Before polkit is asked, the error
  messages say whether a path exists and whether the target can enter a
  directory, to any member of wheel. The command line is in the journal
  (`stewos-elevate@` logs it, and the unit's description is it), so secrets
  on a command line are logged, as with sudo. `doas-setuid` under
  `keepSetuidFallback` is ordinary OpenDoas and its own way around all of
  this. Nix `trusted-users` are root in effect without asking anyone. The
  `systemd-run0` PAM stack has no `pam_systemd`, so the command gets no
  logind session of its own (as with run0). The module sets
  `dev.tty.legacy_tiocsti = 0` at `mkDefault`, because pipe mode hands the
  command the caller's terminal.
- **A switch never touches a running helper** (`restartIfChanged`,
  `stopIfChanged`, `X-StopOnRemoval` all false): the request it serves may be
  the `doas nixos-rebuild switch` doing the switch.
- **Without a graphical agent** (SSH, a console) the client starts
  `pkttyagent` for itself, as run0 does: `--fallback` in a logind session,
  plain outside one (polkitd ignores fallbacks for a sessionless subject).
  "In a session" is polkit's rule, not logind's `GetSessionByPID`: a desktop
  terminal runs under `user@.service`, in no session, and polkit counts it
  as in its user's *display* session. Asking logind alone made a desktop
  `doas` start pkttyagent as a plain agent, which polkit prefers to
  strata's, so the prompt went to the terminal instead of the card. With
  strata running, strata's card wins and a terminal `doas` brings up the
  card.
- **No passwordless path**: no polkit rule returns YES for the action, and it
  does not affect `nixos-update-apply@` (whose `passwordlessGroup` stays null).
- **The command is not a child of the shell** -- the price of not being
  setuid, shared with run0: no inherited rlimits, namespaces or cgroup, and
  it cannot work from inside a container or bwrap sandbox.

The rollout is staged: framework-desktop runs it with `keepSetuidFallback`,
which keeps nixpkgs' OpenDoas whole but renames its wrapper `doas-setuid`
(otherwise `/run/wrappers/bin/doas` would shadow ours). Once that has held up,
it moves to `hosts/common/workstation.nix` without the fallback. The way in
when the helper is broken and there is no fallback is `systemd-run --pty
bash` (systemd's own generic prompt), or the previous boot generation.
`nix build .#checks.x86_64-linux.elevate -L` is its VM test.

### Microphone noise cancellation

`stewos.audio.noiseCancellation` writes one `pipewire.conf.d` drop-in loading
`libpipewire-module-filter-chain` with `rnnoise-plugin`'s LADSPA suppressor.
The Framework machines get it from `hosts/common/workstation.nix`.

The part worth knowing is that it is a **WirePlumber smart filter**
(`filter.smart = true` on the source node, and deliberately *no*
`filter.smart.target`), not a virtual source the user selects:

- A targetless smart filter is inserted between the default device and any
  stream that has not named a target of its own. So `wpctl set-default` still
  picks the *microphone* -- the filter follows it -- while an application that
  deliberately asks for a specific device still gets that device unfiltered.
- The obvious alternative, giving the virtual source a high `priority.session`
  so it becomes the default, breaks the microphone choice: the filter's own
  capture side is the thing that reads the default source, so once it *is* the
  default there is nowhere left to express which mic to filter. The desktop has
  five sources; this is not hypothetical.
- Both nodes carry an explicit `node.link-group = "rnnoise"`. The module would
  otherwise generate one from its pid. WirePlumber keys a filter's identity off
  that group, and it is also what stops the capture side from being linked back
  to the source it feeds.

This module used to set `programs.noisetorch.enable`. It does not any more, and
should not again: NoiseTorch is the same rnnoise suppressor driven by hand, so
running it on top of the filter chain processes the signal twice.

### stewctl

`stewctl` (`pkgs/stewctl/`, Rust) is the one command for building and
switching on every host. It is a **dispatcher**: nh does the work on NixOS and
macOS, winpkgs on Windows; stewctl only decides which configuration and which
engine. Every verb is a subcommand of its target, as in nh --
`stewctl os <verb>` or `stewctl home <verb>` -- and there is deliberately no
command that applies both; a bare `stewctl switch` is a usage error.

It finds its configuration from files the modules write, not from the
hostname: `/etc/stewctl/os.json` from the NixOS and darwin trees
(`modules/{nixos,nix-darwin}/stewctl.nix`) and `~/.config/stewctl/home.json`
from the home tree, driven by `stewos.stewctl.{flake,attribute}`
(`modules/common/stewctl.nix`). A system's `flake` defaults to
`programs.nh.flake`, its `attribute` to the hostname; a home's `attribute` is
set by `mkHome` from its `hostname`, which is why every `mkHome` call passes
one. `stewctl <target> status` prints what it resolved and where from.

`stewctl switch --if-running`, exactly, is reserved: it was steward's control
command before that was renamed, and home generations from before the rename
run it on activation, rollbacks included. It is forwarded to `stewardctl`, and
must never become a rebuild.

On Windows the *home* installs it -- `modules/home-manager/stewctl.nix`, under
the `options ? windows` guard, cross-builds `pkgs/stewctl` with the home's
Windows `pkgs` (which has no StewOS overlay, hence `callPackage` by path) into
`%LOCALAPPDATA%\stewctl\bin` on the user PATH, and takes the flake from
`winpkgs.cli.flake`. `mkWindowsHost` writes `%PROGRAMDATA%\stewctl\os.json`
with only the attribute; `stewctl os` borrows the home's flake, since the
checkout lives in a user profile. Every verb hands off to the installed winpkgs
CLI (`pwsh -File %LOCALAPPDATA%\winpkgs\runtime\cli.ps1`). The package
remaps `/nix/store` out of the binary on Windows, as steward's does, because
winpkgs refuses files that mention it.

## Home-Manager Modules

| Module | Purpose |
|--------|---------|
| `stewos.desktop` | Hyprland (Linux) / Aerospace (macOS) / komorebi (Windows) and surrounding services |
| `stewos.neovim` | Neovim: plain Lua config (`modules/home-manager/neovim/config/`, lazy.nvim) shared by all platforms; Nix supplies tools and `generated.lua` |
| `stewos.zsh` | Shell; turns on `stewos.oh-my-posh` by default |
| `stewos.oh-my-posh` | The prompt, one definition for zsh (Linux, macOS) and PowerShell (Windows): home-manager's `programs.oh-my-posh.settings`, which winpkgs' `programs.powershell` also reads. Colours come from `config.colorScheme`, and a `root` segment lights `⚡` when the session is root or elevated (`sudo pwsh`). Do not put a host back on `useTheme`: an upstream theme cannot be extended, and `settings` and `useTheme` are mutually exclusive |
| `stewos.git` | Git with SSH signing and per-directory identities |
| `stewos.delta` | delta as git's pager for diff/log/show/blame, side-by-side with line numbers. Only `enable` is exposed; everything else is home-manager's `programs.delta.options`. `syntax-theme = "base16"` so it follows the terminal palette exactly as `stewos.bat` does, rather than reading `colorScheme` itself. No shell aliases or wrappers: delta styles plain `diff` and grep output piped to it unaided, and reads the same `[delta]` git config when it does |
| `stewos.rofi` | Rofi, themed through the RASI DSL |
| `services.nixos-update-manager` | Update daemon from the `nixos-update-manager` flake (external, not a `stewos.*` module): a tray item, or a strata overlay tile under `shell = "strata"`. `update-manager.nix` imports the upstream module and only fills in StewOS defaults -- `flakePath`, the frontend, `autoPush`, `quietInputs`, the desktop terminal, `nvim`, Claude from `llm-agents`, palette-derived icon colours -- each as `mkDefault`; hosts enable and customise it at the upstream namespace. See "update-manager" below |
| `programs.yasb` | YASB status bar, Windows only. Deliberately *not* a `stewos.*` module: it is written in winpkgs' shape (`package` from winget, `settings` → `~/.config/yasb/config.yaml`, `style` → `styles.css`, the `YASB` Run value or `service.enable` for steward) so it can be upstreamed to winpkgs as is. The StewOS-specific parts are the `options ? windows` guard around `config` and the `null` fallback in `package`'s default (the docs host pages force every default on a Linux stub), both of which go when it moves. `stewos.desktop` turns it on for every Windows home and configures it (`desktop/windows/yasb.nix`); the module itself only knows YASB. As a service, a changed file restarts the unit, because winpkgs replaces files rather than modifying them and YASB's watcher only sees modifications |
| `programs.lavish` | The `lavish-axi` HTML artifact editor (`pkgs/lavish-axi`) and its `lavish` skill, linked into each agent under `agents.{claude-code,codex,opencode,copilot}`. Not a `stewos.*` module, like `programs.yasb`. Each agent defaults on when home-manager's own `programs.<agent>.enable` is set and finds its skill directory through `CLAUDE_CONFIG_DIR`/`CODEX_HOME`/`COPILOT_HOME` in `home.sessionVariables`. The package rewrites upstream's skill from `npx -y lavish-axi` to the installed binary, with `--replace-fail` so a reworded skill breaks the build. It also exempts two lockfile entries from pnpm's `trustPolicy` by exact version; after a version bump, drop each one once the fetch passes without it. No host enables it at present: strata's design mode covers it on framework13, and the module and package are kept unused |
| `stewos.embermug-tray` | Ember Mug tray app; a thin wrapper over the `embermug-tray` flake's own home-manager module (`services.embermug-tray`), which owns the unit, package and QSettings file |
| `stewos.auto-brightness` | Backlight from the ambient light sensor through home-manager's `services.wluma`, Linux only; framework13 enables it. wluma reads the IIO sensor from sysfs directly (iio-sensor-proxy is not involved) and writes through logind, so no group or udev change is needed. It *learns* from any change it did not make itself (keys, strata's slider) and never undoes one; `initialBrightness` seeds its table once, because adaptive wluma predicts nothing for a light level it has never been shown. `screenContent` is off by default: sampling the screen costs battery |
| `stewos.media-viewer` | imv for images and mpv for videos as the XDG defaults, Linux only; `stewos.desktop` turns it on there. Images go to `imv-dir.desktop`, so the arrow keys walk the folder. The MIME lists are explicit: canonical shared-mime-info names, and only formats imv can decode. mpv's desktop files are replaced with ones that list no audio type, because `xdg-open` falls back to any application listing a type and mpv would otherwise become the audio player. It enables `xdg.mimeApps`, so a host's other default applications must be declared in Nix too |
| `stewos.mxctl` | Device daemon for the MX Master 4 (any Logitech HID++ 2.0 mouse with the haptic feature), Linux only. Applies `haptics.level` on every connect and serves haptics on the session bus; never plays one itself. See "mxctl" below |
| `stewos.alacritty`, `stewos.firefox`, `stewos.bat`, `stewos.eza`, `stewos.zoxide`, `stewos.direnv` | Straightforward per-program modules |

## Desktop Configuration

The directory is split by platform:

```
desktop/
├── options.nix   # the whole stewos.desktop surface, in one file
├── vocabulary.nix# the modifier/action/direction lists the options are typed against
├── default.nix   # imports + cross-platform config + binding shape assertions
├── linux/        # hyprland, style, bindings, theme, polkit, xdg
├── darwin/       # strata (which runs aerospace), karabiner
└── windows/      # komorebi, yasb or caelestia (the shell), bindings (whkd), theme, services; masir
```

All three platform directories are imported unconditionally and every file
guards its own `config` on `cfg.enable && pkgs.stdenv.is{Linux,Darwin,Windows}`.
Do not switch this to conditional `imports` -- deciding what to import from
`pkgs.stdenv` risks a recursion the module system cannot see through.

`windows/` carries one guard more: `lib.optionalAttrs (options ? windows)`
around the whole `config`. `programs.komorebi`, `programs.whkd`, `windows.*` and
the rest are winpkgs' options and exist only in a winpkgs home, and a definition
of an undeclared option is an error even under a false `mkIf` -- without the
guard the Linux and macOS homes stop evaluating. Test `options`, never `pkgs`,
for the same recursion reason as above. A winpkgs home does evaluate
home-manager's own modules, so `pkgs.stdenv.hostPlatform.isWindows` is true
there and the Linux/macOS backends switch themselves off without help.

Options at `stewos.desktop`:
- `monitors` - List of monitor configs (description, resolution, position, scale); Linux
- `keyboards` - Per-keyboard overrides keyed by device name (layout, variant, capsLockEscape); Linux
- `bindings` - Keybindings, keyed by a name of your choosing
- `modifier` - Global keybinding modifier prefix, enum `SUPER`/`ALT`/`CTRL`/`SHIFT` (default `SUPER`)
- `terminal` - Terminal package (default Alacritty)
- `shell` - The shell: bar, launcher, notifications. `null`, `"caelestia"`,
  `"yasb"` or `"strata"`, from `vocabulary.nix`. Each backend sets its own default with
  `mkDefault` and asserts on one it cannot run: Linux defaults to `"caelestia"`
  and also runs `"strata"` (see below), Windows defaults to `"yasb"` and also
  runs `"caelestia"`, macOS defaults to
  `"strata"`, or runs none
- `wallpaper` - Path to wallpaper image
- `fonts.ui`, `fonts.monospace` - `{name, package, size}`, shared by every toolkit.
  `monospace` defaults to `nerd-fonts.jetbrains-mono` on Windows: nixpkgs builds
  plain `jetbrains-mono` from source, which winpkgs cannot install
- `startLocked` - Bring the session up locked; Linux
- `capsLockEscape` - Send Escape when Caps Lock is pressed; Linux and macOS.
  Windows asserts: its only remap is the machine-wide `windows.keyboard.remap`,
  which belongs in the host's `configuration.nix`
- `swapCommandAlt` - Swap left Command and left Alt; macOS

`lockCommand` still exists but is `internal` -- the platform backend sets it,
no host should.

**The option surface deliberately names no compositor.** A binding is
`{key, modifiers, useModifier, platforms, action | command}` where `key` and
`action` are neutral names. Each backend (`linux/bindings.nix`,
`windows/bindings.nix`) owns three tables -- modifiers,
keys, actions -- translating those names into its own vocabulary, and asserts
on any it does not implement. Adding an action means adding it to
`vocabulary.nix` plus at least one backend's `actions` table. Keep Hyprland,
Rofi, whkd and komorebi vocabulary out of `options.nix`.

Each backend contributes its default keymap *through* `stewos.desktop.bindings`
with per-field `mkDefault`, which is what lets a host retarget or disable a
StewOS-provided binding by name. Do not go back to merging a private
`defaultBindings` in at render time.

macOS has no backend for them: its keymap is strata's, as on Linux under
strata, and `darwin/strata.nix` asserts that no binding is meant for it.

The Windows keymap (`windows/bindings.nix`) keeps the Linux keys wherever both
mean the same thing -- workspaces on the digits, `h/j/k/l`, `q`, `d`, `enter`,
`shift+r` -- and adds komorebi's stacks, cycling and "send" (move without
following) on keys Linux leaves free. Things to know:

- **Workspaces stop at 5**, not 10: komorebi keeps five per monitor
  (`hosts/gaming-windows/home.nix` declares them), and `workspace = N` means
  the Nth on the *focused* monitor, as hyprsplit does it.
- **A `command` is found through `pkgs.winpkgs.getExe`**, not `mkCommandLine`:
  there is no store, so the package must say where its installer puts it
  (winpkgs' `programDir`). One that does not fails evaluation by name; add a
  `programDir` in winpkgs rather than hand-writing a path here. Commands go
  through `Start-Process` because whkd feeds every binding to one long-lived
  pwsh session, where anything that did not return at once would stall every
  binding after it.
- **The whkd restart binding (`reload-hotkeys`) follows how whkd is run.**
  Under `programs.whkd.service.enable` it is `stewardctl restart whkd` --
  every Windows home gets steward's home module from `mkHome`, and killing
  whkd by hand would race steward into running two. From the Run key it kills
  and restarts whkd itself.
- **StewOS runs the Windows desktop's daemons under steward by default.**
  `windows/services.nix` sets `programs.{komorebi,whkd,masir,yasb}.service.enable`
  (`mkDefault`) and groups the first three under a `tiling.target`, so
  `stewardctl stop tiling.target` puts tiling away; YASB stays on
  `graphical-session.target`, since it is the launcher and clock too.
  `mkWindowsHost` sets
  `services.steward.enable` (`mkDefault`) so the system installs what the home
  expects. The two halves are separate configurations and cannot see each
  other: a host that turns steward off in `configuration.nix` must also turn
  the four `service.enable`s off in `home.nix`, or nothing starts them.
- **The bar and the launcher are YASB by default** (`stewos.desktop.shell =
  "yasb"`; `windows/yasb.nix`, stylesheet
  `windows/yasb.css` set from `windows/theme.nix`), replacing komorebi-bar and
  Flow Launcher, which stay at winpkgs' default of off. Do not leave
  komorebi-bar configured beside it: komorebi reserves a `work_area_offset` for
  every bar in `bar_configurations`, running or not, and the gaps stack. The
  settings are `mkDefault` down to the leaves, so a host overrides one value
  without restating the rest.
- **The `launcher` binding is YASB's hotkey, not whkd's.** Quick Launch can
  only be opened by a hotkey YASB registers itself -- `yasbc` has no command
  for it -- so `windows/bindings.nix` renders a binding whose action YASB
  performs (`yasbActions`) into the widget's `keybindings` (`alt+d`) instead
  of whkdrc. It is still a `stewos.desktop.bindings` entry, retargeted the
  same way and counted by the duplicate check, but whkd's pause does not
  silence it. A host that turns `programs.flow-launcher.enable` back on gets
  `launcher` routed to Flow through whkd again.
- **`stewos.desktop.shell = "caelestia"` runs the Linux hosts' shell on
  Windows** (`windows/caelestia.nix`), in YASB's place; `gaming-windows` sets
  it. The QML is upstream's, unmodified, run under a Windows build of
  Quickshell (`github:calebstewart/quickshell`, branch `windows`) whose
  modules stand in for the ones caelestia imports. Things to know:
  - **Two packages, neither built here.** `pkgs/quickshell-windows` pins a
    release zip from the fork's CI: `quickshell.exe`, Qt, and caelestia's C++
    plugin built against that Qt. `pkgs/caelestia-shell/windows.nix` is the
    `caelestia-shell` input's QML with the files under `windows/` laid over it
    -- `Brightness.qml` and `Nmcli.qml`, which upstream implements by running
    Linux tools, replaced whole rather than patched.
  - **The plugin and the QML must be one caelestia revision**, and an
    assertion compares them. A flake update that moves `caelestia-shell`
    fails evaluation until a new bundle exists: bump
    `ci/windows/versions.env` in the fork, push a `windows-*` tag, then update
    `version`, `hash` and `caelestiaRev` in `pkgs/quickshell-windows`.
  - **Settings are `programs.caelestia.settings`**, the option the Linux
    hosts set, written to `%LOCALAPPDATA%\caelestia\shell.json`. Only
    `settings` is read; upstream's module must stay disabled on Windows,
    where its unit would run a store path. home-manager's own
    `programs.quickshell` asserts Linux, which is why there is no
    `programs.quickshell` module here.
  - **The unit starts Quickshell through `cmd`**, to expand
    `%LOCALAPPDATA%`. Naming the program and leaving it to `PATH` fails on
    the first apply: steward gives a unit a fresh environment but looks the
    program up on its own `PATH` from sign-in.
  - **The config is `xdg.configFile`, not `home.file`.** winpkgs sets
    `XDG_CONFIG_HOME` to `AppData\Roaming`, and Quickshell honours it.
  - **komorebi's 74 px `global_work_area_offset` is YASB's only.** Caelestia
    reserves its own space with Windows, which komorebi already tiles inside.
  - **`launcher` goes through whkd** under caelestia, as an IPC call to the
    running shell, so unlike YASB's it is silenced by the pause combination.
  - **Colours are `config.colorScheme`**, through `lib/caelestia.nix`'s
    `mkScheme`, written to `%LOCALAPPDATA%\caelestia\scheme.json`. On Linux
    caelestia's CLI writes that file; there is no CLI on Windows, and without
    the file the shell uses its built-in pink scheme. Base16 has sixteen
    colours and caelestia about sixty Material roles, so most are mixtures:
    adjust the ratios in `mkScheme`, not the generated file.
  - **The outer gap is closed with a negative `default_workspace_padding`.**
    komorebi has no outer gap to zero; `-5` cancels the container padding at
    the screen edge so windows meet caelestia's frame, as `gaps_out` does on
    Linux. Windows are not rounded to match: the frame is drawn above them
    and its rounded corners cover theirs.
  - **The tray filter is a list of what to hide** (`bar.tray.hiddenIcons`);
    caelestia has no "show only these". An id is the program's name without
    `.exe`, and `explorer` covers every icon Explorer owns. Hosts set it.
- **The pause combination** (`programs.whkd.pause`, game mode) is a whkd
  directive, not a binding; it is counted by the duplicate-combination
  assertion all the same.
- Win+L never reaches a hotkey daemon; `windows.keyboard.lockShortcut = false`
  in the system configuration frees it, if a host wants `SUPER`.
- **The PowerShell prompt is `stewos.oh-my-posh`**, the same definition the
  zsh hosts use, not an upstream theme. `sudo pwsh` shows a red `⚡` in front
  of the path; nothing else distinguishes an elevated session.

### strata on macOS

`stewos.desktop.shell = "strata"` is the default there. strata runs and
configures Aerospace (`programs.aerospace`, all at `mkDefault`), has the keymap,
and Strata.app is the launcher, status line and agent window (`Alt+Shift+A`).
`darwin/strata.nix` hands it the modifier, colours and terminal. Change keys
through `programs.strata.binds`, and Aerospace through
`programs.aerospace.settings`. Karabiner stays here: Caps Lock and the
Command/Alt swap are about the keyboard, not the desktop. A host names the apps
of the comms space (`programs.strata.spaces.comms.apps`), by bundle identifier.

### strata on Linux

`stewos.desktop.shell = "strata"` (framework13 and framework-desktop) runs strata
instead of caelestia, from the `strata` input's home-manager module. strata is
the whole Linux desktop, not just a shell: bar, palette, notifications, lock
screen, idle chain, **keymap** and project daemon. The split is deliberate --
strata owns how the desktop behaves, StewOS owns what is this machine's or this
user's. `linux/strata.nix` only hands strata the modifier, colours, terminal
and wallpaper, and adds the keys that run StewOS packages. The rest of the
Linux backend steps aside rather than being duplicated:

- **The keymap is strata's, not `stewos.desktop.bindings`.** strata's is built
  around projects (named workspaces, no numbered ones) and the scrolling
  layout; see "Keys" in strata's README. `linux/bindings.nix` renders nothing
  under strata, and `strata.nix` asserts that no binding a host set for Linux
  is left unrendered. Change keys through `programs.strata.binds.<name>`
  (`.key`, `.enable = false`); `strata.nix` adds only `new-uuid` (`U`)
  there. `M` is strata's system monitor, so there is no VM menu key. Do not
  route strata's keys back through
  the neutral vocabulary: the actions do not map (columns, projects).
- `linux/hyprland.nix` does not load hyprsplit, which only the numbered
  workspaces of the stewos keymap use.
- `linux/default.nix` guards everything caelestia's (the module, the wallpaper
  activation, the `KillMode` override, the hypridle sleep guard) on the shell.
  The `KillMode` mkIf sits above the unit name, because on the leaf it still
  declares an empty `caelestia.service`.
- `linux/style.nix` leaves strata the gaps, borders, rounding and layout, which
  strata sets at `mkDefault`; a plain definition here would override it.
- The idle chain is strata's (`programs.strata.idle`: 180 lock / 300 dpms /
  600 suspend, through hypridle). framework13 sets `idle.suspendCommand` to
  `suspend-then-hibernate` in its `home.nix`, because hibernation is per-host
  policy; framework-desktop keeps the plain-suspend default on purpose (see
  "The desktop wakes up with a dead GPU") and only lengthens the timeouts to
  600 / 900 / 1200.
- The wallpaper is a `swaybg` unit (`stewos-wallpaper`); strata draws none.
- The lock is strata's (`programs.strata.lock`, with `gnomeKeyring` on for the
  same autologin reason as caelestia's), and `lockCommand` is its
  `lock.command` for the start-locked handover.
- The polkit agent is strata's. `linux/polkit.nix` guards on the shell and
  leaves `services.hyprpolkitagent` off, because two agents in one session
  conflict; every other Linux host keeps hyprpolkitagent.

strata is a `github:` input tracking its `main` branch, so a strata change
reaches StewOS once it is pushed and `stewctl flake update strata` runs. To try
local strata work first (optional, and nothing needs to be committed), build
with `--override-input strata path:/home/caleb/git/strata`.

Tray items (embermug-tray, say) live in the
hold-modifier overlay's "In the background" box, filtered by
`programs.strata.tray.hidden`; there is no bar tray. The update manager is
not one of them: under strata it is an overlay tile (see "update-manager").
Things strata does not
have yet: an OSD, and Caelestia's dashboard and sidebar.

The shell UI is `caelestia-shell`, and it owns the pieces a Hyprland setup would
otherwise wire up individually: the locker, idle handling, notifications, the
bar and the wallpaper daemon. There are deliberately no hyprlock / hyprpaper /
swaync / waybar modules here -- do not add them back without checking whether
caelestia already covers it.

The one exception is hypridle, which runs as a **sleep guard only**
(`desktop/linux/default.nix`): no listeners, `before_sleep_cmd = "loginctl
lock-session"`, `inhibit_sleep = 3`. caelestia locks on logind's
`PrepareForSleep` but takes no delay inhibitor, so logind does not wait for
it and a resume can briefly show the unlocked desktop. hypridle holds the
inhibitor until Hyprland reports the session locked. Do not give it idle
listeners or a `lock_cmd`: idle handling and the locker stay caelestia's.

`stewos.rofi` is still a real module and is enabled per-host; caelestia does not
replace the launcher.

Unlocking the screen also unlocks the GNOME login keyring. The hosts autologin,
so greetd never collects a password and the `pam_gnome_keyring` lines NixOS puts
in `/etc/pam.d/login` have nothing to work with -- the lock screen is the only
place in the session a password is typed. Two pieces make it work, and both are
load-bearing:

- `pkgs/caelestia-shell` appends `auth optional pam_gnome_keyring.so` to the
  locker's PAM stack. Caelestia reads that stack from *inside the package*
  (`modules/lock/Pam.qml` points Quickshell's `PamContext` at
  `shellDir + "/assets/pam.d"`), not `/etc/pam.d`, which is why this is a
  packaging override rather than an upstream patch. Quickshell calls only
  `pam_authenticate` -- no `pam_setcred`, no session phase -- which works
  because `pam_gnome_keyring` unlocks from `pam_sm_authenticate` itself.
- `stewos.desktop-services` starts the keyring's secrets component up front.
  Without that the unlock loses a race; see the failure mode below.

All application theming lives in `modules/home-manager/desktop/linux/theme.nix`
and is driven from `config.colorScheme` (nix-colors), so a scheme change moves
the whole desktop rather than half of it:

- GTK 3 and 4 via `adw-gtk3-dark` plus a generated `@define-color` stylesheet
  set as both `gtk3.extraCss` and `gtk4.extraCss`. libadwaita ignores theme
  packages but honours those named colours, and adw-gtk3 backports them to
  GTK 3 -- which is why one stylesheet covers both.
- `hypr/hyprtoolkit.conf` for hyprtoolkit-native apps.
- `programs.hyprland-qt-support` for the QML style hyprpolkitagent uses.
- `hypr/hyprqt6engine.conf` for every other Qt6 app, with `qt.platformTheme.name
  = "hyprqt6engine"` (`pkgs.stewos.hyprqt6engine`) instead of qt6ct/gtk3. Its
  palette is a **generated** qt5ct-format file -- three rows of 22 `#AARRGGBB`
  values in `QPalette::ColorRole` order -- not a path into a theme package.
  The package is the upstream flake's, rebuilt against the Qt stdenv: upstream
  builds the plugin with `gcc16Stdenv` and it then cannot be loaded by a
  nixpkgs Qt app at all. See "Qt apps lose every themed icon" below.

The one thing not derived is cursors and tinted folder icons, which ship as
per-flavour image sets. Those come from a small `schemeAssets` map in
`theme.nix` keyed on `config.colorScheme.slug`, with a neutral fallback so an
unmapped scheme still evaluates. That map is the right home for them: `pkgs/`
is for derivations and `lib/` takes a pkgs-free nixpkgs lib, so neither can
return a package.

### mxctl

`mxctl` (`pkgs/mxctl/`, Rust) replaces Solaar for the MX Master 4.
`stewos.mxctl` runs `mxctl daemon` as a systemd user unit (`Type = dbus`),
and framework-desktop and framework13 enable it. It speaks HID++ 2.0 over `/dev/hidraw*`
itself; it does not use Solaar, logiops or libudev.

**The daemon is a device manager and nothing else.** It finds the mouse,
pushes the configured settings to it, and exposes the device on the session
bus. It never plays a haptic on its own: no notification watcher, no event
hooks. When a buzz happens is for the caller to decide -- caelestia, Hyprland,
a script -- through the bus API or `mxctl haptic play <waveform>`. Do not add
triggers to the daemon.

```
service    io.github.calebstewart.mxctl
object     /io/github/calebstewart/mxctl
interface  io.github.calebstewart.mxctl.Mouse1
  PlayHaptic(s waveform)       errors: …mxctl.Error.{NotConnected,UnknownWaveform,Unsupported,Device}
  Connected b, Name s, Transport s, HapticLevel y, HapticWaveforms as   (all emit PropertiesChanged)
```

Things to know:

- **Feature indices are looked up, never hard-coded.** The haptic feature is
  ID `0x19B0`; its *index* in the device's table moves between firmwares and
  is resolved through the root feature on every connect. Device index is the
  receiver slot (1-6) or `0xFF` on Bluetooth.
- **Settings are reapplied on every reconnect** -- a receiver's `0x41` link
  notification, or wireless device status (`0x1D4B`) reporting a reconnect.
  They do not survive the mouse sleeping, switching host or power cycling,
  which is the real reason a daemon exists at all.
- **Waveforms are firmware-gated.** Function 0 of the haptic feature returns a
  bitmask, and `PlayHaptic` refuses anything outside it. `HapticWaveforms` is
  the list for the connected unit; `mxctl haptic list --all` is every name
  mxctl knows.
- **Software ID `0x0C`**, chosen to collide with no other HID++ tool (Solaar
  uses `0x0B`). Replies are matched on it, so mxctl and Solaar can share a node.
- **Access to hidraw comes from the NixOS-side `stewos.mxctl.enable`**
  (`modules/nixos/mxctl.nix`), which hands the package's
  `70-mxctl.rules` (`pkgs/mxctl/udev/`) to `services.udev.packages`: `uaccess`
  on hidraw for vendor `046d` on USB and Bluetooth, the HID++ half of Solaar's
  rules. The number matters -- `uaccess` only works before `73-seat-late`, so
  `services.udev.extraRules` (`99-local.rules`) would do nothing. It replaced
  `hardware.logitech.wireless.enable`, whose rules are `solaar.udev` and so
  build all of Solaar; do not go back to it for access alone. The home module
  cannot assert it; the daemon logs a permission error naming the option
  instead.
- **The config is a store path on the command line**, not a file in
  `~/.config`, so changing an option rewrites the unit and a switch restarts
  the daemon.
- **Pairing is not mxctl's job.** For the rare Bolt pairing, run
  `nix run nixpkgs#solaar -- pair`; `70-mxctl.rules` covers the receiver, so
  it needs no rules of its own.
- **`zbus::connection::Builder::name` is not used**, deliberately. Despite its
  documentation, zbus 5 requests the name without `DoNotQueue` there, so a
  second daemon would queue for the name and drive the mouse alongside the
  first. The name is requested by hand and a second instance exits.

### update-manager

The update daemon is **not in this repository**. It lives at
`github:calebstewart/nixos-update-manager` (a flake input) and is consumed
only through its `homeModules.default` and `nixosModules.default`, which both
declare `services.nixos-update-manager.*` on their own side. That repository's
own `CLAUDE.md` carries the design notes -- the check/build/apply stages, the
review dialog, failure reports, the icon grammar, the strata frontend -- so look there before changing daemon behaviour;
nothing about how it works is decided here.

What StewOS adds is `modules/home-manager/update-manager.nix`, which declares
no options. It imports the upstream module and supplies, as `mkDefault`, the
values upstream leaves null or required, and StewOS's own policy:
`flakePath` (`~/git/stewos`),
`terminal` (`config.stewos.desktop.terminal`), `editor` (`nvim`, a PATH name
so it is the nixvim-wrapped one), `claudePackage` (from `llm-agents`, which
tracks releases nixpkgs lags), and the nine `icons.*` colours from
`config.colorScheme.palette` -- cool slots while the daemon works (0D
checking, 0C building, 0E applying), warm when it is the user's turn (0A
decide, 09 fix the checkout, 08 broke). The policy: `autoPush` is on, because
every machine updates the same repository, so a lock bump one applies is pushed
to `origin` and the others adopt it at their next check instead of bumping the
lock again; and `quietInputs` lists the personal inputs (`defenestrate`, `embermug-tray`,
`nixos-update-manager`, `steward`, `strata`, `winpkgs`), whose many daily
moves would otherwise make every scheduled check notify. Keep that list in
step with the personal flakes under "Flake Inputs". Those defaults live here rather than
upstream because upstream may not know about `stewos.desktop`, nix-colors or
`llm-agents`, and they are `mkDefault` so a host overrides any of them at
`services.nixos-update-manager.*` directly. The Framework hosts set
`enable`, and framework-desktop alone a `checkInterval` (without one,
`quietInputs` has nothing to silence).

Under `stewos.desktop.shell = "strata"` the module sets `frontend = "strata"`:
the daemon is one tile in strata's overlay,
`external:art.calebstew.NixOSUpdateManager/updates`, instead of a tray item.
Two things to know:

- **The tile is not named in `programs.strata.overlay.tiles`.** Naming it
  would approve it without asking, but any definition of that list replaces
  strata's whole default, which StewOS would then have to restate, and only 8
  tiles show, so one appended at the end can drop off a laptop's overlay.
  Unnamed, strata asks to approve it once and then shows it in the `external`
  slot. Until it is approved (or whenever strata is not running) the daemon
  falls back to its tray item.
- **Troubleshoot starts a strata-hosted agent** there (`strata agent spawn`),
  so `claudePackage` is only the tray fallback's; the terminal still opens the
  failure report. The agent works on a worktree branch of its own, which has
  to be merged before the next check.

The NixOS side is upstream's `nixosModules.default`, imported bare in
`modules/nixos/default.nix` and enabled for every Framework machine in
`hosts/common/workstation.nix`. It installs `nixos-update-apply@.service`,
which the daemon applies the system half through instead of `run0`, so the
polkit prompt names the system being activated. The daemon looks for the
template at every apply, so neither side needs to know about the other.
`passwordlessGroup` stays null on purpose: starting that unit is root in
effect.

Names to know: the unit is `nixos-update-manager.service`, state lives in
`~/.cache/nixos-update-manager`, and the update branch is upstream's default
`nixos-update`. Checks and builds read committed `main` only, so they run
whatever the checkout's state; an *apply* is refused while the checkout has
uncommitted changes (its *Blocked* state), so after editing this repo an
update waits until the work is committed -- that is the intended behaviour,
not a fault. `packages.<system>` here no longer carries the daemon or its icons;
they come from the input's own outputs, built against our nixpkgs through
`follows`.

The option reference documents nothing for it: upstream's declarations sit
outside `self.outPath`, so the declaration-path filter hides them, and there
is no `stewos.*` option to show. The host pages still list each host's
`services.nixos-update-manager.enable`.

Stylix is imported (`modules/home-manager/default.nix`, and the NixOS and
Darwin equivalents) but **deliberately never configured**. Adopting it would
mean handing it Alacritty, Neovim, Firefox, GTK, Qt and the cursor -- all styled
by hand here -- and giving the repo a second palette source alongside
`config.colorScheme`. Do not wire it up as a drive-by.

## Conventions

- **Privilege escalation**: Uses `doas` instead of `sudo`; with
  `stewos.elevate` that `doas` (and `run0`) goes through polkit rather than
  setuid
- **Git**: SSH URLs forced for GitHub, SSH key signing
- **State versions**: `system.stateVersion` is per-host (in `hosts/*/configuration.nix`);
  Home-Manager's 25.05 is shared in `modules/home-manager/default.nix`
- **Formatting**: `nix fmt` (nixfmt-tree)
- **Platform conditionals**: Use `lib.mkIf pkgs.stdenv.hostPlatform.isLinux`
- **Defaults**: Use `lib.mkDefault` for overridable values
- **Experimental features**: `nix-command` and `flakes` enabled

## Consuming StewOS Elsewhere

`nixosModules.default`, `homeModules.default` and `darwinModules.default` are
paths to the module trees. They reference StewOS's own inputs from inside
`imports`, where only `specialArgs` work, so consumers must pass them back:

```nix
specialArgs = { inputs = stewos.lib.moduleInputs; };
```

Consequently `inputs` inside a StewOS module always means StewOS's inputs, never
the consumer's. `templates/nixos-single/` is a worked example.

## Flake Inputs

### Core Infrastructure
- `nixpkgs` (nixos-unstable) - Main package repository
- `nixpkgs-darwin` (nixpkgs-26.05-darwin) - macOS packages
- `home-manager` (master) - User configuration
- `nix-darwin` (nix-darwin-26.05) - macOS system management

### Desktop/Theming
- `stylix` (release-26.05) - Unified theming engine
- `nix-colors` - Color scheme management
- `hyprsplit` - Hyprland workspace splitting plugin

### System Tools
- `lanzaboote` - Secure Boot support
- `nh` - Simplified Nix rebuilding
- `nixos-hardware` - Hardware configurations
- `mac-app-util` - macOS app trampolines for Home-Manager

### Personal Flakes (github:calebstewart)
- `embermug-tray` - Ember Mug system tray app
- `nixos-update-manager` - Update daemon; consumed through its
  `homeModules.default` and `nixosModules.default`
  (`services.nixos-update-manager` on each side), never as a package
  here. Its own `CLAUDE.md` holds the design notes
- `winpkgs` - Windows configurations (`mkWindowsHost`, and `mkHome` for a
  `*-windows` system); also the source of `pkgs.winpkgs.getExe`, which the
  desktop's Windows backend uses to find a `command`'s program
- `steward` - Per-user service manager for Windows (`winpkgs` follows this
  flake's). `mkWindowsHost` imports its system module and turns it on by
  default; `mkHome` imports its home module, which writes `systemd.user.*` as
  its units
- `strata` - The Hyprland desktop framework13 is trying in caelestia's place
  (`stewos.desktop.shell = "strata"`). `github:calebstewart/strata`, on
  `main`; follows this flake's `nixpkgs` and `home-manager`. Its
  `nixosModules.default` is imported by framework-desktop and framework13
  (their `configuration.nix`), for the boot splash (`programs.strata.plymouth`; see "A text console flashes between
  Plymouth and the desktop")
- `defenestrate` - A toy desktop you walk around in, on the login screen of
  framework-desktop and framework13 beside strata. Its `nixosModules.default`
  is imported by those two hosts' `configuration.nix`
  (`programs.defenestrate.enable`) and is all there is: no home module and no
  `stewos.*` wrapper. It adds a session entry, a PAM service for its lock and a
  portal route of its own; greetd's `initial_session` is untouched, so both
  still boot into strata. It never starts `graphical-session.target`, which is
  what keeps strata's units out of its session, so do not hang a strata or
  StewOS desktop unit on `default.target`. Going back to strata from the login
  screen is the `Hyprland` entry. A failed start says why in
  `~/.local/state/defenestrate/session.log`

### External Custom Flakes
- `caelestia-shell` (github:caelestia-dots/shell) - Shell UI framework. Consumed
  as `pkgs.stewos.caelestia-shell`, which appends `pam_gnome_keyring` to the
  locker's PAM stack (`pkgs/caelestia-shell/`). Note it overrides the flake's
  `with-cli` output, not `default` -- that is what the upstream home-manager
  module defaults to, and `cli.enable` is set here
- `caelestia-cli` (github:caelestia-dots/cli) - CLI for the above. The shell
  input `follows` this one, so both halves come from the same revision; without
  that, the shell pulls in a second CLI and a second copy of the shell. It was
  briefly a fork (`Gitkubikon/cli`) -- see the note below before restoring one
- `llm-agents` (github:numtide/llm-agents.nix) - Source of `claude-code`; see
  the failure mode below
- `vfio-hooks` (github:PassthroughPOST/VFIO-Tools) - GPU passthrough tools
- `gh-actions-language-server` (github:lttb/gh-actions-language-server) - GitHub Actions LSP
- `hyprqt6engine` (github:hyprwm/hyprqt6engine) - Qt6 platform theme; unreleased
  upstream and carries the same `follows` fragility as `llm-agents` (same
  remedy: drop the follows if it stops building after a flake update). Consumed
  as `pkgs.stewos.hyprqt6engine`, which rebuilds it against the Qt stdenv
  (`pkgs/hyprqt6engine/`)
- `hyprpolkitagent` (github:hyprwm/hyprpolkitagent) - Polkit agent from
  upstream because nixpkgs' 0.1.3 predates the hyprtoolkit rewrite (upstream
  did not bump the version); same follows caveat as `hyprqt6engine`. Consumed
  as `pkgs.stewos.hyprpolkitagent`, which carries a local rendering patch
  (`pkgs/hyprpolkitagent/`)

### Community
- `nur` - Nix User Repository
- `nix-std` - Standard library extensions

## Known Failure Modes

### claude-code fails to build after a flake update

`claude-code` comes from the `llm-agents` input rather than nixpkgs, because
nixpkgs lags upstream releases. That input carries
`inputs.nixpkgs.follows = "nixpkgs"` so it does not pull a second nixpkgs tree
into the lock, and it built cleanly that way when it was added
(claude-code 2.1.228, verified by building it and running the binary).

The follows is the fragile part. `llm-agents` pins its own nixpkgs and builds
through `bun2nix` against it, so it is only ever tested against that pin. A
`nix flake update` can move either side and leave claude-code building against
a nixpkgs its packaging never saw.

**Symptom:** `claude-code` fails to build — most likely inside `bun2nix` or the
bun/node derivation underneath it — while nothing in this repository changed
and every other package still builds.

**Fix:** drop the follows in `flake.nix` and let the flake use its own pin:

```nix
llm-agents.url = "github:numtide/llm-agents.nix";
```

That adds a second nixpkgs to `flake.lock`, which is the correct trade — the
follows is a lock-size optimization, not a requirement. Do not try to fix it by
patching the package or pinning `llm-agents` to an older revision; the whole
point of the input is that it tracks upstream.

### Qt apps lose every themed icon

**Symptom:** Qt apps render the broken-image placeholder wherever they draw an
icon by freedesktop name — the caelestia tray, notification icons, menu icons.
Icons supplied as pixmaps or absolute paths (an SNI app shipping its own) still
work, which makes it look like the icon theme is at fault. It is not: the theme
is installed and the names resolve on disk.

**Cause:** the `hyprqt6engine` platform theme plugin failed to load, so Qt has
no `QPlatformTheme::SystemIconThemeName` hint, `QIcon::themeName()` is empty and
*every* `QIcon::fromTheme` call in the process returns null. Nothing reports
this; Qt logs the load failure only under `QT_DEBUG_PLUGINS=1`.

The usual reason is a libstdc++ ABI split. A `platformthemes` plugin is
`dlopen`'d into a host that already has a `libstdc++.so.6` mapped, and the
loader matches on SONAME rather than the plugin's RPATH — so the plugin gets the
*host's* copy. nixpkgs builds its whole Qt stack with the default stdenv while
the Hypr packages are pinned to `gcc16Stdenv`, and upstream's overlay pins the
plugin the same way, so it asks gcc 15's libstdc++ for `GLIBCXX_3.4.36` and
never loads.

**Diagnose:**

```bash
QT_DEBUG_PLUGINS=1 <any qt6 app> 2>&1 | rg -i "hyprqt6engine|cannot load"
```

**Fix:** `pkgs/hyprqt6engine` already rebuilds the plugin — plus `hyprlang` and
`hyprutils`, which leak the same symbol version — against
`qt6Packages.qtbase.stdenv`. If a flake update reintroduces the failure, check
that override still applies rather than reaching for a different platform theme.
Deriving the stdenv from qtbase rather than naming a gcc version is deliberate:
it stays correct as nixpkgs moves its Qt stack forward. `pkgs/hyprqt6engine/
upstream-issue.md` is the report to file if this is still unfixed upstream.

### Do not put caelestia back on a CLI fork

`caelestia-cli` pointed at `Gitkubikon/cli` from 2025-12-07 to 2026-08-14. It
arrived as the companion half of a `Gitkubikon/shell/screenshot-card` shell
fork; the shell went back upstream in March 2026 but the CLI was left behind,
and by the end it was **1 commit ahead of upstream and 289 behind** -- a 2025-09
CLI paired with a 2026-08 shell, with the `follows` making the shell build
against it.

The one commit it carried added `_convert_to_physical_pixels` to `record.py`,
multiplying a region by the monitor scale before handing it to
`gpu-screen-recorder`. **Do not reintroduce that.** gpu-screen-recorder already
does it -- `region_get_data` in `src/main.cpp` subtracts the monitor origin and
multiplies by `monitor_scale_inverted` (physical / logical) itself, and its
`-region` docs give `$(slurp -f "%wx%h+%x+%y")` as the intended invocation,
which is exactly what upstream `record.py` passes. On the desktop's 1.5-scaled
monitors the patch scales twice, for 2.25x and a doubly-offset origin.

If region recording looks wrong, check gpu-screen-recorder's own version and
behaviour before reaching for a CLI patch.

### The desktop wakes up with a dead GPU

**Symptom:** framework-desktop is left overnight and never comes back. Monitors
report no input and re-sleep; mouse and keyboard do nothing; the power LED looks
exactly as it does when the machine is running. A short power-button press turns
the LED off, but the machine will not boot again -- only pulling PSU power for a
few seconds recovers it, followed by a very long POST.

**It is not a hang.** The CPU, disks and network are fine and journald keeps
logging the whole time. The GPU is dead, so there is no display and the
compositor is wedged, which is indistinguishable from a lockup at the desk. The
long POST afterwards is 128 GiB of LPDDR5 retraining from a cold start.

**Cause:** a chain that starts with hibernation, in one boot's journal:

1. caelestia's idle timer runs `systemctl suspend-then-hibernate`; the machine
   enters s2idle.
2. `HibernateDelaySec` (2h) elapses and it wakes to hibernate.
3. `PM: Image saving failed: -28` -- ENOSPC. The snapshot was 46.8 GiB
   (`Allocated 49113792 kbytes`) against a **14.9 GiB swap partition**.
4. ~3.5 seconds later (compare *monotonic* timestamps; realtime is skewed
   across the sleep) it falls back to plain s2idle, and amdgpu suspends out of
   the aborted S4 in a broken state: `SMU uninitialized but power ungate
   requested for 14!`, `DPM enable vpe failed, ret = -95`, `DMCUB error`,
   `pci_pm_resume returns -110`.
5. `ring sdma0 timeout` -> `GPU reset begin` -> eight `MES failed to respond to
   msg=REMOVE_QUEUE` -> `GPU reset end with ret = -5`. The reset fails, twice.
6. Every subsequent `amdgpu_cs_ioctl` oopses with `Trying to move memory with
   ring turned off`. Pressing power *is* seen (`systemd-logind: Power key
   pressed short`) but the shutdown then wedges tearing down drm.

The swap shortfall is the trigger and it is a coin flip, not a constant: the
snapshot is sized by the working set, and prior nights' images of 12.6, 18.5 and
31.3 GiB all compressed small enough to fit. `ttm.pages_limit=29360128` makes
this worse -- the iGPU has 512M of real VRAM and 112 GiB of GTT, so GPU buffers
are system RAM and land in the snapshot. `/sys/power/image_size` defaults to
~50 GiB here and does not consult swap size, so the kernel happily builds an
image it cannot write.

**Fix:** already in place -- framework-desktop does not hibernate.
`hosts/framework-desktop/configuration.nix` sets `AllowHibernation`,
`AllowSuspendThenHibernate` and `AllowHybridSleep` to false and turns on
`security.protectKernelImage`, which adds `nohibernate` to the kernel command
line; `hosts/framework-desktop/home.nix` leaves strata's `idle.suspendCommand`
at its plain `systemctl suspend` default (and, when the host ran caelestia,
retargeted its third idle timeout the same way). Both halves are needed:
without the second, the shell would ask for a sleep verb systemd now refuses,
and the machine would never suspend at all.

Hibernation is therefore **per-host, not shared policy**. framework16 and
framework13 opt in from their own `configuration.nix`;
`hosts/common/workstation.nix` grants only `AllowSuspend`.

Two things to know before touching this:

- **`security.protectKernelImage` defaults to `false` in nixpkgs**, not `true`
  as the name suggests. The shared profile used to set it to `false`
  explicitly, which read as "we turned hibernation on" but was a no-op.
- **systemd's key is `AllowHibernation`, not `AllowHibernate`.** The shared
  profile carried the misspelling for a long time and logind silently ignored
  it (`Unknown key 'AllowHibernate' in section [Sleep], ignoring`) -- the option
  read as deliberate policy while doing nothing. `systemd.sleep.settings` is
  freeform, so nothing in Nix will catch this; the journal is the only check.
- **Making hibernation work here would take ~130 GiB of swap**, not a smaller
  `image_size`. Capping `image_size` only asks the kernel to reclaim harder,
  and there is nowhere to page anonymous memory out *to*. It would also still
  be riding an amdgpu S4 path that demonstrably cannot survive being aborted.

### The lock screen says the keyring password is invalid

**Symptom:** unlocking the screen leaves the login keyring locked, and the
journal has `gkr-pam: the password for the login keyring was invalid`. The
password is not wrong -- `pam_unix` accepted the very same string a moment
earlier, which is why the session unlocked at all. Anything wanting a secret
then prompts separately, and that prompt takes the same password happily.

**Cause:** a race, not a credential problem. PAM's `auto_start` brings up
`gnome-keyring-daemon --login`, which owns no well-known bus name and does not
run the *secrets* component. That component only appears when something first
asks for `org.freedesktop.secrets` and D-Bus activates gnome-keyring a second
time; the new process finds the first (`discover_other_daemon`), hands the work
over, and -- because the activation file passes `--foreground` -- sits parked
for the rest of the session. With autologin and `startLocked`, the lock screen
comes up before anything has asked for a secret, so the unlock reaches a daemon
that cannot service it. A boot where this went wrong:

```
19:35:44  gnome-keyring-daemon --login  (PAM auto_start, at greetd)
19:35:52  gkr-pam: the password for the login keyring was invalid
19:36:00  secrets component activated over D-Bus
19:36:06  gcr prompt unlocks it with the same password
```

**Fix:** already in place -- `stewos.desktop-services` defines a
`gnome-keyring-secrets` user unit that runs
`gnome-keyring-daemon --start --components=secrets` before
`graphical-session.target`. Dropping `--foreground` matters: the command exits 0
once the handoff is done, so `Type = "oneshot"` gives a real readiness barrier,
whereas home-manager's own `services.gnome-keyring` module uses the foreground
form under `Type = simple` and is considered started the instant it forks --
which would not close this race. Owning the bus name early also stops the D-Bus
activation firing at all, so the parked stub never appears.

**Verify:** after a reboot, all three should hold.

```bash
systemctl --user status gnome-keyring-secrets   # active (exited)
journalctl -b | rg gkr-pam                      # unlocked login keyring
pgrep -af gnome-keyring                         # only --daemonize --login
```

Do not chase this as a wrong password. If the keyring genuinely has a different
password the message is identical, so check the ordering above first.

### A text console flashes between Plymouth and the desktop

**Symptom:** the boot goes Plymouth -> a text console (a cursor, then the
start of Hyprland's stdout) -> the desktop.

**It is not the initrd.** amdgpu is already in it (`hardware.amdgpu.initrd`,
from nixos-hardware), Plymouth moves from simpledrm to amdgpu there without
fbcon, and the scripted initrd no longer exists, so there is no
`boot.initrd.systemd.enable` to turn on. Neither is a lever.

**Cause:** greetd. Before the session it sets tty1 to `KD_TEXT`, writes a
clear-screen to it and hands it to the session as stdout/stderr
(`session/worker.rs`). The kernel has
`FRAMEBUFFER_CONSOLE_DEFERRED_TAKEOVER=y`, so that first write is what makes
fbcon take tty1 and modeset onto it. Nothing was holding DRM master to stop
it: stock `plymouth-quit` only waits for `systemd-user-sessions`, so Plymouth
was gone before greetd started, and greetd's `Type=idle` then held the
console up for up to 5 s more. Redirecting the session's output alone does
not fix it -- greetd's own clear still triggers the takeover.

**Fix:** strata's NixOS module (`inputs.strata.nixosModules.default`), which
framework-desktop and framework13 import from their `configuration.nix` and
turn on with
`programs.strata.plymouth = { enable = true; hideConsole = true; colors = …; }`.
The handoff is strata's now, not ours; read `nix/nixos-module.nix` there
before changing it. It is two halves that both matter:

- `hideConsole` adds `fbcon=vc:2-63` (1-based: tty2..tty63), so fbcon never
  binds tty1 and nothing written there is drawn.
- With greetd, the GDM handoff: `greeterManagesPlymouth`, greetd
  `Type=simple` with `ExecStartPre=-plymouth deactivate` (drop master, keep
  the fd and the last frame), and `strata-plymouth-handoff.service`, which
  waits (≤ 10 s) for a non-Plymouth DRM master and then runs
  `plymouth quit --retain-splash`. Quitting before then closes Plymouth's fd,
  and the fbdev restore on the last close blanks the screen.

`plymouth.enable` also sets the theme to strata's own splash, so
`stewos.base`'s `spin` is a `mkDefault`. `colors` names the same nix-colors
scheme as `home.nix`'s `colorScheme`: home-manager is standalone, so the
system cannot read the home's palette, and the two must be changed together.
The module's other defaults (polkit, portals, fwupd, udisks,
`NIXOS_OZONE_WL`, dconf) were all on already for both hosts.

What is left is Hyprland's own first modeset, seen as one black frame before
the lock screen. That is expected; it would take patching Hyprland/aquamarine
to avoid, which is not worth it.

**The cost:** tty1 has no text console. Ctrl+Alt+F2 still works whenever
logind is up (a failed or crashed session). An *emergency or rescue* shell
runs on `/dev/console`, which is tty1, and logind is not running to start a
getty on tty2, so that shell is invisible -- boot the previous generation
(tap a key at power-on for the systemd-boot menu), which lacks the parameter.
`console=tty2` would move it, but is untried: Plymouth also picks its
terminal from `console=`.

**Do not move greetd off tty1** to get the console back there. It was tried
(greetd on tty7, `fbcon=vc:1-6`) and the machine never reached a session.
Plymouth puts tty1 in `VT_PROCESS` mode and its keyboard in `K_OFF`, and a
*deactivated* Plymouth does not acknowledge a VT release, so greetd blocked
for good in `VT_SETACTIVATE(7)`: the splash froze, went black when the
handoff timed out, and Ctrl+Alt+Fx did nothing because the kernel
sees no keys in `K_OFF`. On tty1 greetd never switches, which is why the
handoff works there. Getting the VT switch to work means Plymouth must have
fully exited first, which is the fbdev-restore blank (and a likely cursor on
tty1) the handoff exists to avoid.

framework16 does not have it: it runs caelestia, not strata. Moving this into
`hosts/common/workstation.nix` would mean importing strata's NixOS module
there too.

### Darwin home configuration pairs home-manager master with stable nixpkgs

`home-manager` tracks master while `nixpkgs-darwin` tracks the
`nixpkgs-*-darwin` release branch, so the darwin home configurations
(currently `huntress-mbp`) build with mismatched versions — e.g. home-manager
26.11 against nixpkgs 26.05. The Linux hosts are unaffected because they build
from `nixos-unstable`, which is what home-manager master targets.

This skew is deliberate (a stable home-manager would lag the modules the Linux
hosts use), and home-manager's release-check warning is suppressed on the
affected host with `home.enableNixpkgsReleaseCheck = false` in
`hosts/huntress-mbp/home.nix`.

**Symptom:** after a flake update, the darwin home configuration fails to
evaluate or behaves oddly — typically a renamed/removed nixpkgs option or a
home-manager module using a package attribute that stable nixpkgs does not
have yet — while the Linux hosts and the darwin *system* configuration are
fine. Because the warning is suppressed, nothing will point at the version
skew; check for it before debugging the module itself.

**Fix:** usually wait for (or pin to) a home-manager revision compatible with
the darwin release branch, or bump `nixpkgs-darwin` to the next release. As a
last resort, split the input and pin a separate `home-manager` release branch
for darwin.
