import type { InstalledLibrarySearchIndex } from './frozenLibrarySearchTypes';
import { readMathRuntimeResource } from './mathRuntimeResources';

let searchData: InstalledLibrarySearchIndex | undefined;

/** Search display metadata is generated from the frozen library catalog. */
export function readInstalledLibrarySearchData(): InstalledLibrarySearchIndex {
  return (searchData ??= readMathRuntimeResource('theorem-os-library/search-data.json') as InstalledLibrarySearchIndex);
}
