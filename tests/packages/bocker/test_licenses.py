"""Check scripts/licenses.py, which downloads the licence texts of everything
compiled into a Bocker binary or installed in its VM image.

These tests need no network: a local HTTP server stands in for the SPDX
licence list, the Go module proxy and the Go and Rust source repositories,
and stand-in cargo and rustc commands describe a crate graph.
Run with: uv run pytest tests/packages/bocker/test_licenses.py
"""

import base64
import hashlib
import http.server
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import threading
import zipfile

import pytest

ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / 'src/packages/bocker/scripts/licenses.py'
RUST_COMMIT = 'c' * 40


class Server:
    """Serves {path: bytes} and records the paths asked for. failures[path] = n
    answers the first n requests for path with 503."""

    def __init__(self, files):
        self.files = files
        self.requests = []
        self.failures = {}
        owner = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                owner.requests.append(self.path)
                if owner.failures.get(self.path, 0) > 0:
                    owner.failures[self.path] -= 1
                    self.send_response(503)
                    self.end_headers()
                    return
                body = owner.files.get(self.path)
                self.send_response(200 if body is not None else 404)
                self.end_headers()
                if body is not None:
                    self.wfile.write(body)

            def log_message(self, *args):
                pass

        self.httpd = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        threading.Thread(target=self.httpd.serve_forever, args=(0.01,), daemon=True).start()
        self.url = f'http://127.0.0.1:{self.httpd.server_address[1]}'

    def close(self):
        self.httpd.shutdown()
        self.httpd.server_close()


class Case:
    @pytest.fixture(autouse=True)
    def setup(self, tmp_path):
        self.tmp = tmp_path
        self.server = Server(
            {
                '/spdx/MIT.txt': b'MIT licence text\n',
                '/spdx/Apache-2.0.txt': b'Apache licence text\n',
                '/spdx/GPL-2.0-or-later.txt': b'GPL text\n',
                '/spdx/Classpath-exception-2.0.txt': b'exception text\n',
                f'/rust/{RUST_COMMIT}/LICENSE-MIT': b'rust MIT\n',
                f'/rust/{RUST_COMMIT}/LICENSE-APACHE': b'rust Apache\n',
                f'/rust/{RUST_COMMIT}/COPYRIGHT': b'rust copyright\n',
                '/go/go1.24.3/LICENSE': b'Go BSD\n',
            }
        )
        yield
        self.server.close()

    def run_script(self, *args):
        env = {
            **os.environ,
            'NO_PROXY': '127.0.0.1',
            'no_proxy': '127.0.0.1',
            'BOCKER_SPDX_URL': f'{self.server.url}/spdx/',
            'BOCKER_RUST_SOURCE_URL': f'{self.server.url}/rust/',
            'BOCKER_GO_SOURCE_URL': f'{self.server.url}/go/',
            'BOCKER_GOPROXY': f'{self.server.url}/proxy',
            'BOCKER_LICENSES_CACHE_PATH': str(self.tmp / 'cache'),
            **getattr(self, 'env', {}),
        }
        return subprocess.run(
            [sys.executable, '-I', str(SCRIPT), *map(str, args)], capture_output=True, text=True, env=env
        )

    def index(self, out):
        return (out / 'README.md').read_text()


# --- rust -------------------------------------------------------------------


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    return path


class TestRust(Case):
    """Crates linked into a binary, from cargo metadata for its target."""

    def crate(
        self,
        name,
        version,
        license,
        files=(),
        source='registry+https://github.com/rust-lang/crates.io-index',
        kind='lib',
        root=None,
    ):
        directory = root or self.tmp / 'registry' / f'{name}-{version}'
        write(directory / 'Cargo.toml', f'[package]\nname = "{name}"\n')
        write(directory / 'src/lib.rs', '')
        for file in files:
            write(directory / file, f'{file} of {name}\n')
        return {
            'name': name,
            'version': version,
            'id': f'{name} {version}',
            'license': license,
            'license_file': None,
            'source': source,
            'manifest_path': str(directory / 'Cargo.toml'),
            'repository': f'https://github.com/example/{name}',
            'targets': [{'kind': [kind]}],
        }

    def metadata(self, packages, edges, root):
        nodes = []
        for package in packages:
            deps = [
                {'pkg': f'{to} {version}', 'dep_kinds': [{'kind': kind, 'target': None}]}
                for (frm, to, version, kind) in edges
                if frm == package['name']
            ]
            nodes.append({'id': package['id'], 'deps': deps})
        return {
            'packages': packages,
            'workspace_root': str(self.tmp / 'workspace'),
            'resolve': {'root': root, 'nodes': nodes},
        }

    def fake_tools(self, metadata):
        meta = write(self.tmp / 'metadata.json', json.dumps(metadata))
        cargo = write(self.tmp / 'bin/cargo', f'#!/bin/sh\necho "$@" > "$(dirname "$0")/cargo-args"\ncat {meta}\n')
        rustc = write(
            self.tmp / 'bin/rustc',
            f'#!/bin/sh\necho "rustc 1.99.0 ({RUST_COMMIT[:9]} 2026-01-01)"\n'
            f'echo "binary: rustc"\necho "commit-hash: {RUST_COMMIT}"\n',
        )
        cargo.chmod(0o755)
        rustc.chmod(0o755)
        self.env = {'CARGO': str(cargo), 'RUSTC': str(rustc)}

    def graph(self):
        workspace = self.tmp / 'workspace'
        write(workspace / 'LICENSE', 'workspace licence\n')
        app = self.crate('app', '1.0.0', 'Apache-2.0', source=None, root=workspace / 'app')
        member = self.crate('member', '1.0.0', 'Apache-2.0', source=None, root=workspace / 'member')
        dual = self.crate('dual', '1.2.3', 'MIT OR Apache-2.0', files=['LICENSE-MIT', 'LICENSE-APACHE', 'license.rs'])
        bare = self.crate('bare', '0.1.0', 'MIT/Apache-2.0')
        deep = self.crate('deep', '2.0.0', 'MIT', files=['COPYING'])
        macro = self.crate('macro', '1.0.0', 'MIT', files=['LICENSE'], kind='proc-macro')
        builder = self.crate('builder', '1.0.0', 'MIT', files=['LICENSE'])
        tester = self.crate('tester', '1.0.0', 'MIT', files=['LICENSE'])
        edges = [
            ('app', 'member', '1.0.0', None),
            ('app', 'dual', '1.2.3', None),
            ('app', 'bare', '0.1.0', None),
            ('app', 'macro', '1.0.0', None),
            ('app', 'builder', '1.0.0', 'build'),
            ('app', 'tester', '1.0.0', 'dev'),
            ('dual', 'deep', '2.0.0', None),
            ('macro', 'builder', '1.0.0', None),
        ]
        packages = [app, member, dual, bare, deep, macro, builder, tester]
        self.fake_tools(self.metadata(packages, edges, 'app 1.0.0'))

    def test_collects_the_licence_files_of_each_linked_crate(self):
        self.graph()
        out = self.tmp / 'out'
        result = self.run_script(
            'rust',
            self.tmp / 'workspace/Cargo.toml',
            'x86_64-unknown-linux-musl',
            out,
            '--source',
            'https://github.com/example/app/tree/v1.0.0',
        )
        assert result.returncode == 0, result.stderr
        args = (self.tmp / 'bin/cargo-args').read_text()
        assert 'metadata' in args
        assert '--filter-platform x86_64-unknown-linux-musl' in args
        assert '--locked' in args
        assert (out / 'dual-1.2.3/LICENSE-MIT').read_text() == 'LICENSE-MIT of dual\n'
        assert (out / 'dual-1.2.3/LICENSE-APACHE').read_text() == 'LICENSE-APACHE of dual\n'
        assert not (out / 'dual-1.2.3/license.rs').exists(), 'source files are not licences'
        assert (out / 'deep-2.0.0/COPYING').read_text() == 'COPYING of deep\n', 'dependencies of dependencies count'
        assert (out / 'member-1.0.0/LICENSE').read_text() == 'workspace licence\n', (
            'a workspace member without its own licence gets the workspace one'
        )
        for skipped in ['app-1.0.0', 'macro-1.0.0', 'builder-1.0.0', 'tester-1.0.0']:
            assert not (out / skipped).exists(), f'{skipped} is not in the binary'

    def test_a_crate_that_publishes_no_licence_gets_the_spdx_texts_it_names(self):
        self.graph()
        out = self.tmp / 'out'
        result = self.run_script('rust', self.tmp / 'workspace/Cargo.toml', 'x86_64-unknown-linux-musl', out)
        assert result.returncode == 0, result.stderr
        assert (out / 'bare-0.1.0/MIT.txt').read_text() == 'MIT licence text\n'
        assert (out / 'bare-0.1.0/Apache-2.0.txt').read_text() == 'Apache licence text\n'

    def test_adds_the_standard_library_licences_of_the_toolchain(self):
        self.graph()
        out = self.tmp / 'out'
        result = self.run_script('rust', self.tmp / 'workspace/Cargo.toml', 'x86_64-unknown-linux-musl', out)
        assert result.returncode == 0, result.stderr
        for file in ['LICENSE-MIT', 'LICENSE-APACHE', 'COPYRIGHT']:
            assert (out / 'rust-std-1.99.0' / file).is_file(), file

    def test_the_index_links_each_crate_source_and_its_packaged_licences(self):
        self.graph()
        out = self.tmp / 'out'
        result = self.run_script(
            'rust',
            self.tmp / 'workspace/Cargo.toml',
            'x86_64-unknown-linux-musl',
            out,
            '--source',
            'https://github.com/example/app/tree/v1.0.0',
        )
        assert result.returncode == 0, result.stderr
        index = self.index(out)
        assert 'https://crates.io/crates/dual/1.2.3' in index
        assert '[LICENSE-MIT](dual-1.2.3/LICENSE-MIT)' in index
        assert 'MIT OR Apache-2.0' in index
        assert f'{self.server.url}/spdx/MIT.txt' in index, 'an SPDX text links where it came from'
        assert 'https://github.com/example/app/tree/v1.0.0' in index, 'workspace members link the given source'
        assert f'https://github.com/rust-lang/rust/tree/{RUST_COMMIT}' in index

    def test_refuses_a_crate_without_licence_files_or_known_spdx_texts(self):
        self.graph()
        meta = json.loads((self.tmp / 'metadata.json').read_text())
        for package in meta['packages']:
            if package['name'] == 'bare':
                package['license'] = 'LicenseRef-Unknown'
        (self.tmp / 'metadata.json').write_text(json.dumps(meta))
        result = self.run_script(
            'rust', self.tmp / 'workspace/Cargo.toml', 'x86_64-unknown-linux-musl', self.tmp / 'out'
        )
        assert result.returncode != 0
        assert 'bare 0.1.0' in result.stderr
        assert 'LicenseRef-Unknown' in result.stderr

    def test_adds_a_linked_c_library_from_a_pinned_licence_file(self):
        self.graph()
        self.server.files['/lib/LICENSE'] = b'lib licence\n'
        digest = hashlib.sha256(b'lib licence\n').hexdigest()
        out = self.tmp / 'out'
        result = self.run_script(
            'rust',
            self.tmp / 'workspace/Cargo.toml',
            'x',
            out,
            '--extra',
            'libthing',
            '2.6.2',
            'LGPL-2.1-only',
            f'{self.server.url}/lib/LICENSE',
            digest,
        )
        assert result.returncode == 0, result.stderr
        assert (out / 'libthing-2.6.2/LICENSE').read_text() == 'lib licence\n'
        index = self.index(out)
        assert f'{self.server.url}/lib/LICENSE' in index
        assert '[LICENSE](libthing-2.6.2/LICENSE)' in index
        assert 'LGPL-2.1-only' in index

    def test_refuses_a_linked_library_licence_that_does_not_match_its_digest(self):
        self.graph()
        self.server.files['/lib/LICENSE'] = b'lib licence\n'
        result = self.run_script(
            'rust',
            self.tmp / 'workspace/Cargo.toml',
            'x',
            self.tmp / 'out',
            '--extra',
            'libthing',
            '2.6.2',
            'LGPL-2.1-only',
            f'{self.server.url}/lib/LICENSE',
            '0' * 64,
        )
        assert result.returncode != 0
        assert 'libthing' in result.stderr
        assert 'SHA-256' in result.stderr

    def test_retries_a_download_the_server_fails_for_now(self):
        self.graph()
        path = f'/rust/{RUST_COMMIT}/LICENSE-APACHE'
        self.server.failures[path] = 2
        out = self.tmp / 'out'
        result = self.run_script('rust', self.tmp / 'workspace/Cargo.toml', 'x86_64-unknown-linux-musl', out)
        assert result.returncode == 0, result.stderr
        assert (out / 'rust-std-1.99.0/LICENSE-APACHE').read_text() == 'rust Apache\n'
        assert self.server.requests.count(path) == 3
        assert 'HTTP 503' in result.stderr
        assert 'retrying' in result.stderr

    def test_gives_up_after_repeated_server_errors(self):
        self.graph()
        path = f'/rust/{RUST_COMMIT}/LICENSE-APACHE'
        self.server.failures[path] = 99
        self.env = {**getattr(self, 'env', {}), 'BOCKER_LICENSES_RETRY_DELAYS': '0 0 0 0 0 0'}
        result = self.run_script(
            'rust', self.tmp / 'workspace/Cargo.toml', 'x86_64-unknown-linux-musl', self.tmp / 'out'
        )
        assert result.returncode != 0
        assert f'{path} failed: HTTP 503' in result.stderr
        assert self.server.requests.count(path) == 7

    def test_retries_for_about_a_minute_by_default(self):
        # raw.githubusercontent.com has answered 503 for longer than 7 seconds in CI.
        spec = importlib.util.spec_from_file_location('licenses', SCRIPT)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        assert sum(module.RETRY_DELAYS) >= 60

    def test_does_not_retry_a_missing_file(self):
        self.graph()
        del self.server.files['/spdx/MIT.txt']
        result = self.run_script(
            'rust', self.tmp / 'workspace/Cargo.toml', 'x86_64-unknown-linux-musl', self.tmp / 'out'
        )
        assert self.server.requests.count('/spdx/MIT.txt') == 1, result.stderr
        assert 'retrying' not in result.stderr

    def test_downloads_are_cached(self):
        self.graph()
        assert self.run_script('rust', self.tmp / 'workspace/Cargo.toml', 'x', self.tmp / 'a').returncode == 0
        count = len(self.server.requests)
        result = self.run_script('rust', self.tmp / 'workspace/Cargo.toml', 'x', self.tmp / 'b')
        assert result.returncode == 0, result.stderr
        assert len(self.server.requests) == count, 'a second run downloads nothing'
        assert self.index(self.tmp / 'a') == self.index(self.tmp / 'b')

    def test_rewrites_the_output_folder(self):
        self.graph()
        out = self.tmp / 'out'
        write(out / 'stale/LICENSE', 'old')
        result = self.run_script('rust', self.tmp / 'workspace/Cargo.toml', 'x', out)
        assert result.returncode == 0, result.stderr
        assert not (out / 'stale').exists()


# --- go ---------------------------------------------------------------------


def uvarint(n):
    out = bytearray()
    while True:
        byte = n & 0x7F
        n >>= 7
        out.append(byte | (0x80 if n else 0))
        if not n:
            return bytes(out)


def go_binary(path, version, modinfo, offset=48):
    """A file holding Go 1.18+ build information, as a Go linker writes it."""
    sentinel = bytes.fromhex('3077af0c9274080241e1c107e6d618e6')
    info = sentinel + modinfo.encode() + sentinel
    header = b'\xff Go buildinf:' + bytes([8, 2])
    header += bytes(32 - len(header))
    body = header + uvarint(len(version)) + version.encode() + uvarint(len(info)) + info
    path.write_bytes(b'\x7fELF' + bytes(offset - 4) + body + bytes(64))
    return path


def module_zip(path, version, files):
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, 'w') as archive:
        for name, body in files.items():
            archive.writestr(f'{path}@{version}/{name}', body)
    data = buffer.getvalue()
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        summary = ''.join(f'{hashlib.sha256(archive.read(n)).hexdigest()}  {n}\n' for n in sorted(archive.namelist()))
    return data, 'h1:' + base64.b64encode(hashlib.sha256(summary.encode()).digest()).decode()


class TestGo(Case):
    """Modules a Go binary records, from the Go module proxy."""

    def binary(self, files=None, sum_override=None):
        upper, upper_sum = module_zip(
            'github.com/Upper/thing',
            'v1.2.0',
            files or {'LICENSE': 'thing licence\n', 'NOTICE': 'thing notice\n', 'x.go': 'package x'},
        )
        replaced, replaced_sum = module_zip('example.com/fork', 'v0.2.0', {'COPYING': 'fork licence\n'})
        self.server.files['/proxy/github.com/!upper/thing/@v/v1.2.0.zip'] = upper
        self.server.files['/proxy/example.com/fork/@v/v0.2.0.zip'] = replaced
        modinfo = (
            'path\tgithub.com/example/main/cmd/main\n'
            'mod\tgithub.com/example/main\tv1.0.0\th1:main=\n'
            f'dep\tgithub.com/Upper/thing\tv1.2.0\t{sum_override or upper_sum}\n'
            'dep\texample.com/original\tv0.1.0\th1:orig=\n'
            f'=>\texample.com/fork\tv0.2.0\t{replaced_sum}\n'
            'build\t-compiler=gc\n'
        )
        return go_binary(self.tmp / 'main', 'go1.24.3', modinfo)

    def test_collects_each_module_licence_from_the_proxy(self):
        out = self.tmp / 'out'
        result = self.run_script('go', self.binary(), out)
        assert result.returncode == 0, result.stderr
        assert (out / 'github.com/Upper/thing@v1.2.0/LICENSE').read_text() == 'thing licence\n'
        assert (out / 'github.com/Upper/thing@v1.2.0/NOTICE').read_text() == 'thing notice\n'
        assert not (out / 'github.com/Upper/thing@v1.2.0/x.go').exists()
        assert (out / 'example.com/fork@v0.2.0/COPYING').read_text() == 'fork licence\n', (
            'a replaced module comes from its replacement'
        )
        assert not (out / 'example.com/original@v0.1.0').exists()
        assert not (out / 'github.com/example/main@v1.0.0').exists(), 'the main module ships its own licence'
        assert (out / 'go1.24.3/LICENSE').read_text() == 'Go BSD\n', "Go's standard library is linked in"

    def test_the_index_links_each_module_source_and_its_packaged_licences(self):
        out = self.tmp / 'out'
        result = self.run_script('go', self.binary(), out)
        assert result.returncode == 0, result.stderr
        index = self.index(out)
        assert 'https://pkg.go.dev/github.com/Upper/thing@v1.2.0' in index
        assert '[LICENSE](github.com/Upper/thing@v1.2.0/LICENSE)' in index
        assert 'https://github.com/golang/go/tree/go1.24.3' in index

    def test_refuses_a_module_that_does_not_match_the_recorded_sum(self):
        result = self.run_script(
            'go', self.binary(sum_override='h1:' + base64.b64encode(bytes(32)).decode()), self.tmp / 'out'
        )
        assert result.returncode != 0
        assert 'github.com/Upper/thing v1.2.0' in result.stderr
        assert 'h1:' in result.stderr

    def test_refuses_a_module_without_a_licence(self):
        result = self.run_script('go', self.binary(files={'x.go': 'package x'}), self.tmp / 'out')
        assert result.returncode != 0
        assert 'github.com/Upper/thing v1.2.0' in result.stderr

    def vendored(self, listed=True):
        """A binary built from vendored sources, which records no sums, and its source archive."""
        modinfo = (
            'path\tgithub.com/example/main/cmd/main\n'
            'mod\tgithub.com/example/main\tv1.0.0\t\n'
            'dep\tgithub.com/Upper/thing\tv1.2.0\t\n'
            'dep\texample.com/original\tv0.1.0\t\n'
            '=>\texample.com/fork\tv0.2.0\t\n'
        )
        modules = '# example.com/original v0.1.0 => example.com/fork v0.2.0\n## explicit\nexample.com/original\n'
        if listed:
            modules = '# github.com/Upper/thing v1.2.0\n## explicit; go 1.22\ngithub.com/Upper/thing\n' + modules
        archive = self.tmp / 'main-src.tar.gz'
        archive.write_bytes(
            tar_bytes(
                {
                    'main-1.0.0/vendor/modules.txt': modules.encode(),
                    'main-1.0.0/vendor/github.com/Upper/thing/LICENSE.txt': b'vendored thing licence\n',
                    'main-1.0.0/vendor/github.com/Upper/thing/sub/LICENSE': b'not the module root\n',
                    'main-1.0.0/vendor/github.com/Upper/thing/x.go': b'package x',
                    'main-1.0.0/vendor/example.com/original/COPYING': b'fork licence\n',
                }
            )
        )
        return go_binary(self.tmp / 'main', 'go1.24.3', modinfo), archive

    def test_a_vendored_binary_needs_its_source_archive(self):
        binary, _ = self.vendored()
        result = self.run_script('go', binary, self.tmp / 'out')
        assert result.returncode != 0
        assert '--vendor' in result.stderr

    def test_vendored_modules_come_from_the_source_vendor_folder(self):
        binary, archive = self.vendored()
        out = self.tmp / 'out'
        result = self.run_script(
            'go', binary, out, '--vendor', archive, '--source', 'https://example.com/main/tree/v1.0.0'
        )
        assert result.returncode == 0, result.stderr
        assert (out / 'github.com/Upper/thing@v1.2.0/LICENSE.txt').read_text() == 'vendored thing licence\n'
        assert not (out / 'github.com/Upper/thing@v1.2.0/sub').exists()
        assert (out / 'example.com/fork@v0.2.0/COPYING').read_text() == 'fork licence\n'
        assert self.server.requests == ['/go/go1.24.3/LICENSE'], 'vendored modules need no proxy'
        index = self.index(out)
        assert 'https://pkg.go.dev/github.com/Upper/thing@v1.2.0' in index
        assert 'https://example.com/main/tree/v1.0.0' in index

    def test_refuses_a_vendored_module_the_source_does_not_list(self):
        binary, archive = self.vendored(listed=False)
        result = self.run_script('go', binary, self.tmp / 'out', '--vendor', archive)
        assert result.returncode != 0
        assert 'github.com/Upper/thing v1.2.0' in result.stderr

    def test_refuses_a_file_without_build_information(self):
        plain = write(self.tmp / 'plain', 'not a Go program')
        result = self.run_script('go', plain, self.tmp / 'out')
        assert result.returncode != 0
        assert 'Go build information' in result.stderr


# --- zig --------------------------------------------------------------------


class TestZig(Case):
    """Runtime code zig links into the Windows builds, from the zig toolchain itself."""

    def toolchain(self, json_env=False):
        zig_root = self.tmp / 'ziglang'
        lib = zig_root / 'lib'
        write(lib / 'libc/mingw/COPYING', 'mingw licence\n')
        write(lib / 'libunwind/LICENSE.TXT', 'libunwind licence\n')
        write(zig_root / 'LICENSE', 'zig licence\n')
        if json_env:
            env = json.dumps({'zig_exe': str(zig_root / 'zig'), 'lib_dir': str(lib), 'version': '0.13.0'})
        else:
            env = f'.{{\n    .zig_exe = "{zig_root / "zig"}",\n    .lib_dir = "{lib}",\n    .version = "0.15.1",\n}}'
        zig = write(self.tmp / 'bin/zig', f"#!/bin/sh\ncat <<'EOF'\n{env}\nEOF\n")
        zig.chmod(0o755)
        self.env = {'ZIG': str(zig)}

    def test_windows_gnu_gets_the_mingw_runtime_and_zig_licences(self):
        self.toolchain()
        out = self.tmp / 'out'
        result = self.run_script('zig', out, '--target', 'x86_64-pc-windows-gnu')
        assert result.returncode == 0, result.stderr
        assert (out / 'mingw-w64/COPYING').read_text() == 'mingw licence\n'
        assert (out / 'zig/LICENSE').read_text() == 'zig licence\n'
        assert not (out / 'libunwind').exists(), 'the gnu target unwinds with libgcc'
        index = self.index(out)
        assert 'https://github.com/ziglang/zig/tree/0.15.1/lib/libc/mingw' in index
        assert '[COPYING](mingw-w64/COPYING)' in index

    def test_gnullvm_also_gets_libunwind(self):
        self.toolchain(json_env=True)
        out = self.tmp / 'out'
        result = self.run_script('zig', out, '--target', 'aarch64-pc-windows-gnullvm')
        assert result.returncode == 0, result.stderr
        assert (out / 'libunwind/LICENSE.TXT').read_text() == 'libunwind licence\n'
        assert 'https://github.com/ziglang/zig/tree/0.13.0/lib/libunwind' in self.index(out)


# --- alpine -----------------------------------------------------------------


def tar_bytes(members, mode='w:gz'):
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode=mode) as tar:
        for name, body in members.items():
            info = tarfile.TarInfo(name)
            info.size = len(body)
            tar.addfile(info, io.BytesIO(body))
    return buffer.getvalue()


class TestAlpine(Case):
    """Licence files of the Alpine packages in the VM image, from the source bundle."""

    def bundle(self):
        upstream = tar_bytes(
            {
                'tool-1.0/COPYING': b'tool GPL\n',
                'tool-1.0/LICENSES/exceptions/Linux-syscall-note': b'note\n',
                'tool-1.0/src/main.c': b'int main;',
                'tool-1.0/src/deep/LICENSE': b'vendored\n',
            }
        )
        listed = {
            'alpine': '3.22',
            'packages': [
                {
                    'origin': 'tool',
                    'version': '1.0-r0',
                    'commit': 'a' * 40,
                    'licenses': ['GPL-2.0-or-later'],
                    'packages': ['tool'],
                    'arches': ['x86_64', 'aarch64'],
                },
                {
                    'origin': 'plain',
                    'version': '2-r1',
                    'commit': 'b' * 40,
                    'licenses': ['GPL-2.0-or-later WITH Classpath-exception-2.0'],
                    'packages': ['plain'],
                    'arches': ['x86_64'],
                },
                {
                    'origin': 'armonly',
                    'version': '3-r0',
                    'commit': 'c' * 40,
                    'licenses': ['MIT'],
                    'packages': ['armonly'],
                    'arches': ['aarch64'],
                },
            ],
        }
        bundle = self.tmp / 'bundle.tar'
        bundle.write_bytes(
            tar_bytes(
                {
                    'README': b'readme',
                    'sources.json': json.dumps(listed).encode(),
                    'tool-1.0-r0/APKBUILD': b'pkgname=tool',
                    'tool-1.0-r0/tool-1.0.tar.gz': upstream,
                    'plain-2-r1/APKBUILD': b'pkgname=plain',
                    'plain-2-r1/fix.patch': b'diff',
                    'armonly-3-r0/APKBUILD': b'pkgname=armonly',
                    'armonly-3-r0/LICENSE': b'armonly licence\n',
                },
                mode='w',
            )
        )
        return bundle

    def test_collects_licence_files_from_upstream_archives_for_the_architecture(self):
        out = self.tmp / 'out'
        result = self.run_script('alpine', self.bundle(), out, '--arch', 'x64')
        assert result.returncode == 0, result.stderr
        tool = out / 'tool-1.0-r0/tool-1.0.tar.gz'
        assert (tool / 'tool-1.0/COPYING').read_text() == 'tool GPL\n'
        assert (tool / 'tool-1.0/LICENSES/exceptions/Linux-syscall-note').read_text() == 'note\n'
        assert not (tool / 'tool-1.0/src').exists(), 'only top-level licence files'
        assert (out / 'plain-2-r1/GPL-2.0-or-later.txt').read_text() == 'GPL text\n'
        assert (out / 'plain-2-r1/Classpath-exception-2.0.txt').read_text() == 'exception text\n'
        assert not (out / 'armonly-3-r0').exists(), 'arm64-only packages are not in the x64 image'

    def test_licence_files_in_aports_are_kept(self):
        out = self.tmp / 'out'
        result = self.run_script('alpine', self.bundle(), out, '--arch', 'arm64')
        assert result.returncode == 0, result.stderr
        assert (out / 'armonly-3-r0/aports/LICENSE').read_text() == 'armonly licence\n'
        assert not (out / 'plain-2-r1').exists()

    def test_the_index_links_each_package_source_and_its_packaged_licences(self):
        out = self.tmp / 'out'
        result = self.run_script(
            'alpine', self.bundle(), out, '--arch', 'x64', '--source', 'https://example.com/bocker-vm-sources.tar'
        )
        assert result.returncode == 0, result.stderr
        index = self.index(out)
        assert f'https://gitlab.alpinelinux.org/alpine/aports/-/commit/{"a" * 40}' in index
        assert 'https://example.com/bocker-vm-sources.tar' in index
        assert '[COPYING](tool-1.0-r0/tool-1.0.tar.gz/tool-1.0/COPYING)' in index
        assert 'GPL-2.0-or-later WITH Classpath-exception-2.0' in index
