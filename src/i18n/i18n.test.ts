import { describe, expect, it } from 'vitest';
import { en } from './en';
import { it as itCatalog } from './it';
import { plural } from './plural';
import { formatNumber, formatPercent, formatRelative } from './format';
import { daemonText, lumenText } from './index';

type Leaf = string | ((...args: never[]) => string);
function leaves(obj: object, prefix = ''): [string, Leaf][] {
  return Object.entries(obj).flatMap(([k, v]) =>
    typeof v === 'object' && v !== null ? leaves(v, `${prefix}${k}.`) : [[`${prefix}${k}`, v as Leaf] as [string, Leaf]],
  );
}
// Sample arguments for parameterised messages, by name.
const sample = (fn: (...args: never[]) => string) => (fn as (...a: unknown[]) => string)(fn.length ? 3 : undefined, 'x');
const render = (v: Leaf) => (typeof v === 'function' ? sample(v) : v);

// Words that are the same in both languages on purpose.
const sameInBoth = new Set([
  'intelligence.name', 'intelligence.categories.git', 'intelligence.categories.refactor',
  'appName', 'modeAuto', 'accounts.emergencyAuto', 'styles.ink', 'styles.satin', 'language.en', 'language.it', 'kinds.skill', 'kinds.browser', 'welcome.tourSteps.4.title', 'welcome.demo.branch', 'general.codeMode', 'general.version', 'orchestra.title', 'worktree.branch', 'worktree.pr', 'settings.sections.pro', 'pro.states.pro', 'pro.states.offline',
]);

describe('catalogs', () => {
  const english = new Map(leaves(en));
  const italian = new Map(leaves(itCatalog));

  it('have the same keys', () => {
    // The service's English phrases are translated only where the language differs.
    const own = (keys: Iterable<string>) => [...keys].filter((k) => !k.startsWith('daemon.')).sort();
    expect(own(italian.keys())).toEqual(own(english.keys()));
  });

  it('translate the service phrases part by part and keep unknown ones', () => {
    expect(daemonText(itCatalog, 'Bounded task: balanced model with proportional reasoning · personalized from your choices')).toBe('Compito circoscritto: modello bilanciato, con ragionamento proporzionato · adattata alle tue scelte');
    expect(daemonText(itCatalog, 'agy · Gemini 4 · provider default reasoning')).toBe('agy · Gemini 4 · ragionamento predefinito del provider');
    expect(daemonText(en, 'Cancelled')).toBe('Cancelled');
    expect(daemonText(itCatalog, 'Something new')).toBe('Something new');
  });

  it('translate only the summary lines Lumen writes', () => {
    const reply = [
      'Done: 3 of 4 done',
      '',
      '**Team result by Lumen**',
      '- Mode: Parallel',
      '- Subtasks: 4 of 4 done',
      '- Independent audit: not run',
      '',
      '**Verification by Lumen**',
      '- JavaScript test (.): passed',
    ].join('\n');
    expect(lumenText(itCatalog, reply)).toBe(
      [
        'Done: 3 of 4 done',
        '',
        '**Risultato del team, verificato da Lumen**',
        '- Modalità: in parallelo',
        '- Sottotask: 4 di 4 completate',
        '- Revisione indipendente: non eseguita',
        '',
        '**Verifica di Lumen**',
        '- JavaScript test (.): superato',
      ].join('\n'),
    );
    expect(lumenText(en, reply)).toBe(reply);
    expect(lumenText(itCatalog, '- Mode: Parallel')).toBe('- Mode: Parallel');
  });

  it('leave the agent own lines and code blocks as written', () => {
    const reply = ['- Build: passed', '```', 'failed', '```', '', '**Verification by Lumen**', '- JavaScript test (.): passed'].join('\n');
    expect(lumenText(itCatalog, reply)).toBe(['- Build: passed', '```', 'failed', '```', '', '**Verifica di Lumen**', '- JavaScript test (.): superato'].join('\n'));
  });

  it('translate the Orchestra plan headline and difficulties, in the old and new format', () => {
    const plan = ['**Orchestra plan** · Three features', '', '- **Export** — Gemini 4 Hydrogen (High) (trivial)', '- **Stats** — Claude Code · normal'].join('\n');
    expect(lumenText(itCatalog, plan)).toBe(
      ['**Piano di Orchestra** · Three features', '', '- **Export** — Gemini 4 Hydrogen (High) · semplice', '- **Stats** — Claude Code · normale'].join('\n'),
    );
    expect(lumenText(en, plan)).toBe(plan);
  });

  it('have no empty messages', () => {
    for (const [key, value] of [...english, ...italian]) expect(render(value).trim(), key).not.toBe('');
  });

  it('are translated, except words shared by both languages', () => {
    const untranslated = [...english].filter(([k, v]) => !sameInBoth.has(k) && render(v) === render(italian.get(k)!)).map(([k]) => k);
    expect(untranslated).toEqual([]);
  });

  it('use typographic apostrophes and ellipses in Italian', () => {
    for (const [key, value] of italian) {
      expect(render(value), key).not.toMatch(/\w'\w/);
      expect(render(value), key).not.toContain('...');
    }
  });

  it('pluralise', () => {
    expect(en.editedFiles(1)).toBe('Edited 1 file');
    expect(en.editedFiles(3)).toBe('Edited 3 files');
    expect(itCatalog.editedFiles(1)).toBe('Modificato 1 file');
    expect(itCatalog.checksPassed(2)).toBe('2 verifiche superate');
    expect(plural(0, 'it', { one: 'uno', other: 'altri' })).toBe('altri');
  });
});

describe('formats', () => {
  it('show absent values as absent, never as zero', () => {
    expect(formatPercent('it', null)).toBe('—');
    expect(formatNumber('en', undefined)).toBe('—');
    expect(formatPercent('en', 0)).toBe('0%');
  });

  it('follow the locale', () => {
    expect(formatNumber('it', 1234.5)).toBe('1234,5');
    expect(formatNumber('en', 1234.5)).toBe('1,234.5');
    expect(formatPercent('it', 72.4)).toBe('72%');
  });

  it('say relative times in words', () => {
    const now = Date.UTC(2026, 10, 24, 12);
    expect(formatRelative('en', now + 3 * 3600_000, now)).toBe('in 3 hours');
    expect(formatRelative('it', now + 3 * 3600_000, now)).toBe('tra 3 ore');
    expect(formatRelative('it', now - 5 * 60_000, now)).toBe('5 minuti fa');
    expect(formatRelative('en', now - 86400_000, now)).toBe('yesterday');
  });
});
