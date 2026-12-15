export interface Box { top: number; left: number; width: number; height: number }
export interface Size { width: number; height: number }
export type Side = 'right' | 'bottom' | 'top' | 'left' | 'center';
/** Where the tour card goes, and where its arrow points along the facing edge (px from its start). */
export interface Place { side: Side; top: number; left: number; arrow: number }

const GAP = 16;
const EDGE = 12;
const clamp = (v: number, min: number, max: number) => Math.min(Math.max(v, min), Math.max(min, max));

/** Beside the highlighted area where the card fits whole (right, below, above, left), else centred. */
export function place(target: Box | null, card: Size, view: Size): Place {
  const centred: Place = { side: 'center', top: (view.height - card.height) / 2, left: (view.width - card.width) / 2, arrow: 0 };
  if (!target) return centred;
  const fits: Record<Exclude<Side, 'center'>, boolean> = {
    right: target.left + target.width + GAP + card.width + EDGE <= view.width,
    bottom: target.top + target.height + GAP + card.height + EDGE <= view.height,
    top: target.top - GAP - card.height - EDGE >= 0,
    left: target.left - GAP - card.width - EDGE >= 0,
  };
  const side = (['right', 'bottom', 'top', 'left'] as const).find((s) => fits[s]);
  if (!side) return centred;
  if (side === 'right' || side === 'left') {
    const top = clamp(target.top + target.height / 2 - card.height / 2, EDGE, view.height - card.height - EDGE);
    const left = side === 'right' ? target.left + target.width + GAP : target.left - GAP - card.width;
    return { side, top, left, arrow: clamp(target.top + target.height / 2 - top, 20, card.height - 20) };
  }
  const left = clamp(target.left + target.width / 2 - card.width / 2, EDGE, view.width - card.width - EDGE);
  const top = side === 'bottom' ? target.top + target.height + GAP : target.top - GAP - card.height;
  return { side, top, left, arrow: clamp(target.left + target.width / 2 - left, 20, card.width - 20) };
}
