"""Check scripts/uat_mac_more.sh, the steps of the Mac acceptance test that
need a restart, sleep or a day. CI has no Mac to restart, so this checks how the
script judges each output, and how it goes on between runs, with stand-ins for
Bocker and the commands of macOS."""

import os
from pathlib import Path
import pty
import shutil
import signal
import subprocess

import pytest

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / 'scripts/uat_mac_more.sh'
ID = 'ebc16df0116f' + '0' * 52

# The output of each step when Bocker works, shortened from 0.38.0 on Linux.
GOOD = {
    '21': 'Starting the Bocker VM...\nbusybox:1.37 abc 4MB\nexit 0\n',
    '22': 'slept 610 s\nabc busybox:1.37 Up 10 minutes count\nexit 0\n',
    '23': 'abc busybox:1.37 Up 24 hours count\nexit 0\nanswer 5\n',
    '29': '-- nosuch\nbocker: not found\nexit 127\n-- folder\nexit 126\n-- ghost\nexit 1\n-- flag\nexit 125\n'
    f'-- id\n{ID}\n-- logs\n2027-01-02T07:02:05.943160125Z second\n-- exec\n1\n/tmp\n'
    '-- ps\nebc16df0116f   busybox:1.37   "sh"   Up 2 seconds             happy_chebyshev\n-- rm\n'
    '-- hostname\nbox\n-- no terminal\nbocker: stdin is not a terminal\nexit 1\n-- two\n-- labels\none\n-- end\none\ntwo\n',
    '29keys': '-- head\nspawn sh\nbin\ndev\netc\n\nexit 0\n-- ctrl-c\n^Cbye\n\nexit 3\n-- slow\nbye\n'
    '-- leave\n/ # read escape sequence\n-- top\nUID PID CMD\n1 2 sh\n1 3 sh\n-- end\n',
    '29compose': '-- hostnames\npair-api-1\npair-db-1\n-- end\n',
    '30': f'-- build\nsha256:{"a" * 64}\n-- image\none\ntwo\na.txt\nb.txt\n'
    '-- images\nIMAGE          ID             DISK USAGE   CONTENT SIZE   EXTRA\n-- sysctl\n99\n-- umask\n0077\nlo\n'
    '-- user\nuid=1000 gid=1000 groups=1000\n-- counter\nabc\n-- log lines\n211\n-- last line\n2000\n-- network\nabc\n'
    '-- address\n    link/ether 02:42:ac:11:00:0b brd\n    inet 10.38.0.129/24 scope\n-- data\n-- volume\nshared\n-- end\n',
    '30keys': '-- deaf\n^C^C^Cgot 3 SIGTERM/SIGINTs, forcefully exiting\n-- left over\nNAMES\nexit 0\n-- end\n',
}

# A failure that each step exists to catch: the text to change, and to what.
BAD = [
    ('21', 'Starting the Bocker VM...\n', ''),
    ('21', 'busybox', ''),
    ('22', 'exit 0', 'exit 1'),
    ('22', 'slept', 'Starting the Bocker VM...\nslept'),
    ('23', 'answer 5', 'FAILED: no answer'),
    ('23', 'count', 'other'),
    ('29', 'exit 127', 'exit 125'),
    ('29', 'exit 126', 'exit 127'),
    ('29', ID, ID[:12]),
    ('29', 'Z second', 'Z first\n2027-01-02T07:02:05Z second'),
    ('29', '/tmp', '/'),
    ('29', 'happy_chebyshev', 'ebc16df0116f'),
    ('29', 'labels\none', 'labels\none\ntwo'),
    ('29keys', 'exit 3', 'exit 130'),
    ('29keys', 'bin\n', ''),
    ('29keys', 'read escape sequence', ''),
    ('29keys', '1 3 sh\n', ''),
    ('29compose', 'pair-db-1', 'pair-api-1'),
    ('30', 'sha256', 'Step 1/2\nsha256'),
    ('30', 'b.txt\n', ''),
    ('30', '211', '2000'),
    ('30', '211', '0'),
    ('30', '0.129/24', '0.2/24'),
    ('30', 'shared', ''),
    ('30keys', 'forcefully', ''),
    ('30keys', 'NAMES', 'NAMES\nabc deaf'),
]


def passes(step, output, tmp_path):
    log = tmp_path / 'log'
    log.write_text(output)
    code = 'script=$1 LOG=$2; . "$script"; "c_$3"'
    command = ['bash', '-c', code, 'test', SCRIPT, log, step]
    result = subprocess.run(command, capture_output=True, text=True, timeout=60)
    assert not result.stderr
    assert ('not as expected' in result.stdout) == (result.returncode != 0)
    return result.returncode == 0


@pytest.mark.parametrize('step', GOOD)
def test_a_step_passes(step, tmp_path):
    assert passes(step, GOOD[step], tmp_path)


@pytest.mark.parametrize(('step', 'old', 'new'), BAD)
def test_a_step_fails(step, old, new, tmp_path):
    assert old in GOOD[step]
    assert not passes(step, GOOD[step].replace(old, new, 1), tmp_path)


def test_only_the_whole_report_counts(tmp_path):
    def whole(text):
        command = ['bash', '-c', '. "$1"; VERSION=0.38.0; is_report "$2"', 'test', SCRIPT, text]
        return subprocess.run(command, timeout=60).returncode == 0

    assert whole('Bocker: 0.38.0 (darwin/arm64)\nSystem: macOS 15.6.1\n Server Version: 0.38.0')
    assert not whole('```text\n\n```')
    assert not whole('a password')


STANDINS = {
    'uname': '[ "$1" = -m ] && echo arm64 || echo Darwin',
    'sw_vers': 'echo macOS',
    'sysctl': 'case $2 in kern.bootsessionuuid) cat "$STATE/boot" ;; *) echo M3 ;; esac',
    # The Mac sleeps for as long as the test says.
    'pmset': 'echo $(($(cat "$STATE/clock") + $(cat "$STATE/sleep"))) > "$STATE/clock"',
    'date': '[ "${1:-}" = +%s ] && cat "$STATE/clock" || echo today',
    'sleep': ':',
    'lsof': 'echo one',
    'pgrep': 'echo "1 bocker internal-port-forwarder"',
    'node': '[ "$1" = --version ] && echo v26 || echo "answer 5"',
    'bocker': 'echo "$*" >> "$STATE/calls"\n'
    'case "$1 ${2:-}" in\n'
    '  "--version "*) echo "bocker 0.38.0" ;;\n'
    '  "machine start") cat "$STATE/vm" > "$BOCKER_HOME/machine/vfkit.pid" ;;\n'
    '  ps*) echo "abc busybox:1.37 count" ;;\n'
    '  images*) echo "Starting the Bocker VM..."; echo busybox ;;\n'
    'esac',
}


class Mac:
    """A copy of the scripts, with stand-ins for Bocker and for macOS."""

    def __init__(self, folder):
        self.root, self.state, self.bin = folder / 'repo', folder / 'state', folder / 'bin'
        (self.root / 'scripts').mkdir(parents=True)
        for name in ['uat_mac.sh', 'uat_mac_more.sh']:
            shutil.copy(ROOT / 'scripts' / name, self.root / 'scripts')
        self.state.mkdir()
        self.bin.mkdir()
        self.version = f'0.38.0-{os.getpid()}'
        self.out = self.root / f'.trash/tmp/uat-more-{self.version}'
        self.link = Path(f'/tmp/bocker-more-{self.version}')
        for name, code in STANDINS.items():
            self.script(self.bin / name, code.replace('bocker 0.38.0', f'bocker {self.version}'))
        (self.out / 'npm/bin').mkdir(parents=True)
        shutil.copy(self.bin / 'bocker', self.out / 'npm/bin')
        (self.out / 'logs').mkdir()
        (self.out / 'logs/step01.log').write_text('macOS\n')
        (self.out / 'results.txt').touch()
        (self.out / 'vm/machine').mkdir(parents=True)
        (self.out / 'vm/machine/ports.log').touch()
        self.set(boot='A', clock=1000000, sleep=600, vm=os.getpid())

    def script(self, path, code):
        path.write_text(f'#!/bin/bash\n{code}\n')
        path.chmod(0o755)

    def set(self, **values):
        for name, value in values.items():
            (self.state / name).write_text(f'{value}\n')

    def done(self, *steps):
        (self.out / 'done').mkdir(exist_ok=True)
        for step in steps:
            (self.out / 'done' / step).touch()

    def run(self, *args, answers=''):
        """Run the script in a terminal, and type the answers."""
        ours, theirs = pty.openpty()
        os.write(ours, answers.encode())
        environment = {**os.environ, 'PATH': f'{self.bin}:{os.environ["PATH"]}', 'STATE': str(self.state)}
        script = self.root / 'scripts/uat_mac_more.sh'
        process = subprocess.Popen(
            ['bash', script, self.version, *args],
            stdin=theirs, stdout=theirs, stderr=theirs, env=environment, start_new_session=True,
        )
        os.close(theirs)
        text = b''
        signal.alarm(60)
        try:
            while part := os.read(ours, 4096):
                text += part
        except OSError:  # Linux reports the end of a terminal this way
            pass
        finally:
            signal.alarm(0)
            os.close(ours)
        process.wait(timeout=10)
        return text.decode().replace('\r', '')

    def results(self):
        return (self.out / 'results.txt').read_text()


@pytest.fixture
def mac(tmp_path):
    computer = Mac(tmp_path)
    yield computer
    computer.link.unlink(missing_ok=True)


def test_goes_on_after_sleep_a_restart_and_a_day(mac):
    mac.done('29', '30')
    said = mac.run(answers='\n\n')
    assert 'PASS step 22' in mac.results()
    assert 'Restart this Mac now' in said
    assert 'Still to do: steps 21 23' in said

    # Without a restart, nothing goes on.
    assert 'Restart this Mac now' in mac.run()
    assert 'step 21' not in mac.results()

    # A restart empties /tmp.
    mac.link.unlink()
    mac.set(boot='B')
    said = mac.run()
    assert 'PASS step 21' in mac.results()
    assert 'It begins now' in said
    assert 'machine stop' not in (mac.state / 'calls').read_text()

    environment = {**os.environ, 'STATE': str(mac.state)}
    subprocess.run([mac.out / 'bocker', 'ps'], env=environment, check=True, timeout=10)
    assert 'Then run this after a day' in mac.run(answers='\n')
    mac.set(clock=1000000 + 600 + 24 * 3600)
    said = mac.run()
    assert 'NOTE step 23 after 24 h, with 1 commands of yours' in mac.results()
    for step in ['23', '23_09', '23_10', '23_11']:
        assert f'PASS step {step} ' in mac.results()
    assert 'Every step is done.' in said
    assert (mac.state / 'calls').read_text().endswith('machine stop\n')


def test_a_short_sleep_does_not_count(mac):
    mac.done('29', '30')
    mac.set(sleep=60)
    assert 'the step needs 10' in mac.run(answers='\n\n')
    assert 'step 22' not in mac.results()


def test_a_vm_that_ended_during_the_day_fails(mac):
    mac.done('29', '30', '22', '21')
    mac.run()
    (mac.out / 'vm/machine/vfkit.pid').write_text('1\n')
    mac.run()
    assert 'FAIL step 23: the VM of the first hour no longer runs' in mac.results()


def test_the_day_begins_again_after_a_restart(mac):
    mac.done('29', '30', '22', '21')
    mac.run()
    mac.set(boot='B', clock=2000000)
    assert 'so it begins again' in mac.run()
    assert 'step 23' not in mac.results()


def test_one_step_again_replaces_its_result(mac):
    mac.done('29', '30', '22', '21', '23')
    (mac.out / 'results.txt').write_text('FAIL step 22 (1 s)\nPASS step 21 (4 s)\n')
    mac.run('22', answers='\n\n')
    assert 'FAIL' not in mac.results()
    assert 'PASS step 22' in mac.results()
    assert 'PASS step 21' in mac.results()


def test_one_step_goes_on_after_a_restart_and_a_day(mac):
    mac.done('29', '30')
    assert f'{mac.version} 21\n' in mac.run('21')
    mac.set(boot='B')
    mac.run('21')
    assert 'PASS step 21' in mac.results()

    assert f'{mac.version} 23\n' in mac.run('23')
    mac.set(clock=1000000 + 24 * 3600)
    mac.run('23')
    assert 'PASS step 23 ' in mac.results()
