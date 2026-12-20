export function formatBytes(bytes: number, decimals?: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  const i = Math.min(units.length - 1, Math.floor(Math.log(bytes) / Math.log(1024)));
  const value = bytes / 1024 ** i;
  const digits = decimals ?? (i === 0 ? 0 : value >= 100 ? 0 : value >= 10 ? 1 : 2);
  return `${value.toFixed(digits)} ${units[i]}`;
}

export function formatSpeed(bytesPerSecond: number): string {
  if (!bytesPerSecond || bytesPerSecond < 1) return '—';
  return `${formatBytes(bytesPerSecond)}/s`;
}

/** `12s`, `4m 12s`, `1h 5m` — how long a download took. */
export function formatDuration(milliseconds: number): string {
  const seconds = Math.max(1, Math.round(milliseconds / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  const rest = seconds % 60;
  if (minutes < 60) return rest === 0 ? `${minutes}m` : `${minutes}m ${rest}s`;
  const hours = Math.floor(minutes / 60);
  return `${hours}h ${minutes % 60}m`;
}

export function formatEta(seconds: number | null | undefined): string {
  if (seconds === null || seconds === undefined || !Number.isFinite(seconds) || seconds < 0) return '—';
  if (seconds < 1) return 'now';
  if (seconds < 60) return `${Math.round(seconds)}s`;
  if (seconds < 3600) {
    const m = Math.floor(seconds / 60);
    const s = Math.round(seconds % 60);
    return `${m}m ${s.toString().padStart(2, '0')}s`;
  }
  const h = Math.floor(seconds / 3600);
  const m = Math.round((seconds % 3600) / 60);
  return `${h}h ${m.toString().padStart(2, '0')}m`;
}

export function formatLimit(bytes: number): string {
  if (!bytes || bytes <= 0) return 'Unlimited';
  return `${formatBytes(bytes, 0)}/s`;
}

export function hostOf(url: string): string {
  try {
    return new URL(url).hostname.replace(/^www\./, '');
  } catch {
    return url;
  }
}

export function timeAgo(timestamp: number): string {
  const diff = Date.now() - timestamp;
  if (diff < 60_000) return 'just now';
  if (diff < 3_600_000) return `${Math.floor(diff / 60_000)}m ago`;
  if (diff < 86_400_000) return `${Math.floor(diff / 3_600_000)}h ago`;
  const days = Math.floor(diff / 86_400_000);
  if (days < 7) return `${days}d ago`;
  return new Date(timestamp).toLocaleDateString(undefined, { month: 'short', day: 'numeric' });
}

export const PRIORITY_LABELS: Record<number, string> = {
  0: 'High',
  1: 'Normal',
  2: 'Low',
};

export function priorityLabel(priority: number | undefined): string {
  return PRIORITY_LABELS[priority ?? 1] ?? 'Normal';
}

export const CATEGORY_LABELS: Record<FileKind, string> = {
  video: 'Video',
  audio: 'Audio',
  image: 'Images',
  archive: 'Archives',
  document: 'Documents',
  code: 'Code',
  app: 'Programs',
  file: 'Other',
};

export type FileKind = 'archive' | 'video' | 'audio' | 'image' | 'document' | 'code' | 'app' | 'file';

export function fileKind(fileName: string, contentType?: string): FileKind {
  const ext = fileName.split('.').pop()?.toLowerCase() ?? '';
  if (['zip', 'rar', '7z', 'tar', 'gz', 'bz2', 'xz', 'zst', 'iso', 'dmg'].includes(ext)) return 'archive';
  if (['mp4', 'mkv', 'avi', 'mov', 'webm', 'flv', 'm4v', 'ts'].includes(ext)) return 'video';
  if (['mp3', 'wav', 'flac', 'aac', 'ogg', 'm4a', 'opus'].includes(ext)) return 'audio';
  if (['png', 'jpg', 'jpeg', 'gif', 'webp', 'svg', 'bmp', 'ico', 'avif'].includes(ext)) return 'image';
  if (['pdf', 'doc', 'docx', 'txt', 'md', 'rtf', 'epub', 'xls', 'xlsx', 'csv', 'ppt', 'pptx'].includes(ext)) return 'document';
  if (['js', 'ts', 'tsx', 'jsx', 'py', 'rs', 'go', 'java', 'json', 'yml', 'yaml', 'sh', 'c', 'cpp', 'h', 'css', 'html', 'whl', 'jar'].includes(ext)) return 'code';
  if (['exe', 'msi', 'deb', 'rpm', 'appimage', 'apk', 'pkg', 'bin'].includes(ext)) return 'app';
  if (contentType?.startsWith('video/')) return 'video';
  if (contentType?.startsWith('audio/')) return 'audio';
  if (contentType?.startsWith('image/')) return 'image';
  if (contentType?.startsWith('text/')) return 'document';
  return 'file';
}

export function progressOf(download: { size: number; downloaded: number; status: string }): number {
  if (download.status === 'completed') return 1;
  if (!download.size) return 0;
  return Math.min(1, Math.max(0, download.downloaded / download.size));
}

export function statusLabel(status: string): string {
  switch (status) {
    case 'probing':
      return 'Connecting';
    case 'downloading':
      return 'Downloading';
    case 'queued':
      return 'Queued';
    case 'paused':
      return 'Paused';
    case 'completed':
      return 'Completed';
    case 'failed':
      return 'Failed';
    case 'canceled':
      return 'Canceled';
    default:
      return status;
  }
}

export function bytesToLimit(value: number, unit: 'KB' | 'MB'): number {
  const factor = unit === 'MB' ? 1024 * 1024 : 1024;
  return Math.round(value * factor);
}

export function limitToDisplay(bytes: number): { value: number; unit: 'KB' | 'MB' } {
  if (bytes >= 1024 * 1024) return { value: Number((bytes / 1024 / 1024).toFixed(1)), unit: 'MB' };
  return { value: Math.max(1, Math.round(bytes / 1024)), unit: 'KB' };
}
