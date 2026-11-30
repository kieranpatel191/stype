import { marked } from 'marked';

const SAFE_LINK_PROTOCOLS = new Set(['http:', 'https:', 'mailto:', 'tel:']);

function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

function decodeHtmlEntities(raw: string): string {
  return raw
    .replace(/&amp;/g, '&')
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>');
}

function normalizeHref(href: string | null | undefined): string | null {
  if (!href) return null;
  const trimmed = href.trim();
  if (!trimmed) return null;
  if (trimmed.startsWith('#')) return trimmed;
  try {
    const url = new URL(trimmed, 'https://openless.local/');
    if (!SAFE_LINK_PROTOCOLS.has(url.protocol)) return null;
    return trimmed;
  } catch {
    return null;
  }
}

const QA_MARKDOWN_RENDERER = new marked.Renderer();
QA_MARKDOWN_RENDERER.html = (html: string) => escapeHtml(html);
QA_MARKDOWN_RENDERER.link = (href: string | null, title: string | null, text: string) => {
  const safeHref = normalizeHref(decodeHtmlEntities(href ?? ''));
  if (!safeHref) return `<span>${text}</span>`;
  const titleAttr = title ? ` title="${escapeHtml(title)}"` : '';
  return `<a href="${escapeHtml(safeHref)}"${titleAttr} target="_blank" rel="noreferrer noopener">${text}</a>`;
};
QA_MARKDOWN_RENDERER.image = (href: string | null, title: string | null, text: string) => {
  const safeHref = normalizeHref(decodeHtmlEntities(href ?? ''));
  if (!safeHref) return '';
  const titleAttr = title ? ` title="${escapeHtml(title)}"` : '';
  const alt = escapeHtml(text || '');
  return `<img src="${escapeHtml(safeHref)}" alt="${alt}"${titleAttr} loading="lazy" />`;
};

export function renderQaPlainText(raw: string): string {
  return `<pre>${escapeHtml(raw)}</pre>`;
}

export function renderQaMarkdown(markdown: string): string {
  // 保留 markdown 语义（尤其代码块），但把 raw HTML token 转义为纯文本，避免注入。
  const html = marked.parse(markdown, {
    async: false,
    gfm: true,
    breaks: true,
    renderer: QA_MARKDOWN_RENDERER,
  }) as string;
  return linkifyTerms(html);
}

/** 把 LLM 按约定标注的 [[关联词]] 转成可点击的下钻按钮。
 *  在 marked 渲染之后做:跳过 <pre>/<code> 代码段以及任意 HTML 标签 `<...>` 内部属性,
 *  避免链接 href / title / alt 属性中出现 `[[...]]` 时破坏 DOM 属性结构。 */
export function linkifyTerms(html: string): string {
  const parts = html.split(/(<pre[\s\S]*?<\/pre>|<code[\s\S]*?<\/code>|<[^>]+>)/g);
  return parts
    .map((part, index) => {
      if (index % 2 === 1) return part; // 代码块或 HTML 标签原样保留
      return part.replace(
        /\[\[([^\[\]<>]{1,48}?)\]\]/g,
        (_m, term: string) => {
          const decoded = decodeHtmlEntities(term.trim());
          if (!decoded) return _m;
          const safe = escapeHtml(decoded);
          return `<button type="button" class="qa-term" data-term="${safe}">${safe}</button>`;
        },
      );
    })
    .join('');
}
