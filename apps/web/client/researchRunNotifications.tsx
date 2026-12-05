import { useEffect } from 'preact/hooks';
import { locale } from '../i18n';
import { webDraftOwner } from './ownedDrafts';
import type { ResearchContext } from './researchShared';
import { researchTransport, type NativeTransport } from './researchTransport';
import { loadLeanSource } from './sourceText';

type Handle = { free(): void };
type Runtime = {
  ResearchRunNotifications: new (transport: NativeTransport, owner: string, title: string, english: boolean) => Handle;
};

/** The remaining research views bind their component lifetime to the Rust reminder reader. */
export function ResearchRunNotifications({ context, title }: { context: ResearchContext; title: string }) {
  const owner = webDraftOwner(context.web);
  const { authenticated } = context.session;
  useEffect(() => {
    if (!authenticated) return;
    let closing = false;
    let handle: Handle | undefined;
    void loadLeanSource().then(runtime => {
      if (!runtime || closing) return;
      const { ResearchRunNotifications } = runtime as typeof runtime & Runtime;
      handle = new ResearchRunNotifications(researchTransport(), owner, title, locale === 'en');
    });
    return () => {
      closing = true;
      handle?.free();
    };
  }, [authenticated, owner, title]);
  return null;
}
