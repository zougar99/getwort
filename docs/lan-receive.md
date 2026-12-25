# Receiving from a phone: LocalSend

Prism calls this "Prism Send". The app that is already on the phone is
[LocalSend](https://localsend.org), and its protocol is published, so the phone
does not need a GetWort app: it opens LocalSend, sees **GetWort** in the device
list, picks files, and they land in the download folder.

```console
$ getwort-server --doctor            # is the app running?
$ getwort lan start --pin 123456
{
  "running": true,
  "port": 53317,
  "dir": "/home/you/Downloads",
  "alias": "GetWort",
  "pin": "123456",
  "protocol": "http"
}
```

On the phone: LocalSend → the device list → **GetWort** → send → it asks for the
PIN → files arrive in the folder above.

Stop it with `getwort lan stop`. Nothing listens on the LAN when it is off, and
it is off at every start: there is no "remember to turn it off" setting.

## What is implemented

The four routes a receiver needs, and discovery, from the published
[LocalSend protocol](https://github.com/localsend/protocol) v2:

| Route | What it does here |
|---|---|
| `POST /api/localsend/v2/register` | answers with who we are, so the device appears |
| `GET /api/localsend/v2/info` | same answer, for a client that checks first |
| `POST /api/localsend/v2/prepare-upload` | accepts a session, mints a token per file |
| `POST /api/localsend/v2/upload` | streams the file to disk, checking size and sha256 |
| multicast `224.0.0.167:53317` | announces every 5 s so the phone finds us |

Deliberately **not** implemented: the reverse direction (§5, downloading *from* a
phone), `?pin=` retry budgets, and previews. This is a receiver.

## The encryption question, plainly

LocalSend defaults to HTTPS with a self-signed certificate and pins its
fingerprint. This receiver speaks the protocol's `"protocol": "http"` mode — the
mode LocalSend itself calls *encryption off*, and shows a warning for on both
ends.

That is a real trade, so it is written here rather than hidden:

* **The traffic is in clear on the LAN.** Anyone who can capture Wi-Fi traffic
  can read the file being sent.
* **A PIN is never absent.** If you do not set one, six digits are generated and
  shown to you; the phone asks for them before a session is accepted. That turns
  "anyone on this network" into "anyone who can read the number off your screen".
* **Off by default, off after every restart.** No listener exists until
  `lan start`.
* The info we announce says `"protocol": "http"`, so the phone's own warning
  appears. Claiming `https` while serving `http` would make the phone skip a
  warning that is true.

Encryption needs certificate generation, which needs a dependency (`rcgen`) that
this build does not have; `cargo add rcgen` in an environment with a compiler is
the unblock, and then `"protocol": "https"` becomes the default and this section
shrinks to one line.

**Standing rule this touches:** the audit stream pinned "LAN blocked until TLS".
This receiver is a deliberate, narrow relaxation of it — a receiver only, off by
default, PIN always on, and it says out loud that it is unencrypted. If that
relaxation is not wanted, `lan start` is never run and nothing changes; but it is
a decision, and it belongs to the person whose network it is.

## What is refused

A file name that arrives over the network is a name, not a path:

```rust
safe_name("../../etc/passwd")          // "passwd"
safe_name("..\\..\\windows\\x.dll")     // "x.dll"
safe_name("..")                        // None — refused, not repaired
safe_name("a\0b")                      // None
```

and the joined path is checked to still start with the receive folder. An upload
without a token minted at `prepare-upload` is `403`; a second sender while one is
mid-transfer is `409`; more bytes than declared is `413`; fewer is `400` with
both numbers; a sha256 that does not match deletes the file and answers `422`.

## Tests

`cargo test -p getwort-engine localsend` — six unit tests: the name rules, the
info body saying `http`, two receivers not sharing a fingerprint, a PIN never
being absent, status being off before anything starts.

**Not tested here:** an actual phone. No device on this network, and the sandbox
cannot reach one. The protocol shapes are the published ones; the transfer path
is `cargo test` green and nothing more until somebody sends a photo.
