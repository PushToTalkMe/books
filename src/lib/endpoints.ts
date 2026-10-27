import type { Endpoint } from '../api/types';

/** «ПК в комнате · gemma3:27b». */
export function endpointLabel(e: Endpoint): string {
  const name = e.name.trim() || e.url || 'без названия';
  return e.model ? `${name} · ${e.model}` : name;
}

export const endpointName = (e: Endpoint): string => e.name.trim() || e.url || 'без названия';
