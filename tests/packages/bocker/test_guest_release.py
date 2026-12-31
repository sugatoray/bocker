"""Check the VM image release: its assets, and the source bundle for the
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
import shutil
import subprocess
import tarfile
import tempfile
import threading

import pytest
import yaml

ROOT = Path(__file__).resolve().parents[3]
PACKAGE = ROOT / 'src/packages/bocker'
SCRIPT = PACKAGE / 'scripts/guest-release.py'
EXTRA = PACKAGE / 'guest/sources.extra'
WORKFLOW = ROOT / '.github/workflows/bocker-vm-release.yml'
NPM_WORKFLOW = WORKFLOW.with_name('bocker-npm-publish.yml')
VERSION = json.loads((PACKAGE / 'package.json').read_text())['version']
COMMIT_A = 'a' * 40
COMMIT_B = 'b' * 40


def run(*args, env=None):
    environment = {**os.environ, 'NO_PROXY': '127.0.0.1,localhost', 'no_proxy': '127.0.0.1,localhost'}
    environment.update(env or {})
    return subprocess.run(
        ['python3', '-I', str(SCRIPT), *map(str, args)], capture_output=True, text=True, env=environment
    )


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
        threading.Thread(target=self.server.serve_forever, args=(0.01,), daemon=True).start()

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
            top = f'aports-{query["sha"]}-{query["sha"]}-{query["path"].replace("/", "-")}'
            out = io.BytesIO()
            with tarfile.open(fileobj=out, mode='w:gz') as tar:
                for name, data in files.items():
                    info = tarfile.TarInfo(f'{top}/{query["path"]}/{name}')
                    info.size = len(data)
                    info.mtime = 1700000000 + len(self.requests)  # differs per request, as GitLab's does
                    tar.addfile(info, io.BytesIO(data))
            return out.getvalue()
        if path.startswith('/distfiles/'):
            return self.distfiles.get(path[len('/distfiles/') :])
        if path.startswith('/upstream/'):
            return self.upstream.get(path[len('/upstream/') :])
        return None


def apkbuild(name, version, release, sources, checksums, extra=''):
    listed = '\n\t'.join(sources)
    sums = '\n'.join(f'{digest}  {file}' for file, digest in checksums.items())
    return (
        f'pkgname={name}\npkgver={version}\npkgrel={release}\nurl="https://example.org"\n'
        f'arch="all"\nlicense="GPL-2.0-only"\n{extra}'
        f'source="{listed}\n\t"\n\nbuild() {{\n\tmake\n}}\n\nsha512sums="\n{sums}\n"\n'
    ).encode()


class TestList:
    @pytest.fixture(autouse=True)
    def setup(self, tmp_path):
        self.temp = tmp_path

    def test_lists_each_origin_once_with_its_architectures_and_commit(self):
        x64 = rootfs(
            self.temp / 'x64.tar.gz',
            [
                ('busybox', '1.37.0-r21', 'x86_64', 'busybox', COMMIT_A, 'GPL-2.0-only'),
                ('busybox-binsh', '1.37.0-r21', 'x86_64', 'busybox', COMMIT_A, 'GPL-2.0-only'),
                ('musl', '1.2.5-r10', 'x86_64', 'musl', COMMIT_B, 'MIT'),
            ],
        )
        arm64 = rootfs(
            self.temp / 'arm64.tar.gz',
            [
                ('busybox', '1.37.0-r21', 'aarch64', 'busybox', COMMIT_A, 'GPL-2.0-only'),
                ('musl', '1.2.5-r10', 'aarch64', 'musl', COMMIT_B, 'MIT'),
            ],
        )
        out = self.temp / 'sources.json'
        result = run('list', out, x64, arm64)
        assert result.returncode == 0, result.stderr
        listed = json.loads(out.read_text())
        assert listed['alpine'] == '3.22'
        packages = {entry['origin']: entry for entry in listed['packages']}
        assert packages['busybox'] == {
            'origin': 'busybox',
            'version': '1.37.0-r21',
            'commit': COMMIT_A,
            'licenses': ['GPL-2.0-only'],
            'packages': ['busybox', 'busybox-binsh'],
            'arches': ['aarch64', 'x86_64'],
        }
        assert packages['musl']['arches'] == ['aarch64', 'x86_64']
        # Youki in the image links Alpine's libseccomp statically, so its source is listed too.
        assert packages['libseccomp']['version'] == '2.6.2-r0'
        assert packages['libseccomp']['licenses'] == ['LGPL-2.1-or-later']
        assert packages['libseccomp']['arches'] == ['aarch64', 'x86_64']
        assert [entry['origin'] for entry in listed['packages']] == ['busybox', 'libseccomp', 'musl']

    def test_keeps_an_origin_apart_when_architectures_differ_in_version(self):
        x64 = rootfs(self.temp / 'x64.tar.gz', [('zlib', '1.3.1-r2', 'x86_64', 'zlib', COMMIT_A, 'Zlib')])
        arm64 = rootfs(self.temp / 'arm64.tar.gz', [('zlib', '1.3.1-r3', 'aarch64', 'zlib', COMMIT_B, 'Zlib')])
        out = self.temp / 'sources.json'
        result = run('list', out, x64, arm64)
        assert result.returncode == 0, result.stderr
        zlib = [entry for entry in json.loads(out.read_text())['packages'] if entry['origin'] == 'zlib']
        assert [(entry['version'], entry['arches']) for entry in zlib] == [
            ('1.3.1-r2', ['x86_64']),
            ('1.3.1-r3', ['aarch64']),
        ]

    def test_refuses_a_package_without_a_commit(self):
        x64 = rootfs(self.temp / 'x64.tar.gz', [('local', '1-r0', 'x86_64', 'local', None, 'MIT')])
        result = run('list', self.temp / 'sources.json', x64)
        assert result.returncode != 0
        assert "local 1-r0 doesn't record the aports commit it was built from" in result.stderr

    def test_extra_sources_match_the_libseccomp_youki_links(self):
        build = (PACKAGE / 'scripts/build-linux.sh').read_text()
        pinned = set(re.findall(r'libseccomp-(?:static|dev)-([0-9][^ /"]*)\.apk', build))
        lines = [line.split() for line in EXTRA.read_text().splitlines() if line and not line.startswith('#')]
        assert [(line[0], line[1]) for line in lines] == [('libseccomp', version) for version in sorted(pinned)]
        assert re.search(r'^[0-9a-f]{40}$', lines[0][2])


class TestFetch:
    @pytest.fixture(autouse=True)
    def setup(self, tmp_path):
        self.temp = tmp_path
        self.alpine = Alpine()
        self.upstream = f'{self.alpine.url}/upstream'
        yield
        self.alpine.close()

    def sources(self, *entries):
        path = self.temp / 'sources.json'
        path.write_text(json.dumps({'alpine': '3.22', 'packages': list(entries)}))
        return path

    def entry(self, origin, version, commit=COMMIT_A, arches=('x86_64',)):
        return {
            'origin': origin,
            'version': version,
            'commit': commit,
            'licenses': ['GPL-2.0-only'],
            'packages': [origin],
            'arches': list(arches),
        }

    def busybox(self):
        tarball = b'busybox source'
        patch = b'--- a\n+++ b\n'
        config_x86 = b'CONFIG_X86=y\n'
        config_arm = b'CONFIG_ARM=y\n'
        files = {
            'APKBUILD': apkbuild(
                'busybox',
                '1.37.0',
                '21',
                [
                    'https://busybox.net/downloads/busybox-$pkgver.tar.bz2',
                    'fix.patch',
                    'config.$CARCH',
                ],
                {
                    'busybox-1.37.0.tar.bz2': sha512(tarball),
                    'fix.patch': sha512(patch),
                    'config.x86_64': sha512(config_x86),
                    'config.aarch64': sha512(config_arm),
                },
            ),
            'fix.patch': patch,
            'config.x86_64': config_x86,
            'config.aarch64': config_arm,
            'unused.txt': b'kept: the whole aports directory goes in\n',
        }
        self.alpine.archives[(COMMIT_A, 'main/busybox')] = files
        self.alpine.distfiles['busybox-1.37.0.tar.bz2'] = tarball
        return tarball

    def fetch(self, sources, out=None):
        out = out or self.temp / 'bocker-vm-sources.tar'
        return run('fetch', sources, out, env=self.alpine.env()), out

    def members(self, path):
        with tarfile.open(path) as tar:
            return {
                member.name: (member, tar.extractfile(member).read() if member.isfile() else None)
                for member in tar.getmembers()
            }

    def test_bundles_the_packaging_and_distfiles_for_each_origin(self):
        tarball = self.busybox()
        sources = self.sources(self.entry('busybox', '1.37.0-r21', arches=['aarch64', 'x86_64']))
        result, out = self.fetch(sources)
        assert result.returncode == 0, result.stderr
        members = self.members(out)
        base = 'busybox-1.37.0-r21/'
        assert sorted(name for name in members if name.startswith(base) and members[name][1] is not None) == [
            base + 'APKBUILD',
            base + 'busybox-1.37.0.tar.bz2',
            base + 'config.aarch64',
            base + 'config.x86_64',
            base + 'fix.patch',
            base + 'unused.txt',
        ]
        assert members[base + 'busybox-1.37.0.tar.bz2'][1] == tarball
        assert json.loads(members['sources.json'][1])['packages'][0]['origin'] == 'busybox'
        assert 'README' in members
        for member, _ in members.values():
            assert (member.uid, member.gid, member.uname, member.gname) == (0, 0, '', '')
            assert member.mode == (493 if member.isdir() else 420)
        assert list(members) == sorted(members)

    def test_the_bundle_is_reproducible(self):
        self.busybox()
        sources = self.sources(self.entry('busybox', '1.37.0-r21'))
        first, out = self.fetch(sources, self.temp / 'one.tar')
        assert first.returncode == 0, first.stderr
        second, again = self.fetch(sources, self.temp / 'two.tar')
        assert second.returncode == 0, second.stderr
        assert out.read_bytes() == again.read_bytes()

    def test_falls_back_to_community_and_to_the_upstream_url(self):
        tarball = b'nft source'
        self.alpine.archives[(COMMIT_B, 'community/nftables')] = {
            'APKBUILD': apkbuild(
                'nftables',
                '1.1.3',
                '0',
                [
                    f'nftables-$pkgver.tar.xz::{self.upstream}/nft/$pkgver.tar.xz',
                ],
                {'nftables-1.1.3.tar.xz': sha512(tarball)},
            ),
        }
        self.alpine.upstream['nft/1.1.3.tar.xz'] = tarball
        result, out = self.fetch(self.sources(self.entry('nftables', '1.1.3-r0', COMMIT_B)))
        assert result.returncode == 0, result.stderr
        assert self.members(out)['nftables-1.1.3-r0/nftables-1.1.3.tar.xz'][1] == tarball
        assert '/distfiles/nftables-1.1.3.tar.xz' in self.alpine.requests

    def test_refuses_a_distfile_with_another_checksum(self):
        self.busybox()
        self.alpine.distfiles['busybox-1.37.0.tar.bz2'] = b'tampered'
        result, out = self.fetch(self.sources(self.entry('busybox', '1.37.0-r21')))
        assert result.returncode != 0
        assert 'busybox-1.37.0.tar.bz2' in result.stderr
        assert "doesn't match" in result.stderr
        assert not out.exists()

    def test_refuses_packaging_for_another_version(self):
        self.busybox()
        result, _ = self.fetch(self.sources(self.entry('busybox', '1.36.1-r2')))
        assert result.returncode != 0
        assert 'builds busybox 1.37.0-r21, not 1.36.1-r2' in result.stderr

    def test_refuses_an_origin_aports_doesnt_have(self):
        result, _ = self.fetch(self.sources(self.entry('missing', '1-r0')))
        assert result.returncode != 0
        assert f'aports has no main/missing or community/missing at {COMMIT_A}' in result.stderr

    def test_reuses_its_cache(self):
        self.busybox()
        env = self.alpine.env()
        sources = self.sources(self.entry('busybox', '1.37.0-r21'))
        first = run('fetch', sources, self.temp / 'one.tar', env=env)
        assert first.returncode == 0, first.stderr
        self.alpine.requests.clear()
        second = run('fetch', sources, self.temp / 'two.tar', env=env)
        assert second.returncode == 0, second.stderr
        assert self.alpine.requests == []


class TestAssemble:
    @pytest.fixture(autouse=True)
    def setup(self, tmp_path):
        self.temp = tmp_path
        self.dist = self.temp / 'guest'
        self.manifests = {}
        for arch, kernel in [('x64', 'vmlinuz'), ('arm64', 'Image')]:
            out = self.dist / f'linux-{arch}'
            out.mkdir(parents=True)
            files = {
                kernel: f'{arch} kernel'.encode(),
                'initramfs.gz': gzip.compress(b'init'),
                'rootfs.tar.gz': gzip.compress(b'root'),
            }
            for name, data in files.items():
                (out / name).write_bytes(data)
            manifest = {
                'bocker': VERSION,
                'platform': f'linux/{arch}',
                'files': {name: {'sha256': sha256(data), 'size': len(data)} for name, data in files.items()},
            }
            (out / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
            (out / 'SHA256SUMS').write_text(''.join(f'{sha256(d)}  {n}\n' for n, d in sorted(files.items())))
            self.manifests[arch] = (out / 'manifest.json').read_bytes()
        self.bundle = self.temp / 'bocker-vm-sources.tar'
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
        assert result.returncode == 0, result.stderr
        names = sorted(path.name for path in out.iterdir())
        assert names == sorted(
            [
                'SHA256SUMS',
                'bocker-vm-sources.tar',
                'bocker-vm-sources.json',
                'bocker-vm-linux-x64-manifest.json',
                'bocker-vm-linux-x64-SHA256SUMS',
                'bocker-vm-linux-x64-vmlinuz',
                'bocker-vm-linux-x64-initramfs.gz',
                'bocker-vm-linux-x64-rootfs.tar.gz',
                'bocker-vm-linux-arm64-manifest.json',
                'bocker-vm-linux-arm64-SHA256SUMS',
                'bocker-vm-linux-arm64-Image',
                'bocker-vm-linux-arm64-initramfs.gz',
                'bocker-vm-linux-arm64-rootfs.tar.gz',
            ]
        )
        assert (out / 'bocker-vm-linux-arm64-manifest.json').read_bytes() == self.manifests['arm64']
        sums = dict(reversed(line.split('  ')) for line in (out / 'SHA256SUMS').read_text().splitlines())
        assert sorted(sums) == sorted(name for name in names if name != 'SHA256SUMS')
        for name, digest in sums.items():
            assert sha256((out / name).read_bytes()) == digest
        assert f'BOCKER_VM_IMAGE_SHA256_X64={sha256(self.manifests["x64"])}' in result.stdout.splitlines()
        assert f'BOCKER_VM_IMAGE_SHA256_ARM64={sha256(self.manifests["arm64"])}' in result.stdout.splitlines()
        assert f'BOCKER_RELEASE_TAG=bocker-v{VERSION}' in result.stdout.splitlines()

    def test_refuses_a_file_that_doesnt_match_its_manifest(self):
        (self.dist / 'linux-arm64/rootfs.tar.gz').write_bytes(b'changed')
        result, _ = self.assemble()
        assert result.returncode != 0
        assert "linux-arm64/rootfs.tar.gz doesn't match its manifest" in result.stderr

    def test_refuses_an_image_built_for_another_version(self):
        path = self.dist / 'linux-x64/manifest.json'
        manifest = json.loads(path.read_text())
        manifest['bocker'] = '0.0.1'
        path.write_text(json.dumps(manifest))
        result, _ = self.assemble()
        assert result.returncode != 0
        assert f'linux-x64 was built for Bocker 0.0.1, not {VERSION}' in result.stderr

    def test_needs_both_architectures(self):
        for path in (self.dist / 'linux-arm64').iterdir():
            path.unlink()
        (self.dist / 'linux-arm64').rmdir()
        result, _ = self.assemble()
        assert result.returncode != 0
        assert 'linux-arm64 is missing' in result.stderr


class TestWorkflow:
    def test_packs_the_alpine_licences_into_the_guest_packages(self):
        text = WORKFLOW.read_text()
        for arch in ['x64', 'arm64']:
            command = (
                f'python3 -I scripts/licenses.py alpine dist/bocker-vm-sources.tar '
                f'dist/guest/linux-{arch}/licenses/alpine --arch {arch}'
            )
            assert command in text
            assert text.index(command) < text.index('node scripts/stage-vm-package.cjs')
        assert text.index('scripts/licenses.py alpine') > text.index('guest-release.py fetch')

    def test_publishes_only_a_draft_and_only_when_asked(self):
        text = WORKFLOW.read_text()
        assert '  PACKAGE: src/packages/bocker' in text.splitlines()
        assert 'workflow_dispatch:' in text
        # It runs APKBUILDs from aports, so only by hand, never on a push or pull request.
        assert text.split('\non:\n', 1)[1].split('\n')[0] == '  workflow_dispatch:'
        assert 'pull_request' not in text
        assert 'push:' not in text
        assert re.search(r'publish:\n\s+description: .+\n\s+type: boolean\n\s+default: false', text)
        top, publish = text.split('\n  publish:\n', 1)
        assert 'permissions:\n  contents: read' in top
        assert 'contents: write' not in top
        assert "if: github.event_name == 'workflow_dispatch' && inputs.publish" in publish
        assert 'contents: write' in publish
        assert '--draft' in publish
        for step in [
            'build-linux.sh ${{ matrix.arch }}',
            'fetch-buildkit.sh ${{ matrix.arch }}',
            'make vm-images VM_ARCHES=${{ matrix.arch }}',
            'guest-release.py list',
            'guest-release.py fetch',
            'guest-release.py assemble',
        ]:
            assert step in top

    def test_the_draft_release_lists_the_pins_and_the_npm_packages(self, tmp_path):
        steps = yaml.safe_load(WORKFLOW.read_text())['jobs']['publish']['steps']
        checkout = next(step for step in steps if 'actions/checkout' in step.get('uses', ''))
        # The job's token can write to the repository; git doesn't need it.
        assert checkout['with']['persist-credentials'] is False
        # A checkout after the download would delete the assets.
        uses = [step.get('uses', '') for step in steps]
        assert uses.index(checkout['uses']) < next(i for i, use in enumerate(uses) if 'download-artifact' in use)

        version = json.loads((PACKAGE / 'package.json').read_text())['version']
        repo = tmp_path / 'repo'
        shutil.copytree(PACKAGE / 'scripts', repo / 'src/packages/bocker/scripts')
        shutil.copytree(PACKAGE / 'bin', repo / 'src/packages/bocker/bin')
        shutil.copy(PACKAGE / 'package.json', repo / 'src/packages/bocker')
        (repo / 'release').mkdir()
        (repo / 'release/asset').write_text('x')
        (repo / 'release/pins.env').write_text(
            f'BOCKER_RELEASE_TAG=bocker-v{version}\nBOCKER_VM_IMAGE_SHA256_X64=aa\nBOCKER_VM_IMAGE_SHA256_ARM64=bb\n'
        )
        # Stands in for gh: there is no release yet; keep what create gets.
        gh = tmp_path / 'gh'
        gh.write_text(
            '#!/bin/bash\n[ "$2" = create ] || exit 1\nprintf "%s\\n" "$@" > "$OUT/args"\n'
            'while [ $# -gt 0 ]; do [ "$1" = --notes-file ] && cp "$2" "$OUT/notes"; shift; done\n'
            'echo https://github.com/o/r/releases/tag/untagged-1f\n'
        )
        gh.chmod(0o755)
        env = {
            'PATH': f'{tmp_path}:{os.environ["PATH"]}',
            'OUT': str(tmp_path),
            'TAG': f'bocker-v{version}',
            'GITHUB_REPOSITORY': 'o/r',
            'GITHUB_SHA': 'c0ffee',
            'GITHUB_SERVER_URL': 'https://github.com',
            'GITHUB_STEP_SUMMARY': str(tmp_path / 'summary'),
            'PACKAGE': yaml.safe_load(WORKFLOW.read_text())['env']['PACKAGE'],
        }
        script = next(step['run'] for step in steps if 'gh release create' in step.get('run', ''))
        result = subprocess.run(['bash', '-e', '-c', script], cwd=repo, env=env, capture_output=True, text=True)
        assert result.returncode == 0, result.stderr
        notes = (tmp_path / 'notes').read_text()
        assert 'BOCKER_VM_IMAGE_SHA256_X64=aa\nBOCKER_VM_IMAGE_SHA256_ARM64=bb\n```\n\n## npm packages\n' in notes
        assert f'(https://www.npmjs.com/package/@bocker/linux-x64/v/{version})' in notes
        args = (tmp_path / 'args').read_text().splitlines()
        assert '--draft' in args
        assert args[-1] == './asset', 'only the assets are uploaded'
        # The run's summary links to the draft, and to its address once published.
        summary = (tmp_path / 'summary').read_text()
        assert summary.startswith('### Draft release\n')
        assert f'[Bocker VM images {version}](https://github.com/o/r/releases/tag/untagged-1f)' in summary
        assert f'https://github.com/o/r/releases/tag/bocker-v{version}\n' in summary
        assert 'untagged-1f' in result.stdout, 'the log still shows the address'

    def test_builds_and_boots_each_architecture_in_its_own_job(self):
        jobs = yaml.safe_load(WORKFLOW.read_text())['jobs']
        assert jobs['build']['strategy']['matrix'] == {'arch': ['x64', 'arm64']}
        # The emulated arm64 boot is the slowest step of a release, so two jobs
        # share its checks. Together they must run every part.
        parts = {}
        for entry in jobs['boot']['strategy']['matrix']['include']:
            parts.setdefault(entry['arch'], []).append(entry['checks'])
        selftest = (PACKAGE / 'guest/selftest').read_text()
        assert parts == {'x64': ['all'], 'arm64': re.findall(r'^if wants (\w+); then$', selftest, re.M)}
        assert jobs['boot']['needs'] == 'build'
        boot = [step for step in jobs['boot']['steps'] if 'test_guest_image.py' in step.get('run', '')]
        assert [step['env']['BOCKER_VM_IMAGE_BUILD'] for step in boot] == ['${{ matrix.arch }}']
        assert [step['env']['BOCKER_VM_IMAGE_CHECKS'] for step in boot] == ['${{ matrix.checks }}']
        # The sources and licences are collected while the images boot.
        assert jobs['assemble']['needs'] == 'build'

    def test_nothing_is_published_from_a_run_whose_images_did_not_boot(self):
        jobs = yaml.safe_load(WORKFLOW.read_text())['jobs']
        assert set(jobs['publish']['needs']) == {'boot', 'assemble'}
        # The assets of a run are uploaded before its boot tests end, so
        # publishing to npm first checks that the whole run succeeded.
        npm = yaml.safe_load(NPM_WORKFLOW.read_text())['jobs']['linux']['steps']
        runs = [step.get('run', '') for step in npm]
        check = next(i for i, run in enumerate(runs) if 'actions/runs/$VM_RUN_ID' in run)
        download = next(i for i, step in enumerate(npm) if 'download-artifact' in step.get('uses', ''))
        assert check < download

    @pytest.mark.parametrize(
        'path, conclusion, accepted',
        [
            ('.github/workflows/bocker-vm-release.yml', 'success', True),
            ('.github/workflows/bocker-vm-release.yml', 'failure', False),
            ('.github/workflows/bocker-vm-release.yml', None, False),
            ('.github/workflows/bocker-desktop.yml', 'success', False),
        ],
    )
    def test_npm_publishing_accepts_only_a_successful_vm_release_run(self, tmp_path, path, conclusion, accepted):
        npm = yaml.safe_load(NPM_WORKFLOW.read_text())['jobs']['linux']['steps']
        script = next(step['run'] for step in npm if 'actions/runs/$VM_RUN_ID' in step.get('run', ''))
        # Stands in for gh: applies the real --jq filter with jq.
        gh = tmp_path / 'gh'
        gh.write_text('#!/bin/sh\n[ "$1 $2 $3" = "api repos/o/r/actions/runs/7 --jq" ] || exit 9\necho "$RUN" | jq -r "$4"\n')
        gh.chmod(0o755)
        env = {
            'PATH': f'{tmp_path}:{os.environ["PATH"]}',
            'RUN': json.dumps({'path': path, 'conclusion': conclusion}),
            'GITHUB_REPOSITORY': 'o/r',
            'VM_RUN_ID': '7',
        }
        result = subprocess.run(['bash', '-e', '-c', script], env=env, capture_output=True, text=True)
        assert (result.returncode == 0) == accepted, result.stderr
        if not accepted:
            assert 'successful' in result.stderr

    @pytest.mark.parametrize('public', [True, False])
    def test_the_npm_run_summary_names_the_vm_run_and_the_github_release(self, tmp_path, public):
        steps = yaml.safe_load(NPM_WORKFLOW.read_text())['jobs']['linux']['steps']
        runs = [step.get('run', '') for step in steps]
        index = next(i for i, run in enumerate(runs) if 'GITHUB_STEP_SUMMARY' in run)
        # Only a run that passed the checks is shown as the source of the images.
        assert index > next(i for i, run in enumerate(runs) if 'BOCKER_RELEASE_TAG' in run)
        assert index < next(i for i, run in enumerate(runs) if 'build-linux.sh' in run), 'shown before the slow builds'
        assert steps[index]['env']['INPUTS'] == '${{ toJSON(inputs) }}', 'every input, also one added later'

        (tmp_path / 'package.json').write_text('{"version": "9.8.7"}')
        # Stands in for gh: GitHub answers 404 for a draft release.
        gh = tmp_path / 'gh'
        gh.write_text(f'#!/bin/sh\n[ "$2" = repos/o/r/releases/tags/bocker-v9.8.7 ] || exit 9\nexit {0 if public else 1}\n')
        gh.chmod(0o755)
        env = {
            'PATH': f'{tmp_path}:{os.environ["PATH"]}',
            'VM_RUN_ID': '7',
            'INPUTS': json.dumps({'mode': 'stage', 'new': True, 'tag': 'latest', 'vm_run_id': '7'}, indent=2),
            'GITHUB_REPOSITORY': 'o/r',
            'GITHUB_SERVER_URL': 'https://github.com',
            'GITHUB_STEP_SUMMARY': str(tmp_path / 'summary'),
        }
        result = subprocess.run(['bash', '-e', '-c', runs[index]], cwd=tmp_path, env=env, capture_output=True, text=True)
        assert result.returncode == 0, result.stderr
        summary = (tmp_path / 'summary').read_text()
        assert '| Version | 9.8.7 |' in summary
        rows = '| `mode` | `stage` |\n| `new` | `true` |\n| `tag` | `latest` |\n| `vm_run_id` | `7` |\n'
        assert f'| Input | Value |\n| --- | --- |\n{rows}' in summary
        assert '| VM image release run | [7](https://github.com/o/r/actions/runs/7) |' in summary
        assert '| GitHub release | [bocker-v9.8.7](https://github.com/o/r/releases/tag/bocker-v9.8.7)' in summary
        assert ('not public yet' in summary) != public

    def test_the_vm_run_summary_shows_the_run_id_and_the_inputs(self, tmp_path):
        jobs = yaml.safe_load(WORKFLOW.read_text())['jobs']
        # This job runs with and without `publish`.
        assert 'if' not in jobs['assemble']
        step = next(step for step in jobs['assemble']['steps'] if 'vm_run_id' in step.get('run', ''))
        assert step['env'] == {'INPUTS': '${{ toJSON(inputs) }}'}, 'every input, also one added later'
        env = {
            'PATH': os.environ['PATH'],
            'INPUTS': json.dumps({'new': 'x', 'publish': True}, indent=2),
            'GITHUB_RUN_ID': '52266621585',
            'GITHUB_REPOSITORY': 'o/r',
            'GITHUB_SERVER_URL': 'https://github.com',
            'GITHUB_STEP_SUMMARY': str(tmp_path / 'summary'),
        }
        result = subprocess.run(['bash', '-e', '-c', step['run']], cwd=tmp_path, env=env, capture_output=True, text=True)
        assert result.returncode == 0, result.stderr
        summary = (tmp_path / 'summary').read_text()
        # Alone in a code block, which GitHub shows with a copy button.
        assert '\n```text\n52266621585\n```\n' in summary
        assert '(https://github.com/o/r/actions/workflows/bocker-npm-publish.yml)' in summary
        assert '| Input | Value |\n| --- | --- |\n| `new` | `x` |\n| `publish` | `true` |\n' in summary
