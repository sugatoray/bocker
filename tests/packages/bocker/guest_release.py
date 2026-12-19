"""Check the guest image release: its assets, and the source bundle for the
Alpine packages in it, which the GPL and LGPL require alongside the binaries.

These tests need no network: a local HTTP server stands in for Alpine's
aports archive API, its distfiles mirror and an upstream download site.
"""
import gzip
import hashlib
import http.server
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
import threading
import unittest

ROOT = Path(__file__).resolve().parents[3]
PACKAGE = ROOT / 'src/packages/bocker'
SCRIPT = PACKAGE / 'scripts/guest-release.py'
EXTRA = PACKAGE / 'guest/sources.extra'
WORKFLOW = ROOT / '.github/workflows/bocker-guest-release.yml'
VERSION = json.loads((PACKAGE / 'package.json').read_text())['version']
COMMIT_A = 'a' * 40
COMMIT_B = 'b' * 40


def run(*args, env=None):
    environment = {**os.environ, 'NO_PROXY': '127.0.0.1,localhost', 'no_proxy': '127.0.0.1,localhost'}
    environment.update(env or {})
    return subprocess.run(['python3', '-I', str(SCRIPT), *map(str, args)], capture_output=True, text=True, env=environment)


def installed_db(packages):
    """An apk installed database: one block per (name, version, arch, origin, commit, licence)."""
    blocks = []
    for name, version, arch, origin, commit, licence in packages:
        lines = [f'P:{name}', f'V:{version}', f'A:{arch}', f'L:{licence}', f'o:{origin}']
        if commit:
            lines.append(f'c:{commit}')
        blocks.append('\n'.join(['C:Q1abc='] + lines + ['F:usr/bin', 'R:thing']))
    return '\n\n'.join(blocks) + '\n\n'


def rootfs(path, packages):
    data = installed_db(packages).encode()
    with tarfile.open(path, 'w:gz') as tar:
        info = tarfile.TarInfo('lib/apk/db/installed')
        info.size = len(data)
        tar.addfile(info, io.BytesIO(data))
    return path


def sha512(data):
    return hashlib.sha512(data).hexdigest()


def sha256(data):
    return hashlib.sha256(data).hexdigest()


class Alpine:
    """A local stand-in for the aports archive API, the distfiles mirror and upstream."""

    def __init__(self):
        self.archives = {}  # (commit, 'main/origin') -> {name: bytes}
        self.distfiles = {}
        self.upstream = {}
        self.requests = []
        alpine = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                alpine.requests.append(self.path)
                body = alpine.answer(self.path)
                if body is None:
                    self.send_response(404)
                    self.end_headers()
                    return
                self.send_response(200)
                self.send_header('Content-Length', str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *args):
                pass

        self.server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        self.url = f'http://127.0.0.1:{self.server.server_address[1]}'
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()

    def env(self):
        return {
            'BOCKER_APORTS_URL': f'{self.url}/api/archive.tar.gz',
            'BOCKER_DISTFILES_URL': f'{self.url}/distfiles/',
            'BOCKER_SOURCES_CACHE_PATH': tempfile.mkdtemp(prefix='bocker-sources-cache-'),
        }

    def answer(self, path):
        if path.startswith('/api/archive.tar.gz?'):
            query = dict(part.split('=', 1) for part in path.split('?', 1)[1].split('&'))
            files = self.archives.get((query['sha'], query['path']))
            if files is None:
                return None
            top = f"aports-{query['sha']}-{query['sha']}-{query['path'].replace('/', '-')}"
            out = io.BytesIO()
            with tarfile.open(fileobj=out, mode='w:gz') as tar:
                for name, data in files.items():
                    info = tarfile.TarInfo(f"{top}/{query['path']}/{name}")
                    info.size = len(data)
                    info.mtime = 1700000000 + len(self.requests)  # differs per request, as GitLab's does
                    tar.addfile(info, io.BytesIO(data))
            return out.getvalue()
        if path.startswith('/distfiles/'):
            return self.distfiles.get(path[len('/distfiles/'):])
        if path.startswith('/upstream/'):
            return self.upstream.get(path[len('/upstream/'):])
        return None


def apkbuild(name, version, release, sources, checksums, extra=''):
    listed = '\n\t'.join(sources)
    sums = '\n'.join(f'{digest}  {file}' for file, digest in checksums.items())
    return (f'pkgname={name}\npkgver={version}\npkgrel={release}\nurl="https://example.org"\n'
            f'arch="all"\nlicense="GPL-2.0-only"\n{extra}'
            f'source="{listed}\n\t"\n\nbuild() {{\n\tmake\n}}\n\nsha512sums="\n{sums}\n"\n').encode()


class ListTest(unittest.TestCase):
    def setUp(self):
        self.temp = Path(tempfile.mkdtemp(prefix='bocker-release-'))

    def test_lists_each_origin_once_with_its_architectures_and_commit(self):
        x64 = rootfs(self.temp / 'x64.tar.gz', [
            ('busybox', '1.37.0-r21', 'x86_64', 'busybox', COMMIT_A, 'GPL-2.0-only'),
            ('busybox-binsh', '1.37.0-r21', 'x86_64', 'busybox', COMMIT_A, 'GPL-2.0-only'),
            ('musl', '1.2.5-r10', 'x86_64', 'musl', COMMIT_B, 'MIT'),
        ])
        arm64 = rootfs(self.temp / 'arm64.tar.gz', [
            ('busybox', '1.37.0-r21', 'aarch64', 'busybox', COMMIT_A, 'GPL-2.0-only'),
            ('musl', '1.2.5-r10', 'aarch64', 'musl', COMMIT_B, 'MIT'),
        ])
        out = self.temp / 'sources.json'
        result = run('list', out, x64, arm64)
        self.assertEqual(result.returncode, 0, result.stderr)
        listed = json.loads(out.read_text())
        self.assertEqual(listed['alpine'], '3.22')
        packages = {entry['origin']: entry for entry in listed['packages']}
        self.assertEqual(packages['busybox'], {
            'origin': 'busybox', 'version': '1.37.0-r21', 'commit': COMMIT_A,
            'licenses': ['GPL-2.0-only'], 'packages': ['busybox', 'busybox-binsh'],
            'arches': ['aarch64', 'x86_64'],
        })
        self.assertEqual(packages['musl']['arches'], ['aarch64', 'x86_64'])
        # Youki in the image links Alpine's libseccomp statically, so its source is listed too.
        self.assertEqual(packages['libseccomp']['version'], '2.6.2-r0')
        self.assertEqual(packages['libseccomp']['licenses'], ['LGPL-2.1-or-later'])
        self.assertEqual(packages['libseccomp']['arches'], ['aarch64', 'x86_64'])
        self.assertEqual([entry['origin'] for entry in listed['packages']], ['busybox', 'libseccomp', 'musl'])

    def test_keeps_an_origin_apart_when_architectures_differ_in_version(self):
        x64 = rootfs(self.temp / 'x64.tar.gz', [('zlib', '1.3.1-r2', 'x86_64', 'zlib', COMMIT_A, 'Zlib')])
        arm64 = rootfs(self.temp / 'arm64.tar.gz', [('zlib', '1.3.1-r3', 'aarch64', 'zlib', COMMIT_B, 'Zlib')])
        out = self.temp / 'sources.json'
        result = run('list', out, x64, arm64)
        self.assertEqual(result.returncode, 0, result.stderr)
        zlib = [entry for entry in json.loads(out.read_text())['packages'] if entry['origin'] == 'zlib']
        self.assertEqual([(entry['version'], entry['arches']) for entry in zlib],
                         [('1.3.1-r2', ['x86_64']), ('1.3.1-r3', ['aarch64'])])

    def test_refuses_a_package_without_a_commit(self):
        x64 = rootfs(self.temp / 'x64.tar.gz', [('local', '1-r0', 'x86_64', 'local', None, 'MIT')])
        result = run('list', self.temp / 'sources.json', x64)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("local 1-r0 doesn't record the aports commit it was built from", result.stderr)

    def test_extra_sources_match_the_libseccomp_youki_links(self):
        build = (PACKAGE / 'scripts/build-linux.sh').read_text()
        pinned = set(re.findall(r'libseccomp-(?:static|dev)-([0-9][^ /"]*)\.apk', build))
        lines = [line.split() for line in EXTRA.read_text().splitlines() if line and not line.startswith('#')]
        self.assertEqual([(line[0], line[1]) for line in lines], [('libseccomp', version) for version in sorted(pinned)])
        self.assertRegex(lines[0][2], r'^[0-9a-f]{40}$')


class FetchTest(unittest.TestCase):
    def setUp(self):
        self.temp = Path(tempfile.mkdtemp(prefix='bocker-release-'))
        self.alpine = Alpine()
        self.addCleanup(self.alpine.close)
        self.upstream = f'{self.alpine.url}/upstream'

    def sources(self, *entries):
        path = self.temp / 'sources.json'
        path.write_text(json.dumps({'alpine': '3.22', 'packages': list(entries)}))
        return path

    def entry(self, origin, version, commit=COMMIT_A, arches=('x86_64',)):
        return {'origin': origin, 'version': version, 'commit': commit, 'licenses': ['GPL-2.0-only'],
                'packages': [origin], 'arches': list(arches)}

    def busybox(self):
        tarball = b'busybox source'
        patch = b'--- a\n+++ b\n'
        config_x86 = b'CONFIG_X86=y\n'
        config_arm = b'CONFIG_ARM=y\n'
        files = {
            'APKBUILD': apkbuild('busybox', '1.37.0', '21', [
                'https://busybox.net/downloads/busybox-$pkgver.tar.bz2',
                'fix.patch',
                'config.$CARCH',
            ], {
                'busybox-1.37.0.tar.bz2': sha512(tarball),
                'fix.patch': sha512(patch),
                'config.x86_64': sha512(config_x86),
                'config.aarch64': sha512(config_arm),
            }),
            'fix.patch': patch,
            'config.x86_64': config_x86,
            'config.aarch64': config_arm,
            'unused.txt': b'kept: the whole aports directory goes in\n',
        }
        self.alpine.archives[(COMMIT_A, 'main/busybox')] = files
        self.alpine.distfiles['busybox-1.37.0.tar.bz2'] = tarball
        return tarball

    def fetch(self, sources, out=None):
        out = out or self.temp / 'bocker-guest-sources.tar'
        return run('fetch', sources, out, env=self.alpine.env()), out

    def members(self, path):
        with tarfile.open(path) as tar:
            return {member.name: (member, tar.extractfile(member).read() if member.isfile() else None)
                    for member in tar.getmembers()}

    def test_bundles_the_packaging_and_distfiles_for_each_origin(self):
        tarball = self.busybox()
        sources = self.sources(self.entry('busybox', '1.37.0-r21', arches=['aarch64', 'x86_64']))
        result, out = self.fetch(sources)
        self.assertEqual(result.returncode, 0, result.stderr)
        members = self.members(out)
        base = 'busybox-1.37.0-r21/'
        self.assertEqual(sorted(name for name in members if name.startswith(base) and members[name][1] is not None), [
            base + 'APKBUILD', base + 'busybox-1.37.0.tar.bz2', base + 'config.aarch64',
            base + 'config.x86_64', base + 'fix.patch', base + 'unused.txt',
        ])
        self.assertEqual(members[base + 'busybox-1.37.0.tar.bz2'][1], tarball)
        self.assertEqual(json.loads(members['sources.json'][1])['packages'][0]['origin'], 'busybox')
        self.assertIn('README', members)
        for member, _ in members.values():
            self.assertEqual((member.uid, member.gid, member.uname, member.gname), (0, 0, '', ''))
            self.assertEqual(member.mode, 0o755 if member.isdir() else 0o644)
        self.assertEqual(list(members), sorted(members))

    def test_the_bundle_is_reproducible(self):
        self.busybox()
        sources = self.sources(self.entry('busybox', '1.37.0-r21'))
        first, out = self.fetch(sources, self.temp / 'one.tar')
        self.assertEqual(first.returncode, 0, first.stderr)
        second, again = self.fetch(sources, self.temp / 'two.tar')
        self.assertEqual(second.returncode, 0, second.stderr)
        self.assertEqual(out.read_bytes(), again.read_bytes())

    def test_falls_back_to_community_and_to_the_upstream_url(self):
        tarball = b'nft source'
        self.alpine.archives[(COMMIT_B, 'community/nftables')] = {
            'APKBUILD': apkbuild('nftables', '1.1.3', '0', [
                f'nftables-$pkgver.tar.xz::{self.upstream}/nft/$pkgver.tar.xz',
            ], {'nftables-1.1.3.tar.xz': sha512(tarball)}),
        }
        self.alpine.upstream['nft/1.1.3.tar.xz'] = tarball
        result, out = self.fetch(self.sources(self.entry('nftables', '1.1.3-r0', COMMIT_B)))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.members(out)['nftables-1.1.3-r0/nftables-1.1.3.tar.xz'][1], tarball)
        self.assertIn('/distfiles/nftables-1.1.3.tar.xz', self.alpine.requests)

    def test_refuses_a_distfile_with_another_checksum(self):
        self.busybox()
        self.alpine.distfiles['busybox-1.37.0.tar.bz2'] = b'tampered'
        result, out = self.fetch(self.sources(self.entry('busybox', '1.37.0-r21')))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('busybox-1.37.0.tar.bz2', result.stderr)
        self.assertIn("doesn't match", result.stderr)
        self.assertFalse(out.exists())

    def test_refuses_packaging_for_another_version(self):
        self.busybox()
        result, _ = self.fetch(self.sources(self.entry('busybox', '1.36.1-r2')))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('builds busybox 1.37.0-r21, not 1.36.1-r2', result.stderr)

    def test_refuses_an_origin_aports_doesnt_have(self):
        result, _ = self.fetch(self.sources(self.entry('missing', '1-r0')))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(f'aports has no main/missing or community/missing at {COMMIT_A}', result.stderr)

    def test_reuses_its_cache(self):
        self.busybox()
        env = self.alpine.env()
        sources = self.sources(self.entry('busybox', '1.37.0-r21'))
        first = run('fetch', sources, self.temp / 'one.tar', env=env)
        self.assertEqual(first.returncode, 0, first.stderr)
        self.alpine.requests.clear()
        second = run('fetch', sources, self.temp / 'two.tar', env=env)
        self.assertEqual(second.returncode, 0, second.stderr)
        self.assertEqual(self.alpine.requests, [])


class AssembleTest(unittest.TestCase):
    def setUp(self):
        self.temp = Path(tempfile.mkdtemp(prefix='bocker-release-'))
        self.dist = self.temp / 'guest'
        self.manifests = {}
        for arch, kernel in [('x64', 'vmlinuz'), ('arm64', 'Image')]:
            out = self.dist / f'linux-{arch}'
            out.mkdir(parents=True)
            files = {kernel: f'{arch} kernel'.encode(), 'initramfs.gz': gzip.compress(b'init'),
                     'rootfs.tar.gz': gzip.compress(b'root')}
            for name, data in files.items():
                (out / name).write_bytes(data)
            manifest = {'bocker': VERSION, 'platform': f'linux/{arch}',
                        'files': {name: {'sha256': sha256(data), 'size': len(data)} for name, data in files.items()}}
            (out / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
            (out / 'SHA256SUMS').write_text(''.join(f'{sha256(d)}  {n}\n' for n, d in sorted(files.items())))
            self.manifests[arch] = (out / 'manifest.json').read_bytes()
        self.bundle = self.temp / 'bocker-guest-sources.tar'
        with tarfile.open(self.bundle, 'w') as tar:
            data = json.dumps({'alpine': '3.22', 'packages': []}).encode()
            info = tarfile.TarInfo('sources.json')
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))

    def assemble(self):
        out = self.temp / 'release'
        return run('assemble', self.dist, self.bundle, out), out

    def test_names_assets_for_the_release_and_prints_the_pins(self):
        result, out = self.assemble()
        self.assertEqual(result.returncode, 0, result.stderr)
        names = sorted(path.name for path in out.iterdir())
        self.assertEqual(names, sorted([
            'SHA256SUMS', 'bocker-guest-sources.tar', 'bocker-guest-sources.json',
            'bocker-guest-linux-x64-manifest.json', 'bocker-guest-linux-x64-SHA256SUMS',
            'bocker-guest-linux-x64-vmlinuz', 'bocker-guest-linux-x64-initramfs.gz', 'bocker-guest-linux-x64-rootfs.tar.gz',
            'bocker-guest-linux-arm64-manifest.json', 'bocker-guest-linux-arm64-SHA256SUMS',
            'bocker-guest-linux-arm64-Image', 'bocker-guest-linux-arm64-initramfs.gz', 'bocker-guest-linux-arm64-rootfs.tar.gz',
        ]))
        self.assertEqual((out / 'bocker-guest-linux-arm64-manifest.json').read_bytes(), self.manifests['arm64'])
        sums = dict(reversed(line.split('  ')) for line in (out / 'SHA256SUMS').read_text().splitlines())
        self.assertEqual(sorted(sums), sorted(name for name in names if name != 'SHA256SUMS'))
        for name, digest in sums.items():
            self.assertEqual(sha256((out / name).read_bytes()), digest)
        self.assertIn(f'BOCKER_GUEST_IMAGE_SHA256_X64={sha256(self.manifests["x64"])}', result.stdout.splitlines())
        self.assertIn(f'BOCKER_GUEST_IMAGE_SHA256_ARM64={sha256(self.manifests["arm64"])}', result.stdout.splitlines())
        self.assertIn(f'BOCKER_RELEASE_TAG=bocker-v{VERSION}', result.stdout.splitlines())

    def test_refuses_a_file_that_doesnt_match_its_manifest(self):
        (self.dist / 'linux-arm64/rootfs.tar.gz').write_bytes(b'changed')
        result, _ = self.assemble()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("linux-arm64/rootfs.tar.gz doesn't match its manifest", result.stderr)

    def test_refuses_an_image_built_for_another_version(self):
        path = self.dist / 'linux-x64/manifest.json'
        manifest = json.loads(path.read_text())
        manifest['bocker'] = '0.0.1'
        path.write_text(json.dumps(manifest))
        result, _ = self.assemble()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(f'linux-x64 was built for Bocker 0.0.1, not {VERSION}', result.stderr)

    def test_needs_both_architectures(self):
        for path in (self.dist / 'linux-arm64').iterdir():
            path.unlink()
        (self.dist / 'linux-arm64').rmdir()
        result, _ = self.assemble()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('linux-arm64 is missing', result.stderr)


class WorkflowTest(unittest.TestCase):
    def test_packs_the_alpine_licences_into_the_guest_packages(self):
        text = WORKFLOW.read_text()
        for arch in ['x64', 'arm64']:
            command = (f'python3 -I scripts/licenses.py alpine dist/bocker-guest-sources.tar '
                       f'dist/guest/linux-{arch}/licenses/alpine --arch {arch}')
            self.assertIn(command, text)
            self.assertLess(text.index(command), text.index('node scripts/stage-guest-package.cjs'))
        self.assertGreater(text.index('scripts/licenses.py alpine'), text.index('guest-release.py fetch'))

    def test_publishes_only_a_draft_and_only_when_asked(self):
        text = WORKFLOW.read_text()
        self.assertIn('  PACKAGE: src/packages/bocker', text.splitlines())
        self.assertIn('workflow_dispatch:', text)
        # It runs APKBUILDs from aports, so only by hand, never on a push or pull request.
        self.assertEqual(text.split('\non:\n', 1)[1].split('\n')[0], '  workflow_dispatch:')
        self.assertNotIn('pull_request', text)
        self.assertNotIn('push:', text)
        self.assertRegex(text, r'publish:\n\s+description: .+\n\s+type: boolean\n\s+default: false')
        top, publish = text.split('\n  publish:\n', 1)
        self.assertIn('permissions:\n  contents: read', top)
        self.assertNotIn('contents: write', top)
        self.assertIn("if: github.event_name == 'workflow_dispatch' && inputs.publish", publish)
        self.assertIn('contents: write', publish)
        self.assertIn('--draft', publish)
        # The build boots both images before anything is assembled.
        self.assertIn('BOCKER_GUEST_IMAGE_BUILD: x64 arm64', top)
        for step in ['build-linux.sh x64', 'build-linux.sh arm64', 'fetch-buildkit.sh x64', 'fetch-buildkit.sh arm64',
                     'build-guest.sh x64', 'build-guest.sh arm64', 'guest-release.py list', 'guest-release.py fetch',
                     'guest-release.py assemble']:
            self.assertIn(step, top)


if __name__ == '__main__':
    unittest.main()
