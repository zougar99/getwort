# Does the extension work with the app you already have?

The installed app is the **v1.0.2 release**, whose commit is
`04721e21d283f19a900aeefd827abf075ec99480`. This branch carries 100+ commits on
top of that. So the honest question is not "does the extension work" but "does
the extension work **against v1.0.2**".

Answer, from `git show v1.0.2:engine/src/api.rs` compared with `engine/src/api.rs`:

| Route the extension calls | v1.0.2 | this branch | Used for |
|---|---|---|---|
| `GET /api/health` | yes | yes | the port, the version |
| `GET /api/stats` | yes | yes | the counters in the popup |
| `GET /api/downloads` | yes | yes | the badge, the recent list |
| `POST /api/downloads` | yes | yes | queueing a link |
| `POST /api/downloads/actions` | yes | yes | pause-all, resume-all |
| `POST /api/capture` | **no — 404** | yes | the "where do you want it?" dialog |
| `POST /api/video/add` | **no — 404** | yes | resolving an HLS page with yt-dlp |
| `POST /api/pair` | **no — 404** | yes | pairing a token |

`GET /api/health` on v1.0.2 also has no `tokenRequired` and no `capture` object —
it answers `{ok, name, version, engine, downloads, settings, system, stats}`.

## What that meant before this change

- the extension asked `/api/capture`, got a 404, read it as "the app declined",
  and **gave the download back to the browser** — so capture looked broken while
  the app was fine;
- asking the video engine produced "the video engine refused it", with no reason;
- nothing told the user *why*.

## What it does now

1. `offerToEngine` tries `/api/capture`. On **404** it queues the same link
   through `POST /api/downloads` instead (`start: true`, the remembered folder),
   and sets `engineNoCapture` in local storage.
2. The flag is read before the next capture, so the fallback costs one extra
   request **once**, not once per download. `discover` (forced) clears it, so
   updating the app fixes the dialog without touching settings.
3. The popup says one sentence: *"This app is older than the extension:
   downloads queue straight to your folder — it has no save dialog."* No toggle
   is offered that this app cannot honour.
4. A 404 from `/api/video/add` says the app is too old for video resolution
   rather than pretending the engine refused.

## What is still not possible on v1.0.2

- the save dialog, by definition — the route is not in that build;
- pairing (no `/api/pair`);
- anything the 100+ engine commits changed in behaviour: mirror ordering,
  priority handling, the trailer/CRC path, watchers.

**Verified how:** the two `api.rs` files read side by side at the tag and on this
branch; `node --check` on the changed files; 26 behaviour tests still passing.
**Not verified:** a single request against a running v1.0.2 process — there is no
app in this sandbox, and none can be built here.
