import { expect, it, vi } from 'vitest';
import { printable } from './exportChat';

it('keeps fenced HTML inert and preserves embedded fences in print', () => {
  const elements: { textContent?: string }[] = [];
  vi.stubGlobal('document', { createElement: () => ({ append: (node: object) => elements.push(node) }) });
  try {
    printable('# Example\n\n````text\n<img src=x>\n```\n````');
    expect(elements.map((node) => node.textContent)).toEqual(['Example', '<img src=x>\n```']);
  } finally { vi.unstubAllGlobals(); }
});
