import { memo } from 'react';
import type { JobProgress, JobStatus, Project } from '../../api/types';
import { Notice } from '../../components/Notice';
import { ActivityLog } from './ActivityLog';
import type { RegisterPendingSave } from './BookPage';
import { OptionsForm } from './OptionsForm';
import { StageList } from './StageList';

interface Props {
  project: Project;
  status: JobStatus;
  live: JobProgress | undefined;
  onProjectUpdate: (p: Project) => void;
  registerPendingSave: RegisterPendingSave;
}

export const ProgressTab = memo(function ProgressTab({ project, status, live, onProjectUpdate, registerPendingSave }: Props) {
  return (
    <div className="progress-tab">
      <div className="progress-main">
        <section className="card" aria-labelledby="stages-title">
          <h2 id="stages-title" className="card-title">
            Этапы
          </h2>
          <StageList stages={project.stages} status={status} live={live} scan={project.scan !== null} />
        </section>

        {project.warnings.length > 0 && (
          <Notice tone="warn" title="При чтении файла">
            <ul className="plain-list">
              {project.warnings.map((w, i) => (
                <li key={i}>{w}</li>
              ))}
            </ul>
          </Notice>
        )}

        <section className="card" aria-labelledby="log-title">
          <h2 id="log-title" className="card-title">
            Журнал
          </h2>
          <ActivityLog projectId={project.id} />
        </section>
      </div>

      <div className="progress-side">
        <OptionsForm project={project} status={status} onSaved={onProjectUpdate} registerPendingSave={registerPendingSave} />
      </div>
    </div>
  );
});
