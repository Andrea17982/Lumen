import { expect, it } from 'vitest';
import { daily } from './UsageHistory';

it('keeps missing samples, estimates and zero distinct and never adds quota percentages', () => {
  const row = { day: '2026-12-01', account: '1', name: 'A', agent: 'gpt', project: null, reported: null, estimate: null, quota: 80, missing: 0 };
  expect(daily([row, { ...row, quota: 20 }, { ...row, project: 'p', reported: 0, estimate: 5, quota: null, missing: 2 }]))
    .toEqual([[row.day, { reported: 0, estimate: 5, quota: 80, missing: 2 }]]);
  expect(daily([row])[0][1].reported).toBeNull();
});
