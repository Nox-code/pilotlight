/**
 * The user guide. The Markdown in `docs/` is the one source: GitHub renders it as it is, and the app
 * bundles the same files (and `docs/images`) at build time and renders them on the Help page.
 *
 * Only syntax GitHub renders too is used: headings (anchors slugged the way GitHub does), relative
 * `.md` links, images, tables, `<details>`, and `> [!TIP]`-style alerts. "Try it" links use the
 * `pilotlight:` scheme (see `try.ts`): GitHub shows them as plain text, the app as buttons.
 */
import DOMPurify from 'dompurify';
import { Marked, type Tokens } from 'marked';
import type { View } from '../stores/nav.svelte';

const sources = import.meta.glob('/docs/*.md', { query: '?raw', import: 'default', eager: true }) as Record<string, string>;
const imageUrls = import.meta.glob(['/docs/images/*.{webp,png,gif,svg}', '!/docs/images/help.webp'], { query: '?url', import: 'default', eager: true }) as Record<string, string>;

export interface DocPage {
  /** File name without `.md`: `sites`, `README`, ... */
  slug: string;
  title: string;
  group: string;
  source: string;
}

/** Sidebar order and grouping. `e2e/tests/08-help.test.mjs` checks every file in docs/ is listed. */
export const ORDER: { group: string; slugs: string[] }[] = [
  { group: 'Start here', slugs: ['README', 'getting-started'] },
  {
    group: 'Guides',
    slugs: ['dashboard', 'sites', 'databases', 'php', 'mail', 'sharing', 'actions', 'schedules', 'monitor-and-logs', 'doctor', 'agents', 'config', 'setup', 'certificates', 'settings', 'themes'],
  },
  { group: 'Help', slugs: ['troubleshooting', 'reference'] },
];

/** The guide that explains each page of the app (the header's ? button). */
export const VIEW_DOC: Record<View, string> = {
  dashboard: 'dashboard',
  sites: 'sites',
  databases: 'databases',
  mail: 'mail',
  actions: 'actions',
  schedules: 'schedules',
  monitor: 'monitor-and-logs',
  logs: 'monitor-and-logs',
  doctor: 'doctor',
  php: 'php',
  config: 'config',
  history: 'config',
  setup: 'setup',
  certificates: 'certificates',
  settings: 'settings',
  help: 'README',
};

function slugOf(file: string): string {
  return file.replace(/^.*\//, '').replace(/\.md$/, '');
}

function titleOf(source: string, fallback: string): string {
  return /^#\s+(.+)$/m.exec(source)?.[1]?.trim() ?? fallback;
}

export const pages: DocPage[] = ORDER.flatMap(({ group, slugs }) =>
  slugs.flatMap((slug) => {
    const source = sources[`/docs/${slug}.md`];
    return source === undefined ? [] : [{ slug, group, source, title: titleOf(source, slug) }];
  }),
);

/** Every Markdown file in docs/, listed or not (for the drift check). */
export const allSlugs: string[] = Object.keys(sources).map(slugOf);

export function page(slug: string): DocPage | undefined {
  return pages.find((p) => p.slug === slug);
}

/** GitHub's heading anchor: lower case, punctuation dropped, spaces to dashes. */
export function slugify(text: string): string {
  return text
    .trim()
    .toLowerCase()
    .replace(/<[^>]*>/g, '')
    .replace(/[^\p{L}\p{N}\s_-]/gu, '')
    .replace(/\s/g, '-');
}

/** Headings of a page as GitHub anchors them (duplicates get -1, -2, ...). */
export function headings(source: string): { depth: number; text: string; id: string }[] {
  const seen = new Map<string, number>();
  const out: { depth: number; text: string; id: string }[] = [];
  let fenced = false;
  for (const line of source.split(/\r?\n/)) {
    if (/^\s*```/.test(line)) fenced = !fenced;
    const m = !fenced && /^(#{1,4})\s+(.+?)\s*#*$/.exec(line);
    if (!m || !m[1] || !m[2]) continue;
    const text = m[2].replace(/`/g, '').replace(/\[([^\]]+)\]\([^)]*\)/g, '$1');
    out.push({ depth: m[1].length, text, id: uniqueId(seen, slugify(text)) });
  }
  return out;
}

function uniqueId(seen: Map<string, number>, base: string): string {
  const n = seen.get(base);
  seen.set(base, (n ?? -1) + 1);
  return n === undefined ? base : `${base}-${n + 1}`;
}

/** What a link in the docs points at, once resolved. */
export type LinkTarget = { kind: 'doc'; slug: string; anchor: string | null } | { kind: 'try'; action: string } | { kind: 'external'; url: string } | { kind: 'other' };

export function resolveLink(href: string, from: string): LinkTarget {
  if (href.startsWith('pilotlight:')) return { kind: 'try', action: href.slice('pilotlight:'.length) };
  if (/^(https?:|mailto:)/i.test(href)) return { kind: 'external', url: href };
  if (href.startsWith('#')) return { kind: 'doc', slug: from, anchor: href.slice(1) || null };
  const m = /^(?:\.\/)?([\w-]+)\.md(?:#(.*))?$/.exec(href);
  if (m?.[1]) return { kind: 'doc', slug: m[1], anchor: m[2] || null };
  return { kind: 'other' };
}

const ALERTS: Record<string, string> = { NOTE: 'Note', TIP: 'Tip', IMPORTANT: 'Important', WARNING: 'Warning', CAUTION: 'Caution' };

function escapeAttr(s: string): string {
  return s.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;');
}

/** The page as sanitised HTML, with links and images rewritten for the app. */
export function render(slug: string): string {
  const p = page(slug);
  if (!p) return '';
  const seen = new Map<string, number>();
  const md = new Marked({ gfm: true });
  md.use({
    renderer: {
      heading(this: { parser: { parseInline(t: Tokens.Generic[]): string } }, t: Tokens.Heading) {
        const inner = this.parser.parseInline(t.tokens);
        const id = uniqueId(seen, slugify(t.text.replace(/`/g, '').replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')));
        return `<h${t.depth} id="${id}">${inner}</h${t.depth}>\n`;
      },
      link(this: { parser: { parseInline(t: Tokens.Generic[]): string } }, t: Tokens.Link) {
        const inner = this.parser.parseInline(t.tokens);
        const target = resolveLink(t.href, slug);
        switch (target.kind) {
          case 'try':
            return `<a href="#" class="try" data-try="${escapeAttr(target.action)}">${inner}</a>`;
          case 'doc':
            return `<a href="#" data-doc="${escapeAttr(target.slug)}${target.anchor ? `#${escapeAttr(target.anchor)}` : ''}">${inner}</a>`;
          case 'external':
            return `<a href="#" data-ext="${escapeAttr(target.url)}" title="${escapeAttr(target.url)}">${inner}</a>`;
          default:
            return inner;
        }
      },
      image(t: Tokens.Image) {
        const url = imageUrls[`/docs/${t.href.replace(/^\.\//, '')}`];
        if (!url) return escapeAttr(t.text);
        return `<img src="${url}" alt="${escapeAttr(t.text)}" loading="lazy">`;
      },
      blockquote(this: { parser: { parse(t: Tokens.Generic[]): string } }, t: Tokens.Blockquote) {
        const inner = this.parser.parse(t.tokens);
        const m = /^<p>\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\]\s*/.exec(inner);
        const name = m?.[1];
        if (!m || !name) return `<blockquote>${inner}</blockquote>\n`;
        const kind = name.toLowerCase();
        const body = `<p>${inner.slice(m[0].length)}`.replace(/^<p><\/p>\s*/, '');
        return `<div class="alert alert-${kind}"><p class="alert-title">${ALERTS[name]}</p>${body}</div>\n`;
      },
    },
  });
  const html = md.parse(p.source, { async: false }) as string;
  return DOMPurify.sanitize(html, { ADD_ATTR: ['data-try', 'data-doc', 'data-ext', 'loading'] });
}

/** Search entries for the command palette: each page and each of its sections. */
export interface SearchEntry {
  slug: string;
  anchor: string | null;
  label: string;
  /** The section's words, lower case and without Markdown, for matching on body text. */
  text: string;
}

/** Markdown to plain lower-case words (good enough for matching, not for display). */
function plain(md: string): string {
  return md
    .replace(/```[\s\S]*?```/g, ' ')
    .replace(/!\[[^\]]*\]\([^)]*\)/g, ' ')
    .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
    .replace(/<[^>]+>/g, ' ')
    .replace(/[`*_>|#\\]/g, ' ')
    .replace(/\s+/g, ' ')
    .toLowerCase();
}

/** Search entries for the command palette: each page (its intro) and each of its sections. */
export function searchEntries(): SearchEntry[] {
  const out: SearchEntry[] = [];
  for (const p of pages) {
    const hs = headings(p.source);
    let i = 0;
    // walk the lines once, collecting each h2/h3 section's text (deeper headings stay in it)
    let current: SearchEntry = { slug: p.slug, anchor: null, label: p.title, text: '' };
    let body: string[] = [];
    let fenced = false;
    const flush = () => out.push({ ...current, text: plain(body.join('\n')) });
    for (const line of p.source.split(/\r?\n/)) {
      if (/^\s*```/.test(line)) fenced = !fenced;
      const m = !fenced && /^(#{1,4})\s+/.exec(line);
      if (m) {
        const h = hs[i++];
        if (h && (h.depth === 2 || h.depth === 3)) {
          flush();
          current = { slug: p.slug, anchor: h.id, label: `${p.title} › ${h.text}`, text: '' };
          body = [];
          continue;
        }
      }
      body.push(line);
    }
    flush();
  }
  return out;
}
