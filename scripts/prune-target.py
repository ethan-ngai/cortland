#!/usr/bin/env python3
"""List build output that Cargo will not reuse, and delete it with --apply.

Cargo never removes superseded output. This finds object files left behind by
unpacked debug info, and compilation units and incremental caches that no build
has written for a while. Deleting them costs at most a rebuild. Final binaries,
app bundles and anything outside the target directory are left alone.
"""

import argparse
import contextlib
import os
from pathlib import Path
import shutil
import sys
import time

GIB = 2**30


def disk_usage(paths, seen):
    """Bytes freed by removing paths, counting each hard-linked file once."""
    total = 0
    for path in paths:
        files = [path]
        if path.is_dir() and not path.is_symlink():
            files = (Path(root, name) for root, _, names in os.walk(path) for name in names)
        for file in files:
            with contextlib.suppress(FileNotFoundError):
                info = file.lstat()
                if (info.st_dev, info.st_ino) not in seen:
                    seen.add((info.st_dev, info.st_ino))
                    # Windows has no block count.
                    total += getattr(info, "st_blocks", 0) * 512 or info.st_size
    return total


def children(path):
    with contextlib.suppress(FileNotFoundError, NotADirectoryError):
        return [entry for entry in path.iterdir() if not entry.is_symlink()]
    return []


def newest_write(unit):
    """Last build of a unit. Reusing a fresh unit does not update this."""
    times = [unit.lstat().st_mtime]
    for folder in children(unit):
        times.append(folder.lstat().st_mtime)
        times.extend(entry.lstat().st_mtime for entry in children(folder)
                     if folder.name == "fingerprint")
    return max(times)


def profiles(target):
    """Profile folders, including those below a target triple."""
    for path in children(target):
        for candidate in [path, *children(path)]:
            if (candidate / ".cargo-lock").is_file():
                yield candidate


@contextlib.contextmanager
def cargo_locks(profile):
    """Hold Cargo's own locks so a build cannot start or be running."""
    if os.name == "nt":
        # Open files cannot be deleted on Windows, so a running build fails safely.
        yield
        return
    import fcntl

    with contextlib.ExitStack() as stack:
        for name in (".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"):
            path = profile / name
            if path.is_file():
                handle = stack.enter_context(path.open("r+"))
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield


def stale(profile, cutoff):
    """Yield (reason, path) without descending into units already selected."""
    for package in children(profile / "build"):
        for unit in children(package):
            if not unit.is_dir():
                continue
            if newest_write(unit) < cutoff:
                yield "old units", unit
                continue
            for file in children(unit / "out"):
                if file.name.endswith(".rcgu.o"):
                    yield "leftover objects", file
    for cache in children(profile / "incremental"):
        if max([cache.lstat().st_mtime, *(e.lstat().st_mtime for e in children(cache))]) < cutoff:
            yield "old incremental caches", cache


def main():
    default = Path(__file__).resolve().parent.parent / "target"
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target-dir", type=Path, default=default)
    parser.add_argument("--days", type=float, default=7, help="keep output written this recently")
    parser.add_argument("--apply", action="store_true", help="delete instead of only listing")
    args = parser.parse_args()
    if not args.days >= 0:
        parser.error("--days must be zero or more")
    target = args.target_dir.resolve()
    if not (target / "CACHEDIR.TAG").is_file():
        parser.error(f"{target} is not a Cargo target directory")

    cutoff = time.time() - args.days * 86400
    seen, total, busy = set(), 0, False
    for profile in sorted(set(profiles(target))):
        try:
            with cargo_locks(profile):
                groups = {}
                for reason, path in stale(profile, cutoff):
                    groups.setdefault(reason, []).append(path)
                for reason, paths in groups.items():
                    size = disk_usage(paths, seen)
                    total += size
                    name = profile.relative_to(target)
                    print(f"{size / GIB:8.2f} GiB  {name}: {len(paths)} {reason}")
                    if args.apply:
                        for path in paths:
                            shutil.rmtree(path) if path.is_dir() else path.unlink(missing_ok=True)
        except BlockingIOError:
            busy = True
            print(f"Skipped {profile.relative_to(target)}: Cargo is using it", file=sys.stderr)
    print(f"{total / GIB:8.2f} GiB  {'removed' if args.apply else 'removable, rerun with --apply'}")
    return 1 if busy else 0


if __name__ == "__main__":
    sys.exit(main())
