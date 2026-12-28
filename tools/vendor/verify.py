#!/usr/bin/env python3
"""Verify the vendored cargo sources against Cargo.lock.

Checks (no network):
  1. every registry package required by Cargo.lock exists under vendor/
     as <name>-<version>/ (build-dependencies and target-gated crates are
     included: their absence breaks fresh checkouts on other platforms);
  2. every vendored crate carries a .cargo-checksum.json, and every file it
     lists matches the recorded SHA-256;
  3. files present but not listed in .cargo-checksum.json are reported;
  4. (in a git checkout) Cargo.lock is byte-identical to git HEAD's copy.

Exits 0 on success, 1 on failure. With --quiet only errors are printed.
"""
import hashlib, json, os, re, subprocess, sys

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
VENDOR = os.path.join(REPO_ROOT, 'vendor')
LOCK = os.path.join(REPO_ROOT, 'Cargo.lock')
QUIET = '--quiet' in sys.argv
ALLOW_UNAVAILABLE = '--allow-unavailable' in sys.argv
_exceptions = {}
_exc_path = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'unavailable.json')
if os.path.exists(_exc_path):
    try:
        import json as _json
        _exceptions = {(e['name'], e['version']): e for e in _json.load(open(_exc_path))}
    except Exception:
        _exceptions = {}

errors, warnings = [], []

def err(msg): errors.append(msg)

def warn(msg): warnings.append(msg)

def lock_packages(path):
    text = open(path, encoding='utf-8').read()
    for m in re.finditer(r'\[\[package\]\]\nname = "([^"]+)"\nversion = "([^"]+)"\nsource = "registry\+[^"]*"', text):
        yield m.group(1), m.group(2)

# 1. required crates present
required = sorted(lock_packages(LOCK))
if not os.path.isdir(VENDOR):
    err("vendor/ does not exist — run: tools/vendor/vendor.sh setup")
else:
    for name, version in required:
        d = os.path.join(VENDOR, f"{name}-{version}")
        if not os.path.isdir(d):
            if (name, version) in _exceptions:
                if ALLOW_UNAVAILABLE:
                    warn(f"vendor/ is missing {name}-{version} — known unavailable host (see tools/vendor/unavailable.json)")
                    continue
                err(f"vendor/ is missing {name}-{version} — known unavailable host; re-run with --allow-unavailable to downgrade, or supply the .crate (see tools/vendor/unavailable.json)")
            else:
                err(f"vendor/ is missing {name}-{version}")

    # 2./3. checksum integrity
    for entry in sorted(os.listdir(VENDOR)):
        d = os.path.join(VENDOR, entry)
        pj = os.path.join(d, '.cargo-checksum.json')
        if not os.path.isdir(d):
            continue
        if not os.path.isfile(pj):
            err(f"{entry}: no .cargo-checksum.json")
            continue
        try:
            ck = json.load(open(pj, 'rb'))
        except Exception as e:
            err(f"{entry}: unreadable .cargo-checksum.json: {e}")
            continue
        listed = ck.get('files', {})
        for rel, want in listed.items():
            fpath = os.path.join(d, rel)
            if not os.path.isfile(fpath):
                err(f"{entry}: listed file missing: {rel}")
                continue
            if os.path.islink(fpath):
                # symlinks are represented by hashing the target path (cargo's rule)
                got = hashlib.sha256(os.readlink(fpath).encode()).hexdigest()
            else:
                h = hashlib.sha256()
                with open(fpath, 'rb') as fh:
                    for chunk in iter(lambda: fh.read(1 << 20), b''):
                        h.update(chunk)
                got = h.hexdigest()
            if got != want:
                err(f"{entry}: checksum mismatch: {rel}")
        # files not listed in the manifest
        for dirpath, dirnames, filenames in os.walk(d):
            for fn in filenames:
                if fn == '.cargo-checksum.json':
                    continue
                fpath = os.path.join(dirpath, fn)
                rel = os.path.relpath(fpath, d)
                if rel not in listed:
                    warn(f"{entry}: unlisted file: {rel}")

# 4. Cargo.lock untouched vs git HEAD (only inside a git work tree)
try:
    out = subprocess.run(['git', '-C', REPO_ROOT, 'diff', '--exit-code', '--', 'Cargo.lock'],
                         capture_output=True, timeout=60)
    if out.returncode == 1:
        err("Cargo.lock differs from the committed copy (it must stay byte-identical)")
except Exception:
    warn("could not compare Cargo.lock against git HEAD (not a git checkout?)")

for w in warnings:
    if not QUIET:
        print(f"warn: {w}")
if errors:
    for e in errors:
        print(f"error: {e}", file=sys.stderr)
    print(f"\nvendor verification FAILED: {len(errors)} error(s)", file=sys.stderr)
    sys.exit(1)
print(f"vendor verification OK ({len(required)} lock crates, checksums intact)")
