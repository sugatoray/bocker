// The part of Markdown that image descriptions on Docker Hub use. The text
// comes from strangers and this page can control containers, so it only ever
// becomes text nodes and the elements below, never HTML.

const LINK = /!?\[([^\]]*)\]\(\s*<?([^\s)>]*)>?[^)]*\)/;
const INLINE = new RegExp(`(\`+)(.+?)\\1|\\*\\*(.+?)\\*\\*|${LINK.source}|<(https://[^\\s>]+)>`, 'g');

function node(tag, ...children) {
  const element = document.createElement(tag);
  element.append(...children);
  return element;
}

function link(label, target) {
  let url;
  try {
    url = new URL(target);
  } catch {
    return label;
  }
  if (url.protocol !== 'https:') return label;
  const anchor = node('a', label || url.href);
  anchor.href = url.href;
  anchor.target = '_blank';
  anchor.rel = 'noopener noreferrer';
  return anchor;
}

function inline(text) {
  const parts = [];
  let end = 0;
  for (const match of text.matchAll(INLINE)) {
    parts.push(text.slice(end, match.index));
    end = match.index + match[0].length;
    const [whole, ticks, code, bold, label, target, bare] = match;
    if (ticks) parts.push(node('code', code.trim()));
    else if (bold) parts.push(node('strong', ...inline(bold)));
    else if (bare) parts.push(link(bare, bare));
    // Images would load from other sites; badges say little without them.
    else if (whole.startsWith('!')) continue;
    else parts.push(link(label.replace(/[`*]/g, ''), target));
  }
  parts.push(text.slice(end));
  return parts.filter((part) => part !== '');
}

/** Turns `source` into elements. Headings start at `<h3>`. */
export function markdown(source) {
  const lines = source
    .replace(/\r/g, '')
    .replace(/<!--[\s\S]*?-->/g, '')
    .split('\n');
  const output = document.createDocumentFragment();
  let paragraph = [];
  let list = null;
  const flush = () => {
    const children = inline(paragraph.join(' '));
    if (children.length) output.append(node('p', ...children));
    paragraph = [];
  };
  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index];
    const fence = line.match(/^\s*(```+|~~~+)/);
    const heading = line.match(/^(#{1,6})\s+(.*?)\s*#*$/);
    const item = line.match(/^\s*([-*+]|\d+[.)])\s+(.*)$/);
    if (fence) {
      flush();
      list = null;
      const code = [];
      index += 1;
      while (index < lines.length && !lines[index].trim().startsWith(fence[1])) {
        code.push(lines[index]);
        index += 1;
      }
      output.append(node('pre', node('code', code.join('\n'))));
    } else if (heading) {
      flush();
      list = null;
      output.append(node(`h${Math.min(heading[1].length + 2, 6)}`, ...inline(heading[2])));
    } else if (item) {
      flush();
      const tag = /\d/.test(item[1]) ? 'ol' : 'ul';
      if (list?.localName !== tag) {
        list = node(tag);
        output.append(list);
      }
      list.append(node('li', ...inline(item[2])));
    } else if (!line.trim()) {
      flush();
    } else if (list && /^\s/.test(line) && !paragraph.length) {
      list.lastElementChild.append(' ', ...inline(line.trim()));
    } else {
      list = null;
      paragraph.push(line.trim().replace(/^>\s?/, ''));
    }
  }
  flush();
  return output;
}
