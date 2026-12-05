import type { InstalledLibraryDetail } from '../installedLibraryTypes';
import { t } from '../i18n';
import { researchNavigation } from '../shared';
import { loadLeanSource } from './sourceText';

/** Read the interface from the pinned module, never from URL-supplied code. */
export async function libraryReference(detail: InstalledLibraryDetail, declaration: string) {
  const runtime = await loadLeanSource();
  if (!runtime) throw new Error(t('暂时无法加入引用，原有输入已保留。请重新打开此接口。'));
  const source = new URL(researchNavigation(location.search, 'workbench').library, location.href);
  const reference = runtime.installed_library_reference(detail, declaration, source.href);
  if (!reference) throw new Error(t('该版本中没有此接口，请返回数学库重新选择。'));
  return reference;
}
