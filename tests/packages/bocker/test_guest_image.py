"""Check the Bocker VM image: the Linux system that macOS and Windows run in a VM.

The fast tests need no network. Set BOCKER_VM_IMAGE_BUILD=x64 (or arm64, or
"x64 arm64") to also build the image from the pinned Alpine packages and boot
it under QEMU. That needs native/linux-<arch>/ from scripts/build-linux.sh,
network access to dl-cdn.alpinelinux.org, and qemu-system-x86_64 or
qemu-system-aarch64. BOCKER_VM_IMAGE_OUT_PATH reuses an earlier build's output
directory instead of building again. BOCKER_VM_IMAGE_CHECKS=containers or
services runs only that part of the guest's self-test, so that CI can split the
slow arm64 boot into two jobs.
"""

import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import struct
import subprocess
import tarfile
import tempfile

import pytest

ROOT = Path(__file__).resolve().parents[3]
PACKAGE = ROOT / 'src/packages/bocker'
BUILD = PACKAGE / 'scripts/build-guest.sh'
ARCHIVE = PACKAGE / 'scripts/guest-archive.py'
BOOT = PACKAGE / 'scripts/boot-guest-qemu.sh'
GUEST = PACKAGE / 'guest'
VERSION = json.loads((PACKAGE / 'package.json').read_text())['version']
REQUESTED = os.environ.get('BOCKER_VM_IMAGE_BUILD', '').split()
# The part of the self-test to run: all, or one key of CHECKS.
PART = os.environ.get('BOCKER_VM_IMAGE_CHECKS') or 'all'

# What each part of guest/selftest says when its checks pass.
CHECKS = {
    'containers': [
        'init is docker-init, exit status 7',
        # Interactive shells need the carriage return on a raw terminal.
        r'terminal line is l i n e \r \n',
        'memory limit 67108864',
        # Any container user can listen on port 80, unless it is dropped.
        'port 80 by default: listening',
        'port 80 --user 1000: listening',
        'port 80 --network host: listening',
        'port 80 --cap-drop NET_BIND_SERVICE: refused',
        # Container root can hand files to another user and become it.
        'switched user: 101 102 103 kept',
        'added group: 0 33',
        "removed another user's files",
        f'bridge over vsock says bocker {VERSION}',
        'bridge exit status 1',
        # The Engine API that init keeps on vsock port 2375, reached the way
        # the host's forwarder reaches it.
        f'engine api forwarded to vsock://1:2375 (Bocker {VERSION}, API 1.47)',
        # The guest's own socket answers too, and a container sees it at a
        # Docker socket mount.
        f'engine socket forwarded to unix:///run/bocker/docker.sock (Bocker {VERSION}, API 1.47)',
        'socket mount is a socket',
        # The relay wsl.exe runs for Docker tools under WSL, run here.
        'wsl relay says HTTP/1.1 200 OK',
        # A symlink to /proc never lets a mount cover the container's /proc.
        "mount on a volume's folder leaves /proc intact",
        "mount on a volume's symlink to /proc refused",
        'mount on a symlink to /proc after a restart refused',
        'running containers removed: 10 of 10',
    ],
    # Published ports, networks, Compose, restarts and builds on the real youki.
    'services': [
        'published port says hello-from-a-port',
        'published port with --user says hello-from-a-port',
        'published port on a named network says hello-from-a-port',
        'compose port says hello-from-a-port',
        'compose service reached by name says hello-from-a-port',
        'own loopback says hello-from-loopback',
        'exec with --user runs as 1000',
        'health check with --user says (healthy)',
        'restart policy ran a quick exit 3 times',
        'short runs on a named network: 10 of 10',
        # BuildKit builds with Bocker's youki on cgroup v2, and Bocker runs
        # the result.
        'buildkit says hello-from-buildkit',
        'buildkit image says hello-from-buildkit',
        # BuildKit on vsock port 2376, reached the way the host's buildkit
        # serve --forward reaches it, builds a RUN step.
        'buildkit forwarded to vsock://1:2376',
        'buildkit through vsock says hello-from-buildkit',
    ],
}


def run(*args, **kwargs):
    return subprocess.run([str(a) for a in args], capture_output=True, text=True, **kwargs)


def cpio_entries(data):
    """Parse a newc cpio archive into {name: (mode, uid, gid, mtime, body)}."""
    entries, offset = {}, 0
    while True:
        header = data[offset : offset + 110]
        assert header[:6] == b'070701', header[:6]
        fields = [int(header[6 + i * 8 : 14 + i * 8], 16) for i in range(13)]
        mode, uid, gid, mtime, size, namesize = fields[1], fields[2], fields[3], fields[5], fields[6], fields[11]
        name_start = offset + 110
        name = data[name_start : name_start + namesize - 1].decode()
        body_start = (name_start + namesize + 3) & ~3
        body = data[body_start : body_start + size]
        offset = (body_start + size + 3) & ~3
        if name == 'TRAILER!!!':
            return entries
        entries[name] = (mode, uid, gid, mtime, body)


def make_tree(base):
    """A small root filesystem shaped like the guest's."""
    for path in ['usr/bin', 'usr/local/bin', 'home/bocker/.local', 'etc', 'lib/apk/db', 'boot']:
        (base / path).mkdir(parents=True, exist_ok=True)
    (base / 'usr/bin/newuidmap').write_bytes(b'uid')
    (base / 'usr/bin/newgidmap').write_bytes(b'gid')
    (base / 'usr/local/bin/bocker').write_bytes(b'bocker')
    (base / 'home/bocker/.profile').write_text('# profile\n')
    (base / 'etc/hostname').write_text('bocker\n')
    (base / 'boot/vmlinuz-virt').write_bytes(b'kernel')
    os.symlink('/usr/local/bin/bocker', base / 'usr/bin/docker-ish')
    for path in base.rglob('*'):
        if not path.is_symlink():
            path.chmod(0o755 if path.is_dir() or 'bin' in path.parts else 0o644)


class TestScriptArguments:
    def test_build_needs_an_architecture(self):
        for args in [[], ['riscv64']]:
            result = run('sh', BUILD, *args)
            assert result.returncode == 2, result.stderr
            assert 'usage: scripts/build-guest.sh [--update-lock] x64|arm64' in result.stderr

    def test_build_needs_the_native_binaries(self):
        with tempfile.TemporaryDirectory() as empty:
            result = run('sh', BUILD, 'arm64', env={**os.environ, 'BOCKER_PACKAGE_ROOT_PATH': empty})
        assert result.returncode == 1
        assert 'native/linux-arm64/bocker is missing. Run scripts/build-linux.sh arm64 first.' in result.stderr

    def test_boot_script_needs_its_arguments(self):
        result = run('sh', BOOT)
        assert result.returncode == 2
        assert 'usage: scripts/boot-guest-qemu.sh x64|arm64 IMAGE_DIR DATA_DISK [KERNEL_ARGS...]' in result.stderr


class TestGuestFiles:
    def test_init_scripts_parse(self):
        for name in ['init', 'selftest', 'agent', 'engine', 'buildkit', 'power', 'shutdown']:
            result = run('sh', '-n', GUEST / name)
            assert result.returncode == 0, f'{name}: {result.stderr}'
            assert os.access(GUEST / name, os.X_OK), f'{name} is not executable'

    def test_selftest_has_the_parts_that_the_boot_test_expects(self):
        # init passes on the value of bocker.selftest=. "all" and "data" are
        # every part and none, after the checks that each boot makes.
        assert 'bocker.selftest=*)' in (GUEST / 'init').read_text()
        script = (GUEST / 'selftest').read_text()
        assert re.findall(r'^if wants (\w+); then$', script, re.M) == list(CHECKS)
        assert f'1 | all | data | {" | ".join(CHECKS)})' in script
        assert PART in ['all', *CHECKS]

    def test_build_takes_buildkit_from_the_fetched_binaries(self):
        script = BUILD.read_text()
        assert 'native/buildkit-linux-$arch' in script
        for needed in [
            'buildkitd',
            'buildctl',
            'rootlesskit',
            'usr/share/licenses/buildkit',
            'usr/share/licenses/rootlesskit',
            'fetch-buildkit.sh',
            'usr/share/licenses/bocker-guest',
            '"$native/licenses/."',
            '"$buildkit/licenses/."',
            '"$out/licenses"',
        ]:
            assert needed in script
        assert 'github.com/moby/buildkit' not in script, 'the pins and downloads live in fetch-buildkit.sh'
        selftest = (GUEST / 'selftest').read_text()
        for needed in [
            'bocker buildkit start',
            'bocker buildkit info',
            'bocker buildkit stop',
            'buildctl',
            'bocker/buildkitd.sock',
        ]:
            assert needed in selftest
        assert 'rootlesskit --net' not in selftest, 'Bocker starts buildkitd itself'

    def test_init_sets_up_what_rootless_containers_need(self):
        init = (GUEST / 'init').read_text()
        for needed in [
            'mount -t cgroup2',
            'cgroup.subtree_control',
            'mkfs.ext4',
            'bocker.share=',
            'mount -t virtiofs',
            'udhcpc',
            'switch_root',
            'exec /sbin/init',
        ]:
            assert needed in init
        inittab = (GUEST / 'inittab').read_text()
        assert '/usr/local/lib/bocker-guest/selftest' in inittab
        assert '/usr/local/lib/bocker-guest/agent' in inittab
        assert '::respawn:/usr/local/lib/bocker-guest/engine' in inittab
        assert '::respawn:/usr/local/lib/bocker-guest/buildkit' in inittab
        assert 'for leaf in agent engine buildkit selftest' in init

    def test_the_agent_waits_until_the_network_is_up(self, tmp_path):
        # The agent's first answer means that the VM is ready. A pull without a
        # DNS server fails, so /init leaves a file when udhcpc has ended.
        init = (GUEST / 'init').read_text()
        network = init[init.index('/sys/class/net/eth*') :]
        assert 0 < network.index('wait\n') < network.index(': > /run/bocker-guest/network')
        guest, groups = tmp_path / 'guest', tmp_path / 'agent'
        guest.mkdir()
        groups.mkdir()
        agent = (GUEST / 'agent').read_text()
        agent = agent.replace('/sys/fs/cgroup/bocker/agent', str(groups))
        agent = agent.replace('/run/bocker-guest', str(guest))
        # In place of su, which would start the real agent.
        agent = agent.replace('exec su ', 'echo serving; exit 0; exec su ')
        process = subprocess.Popen(['sh', '-c', agent], stdout=subprocess.PIPE, text=True)
        with pytest.raises(subprocess.TimeoutExpired):
            process.wait(timeout=1)
        (guest / 'network').touch()
        assert process.communicate(timeout=5)[0] == 'serving\n'

    def test_the_agent_can_power_the_guest_off(self):
        # Virtualization.framework's power button does nothing in the guest.
        inittab = (GUEST / 'inittab').read_text()
        assert '::respawn:/usr/local/lib/bocker-guest/power' in inittab
        assert '::shutdown:/usr/local/lib/bocker-guest/shutdown' in inittab
        assert '--power /run/bocker-guest/power' in (GUEST / 'agent').read_text()
        assert 'mkfifo -m 620 /run/bocker-guest/power' in (GUEST / 'init').read_text()
        assert '"$guest/power" "$guest/shutdown"' in BUILD.read_text()
        # Containers stop before the disk goes.
        shutdown = (GUEST / 'shutdown').read_text()
        assert 0 < shutdown.index('bocker stop') < shutdown.index('umount /var/lib/bocker')

    def test_guest_serves_buildkit_on_vsock(self):
        buildkit = (GUEST / 'buildkit').read_text()
        assert 'bocker buildkit serve -H vsock://:2376' in buildkit
        assert '/sys/fs/cgroup/bocker/buildkit/cgroup.procs' in buildkit
        assert 'XDG_RUNTIME_DIR=/run/bocker' in buildkit
        assert '"$guest/buildkit"' in BUILD.read_text()

    def test_guest_serves_the_engine_api_on_vsock(self):
        engine = (GUEST / 'engine').read_text()
        assert 'bocker system service --host vsock://:2375' in engine
        # Docker socket mounts forwarded from the host land on this socket.
        assert '--host unix:///run/bocker/docker.sock' in engine
        init = (GUEST / 'init').read_text()
        assert 'install -d -o bocker -g bocker -m 0700 /run/bocker' in init
        assert '/sys/fs/cgroup/bocker/engine/cgroup.procs' in engine
        assert '"$guest/engine"' in BUILD.read_text()
        selftest = (GUEST / 'selftest').read_text()
        assert '--forward vsock://1:2375' in selftest

    def test_guest_runs_under_wsl(self):
        # WSL brings its own /init, so these scripts do /init's set-up there.
        for name in ['wsl-setup', 'wsl-agent', 'wsl-relay']:
            result = run('sh', '-n', GUEST / name)
            assert result.returncode == 0, f'{name}: {result.stderr}'
            assert os.access(GUEST / name, os.X_OK), f'{name} is not executable'
        build = BUILD.read_text()
        assert '"$guest/wsl-setup" "$guest/wsl-agent" "$guest/wsl-relay"' in build
        assert '"$guest/wsl.conf" "$root/etc/wsl.conf"' in build
        conf = (GUEST / 'wsl.conf').read_text()
        for needed in ['[user]\ndefault=bocker', '[boot]\nsystemd=false', 'appendWindowsPath=false']:
            assert needed in conf
        setup = (GUEST / 'wsl-setup').read_text()
        for needed in [
            'cgroup.subtree_control',
            'mkdir -p /sys/fs/cgroup/bocker/agent',
            'chown -R bocker:bocker /sys/fs/cgroup/bocker',
            'cgroup_no_v1=all',
            '.wslconfig',
            'install -d -o bocker -g bocker -m 0700 /run/bocker',
            'ping_group_range',
        ]:
            assert needed in setup
        agent = (GUEST / 'wsl-agent').read_text()
        assert '/usr/local/lib/bocker-guest/wsl-setup' in agent
        assert '/sys/fs/cgroup/bocker/agent/cgroup.procs' in agent
        assert 'exec bocker guest-agent --stdio' in agent
        # Docker tools: one relay per connection, into the service's own
        # cgroup leaf, with the Windows shares for the Engine API forwarder.
        relay = (GUEST / 'wsl-relay').read_text()
        for needed in [
            '/usr/local/lib/bocker-guest/wsl-setup',
            '2375) service=engine',
            '2376) service=buildkit',
            '/sys/fs/cgroup/bocker/$service/cgroup.procs',
            'BOCKER_SHARES=$2',
            'XDG_RUNTIME_DIR=/run/bocker',
            'exec bocker internal-relay $service',
        ]:
            assert needed in relay

    def test_locks_pin_every_package_for_both_architectures(self):
        wanted = (GUEST / 'packages').read_text().split()
        for needed in ['busybox', 'nftables', 'shadow-subids', 'e2fsprogs', 'linux-virt', 'ca-certificates-bundle']:
            assert needed in wanted
        assert 'rootlesskit' not in wanted, "RootlessKit comes from BuildKit's npm package, as on hosts"
        for arch in ['x86_64', 'aarch64']:
            pins = (GUEST / f'alpine-{arch}.lock').read_text().split()
            names = {pin.split('=')[0] for pin in pins}
            assert set(wanted) <= names, f'{arch}: {set(wanted) - names}'
            for pin in pins:
                assert re.search(r'^[a-z0-9][a-z0-9._+-]*=[0-9][^=]*-r[0-9]+$', pin)


class TestArchive:
    def build(self, tree, out):
        result = run(
            'python3', '-I', ARCHIVE, 'rootfs', tree, out, env={**os.environ, 'SOURCE_DATE_EPOCH': '1700000000'}
        )
        assert result.returncode == 0, result.stderr

    def test_archives_are_reproducible_and_normalised(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            make_tree(tmp / 'tree')
            self.build(tmp / 'tree', tmp / 'one')
            os.utime(tmp / 'tree/etc/hostname', (1, 1))
            self.build(tmp / 'tree', tmp / 'two')
            for name in ['rootfs.tar.gz', 'initramfs.gz']:
                assert (tmp / 'one' / name).read_bytes() == (tmp / 'two' / name).read_bytes(), name

            with tarfile.open(tmp / 'one/rootfs.tar.gz') as tar:
                members = {m.name.removeprefix('./'): m for m in tar.getmembers()}
            assert 'boot/vmlinuz-virt' not in members
            assert members['usr/local/bin/bocker'].uid == 0
            assert members['home/bocker/.profile'].uid == 1000
            assert members['home/bocker'].gid == 1000
            assert members['usr/bin/newuidmap'].mode & 4095 == 2541
            assert members['usr/bin/newgidmap'].mode & 4095 == 2541
            assert members['etc/hostname'].mtime == 1700000000
            assert members['usr/bin/docker-ish'].issym()
            assert sorted(members) == sorted(members, key=lambda n: n)

            raw = (tmp / 'one/initramfs.gz').read_bytes()
            assert struct.unpack('<I', raw[4:8])[0] == 0, 'gzip header carries a timestamp'
            entries = cpio_entries(gzip.decompress(raw))
            assert set(entries) == set(members)
            mode, uid, gid, mtime, body = entries['usr/bin/newuidmap']
            assert (mode & 4095, uid, mtime, body) == (2541, 0, 1700000000, b'uid')
            assert entries['home/bocker/.profile'][1:3] == (1000, 1000)
            assert stat.S_ISLNK(entries['usr/bin/docker-ish'][0])
            assert entries['usr/bin/docker-ish'][4] == b'/usr/local/bin/bocker'

    @pytest.mark.skipif(os.geteuid() != 0, reason='making a device node needs root')
    def test_archives_keep_device_nodes(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            make_tree(tmp / 'tree')
            (tmp / 'tree/dev').mkdir()
            os.mknod(tmp / 'tree/dev/console', 0o600 | stat.S_IFCHR, os.makedev(5, 1))
            self.build(tmp / 'tree', tmp / 'out')
            with tarfile.open(tmp / 'out/rootfs.tar.gz') as tar:
                console = tar.getmember('dev/console')
            assert console.ischr()
            assert (console.devmajor, console.devminor, console.mode) == (5, 1, 384)
            raw = gzip.decompress((tmp / 'out/initramfs.gz').read_bytes())
            assert stat.S_IFMT(cpio_entries(raw)['dev/console'][0]) == stat.S_IFCHR
            offset = raw.index(b'dev/console\0') - 110
            fields = [int(raw[offset + 6 + i * 8 : offset + 14 + i * 8], 16) for i in range(13)]
            assert fields[9:11] == [5, 1]

    def test_kernel_unwraps_an_arm64_zboot_image(self):
        payload = b'ARM64 Image ' * 1000
        packed = gzip.compress(payload, mtime=0)
        header = bytearray(b'MZ\0\0zimg' + struct.pack('<II', 64, len(packed)) + b'\0' * 8 + b'gzip\0\0\0\0')
        header += b'\0' * (64 - len(header))
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            (tmp / 'zboot').write_bytes(bytes(header) + packed + b'trailer')
            (tmp / 'bz').write_bytes(b'\0' * 0x202 + b'HdrS plain bzImage')
            result = run('python3', '-I', ARCHIVE, 'kernel', tmp / 'zboot', tmp / 'Image')
            assert result.returncode == 0, result.stderr
            assert (tmp / 'Image').read_bytes() == payload
            result = run('python3', '-I', ARCHIVE, 'kernel', tmp / 'bz', tmp / 'vmlinuz')
            assert result.returncode == 0, result.stderr
            assert (tmp / 'vmlinuz').read_bytes() == (tmp / 'bz').read_bytes()

    def test_manifest_lists_each_file_with_its_checksum(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            (tmp / 'vmlinuz').write_bytes(b'kernel')
            (tmp / 'initramfs.gz').write_bytes(b'initramfs')
            (tmp / 'rootfs.tar.gz').write_bytes(b'rootfs')
            result = run('python3', '-I', ARCHIVE, 'manifest', tmp, 'arm64', '9.9.9', '6.12.1-0-virt', '3.22')
            assert result.returncode == 0, result.stderr
            manifest = json.loads((tmp / 'manifest.json').read_text())
            assert manifest['bocker'] == '9.9.9'
            assert manifest['platform'] == 'linux/arm64'
            assert manifest['kernel'] == '6.12.1-0-virt'
            assert manifest['alpine'] == '3.22'
            assert manifest['files']['vmlinuz'] == {'sha256': hashlib.sha256(b'kernel').hexdigest(), 'size': 6}
            assert sorted(manifest['files']) == ['initramfs.gz', 'rootfs.tar.gz', 'vmlinuz']
            sums = (tmp / 'SHA256SUMS').read_text()
            assert f'{hashlib.sha256(b"rootfs").hexdigest()}  rootfs.tar.gz\n' in sums
            assert '  manifest.json\n' in sums
            assert run('sha256sum', '-c', 'SHA256SUMS', cwd=tmp).returncode == 0


class TestBuiltImage:
    """Build the image for real and boot it. Opt in with BOCKER_VM_IMAGE_BUILD."""

    outputs = {}

    @classmethod
    def output(cls, arch):
        if arch not in REQUESTED:
            pytest.skip(f'set BOCKER_VM_IMAGE_BUILD={arch} to build and boot the {arch} guest')
        if arch not in cls.outputs:
            reuse = os.environ.get('BOCKER_VM_IMAGE_OUT_PATH')
            if reuse:
                cls.outputs[arch] = Path(reuse) / f'linux-{arch}'
            else:
                out = Path(tempfile.mkdtemp(prefix='bocker-vm-'))
                result = run('sh', BUILD, arch, env={**os.environ, 'BOCKER_VM_IMAGE_OUT_PATH': str(out)})
                if result.returncode:
                    raise AssertionError(result.stdout[-2000:] + result.stderr[-4000:])
                cls.outputs[arch] = out / f'linux-{arch}'
        return cls.outputs[arch]

    def check_contents(self, arch):
        out = self.output(arch)
        kernel = 'vmlinuz' if arch == 'x64' else 'Image'
        manifest = json.loads((out / 'manifest.json').read_text())
        assert manifest['bocker'] == VERSION
        assert manifest['platform'] == ('linux/amd64' if arch == 'x64' else 'linux/arm64')
        assert sorted(manifest['files']) == sorted([kernel, 'initramfs.gz', 'rootfs.tar.gz'])
        assert run('sha256sum', '-c', 'SHA256SUMS', cwd=out).returncode == 0
        with tarfile.open(out / 'rootfs.tar.gz') as tar:
            names = {m.name.removeprefix('./') for m in tar.getmembers()}
        for path in [
            'init',
            'sbin/init',
            'bin/sh',
            'usr/local/bin/bocker',
            'usr/local/bin/youki',
            'usr/sbin/nft',
            'usr/bin/newuidmap',
            'sbin/mkfs.ext4',
            'etc/subuid',
            'etc/subgid',
            'etc/inittab',
            'etc/ssl/certs/ca-certificates.crt',
            'usr/local/lib/bocker-guest/selftest',
            'usr/local/lib/bocker-guest/agent',
            'usr/local/lib/bocker-guest/engine',
            'usr/local/lib/bocker-guest/buildkit',
            'usr/local/lib/bocker-guest/power',
            'usr/local/lib/bocker-guest/shutdown',
            'home/bocker',
            'usr/local/bin/buildkitd',
            'usr/local/bin/buildctl',
            'usr/local/bin/rootlesskit',
            'usr/share/licenses/youki/LICENSE',
            'usr/share/licenses/buildkit/LICENSE',
            'usr/share/licenses/rootlesskit/LICENSE',
            'usr/share/licenses/bocker-guest/bocker/README.md',
            'usr/share/licenses/bocker-guest/buildctl/README.md',
        ]:
            assert path in names
        assert any(n.endswith('/virtio_net.ko.gz') for n in names)
        if arch == 'arm64':
            assert (out / 'Image').read_bytes()[56:60] == b'ARMd', 'Image is not an uncompressed arm64 kernel'

    def boot(self, arch, disk, *kernel_args):
        tool = 'qemu-system-x86_64' if arch == 'x64' else 'qemu-system-aarch64'
        if not shutil.which(tool):
            pytest.skip(f'{tool} is not installed')
        result = run('sh', BOOT, arch, self.output(arch), disk, *kernel_args, timeout=1200)
        return result.stdout + result.stderr

    def check_boot(self, arch):
        wanted = CHECKS if PART == 'all' else {PART: CHECKS[PART]}
        with tempfile.TemporaryDirectory() as tmp:
            disk = Path(tmp) / 'data.img'
            with open(disk, 'wb') as f:
                f.truncate(2 << 30)
            first = self.boot(arch, disk, f'bocker.selftest={PART}')
            assert 'bocker-guest: ready' in first, first[-6000:]
            for line in [
                'data disk formatted',
                f'bocker {VERSION}',
                'image imported',
                'container says hello-from-the-guest',
                *(line for lines in wanted.values() for line in lines),
                'ok',
            ]:
                assert f'bocker-selftest: {line}' in first, first[-6000:]
            # The container left running gets its stop signal before that.
            for line in ['stopping 1 containers', 'disk unmounted']:
                assert f'bocker-guest: {line}' in first, first[-6000:]
            # The second boot finds the data of the first. x64 repeats every
            # check on it, which takes seconds with KVM. arm64 is always
            # emulated on the x64 runners, so there it checks only the data.
            second = self.boot(arch, disk, f'bocker.selftest={PART if arch == "x64" else "data"}')
            for line in [
                'data disk reused',
                'image reused',
                'container says hello-from-the-guest',
                'at the last power-off, a container stopped cleanly',
                'ok',
            ]:
                assert f'bocker-selftest: {line}' in second, second[-6000:]

    def test_x64_contents(self):
        self.check_contents('x64')

    def test_x64_boots_and_runs_a_container(self):
        self.check_boot('x64')

    def test_arm64_contents(self):
        self.check_contents('arm64')

    def test_arm64_boots_and_runs_a_container(self):
        self.check_boot('arm64')
