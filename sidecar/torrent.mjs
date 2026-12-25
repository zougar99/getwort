// BitTorrent, in the language that has the library.
//
// The Rust build carries no torrent code and cannot grow one here: adding
// `librqbit` changes `Cargo.toml` and `Cargo.lock`, and this workspace has no
// compiler to regenerate the lock. The protocol is the same either way, so the
// torrent lives in a sidecar and the engine reads its progress from stdout.
//
//   node torrent.mjs <magnet-or-.torrent> <destination-directory>
//
// One JSON object per line, nothing else on stdout:
//
//   {"type":"ready","name":"…","pieces":812,"bytes":1234,"files":["…"]}
//   {"type":"progress","pieces":40,"total":812,"bytes":8123456}
//   {"type":"done","bytes":1234}
//   {"type":"error","message":"…"}
//
// The engine parses exactly those four shapes, so a change here has to be made
// in `engine/src/torrent.rs` too — and `cargo test` fails if the shapes drift.
import torrentStream from 'torrent-stream';

const [source, destination] = process.argv.slice(2);

function say(object) {
  process.stdout.write(`${JSON.stringify(object)}\n`);
}

if (!source || !destination) {
  say({ type: 'error', message: 'usage: node torrent.mjs <magnet|file.torrent> <dir>' });
  process.exit(2);
}

let engine;
try {
  engine = torrentStream(source, {
    path: destination,
    // A phone on the same Wi-Fi is not a swarm: enough connections to make a
    // small torrent work, not so many that a laptop's file handles suffer.
    connections: 50,
  });
} catch (error) {
  say({ type: 'error', message: String(error && error.message ? error.message : error) });
  process.exit(1);
}

let totalPieces = 0;
let totalBytes = 0;
let piecesDone = 0;
let bytesDone = 0;
let lastReport = 0;

engine.on('ready', () => {
  totalPieces = engine.torrent ? engine.torrent.pieces.length : 0;
  totalBytes = engine.files.reduce((sum, file) => sum + file.length, 0);
  say({
    type: 'ready',
    name: engine.torrent ? engine.torrent.name : 'torrent',
    pieces: totalPieces,
    bytes: totalBytes,
    files: engine.files.map((file) => file.name),
  });
});

engine.on('download', (index, buffer) => {
  piecesDone += 1;
  bytesDone += buffer && buffer.length ? buffer.length : 0;
  const now = Date.now();
  // Ten lines a second at most: the engine only needs to be current.
  if (now - lastReport > 100) {
    lastReport = now;
    say({ type: 'progress', pieces: piecesDone, total: totalPieces, bytes: bytesDone });
  }
});

engine.on('idle', () => {
  // No peers and no incoming data: either finished or nobody is seeding. The
  // engine decides which by comparing the byte counts.
  say({ type: 'done', bytes: bytesDone, total: totalBytes });
  engine.destroy();
  process.exit(0);
});

engine.on('error', (error) => {
  say({ type: 'error', message: String(error && error.message ? error.message : error) });
  engine.destroy();
  process.exit(1);
});

process.on('SIGTERM', () => {
  engine.destroy();
  process.exit(0);
});
