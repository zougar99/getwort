# When nothing happens

One command answers this, and it is the same command for every problem:

```console
$ getwort-server --doctor
```

On Windows: `"C:\Program Files\GetWort\getwort-server.exe" --doctor`
from a normal terminal. It prints eight lines and changes nothing.

```
GetWort 1.6.0
  host        com.getwort.host
  binary      /usr/lib/getwort/getwort-server
  firefox id  getwort@local
  app         /usr/bin/getwort
  listening   127.0.0.1:5178
  manifests   2 of 5 written
  problems    none
```

Read it like a chain. The **first** line that is wrong is the answer; the ones
after it are consequences.

| Line | Good | What a bad one means | Fix |
|---|---|---|---|
| `host` | `com.getwort.host` | never varies | — |
| `binary` | a path that exists | the manifest points somewhere else | `--install-native-host <id>` again, after moving nothing |
| `firefox id` | `getwort@local` | the add-on's id must be exactly this | rebuild the extension: `extension/build.sh` sets it |
| `app` | a path | `not found — the host cannot start it` | the app was installed somewhere unusual: set `GETWORT_APP_PATH` to the executable |
| `listening` | `127.0.0.1:5178` | `nothing` | start the app; if it starts and dies, that is the bug, not the extension |
| `manifests` | some written | `0 of N` | `--install-native-host`, or `--fix-native-host` to rewrite what is already there |
| `problems` | `none` | one line per broken link | each line names the file and what is wrong with it |

## The problems that are not in `--doctor`

`--doctor` sees this machine's files, not the browser's memory. Two things it
cannot see:

1. **Site access.** Firefox MV3 does not hand an add-on `<all_urls>` at install.
   Until it is granted, the extension is blind and every capture path is silent.
   The popup shows a banner with the grant button; *Options → Diagnosis* shows
   the state as `Site access: granted` or `NOT granted`.
2. **Which capture path the browser allowed.** Same page, the
   `Capture path:` line: `cancels before the first byte (webRequest blocking)`
   is the good one; `cancels after the browser starts it` means the blocking
   form was refused; `none` means no hook at all.

## The chain, in one place

```
click a link
   ↓
Firefox: is the add-on allowed to see this site?      Options → Diagnosis
   ↓  no → nothing happens at all
the response says "this is a file"                    lastDecision in Diagnosis
   ↓
the add-on asks the engine                            Engine: reachable on 5178
   ↓  no → the browser keeps the file
the engine creates a paused row                       GET /api/downloads has it
   ↓
the add-on cancels the browser's copy                 the file never appears in Downloads
   ↓
now / later / cancel                                  a small window
```

`getwort-server --doctor` covers the middle: the host, the app, the port.
The two ends are in *Options → Diagnosis*, because they happen inside Firefox.

## Sending a report

If a manifest exists but points at an old path or lists an id this build no
longer uses, the app repairs it at startup; `--fix-native-host` does the same
thing on demand and prints what it changed.

The two blocks together are enough to name the failure without a screen share:

1. `getwort-server --doctor` (all eight lines).
2. *Options → Diagnosis* (all five lines).

Anything else — the browser's download list, the app's log — is extra.
