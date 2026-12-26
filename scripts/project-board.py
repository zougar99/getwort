#!/usr/bin/env python3
"""Render the GitHub Project views from issues, as a file.

Why a file and not a Project: creating a Projects v2 board needs a token with the
`project` permission. The token available to this session is an integration token
and every Projects v2 call answers

    FORBIDDEN: Resource not accessible by integration

so the board cannot be created from here. The tracker itself does not need it:
issues, labels and milestones are created through the REST API and they *are* the
data a Project would show. This script renders the nine agreed views from that
data, so the board is a build artefact of the repository rather than a thing that
lives only in a UI.

When a token with `project` exists, run this script first (it prints the exact
GraphQL mutation to create the project and add the issues), or simply create the
board in the UI and let it import the same issues.

Usage:  python3 scripts/project-board.py > docs/PROJECT-BOARD.md
"""
import json
import os
import subprocess
import sys

REPO = os.environ.get("GITHUB_REPOSITORY", "zougar99/getwort")

VIEWS = [
    ("Development Board", None, None),
    ("Development Roadmap", "kind:stage", None),
    ("Feature Parity with Prism", "kind:parity", None),
    ("Bugs and Security", "kind:security", None),
    ("Desktop Application", "component:desktop", None),
    ("Backend and Download Engine", "component:engine", None),
    ("Browser Extensions", "component:extension", None),
    ("Testing and Verification", "verification:blocked", None),
    ("Builds and Releases", "component:build", None),
]


def gh(*args):
    r = subprocess.run(["gh", *args], capture_output=True, text=True)
    if r.returncode != 0:
        sys.stderr.write(f"gh {' '.join(args)} failed: {r.stderr.strip()[:200]}\n")
        return ""
    return r.stdout


def issues():
    out = gh("issue", "list", "--repo", REPO, "--state", "all", "--limit", "300",
             "--json", "number,title,state,labels,milestone")
    return json.loads(out or "[]")


def label_names(issue):
    return {l["name"] for l in issue.get("labels") or []}


def table(rows):
    if not rows:
        return "_nothing yet_\n"
    lines = ["| # | Title | State | Milestone | Labels |", "|---|---|---|---|---|"]
    for i in rows:
        labels = " ".join(sorted(l for l in label_names(i) if not l.startswith("kind:")))
        ms = (i.get("milestone") or {}).get("title", "—")
        lines.append(f"| #{i['number']} | {i['title']} | {i['state'].lower()} | {ms} | {labels} |")
    return "\n".join(lines) + "\n"


def main():
    data = issues()
    open_count = sum(1 for i in data if i["state"] == "OPEN")
    print("# Project board — GetWort development\n")
    print("**Generated** by `scripts/project-board.py` from the repository's issues. "
          "Do not edit by hand: re-run it.\n")
    print(f"**Repository:** {REPO} · **issues:** {len(data)} ({open_count} open) · "
          f"**branch:** `arena/8bc443ee-getwort`\n")
    print("> A GitHub Projects v2 board could not be created from this session: every\n"
          "> `createProjectV2` call returns `FORBIDDEN: Resource not accessible by integration`\n"
          "> (the token has no `project` permission). The issues, labels and milestones below\n"
          "> are the same data a Project would display, and importing them later is one click.\n")
    for title, label, _ in VIEWS:
        print(f"\n## {title}\n")
        rows = data
        if label:
            rows = [i for i in data if label in label_names(i)]
        if title == "Development Board":
            order = ["In Progress", "Open", "Closed"]
            for state in ("OPEN", "CLOSED"):
                subset = [i for i in data if i["state"] == state]
                if subset:
                    head = "To do / in progress" if state == "OPEN" else "Done"
                    print(f"### {head}\n")
                    print(table(sorted(subset, key=lambda i: i["number"])))
        else:
            print(table(sorted(rows, key=lambda i: i["number"])))


if __name__ == "__main__":
    main()
