# The whole path, in a VM: client, socket, helper, polkit, the transient unit.
#
# alice is in wheel and has a polkit rule saying yes, which also logs the
# details the helper passed, so the prompt's content is checked without a
# graphical agent. carol is in wheel with no such rule, so she gets the real
# prompt: pkttyagent in a pty, driven by expect. bob is not in wheel.
#
# Run with `nix build .#checks.x86_64-linux.elevate -L`.
{ pkgs, module }:
let
  # carol's first doas asks for her password through pkttyagent, on the pty
  # expect gives her; the second runs on the kept authorisation, with -n.
  # The output is checked by the test script.
  carolPrompt = pkgs.writeText "carol.exp" ''
    set timeout 30
    # setpriv rather than su: shadow's `su -c` leaves the command without a
    # controlling terminal, and pkttyagent (like any password prompt) needs
    # /dev/tty. setpriv only changes credentials, so expect's pty stays it.
    spawn setpriv --reuid=carol --regid=users --init-groups sh -c "cd /tmp; doas id -u; doas -n id -un"
    expect "Run a command as root" {} timeout { exit 4 }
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
            polkit.spawn(["/run/current-system/sw/bin/logger", "-t", "elevate-test", "cmd=[" + action.lookup("command_line") + "] dir=[" +
              action.lookup("directory") + "] from=[" + action.lookup("from") + "] env=[" +
              action.lookup("environment") + "]"]);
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

    machine.wait_for_unit("multi-user.target")
    machine.wait_for_unit("stewos-elevate.socket")

    with subtest("doas is ours, and nothing called doas is setuid"):
        machine.succeed("readlink -f $(command -v doas) | grep -q stewos-elevate")
        machine.succeed("readlink -f $(command -v run0) | grep -q stewos-elevate")
        machine.fail("test -e /run/wrappers/bin/doas")

    with subtest("a command runs as root"):
        assert alice("doas id -u").strip() == "0"
        assert alice("doas -u bob id -un").strip() == "bob"
        assert alice("cd /tmp && doas pwd").strip() == "/tmp"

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
        env = alice("FOO=1 TERM=xterm-test doas env")
        assert "TERM=xterm-test" in env, env
        assert "DOAS_USER=alice" in env, env
        assert "FOO=1" not in env, env
        env = alice("run0 --setenv=FOO=bar --pipe env")
        assert "FOO=bar" in env, env

    with subtest("polkit saw the command as it ran"):
        alice("cd /tmp && doas printf %s \"$(printf 'a\\nb')\" >/dev/null")
        journal = machine.succeed("journalctl -b -t elevate-test --no-pager -o cat")
        assert "cmd=[/run/current-system/sw/bin/id -u]" in journal, journal
        assert "cmd=[/run/current-system/sw/bin/printf %s $'a\\nb']" in journal, journal
        assert "dir=[/tmp]" in journal, journal
        assert "env=[FOO=bar]" in journal, journal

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
        assert lines[-2:] == ["0", "root"], repr(out)
        assert out.count("Password:") == 1, repr(out)
  '';
}
