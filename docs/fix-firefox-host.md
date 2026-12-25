# الحل: الـid ما كيتطابقش

المشكلة كاملة فسطر واحد: **Firefox كيقارن الـid ديال الإضافة مع لستة الـids
اللي فالملف ديال الـhost.** إلا ما كانش فيها ⇒ كيرفض يشغّل الـhost ⇒ الإضافة
كتدير بحالا ما كاين والو، بلا حتى شي error.

```
manifest ديال الإضافة:   getwort@zougar99.github.io
allowed_extensions:      ["getwort@local"]              ← ما كيتطابقش
```

## الحل 0 — التطبيق كيصلح راسو (الأسهل)

ملي كيتشغّل GetWort كيدير هادشي بيدو: كيعاود يكتب الـmanifest إلا كان المسار
قديم ولا الـids ناقصة، وعلى Windows كيكتب الريجستري — بما فيه `Mozilla`.

```console
$ getwort-server --fix-native-host
  repaired /home/you/.mozilla/native-messaging-hosts/com.getwort.host.json
  restart the browser so it reads them again
```

ولا بغيتي غير تشيك بلا ما تبدل والو:

```console
$ getwort-server --native-status
$ getwort-server --doctor
```

**ملف سكريبت، إلا التطبيق اللي عندك قديم وما عندوش هاد الأمر:**

```
Windows:  powershell -ExecutionPolicy Bypass -File scripts\fix-browser-host.ps1
Linux/macOS:  sh scripts/fix-browser-host.sh /path/to/getwort-server
```

كيصاوبو نفس الحاجة بلا build جديد.

## الحل — 3 طرق، من الأسهل

### 1. عاود كتب الملف (بلا build)

الملف كاين فهاد المسار:

| النظام | المسار |
|---|---|
| Linux | `~/.mozilla/native-messaging-hosts/com.getwort.host.json` |
| macOS | `~/Library/Application Support/Mozilla/NativeMessagingHosts/com.getwort.host.json` |
| Windows | `%APPDATA%\GetWort\com.getwort.host.json` — **وكيتقرا غير من الريجستري** (شوف 3) |

بدّل فيه سطر واحد:

```json
{
  "name": "com.getwort.host",
  "description": "GetWort engine bridge",
  "path": "C:\\Program Files\\GetWort\\getwort-server.exe",
  "type": "stdio",
  "allowed_extensions": ["getwort@zougar99.github.io", "getwort@local"]
}
```

**`path` خاصو يكون المسار الحقيقي ديال `getwort-server` عندك**، ماشي هاد المثال.

من بعد: سد Firefox كامل (ماشي غير التبويب) وعاود حلو. الإضافات كتقرا هاد
الملفات مرة واحدة فالإقلاع.

### 2. بالأمر (نسخة جديدة)

```console
$ getwort-server --install-native-host
  2 manifest(s) written for com.getwort.host
  Firefox matches the add-on id: getwort@zougar99.github.io
$ getwort-server --doctor
  problems    none
```

بلا arguments كيكتب الـids اللي كيبنيها هاد الريبو، والجوج فيهم.

### 3. Windows: الريجستري

Firefox على Windows **ما كيقراش الملف مباشرة**. كيقلب فالريجستري على:

```
HKEY_CURRENT_USER\Software\Mozilla\NativeMessagingHosts\com.getwort.host
```

والقيمة الافتراضية ديالو = مسار الملف. بلا هاد القيمة، الملف كاين وميّت.

```bat
reg add "HKCU\Software\Mozilla\NativeMessagingHosts\com.getwort.host" /ve /t REG_SZ ^
  /d "%APPDATA%\GetWort\com.getwort.host.json" /f /reg:64
```

**`/reg:64` مهم:** بلاها القيمة كتمشي فـ`Wow6432Node`، وFirefox 64-bit ما
كيشوفهاش. هاداش كان باگ فالتطبيق، تصحح.

## التأكد بلي دار

```console
$ getwort-server --doctor
  firefox id  getwort@zougar99.github.io
  binaries    … exists
  allowed     getwort@zougar99.github.io, getwort@local
  problems    none
```

وفـFirefox، *Options → Run the self-test*:

```
✓ Site access  — granted
✓ Engine       — answering on 127.0.0.1:5178
✓ Capture path — cancels before the first byte (webRequest blocking)
✓ Round trip   — the app accepted a row and let it go again
```

## وإلا بقا حمر

| الأحمر | معنى | حل |
|---|---|---|
| `Engine ✕` | التطبيق ما خدامش | حل GetWort، من بعد عاود الـself-test |
| `Site access ✕` | Firefox ما عاطيش الإذن | زر *Grant site access* |
| `Capture path ✕` | build قديم بلا `webRequestBlocking` | عاود حمّل 2.2.0 |

**ملاحظة على الـid:** إلا بدّلتي الـid فـ`build.sh` من بعد، الـhost كيبقى
كيقبل الجوج — وعلاش `allowed_extensions` لستة ماشي string.

## على Windows: ملف واحد، مفتاحين

Windows ما كيقراش الملفات من مجلد معيّن — كيقرا من الريجستري، وكل متصفح عندو
مفتاح كيشير لنفس الملف. كان GetWort كيكتب ملفين
(`com.getwort.host.json` و`com.getwort.host.firefox.json`) والمفتاح ديال Mozilla
كان كيشير للأول، يعني Firefox كان كيقرا manifest ديال Chrome اللي ما فيهش
`allowed_extensions` — رفض بلا رسالة.

دابا على Windows كيتكتب **ملف واحد** فيه بجوج:

```json
{
  "name": "com.getwort.host",
  "path": "C:\\…\\getwort-server.exe",
  "type": "stdio",
  "allowed_origins": ["chrome-extension://elejdlbdkkmokmoppaegakokkejkkgbb/"],
  "allowed_extensions": ["getwort@zougar99.github.io", "getwort@local"]
}
```

Chrome كيقرا `allowed_origins` وكيجهل `allowed_extensions`، Firefox العكس.
على Linux وmacOS بقاو الملفات مفروقة، حيت المسارات مختلفة أصلاً.

## زر Repair now

الإعدادات ← Browser integration ← **Repair now** كيعاود يكتب الملفات بالمسار
الحالي وبكل الـids، وكيصلّح الريجستري على Windows. ما كتحتاجش terminal.
