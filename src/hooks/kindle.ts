// What the computer has for Kindle's KFX (calibre, jhowell's plugins, Kindle Previewer): asked once and shared by
// the settings and the book pages; "Проверить снова" asks calibre again for everyone.
import { useEffect, useSyncExternalStore } from 'react';
import { api } from '../api/commands';
import type { KindleStatus } from '../api/types';
import { errorMessage } from '../lib/errors';
import { isDesktop } from '../lib/platform';

interface State {
  status: KindleStatus | null;
  loading: boolean;
  error: string | null;
}

let state: State = { status: null, loading: false, error: null };
let started = false;
const listeners = new Set<() => void>();

function set(next: Partial<State>) {
  state = { ...state, ...next };
  for (const l of listeners) l();
}

/** Asks the core; `refresh` makes it ask calibre again instead of its recent answer. */
export async function refreshKindle(refresh = true): Promise<void> {
  if (!isDesktop) return;
  set({ loading: true, error: null });
  try {
    set({ status: await api.kindleStatus(refresh), loading: false });
  } catch (e) {
    set({ loading: false, error: errorMessage(e) });
  }
}

const subscribe = (cb: () => void) => {
  listeners.add(cb);
  return () => listeners.delete(cb);
};

export function useKindle(): State & { refresh: () => Promise<void> } {
  const s = useSyncExternalStore(subscribe, () => state, () => state);
  useEffect(() => {
    if (!started && isDesktop) {
      started = true;
      void refreshKindle(false);
    }
  }, []);
  return { ...s, refresh: () => refreshKindle(true) };
}
