import { listen } from '@tauri-apps/api/event';
import { inTauri } from '../lib/platform';
import { loadMock } from './commands';
import type { JobLog, JobProgress, ModelPull, OcrControlRequest, ProjectChanged } from './types';

export interface EventMap {
  'job-progress': JobProgress;
  'job-log': JobLog;
  'project-changed': ProjectChanged;
  'ocr-control-request': OcrControlRequest;
  'model-pull': ModelPull;
}
export type EventName = keyof EventMap;

/** Subscribes to an event of the core (or of the mock in a browser). Resolves to the unsubscribe function. */
export async function subscribe<K extends EventName>(name: K, cb: (payload: EventMap[K]) => void): Promise<() => void> {
  if (inTauri) return listen<EventMap[K]>(name, (e) => cb(e.payload));
  const { bus } = await loadMock();
  return bus.on(name, cb);
}
