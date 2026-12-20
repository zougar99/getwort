import { useApp } from './store';

export type Lang = 'en' | 'ar' | 'fr';

export const LANGUAGES: { id: Lang; label: string; native: string; rtl?: boolean }[] = [
  { id: 'en', label: 'English', native: 'English' },
  { id: 'ar', label: 'Arabic', native: 'العربية', rtl: true },
  { id: 'fr', label: 'French', native: 'Français' },
];

type Dict = Record<string, string>;

const en: Dict = {
  'app.starting': 'Starting GetWort',
  'app.waking': 'Waking up the download engine…',
  'brand.tagline': 'DOWNLOAD MANAGER',
  'nav.new': 'New download',
  'nav.library': 'Library',
  'nav.all': 'All downloads',
  'nav.active': 'Downloading',
  'nav.queued': 'Queued',
  'nav.completed': 'Completed',
  'nav.finished': 'Finished',
  'nav.mission': 'Mission Control',
  'nav.paused': 'Paused',
  'nav.failed': 'Failed',
  'nav.stats': 'Statistics',
  'nav.types': 'Types',
  'nav.settings': 'Settings',
  'nav.storage': 'Storage',
  'nav.free': 'free',
  'nav.of': 'of',
  'kind.video': 'Video',
  'kind.audio': 'Audio',
  'kind.image': 'Images',
  'kind.archive': 'Archives',
  'kind.document': 'Documents',
  'kind.code': 'Code',
  'kind.program': 'Programs',
  'kind.file': 'Other',
  'toolbar.search': 'Search downloads…',
  'toolbar.new': 'New',
  'toolbar.pauseAll': 'Pause all',
  'toolbar.resumeAll': 'Resume all',
  'toolbar.sort': 'Change sorting',
  'toolbar.palette': 'Commands',
  'empty.title': 'Your downloads live here',
  'empty.body':
    'Paste a link and GetWort grabs it with up to 32 parallel connections, pauses when you want, and resumes exactly where it stopped.',
  'empty.add': 'Add a download',
  'empty.noMatch': 'Nothing matches',
  'empty.hint.paste': 'Paste a link anywhere',
  'empty.hint.drop': 'Drop a link onto the window',
  'stats.title': 'Statistics',
  'stats.sub': 'Everything GetWort has pulled down on this machine',
  'drop.title': 'Drop the link to download it',
  'drop.body': 'GetWort will grab it with every connection it can get.',
  'settings.title': 'Settings',
  'settings.search': 'Search settings',
  'settings.saved': 'Saved automatically',
  'section.general': 'General',
  'section.appearance': 'Appearance',
  'section.downloads': 'Downloads',
  'section.rules': 'Rules',
  'section.watchers': 'Watchers',
  'section.speed': 'Speed & queues',
  'section.connection': 'Connection',
  'section.scheduler': 'Scheduler',
  'section.automation': 'Automation',
  'section.browser': 'Browser integration',
  'section.data': 'Data',
  'section.tools': 'Tools',
  'section.about': 'About',
  'about.title': 'About GetWort',
  'common.selected': 'selected',
  'common.pause': 'Pause',
  'common.resume': 'Resume',
  'common.retry': 'Retry',
  'common.remove': 'Remove',
  'common.undo': 'Undo',
  'common.offline': 'Reconnecting to the GetWort engine… downloads keep running on the server.',
  'palette.placeholder': 'Type a command, a filter or a file name…',
};

const ar: Dict = {
  'app.starting': 'جاري تشغيل GetWort',
  'app.waking': 'نوقظ محرّك التحميل…',
  'brand.tagline': 'مدير التحميلات',
  'nav.new': 'تحميل جديد',
  'nav.library': 'المكتبة',
  'nav.all': 'كل التحميلات',
  'nav.active': 'قيد التحميل',
  'nav.queued': 'في الانتظار',
  'nav.completed': 'مكتملة',
  'nav.finished': 'سالاو',
  'nav.mission': 'مركز القيادة',
  'nav.paused': 'موقوفة',
  'nav.failed': 'فاشلة',
  'nav.stats': 'الإحصائيات',
  'nav.types': 'الأنواع',
  'nav.settings': 'الإعدادات',
  'nav.storage': 'التخزين',
  'nav.free': 'متاحة',
  'nav.of': 'من',
  'kind.video': 'فيديو',
  'kind.audio': 'صوت',
  'kind.image': 'صور',
  'kind.archive': 'مضغوطة',
  'kind.document': 'مستندات',
  'kind.code': 'برمجة',
  'kind.program': 'برامج',
  'kind.file': 'أخرى',
  'toolbar.search': 'ابحث في التحميلات…',
  'toolbar.new': 'جديد',
  'toolbar.pauseAll': 'إيقاف الكل',
  'toolbar.resumeAll': 'استئناف الكل',
  'toolbar.sort': 'تغيير الترتيب',
  'toolbar.palette': 'الأوامر',
  'empty.title': 'تحميلاتك تبدأ هنا',
  'empty.body':
    'الصق رابطاً وGetWort ينزّله بما يصل إلى 32 اتصالاً متوازياً، يوقف عند الطلب ويستأنف من نفس النقطة.',
  'empty.add': 'أضف تحميلاً',
  'empty.noMatch': 'لا شيء مطابق',
  'empty.hint.paste': 'الصق رابطاً في أي مكان',
  'empty.hint.drop': 'أفلت رابطاً على النافذة',
  'stats.title': 'الإحصائيات',
  'stats.sub': 'كل ما نزّله GetWort على هذا الجهاز',
  'drop.title': 'أفلت الرابط لتنزيله',
  'drop.body': 'GetWort سيأخذه بكل الاتصالات الممكنة.',
  'settings.title': 'الإعدادات',
  'settings.search': 'ابحث في الإعدادات',
  'settings.saved': 'يُحفظ تلقائياً',
  'section.general': 'عام',
  'section.appearance': 'المظهر',
  'section.downloads': 'التحميلات',
  'section.rules': 'القواعد',
  'section.watchers': 'المراقبات',
  'section.speed': 'السرعة والانتظار',
  'section.connection': 'الاتصال',
  'section.scheduler': 'الجدولة',
  'section.automation': 'الأتمتة',
  'section.browser': 'تكامل المتصفح',
  'section.data': 'البيانات',
  'section.tools': 'الأدوات',
  'section.about': 'حول',
  'about.title': 'حول GetWort',
  'common.selected': 'محدّدة',
  'common.pause': 'إيقاف',
  'common.resume': 'استئناف',
  'common.retry': 'إعادة',
  'common.remove': 'حذف',
  'common.undo': 'تراجع',
  'common.offline': 'نعيد الاتصال بالمحرّك… التحميلات تستمر على الخادم.',
  'palette.placeholder': 'اكتب أمراً أو مرشّحاً أو اسم ملف…',
};

const fr: Dict = {
  ...en,
  'nav.new': 'Nouveau téléchargement',
  'nav.library': 'Bibliothèque',
  'nav.all': 'Tous les téléchargements',
  'nav.active': 'En cours',
  'nav.queued': 'En attente',
  'nav.completed': 'Terminés',
  'nav.finished': 'Terminés',
  'nav.mission': 'Mission Control',
  'nav.paused': 'En pause',
  'nav.failed': 'Échoués',
  'nav.stats': 'Statistiques',
  'nav.types': 'Types',
  'nav.settings': 'Réglages',
  'nav.storage': 'Stockage',
  'nav.free': 'libres',
  'nav.of': 'sur',
  'toolbar.search': 'Rechercher des téléchargements…',
  'toolbar.new': 'Nouveau',
  'settings.title': 'Réglages',
  'settings.search': 'Rechercher un réglage',
  'settings.saved': 'Enregistré automatiquement',
  'section.general': 'Général',
  'section.appearance': 'Apparence',
  'section.downloads': 'Téléchargements',
  'section.rules': 'Règles',
  'section.watchers': 'Surveillances',
  'section.speed': 'Vitesse et files',
  'section.connection': 'Connexion',
  'section.scheduler': 'Planificateur',
  'section.automation': 'Automatisation',
  'section.browser': 'Intégration navigateur',
  'section.data': 'Données',
  'section.tools': 'Outils',
  'section.about': 'À propos',
  'about.title': 'À propos de GetWort',
};

const DICTS: Record<Lang, Dict> = { en, ar, fr };

export function resolveLang(value: string | undefined): Lang {
  return value === 'ar' || value === 'fr' ? value : 'en';
}

/** Translate one key; falls back to English, then to the key itself. */
export function translate(lang: Lang, key: string): string {
  return DICTS[lang][key] ?? en[key] ?? key;
}

export function isRtl(lang: Lang): boolean {
  return lang === 'ar';
}

/** `const t = useT(); t('nav.all')` — reads the language from the settings. */
export function useT(): (key: string) => string {
  const { settings } = useApp();
  const lang = resolveLang(settings?.language);
  return (key: string) => translate(lang, key);
}

export function useLang(): Lang {
  const { settings } = useApp();
  return resolveLang(settings?.language);
}
