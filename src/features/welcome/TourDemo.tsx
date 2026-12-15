import { Button } from '../../design/components';
import { Icon } from '../../design/icons';
import { useT } from '../../i18n';
import c from '../composer/Composer.module.css';
import s from './Welcome.module.css';

/**
 * The conversation the tour shows when none is open: a running task with every control the tour
 * points at. Only an illustration, so it is inert and hidden from assistive technology; the tour
 * card says what each part does.
 */
export function TourDemo() {
  const t = useT();
  const d = t.welcome.demo;
  const chevron = <Icon name="chevronDown" size={14} />;
  return (
    <div className={s.demo} inert aria-hidden="true">
      <header className={s.demoHeader}>
        <h2>{d.title}</h2>
        <span className={s.demoBadge}>{t.welcome.example}</span>
      </header>
      <div className={s.demoTask} data-tour-target="task">
        <Icon name="folder" size={14} />
        <span>{t.worktree.on}</span>
        <code>{d.branch}</code>
        <span className={s.grow} />
        <Button variant="plain">{t.worktree.discard}</Button>
        <Button variant="secondary">{t.worktree.publish}</Button>
      </div>
      <div className={s.demoTranscript}>
        <p className={s.demoUser}>{d.user}</p>
        <div className={s.demoAnswer}>
          <p>{d.answer}</p>
          <span className={s.demoWriting}>{t.writing}</span>
        </div>
      </div>
      <div className={c.composer}>
        <div className={c.box} data-tour-target="composer">
          <p className={`${c.input} ${s.demoPlaceholder}`}>{t.composerPlaceholder}</p>
          <div className={c.toolbar}>
            <Button variant="plain" data-tour-target="agent">{t.modeAuto}{chevron}</Button>
            <Button variant="plain" data-tour-target="auto">{t.composer.policies.default}{chevron}</Button>
            <Button variant="plain" data-tour-target="access">{t.access['file-edits']}{chevron}</Button>
            <span className={c.spacer} />
            <Button variant="secondary" data-tour-target="stop">{t.stop}</Button>
          </div>
        </div>
      </div>
    </div>
  );
}
