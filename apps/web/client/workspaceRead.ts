import { api, errorText } from './researchShared';
import { hasResearchSession, ResearchHttpError, ResearchSessionChangedError } from './researchTransport';

export async function requestWorkspaceRead(url: string, signal: AbortSignal) {
  while (true) {
    try {
      return await api(url, { signal });
    } catch (error) {
      const renewed =
        error instanceof ResearchSessionChangedError || (error instanceof DOMException && error.name === 'AbortError');
      const backoff = error instanceof ResearchHttpError && error.retryAt > Date.now();
      if (renewed && !signal.aborted && !backoff && hasResearchSession()) continue;
      throw { message: errorText(error), status: error instanceof ResearchHttpError ? error.status : undefined };
    }
  }
}
