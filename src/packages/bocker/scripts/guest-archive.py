"""Pack the Bocker guest image reproducibly.

    guest-archive.py rootfs TREE OUT      write OUT/rootfs.tar.gz and OUT/initramfs.gz
    guest-archive.py kernel SOURCE DEST   copy a kernel, unwrapping an arm64 EFI zboot image
    guest-archive.py manifest DIR ARCH BOCKER_VERSION KERNEL_RELEASE ALPINE_RELEASE

Both archives hold the same files (regular files, directories, symlinks and
device nodes) with normalised metadata: sorted names,
SOURCE_DATE_EPOCH timestamps, root ownership except /home/bocker (1000:1000),
and setuid newuidmap and newgidmap. /boot is left out because the kernel is
published on its own. Building the tree without root privileges therefore
gives the same bytes as building it as root.
"""
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import stat
import struct
import sys
import tarfile

USER_ID = 1000
SETUID = {'usr/bin/newuidmap', 'usr/bin/newgidmap'}


def entries(tree):
    """Yield (relative name, path, lstat) in sorted order, skipping /boot."""
    names = []
    for directory, dirs, files in os.walk(tree):
        dirs.sort()
        relative = os.path.relpath(directory, tree)
        for name in dirs + files:
            path = name if relative == '.' else f'{relative}/{name}'
            if path == 'boot' or path.startswith('boot/'):
                continue
            names.append(path)
    for name in sorted(names):
        path = os.path.join(tree, name)
        yield name, path, os.lstat(path)


def metadata(name, info):
    mode = stat.S_IMODE(info.st_mode)
    if name in SETUID:
        mode = 0o4755
    owner = USER_ID if name == 'home/bocker' or name.startswith('home/bocker/') else 0
    return mode, owner


def gzip_bytes(data):
    out = io.BytesIO()
    with gzip.GzipFile(fileobj=out, mode='wb', mtime=0, compresslevel=9) as f:
        f.write(data)
    return out.getvalue()


def rootfs(tree, out, epoch):
    out.mkdir(parents=True, exist_ok=True)
    tar_data, cpio = io.BytesIO(), io.BytesIO()
    inode = 1

    def cpio_entry(name, mode, owner, body, nlink=1, device=(0, 0)):
        nonlocal inode
        encoded = name.encode() + b'\0'
        fields = [inode, mode, owner, owner, nlink, epoch, len(body), 0, 0, *device, len(encoded), 0]
        cpio.write(b'070701' + b''.join(b'%08X' % f for f in fields) + encoded)
        cpio.write(b'\0' * (-(110 + len(encoded)) % 4) + body + b'\0' * (-len(body) % 4))
        inode += 1

    with tarfile.open(fileobj=tar_data, mode='w', format=tarfile.PAX_FORMAT) as tar:
        for name, path, info in entries(tree):
            mode, owner = metadata(name, info)
            member = tarfile.TarInfo(name)
            member.mode, member.uid, member.gid, member.mtime = mode, owner, owner, epoch
            member.uname = member.gname = ''
            body = b''
            if stat.S_ISLNK(info.st_mode):
                member.type, member.linkname = tarfile.SYMTYPE, os.readlink(path)
                body = member.linkname.encode()
                kind = stat.S_IFLNK
            elif stat.S_ISDIR(info.st_mode):
                member.type, kind = tarfile.DIRTYPE, stat.S_IFDIR
            elif stat.S_ISREG(info.st_mode):
                body = Path(path).read_bytes()
                member.size, kind = len(body), stat.S_IFREG
            elif stat.S_ISCHR(info.st_mode) or stat.S_ISBLK(info.st_mode):
                kind = stat.S_IFMT(info.st_mode)
                member.type = tarfile.CHRTYPE if kind == stat.S_IFCHR else tarfile.BLKTYPE
                member.devmajor, member.devminor = os.major(info.st_rdev), os.minor(info.st_rdev)
            else:
                raise SystemExit(f'{name}: only files, directories, symlinks and device nodes are supported')
            tar.addfile(member, io.BytesIO(body) if member.isreg() else None)
            cpio_entry(name, kind | mode, owner, body, 2 if kind == stat.S_IFDIR else 1,
                       (member.devmajor, member.devminor) if member.ischr() or member.isblk() else (0, 0))
    cpio_entry('TRAILER!!!', 0, 0, b'')
    (out / 'rootfs.tar.gz').write_bytes(gzip_bytes(tar_data.getvalue()))
    (out / 'initramfs.gz').write_bytes(gzip_bytes(cpio.getvalue()))


def kernel(source, dest):
    data = Path(source).read_bytes()
    if data[:2] == b'MZ' and data[4:8] == b'zimg':
        offset, size = struct.unpack_from('<II', data, 8)
        if data[24:28] != b'gzip':
            raise SystemExit(f'{source}: unsupported zboot compression {data[24:32]!r}')
        data = gzip.decompress(data[offset:offset + size])
    Path(dest).write_bytes(data)


def manifest(directory, arch, version, kernel_release, alpine):
    directory = Path(directory)
    platform = {'x64': 'linux/amd64', 'arm64': 'linux/arm64'}[arch]
    files = {}
    for name in sorted(os.listdir(directory)):
        if name in ('manifest.json', 'SHA256SUMS') or not (directory / name).is_file():
            continue
        body = (directory / name).read_bytes()
        files[name] = {'sha256': hashlib.sha256(body).hexdigest(), 'size': len(body)}
    document = {'bocker': version, 'platform': platform, 'kernel': kernel_release, 'alpine': alpine, 'files': files}
    (directory / 'manifest.json').write_text(json.dumps(document, indent=2) + '\n')
    sums = {name: info['sha256'] for name, info in files.items()}
    sums['manifest.json'] = hashlib.sha256((directory / 'manifest.json').read_bytes()).hexdigest()
    (directory / 'SHA256SUMS').write_text(''.join(f'{sums[n]}  {n}\n' for n in sorted(sums)))


def main(argv):
    if len(argv) == 3 and argv[0] == 'rootfs':
        rootfs(argv[1], Path(argv[2]), int(os.environ.get('SOURCE_DATE_EPOCH', '0')))
    elif len(argv) == 3 and argv[0] == 'kernel':
        kernel(argv[1], argv[2])
    elif len(argv) == 6 and argv[0] == 'manifest':
        manifest(*argv[1:])
    else:
        raise SystemExit(__doc__)


if __name__ == '__main__':
    main(sys.argv[1:])
