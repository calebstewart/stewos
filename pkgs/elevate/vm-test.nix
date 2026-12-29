# The whole path, in a VM: client, socket, helper, polkit, the transient unit.
#
# alice is in wheel and has a polkit rule saying yes, which also logs the
# details the helper passed, so the prompt's content is checked without a
# graphical agent. carol is in wheel with no such rule, so she gets the real
# prompt: pkttyagent in a pty, driven by expect. bob is not in wheel. The
# `fallback` node checks keepSetuidFallback's renamed wrapper.
#
# Run with `nix build .#checks.x86_64-linux.elevate -L`.
{ pkgs, module }:
let
  # carol's first doas asks for her password through pkttyagent, on the pty
  # expect gives her, and the prompt must name the command. The second runs
  # on the kept authorisation, with -n: same parent, same terminal. The third
  # has a different parent, so the authorisation is not its. The output is
  # checked by the test script.
  carolPrompt = pkgs.writeText "carol.exp" ''
    set timeout 30
    # setpriv rather than su: shadow's `su -c` leaves the command without a
    # controlling terminal, and pkttyagent (like any password prompt) needs
    # /dev/tty. setpriv only changes credentials, so expect's pty stays it.
    # The sleep: polkit only counts a sibling as the same subject when both
    # started after their terminal was created, measured against a boot time
    # in whole seconds, so a process less than a second younger than its pty
    # looks older than it.
    spawn setpriv --reuid=carol --regid=users --init-groups sh -c "sleep 2; cd /tmp; doas id -u; doas -n id -un; sh -c 'doas -n true 2>/dev/null' || echo other-parent-refused"
    expect "Run as root: /run/current-system/sw/bin/id -u in /tmp" {} timeout { exit 4 }
    expect "Choose identity" { send "2\r" } timeout { exit 5 }
    # pkttyagent turns echo off with TCSAFLUSH after printing the prompt,
    # which would discard an answer typed too soon.
    expect "Password:" { sleep 1; send "hunter2\r" } timeout { exit 1 }
    expect eof
  '';
  # alice needs no password: just doas on a pty, and its output as it is.
  alicePty = pkgs.writeText "alice.exp" ''
    set timeout 20
    spawn setpriv --reuid=alice --regid=users --init-groups sh -c "doas id -un; doas sh -c 'echo hi; sleep 0.3; echo there'"
    expect eof
  '';
in
pkgs.testers.runNixOSTest {
  name = "stewos-elevate";

  nodes.fallback =
    { pkgs, ... }:
    {
      imports = [ module ];
      stewos.elevate = {
        enable = true;
        package = pkgs.stewos.elevate;
        keepSetuidFallback = true;
      };
      security.doas.extraRules = [ { groups = [ "wheel" ]; } ];
    };

  nodes.machine =
    { pkgs, ... }:
    {
      imports = [ module ];

      stewos.elevate = {
        enable = true;
        package = pkgs.stewos.elevate;
      };

      users.users = {
        alice = {
          isNormalUser = true;
          extraGroups = [ "wheel" ];
        };
        carol = {
          isNormalUser = true;
          extraGroups = [ "wheel" ];
          password = "hunter2";
        };
        bob.isNormalUser = true;
      };

      security.polkit.enable = true;
      security.polkit.extraConfig = ''
        polkit.addRule(function(action, subject) {
          if (action.id == "art.calebstew.stewos.elevate" && subject.user == "alice") {
            // polkit.log is filtered at polkitd's default log level.
            polkit.spawn(["/run/current-system/sw/bin/logger", "-t", "elevate-test", "cmd=[" + action.lookup("command_line") + "] args=[" +
              action.lookup("arguments") + "] dir=[" + action.lookup("directory") + "] from=[" +
              action.lookup("from") + "] env=[" + action.lookup("environment") + "] msg=[" +
              action.lookup("polkit.message") + "]"]);
            return polkit.Result.YES;
          }
        });
      '';

      environment.systemPackages = [ pkgs.expect ];
    };

  testScript = ''
    import re
    import shlex

    def as_user(user, cmd):
        return f"su - {user} -c {shlex.quote(cmd)}"

    def alice(cmd):
        return machine.succeed(as_user("alice", cmd))

    start_all()
    machine.wait_for_unit("multi-user.target")
    machine.wait_for_unit("stewos-elevate.socket")

    with subtest("doas is ours, and nothing called doas is setuid"):
        machine.succeed("readlink -f $(command -v doas) | grep -q stewos-elevate")
        machine.succeed("readlink -f $(command -v run0) | grep -q stewos-elevate")
        machine.fail("test -e /run/wrappers/bin/doas")

    with subtest("keepSetuidFallback keeps OpenDoas as doas-setuid"):
        fallback.wait_for_unit("multi-user.target")
        fallback.succeed("test -u /run/wrappers/bin/doas-setuid")
        fallback.fail("test -e /run/wrappers/bin/doas")
        fallback.succeed("readlink -f $(command -v doas) | grep -q stewos-elevate")

    with subtest("a command runs as root"):
        assert alice("doas id -u").strip() == "0"
        assert alice("cd /tmp && doas -u bob id -un").strip() == "bob"
        assert alice("cd /tmp && doas pwd").strip() == "/tmp"

    with subtest("relative commands resolve in the real /tmp"):
        alice("cd /tmp && printf '#!/bin/sh\necho ran\n' > t.sh && chmod +x t.sh")
        assert alice("cd /tmp && doas ./t.sh").strip() == "ran"

    with subtest("a directory the target cannot enter is refused, not replaced"):
        out = machine.fail(as_user("alice", "doas -u bob true 2>&1"))
        assert "bob cannot enter /home/alice" in out, out

    with subtest("exit status and signals come back"):
        machine.succeed(as_user("alice", "doas sh -c 'exit 7'; test $? = 7"))
        machine.succeed(as_user("alice", "doas sh -c 'kill -TERM $$'; test $? = 143"))
        machine.succeed(as_user("alice", "doas no-such-command; test $? = 127"))

    with subtest("arguments reach the command exactly as shown"):
        assert alice("doas printf %s '$HOME $$ %h'") == "$HOME $$ %h"

    with subtest("pipes are handed over"):
        alice("echo hello | doas tee /root/x >/dev/null")
        machine.succeed("test \"$(cat /root/x)\" = hello")
        assert alice("doas cat /root/x | wc -c").strip() == "6"
        assert alice("echo 'id -u' | doas -s").strip() == "0"

    with subtest("the environment is fresh plus the allowlist"):
        env = alice("FOO=1 TERM=xterm-test TERMINFO=/tmp/ti LANG=/tmp/loc NIX_PATH=x=/tmp doas env")
        assert "TERM=xterm-test" in env, env
        assert "DOAS_USER=alice" in env, env
        # PAM's session environment (/etc/pam/environment) then sets PATH and
        # TERMINFO_DIRS from the system's own profile, over the helper's.
        assert "/tmp/" not in env, env
        # LANG and NIX_PATH come from the system too; only the caller's
        # values must not.
        for hidden in ["FOO=1", "TERMINFO=/tmp/ti", "LANG=/tmp/loc", "NIX_PATH=x=/tmp"]:
            assert hidden not in env.splitlines(), env
        env = alice("run0 --setenv=FOO=bar --pipe env")
        assert "FOO=bar" in env, env

    with subtest("polkit saw the command as it ran"):
        alice("cd /tmp && doas printf %s \"$(printf 'a\\nb')\" >/dev/null")
        journal = machine.succeed("journalctl -b -t elevate-test --no-pager -o cat")
        assert "cmd=[/run/current-system/sw/bin/id -u]" in journal, journal
        assert "cmd=[/run/current-system/sw/bin/printf %s $'a\\nb']" in journal, journal
        assert "dir=[/tmp]" in journal, journal
        assert "env=[FOO=bar]" in journal, journal
        assert "args=[2]" in journal, journal
        assert "msg=[Run as root: $(command_line) in $(directory)]" in journal, journal
        assert re.search(r"from=\[\S+ \(pid \d+, no tty", journal), journal

    with subtest("killing the client stops the command"):
        machine.succeed(as_user("alice", "doas sleep 1000 >/dev/null 2>&1 &"))
        machine.wait_until_succeeds("pgrep -x sleep")
        machine.succeed("pkill -KILL -x doas")
        machine.wait_until_fails("pgrep -x sleep")
        machine.wait_until_fails("systemctl list-units --no-legend 'doas-*' | grep -q .")

    with subtest("only wheel reaches the helper"):
        out = machine.fail(as_user("bob", "doas true 2>&1"))
        assert "only members of wheel" in out, out

    with subtest("without a rule, wheel has to authenticate"):
        out = machine.fail(as_user("carol", "doas -n true 2>&1"))
        assert "Authentication required" in out, out

    with subtest("a pty passes output through unchanged"):
        out = machine.succeed("expect ${alicePty}")
        assert "root\r\nhi\r\nthere\r\n" in out, repr(out)

    with subtest("pkttyagent asks, on a pty, and the answer is kept"):
        out = machine.succeed("expect ${carolPrompt}")
        # pkttyagent colours its banner.
        lines = [re.sub(r"\x1b\[[0-9;]*m", "", l).strip() for l in out.splitlines()]
        # id -u after the password; id -un with -n, so no second prompt.
        assert out.count("Password:") == 1, repr(out)
        assert lines[-1] == "other-parent-refused", repr(out)
        assert lines[-3:-1] == ["0", "root"], repr(out)
  '';
}
