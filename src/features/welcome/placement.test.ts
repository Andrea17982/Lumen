import { describe, expect, it } from 'vitest';
import { place } from './placement';

const view = { width: 1200, height: 800 };
const card = { width: 400, height: 200 };

describe('tour card placement', () => {
  it('goes to the right of a sidebar control, its arrow on the control', () => {
    const p = place({ top: 100, left: 10, width: 300, height: 40 }, card, view);
    expect(p.side).toBe('right');
    expect(p.left).toBe(326);
    expect(p.top + p.arrow).toBe(120);
  });

  it('goes above a wide composer at the bottom, within the window', () => {
    const p = place({ top: 650, left: 300, width: 900, height: 120 }, card, view);
    expect(p.side).toBe('top');
    expect(p.top).toBe(434);
    expect(p.left + card.width).toBeLessThanOrEqual(view.width - 12);
  });

  it('is centred when there is nothing to point at, or no room beside it', () => {
    expect(place(null, card, view).side).toBe('center');
    expect(place({ top: 0, left: 0, width: 1200, height: 800 }, card, view).side).toBe('center');
  });
});
