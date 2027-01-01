#!/usr/bin/env python3
"""Parse every `run:` body in every workflow with `bash -n`.

Why: a step failed twice with "Process completed with exit code 2" and not one
line of explanation, because a single-quoted echo contained an apostrophe
(`'#### SHA-256 of this runner's artifacts'`). The shell could not parse the
script, the failure happened before any output, and the job log is not always
readable from where you are sitting. A syntax check costs a second and says
exactly which step and which line.

Requires pyyaml (`pip install pyyaml`). Exits non-zero if any body fails.
"""
import os
import pathlib
import re
import subprocess
import sys
import tempfile

import yaml
fails = 0
for wf in sorted(pathlib.Path('.github/workflows').glob('*.yml')):
    doc = yaml.safe_load(wf.read_text())
    for jname, job in (doc.get('jobs') or {}).items():
        for i, step in enumerate(job.get('steps') or [], 1):
            body = step.get('run')
            if not body:
                continue
            filled = re.sub(r'\$\{\{[^}]*\}\}', 'X', body)
            shell = (step.get('shell') or 'bash').split()[0]
            if shell not in ('bash', 'sh'):
                continue
            with tempfile.NamedTemporaryFile('w', suffix='.sh', delete=False) as f:
                f.write(filled); path = f.name
            r = subprocess.run(['bash', '-n', path], capture_output=True, text=True)
            os.unlink(path)
            label = f"{wf.name} * {jname} * step {i} ({step.get('name','(unnamed)')})"
            if r.returncode != 0:
                fails += 1
                print("SYNTAX FAIL:", label)
                print("    ", r.stderr.strip().splitlines()[-1] if r.stderr.strip() else "?")
            else:
                print("ok   ", label)
print("\nrun-blocks with syntax errors:", fails)
sys.exit(1 if fails else 0)
