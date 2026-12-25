// The interface in more than English.
//
// GetWort's app already speaks English, Arabic and French (with RTL). The
// extension is the part people look at while they are browsing, so it should
// speak the same languages rather than being the one English island.
//
// Keys are the English text that is on the page. That keeps the HTML readable
// and means a missing key simply stays English — the failure mode of a
// half-finished translation is "one label in English", never a blank control.
//
// Only complete strings are translated. A sentence that is split around a <b>
// stays as it is: translating half a sentence produces worse text than leaving
// it alone, and the parts mean nothing on their own.

const GETWORT_STRINGS = {
  ar: {
    // sections
    Capture: 'التحميل',
    'Take-over rules': 'قواعد الأخذ',
    Behaviour: 'السلوك',
    Pairing: 'الاقتران',
    'From the app': 'من التطبيق',
    'GetWort bridge': 'جسر GetWort',
    Diagnosis: 'التشخيص',

    // labels
    'Take over browser downloads': 'خُد التحميلات من المتصفح',
    'Floating “Download with GetWort” button': 'زر «حمّل بـGetWort» العائم',
    'Small button': 'زر صغير',
    'Let me move the button': 'خلّيني نحرّك الزر',
    'Sites where the button asks which stream (comma separated)': 'مواقع يسأل فيها الزر عن الجودة (مفصولة بفاصلة)',
    'Sites without the floating button (comma separated)': 'مواقع بلا الزر العائم (مفصولة بفاصلة)',
    'Bypass key (hand this click back to the browser)': 'مفتاح التجاوز (يرجّع الكليك للمتصفح)',
    'MIME types it should take over (empty = any type)': 'أنواع MIME المطلوبة (فارغ = الكل)',
    'Only files larger than (MB, 0 = any)': 'الملفات الأكبر من (ميغا، 0 = الكل)',
    'Only these extensions (comma separated)': 'هذه الامتدادات فقط (مفصولة بفاصلة)',
    'Sites to leave alone (one per line or comma separated)': 'مواقع ما تقيسهاش (كل واحد فسطر ولا بفاصلة)',
    'Default download folder (empty = engine default)': 'مجلد التحميل (فارغ = مجلد المحرك)',
    'Priority for new downloads': 'أولوية التحميلات الجديدة',
    'Links per grab': 'روابط في كل قطفة',
    'Engine port': 'منفذ المحرك',
    'Saved button places': 'أماكن الزر المحفوظة',
    'Speed': 'السرعة',
    'Active': 'نشط',
    'Queued': 'في الانتظار',
    'not paired': 'غير مقترن',

    // descriptions
    'Cancel a download the browser just started and send it to GetWort instead. You are asked first — now, later, or not at all — unless the app opens its own save dialog. Only runs while the engine is reachable.':
      'ألغي التحميل اللي بدا المتصفح وابعثو لـGetWort. كنسولك أولاً — دابا، من بعد، ولا لا — إلا كان التطبيق كيحل نافذة الحفظ ديالو. كيخدم غير ملي المحرك كاين.',
    'Shows a small button on pages that contain a video, an audio player or a link to a media file.':
      'كيبان زر صغير فالصفحات اللي فيها فيديو، مشغّل صوت، ولا لينك ديال ملف ميديا.',
    'Just the icon, with no label — it covers less of the video.': 'غير الأيقونة بلا نص — كيغطي أقل من الفيديو.',
    'Drag it where you want it; the spot is remembered for that site.': 'جرّو فين بغيت؛ الموضع كيتذكر لكل موقع.',
    'Everywhere else the button sends what the player itself is playing. On these sites it lists the streams it has seen, with quality and size.':
      'فباقي المواقع الزر كيصيفط اللي كيشغّلو المشغّل. فهاد المواقع كيلست الستريمات اللي شافها، بالجودة والحجم.',
    'Where you dragged the floating button, per site. Removing a site puts it back over the player.':
      'فين جرّيت الزر العائم، لكل موقع. حيّد شي موقع وكيرجع فوق المشغّل.',
    'The browser keeps every download unless you hold the bypass key on the click.':
      'المتصفح كيحتفظ بكل تحميل إلا شدّيت مفتاح التجاوز فالكليك.',
    'Leave every download to the browser until you switch this off again.': 'خلي كل تحميل للمتصفح حتى تطفّي هادي.',
    'Hold the bypass key and this click goes to the browser untouched.': 'شدّ مفتاح التجاوز والكليك كيمشي للمتصفح بلا ما نتدخل.',
    'Remembers HLS/DASH manifests and large video files per tab so the popup can offer them. Watching only: no page is slowed down.':
      'كيتذكر ملفات HLS/DASH والفيديوهات الكبيرة لكل تبويب باش الـpopup يقدر يعرضهم. غير مراقبة: حتى صفحة ما كتتباطأ.',
    'Erase the cancelled entry from the downloads shelf. Leave it off to keep the file in the browser’s history.':
      'حيّد الإدخال الملغى من قائمة التحميلات. خليه مطفي باش يبقى فتاريخ المتصفح.',
    'Uses the browser’s own notification system, no extra permission prompt.': 'كيستعمل إشعارات المتصفح نفسها، بلا إذن زايد.',
    'The session’s cookies and the referer the page really sent — what a logged-in file needs. Sent only to your own engine on loopback.':
      'كوكيز الجلسة والـreferer اللي صيفطات الصفحة بجد — هادشي اللي كيحتاجو ملف مسجّل فيه الدخول. كيتصيفط غير للمحرك ديالك فـloopback.',
    'Every captured link opens the app’s save dialog — folder, name, category, real size, MIME type and free space — and nothing starts until you press Start download. The app’s own switch in Settings → Downloads wins over this one.':
      'كل لينك متحوّل كيحل نافذة الحفظ ديال التطبيق — المجلد، الاسم، النوع، الحجم الحقيقي، و MIME، والمساحة — وما كيبدا والو حتى تضغط «بدا التحميل». مفتاح التطبيق فـSettings → Downloads هو اللي كيحكم.',
    'Take the download folder the app actually uses, instead of typing it twice.': 'خُد مجلد التحميل اللي كيستعملو التطبيق، بلاصة ما تكتبو مرتين.',
    'Pairing trades the code for the engine’s API token; the token stays in this browser’s storage and is sent with every request.':
      'الاقتران كيبدّل الكود بتوكن الـAPI ديال المحرك؛ التوكن كيبقى فتخزين هاد المتصفح وكيتصيفط مع كل طلب.',
    'The three things that stop a capture in Firefox: site access, the engine, and the path the browser allows.':
      'التلاتة اللي كيوقفو التحميل فـFirefox: إذن المواقع، المحرك، والمسار اللي كيسمح بيه المتصفح.',

    // buttons and options
    Download: 'حمّل',
    'Pause all': 'وقّف الكل',
    'Resume all': 'كمّل الكل',
    'Grab links': 'اقطف الروابط',
    'All images': 'كل التصاور',
    'All videos': 'كل الفيديوهات',
    'Open GetWort': 'حل GetWort',
    'Turn capture on': 'شغّل التحميل',
    'Grant site access': 'عطي إذن المواقع',
    'Run the self-test': 'شغّل الاختبار الذاتي',
    'Find my engine': 'قلّب على المحرك',
    'Sync from GetWort': 'زامن مع GetWort',
    Pair: 'اقترن',
    Forget: 'نسّي',
    Save: 'سجّل',
    'Reset to defaults': 'رجّع للإعدادات الأصلية',
    'Media on this page': 'الميديا فهاد الصفحة',
    'checking…': 'كنشيك…',
    No: 'لا',
    Normal: 'عادي',
    High: 'عالي',
    Low: 'منخفض',
    'High priority': 'أولوية عالية',
    'Low priority': 'أولوية منخفضة',
    'No bypass': 'بلا تجاوز',
    'Hold Alt': 'شدّ Alt',
    'Hold Ctrl': 'شدّ Ctrl',
    'Hold Shift': 'شدّ Shift',
    'Firefox is not letting this extension see pages, so nothing can be captured.':
      'Firefox ما كيخليش هاد الإضافة تشوف الصفحات، علاش ما يمكن نتحكم فحتى حاجة.',
    'Right-click any link → “Download with GetWort”.': 'كليك يمين على أي لينك → «حمّل بـGetWort».',
    'Run the self-test': 'شغّل الاختبار الذاتي',

    // meta
    'Language': 'اللغة',
    'Follow the browser': 'تبع المتصفح',
  },

  fr: {
    Capture: 'Capture',
    'Take-over rules': 'Règles de reprise',
    Behaviour: 'Comportement',
    Pairing: 'Appairage',
    'From the app': 'Depuis l’application',
    'GetWort bridge': 'Pont GetWort',
    Diagnosis: 'Diagnostic',

    'Take over browser downloads': 'Prendre les téléchargements du navigateur',
    'Floating “Download with GetWort” button': 'Bouton flottant « Télécharger avec GetWort »',
    'Small button': 'Petit bouton',
    'Let me move the button': 'Laisser déplacer le bouton',
    'Sites where the button asks which stream (comma separated)': 'Sites où le bouton demande le flux (séparés par des virgules)',
    'Sites without the floating button (comma separated)': 'Sites sans bouton flottant (séparés par des virgules)',
    'Bypass key (hand this click back to the browser)': 'Touche de contournement (rend le clic au navigateur)',
    'MIME types it should take over (empty = any type)': 'Types MIME à prendre (vide = tous)',
    'Only files larger than (MB, 0 = any)': 'Fichiers plus gros que (Mo, 0 = tous)',
    'Only these extensions (comma separated)': 'Uniquement ces extensions (séparées par des virgules)',
    'Sites to leave alone (one per line or comma separated)': 'Sites à laisser tranquilles (un par ligne ou virgules)',
    'Default download folder (empty = engine default)': 'Dossier de téléchargement (vide = celui du moteur)',
    'Priority for new downloads': 'Priorité des nouveaux téléchargements',
    'Links per grab': 'Liens par capture',
    'Engine port': 'Port du moteur',
    'Saved button places': 'Emplacements enregistrés',
    Speed: 'Vitesse',
    Active: 'Actifs',
    Queued: 'En attente',
    'not paired': 'non appairé',

    'Cancel a download the browser just started and send it to GetWort instead. You are asked first — now, later, or not at all — unless the app opens its own save dialog. Only runs while the engine is reachable.':
      'Annule un téléchargement que le navigateur vient de lancer et l’envoie à GetWort. On vous demande d’abord — maintenant, plus tard, ou pas du tout — sauf si l’application ouvre sa propre fenêtre d’enregistrement. Ne fonctionne que si le moteur répond.',
    'Shows a small button on pages that contain a video, an audio player or a link to a media file.':
      'Affiche un petit bouton sur les pages qui contiennent une vidéo, un lecteur audio ou un lien vers un fichier média.',
    'Just the icon, with no label — it covers less of the video.': 'Juste l’icône, sans libellé — elle couvre moins la vidéo.',
    'Drag it where you want it; the spot is remembered for that site.': 'Déplacez-le où vous voulez ; la position est retenue pour ce site.',
    'Everywhere else the button sends what the player itself is playing. On these sites it lists the streams it has seen, with quality and size.':
      'Ailleurs, le bouton envoie ce que le lecteur lit. Sur ces sites, il liste les flux vus, avec qualité et taille.',
    'Where you dragged the floating button, per site. Removing a site puts it back over the player.':
      'Là où vous avez déplacé le bouton, par site. Retirer un site le remet sur le lecteur.',
    'The browser keeps every download unless you hold the bypass key on the click.':
      'Le navigateur garde chaque téléchargement sauf si vous tenez la touche de contournement au clic.',
    'Leave every download to the browser until you switch this off again.': 'Laisse tout au navigateur jusqu’à ce que vous recoupiez ceci.',
    'Remembers HLS/DASH manifests and large video files per tab so the popup can offer them. Watching only: no page is slowed down.':
      'Retient les manifestes HLS/DASH et les grosses vidéos par onglet pour que la fenêtre puisse les proposer. Observation seule : aucune page n’est ralentie.',
    'Uses the browser’s own notification system, no extra permission prompt.': 'Utilise les notifications du navigateur, sans permission supplémentaire.',
    'The session’s cookies and the referer the page really sent — what a logged-in file needs. Sent only to your own engine on loopback.':
      'Les cookies de la session et le referer réellement envoyé — ce qu’il faut pour un fichier derrière une connexion. Envoyé uniquement à votre moteur, en local.',
    'Take the download folder the app actually uses, instead of typing it twice.': 'Prendre le dossier réellement utilisé par l’application, au lieu de le taper deux fois.',
    'Pairing trades the code for the engine’s API token; the token stays in this browser’s storage and is sent with every request.':
      'L’appairage échange le code contre le jeton de l’API ; le jeton reste dans le stockage de ce navigateur et part avec chaque requête.',
    'The three things that stop a capture in Firefox: site access, the engine, and the path the browser allows.':
      'Les trois choses qui empêchent une capture sous Firefox : l’accès aux sites, le moteur, et le chemin autorisé par le navigateur.',
    'Hold the bypass key and this click goes to the browser untouched.':
      'Tenez la touche de contournement et ce clic part au navigateur sans être touché.',
    'Erase the cancelled entry from the downloads shelf. Leave it off to keep the file in the browser’s history.':
      'Efface l’entrée annulée de la liste des téléchargements. Laissez décoché pour garder le fichier dans l’historique du navigateur.',
    'Every captured link opens the app’s save dialog — folder, name, category, real size, MIME type and free space — and nothing starts until you press Start download. The app’s own switch in Settings → Downloads wins over this one.':
      'Chaque lien capturé ouvre la fenêtre d’enregistrement de l’application — dossier, nom, catégorie, taille réelle, type MIME et espace libre — et rien ne démarre avant « Démarrer le téléchargement ». Le réglage de l’application (Réglages → Téléchargements) prime.',
    No: 'Non',

    Download: 'Télécharger',
    'Pause all': 'Tout mettre en pause',
    'Resume all': 'Tout reprendre',
    'Grab links': 'Prendre les liens',
    'All images': 'Toutes les images',
    'All videos': 'Toutes les vidéos',
    'Open GetWort': 'Ouvrir GetWort',
    'Turn capture on': 'Activer la capture',
    'Grant site access': 'Autoriser l’accès aux sites',
    'Run the self-test': 'Lancer l’auto-test',
    'Find my engine': 'Trouver mon moteur',
    'Sync from GetWort': 'Synchroniser depuis GetWort',
    Pair: 'Appairer',
    Forget: 'Oublier',
    Save: 'Enregistrer',
    'Reset to defaults': 'Réinitialiser',
    'Media on this page': 'Médias sur cette page',
    'checking…': 'vérification…',
    Normal: 'Normale',
    High: 'Haute',
    Low: 'Basse',
    'High priority': 'Priorité haute',
    'Low priority': 'Priorité basse',
    'No bypass': 'Sans contournement',
    'Hold Alt': 'Maintenir Alt',
    'Hold Ctrl': 'Maintenir Ctrl',
    'Hold Shift': 'Maintenir Maj',
    'Firefox is not letting this extension see pages, so nothing can be captured.':
      'Firefox ne laisse pas cette extension voir les pages : rien ne peut être capturé.',
    'Right-click any link → “Download with GetWort”.': 'Clic droit sur un lien → « Télécharger avec GetWort ».',
    Language: 'Langue',
    'Follow the browser': 'Suivre le navigateur',
  },
};

/** `auto` follows the browser; anything else is an explicit choice. */
function getwortLang(choice) {
  if (choice && choice !== 'auto') return GETWORT_STRINGS[choice] ? choice : 'en';
  const tag = (navigator.language || 'en').toLowerCase();
  if (tag.startsWith('ar')) return 'ar';
  if (tag.startsWith('fr')) return 'fr';
  return 'en';
}

/**
 * Replace the leaf text of the page with the chosen language.
 *
 * Only elements with no child elements are touched: a sentence wrapped around
 * a `<b>` is left alone rather than flattened, which is why the dictionary has
 * whole strings in it and nothing in halves.
 */
function applyI18n(choice) {
  const lang = getwortLang(choice);
  const dict = GETWORT_STRINGS[lang] || {};
  document.documentElement.lang = lang;
  document.documentElement.dir = lang === 'ar' ? 'rtl' : 'ltr';
  const selector = 'span, small, button, option, h1, h2, b, p, a, div, li';
  for (const element of document.querySelectorAll(selector)) {
    if (element.children.length > 0) continue;
    const text = (element.textContent || '').trim();
    if (!text) continue;
    const translated = dict[text];
    if (translated && translated !== text) element.textContent = translated;
  }
  return lang;
}

/** Apply the saved choice, then run `after` (usually the page's own init). */
async function initI18n(after) {
  let choice = 'auto';
  try {
    const stored = await chrome.storage.local.get({ language: 'auto' });
    choice = stored.language || 'auto';
  } catch {
    choice = 'auto';
  }
  applyI18n(choice);
  if (after) after();
  return choice;
}

if (typeof chrome !== 'undefined' && chrome.storage && chrome.storage.onChanged) {
  chrome.storage.onChanged.addListener((changes) => {
    if (changes.language) applyI18n(changes.language.newValue);
  });
}
