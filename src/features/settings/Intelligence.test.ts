import { createElement, type ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { I18nProvider, daemonText, catalogs, type Locale } from '../../i18n';
import { IntelligenceReport, type IntelligenceStatus } from './Intelligence';

const sample: IntelligenceStatus = {
  feed: { updatedAt: 1230000000000, benchmarkAt: 0, models: 12, benchmarks: 0, stale: true, benchmarkStale: true },
  models: [{ model: 'gpt/example', runs: 5, successes: 3, tests: 1, input: 0, output: null, coding: 0 }],
  history: [{ at: 1230000000000, model: 'gpt/example', previous: 'gpt/old', category: 'edit', reason: 'quality' }],
  blocked: [],
  error: 'Feed unavailable',
};

function render(locale: Locale, data = sample, online = true) {
  const children: ReactNode = createElement(IntelligenceReport, { data, busy: false, online, reset() {}, exclude() {} });
  return renderToStaticMarkup(createElement(I18nProvider, { locale, children }));
}

describe('Intelligence report', () => {
  it('distinguishes zero from missing rates and identifies stale and absent sources', () => {
    const html = render('en');
    expect(html).toContain('Input 0 · Output —');
    expect(html).toContain('Coding score · 0');
    expect(html).toContain('Out of date');
    expect(html).toContain('No data yet');
    expect(html).toContain('Feed unavailable');
    expect(html).toContain('Exclude gpt/example');
  });

  it('shows local results offline and hides repeated exclusions', () => {
    const html = render('it', { ...sample, error: 'Test failed', blocked: ['gpt/example'] }, false);
    expect(html).toContain('Modifica · Qualità superiore');
    expect(html).toContain('Task completati: 3/5');
    expect(html).toContain('Esclusi dalle promozioni · gpt/example');
    expect(html).not.toContain('Escludi gpt/example');
    expect(html).toContain('Test failed');
    expect(html).not.toContain('Voci di catalogo');
    expect(daemonText(catalogs.it, 'Lumen Intelligence · cost')).toBe('Lumen Intelligence · Costo inferiore');
  });

  it('escapes model names and keeps unfamiliar reasons visible', () => {
    const html = render('en', { ...sample, history: [{ ...sample.history[0], model: '<script>', reason: 'future reason' }] });
    expect(html).toContain('&lt;script&gt;');
    expect(html).toContain('future reason');
  });
});
