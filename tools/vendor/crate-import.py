#!/usr/bin/env python3
"""Import user-supplied crates.io .crate archives into vendor/.

Used when the canonical source of a crate is unreachable from this build
environment (see unavailable.json). For each .crate file found in
<repo>/build-out/vendor-drop/:

  1. the file name must be <name>-<version>.crate;
  2. the SHA-256 of the .crate file must match the checksum recorded in
     Cargo.lock for that exact package — a mismatch rejects the file and
     imports nothing from it;
  3. the archive is extracted into vendor/<name>-<version>/ (tar safety
     rules enforced: no absolute paths, no '..', no links);
  4. vendor/<name>-<version>/.cargo-checksum.json is written with the
     per-file hashes and "package" set to the lock checksum (cargo's layout).

Nothing is imported if any checksum fails; the command is all-or-nothing per
crate and reports exactly what happened. Exit code is nonzero on any failure.
"""
import hashlib, json, os, re, shutil, sys, tarfile, io

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
DROP_DIR = sys.argv[1] if len(sys.argv) > 1 else os.path.join(REPO_ROOT, 'build-out', 'vendor-drop')
VENDOR_DIR = os.path.join(REPO_ROOT, 'vendor')
LOCK_PATH = os.path.join(REPO_ROOT, 'Cargo.lock')

lock = open(LOCK_PATH).read()
LOCK_CKSUM = {}
for m in re.finditer(r'\[\[package\]\]\nname = "([^"]+)"\nversion = "([^"]+)"(.*?)(?=\n\[\[package\]\]|\Z)', lock, re.S):
    n, v, body = m.groups()
    c = re.search(r'checksum = "([^"]+)"', body)
    LOCK_CKSUM[(n, v)] = c.group(1) if c else ''

if not os.path.isdir(DROP_DIR):
    print(f"error: {DROP_DIR} does not exist — put the .crate archives there first", file=sys.stderr)
    sys.exit(2)

crates = sorted(f for f in os.listdir(DROP_DIR) if f.endswith('.crate'))
if not crates:
    print(f"error: no .crate files in {DROP_DIR}", file=sys.stderr)
    sys.exit(2)

results = []
failures = 0
BASE_LOOKUP = {f"{name}-{version}": (name, version) for name, version in LOCK_CKSUM}

def _split_name_version(base):
    """Split <name>-<version> against the packages the lock actually pins.

    A blind regex cannot split this unambiguously when the version carries
    semver build metadata ('toml-1.2.3+spec-1.1.0' — is the version
    '1.2.3+spec-1.1.0' or '1.1.0'?), so ask the lock: the file must match
    <name>-<version> exactly for a package the lock pins.
    """
    hit = BASE_LOOKUP.get(base)
    if hit:
        return hit
    # not a lock package: keep the old heuristic so the error can name it
    m = re.match(r'^(?P<name>.+)-(?P<version>\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.+-]+)?)$', base)
    if not m:
        return None, None
    return m.group('name'), m.group('version')

for fname in crates:
    base = fname[: -len('.crate')]
    name, version = _split_name_version(base)
    if name is None:
        print(f"FAIL {fname} :: filename is not <name>-<version>.crate", file=sys.stderr)
        failures += 1
        continue
    path = os.path.join(DROP_DIR, fname)
    got = hashlib.sha256(open(path, 'rb').read()).hexdigest()
    want = LOCK_CKSUM.get((name, version))
    if want is None:
        print(f"FAIL {fname} :: {name}-{version} is not a crates.io package in this Cargo.lock", file=sys.stderr)
        failures += 1
        continue
    if got != want:
        print(f"FAIL {fname} :: checksum mismatch\n  lock:    {want}\n  archive: {got}\n  (refusing to install — supply the canonical crates.io .crate)", file=sys.stderr)
        failures += 1
        continue
    dest = os.path.join(VENDOR_DIR, f"{name}-{version}")
    tmp = None
    try:
        tmp = os.path.join(REPO_ROOT, 'build-out', f'.import-{name}-{version}')
        shutil.rmtree(tmp, ignore_errors=True)
        os.makedirs(tmp)
        with tarfile.open(fileobj=open(path, 'rb'), mode='r:gz') as tf:
            members = tf.getmembers()
            for member in members:
                mname = member.name
                if mname.startswith('/') or '..' in mname.split('/'):
                    raise RuntimeError(f"unsafe member {mname}")
                if member.islnk() or member.issym():
                    raise RuntimeError(f"link member {mname} is not allowed in a crate archive")
            tf.extractall(tmp)
        root = os.path.join(tmp, f"{name}-{version}")
        if not os.path.isdir(root):
            raise RuntimeError(f"archive did not contain top-level directory {name}-{version}/")
        shutil.rmtree(dest, ignore_errors=True)
        shutil.copytree(root, dest)
        shutil.rmtree(tmp, ignore_errors=True)
        # .cargo-checksum.json (cargo layout: per-file hashes + package = lock checksum)
        files = {}
        for dirpath, dirnames, filenames in os.walk(dest):
            for fn in filenames:
                if fn == '.cargo-checksum.json':
                    continue
                full = os.path.join(dirpath, fn)
                rel = os.path.relpath(full, dest).replace(os.sep, '/')
                files[rel] = hashlib.sha256(open(full, 'rb').read()).hexdigest()
        with open(os.path.join(dest, '.cargo-checksum.json'), 'w') as fh:
            json.dump({'files': files, 'package': want}, fh)
        print(f"OK   {name}-{version} :: checksum verified ({len(files)} files)")
        results.append((name, version))
    except Exception as e:
        print(f"FAIL {fname} :: {e}", file=sys.stderr)
        shutil.rmtree(tmp, ignore_errors=True) if tmp else None
        failures += 1

print()
print(f"imported {len(results)}/{len(crates)} archives; {failures} rejected")
if failures:
    sys.exit(1)
