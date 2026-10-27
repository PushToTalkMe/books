// App-wide settings: loaded once. The settings page edits a draft kept here, so unsaved changes survive navigation.
import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from 'react';
import { api } from '../api/commands';
import type { Endpoint, Settings } from '../api/types';
import { errorMessage } from '../lib/errors';

interface SettingsContextValue {
  saved: Settings | null;
  draft: Settings | null;
  dirty: boolean;
  loading: boolean;
  error: string | null;
  reload: () => void;
  setDraft: (update: (d: Settings) => Settings) => void;
  resetDraft: () => void;
  /** Saves the draft (or `next`, e.g. a normalised draft); rejects with the core's message. */
  save: (next?: Settings) => Promise<Settings>;
}

const SettingsContext = createContext<SettingsContextValue | null>(null);

export function SettingsProvider({ children }: { children: ReactNode }) {
  const [saved, setSaved] = useState<Settings | null>(null);
  const [draft, setDraftState] = useState<Settings | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const reload = useCallback(() => {
    setLoading(true);
    setError(null);
    api
      .settingsGet()
      .then((s) => {
        setSaved(s);
        setDraftState(s);
      })
      .catch((e: unknown) => setError(errorMessage(e)))
      .finally(() => setLoading(false));
  }, []);

  useEffect(reload, [reload]);

  const setDraft = useCallback((update: (d: Settings) => Settings) => {
    setDraftState((d) => (d ? update(d) : d));
  }, []);

  const resetDraft = useCallback(() => setDraftState(saved), [saved]);

  const save = useCallback(
    async (next?: Settings) => {
      const toSave = next ?? draft;
      if (!toSave) throw new Error('Настройки ещё не загружены');
      const result = await api.settingsSave(toSave);
      setSaved(result);
      setDraftState(result);
      return result;
    },
    [draft],
  );

  const dirty = useMemo(() => JSON.stringify(saved) !== JSON.stringify(draft), [saved, draft]);

  const value = useMemo(
    () => ({ saved, draft, dirty, loading, error, reload, setDraft, resetDraft, save }),
    [saved, draft, dirty, loading, error, reload, setDraft, resetDraft, save],
  );
  return <SettingsContext.Provider value={value}>{children}</SettingsContext.Provider>;
}

export function useSettings(): SettingsContextValue {
  const ctx = useContext(SettingsContext);
  if (!ctx) throw new Error('useSettings outside SettingsProvider');
  return ctx;
}

/** The endpoint a role uses: the chosen one, or the first in the list. */
export function roleEndpoint(settings: Settings | null, id: string | null): Endpoint | undefined {
  if (!settings) return undefined;
  return settings.endpoints.find((e) => e.id === id) ?? settings.endpoints[0];
}
