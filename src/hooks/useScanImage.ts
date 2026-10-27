import { useEffect, useState } from 'react';
import { api } from '../api/commands';
import { errorMessage } from '../lib/errors';

function mimeOf(bytes: Uint8Array): string {
  if (bytes[0] === 0xff && bytes[1] === 0xd8) return 'image/jpeg';
  if (bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4e && bytes[3] === 0x47) return 'image/png';
  if (bytes[8] === 0x57 && bytes[9] === 0x45 && bytes[10] === 0x42 && bytes[11] === 0x50) return 'image/webp';
  return 'application/octet-stream';
}

/** The picture of a scanned page as a Blob URL; revoked when the page changes or the view goes away. */
export function useScanImage(projectId: string, page: number, version = 0): { url: string | null; error: string | null } {
  const [state, setState] = useState<{ url: string | null; error: string | null }>({ url: null, error: null });

  useEffect(() => {
    let cancelled = false;
    let url: string | null = null;
    setState({ url: null, error: null });
    api
      .scanPageImage(projectId, page)
      .then((buffer) => {
        if (cancelled) return;
        url = URL.createObjectURL(new Blob([buffer], { type: mimeOf(new Uint8Array(buffer, 0, Math.min(12, buffer.byteLength))) }));
        setState({ url, error: null });
      })
      .catch((e: unknown) => {
        if (!cancelled) setState({ url: null, error: errorMessage(e) });
      });
    return () => {
      cancelled = true;
      if (url) URL.revokeObjectURL(url);
    };
  }, [projectId, page, version]);

  return state;
}
