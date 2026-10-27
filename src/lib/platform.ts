/** Running inside the Tauri app (desktop or Android), not a plain browser. */
export const inTauri: boolean = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

export const isAndroid: boolean = typeof navigator !== 'undefined' && /Android/i.test(navigator.userAgent);

/** Folders, «Показать в папке», font folders: things only a desktop has. */
export const isDesktop: boolean = !isAndroid;
