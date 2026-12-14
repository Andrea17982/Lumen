import { expect, it } from 'vitest';
import { dates } from './ChatSearch';

it('includes the last local day even across a clock change', () => {
  expect(dates('2026-03-29', '2026-03-29')).toEqual({ since: +new Date(2026, 2, 29), until: +new Date(2026, 2, 30) });
  expect(dates('', '').until).toBeGreaterThan(Date.now());
});
