import moduleLabels from '../../resources/theorem-os-library/module-labels.json';

export type InstalledLibraryLabels = {
  zh: { title: string; description: string };
  en: { title: string; description: string };
};

// Display text for the installed modules; release names and identities remain unchanged.
const labels: Record<string, InstalledLibraryLabels> = moduleLabels;

export function installedLibraryLabels(name: string): InstalledLibraryLabels | undefined {
  return Object.hasOwn(labels, name) ? labels[name] : undefined;
}
