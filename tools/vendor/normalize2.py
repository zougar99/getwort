"""Workspace-inheritance resolver used by the vendored-crate builder.

Reproduces what `cargo publish` does to a manifest before uploading the .crate:
  * [dev-dependencies] kept, with path/workspace references resolved
  * workspace.package dotted keys resolved inline
  * [lints] workspace = true inlined
  * path dependencies resolved to their crate version
  * [patch]/[profile] sections dropped (never used from dependency manifests)
"""
import os, re, tomllib
import tomli_w


def _find_workspace_root(crate_dir, tree_root):
    d = os.path.abspath(crate_dir)
    stop = os.path.abspath(tree_root)
    while True:
        cand = os.path.join(d, 'Cargo.toml')
        if d >= stop and os.path.exists(cand):
            try:
                data = tomllib.load(open(cand, 'rb'))
            except Exception:
                data = {}
            if 'workspace' in data or os.path.exists(os.path.join(d, 'Cargo.lock')):
                return cand
            if d == stop:
                return cand  # tree root manifest even without [workspace] table
        nd = os.path.dirname(d)
        if nd == d or nd < stop:
            return None
        d = nd


def _version_of_sibling(sib_dir):
    cand = os.path.join(sib_dir, 'Cargo.toml')
    if not os.path.exists(cand):
        return None
    try:
        data = tomllib.load(open(cand, 'rb'))
    except Exception:
        return None
    pkg = data.get('package', {})
    v = pkg.get('version') if isinstance(pkg.get('version'), str) else None
    if v:
        return v
    # version.workspace = true
    if isinstance(pkg.get('version'), dict) and pkg['version'].get('workspace') is True:
        root = _find_workspace_root(sib_dir, os.path.dirname(sib_dir))
        if root:
            try:
                rws = tomllib.load(open(root, 'rb')).get('workspace', {})
                return rws.get('package', {}).get('version')
            except Exception:
                return None
    return None


def normalize_manifest(crate_dir, tree_root):
    path = os.path.join(crate_dir, 'Cargo.toml')
    data = tomllib.load(open(path, 'rb'))
    problems = []

    ws_root = _find_workspace_root(crate_dir, tree_root)
    ws = {}
    if ws_root:
        try:
            ws = tomllib.load(open(ws_root, 'rb')).get('workspace', {})
        except Exception as e:
            problems.append(f"workspace root parse failed: {e}")
    ws_pkg = ws.get('package', {})
    ws_deps = ws.get('dependencies', {})
    ws_lints = ws.get('lints', {})

    for key in ('patch', 'profile'):
        data.pop(key, None)

    pkg = data.get('package', {})
    for k, v in list(pkg.items()):
        if isinstance(v, dict) and v.get('workspace') is True and len(v) == 1:
            if k in ws_pkg:
                pkg[k] = ws_pkg[k]
            else:
                problems.append(f"package.{k}: missing from workspace.package; dropped")
                del pkg[k]

    lints = data.get('lints')
    if isinstance(lints, dict) and lints.get('workspace') is True:
        if ws_lints:
            data['lints'] = ws_lints
        else:
            del data['lints']

    def resolve_dep_table(tbl, section):
        if not isinstance(tbl, dict):
            return
        for dep, entry in list(tbl.items()):
            if isinstance(entry, str):
                continue
            if not isinstance(entry, dict):
                continue
            ws_ref = entry.get('workspace') is True
            if ws_ref:
                base = ws_deps.get(dep)
                if base is None:
                    problems.append(f"{section}: '{dep}' not in workspace.dependencies; left unresolved")
                    continue
                if isinstance(base, str):
                    merged = {'version': base}
                else:
                    merged = dict(base)
                for k, v in entry.items():
                    if k == 'workspace':
                        continue
                    if k == 'features':
                        merged['features'] = list(dict.fromkeys(list(merged.get('features') or []) + list(v)))
                    else:
                        merged[k] = v
                entry = merged
            # path dep -> resolve to version
            if isinstance(entry.get('path'), str):
                path_candidate = entry.pop('path')
                base_dir = crate_dir if section.startswith('dev') or not os.path.isabs(path_candidate) else tree_root
                # workspace.dependencies paths are relative to workspace root
                sib = os.path.normpath(os.path.join(ws_root and os.path.dirname(ws_root) or tree_root, path_candidate)) \
                    if (not ws_ref) or section.startswith(('dependencies', 'build', 'lints')) else None
                # simpler: try relative to crate dir first, then workspace root
                tried = []
                for anchor in (crate_dir, ws_root and os.path.dirname(ws_root), tree_root):
                    if not anchor:
                        continue
                    sib = os.path.normpath(os.path.join(anchor, path_candidate))
                    v = _version_of_sibling(sib)
                    tried.append((sib, v))
                    if v:
                        entry['version'] = v
                        break
                if 'version' not in entry:
                    problems.append(f"{section}: '{dep}' path dep {path_candidate} unresolvable; dropped")
                    del tbl[dep]
                    continue
            # drop path keys that came along from workspace.dependencies
            entry.pop('path', None)
            if 'version' not in entry and 'git' not in entry:
                problems.append(f"{section}: '{dep}' has no version; dropped")
                del tbl[dep]
                continue
            tbl[dep] = entry

    for key in ('dependencies', 'build-dependencies', 'dev-dependencies'):
        resolve_dep_table(data.get(key), key)
    tgt = data.get('target')
    if isinstance(tgt, dict):
        for cfg, tdict in list(tgt.items()):
            if not isinstance(tdict, dict):
                continue
            for key in ('dependencies', 'build-dependencies', 'dev-dependencies'):
                resolve_dep_table(tdict.get(key), f'target.{cfg}.{key}')

    with open(path, 'wb') as f:
        tomli_w.dump(data, f)
    return problems
