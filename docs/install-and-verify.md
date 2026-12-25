# نصبّح جوج الملفات، ومن بعد عرف واش الإضافة عرفات التطبيق

هاد الصفحة كتعطيك **جواب واضح**: إما كل سطر خضر، وإما أول سطر حمر ومعاه السبب.
ما كاينش «جرب وشوف».

## 0. فين كتحصّل على الملفات

| الملف | من فين |
|---|---|
| `GetWort_<version>_x64-setup.exe` (ولا `getwort.exe` بلا نصب) | Actions → workflow **ci** → آخر run ديال `workflow_dispatch` → قسم **Artifacts** → `getwort-Windows` |
| `GetWort-2.2.0-firefox.zip` | [`extension/dist/GetWort-2.2.0-firefox.zip`](../extension/dist/GetWort-2.2.0-firefox.zip) فالمستودع |
| `GetWort-2.2.0-chrome.zip` | [`extension/dist/GetWort-2.2.0-chrome.zip`](../extension/dist/GetWort-2.2.0-chrome.zip) |

> الـzip ديال Firefox ماشي `.xpi` موقّع، إذن Firefox العادي غادي يرفضو إلا حاولتي
> `Install Add-on From File`. الطريق اللي كتخدم بلا حساب AMO هي **temporary
> add-on** — وهي كافية باش تجرب كولشي دابا.

## 1. نصّب التطبيق

`*-setup.exe` → Next → Install. ولا، إلا بغيتي بلا نصب: حمّل `getwort.exe` وحطو
فمجلد، وحط حداه ملف خاوي سميتو `getwort.portable` باش كل شي يبقى فداك المجلد.

شرط واحد على Windows 10 القديم: **WebView2**. إلا ما كانش، التطبيق كيكتب
`FATAL: the window could not be created` فـ`%TEMP%\getwort-startup.log`.

شغّل التطبيق. النافذة خاصها تحل فـ2-3 ثواني.

## 2. خلق جوج حوايج فالتطبيق

`Settings → Browser integration`:

1. **Pairing code** — 8 حروف، بـحال `pqqnlme2`. خليه مفتوح.
2. ضغط **Repair now**. المفروض تشوف:
   ```
   Correct: 1 manifest(s), binary …\getwort-server.exe
   ```
   ولا على Windows مع Firefox كيظهر ملف واحد `com.getwort.host.json` فيه بجوج
   المفاتيح (`allowed_origins` + `allowed_extensions`).

## 3. نصّب الإضافة

**Firefox:**
1. حل الـzip → مجلد فيه `manifest.json`
2. `about:debugging#/runtime/this-firefox` → **Load Temporary Add-on**
3. اختار **`manifest.json`** من داك المجلد (ماشي `extension/manifest.json` ديال
   المستودع — هادي نسخة Chrome وكتحمّل وما كادير والو)

**Chrome/Edge:**
1. حل الـzip
2. `chrome://extensions` → Developer mode → **Load unpacked** → داك المجلد

## 4. صفحة الفحص كتحل بوحدها

أول مرة كتحل `welcome.html`. فيها 5 سطور:

| السطر | خاصو يقول | إلا كان حمر |
|---|---|---|
| Background | `running` | حمّلتي نسخة Chrome فـFirefox → عاود من خطوة 3 |
| Site access | `granted` | ضغط **Grant site access** |
| App | `answering on :5178` | التطبيق مسدود → شغّلو |
| Capture | `on` | ضغط **Turn capture on** |
| Download hook | `blocking webRequest` | نسخة غالطة → خطوة 3 |

**هاد الجواب على السؤال «واش كتعرف التطبيق»:** السطر 3 كيتحقق من
`/api/health` ديال المحرك. إلا كتب `answering on :5178`، معناها الإضافة لقاو
بعضياتهم. إلا كتب `refusing (401)`، معناها لقاوه ولكن ما زال ما تعارفو (pairing).

## 4b. واش هادي الإضافة ديالنا ولا ديال Prism؟

جوج الإضافات عندهم صفحة إعدادات كتشبه لبعضياتها. إلا شفت فالعنوان:

> File types to capture — *Extensions separated by spaces. Wildcards allowed (e.g. `R0*`)*

هادي **ديال Prism** (تحققنا منها فالشجرة ديالهم: `extension/src/options/options.html:51-57`).
الديالنا كتب:

> Only these extensions (comma separated) / MIME types

ومن دابا صفحة الإعدادات ديالنا كتكتب فالأعلى **id** ديال الإضافة. إلا ما شفتيش
داك السطر، راك فالإضافة الأخرى — بدّل الإعدادات تما ما غادي يبدّل والو عندنا.

## 5. الاقتران

الإضافة → Options → **Pairing** → لصق الكود من خطوة 2 → Save.
الپوپوپ خاصو يكتب `ready`، ماشي `needs pairing`.

من بعد، هاد الأمر كيثبّت الاقتران:

```console
> "%LOCALAPPDATA%\GetWort\getwort-server.exe" --native-status
{
  "host": "com.getwort.host",
  "installed": ["C:\\Users\\…\\com.getwort.host.json"],
  "problems": []
}
```

`"problems": []` هو الشرط. إلا كان فيها شي حاجة، هي بالضبط السبب.

## 6. الاختبار الحقيقي

حل أي صفحة تحميل، ضغط على رابط `.exe` ولا `.pdf`. خاصو يوقع واحد من جوج:

1. **صف جديد فالتطبيق** + الـbrowser ما كمّلش التحميل — هادي هي النجاح الكامل
2. الـbrowser حبس التحميل وحل نافذة «وين تحفظ؟» ديال GetWort — نجاح
3. الـbrowser كمّل التحميل بوحدو — **فشل**، وشوف السطر اللي حمر فصفحة الفحص

الإضافة كتسجّل آخر قرار فآخر 20 محاولة. الپوپوپ كيقول:
`Last capture 21:04:12: handed off` ولا `skipped: take-over is off`.

## ملاحظة على ملفات GitHub (Artifacts)

ملفات الـArtifacts فGitHub كتحتاج **جلسة** (cookies) — الرابط كيرد redirect
لـblob خاص. من دابا الإضافة كتصيفط الكوكيز والـReferer مع الطلب
(`headers` فـ`/api/capture`)، وإلا فشل المحرك فالجلب، الإضافة **كترجّع التحميل
للمتصفح** وكتمسج ليك: «The app could not fetch that file — the browser is
downloading it instead». قبل هادشي كان التحميل كيتلغى فالمتصفح وكيضيع.

## جدول الحكم

| اللي كتشوف | المعنى | اللي تدير |
|---|---|---|
| `welcome.html` ما حلاتش | الـbackground ما دارش install event | حلّها بيدك: `moz-extension://<id>/welcome.html` من `about:debugging` |
| السطر 1 حمر | نسخة Chrome فـFirefox | حمّل `dist/firefox` |
| السطر 2 حمر | ما كاينش site access | زر Grant، ولا about:addons → Permissions |
| السطر 3 حمر + `!Listening` | التطبيق مسدود | شغّل التطبيق، ولا `%TEMP%\getwort-startup.log` |
| السطر 3 `refusing (401)` | ما زال ما تعارفو | خطوة 5 |
| كلشي خضر ولكن التحميل كيمشي للـbrowser | `takeover` مطفي ولا الموقع مستثنى | خطوة 4، سطر Capture |
| التطبيق كيقول «No token set yet» من بعد pairing | الكود قديم | Repair now + عاود لصق الكود |

## شنو ما كتقولوش هاد الصفحة

ما كتقولش بلي واحد من هاد الجوج آمن، ولا بلي التحميل غادي يخدم فكل موقع:
`blob:` (ملفات كتصنعها الصفحة) وPOST-form downloads ما كاين لهم URL يعاود
يتحمّل — الإضافة كتقولها فآخر قرار (`skipped: a blob: download the page made`).
