"""Check scripts/uat_mac.sh, the Mac acceptance test. CI has no VM to run it
against, so this checks how it judges the output of each step."""

from pathlib import Path
import shlex
import subprocess
import time

import pytest

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / 'scripts/uat_mac.sh'

DATE = 'Thu Dec 31 06:41:36 UTC 2026'
CACHED = 'Using cache: Step 2/4 : RUN sleep 10; date > /built\n'

# The output of each step when Bocker works, shortened from a run of 0.33.1.
GOOD = {
    '03': 'added 3 packages in 2s\nnpm exit 0\n',
    '04': 'bocker 0.33.1\nUsage: bocker COMMAND\n  run\n  ps\n  compose\n',
    '05': 'Starting the Bocker VM...\nhello\n\nreal\t0m9.120s\n',
    '06': 'State: running\n',
    '07': 'from the Mac\nfrom Linux\n',
    '09': 'count\nanswer 5\n',
    '10': 'answer 5\nbefore 21\n' + 'ps works\n' * 5
    + '-- after the burst\nanswer 5\nafter 21\nfailed relays 0\n',
    '11': 'ok\n' * 10 + '4711 bocker internal-port-forwarder /tmp/bocker-uat-0.33.1/machine\n',
    '12': 'hello\ndocker exit 0\n',
    '13': 'ok\ntick\ntick\ntick\n',
    '14': 'web-1  | ready\njob-1  | v1\njob-1  | mode=override\nexit 5\n',
    '15': 'A v1\nB v2\nC one-off\nD v2\n-- ps\nNAME   IMAGE   COMMAND   SERVICE   CREATED   STATUS   PORTS\n'
    'stack-job-1   busybox:1.37   "sh"   job   30 seconds ago   Exited (5) 25 seconds ago\n'
    'stack-web-1   nginx:1.29-alpine   "nginx"   web   18 seconds ago   Exited (0) 1 second ago\n-- end\n'
    'Gracefully stopping... (press Ctrl+C again to force)\nweb-1 exited with code 0\n'
    'ended after Ctrl+C\n-- left over\nabc busybox:1.37 web\n',
    '16': '<title>Welcome to nginx!</title>\n1000\np80\ngone\n',
    '17': f'-- build 1\n{DATE}\none\nbuild exit 0 (10 s)\n'
    f'-- build 2\n{CACHED * 3}build exit 0 (0 s)\n'
    f'-- build 3\n{CACHED}{DATE}\ntwo\nbuild exit 0 (0 s)\n-- end\n',
    '18': 'OS/Arch: darwin/arm64\nOS/Arch: linux/arm64\nImages 3 2 20MB\nstatus running\n',
    '19': 'Bocker VM stopped\n-- processes\n-- end\nabc busybox:1.37 web\ndef busybox:1.37 count\n',
    '20': 'interrupted while starting\nStarting the Bocker VM...\n-- second\nbusybox 1.37\nexit 0\n',
    '24': 'build exit 0\n' * 5 + '-- run\nworkspace\nok\nHello, Ferris, from Rust in Bocker!\n'
    'Hello from Python in Bocker!\nHello from Node.js in Bocker!\n<h1>Hello from nginx in Bocker!</h1>\n'
    'abc web-example Up 10 seconds (healthy) 127.0.0.1:8080->80/tcp ex-web\n',
}

# One failure that each step exists to catch: the text to change, and to what.
BAD = [
    ('03', 'npm exit 0', 'npm exit 1'),
    ('04', 'bocker 0.33.1', 'bocker 0.33.10'),
    ('04', 'Usage', 'Starting the Bocker VM...\nUsage'),
    ('05', 'hello', ''),
    ('06', 'running', 'stopped'),
    ('07', 'from Linux', ''),
    ('09', 'answer 5', 'FAILED: no answer'),
    ('10', 'after 21', 'after 421'),
    ('10', 'burst\nanswer 5', 'burst\nFAILED: no answer'),
    ('10', 'ps works\nps works', 'ps works'),
    ('10', 'relays 0', 'relays 12'),
    ('11', '4711', '4710 bocker internal-port-forwarder /tmp/x\n4711'),
    ('12', 'docker exit 0', 'docker exit 142'),
    ('13', 'tick\ntick\ntick', 'tick'),
    ('14', 'exit 5', 'exit 0'),
    ('15', 'code 0', 'code 137'),
    ('15', 'Exited (0) 1 second ago', 'Up 18 seconds'),
    ('15', 'busybox:1.37 web', 'nginx:1.29-alpine stack-web-1'),
    ('16', '1000', '0'),
    ('17', CACHED * 3, CACHED * 2),
    ('17', f'{CACHED}{DATE}', f'{CACHED}Thu Dec 31 06:55:00 UTC 2026'),
    ('18', 'status running', 'status exited'),
    ('19', '-- processes\n', '-- processes\n4711 vfkit\n'),
    ('19', 'stopped', "didn't shut down within 30s, so its power was cut"),
    ('20', 'exit 0', 'exit 125'),
    ('24', '(healthy)', '(starting)'),
    ('24', 'build exit 0\n' * 5, 'build exit 0\n' * 4 + 'build exit 1\n'),
]


def bash(code, *args):
    """Load the script's functions, without running the test, and run code."""
    command = ['bash', '-c', f'script=$1; shift; . "$script"; {code}', 'test', SCRIPT, *args]
    return subprocess.run(command, capture_output=True, text=True, timeout=60)


def passes(step, output, tmp_path, first_log='Starting the Bocker VM...\n'):
    (tmp_path / 'logs').mkdir()
    (tmp_path / 'logs/step20-first.log').write_text(first_log)
    log = tmp_path / f'logs/step{step}.log'
    log.write_text(output)
    result = bash('VERSION=0.33.1 U=$1 LOG=$2; "c_$3"', tmp_path, log, step)
    assert not result.stdout + result.stderr
    return result.returncode == 0


@pytest.mark.parametrize('step', GOOD)
def test_accepts_a_working_step(step, tmp_path):
    assert passes(step, GOOD[step], tmp_path)


@pytest.mark.parametrize(('step', 'old', 'new'), BAD)
def test_rejects_a_broken_step(step, old, new, tmp_path):
    assert old in GOOD[step]
    assert not passes(step, GOOD[step].replace(old, new, 1), tmp_path)


@pytest.mark.parametrize('first_log', ['', 'Starting the Bocker VM...\nbusybox 1.37\n'])
def test_step_20_needs_an_interrupted_start(first_log, tmp_path):
    assert not passes('20', GOOD['20'], tmp_path, first_log)


def test_every_step_is_covered():
    names = bash('declare -F').stdout.split()
    for prefix in ('s_', 'c_'):
        assert sorted(GOOD) == sorted(name[2:] for name in names if name.startswith(prefix))
    assert {step for step, _, _ in BAD} == set(GOOD)


def fake_bocker(tmp_path, body):
    """Put a launcher on the PATH that, like the npm one, runs Bocker as a child."""
    launcher = tmp_path / 'bocker'
    launcher.write_text(f'#!/bin/bash\nbash -c {shlex.quote(body)} native "$@"\n')
    launcher.chmod(0o755)
    return f'PATH={shlex.quote(str(tmp_path))}:$PATH; '


def test_b_passes_input_output_and_exit_code_through(tmp_path):
    path = fake_bocker(tmp_path, 'cat; echo "$@"; exit 7')
    result = bash(path + 'echo input | b ps -a; echo "exit $?"')
    assert result.stdout == 'input\nps -a\nexit 7\n'


def test_b_stops_a_command_that_ignores_sigterm(tmp_path):
    path = fake_bocker(tmp_path, 'trap "" TERM; echo started; sleep 30')
    began = time.monotonic()
    result = bash(path + 'LIMIT=1; echo "$(b ps)"; b ps > /dev/null; echo "exit $?"')
    assert time.monotonic() - began < 20
    assert result.stdout == 'started\nexit 124\n'
    assert 'FAILED: still running after 1 s' in result.stderr


def test_ctrlc_interrupts_the_command_once():
    result = bash('''ctrlc 1 bash -c 'trap "echo interrupted; exit 0" INT; while :; do sleep 0.1; done' ''')
    assert result.stdout == 'interrupted\nended after Ctrl+C\n'


@pytest.mark.parametrize('args', [[], ['latest'], ['../x'], ['0.34.0', 'pkgs', 'more']])
def test_wrong_arguments_print_the_usage(args):
    result = subprocess.run(['bash', SCRIPT, *args], capture_output=True, text=True, timeout=60)
    assert result.returncode == 2
    assert result.stdout.startswith('bash scripts/uat_mac.sh VERSION')
