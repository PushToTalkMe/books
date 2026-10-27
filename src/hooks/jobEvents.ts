// Events of the core, subscribed to once for the whole app (startJobEvents in App) and fanned out to components.
import { useEffect, useRef, useSyncExternalStore } from 'react';
import { subscribe } from '../api/events';
import type { JobLog, JobProgress, LogEntry, ProjectChanged } from '../api/types';

type ProgressMap = ReadonlyMap<string, JobProgress>;

let progress: ProgressMap = new Map();
const progressListeners = new Set<() => void>();
const logListeners = new Set<(e: JobLog) => void>();
const changedListeners = new Set<(e: ProjectChanged) => void>();

function setProgress(next: ProgressMap) {
  progress = next;
  for (const l of progressListeners) l();
}

function onProgress(p: JobProgress) {
  const next = new Map(progress);
  next.set(p.projectId, p);
  setProgress(next);
}

let active = 0;
let unlisteners: Promise<(() => void) | null>[] = [];

/** Subscribes to the core's events; returns the cleanup. Safe to call twice (React StrictMode). */
export function startJobEvents(): () => void {
  if (active++ === 0) {
    const guard = (p: Promise<() => void>) =>
      p.catch((e: unknown) => {
        console.error('Folio: cannot subscribe to events', e);
        return null;
      });
    unlisteners = [
      guard(subscribe('job-progress', (p) => onProgress(p))),
      guard(subscribe('job-log', (e) => logListeners.forEach((l) => l(e)))),
      guard(subscribe('project-changed', (e) => changedListeners.forEach((l) => l(e)))),
    ];
  }
  return () => {
    if (--active > 0) return;
    const list = unlisteners;
    unlisteners = [];
    for (const p of list) void p.then((un) => un?.());
  };
}

/** Forget the live state of a project, e.g. after starting or pausing it; the next event or reload fills it in. */
export function clearProgress(projectId: string): void {
  if (!progress.has(projectId)) return;
  const next = new Map(progress);
  next.delete(projectId);
  setProgress(next);
}

function subscribeProgress(cb: () => void): () => void {
  progressListeners.add(cb);
  return () => progressListeners.delete(cb);
}

/** The latest "job-progress" of one project (undefined until the first event). */
export function useJobProgress(projectId: string): JobProgress | undefined {
  return useSyncExternalStore(
    subscribeProgress,
    () => progress.get(projectId),
    () => undefined,
  );
}

/** The latest "job-progress" of every project. */
export function useAllJobProgress(): ProgressMap {
  return useSyncExternalStore(
    subscribeProgress,
    () => progress,
    () => progress,
  );
}

/** New log entries of a project. */
export function useJobLog(projectId: string, cb: (entry: LogEntry) => void): void {
  const ref = useRef(cb);
  ref.current = cb;
  useEffect(() => {
    const l = (e: JobLog) => {
      if (e.projectId === projectId) ref.current(e.entry);
    };
    logListeners.add(l);
    return () => {
      logListeners.delete(l);
    };
  }, [projectId]);
}

/**
 * "project-changed" for one project (or any, with null), throttled: during a job units change constantly,
 * and a view only needs to catch up every few seconds.
 */
export function useProjectChanged(projectId: string | null, cb: () => void, throttleMs = 2500): void {
  const ref = useRef(cb);
  ref.current = cb;
  useEffect(() => {
    let last = 0;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const fire = () => {
      timer = null;
      last = Date.now();
      ref.current();
    };
    const l = (e: ProjectChanged) => {
      if (projectId !== null && e.projectId !== projectId) return;
      if (timer) return;
      const wait = last + throttleMs - Date.now();
      if (wait <= 0) fire();
      else timer = setTimeout(fire, wait);
    };
    changedListeners.add(l);
    return () => {
      changedListeners.delete(l);
      if (timer) clearTimeout(timer);
    };
  }, [projectId, throttleMs]);
}
