import { createContext, useContext, type ReactNode } from 'react';
import { I18nProvider as AriaI18nProvider } from 'react-aria-components';
import { en, type Catalog } from './en';
import { it } from './it';
import { languageTag } from './format';

export type Locale = 'en' | 'it';
export const catalogs: Record<Locale, Catalog> = { en, it };

/** The system language decides until the user picks one. */
export function systemLocale(): Locale {
  return navigator.languages.some((l) => l.toLowerCase().startsWith('it')) ? 'it' : 'en';
}

const Context = createContext<{ locale: Locale; t: Catalog }>({ locale: 'en', t: en });

export function I18nProvider({ locale, children }: { locale: Locale; children: ReactNode }) {
  // React Aria gets the same locale for its built-in labels, collation and number parsing.
  return (
    <Context value={{ locale, t: catalogs[locale] }}>
      <AriaI18nProvider locale={languageTag(locale)}>{children}</AriaI18nProvider>
    </Context>
  );
}

export function useT() {
  return useContext(Context).t;
}
export function useLocale() {
  return useContext(Context).locale;
}

/**
 * Text the service writes in English (route reasons, model notes, a few errors), shown in the
 * interface language. Parts joined with " · " are translated one by one; an unknown part stays
 * as written, so a new phrase is never hidden.
 */
export function daemonText(t: Catalog, text: string): string {
  return text
    .split(' · ')
    .map((part) => t.daemon[part.trim()] ?? part)
    .join(' · ');
}

/**
 * The summary lines Lumen appends to a finished reply ("Team result by Lumen", "Verification by
 * Lumen") and its Orchestra plan, in the interface language. Only lines from Lumen's first header on
 * change, never inside a code block: the agent's own text above it stays as written.
 */
export function lumenText(t: Catalog, text: string): string {
  if (!(text.includes(' by Lumen**') || text.startsWith('**Orchestra plan')) || Object.keys(t.daemon).length === 0) return text;
  const lines = text.split('\n');
  const from = lines.findIndex((line) => /^\*\*.+ by Lumen\*\*$/.test(line.trim()) || line.startsWith('**Orchestra plan'));
  let fenced = false;
  return lines
    .map((line, index) => {
      if (line.trimStart().startsWith('```')) fenced = !fenced;
      if (from < 0 || index < from || fenced) return line;
      const exact = t.daemon[line.trim()];
      if (exact) return exact;
      const plan = /^(\*\*Orchestra plan[^*]*\*\*)( · .*)$/.exec(line);
      if (plan && t.daemon[plan[1]]) return t.daemon[plan[1]] + plan[2];
      // "- **title** — agent · difficulty", or "(difficulty)" in older plans.
      const step = /^(- \*\*.+\*\* — .+?)(?: · | \()(trivial|normal|complex)\)?$/.exec(line);
      const difficulty = step && t.daemon[`difficulty:${step[2]}`];
      if (step && difficulty) return `${step[1]} · ${difficulty}`;
      const done = /^- Subtasks: (\d+) of (\d+) done$/.exec(line);
      const subtasks = t.daemon['- Subtasks: {done} of {total} done'];
      if (done && subtasks) return subtasks.replace('{done}', done[1]).replace('{total}', done[2]);
      const check = /^- (.+): (passed|failed|unavailable|incomplete)$/.exec(line);
      if (check && t.daemon[check[2]]) return `- ${check[1]}: ${t.daemon[check[2]]}`;
      return line;
    })
    .join('\n');
}
