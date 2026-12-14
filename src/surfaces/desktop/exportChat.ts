import './print.css';

export function downloadMarkdown(text: string) {
  const link = document.createElement('a');
  link.href = URL.createObjectURL(new Blob([text], { type: 'text/markdown;charset=utf-8' }));
  link.download = 'Lumen.md';
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 60000);
}

// Only the daemon's headings and fenced blocks. Never interpret chat HTML or load remote media.
export function printable(text: string) {
  const sheet = document.createElement('div');
  sheet.id = 'lumen-print';
  let fence = '';
  let lines: string[] = [];
  for (const line of text.split('\n')) {
    if (fence) {
      if (line !== fence) { lines.push(line); continue; }
      const pre = document.createElement('pre');
      pre.textContent = lines.join('\n');
      sheet.append(pre);
      lines = [];
      fence = '';
    } else if (line.startsWith('`')) {
      fence = line.replace(/(text|diff)$/, '');
    } else if (line.startsWith('#')) {
      const level = line.indexOf(' ');
      const heading = document.createElement(level === 1 ? 'h1' : level === 2 ? 'h2' : 'h3');
      heading.textContent = line.slice(level + 1).replace(/\\(.)/g, '$1');
      sheet.append(heading);
    }
  }
  return sheet;
}

export function printPdf(text: string) {
  const sheet = printable(text);
  document.body.append(sheet);
  try { window.print(); } finally { sheet.remove(); }
}
