#!/usr/bin/env python3
"""Emit a file-level SHA-256 manifest of vendor/ to stdout.

Format: one line per file — "<sha256>  vendor/<relpath>" — sorted by path.
This is the manifest archived next to the vendor tarball as proof of integrity
for the durable backup. Regenerate with: tools/vendor/vendor.sh manifest
"""
import hashlib, os, sys

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
VENDOR = os.path.join(REPO_ROOT, 'vendor')
if not os.path.isdir(VENDOR):
    sys.exit("vendor/ does not exist")

entries = []
for dirpath, dirnames, filenames in os.walk(VENDOR):
    for fn in sorted(filenames):
        fpath = os.path.join(dirpath, fn)
        rel = os.path.relpath(fpath, REPO_ROOT)
        if os.path.islink(fpath):
            digest = hashlib.sha256(os.readlink(fpath).encode()).hexdigest()
        else:
            h = hashlib.sha256()
            with open(fpath, 'rb') as fh:
                for chunk in iter(lambda: fh.read(1 << 20), b''):
                    h.update(chunk)
            digest = h.hexdigest()
        entries.append((rel, digest))
for rel, digest in sorted(entries):
    print(f"{digest}  {rel}")
