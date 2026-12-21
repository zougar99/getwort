# Agents and models: MCP, the CLI, and Hugging Face

Two things Prism has and GetWort did not: an **MCP server** so an agent can drive
the downloader, and **Hugging Face** downloads by name. Both are built on
machinery that already existed here — that was the point.

## 1. MCP — `getwort mcp`

A Model Context Protocol server over stdio (newline-delimited JSON-RPC 2.0,
protocol revision `2024-11-05`). It is a **thin adapter**: every tool maps to a
REST call the UI already makes, so there is one source of truth and an agent
gets exactly the powers a person has. Off by default — nothing starts a server
on its own.

```bash
getwort mcp          # speaks MCP on stdin/stdout
```

It talks to the engine at `GETWORT_HOST:GETWORT_PORT` (default
`127.0.0.1:5178`) with `GETWORT_TOKEN` when the engine requires one. Example
`claude_desktop_config.json`:

```json
{
  "mcpServers": {
    "getwort": {
      "command": "/usr/local/bin/getwort",
      "args": ["mcp"],
      "env": { "GETWORT_TOKEN": "…" }
    }
  }
}
```

### Tools

| Tool | Arguments | What it does |
|---|---|---|
| `add_download` | `url` (required), `dir`, `fileName`, `connections` 1–32, `priority` 0–2, `paused`, `checksum` | Queues a URL; returns the created download |
| `hf_add` | `input` (required), `path`, `dir` | Queues a file from a Hugging Face repository |
| `list_downloads` | `status`, `limit` ≤ 200 | The queue, with only the fields a model needs |
| `check_link` | `url` | HEAD probe: status, size, ranges, latency — no bytes downloaded |
| `server_limits` | — | What GetWort learned per host: sockets in use, learned limits, parked hosts |
| `hash_file` | `path` (required), `algorithm` | The same hashing File DNA uses |

Protocol behaviour worth knowing:

- `initialize` answers with `capabilities.tools` and `serverInfo.version`, so a
  client can show what it is talking to.
- Notifications (`notifications/initialized`, …) are never answered.
- A **tool** failure is `{"isError": true}` with a readable text block — the
  connection stays alive. Only protocol mistakes are JSON-RPC errors:
  `-32700` parse, `-32601` unknown method, `-32602` unknown tool.
- `add_download` without a `url` is answered before the engine is called, with
  the sentence `Pass {"url": "https://…"}`.
- `paused: true` becomes `start: false` — the REST field keeps its own name and
  the tool keeps the one a model is likely to guess.

The tests drive the real server with a fake engine, so the protocol surface is
covered without a network: initialize, tool list, successful call, failing
tool, unknown method/tool, bad JSON, and the missing-url guard.

## 2. Hugging Face — `hf:owner/repo/file`

Prism ships a model browser. GetWort does the part that matters for a download
manager, and reuses everything else:

```bash
getwort hf mlx-community/Llama-3.2-1B-4bit --dry      # list the files
getwort hf mlx-community/Llama-3.2-1B-4bit --path model.safetensors
getwort hf hf:TheBloke/Mistral-7B-Instruct-v0.2-GGUF/mistral-7b.Q4_K_M.gguf
getwort hf https://huggingface.co/openai-community/gpt2/resolve/main/config.json
```

Accepted forms — all of them reduce to `repo + revision + path`:

| Written as | Parsed |
|---|---|
| `hf:owner/repo/path` | revision `main` |
| `hf:owner/repo@rev/path` | that branch, tag or commit |
| `https://huggingface.co/owner/repo/resolve/main/path` | revision `main` |
| `https://huggingface.co/owner/repo/blob/v2/path` | revision `v2` |
| `https://huggingface.co/owner/repo/tree/main/dir` | repository only (a directory) |
| `https://hf-mirror.com/owner/repo/...` | same, on the mirror |

What makes it more than a URL join:

- **The published hash becomes the checksum.** The Hub stores weights with LFS
  and publishes their SHA-256 — `hf.rs` reads it from the tree response and puts
  it in `checksum`, so the ordinary finish path verifies the bytes. Small files
  are plain git blobs with only a SHA-1, so they get no checksum rather than a
  wrong one.
- **Gated repositories work.** A token (Settings → Automation → Hugging Face) is
  sent as a bearer header on the tree call *and* on the download, and nowhere
  else. A 401/403 becomes `that repository is gated: add a token`, not a bare
  `404`.
- **Mirrors are a setting**, because the layout is identical and only the host
  differs.
- The listing is **best effort at queue time**: if the API is unreachable, the
  download still starts, it just arrives without a checksum.

The UI does the same thing without the terminal: paste a Hub link or `hf:…` into
*New download* and a **Hugging Face repository** panel appears, listing the
files with sizes and a `sha256` tag, biggest first.

## 3. Why these two and not torrents

Both of these are *new surfaces over existing machinery*: the queue, the
checksum path, the per-host budget. BitTorrent would be a second engine with its
own state, and FTP a second datapath — those are protocol work, not adapter
work, and are still on the list in [`PRISM-GAP.md`](PRISM-GAP.md) §6.
