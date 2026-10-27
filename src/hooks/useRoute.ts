import { useSyncExternalStore } from 'react';

export type BookTab = 'progress' | 'pages' | 'glossary' | 'text';
export type Route = { page: 'library' } | { page: 'settings' } | { page: 'book'; id: string; tab: BookTab };

const TABS: readonly BookTab[] = ['progress', 'pages', 'glossary', 'text'];

export function parseHash(hash: string): Route {
  const parts = hash.replace(/^#\/?/, '').split('/').filter(Boolean).map(decodeSafe);
  if (parts[0] === 'settings') return { page: 'settings' };
  if (parts[0] === 'book' && parts[1]) {
    const tab = TABS.find((t) => t === parts[2]) ?? 'progress';
    return { page: 'book', id: parts[1], tab };
  }
  return { page: 'library' };
}

function decodeSafe(s: string): string {
  try {
    return decodeURIComponent(s);
  } catch {
    return s;
  }
}

export function href(route: Route): string {
  switch (route.page) {
    case 'library':
      return '#/';
    case 'settings':
      return '#/settings';
    case 'book':
      return `#/book/${encodeURIComponent(route.id)}${route.tab === 'progress' ? '' : `/${route.tab}`}`;
  }
}

export function navigate(route: Route, replace = false): void {
  const target = href(route);
  if (replace) {
    history.replaceState(null, '', target);
    window.dispatchEvent(new HashChangeEvent('hashchange'));
  } else {
    location.hash = target;
  }
}

function subscribe(cb: () => void): () => void {
  window.addEventListener('hashchange', cb);
  return () => window.removeEventListener('hashchange', cb);
}

const getHash = () => location.hash;

export function useRoute(): Route {
  const hash = useSyncExternalStore(subscribe, getHash, () => '');
  return parseHash(hash);
}
