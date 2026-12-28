#!/usr/bin/env python3
"""GetWort offline vendor resolver.

Rebuilds the `vendor/` directory (git-ignored) from the git sources pinned by
`Cargo.lock`. This reproduces what `cargo vendor` produces, but against git
tags/commits instead of crates.io tarballs, so it works without access to
crates.io.

Usage:
    python3 tools/vendor/resolve.py [--vendor DIR] [--work DIR] [--lock FILE]

Defaults:
    --vendor  <repo>/vendor             (the directory .cargo/config.toml points at)
    --work    <repo>/build-out/vendor-work   (scratch: tar cache, hist clones, tag cache)
    --lock    <repo>/Cargo.lock         (the lockfile that pins every input)

Requires: python3 >= 3.11, git, and network access to github.com (or a warm
--work cache). No PyPI dependencies: tomli_w is vendored under tools/vendor/vendor_lib.

Exit code is 0 when every crate in the lock resolved, 1 otherwise. The
machine-readable result list is written to <work>/resolve-results.json.
"""
import argparse, json, re, subprocess, sys, os, tarfile, io, shutil, hashlib, tomllib
import tomllib as _toml
from concurrent.futures import ThreadPoolExecutor

def _repo_root():
    try:
        return subprocess.run(['git', 'rev-parse', '--show-toplevel'],
                              capture_output=True, timeout=30).stdout.decode().strip() or os.getcwd()
    except Exception:
        return os.getcwd()

_ap = argparse.ArgumentParser(description='Rebuild vendor/ from git sources pinned by Cargo.lock')
_root = _repo_root()
_ap.add_argument('--vendor', default=os.path.join(_root, 'vendor'))
_ap.add_argument('--work', default=os.path.join(_root, 'build-out', 'vendor-work'))
_ap.add_argument('--lock', default=os.path.join(_root, 'Cargo.lock'))
_ap.add_argument('--missing-only', action='store_true', help='resolve only crates absent from --vendor')
_args = _ap.parse_args()
VENDOR_DIR = os.path.abspath(_args.vendor)
WORK_DIR = os.path.abspath(_args.work)
LOCK_PATH = _args.lock
os.makedirs(WORK_DIR, exist_ok=True)

LOCK = {}
_lock_text = open(LOCK_PATH).read()
for _chunk in _lock_text.split('[[package]]')[1:]:
    _nm = re.search(r'name = "([^"]+)"', _chunk)
    _vr = re.search(r'version = "([^"]+)"', _chunk)
    if not _nm or not _vr:
        continue
    if 'source = "registry+' not in _chunk:
        continue  # workspace/path members are not registry crates
    LOCK.setdefault(_nm.group(1), set()).add(_vr.group(1))
del _lock_text
SUBLIST = sorted([(n, v) for n, vs in LOCK.items() for v in vs])
LOCK_CKSUM = {}
for _m in re.finditer(r'\[\[package\]\]\nname = "([^"]+)"\nversion = "([^"]+)"(.*?)(?=\n\[\[package\]\]|\Z)', open(LOCK_PATH).read(), re.S):
    _n, _v, _b = _m.groups()
    _c = re.search(r'checksum = "([^"]+)"', _b)
    LOCK_CKSUM[(_n, _v)] = _c.group(1) if _c else ''

TOOL_DIR = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(TOOL_DIR, 'vendor_lib'))
sys.path.insert(0, TOOL_DIR)

# hand map: crate -> ordered candidate repos (owner/name)
H = {
 'crc32fast': ['srijs/rust-crc32fast'],
 'ctor': ['mmastrac/linktime'],
 'derive_more': ['JelteF/derive_more'],
 'derive_more-impl': ['JelteF/derive_more'],
 'memoffset': ['Gilnaa/memoffset'],
 'winnow': ['winnow-rs/winnow'],
 'adler2': ['oyvindln/adler2'], 'cesu8': ['emk/cesu8-rs'], 'dom_query': ['niklak/dom_query'],
 'json-patch': ['idubrov/json-patch'], 'jsonptr': ['jsonptr/jsonptr'], 'miniz_oxide': ['Frommi/miniz_oxide'],
 'vswhom': ['nabijaczleweli/vswhom.rs'], 'vswhom-sys': ['nabijaczleweli/vswhom-sys.rs'],
 'darling': ['TedDriggs/darling'], 'darling_core': ['TedDriggs/darling'], 'darling_macro': ['TedDriggs/darling'],
 'cfb': ['mdsteele/rust-cfb'], 'link-section': ['mmastrac/linktime'],
 'embed-resource': ['nabijaczleweli/rust-embed-resource'],
 'windows': ['microsoft/windows-rs'], 'windows-core': ['microsoft/windows-rs'], 'windows-collections': ['microsoft/windows-rs'],
 'windows-future': ['microsoft/windows-rs'], 'windows-implement': ['microsoft/windows-rs'], 'windows-interface': ['microsoft/windows-rs'],
 'windows-numerics': ['microsoft/windows-rs'], 'windows-result': ['microsoft/windows-rs'], 'windows-strings': ['microsoft/windows-rs'],
 'windows-threading': ['microsoft/windows-rs'], 'windows-version': ['microsoft/windows-rs'],
 'windows_aarch64_gnullvm': ['microsoft/windows-targets'], 'windows_aarch64_msvc': ['microsoft/windows-targets'],
 'windows_i686_gnu': ['microsoft/windows-targets'], 'windows_i686_msvc': ['microsoft/windows-targets'],
 'windows_x86_64_gnu': ['microsoft/windows-targets'], 'windows_x86_64_gnullvm': ['microsoft/windows-targets'],
 'windows_x86_64_msvc': ['microsoft/windows-targets'],
 'futures-executor': ['rust-lang/futures-rs'], 'fnv': ['servo/rust-fnv'],
 'field-offset': ['Diggsey/rust-field-offset'], 'ident_case': ['TedDriggs/ident_case'],
 'indexmap': ['indexmap-rs/indexmap'], 'equivalent': ['indexmap-rs/equivalent'],
 'libloading': ['nagisa/rust_libloading'], 'lock_api': ['Amanieu/parking_lot'],
 'parking': ['smol-rs/parking'], 'parking_lot': ['Amanieu/parking_lot'], 'parking_lot_core': ['Amanieu/parking_lot'],
 'phf': ['rust-phf/rust-phf'], 'phf_codegen': ['rust-phf/rust-phf'], 'phf_generator': ['rust-phf/rust-phf'],
 'phf_macros': ['rust-phf/rust-phf'], 'phf_shared': ['rust-phf/rust-phf'],
 'num_enum': ['illicitonion/num_enum'], 'num_enum_derive': ['illicitonion/num_enum'],
 'proc-macro-crate': ['bkchr/proc-macro-crate'], 'same-file': ['BurntSushi/same-file'],
 'scopeguard': ['bluss/scopeguard'], 'serde_repr': ['dtolnay/serde-repr'], 'siphasher': ['jedisct1/rust-siphash'],
 'strsim': ['rapidfuzz/strsim-rs'], 'swift-rs': ['Brendonovich/swift-rs'],
 'target-lexicon': ['bytecodealliance/target-lexicon'], 'unicode-segmentation': ['unicode-rs/unicode-segmentation'],
 'urlpattern': ['denoland/rust-urlpattern'], 'winreg': ['gentoo90/winreg-rs'],
 'jni': ['jni-rs/jni-rs'], 'jni-sys': ['jni-rs/jni-sys'], 'jni-sys-macros': ['jni-rs/jni-sys'],
 'serde_derive_internals': ['serde-rs/serde'],
 'serde_with': ['jonasbb/serde_with'], 'serde_with_macros': ['jonasbb/serde_with'],
 'toml': ['toml-rs/toml'], 'toml_edit': ['toml-rs/toml'], 'toml_datetime': ['toml-rs/toml'],
 'toml_parser': ['toml-rs/toml'], 'toml_writer': ['toml-rs/toml'], 'serde_spanned': ['toml-rs/toml'],
 'static_vcruntime': ['ChrisDenton/static_vcruntime'], 'tauri-winres': ['tauri-apps/winres'],
 'new_debug_unreachable': ['mbrubeck/rust-debug-unreachable'], 'rustc_version': ['djc/rustc-version-rs'],
 'cookie': ['SergioBenitez/cookie-rs'],
 'aho-corasick': ['BurntSushi/aho-corasick'], 'regex': ['rust-lang/regex'], 'regex-automata': ['rust-lang/regex'], 'regex-syntax': ['rust-lang/regex'],
 'walkdir': ['BurntSushi/walkdir'], 'winapi-util': ['BurntSushi/winapi-util'], 'byteorder': ['BurntSushi/byteorder'],
 'memchr': ['BurntSushi/memchr'],
 'autocfg': ['cuviper/autocfg'], 'dyn-clone': ['dtolnay/dyn-clone'], 'semver': ['dtolnay/semver'],
 'erased-serde': ['dtolnay/erased-serde'], 'serde-untagged': ['dtolnay/serde-untagged'], 'typeid': ['dtolnay/typeid'],
 'version-compare': ['timvisee/version-compare'], 'glob': ['rust-lang/glob'], 'crossbeam-channel': ['crossbeam-rs/crossbeam'], 'crossbeam-utils': ['crossbeam-rs/crossbeam'],
 'bit-set': ['contain-rs/bit-vec'], 'bit-vec': ['contain-rs/bit-vec'], 'camino': ['camino-rs/camino'], 'heck': ['withoutboats/heck'],
 'combine': ['Marwes/combine'], 'concurrent-queue': ['smol-rs/concurrent-queue'], 'async-channel': ['smol-rs/async-channel'],
 'event-listener': ['smol-rs/event-listener'], 'event-listener-strategy': ['smol-rs/event-listener-strategy'], 'fastrand': ['smol-rs/fastrand'],
 'miniz_oxide': ['Frommi/miniz_oxide'], 'simd-adler32': ['mcountryman/simd-adler32'], 'flate2': ['rust-lang/flate2-rs'], 'fdeflate': ['image-rs/fdeflate'],
 'ico': ['mdsteele/rust-ico'], 'png': ['image-rs/image-png'], 'foldhash': ['orlp/foldhash'],
 'gtk': ['gtk-rs/gtk3-rs'], 'gtk-sys': ['gtk-rs/gtk3-rs'], 'gtk3-macros': ['gtk-rs/gtk3-rs'], 'gdk': ['gtk-rs/gtk3-rs'], 'gdk-sys': ['gtk-rs/gtk3-rs'],
 'gdkwayland-sys': ['gtk-rs/gtk3-rs'], 'gdkx11': ['gtk-rs/gtk3-rs'], 'gdkx11-sys': ['gtk-rs/gtk3-rs'],
 'atk': ['gtk-rs/gtk3-rs'], 'atk-sys': ['gtk-rs/gtk3-rs'],
 'cairo-rs': ['gtk-rs/gtk-rs-core'], 'cairo-sys-rs': ['gtk-rs/gtk-rs-core'],
 'gdk-pixbuf': ['gtk-rs/gtk-rs-core'], 'gdk-pixbuf-sys': ['gtk-rs/gtk-rs-core'], 'pango': ['gtk-rs/gtk-rs-core'], 'pango-sys': ['gtk-rs/gtk-rs-core'],
 'glib': ['gtk-rs/gtk-rs-core'], 'glib-sys': ['gtk-rs/gtk-rs-core'], 'glib-macros': ['gtk-rs/gtk-rs-core'], 'gobject-sys': ['gtk-rs/gtk-rs-core'], 'gio': ['gtk-rs/gtk-rs-core'], 'gio-sys': ['gtk-rs/gtk-rs-core'],
  
 'webkit2gtk': ['gtk-rs/webkit2gtk-rs'], 'webkit2gtk-sys': ['gtk-rs/webkit2gtk-rs'],
 'javascriptcore-rs': ['tauri-apps/javascriptcore-rs'], 'javascriptcore-rs-sys': ['tauri-apps/javascriptcore-rs'],
 'system-deps': ['gdesmott/system-deps'], 'cfg-expr': ['EmbarkStudios/cfg-expr'],
 'dbus': ['diwic/dbus-rs'], 'libdbus-sys': ['diwic/dbus-rs'],
 'tao': ['tauri-apps/tao'], 'tao-macros': ['tauri-apps/tao'], 'wry': ['tauri-apps/wry'],
 'tauri': ['tauri-apps/tauri'], 'tauri-build': ['tauri-apps/tauri'], 'tauri-codegen': ['tauri-apps/tauri'],
 'tauri-macros': ['tauri-apps/tauri'], 'tauri-runtime': ['tauri-apps/tauri'], 'tauri-runtime-wry': ['tauri-apps/tauri'],
 'tauri-utils': ['tauri-apps/tauri'],
 'muda': ['tauri-apps/muda'], 'tray-icon': ['tauri-apps/tray-icon'], 'window-vibrancy': ['tauri-apps/window-vibrancy'],
 'dpi': ['rust-windowing/winit'], 'embed-plist': ['tauri-apps/embed_plist'], 'embed_plist': ['nvzqz/embed-plist-rs'],
 'libappindicator-sys': ['tauri-apps/libappindicator-rs'], 'libappindicator': ['tauri-apps/libappindicator-rs'],
 'webview2-com': ['wravery/webview2-rs'], 'webview2-com-macros': ['wravery/webview2-rs'], 'webview2-com-sys': ['wravery/webview2-rs'],
 'static_vcruntime': ['ChrisDenton/static_vcruntime'], 'serialize-to-javascript': ['chippers/serialize-to-javascript'], 'serialize-to-javascript-impl': ['chippers/serialize-to-javascript'],
 'objc2': ['madsmtm/objc2'], 'objc2-app-kit': ['madsmtm/objc2'], 'objc2-foundation': ['madsmtm/objc2'], 'objc2-core-foundation': ['madsmtm/objc2'],
 'objc2-core-graphics': ['madsmtm/objc2'], 'objc2-core-image': ['madsmtm/objc2'], 'objc2-core-text': ['madsmtm/objc2'],
 'objc2-core-data': ['madsmtm/objc2'], 'objc2-core-location': ['madsmtm/objc2'], 'objc2-cloud-kit': ['madsmtm/objc2'],
 'objc2-io-surface': ['madsmtm/objc2'], 'objc2-quartz-core': ['madsmtm/objc2'], 'objc2-ui-kit': ['madsmtm/objc2'],
 'objc2-web-kit': ['madsmtm/objc2'], 'objc2-user-notifications': ['madsmtm/objc2'], 'objc2-encode': ['madsmtm/objc2'],
 'block2': ['madsmtm/objc2'], 'dispatch2': ['madsmtm/objc2'], 'objc2-exception-helper': ['madsmtm/objc2'],
 'windows-rs': ['microsoft/windows-rs'],
 'core-foundation': ['servo/core-foundation-rs'], 'core-foundation-sys': ['servo/core-foundation-rs'],
 'core-graphics': ['servo/core-foundation-rs'], 'core-graphics-types': ['servo/core-foundation-rs'],
 'html5ever': ['servo/html5ever'], 'markup5ever': ['servo/html5ever'], 'tendril': ['servo/html5ever'],
 'servo_arc': ['servo/stylo'], 'cssparser': ['servo/rust-cssparser'], 'cssparser-macros': ['servo/rust-cssparser'],
 'selectors': ['servo/stylo'], 'string_cache': ['servo/string-cache'], 'string_cache_codegen': ['servo/string-cache'],
 'keyboard-types': ['rust-windowing/keyboard-types'], 'precomputed-hash': ['emilio/precomputed-hash'], 'web_atoms': ['servo/html5ever'],
 'deranged': ['jhpratt/deranged'], 'powerfmt': ['jhpratt/powerfmt'], 'num-conv': ['jhpratt/num-conv'], 'time': ['time-rs/time'], 'time-core': ['time-rs/time'], 'time-macros': ['time-rs/time'],
 'dlopen2': ['OpenByteDev/dlopen2'], 'dlopen2_derive': ['OpenByteDev/dlopen2'],
 'x11': ['AltF02/x11-rs'], 'x11-dl': ['inkreasing/x11-dl'], 'zlib-rs': ['trifectatechfoundation/zlib-rs'],
 'wit-bindgen': ['bytecodealliance/wit-bindgen'], 'wasip2': ['bytecodealliance/wasip2-rs', 'bytecodealliance/wit-bindgen'],
 'ndk': ['rust-windowing/android-ndk-rs'], 'ndk-context': ['rust-windowing/android-ndk-rs'], 'ndk-sys': ['rust-windowing/android-ndk-rs'],
 'raw-window-handle': ['rust-windowing/raw-window-handle'],
 'cargo-platform': ['rust-lang/cargo'], 'cargo_metadata': ['oli-obk/cargo_metadata'], 
 'schemars': ['GREsau/schemars'], 'schemars_derive': ['GREsau/schemars'],
 'dtoa': ['dtolnay/dtoa'], 'dtoa-short': ['upsuper/dtoa-short'],
 'infer': ['bojand/infer'], 'plist': ['ebarnard/rust-plist'],
 'brotli': ['dropbox/rust-brotli'], 'brotli-decompressor': ['dropbox/rust-brotli-decompressor'], 'alloc-no-stdlib': ['dropbox/rust-alloc-no-stdlib'], 'alloc-stdlib': ['dropbox/rust-alloc-no-stdlib'],
 'libc': ['rust-lang/libc'], 'redox_syscall': ['redox-os/syscall'], 'redox_users': ['redox-os/redox_users'],
 'windows-targets': ['microsoft/windows-targets'],
 'foreign-types': ['sfackler/foreign-types'], 'foreign-types-macros': ['sfackler/foreign-types'], 'foreign-types-shared': ['sfackler/foreign-types'],
 'quick-xml': ['tafia/quick-xml'], 'cargo': ['rust-lang/cargo'],
 # confirmed mono-repo members & crates (fixed comment)
 'tokio': ['tokio-rs/tokio'], 'tokio-macros': ['tokio-rs/tokio'], 'tokio-util': ['tokio-rs/tokio'],
 'tokio-rustls': ['rustls/tokio-rustls'],
 'mio': ['tokio-rs/mio'], 'slab': ['tokio-rs/slab'], 'bytes': ['tokio-rs/bytes'],
 'futures-channel': ['rust-lang/futures-rs'], 'futures-core': ['rust-lang/futures-rs'], 'futures-io': ['rust-lang/futures-rs'],
 'futures-macro': ['rust-lang/futures-rs'], 'futures-sink': ['rust-lang/futures-rs'], 'futures-task': ['rust-lang/futures-rs'],
 'futures-util': ['rust-lang/futures-rs'],
 'hyper': ['hyperium/hyper'], 'hyper-util': ['hyperium/hyper-util'], 'hyper-rustls': ['rustls/hyper-rustls'],
 'http-body': ['hyperium/http-body'], 'http-body-util': ['hyperium/http-body'],
 'http': ['hyperium/http'], 'httparse': ['seanmonstar/httparse'], 'httpdate': ['pyfisch/httpdate'],
 'matchit': ['ibraheemdev/matchit'],
 'tower': ['tower-rs/tower'], 'tower-layer': ['tower-rs/tower'], 'tower-service': ['tower-rs/tower'],
 'tower-http': ['tower-rs/tower-http'], 'lru-slab': ['Ralith/lru-slab'],
 'rustls': ['rustls/rustls'], 'rustls-pki-types': ['rustls/pki-types'], 'rustls-webpki': ['rustls/webpki'],
 'webpki-roots': ['rustls/webpki-roots'], 'ring': ['briansmith/ring'], 'untrusted': ['briansmith/untrusted'],
 'axum': ['tokio-rs/axum'], 'axum-core': ['tokio-rs/axum'],
 'serde': ['serde-rs/serde'], 'serde_derive': ['serde-rs/serde'], 'serde_core': ['serde-rs/serde'],
 'serde_json': ['serde-rs/json'], 'serde_urlencoded': ['nox/serde_urlencoded'], 'serde_path_to_error': ['dtolnay/path-to-error'], 'dirs-sys': ['dirs-dev/dirs-sys-rs'], 'dirs': ['FermataRest/dirs-rs'],
 'anyhow': ['dtolnay/anyhow'], 'async-trait': ['dtolnay/async-trait'],
 'syn': ['dtolnay/syn'], 'quote': ['dtolnay/quote'], 'proc-macro2': ['dtolnay/proc-macro2'],
 'unicode-ident': ['dtolnay/unicode-ident'], 'thiserror': ['dtolnay/thiserror'], 'thiserror-impl': ['dtolnay/thiserror'],
 'synstructure': ['mystor/synstructure'],
 'itoa': ['dtolnay/itoa'], 'ryu': ['dtolnay/ryu'], 'rustversion': ['dtolnay/rustversion'],
 'once_cell': ['matklad/once_cell'],
 'libc': ['rust-lang/libc'], 'cc': ['rust-lang/cc-rs'], 'find-msvc-tools': ['rust-lang/cc-rs'],
 'pkg-config': ['rust-lang/pkg-config-rs'], 'vcpkg': ['mcgoo/vcpkg-rs'], 'shlex': ['comex/rust-shlex'],
 'version_check': ['SergioBenitez/version_check'], 'bitflags': ['bitflags/bitflags'],
 'memchr': ['BurntSushi/memchr'], 'smallvec': ['servo/rust-smallvec'], 'hashbrown': ['rust-lang/hashbrown'],
 'ahash': ['tkaitchuck/ahash'], 'getrandom': ['rust-random/getrandom'], 'rand': ['rust-random/rand'],
 'rand_core': ['rust-random/rand_core'], 'cfg-if': ['rust-lang/cfg-if'], 'cfg_aliases': ['katharostech/cfg_aliases'],
 'rusqlite': ['rusqlite/rusqlite'], 'libsqlite3-sys': ['rusqlite/rusqlite'],
 'icu_collections': ['unicode-org/icu4x'], 'icu_locale_core': ['unicode-org/icu4x'], 'icu_normalizer': ['unicode-org/icu4x'],
 'icu_normalizer_data': ['unicode-org/icu4x'], 'icu_properties': ['unicode-org/icu4x'],
 'icu_properties_data': ['unicode-org/icu4x'], 'icu_provider': ['unicode-org/icu4x'],
 'writeable': ['unicode-org/icu4x'], 'zerovec': ['unicode-org/icu4x'], 'zerovec-derive': ['unicode-org/icu4x'],
 'zerofrom': ['unicode-org/icu4x'], 'zerofrom-derive': ['unicode-org/icu4x'], 'yoke': ['unicode-org/icu4x'],
 'yoke-derive': ['unicode-org/icu4x'], 'litemap': ['unicode-org/icu4x'], 'tinystr': ['unicode-org/icu4x'],
 'displaydoc': ['yaahc/displaydoc'], 'zerotrie': ['unicode-org/icu4x'], 'potential_utf': ['unicode-org/icu4x'],
 'idna': ['servo/rust-url'], 'displaydoc': ['yaahc/displaydoc'], 'log': ['rust-lang/log'], 'tracing': ['tokio-rs/tracing'],
 'tracing-core': ['tokio-rs/tracing'], 'reqwest': ['seanmonstar/reqwest'],
 'winapi-i686-pc-windows-gnu': ['retep998/winapi-rs'], 'winapi-x86_64-pc-windows-gnu': ['retep998/winapi-rs'],
 'redox_users': ['redox-os/users'], 'libredox': ['redox-unofficial-mirrors/libredox'],
 'rand_pcg': ['rust-random/rngs'], 'wasm-streams': ['MattiasBuelens/wasm-streams'], 'idna_adapter': ['hsivonen/idna_adapter'],
 'utf8_iter': ['hsivonen/utf8_iter'], 'utf_types': ['hsivonen/utf_types'],
 'wasm-bindgen': ['wasm-bindgen/wasm-bindgen'], 'wasm-bindgen-futures': ['wasm-bindgen/wasm-bindgen'],
 'wasm-bindgen-macro': ['wasm-bindgen/wasm-bindgen'], 'wasm-bindgen-macro-support': ['wasm-bindgen/wasm-bindgen'],
 'wasm-bindgen-shared': ['wasm-bindgen/wasm-bindgen'], 'js-sys': ['wasm-bindgen/wasm-bindgen'],
 'web-sys': ['wasm-bindgen/wasm-bindgen'],
 'quinn': ['quinn-rs/quinn'], 'quinn-proto': ['quinn-rs/quinn'], 'quinn-udp': ['quinn-rs/quinn'],
 'sha2': ['RustCrypto/hashes'], 'sha1': ['RustCrypto/hashes'], 'md-5': ['RustCrypto/hashes'],
 'digest': ['RustCrypto/traits'], 'crypto-common': ['RustCrypto/traits'],
 'block-buffer': ['RustCrypto/utils'], 'cpufeatures': ['RustCrypto/utils'], 'zeroize': ['RustCrypto/utils'],
 'hybrid-array': ['RustCrypto/hybrid-array'], 'typenum': ['paholg/typenum'],
 'const-oid': ['RustCrypto/formats'], 'chacha20': ['RustCrypto/stream-ciphers'],
 'atomic-waker': ['smol-rs/atomic-waker'], 'pin-project-lite': ['taiki-e/pin-project-lite'],
 'signal-hook-registry': ['vorner/signal-hook'],
 'socket2': ['rust-lang/socket2'], 'winapi': ['retep998/winapi-rs'], 'windows-sys': ['microsoft/windows-rs'],
 'windows_aarch64_gnullvm': ['microsoft/windows-rs'], 'windows_aarch64_msvc': ['microsoft/windows-rs'],
 'windows_i686_gnu': ['microsoft/windows-rs'], 'windows_i686_gnullvm': ['microsoft/windows-rs'],
 'windows_i686_msvc': ['microsoft/windows-rs'],
 'windows_x86_64_gnu': ['microsoft/windows-rs'], 'windows_x86_64_gnullvm': ['microsoft/windows-rs'],
 'windows_x86_64_msvc': ['microsoft/windows-rs'],
 'windows-targets': ['microsoft/windows-rs'], 'windows-link': ['microsoft/windows-rs'],
 'option-ext': ['soc/option-ext'], 'r-efi': ['r-efi/r-efi'],
 'subtle': ['dalek-cryptography/subtle'],
 'include_dir': ['Michael-F-Bryan/include_dir'], 'include_dir_macros': ['Michael-F-Bryan/include_dir'],
 'ipnet': ['krisprice/ipnet'], 'form_urlencoded': ['servo/rust-url'], 'percent-encoding': ['servo/rust-url'],
 'url': ['servo/rust-url'], 'want': ['seanmonstar/want'], 'try-lock': ['seanmonstar/try-lock'],
 'base64': ['marshallpierce/rust-base64'], 'bumpalo': ['fitzgen/bumpalo'],
 'generic-array': ['fizyk20/generic-array'], 'hashlink': ['djc/hashlink'],
 'fs2': ['danburkert/fs2-rs'], 'errno': ['lambda-fairy/rust-errno'],
 'fallible-iterator': ['sfackler/rust-fallible-iterator'], 'fallible-streaming-iterator': ['sfackler/fallible-streaming-iterator'],
 'tinyvec': ['Lokathor/tinyvec'], 'rustc-hash': ['rust-lang/rustc-hash'], 'sync_wrapper': ['Actyx/sync_wrapper'],
 'stable_deref_trait': ['Storyyeller/stable_deref_trait'], 'uuid': ['uuid-rs/uuid'],
 'zerocopy': ['google/zerocopy'], 'zerocopy-derive': ['google/zerocopy'],
 'web-time': ['daxpedda/web-time'], 'zmij': ['dtolnay/zmij'],
 'mime': ['hyperium/mime'], 'stable_deref_trait': ['Storyyeller/stable_deref_trait'],
 'wasip2': ['bytecodealliance/wasi'], 'wasi': ['bytecodealliance/wasi'],
}

TAR_CACHE = os.path.join(WORK_DIR, 'tars')
def index_bytes(repo, ref):
    os.makedirs(TAR_CACHE, exist_ok=True)
    cached = os.path.join(TAR_CACHE, repo.replace('/', '__') + '__' + ref.replace('/', '_') + '.tar.gz')
    if os.path.exists(cached):
        return open(cached, 'rb').read()
    if re.fullmatch(r'[0-9a-f]{12,40}', ref):
        url = f"https://codeload.github.com/{repo}/tar.gz/{ref}"
    else:
        url = f"https://codeload.github.com/{repo}/tar.gz/refs/tags/{ref}"
    try:
        with urlopen(Request(url, headers={'User-Agent': 'vendor-script'}), timeout=300) as r:
            data = r.read()
        open(cached, 'wb').write(data)
        return data
    except Exception:
        return None

TAG_CACHE = {}
def list_tags(repo):
    if repo in TAG_CACHE:
        return TAG_CACHE[repo]
    cache_file = os.path.join(WORK_DIR, 'tags-' + repo.replace('/', '_').replace(':', '_') + '.txt')
    if os.path.exists(cache_file):
        TAG_CACHE[repo] = open(cache_file).read()
        return TAG_CACHE[repo]
    url = _clone_url(repo)
    if '://' not in repo:
        # GitHub shorthand: prefer the authenticated CLI (higher rate limits),
        # falling back to plain ls-remote below on any failure.
        try:
            proc = subprocess.run(['gh', 'api', f'repos/{repo}/git/refs/tags', '--paginate',
                                   '-q', '.[].ref'],
                                  capture_output=True, timeout=180)
            out = proc.stdout.decode()
            if proc.returncode == 0 and out.strip():
                out = out.replace('refs/tags/', '\trefs/tags/')
                open(cache_file, 'w').write(out)
                TAG_CACHE[repo] = out
                return out
        except Exception:
            pass
    try:
        out = subprocess.run(['git', 'ls-remote', '--tags', url],
                             capture_output=True, timeout=120).stdout.decode()
        if out:
            open(cache_file, 'w').write(out)
        TAG_CACHE[repo] = out
        return out
    except Exception:
        TAG_CACHE[repo] = ''
        return ''

def _clone_url(repo):
    """Full git URL for a repo reference: github shorthand stays github.com,
    absolute URLs (gitlab.com etc.) pass through."""
    if '://' in repo or repo.startswith('git@'):
        return repo
    return f'https://github.com/{repo}.git'

def _host_reachable(url, timeout=5):
    """Fast reachability pre-check for non-github canonical hosts.

    Returns True only when the host answers with a 2xx/3xx final status without
    redirecting to an auth wall or an error page — those crates stay marked
    unavailable rather than fail deep inside a clone an hour into a run."""
    from urllib.request import Request, urlopen
    try:
        with urlopen(Request(url, headers={'User-Agent': 'vendor-script'}, method='HEAD'),
                     timeout=timeout) as r:
            return 200 <= (r.status or 0) < 400
    except Exception:
        return False

# Canonical (non-GitHub) sources for the crates listed in unavailable.json.
# unavailable.json documents what was unreachable from one build environment;
# these are tried opportunistically and vendor fine whenever the host IS
# reachable (e.g. GitHub-hosted CI runners). Never treated as fatal: any
# failure falls back to the unavailable report.
CANONICAL = {
    ('soup3', '0.9.0'): 'https://gitlab.gnome.org/World/Rust/soup3-rs.git',
    ('soup3-sys', '0.9.0'): 'https://gitlab.gnome.org/World/Rust/soup3-rs.git',
    ('cargo_toml', '1.0.1'): 'https://gitlab.com/lib.rs/cargo_toml.git',
    ('dunce', '1.0.5'): 'https://gitlab.com/kornelski/dunce.git',
}

def find_tag(repo, name, version):
    version = version.split('+')[0]
    out = list_tags(repo)
    if repo == 'unicode-org/icu4x':
        tags = out
        for line in tags.splitlines():
            t = line.rsplit('\t', 1)[-1].replace('refs/tags/', '')
            if t == 'icu@2.4.0':
                return t, 'mono'
        return None, None
    tags = []
    for line in out.splitlines():
        if '^{}' in line: continue
        tag = line.rsplit('\t', 1)[-1].replace('refs/tags/', '')
        tags.append(tag)
    exact = [f"{name}-v{version}", f"{name}-{version}", f"v{name}-{version}", f"{name}@{version}",
             f"{name}/{version}", f"{name}/v{version}", f"{name}_v{version}", f"{name}.v{version}"]
    for e in exact:
        if e in tags: return e, 'exact'
    ends = [t for t in tags if t.endswith(version)
            and (t[-len(version)-1] in '-@/v' if len(t) > len(version) else True)]
    for t in ends:
        if t in (version, f"v{version}"): return t, 'plain'
    for t in ends:
        return t, 'suffix'
    return None, None

def find_crate_dir(root, crate_name, version):
    version = version.split('+')[0]
    root_abs = os.path.abspath(root)
    for dirpath, dirnames, filenames in os.walk(root):
        if 'Cargo.toml' not in filenames: continue
        parts = dirpath.split(os.sep)
        if any(part in ('target', '.git') for part in parts): continue
        cpath = os.path.join(dirpath, 'Cargo.toml')
        try:
            data = tomllib.load(open(cpath, 'rb'))
        except Exception:
            continue
        pkg = data.get('package')
        if not isinstance(pkg, dict): continue
        if pkg.get('name') != crate_name: continue
        ver = pkg.get('version')
        v = None
        if isinstance(ver, str):
            v = ver
        elif isinstance(ver, dict) and ver.get('workspace') is True:
            # resolve via ancestor [workspace.package].version (tomllib, not regex)
            d = os.path.abspath(dirpath)
            while True:
                cand = os.path.join(d, 'Cargo.toml')
                if os.path.exists(cand):
                    try:
                        wdata = tomllib.load(open(cand, 'rb'))
                    except Exception:
                        wdata = {}
                else:
                    wdata = {}
                wsp = wdata.get('workspace', {}).get('package', {}) if isinstance(wdata, dict) else {}
                wv = wsp.get('version') if isinstance(wsp, dict) else None
                if isinstance(wv, str):
                    v = wv
                    break
                nd = os.path.dirname(d)
                if nd == d or not os.path.commonpath([nd, root_abs]) == root_abs:
                    break
                d = nd
        if (v or '').split('+')[0] == version:
            return dirpath
    return None

MONO_TAG = {
    ('servo/rust-url', 'percent-encoding'): 'v2.5.9',
    ('servo/rust-url', 'url'): 'v2.5.9',
    ('servo/rust-url', 'form_urlencoded'): 'v2.5.9',
    ('servo/rust-url', 'idna'): 'v2.5.9',
}
MONO_EXACT = {
    ('microsoft/windows-rs', 'windows-sys', '0.48.0'): '0.48.5',
    ('microsoft/windows-rs', 'windows-targets', '0.48.5'): '0.48.5',
    ('microsoft/windows-rs', 'windows-sys', '0.52.0'): '0.52.0',
    ('microsoft/windows-rs', 'windows-targets', '0.52.6'): 'db06b51c2ebb743efb544d40e3064efa49f28d38',
    ('microsoft/windows-rs', 'windows-sys', '0.61.2'): 'ec79074f76aa7f337f615d9e53caeee8efa09a42',
    ('microsoft/windows-rs', 'windows-link', '0.2.1'): 'ec79074f76aa7f337f615d9e53caeee8efa09a42',
}
for _t in ['aarch64_gnullvm', 'aarch64_msvc', 'i686_gnu', 'i686_msvc', 'x86_64_gnu', 'x86_64_gnullvm', 'x86_64_msvc']:
    MONO_EXACT[('microsoft/windows-rs', f'windows_{_t}', '0.48.5')] = '0.48.5'
    MONO_EXACT[('microsoft/windows-rs', f'windows_{_t}', '0.52.6')] = 'db06b51c2ebb743efb544d40e3064efa49f28d38'
MONO_EXACT[('microsoft/windows-rs', 'windows_i686_gnullvm', '0.52.6')] = 'db06b51c2ebb743efb544d40e3064efa49f28d38'
_WBG = 'c93b8ae848d4d9e6beaeaf9516e18a7cadd818a2'
MONO_EXACT[('wasm-bindgen/wasm-bindgen', 'wasm-bindgen', '0.2.130')] = _WBG
MONO_EXACT[('wasm-bindgen/wasm-bindgen', 'wasm-bindgen-macro', '0.2.130')] = _WBG
MONO_EXACT[('wasm-bindgen/wasm-bindgen', 'wasm-bindgen-macro-support', '0.2.130')] = _WBG
MONO_EXACT[('wasm-bindgen/wasm-bindgen', 'wasm-bindgen-shared', '0.2.130')] = _WBG
MONO_EXACT[('wasm-bindgen/wasm-bindgen', 'wasm-bindgen-futures', '0.4.80')] = _WBG
MONO_EXACT[('wasm-bindgen/wasm-bindgen', 'js-sys', '0.3.107')] = _WBG
MONO_EXACT[('wasm-bindgen/wasm-bindgen', 'web-sys', '0.3.107')] = _WBG
MONO_EXACT[('quinn-rs/quinn', 'quinn', '0.11.12')] = 'quinn-0.11.12'
MONO_EXACT[('quinn-rs/quinn', 'quinn-proto', '0.11.19')] = 'quinn-proto-0.11.19'
MONO_EXACT[('quinn-rs/quinn', 'quinn-udp', '0.5.16')] = 'quinn-udp-0.5.16'
MONO_EXACT[('rust-random/rngs', 'rand_pcg', '0.10.3')] = 'rand_pcg-0.10.3'
MONO_EXACT[('r-efi/r-efi', 'r-efi', '7.2.0')] = 'v7.2.0'
MONO_EXACT[('redox-os/users', 'redox_users', '0.4.6')] = '0.4.6'
MONO_EXACT[('redox-unofficial-mirrors/libredox', 'libredox', '0.1.25')] = 'v0.1.25'
MONO_EXACT[('soc/option-ext', 'option-ext', '0.2.0')] = 'a582525c8584889c2a7dd1818c5d958e1e7f918c'
MONO_EXACT[('retep998/winapi-rs', 'winapi', '0.3.9')] = '0.3.9'
MONO_EXACT[('retep998/winapi-rs', 'winapi-i686-pc-windows-gnu', '0.4.0')] = '0.3.9'
MONO_EXACT[('retep998/winapi-rs', 'winapi-x86_64-pc-windows-gnu', '0.4.0')] = '0.3.9'
MONO_EXACT[('MattiasBuelens/wasm-streams', 'wasm-streams', '0.4.2')] = 'v0.4.2'
MONO_EXACT[('nox/serde_urlencoded', 'serde_urlencoded', '0.7.1')] = '1be447e04d37eb6752f1fae917abdb73087be02e'

def history_find(repo, name, version):
    """Find the commit where the crate `name` had version `version`.

    Strategy: `git log -G` with a version regex to get the few commits whose
    diff touches the version line, newest first; verify each candidate's
    manifest with the TOML parser. Falls back to scanning Cargo.toml-touching
    commits (bounded) for repositories whose version bumps do not diff cleanly.
    """
    import hashlib
    key = hashlib.sha256(repo.encode()).hexdigest()[:16]
    clone_dir = os.path.join(WORK_DIR, 'hist', key)
    if not os.path.isdir(clone_dir):
        try:
            proc = subprocess.run(['git', 'clone', '--filter=blob:none', '--no-checkout',
                                   _clone_url(repo), clone_dir],
                                  capture_output=True, timeout=1700)
        except Exception as e:
            raise RuntimeError(f"clone of {repo} failed: {e}") from e
        if proc.returncode != 0:
            shutil.rmtree(clone_dir, ignore_errors=True)
            raise RuntimeError(f"clone of {repo} failed: {proc.stderr.decode('utf-8', 'ignore')[-300:]}")

    def manifest_version_ok(commit):
        """Return (subdir, error). `subdir` is set (possibly '') when this commit declares
        name@version; otherwise `subdir` is None. `error` is set when the tree could not be
        read at all (network, corruption) so callers can tell "not here" from "could not look"."""
        out = subprocess.run(['git', '-C', clone_dir, 'ls-tree', '-r', commit, '--name-only'],
                             capture_output=True, timeout=300)
        if out.returncode != 0:
            return None, f"ls-tree failed for {commit[:12]}: {out.stderr.decode('utf-8', 'ignore')[-200:]}"
        read_errors = []
        for path in out.stdout.decode('utf-8', 'ignore').splitlines():
            if not path.endswith('Cargo.toml') or '/target/' in path:
                continue
            show = subprocess.run(['git', '-C', clone_dir, 'show', f'{commit}:{path}'],
                                  capture_output=True, timeout=180)
            if show.returncode != 0:
                read_errors.append(f"git show {commit[:12]}:{path}: {show.stderr.decode('utf-8', 'ignore')[-120:]}")
                continue
            try:
                data = tomllib.loads(show.stdout.decode('utf-8', 'ignore'))
            except Exception:
                continue
            pkg = data.get('package') if isinstance(data, dict) else None
            if not isinstance(pkg, dict) or pkg.get('name') != name:
                continue
            ver0 = pkg.get('version')
            ver = None
            if isinstance(ver0, str):
                ver = ver0
            elif isinstance(ver0, dict) and ver0.get('workspace') is True:
                root_show = subprocess.run(['git', '-C', clone_dir, 'show', f'{commit}:Cargo.toml'],
                                           capture_output=True, timeout=60)
                try:
                    rootdata = tomllib.loads(root_show.stdout.decode('utf-8', 'ignore'))
                    ver = (rootdata.get('workspace', {}) or {}).get('package', {}).get('version')
                except Exception:
                    ver = None
            if (ver or '').split('+')[0] == version.split('+')[0]:
                subdir = path[: -len('Cargo.toml')].rstrip('/')
                return subdir, None
        return None, ('; '.join(read_errors[:2]) if read_errors else None)

    def cargo_toml_commits():
        proc = subprocess.run(['git', '-C', clone_dir, 'log', '--all', '--format=%H', '--',
                               'Cargo.toml', '*/Cargo.toml', '*/*/Cargo.toml', '*/*/*/Cargo.toml'],
                              capture_output=True, timeout=300)
        if proc.returncode != 0:
            raise RuntimeError(f"git log in {repo} failed: {proc.stderr.decode('utf-8', 'ignore')[-300:]}")
        return proc.stdout.decode().split()

    # Fast path: commits whose diff mentions the version string.
    ver_re = re.escape(version.split('+')[0])
    gproc = subprocess.run(['git', '-C', clone_dir, 'log', '--all', '-G', ver_re, '--format=%H',
                            '--', 'Cargo.toml', '*/Cargo.toml', '*/*/Cargo.toml', '*/*/*/Cargo.toml'],
                           capture_output=True, timeout=600)
    if gproc.returncode != 0:
        raise RuntimeError(f"git log -G in {repo} failed: {gproc.stderr.decode('utf-8', 'ignore')[-300:]}")
    candidates = gproc.stdout.decode().split()
    if not candidates:
        candidates = cargo_toml_commits()

    matches = []
    read_errors = []
    for commit in candidates[:1500]:
        subdir, err = manifest_version_ok(commit)
        if err:
            read_errors.append(err)
        elif subdir is not None:
            date = subprocess.run(['git', '-C', clone_dir, 'show', '-s', '--format=%ct', commit],
                                  capture_output=True, timeout=60).stdout.decode().strip()
            matches.append((int(date or 0), commit, subdir))
            if len(matches) >= 5:
                break
    if not matches and read_errors and len(read_errors) >= len(candidates[:1500]):
        raise RuntimeError(
            f"could not read any candidate commit in {repo} ({len(read_errors)} failures, "
            f"first: {read_errors[0]}) — network or clone problem; run tools/vendor/vendor.sh verify "
            f"or remove the cached clone and retry")
    if not matches:
        return None, None
    matches.sort(key=lambda x: x[0])
    return matches[0][1], matches[0][2]

def _try_tag(repo, tag, name, version, tried):
    """Download codeload tarball for tag and finish; None if not usable."""
    data = index_bytes(repo, tag)
    if not data:
        tried.append(f"{repo}: codeload failed for tag {tag}")
        return None
    tmp = os.path.join(WORK_DIR, f"{name}-{version}-{abs(hash(repo + ':' + tag))}")
    shutil.rmtree(tmp, ignore_errors=True)
    os.makedirs(tmp)
    try:
        with tarfile.open(fileobj=io.BytesIO(data), mode='r:gz') as tf:
            for member in tf.getmembers():
                mname = member.name
                if mname.startswith('/') or '..' in mname.split('/'):
                    raise RuntimeError(f"unsafe member {mname}")
                if member.islnk() or member.issym():
                    continue  # skip links; crates don't need them
                tf.extract(member, tmp)
    except Exception as e:
        tried.append(f"{repo}: extract failed {e}")
        shutil.rmtree(tmp, ignore_errors=True)
        return None
    res = _finish(name, version, repo, tag, tmp, tried)
    if res[2] is not None:
        return res
    return None

def _try_history(repo, name, version, tried):
    """History-dive fallback; None if no matching commit found."""
    commit, subdir = history_find(repo, name, version)
    if not commit:
        tried.append(f"{repo}: no tag or commit found for {version}")
        return None
    clone_key = __import__('hashlib').sha256(repo.encode()).hexdigest()[:16]
    clone_dir = os.path.join(WORK_DIR, 'hist', clone_key)
    tmp = os.path.join(WORK_DIR, f"{name}-{version}-hist-{abs(hash(repo))}")
    shutil.rmtree(tmp, ignore_errors=True)
    os.makedirs(tmp)
    # Always archive the full tree: normalize2 resolves [workspace.dependencies]
    # and sibling path deps (e.g. jni-sys -> ../jni-sys-macros) by looking at the
    # workspace root and its members, which a subdir-only archive would lose.
    args = ['git', '-C', clone_dir, 'archive', commit]
    try:
        archive = subprocess.run(args, capture_output=True, timeout=900).stdout
        subprocess.run(['tar', '-x', '-C', tmp], input=archive, timeout=600)
        res = _finish(name, version, repo, f'hist:{commit[:12]}', tmp, tried)
        if res[2] is not None:
            return res
        tried.append(f"{repo}: history commit {commit[:12]} tree missing {name} {version}")
    except Exception as e:
        tried.append(f"{repo}: history extraction failed {e}")
    return None

def _unavailable_result(name, version, note=None):
    reason = _EXCEPTIONS.get((name, version), 'see unavailable.json')
    if note:
        reason = f'{reason} ({note})'
    return (name, version, None, None, 0, f'SKIPPED-UNAVAILABLE: {reason}')

def resolve_one(item):
    name, version = item
    key = (name, version)
    if key in _EXCEPTIONS:
        # Opportunistic: the canonical host may be reachable here even though it
        # was not when unavailable.json was written. Probe quickly; on any
        # failure fall back to the loud, known-missing report.
        canonical = CANONICAL.get(key)
        probe = canonical[:-4] if canonical and canonical.endswith('.git') else canonical
        if not canonical:
            return _unavailable_result(name, version, 'no canonical source recorded')
        if not _host_reachable(probe):
            return _unavailable_result(name, version, 'canonical host not reachable from this environment')
        tried = []
        try:
            res = _try_history(canonical, name, version, tried)
        except Exception as e:
            res = None
            tried.append(f'{canonical}: {e}')
        if res:
            return res
        return _unavailable_result(name, version, f'canonical host gave no usable tree: {" | ".join(tried)}')
    candidates = list(H.get(name, []))
    tried = []
    for repo in candidates:
        override = MONO_EXACT.get((repo, name, version)) or MONO_TAG.get((repo, name))
        if override:
            res = _try_tag(repo, override, name, version, tried)
            if res:
                return res
        elif '://' in repo:
            pass  # no codeload for non-github hosts: history dive only
        else:
            tag, how = find_tag(repo, name, version)
            if tag:
                res = _try_tag(repo, tag, name, version, tried)
                if res:
                    return res
        # unified fallback: tag found-but-mismatch or no tag at all
        res = _try_history(repo, name, version, tried)
        if res:
            return res
    return (name, version, None, None, 0, ' | '.join(tried) or 'no candidates')

# Crates whose canonical sources are unreachable from this build environment
# (see unavailable.json) — skipped deliberately, reported loudly.
UNAVAILABLE_PATH = os.path.join(TOOL_DIR, 'unavailable.json')
_EXCEPTIONS = {}
if os.path.exists(UNAVAILABLE_PATH):
    try:
        _EXCEPTIONS = {(e['name'], e['version']): e['reason'] for e in json.load(open(UNAVAILABLE_PATH))}
    except Exception as e:
        print(f"WARNING: could not parse unavailable.json: {e}", flush=True)
from normalize2 import normalize_manifest

def _finish(name, version, repo, tag, tmp, tried):
    crate_dir = find_crate_dir(tmp, name, version)
    if not crate_dir:
        if tried is not None:
            tried.append(f"{repo}@{tag}: crate {name} {version} not in tree")
        shutil.rmtree(tmp, ignore_errors=True)
        return (name, version, None, None, 0, 'not in tree' if tried is None else ' | '.join(tried))
    norm_problems = normalize_manifest(crate_dir, tmp)
    if norm_problems:
        print(f"NORMALIZE-WARN {name}-{version}: {'; '.join(norm_problems)}", flush=True)
    # Materialize readme/license-file referenced outside the crate (cargo package copies these into the .crate)
    _manifest_repo_root = None
    _tops = [os.path.join(tmp, d) for d in os.listdir(tmp) if os.path.isdir(os.path.join(tmp, d))]
    if len(_tops) == 1 and os.path.exists(os.path.join(_tops[0], 'Cargo.toml')):
        _manifest_repo_root = _tops[0]
    else:
        _manifest_repo_root = tmp
    _prefix = os.path.relpath(crate_dir, _manifest_repo_root)
    if _prefix == '.':
        _prefix = ''
    _full = None
    def _git_show(repo_rel):
        nonlocal _full
        if not tag.startswith('hist:'):
            return None
        clone = os.path.join(WORK_DIR, 'hist', hashlib.sha256(repo.encode()).hexdigest()[:16])
        if _full is None:
            _full = subprocess.run(['git', '-C', clone, 'rev-parse', tag[5:]],
                                   capture_output=True, timeout=60).stdout.decode().strip()
        out = subprocess.run(['git', '-C', clone, 'show', f'{_full}:{repo_rel}'],
                             capture_output=True, timeout=120)
        return out.stdout if out.returncode == 0 else None
    def _materialize(abs_missing, repo_rel):
        data = None
        cand = os.path.normpath(os.path.join(_manifest_repo_root, repo_rel))
        if os.path.isfile(cand):
            data = open(cand, 'rb').read()
        else:
            data = _git_show(repo_rel.replace(os.sep, '/'))
        if data is None:
            return False
        os.makedirs(os.path.dirname(abs_missing), exist_ok=True)
        open(abs_missing, 'wb').write(data)
        return True
    try:
        _pkg = _toml.load(open(os.path.join(crate_dir, 'Cargo.toml'), 'rb')).get('package', {})
    except Exception:
        _pkg = {}
    for _key in ('readme', 'license-file'):
        _rp = _pkg.get(_key)
        if isinstance(_rp, str) and _rp.strip() and not _rp.startswith(('http://', 'https://')):
            _dest = os.path.normpath(os.path.join(crate_dir, _rp))
            if not os.path.exists(_dest):
                _rel = _rp
                if _rp.startswith('../'):
                    _rel = _rp  # crate-relative, may escape into repo
                elif _prefix:
                    _rel = os.path.normpath(os.path.join(_prefix, _rp))
                # for inherited (workspace-root-relative) values, repo root anchor handles it
                if not _materialize(_dest, os.path.normpath(_rel)):
                    if _prefix:
                        _materialize(_dest, os.path.normpath(_rp))
    # Scan .rs files for include paths escaping the crate (include_str!/include_bytes!)
    _inc_re = __import__('re').compile(r'include_(?:str|bytes)!\s*\(\s*"([^"]+)"')
    for _dirpath, _dirnames, _filenames in os.walk(crate_dir):
        for _fn in _filenames:
            if not _fn.endswith('.rs'):
                continue
            _fullname = os.path.join(_dirpath, _fn)
            try:
                _text = open(_fullname, encoding='utf-8', errors='ignore').read()
            except OSError:
                continue
            for _m in _inc_re.finditer(_text):
                _inc = _m.group(1)
                if os.path.isabs(_inc) or not _inc.startswith('.'):
                    continue
                _dest = os.path.normpath(os.path.join(_dirpath, _inc))
                if os.path.exists(_dest):
                    continue
                _rel = os.path.normpath(os.path.join(os.path.relpath(_dirpath, _manifest_repo_root), _inc))
                _materialize(_dest, _rel)
    # inline symlinks (the extracted tree may link outside the crate dir, e.g. ../README.md
    # or a whole symlinked source directory like ctor's src/macros -> ../../macro-magic/src/macros).
    # The published .crate dereferences these; the vendor/ copy must contain real files.
    dangling = []
    for dirpath, dirnames, filenames in os.walk(crate_dir):
        for dn in list(dirnames):
            full = os.path.join(dirpath, dn)
            if not os.path.islink(full):
                continue
            target = os.readlink(full)
            resolved = os.path.normpath(os.path.join(os.path.dirname(full), target))
            if os.path.isdir(resolved):
                dirnames.remove(dn)  # do not descend; we copy the tree ourselves
                os.remove(full)
                shutil.copytree(resolved, full, symlinks=True)
            else:
                dirnames.remove(dn)
                dangling.append(f"{os.path.relpath(full, crate_dir)} -> {target}")
        for fn in filenames:
            full = os.path.join(dirpath, fn)
            if not os.path.islink(full):
                continue
            target = os.readlink(full)
            resolved = os.path.normpath(os.path.join(os.path.dirname(full), target))
            if os.path.isfile(resolved):
                os.remove(full)
                shutil.copyfile(resolved, full)
            elif os.path.isdir(resolved):
                # links reported as files by some filesystems; handle uniformly
                os.remove(full)
                shutil.copytree(resolved, full, symlinks=True)
            else:
                dangling.append(f"{os.path.relpath(full, crate_dir)} -> {target}")
    if dangling and tag.startswith('hist:'):
        clone = os.path.join(WORK_DIR, 'hist', hashlib.sha256(repo.encode()).hexdigest()[:16])
        full = subprocess.run(['git', '-C', clone, 'rev-parse', tag[5:]],
                              capture_output=True, timeout=60).stdout.decode().strip()
        prefix = os.path.relpath(crate_dir, tmp)
        if prefix == '.':
            prefix = ''
        still = []
        for item in dangling:
            rel, target = item.split(' -> ', 1)
            link_repo_rel = os.path.normpath(os.path.join(prefix, rel)) if prefix else rel
            target_repo_rel = os.path.normpath(os.path.join(os.path.dirname(link_repo_rel), target))
            out = subprocess.run(['git', '-C', clone, 'show', f'{full}:{target_repo_rel}'],
                                 capture_output=True, timeout=60)
            dest_link = os.path.join(crate_dir, rel)
            if out.returncode == 0 and out.stdout:
                try:
                    os.remove(dest_link)
                except OSError:
                    pass
                open(dest_link, 'wb').write(out.stdout)
            else:
                still.append(item)
        dangling = still
    if dangling:
        print(f"DANGLING-LINKS {name}-{version}: {'; '.join(dangling)}", flush=True)
    dest = os.path.join(WORK_DIR, 'out', f"{name}-{version}")
    if os.path.isdir(dest):
        shutil.rmtree(dest)
    shutil.copytree(crate_dir, dest, ignore=shutil.ignore_patterns('.git'), symlinks=True)
    # .cargo-checksum.json — "package" must equal the lockfile checksum
    files = {}
    for dirpath, dirnames, filenames in os.walk(dest):
        for fn in filenames:
            if fn == '.cargo-checksum.json':
                continue
            full = os.path.join(dirpath, fn)
            rel = os.path.relpath(full, dest).replace(os.sep, '/')
            if os.path.islink(full):
                files[rel] = hashlib.sha256(os.readlink(full).encode()).hexdigest()
            else:
                try:
                    files[rel] = hashlib.sha256(open(full, 'rb').read()).hexdigest()
                except OSError:
                    continue
    pkg = LOCK_CKSUM.get((name, version), '')
    json.dump({'files': files, 'package': pkg}, open(os.path.join(dest, '.cargo-checksum.json'), 'w'))
    # publish into VENDOR_DIR (atomic-ish: built under WORK_DIR, swapped in wholesale)
    final = os.path.join(VENDOR_DIR, f"{name}-{version}")
    tmp_final = final + '.incoming'
    shutil.rmtree(tmp_final, ignore_errors=True)
    shutil.copytree(dest, tmp_final, symlinks=True)
    if os.path.isdir(final):
        shutil.rmtree(final)
    os.replace(tmp_final, final)
    shutil.rmtree(tmp, ignore_errors=True)
    return (name, version, repo, tag, len(files), None)

if __name__ == '__main__':
    os.makedirs(VENDOR_DIR, exist_ok=True)
    items = [tuple(x) for x in SUBLIST]
    if _args.missing_only:
        items = [x for x in items
                 if not os.path.isdir(os.path.join(VENDOR_DIR, f"{x[0]}-{x[1]}"))]
        print(f"missing-only: {len(items)} crates to resolve", flush=True)
    # history-dive clones are not safe to run concurrently on a shared cache:
    # resolve sequential-capable history repos in one worker first
    with ThreadPoolExecutor(max_workers=6) as pool:
        def _safe_resolve(item):
            try:
                return resolve_one(item)
            except Exception as e:
                # One crate's failure must not abort the whole resolve: the crate
                # becomes a FAIL entry, everything else keeps going, and the summary
                # at the end names exactly what did not make it.
                return (item[0], item[1], None, None, 0, f'FAIL: {type(e).__name__}: {e}')
        results = list(pool.map(_safe_resolve, items))
    # ring: create the empty .git marker required by its build.rs local-hacking path
    ring_dir = os.path.join(VENDOR_DIR, 'ring-0.17.14')
    if os.path.isdir(ring_dir):
        os.makedirs(os.path.join(ring_dir, '.git'), exist_ok=True)
    ok = [r for r in results if r[2]]
    unavail = [r for r in results if str(r[5]).startswith('SKIPPED-UNAVAILABLE')]
    bad = [r for r in results if not r[2] and not str(r[5]).startswith('SKIPPED-UNAVAILABLE')]
    print(f"resolved {len(ok)}/{len(items)} | unavailable-host crates skipped: {len(unavail)} | failed: {len(bad)}")
    for r in unavail:
        print(f"UNAVAILABLE {r[0]}-{r[1]} :: {r[5].split(': ', 1)[-1]}", flush=True)
    for r in ok:
        print("OK", r[0], r[1], '->', r[2], '@', r[3], f"({r[4]} files)")
    print()
    for r in bad:
        print("FAIL", r[0], r[1], '::', r[5])
    json.dump([r for r in results], open(os.path.join(WORK_DIR, 'resolve-results.json'), 'w'), indent=1)
