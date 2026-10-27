import type { JobProgress, JobStatus, StageInfo, StageKey } from '../../api/types';
import { Icon } from '../../components/Icon';
import { ProgressBar } from '../../components/ProgressBar';
import { Spinner } from '../../components/Spinner';
import { formatInt } from '../../lib/format';
import { STAGE_HINT, STAGE_LABEL, STAGE_STATE_LABEL, stagesOf } from '../../lib/labels';

type ViewState = StageInfo['state'] | 'paused';

interface Props {
  stages: StageInfo[];
  status: JobStatus;
  live: JobProgress | undefined;
  /** Scans start with recognition. */
  scan: boolean;
}

export function StageList({ stages, status, live, scan }: Props) {
  const byKey = new Map(stages.map((s) => [s.key, s]));
  const list: StageInfo[] = stagesOf(scan).map((key: StageKey) => byKey.get(key) ?? { key, state: 'pending', done: 0, total: 0 });
  const liveStage = live && (live.status === 'running' || live.status === 'paused') ? live.stage : null;

  return (
    <ol className="stages">
      {list.map((s) => {
        const isLive = liveStage === s.key && live;
        let state: ViewState = s.state;
        if (isLive) state = live.status === 'running' ? 'running' : 'paused';
        else if (s.state === 'running' && status !== 'running') state = 'paused';
        const done = isLive ? live.done : s.done;
        const total = isLive ? live.total : s.total;
        const active = state === 'running' || state === 'paused';

        return (
          <li key={s.key} className={`stage stage-${state}`}>
            <span className="stage-mark" aria-hidden="true">
              {state === 'done' ? (
                <Icon name="check" size={16} />
              ) : state === 'running' ? (
                <Spinner size={16} />
              ) : state === 'paused' ? (
                <Icon name="pause" size={14} />
              ) : state === 'skipped' ? (
                '–'
              ) : null}
            </span>
            <div className="stage-body">
              <div className="stage-line">
                <span className="stage-name">{STAGE_LABEL[s.key]}</span>
                <span className="stage-state">
                  {state === 'paused' ? 'на паузе' : STAGE_STATE_LABEL[state]}
                  {total > 0 && state !== 'skipped' && state !== 'pending' && (
                    <span className="stage-count">
                      {' · '}
                      {formatInt(done)} / {formatInt(total)}
                    </span>
                  )}
                </span>
              </div>
              <p className="stage-hint">{STAGE_HINT[s.key]}</p>
              {active && total > 0 && <ProgressBar value={done / total} size="sm" active={state === 'running'} label={STAGE_LABEL[s.key]} />}
            </div>
          </li>
        );
      })}
    </ol>
  );
}
