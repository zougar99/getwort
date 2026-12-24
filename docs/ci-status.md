# CI: what is blocked, why, and what was run instead

Raw annotation on all five jobs of run `51513102840`:

> The job was not started because recent account payments have failed or your
> spending limit needs to be increased. Please check the 'Billing & plans'
> section in your settings

Every job failed in **0–9 seconds** with that text. Nothing in the repository
caused it.

## Root cause

`gh repo view zougar99/getwort --json isPrivate` → **`isPrivate: true`**.

Actions minutes on a **private** repository are billed against the account's
plan and spending limit. On a **public** repository, standard runners are free.
So the same five jobs would start, for nothing, the moment the repository is
public — and that is a decision about exposure, not about code, so it is not
mine to take.

Checked before even suggesting that: no tracked file matches `.env`, `secret`,
`credential`, `*.pem`, `*.pfx` or `id_rsa`; no tracked file contains a
`ghp_…`, `github_pat_…`, `sk-…`, `AKIA…` or `-----BEGIN … PRIVATE KEY` string.
That covers the working tree at HEAD, not the whole history.

## Reproduced here instead (2 of 5 jobs)

`UI · typecheck + build`:

```
$ npm run typecheck
tsc -b --noEmit                                  (silent = no errors)

$ npm run build
dist/assets/index-B4CqXLMk.js   406.78 kB │ gzip: 119.07 kB
✓ built in 1.70s

$ git diff --exit-code --stat -- web/dist
(no output — the committed bundle matches a fresh build)
```

`Extension · syntax + lint`:

```
$ for f in extension/*.js; do node --check "$f"; done
ok  extension/background.js
ok  extension/clickguard.js
ok  extension/media.js
ok  extension/options.js
ok  extension/popup.js

$ node extension/test/sniffer.test.mjs
26 passed, 0 failed

$ npx web-ext@8 lint --source-dir extension/dist/firefox
errors 0 · notices 0 · warnings 0
```

That is every step of those two jobs, run here, green.

## Not reproducible here (3 of 5)

| Job | Needs | State |
|---|---|---|
| `App · compile (ubuntu-latest)` | `cargo check -p getwort-app` | no toolchain — **BLOCKED** |
| `App · compile (windows-latest)` | the same, on Windows | no toolchain — **BLOCKED** |
| `Engine · tests` | `cargo test` for 101 tests | no toolchain — **BLOCKED** |

The release job (`Installers`) runs only on a tag or a manual dispatch, and it
would be blocked by the same billing rule.

## The three ways forward

| | What | Cost | Who can do it |
|---|---|---|---|
| A | Fix billing / raise the spending limit | money | the account owner |
| B | Make the repository public — free standard runners | code becomes public | the account owner's decision |
| C | `.\build-windows.ps1` on a Windows machine | ~10 minutes, no GitHub | anyone with the toolchain |

Nothing about the branch changes with any of the three: the code is the same
tree in all cases.
