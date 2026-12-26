"""Check the Bocker guest image: the Linux system that macOS and Windows run in a VM.

The fast tests need no network. Set BOCKER_GUEST_IMAGE_BUILD=x64 (or arm64, or
"x64 arm64") to also build the image from the pinned Alpine packages and boot
it under QEMU. That needs native/linux-<arch>/ from scripts/build-linux.sh,
network access to dl-cdn.alpinelinux.org, and qemu-system-x86_64 or
qemu-system-aarch64. BOCKER_GUEST_IMAGE_OUT_PATH reuses an earlier build's output
directory instead of building again.
"""
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import stat
import struct
import subprocess
import tarfile
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[3]
PACKAGE = ROOT / 'src/packages/bocker'
BUILD = PACKAGE / 'scripts/build-guest.sh'
ARCHIVE = PACKAGE / 'scripts/guest-archive.py'
BOOT = PACKAGE / 'scripts/boot-guest-qemu.sh'
GUEST = PACKAGE / 'guest'
VERSION = json.loads((PACKAGE / 'package.json').read_text())['version']
REQUESTED = os.environ.get('BOCKER_GUEST_IMAGE_BUILD', '').split()


def run(*args, **kwargs):
    return subprocess.run([str(a) for a in args], capture_output=True, text=True, **kwargs)


def cpio_entries(data):
    """Parse a newc cpio archive into {name: (mode, uid, gid, mtime, body)}."""
    entries, offset = {}, 0
    while True:
        header = data[offset:offset + 110]
        assert header[:6] == b'070701', header[:6]
        fields = [int(header[6 + i * 8:14 + i * 8], 16) for i in range(13)]
        mode, uid, gid, mtime, size, namesize = fields[1], fields[2], fields[3], fields[5], fields[6], fields[11]
        name_start = offset + 110
        name = data[name_start:name_start + namesize - 1].decode()
        body_start = (name_start + namesize + 3) & ~3
        body = data[body_start:body_start + size]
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


class ScriptArgumentsTest(unittest.TestCase):
    def test_build_needs_an_architecture(self):
        for args in [[], ['riscv64']]:
            result = run('sh', BUILD, *args)
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertIn('usage: scripts/build-guest.sh [--update-lock] x64|arm64', result.stderr)

    def test_build_needs_the_native_binaries(self):
        with tempfile.TemporaryDirectory() as empty:
            result = run('sh', BUILD, 'arm64', env={**os.environ, 'BOCKER_PACKAGE_ROOT_PATH': empty})
        self.assertEqual(result.returncode, 1)
        self.assertIn('native/linux-arm64/bocker is missing. Run scripts/build-linux.sh arm64 first.', result.stderr)

    def test_boot_script_needs_its_arguments(self):
        result = run('sh', BOOT)
        self.assertEqual(result.returncode, 2)
        self.assertIn('usage: scripts/boot-guest-qemu.sh x64|arm64 IMAGE_DIR DATA_DISK [KERNEL_ARGS...]', result.stderr)


class GuestFilesTest(unittest.TestCase):
    def test_init_scripts_parse(self):
        for name in ['init', 'selftest', 'agent', 'engine', 'buildkit']:
            result = run('sh', '-n', GUEST / name)
            self.assertEqual(result.returncode, 0, f'{name}: {result.stderr}')
            self.assertTrue(os.access(GUEST / name, os.X_OK), f'{name} is not executable')

    def test_build_takes_buildkit_from_the_fetched_binaries(self):
        script = BUILD.read_text()
        self.assertIn('native/buildkit-linux-$arch', script)
        for needed in ['buildkitd', 'buildctl', 'rootlesskit', 'usr/share/licenses/buildkit',
                       'usr/share/licenses/rootlesskit', 'fetch-buildkit.sh', 'usr/share/licenses/bocker-guest',
                       '"$native/licenses/."', '"$buildkit/licenses/."', '"$out/licenses"']:
            self.assertIn(needed, script)
        self.assertNotIn('github.com/moby/buildkit', script, 'the pins and downloads live in fetch-buildkit.sh')
        selftest = (GUEST / 'selftest').read_text()
        for needed in ['bocker buildkit start', 'bocker buildkit info', 'bocker buildkit stop', 'buildctl',
                       'bocker/buildkitd.sock']:
            self.assertIn(needed, selftest)
        self.assertNotIn('rootlesskit --net', selftest, 'Bocker starts buildkitd itself')

    def test_init_sets_up_what_rootless_containers_need(self):
        init = (GUEST / 'init').read_text()
        for needed in ['mount -t cgroup2', 'cgroup.subtree_control', 'mkfs.ext4', 'bocker.share=',
                       'mount -t virtiofs', 'udhcpc', 'switch_root', 'exec /sbin/init']:
            self.assertIn(needed, init)
        inittab = (GUEST / 'inittab').read_text()
        self.assertIn('/usr/local/lib/bocker-guest/selftest', inittab)
        self.assertIn('/usr/local/lib/bocker-guest/agent', inittab)
        self.assertIn('::respawn:/usr/local/lib/bocker-guest/engine', inittab)
        self.assertIn('::respawn:/usr/local/lib/bocker-guest/buildkit', inittab)
        self.assertIn('for leaf in agent engine buildkit selftest', init)

    def test_guest_serves_buildkit_on_vsock(self):
        buildkit = (GUEST / 'buildkit').read_text()
        self.assertIn('bocker buildkit serve -H vsock://:2376', buildkit)
        self.assertIn('/sys/fs/cgroup/bocker/buildkit/cgroup.procs', buildkit)
        self.assertIn('XDG_RUNTIME_DIR=/run/bocker', buildkit)
        self.assertIn('"$guest/buildkit"', BUILD.read_text())

    def test_guest_serves_the_engine_api_on_vsock(self):
        engine = (GUEST / 'engine').read_text()
        self.assertIn('bocker system service --host vsock://:2375', engine)
        # Docker socket mounts forwarded from the host land on this socket.
        self.assertIn('--host unix:///run/bocker/docker.sock', engine)
        init = (GUEST / 'init').read_text()
        self.assertIn('install -d -o bocker -g bocker -m 0700 /run/bocker', init)
        self.assertIn('/sys/fs/cgroup/bocker/engine/cgroup.procs', engine)
        self.assertIn('"$guest/engine"', BUILD.read_text())
        selftest = (GUEST / 'selftest').read_text()
        self.assertIn('--forward vsock://1:2375', selftest)

    def test_guest_runs_under_wsl(self):
        # WSL brings its own /init, so these scripts do /init's set-up there.
        for name in ['wsl-setup', 'wsl-agent', 'wsl-relay']:
            result = run('sh', '-n', GUEST / name)
            self.assertEqual(result.returncode, 0, f'{name}: {result.stderr}')
            self.assertTrue(os.access(GUEST / name, os.X_OK), f'{name} is not executable')
        build = BUILD.read_text()
        self.assertIn('"$guest/wsl-setup" "$guest/wsl-agent" "$guest/wsl-relay"', build)
        self.assertIn('"$guest/wsl.conf" "$root/etc/wsl.conf"', build)
        conf = (GUEST / 'wsl.conf').read_text()
        for needed in ['[user]\ndefault=bocker', '[boot]\nsystemd=false', 'appendWindowsPath=false']:
            self.assertIn(needed, conf)
        setup = (GUEST / 'wsl-setup').read_text()
        for needed in ['cgroup.subtree_control', 'mkdir -p /sys/fs/cgroup/bocker/agent',
                       'chown -R bocker:bocker /sys/fs/cgroup/bocker', 'cgroup_no_v1=all', '.wslconfig',
                       'install -d -o bocker -g bocker -m 0700 /run/bocker', 'ping_group_range']:
            self.assertIn(needed, setup)
        agent = (GUEST / 'wsl-agent').read_text()
        self.assertIn('/usr/local/lib/bocker-guest/wsl-setup', agent)
        self.assertIn('/sys/fs/cgroup/bocker/agent/cgroup.procs', agent)
        self.assertIn('exec bocker guest-agent --stdio', agent)
        # Docker tools: one relay per connection, into the service's own
        # cgroup leaf, with the Windows shares for the Engine API forwarder.
        relay = (GUEST / 'wsl-relay').read_text()
        for needed in ['/usr/local/lib/bocker-guest/wsl-setup', '2375) service=engine', '2376) service=buildkit',
                       '/sys/fs/cgroup/bocker/$service/cgroup.procs', 'BOCKER_SHARES=$2', 'XDG_RUNTIME_DIR=/run/bocker',
                       'exec bocker internal-relay $service']:
            self.assertIn(needed, relay)

    def test_locks_pin_every_package_for_both_architectures(self):
        wanted = (GUEST / 'packages').read_text().split()
        for needed in ['busybox', 'nftables', 'shadow-subids', 'e2fsprogs', 'linux-virt', 'ca-certificates-bundle']:
            self.assertIn(needed, wanted)
        self.assertNotIn('rootlesskit', wanted, "RootlessKit comes from BuildKit's npm package, as on hosts")
        for arch in ['x86_64', 'aarch64']:
            pins = (GUEST / f'alpine-{arch}.lock').read_text().split()
            names = {pin.split('=')[0] for pin in pins}
            self.assertTrue(set(wanted) <= names, f'{arch}: {set(wanted) - names}')
            for pin in pins:
                self.assertRegex(pin, r'^[a-z0-9][a-z0-9._+-]*=[0-9][^=]*-r[0-9]+$')


class ArchiveTest(unittest.TestCase):
    def build(self, tree, out):
        result = run('python3', '-I', ARCHIVE, 'rootfs', tree, out, env={**os.environ, 'SOURCE_DATE_EPOCH': '1700000000'})
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_archives_are_reproducible_and_normalised(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            make_tree(tmp / 'tree')
            self.build(tmp / 'tree', tmp / 'one')
            os.utime(tmp / 'tree/etc/hostname', (1, 1))
            self.build(tmp / 'tree', tmp / 'two')
            for name in ['rootfs.tar.gz', 'initramfs.gz']:
                self.assertEqual((tmp / 'one' / name).read_bytes(), (tmp / 'two' / name).read_bytes(), name)

            with tarfile.open(tmp / 'one/rootfs.tar.gz') as tar:
                members = {m.name.removeprefix('./'): m for m in tar.getmembers()}
            self.assertNotIn('boot/vmlinuz-virt', members)
            self.assertEqual(members['usr/local/bin/bocker'].uid, 0)
            self.assertEqual(members['home/bocker/.profile'].uid, 1000)
            self.assertEqual(members['home/bocker'].gid, 1000)
            self.assertEqual(members['usr/bin/newuidmap'].mode & 0o7777, 0o4755)
            self.assertEqual(members['usr/bin/newgidmap'].mode & 0o7777, 0o4755)
            self.assertEqual(members['etc/hostname'].mtime, 1700000000)
            self.assertTrue(members['usr/bin/docker-ish'].issym())
            self.assertEqual(sorted(members), sorted(members, key=lambda n: n))

            raw = (tmp / 'one/initramfs.gz').read_bytes()
            self.assertEqual(struct.unpack('<I', raw[4:8])[0], 0, 'gzip header carries a timestamp')
            entries = cpio_entries(gzip.decompress(raw))
            self.assertEqual(set(entries), set(members))
            mode, uid, gid, mtime, body = entries['usr/bin/newuidmap']
            self.assertEqual((mode & 0o7777, uid, mtime, body), (0o4755, 0, 1700000000, b'uid'))
            self.assertEqual(entries['home/bocker/.profile'][1:3], (1000, 1000))
            self.assertTrue(stat.S_ISLNK(entries['usr/bin/docker-ish'][0]))
            self.assertEqual(entries['usr/bin/docker-ish'][4], b'/usr/local/bin/bocker')

    @unittest.skipUnless(os.geteuid() == 0, 'making a device node needs root')
    def test_archives_keep_device_nodes(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            make_tree(tmp / 'tree')
            (tmp / 'tree/dev').mkdir()
            os.mknod(tmp / 'tree/dev/console', 0o600 | stat.S_IFCHR, os.makedev(5, 1))
            self.build(tmp / 'tree', tmp / 'out')
            with tarfile.open(tmp / 'out/rootfs.tar.gz') as tar:
                console = tar.getmember('dev/console')
            self.assertTrue(console.ischr())
            self.assertEqual((console.devmajor, console.devminor, console.mode), (5, 1, 0o600))
            raw = gzip.decompress((tmp / 'out/initramfs.gz').read_bytes())
            self.assertEqual(stat.S_IFMT(cpio_entries(raw)['dev/console'][0]), stat.S_IFCHR)
            offset = raw.index(b'dev/console\0') - 110
            fields = [int(raw[offset + 6 + i * 8:offset + 14 + i * 8], 16) for i in range(13)]
            self.assertEqual(fields[9:11], [5, 1])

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
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual((tmp / 'Image').read_bytes(), payload)
            result = run('python3', '-I', ARCHIVE, 'kernel', tmp / 'bz', tmp / 'vmlinuz')
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual((tmp / 'vmlinuz').read_bytes(), (tmp / 'bz').read_bytes())

    def test_manifest_lists_each_file_with_its_checksum(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            (tmp / 'vmlinuz').write_bytes(b'kernel')
            (tmp / 'initramfs.gz').write_bytes(b'initramfs')
            (tmp / 'rootfs.tar.gz').write_bytes(b'rootfs')
            result = run('python3', '-I', ARCHIVE, 'manifest', tmp, 'arm64', '9.9.9', '6.12.1-0-virt', '3.22')
            self.assertEqual(result.returncode, 0, result.stderr)
            manifest = json.loads((tmp / 'manifest.json').read_text())
            self.assertEqual(manifest['bocker'], '9.9.9')
            self.assertEqual(manifest['platform'], 'linux/arm64')
            self.assertEqual(manifest['kernel'], '6.12.1-0-virt')
            self.assertEqual(manifest['alpine'], '3.22')
            self.assertEqual(manifest['files']['vmlinuz'],
                             {'sha256': hashlib.sha256(b'kernel').hexdigest(), 'size': 6})
            self.assertEqual(sorted(manifest['files']), ['initramfs.gz', 'rootfs.tar.gz', 'vmlinuz'])
            sums = (tmp / 'SHA256SUMS').read_text()
            self.assertIn(f"{hashlib.sha256(b'rootfs').hexdigest()}  rootfs.tar.gz\n", sums)
            self.assertIn('  manifest.json\n', sums)
            self.assertEqual(run('sha256sum', '-c', 'SHA256SUMS', cwd=tmp).returncode, 0)


class BuiltImageTest(unittest.TestCase):
    """Build the image for real and boot it. Opt in with BOCKER_GUEST_IMAGE_BUILD."""
    outputs = {}

    @classmethod
    def output(cls, arch):
        if arch not in REQUESTED:
            raise unittest.SkipTest(f'set BOCKER_GUEST_IMAGE_BUILD={arch} to build and boot the {arch} guest')
        if arch not in cls.outputs:
            reuse = os.environ.get('BOCKER_GUEST_IMAGE_OUT_PATH')
            if reuse:
                cls.outputs[arch] = Path(reuse) / f'linux-{arch}'
            else:
                out = Path(tempfile.mkdtemp(prefix='bocker-guest-'))
                result = run('sh', BUILD, arch, env={**os.environ, 'BOCKER_GUEST_IMAGE_OUT_PATH': str(out)})
                if result.returncode:
                    raise AssertionError(result.stdout[-2000:] + result.stderr[-4000:])
                cls.outputs[arch] = out / f'linux-{arch}'
        return cls.outputs[arch]

    def check_contents(self, arch):
        out = self.output(arch)
        kernel = 'vmlinuz' if arch == 'x64' else 'Image'
        manifest = json.loads((out / 'manifest.json').read_text())
        self.assertEqual(manifest['bocker'], VERSION)
        self.assertEqual(manifest['platform'], 'linux/amd64' if arch == 'x64' else 'linux/arm64')
        self.assertEqual(sorted(manifest['files']), sorted([kernel, 'initramfs.gz', 'rootfs.tar.gz']))
        self.assertEqual(run('sha256sum', '-c', 'SHA256SUMS', cwd=out).returncode, 0)
        with tarfile.open(out / 'rootfs.tar.gz') as tar:
            names = {m.name.removeprefix('./') for m in tar.getmembers()}
        for path in ['init', 'sbin/init', 'bin/sh', 'usr/local/bin/bocker', 'usr/local/bin/youki',
                     'usr/sbin/nft', 'usr/bin/newuidmap', 'sbin/mkfs.ext4', 'etc/subuid', 'etc/subgid',
                     'etc/inittab', 'etc/ssl/certs/ca-certificates.crt', 'usr/local/lib/bocker-guest/selftest',
                     'usr/local/lib/bocker-guest/agent', 'usr/local/lib/bocker-guest/engine', 'usr/local/lib/bocker-guest/buildkit', 'home/bocker', 'usr/local/bin/buildkitd',
                     'usr/local/bin/buildctl', 'usr/local/bin/rootlesskit', 'usr/share/licenses/youki/LICENSE',
                     'usr/share/licenses/buildkit/LICENSE', 'usr/share/licenses/rootlesskit/LICENSE',
                     'usr/share/licenses/bocker-guest/bocker/README.md', 'usr/share/licenses/bocker-guest/buildctl/README.md']:
            self.assertIn(path, names)
        self.assertTrue(any(n.endswith('/virtio_net.ko.gz') for n in names))
        if arch == 'arm64':
            self.assertEqual((out / 'Image').read_bytes()[56:60], b'ARMd', 'Image is not an uncompressed arm64 kernel')

    def boot(self, arch, disk, *kernel_args):
        tool = 'qemu-system-x86_64' if arch == 'x64' else 'qemu-system-aarch64'
        if not shutil.which(tool):
            self.skipTest(f'{tool} is not installed')
        result = run('sh', BOOT, arch, self.output(arch), disk, *kernel_args, timeout=1200)
        return result.stdout + result.stderr

    def check_boot(self, arch):
        with tempfile.TemporaryDirectory() as tmp:
            disk = Path(tmp) / 'data.img'
            with open(disk, 'wb') as f:
                f.truncate(2 << 30)
            first = self.boot(arch, disk, 'bocker.selftest=1')
            self.assertIn('bocker-guest: ready', first, first[-6000:])
            self.assertIn('bocker-selftest: data disk formatted', first, first[-6000:])
            self.assertIn(f'bocker-selftest: bocker {VERSION}', first, first[-6000:])
            self.assertIn('bocker-selftest: image imported', first, first[-6000:])
            self.assertIn('bocker-selftest: container says hello-from-the-guest', first, first[-6000:])
            self.assertIn('bocker-selftest: memory limit 67108864', first, first[-6000:])
            self.assertIn(f'bocker-selftest: bridge over vsock says bocker {VERSION}', first, first[-6000:])
            self.assertIn('bocker-selftest: bridge exit status 1', first, first[-6000:])
            # The Engine API that init keeps on vsock port 2375, reached the
            # way the host's forwarder reaches it.
            self.assertIn(f'bocker-selftest: engine api forwarded to vsock://1:2375 (Bocker {VERSION}, API 1.47)',
                          first, first[-6000:])
            # The guest's own socket answers too, and a container sees it at
            # a Docker socket mount.
            self.assertIn(f'bocker-selftest: engine socket forwarded to unix:///run/bocker/docker.sock (Bocker {VERSION}, API 1.47)',
                          first, first[-6000:])
            self.assertIn('bocker-selftest: socket mount is a socket', first, first[-6000:])
            # The relay wsl.exe runs for Docker tools under WSL, run here.
            self.assertIn('bocker-selftest: wsl relay says HTTP/1.1 200 OK', first, first[-6000:])
            # BuildKit builds with Bocker's youki on cgroup v2, and Bocker runs
            # the result.
            self.assertIn('bocker-selftest: buildkit says hello-from-buildkit', first, first[-6000:])
            self.assertIn('bocker-selftest: buildkit image says hello-from-buildkit', first, first[-6000:])
            # BuildKit on vsock port 2376, reached the way the host's
            # buildkit serve --forward reaches it, builds a RUN step.
            self.assertIn('bocker-selftest: buildkit forwarded to vsock://1:2376', first, first[-6000:])
            self.assertIn('bocker-selftest: buildkit through vsock says hello-from-buildkit', first, first[-6000:])
            self.assertIn('bocker-selftest: ok', first, first[-6000:])
            second = self.boot(arch, disk, 'bocker.selftest=1')
            self.assertIn('bocker-selftest: image reused', second, second[-6000:])
            self.assertIn('bocker-selftest: ok', second, second[-6000:])

    def test_x64_contents(self):
        self.check_contents('x64')

    def test_x64_boots_and_runs_a_container(self):
        self.check_boot('x64')

    def test_arm64_contents(self):
        self.check_contents('arm64')

    def test_arm64_boots_and_runs_a_container(self):
        self.check_boot('arm64')


if __name__ == '__main__':
    unittest.main()
