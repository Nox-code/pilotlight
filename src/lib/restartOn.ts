/**
 * The "Restart when these change" field of a site process: comma-separated glob patterns, relative
 * to the site folder. The backend checks them again (`ops::site_watch::normalize_patterns`); this
 * only splits the text the way a user would type it.
 */
export function parseRestartOn(text: string): string[] {
  return text
    .split(',')
    .map((p) => p.trim())
    .filter((p) => p.length > 0);
}

export function formatRestartOn(patterns: readonly string[]): string {
  return patterns.join(', ');
}
