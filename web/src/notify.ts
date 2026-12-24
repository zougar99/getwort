/**
 * Desktop notifications.
 *
 * The engine has no idea whether a window is on screen, so the decision lives
 * here: a finished download always gets a toast inside the app, and this module
 * rings the operating system too when the window is in the background.
 *
 * Permission: browsers only allow the prompt after a gesture, so it is asked for
 * when the switch in Settings is turned on — never on load, never on a timer.
 */

export function notificationsSupported(): boolean {
  return typeof window !== 'undefined' && typeof window.Notification !== 'undefined';
}

export function notificationPermission(): NotificationPermission | 'unsupported' {
  if (!notificationsSupported()) return 'unsupported';
  return Notification.permission;
}

/** Ask for permission; safe to call from a click handler, never throws. */
export async function requestNotificationPermission(): Promise<NotificationPermission | 'unsupported'> {
  if (!notificationsSupported()) return 'unsupported';
  if (Notification.permission !== 'default') return Notification.permission;
  try {
    return await Notification.requestPermission();
  } catch {
    return 'unsupported';
  }
}

/**
 * Show one system notification. Returns `false` when the platform has none or
 * the user never granted permission — the caller already showed a toast, so a
 * `false` here is not an error.
 */
export function notifyDesktop(title: string, body: string, onClick?: () => void): boolean {
  if (!notificationsSupported() || Notification.permission !== 'granted') return false;
  try {
    const notification = new Notification(title, { body, tag: 'getwort-finish', silent: true });
    notification.onclick = () => {
      window.focus();
      onClick?.();
      notification.close();
    };
    window.setTimeout(() => notification.close(), 9000);
    return true;
  } catch {
    return false;
  }
}

/** True when the app window is hidden or behind another window. */
export function appIsInBackground(): boolean {
  if (typeof document === 'undefined') return false;
  return document.hidden || !document.hasFocus();
}
