import { invoke } from '@tauri-apps/api/core';
import { inTauri } from '../lib/platform';
import type {
  Bible,
  Endpoint,
  ExportResult,
  Hardware,
  LogEntry,
  ProbeResult,
  Project,
  ProjectOptions,
  ProjectSummary,
  Settings,
  UnitView,
} from './types';

/** Every command of the core: its arguments (camelCase; Tauri maps them to snake_case) and its result. */
export interface CommandMap {
  settings_get: { args: Record<string, never>; result: Settings };
  settings_save: { args: { settings: Settings }; result: Settings };
  hardware_info: { args: Record<string, never>; result: Hardware };
  llm_probe: { args: { endpoint: Endpoint }; result: ProbeResult };
  project_import: { args: { path: string }; result: ProjectSummary };
  project_list: { args: Record<string, never>; result: ProjectSummary[] };
  project_get: { args: { id: string }; result: Project };
  project_set_options: { args: { id: string; options: ProjectOptions }; result: Project };
  project_delete: { args: { id: string }; result: void };
  project_units: { args: { id: string; chapter: number }; result: UnitView[] };
  unit_save: { args: { id: string; unitId: number; translation: string | null; locked: boolean }; result: UnitView };
  units_redo: { args: { id: string; unitIds: number[] }; result: void };
  bible_get: { args: { id: string }; result: Bible };
  bible_save: { args: { id: string; bible: Bible }; result: Bible };
  job_start: { args: { id: string }; result: void };
  job_pause: { args: { id: string }; result: void };
  project_log: { args: { id: string }; result: LogEntry[] };
  project_export: { args: { id: string; path: string }; result: ExportResult };
  reveal_path: { args: { path: string }; result: void };
}

export type CommandName = keyof CommandMap;
export type CommandHandlers = { [K in CommandName]: (args: CommandMap[K]['args']) => Promise<CommandMap[K]['result']> };

let mockModule: Promise<typeof import('./mock')> | null = null;
/** The in-memory fake used when the page runs in a plain browser (`npm run dev`). */
export function loadMock(): Promise<typeof import('./mock')> {
  mockModule ??= import('./mock');
  return mockModule;
}

async function call<K extends CommandName>(cmd: K, args: CommandMap[K]['args']): Promise<CommandMap[K]['result']> {
  try {
    if (inTauri) return await invoke<CommandMap[K]['result']>(cmd, args);
    const { handlers } = await loadMock();
    const handler = handlers[cmd] as (a: CommandMap[K]['args']) => Promise<CommandMap[K]['result']>;
    return await handler(args);
  } catch (e) {
    // The core rejects with a Russian message string; keep it as the error's message.
    if (e instanceof Error) throw e;
    throw new Error(typeof e === 'string' ? e : `Ошибка команды ${cmd}: ${String(e)}`);
  }
}

const none: Record<string, never> = {};

export const api = {
  settingsGet: () => call('settings_get', none),
  settingsSave: (settings: Settings) => call('settings_save', { settings }),
  hardwareInfo: () => call('hardware_info', none),
  llmProbe: (endpoint: Endpoint) => call('llm_probe', { endpoint }),
  projectImport: (path: string) => call('project_import', { path }),
  projectList: () => call('project_list', none),
  projectGet: (id: string) => call('project_get', { id }),
  projectSetOptions: (id: string, options: ProjectOptions) => call('project_set_options', { id, options }),
  projectDelete: (id: string) => call('project_delete', { id }),
  projectUnits: (id: string, chapter: number) => call('project_units', { id, chapter }),
  unitSave: (id: string, unitId: number, translation: string | null, locked: boolean) =>
    call('unit_save', { id, unitId, translation, locked }),
  unitsRedo: (id: string, unitIds: number[]) => call('units_redo', { id, unitIds }),
  bibleGet: (id: string) => call('bible_get', { id }),
  bibleSave: (id: string, bible: Bible) => call('bible_save', { id, bible }),
  jobStart: (id: string) => call('job_start', { id }),
  jobPause: (id: string) => call('job_pause', { id }),
  projectLog: (id: string) => call('project_log', { id }),
  projectExport: (id: string, path: string) => call('project_export', { id, path }),
  revealPath: (path: string) => call('reveal_path', { path }),
};
