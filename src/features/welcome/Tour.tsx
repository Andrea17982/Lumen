import { useEffect, useRef, useState, type CSSProperties, type RefObject } from 'react';
import { createPortal } from 'react-dom';
import { Button } from '../../design/components';
import { Icon, type IconName } from '../../design/icons';
import { useT } from '../../i18n';
import { useSyncClient } from '../../sync/react';
import { place, type Box, type Place } from './placement';
import s from './Welcome.module.css';

export const tourTargets = ['newTask', 'project', 'composer', 'agent', 'auto', 'access', 'stop', 'task', 'maintenance'];
const icons: IconName[] = ['plus', 'folder', 'file', 'terminal', 'info', 'shield', 'stop', 'folder', 'gear'];
/** Room between the highlighted control and its neon frame. */
const PAD = 6;

/**
 * The quick tour: the window dims except for the control the step is about, framed by a moving
 * neon line, and a card beside it explains the step. Both glide to the next control.
 */
export function Tour({ index, onStep, root, onClose }: { index: number; onStep: (index: number) => void; root: RefObject<HTMLDivElement | null>; onClose: () => void }) {
  const t = useT();
  const w = t.welcome;
  const sync = useSyncClient();
  const heading = useRef<HTMLHeadingElement>(null);
  const card = useRef<HTMLElement>(null);
  const [target, setTarget] = useState<Box | null>(null);
  const [spot, setSpot] = useState<Place | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const { title, body } = w.tourSteps[index];
  const last = index === tourTargets.length - 1;

  useEffect(() => heading.current?.focus(), [index]);
  useEffect(() => {
    const area = root.current;
    if (!area) return;
    let element: HTMLElement | null = null;
    let seen = '';
    let frame = 0;
    // Controls appear, move and resize (streaming output, the sidebar, the window): follow them
    // every frame while the tour is open, and render only when something actually moved.
    const follow = () => {
      const next = area.querySelector<HTMLElement>(`[data-tour-target="${tourTargets[index]}"]`);
      if (next !== element) {
        element?.removeAttribute('data-tour-highlight');
        element = next;
        element?.setAttribute('data-tour-highlight', '');
      }
      const r = element?.getBoundingClientRect();
      // The frame stays inside the window, also round a control that spans its full width.
      const top = r && Math.max(r.top - PAD, 2);
      const left = r && Math.max(r.left - PAD, 2);
      const box = r && r.width && r.height && top !== undefined && left !== undefined
        ? { top, left, width: Math.min(r.right + PAD, innerWidth - 2) - left, height: Math.min(r.bottom + PAD, innerHeight - 2) - top }
        : null;
      const size = { width: card.current?.offsetWidth ?? 0, height: card.current?.offsetHeight ?? 0 };
      const at = place(box, size, { width: innerWidth, height: innerHeight });
      const key = JSON.stringify([box, at]);
      if (key !== seen) {
        seen = key;
        setTarget(box);
        setSpot(at);
      }
      frame = requestAnimationFrame(follow);
    };
    follow();
    return () => {
      cancelAnimationFrame(frame);
      element?.removeAttribute('data-tour-highlight');
    };
  }, [index, root]);

  async function finish(skipped: boolean) {
    setBusy(true);
    setFailed(false);
    try {
      await sync.updateOnboarding(skipped ? 'skipTour' : 'finishTour');
      onClose();
    } catch {
      setFailed(true);
    } finally {
      setBusy(false);
    }
  }

  const position = spot ? ({ top: spot.top, left: spot.left, '--arrow': `${spot.arrow}px` } as CSSProperties) : undefined;
  return createPortal(
    <div className={s.tourLayer}>
      <div className={s.spotlight} aria-hidden="true" data-empty={target ? undefined : ''} style={target ?? undefined}>
        {target && (
          <>
            <span className={s.glow}><span className={s.neon} /></span>
            <span className={s.neon} />
          </>
        )}
      </div>
      <section ref={card} className={s.coach} role="dialog" aria-labelledby="tour-title" data-side={spot?.side} data-ready={spot ? '' : undefined} style={position}>
        <span className={s.arrow} aria-hidden="true" />
        <div className={s.coachHead}>
          <span><Icon name="compass" size={14} />{w.tour}</span>
          <span>{w.progress(index + 1, tourTargets.length)}</span>
        </div>
        <div className={s.progressTrack} aria-hidden="true">
          <span style={{ width: `${((index + 1) / tourTargets.length) * 100}%` }} />
        </div>
        <div key={index} className={s.coachBody}>
          <h2 tabIndex={-1} ref={heading} id="tour-title">{title}</h2>
          <p>{body}</p>
          {!target && <p className={s.example}><Icon name={icons[index]} />{w.example} · {[t.newTask, t.sidebar.project, t.composerPlaceholder, t.composer.agent, t.modeAuto, t.composer.access, t.stop, w.tourSteps[7].title, t.settings.sections.maintenance][index]}</p>}
          {failed && <p role="alert" className={s.error}>{w.saveError}</p>}
        </div>
        <div className={s.coachActions}>
          <Button variant="plain" isDisabled={busy} onPress={() => void finish(true)}>{w.skipTour}</Button>
          {failed && <Button variant="plain" onPress={onClose}>{w.leave}</Button>}
          <span className={s.grow} />
          {index > 0 && <Button variant="plain" icon="back" isDisabled={busy} onPress={() => onStep(index - 1)}>{w.back}</Button>}
          <Button variant="primary" isDisabled={busy} onPress={() => (last ? void finish(false) : onStep(index + 1))}>
            {last ? w.endTour : w.next}
            {!last && <Icon name="next" size={14} />}
          </Button>
        </div>
      </section>
    </div>,
    document.body,
  );
}
