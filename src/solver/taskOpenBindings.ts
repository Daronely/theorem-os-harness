import { mathConstructionImports } from '../math/mathConstructionSources';
import { nativeProcess } from '../math/nativeProcess';
import { isSimpleLeanName } from '../math/leanSyntax';

export type OpenBinding = { namespace: string; excluded?: string[]; aliases?: { from: string; to: string }[] };
export type RestrictedOpen = {
  startOffset: number;
  endOffset: number;
  local: boolean;
  name: string;
  mode: string;
  namespaces: string[];
  excluded?: string[];
  aliases?: { from: string; to: string }[];
};

export const openedNames = (open: OpenBinding, name: string): string[] =>
  open.aliases
    ? open.aliases
        .filter(alias => name === alias.to || name.startsWith(alias.to + '.'))
        .map(alias => `${open.namespace}.${alias.from}${name.slice(alias.to.length)}`)
    : open.excluded?.includes(name)
      ? []
      : [`${open.namespace}.${name}`];

type SourceEntry = {
  file: string;
  namespace: string;
  qualifiedName: string;
  opens: { namespace: string; command: string; startOffset: number; endOffset: number; local: boolean }[];
};
export function taskOpenBindings<T extends SourceEntry>(sourceSnapshot: Map<string, string>, declarations: T[]) {
  if (nativeProcess) {
    const index = nativeProcess.projectionOpens(
      Object.fromEntries(sourceSnapshot),
      declarations.map(({ file, namespace, qualifiedName, opens }) => ({ file, namespace, qualifiedName, opens })),
    );
    return {
      visible: new Map(Object.entries(index.visible).map(([file, files]) => [file, new Set(files)])),
      openedBindings: new Map(declarations.map((item, idx) => [item, index.opened[idx]!])),
      restrictedOpens: new Map(
        Object.entries(index.restricted).map(([file, items]) => [
          file,
          new Map(items.map(item => [item.startOffset, item])),
        ]),
      ),
    };
  }
  const visible = new Map(
    [...sourceSnapshot.keys()].map(file => {
      const files = new Set([file]);
      for (const current of files)
        for (const module of mathConstructionImports(sourceSnapshot.get(current)!)) {
          const imported = module.replaceAll('.', '/') + '.lean';
          if (sourceSnapshot.has(imported)) files.add(imported);
        }
      return [file, files] as const;
    }),
  );
  // Resolve an `open` where it occurs, rather than reinterpreting a parent's open in a child namespace.
  // This index concerns owned dependencies only; imported constants still undergo the normal Lean check.
  const namespaces = new Map(
    [...visible].map(([file, files]) => [
      file,
      new Set(
        declarations
          .filter(item => files.has(item.file))
          .flatMap(item => {
            const parts = (item.qualifiedName || item.namespace).split('.');
            return parts.slice(1).map((_, index) => parts.slice(0, index + 1).join('.'));
          }),
      ),
    ]),
  );
  const restrictedOpens = new Map<string, Map<number, RestrictedOpen>>();
  const openedBindings = new Map(
    declarations.map(declaration => {
      const resolved: OpenBinding[] = [],
        known = namespaces.get(declaration.file)!;
      for (const open of declaration.opens) {
        const selected = /^(\S+)\s*\(([^()]*)\)\s*$/u.exec(open.command);
        const restricted = /^(\S+)\s+(hiding|renaming)\s+(.+)$/u.exec(open.command);
        const names = selected || restricted ? [(selected ?? restricted)![1]!] : open.command.split(/\s+/u);
        if (!names.every(isSimpleLeanName)) continue;
        let excluded: string[] | undefined, aliases: OpenBinding['aliases'];
        if (selected) {
          const members = selected[2]!.trim().split(/\s+/u);
          if (!members.every(isSimpleLeanName)) continue;
          aliases = members.map(name => ({ from: name, to: name }));
        } else if (restricted?.[2] === 'hiding') {
          excluded = restricted[3]!.trim().split(/\s+/u);
          if (!excluded.every(isSimpleLeanName)) continue;
        } else if (restricted) {
          const renamed = restricted[3]!.split(',').map(pair => pair.trim().split(/\s*(?:→|->)\s*/u));
          if (!renamed.every(pair => pair.length === 2 && pair.every(isSimpleLeanName))) continue;
          aliases = renamed.map(([from, to]) => ({ from: from!, to: to! }));
        }
        const start = resolved.length;
        for (const name of names) {
          const parts = open.namespace.split('.').filter(Boolean);
          const scoped = name.startsWith('_root_.')
            ? [name.slice(7)]
            : Array.from({ length: parts.length + 1 }, (_, index) =>
                [...parts.slice(0, parts.length - index), name].join('.'),
              );
          const nearest = scoped.find(candidate => known.has(candidate));
          const opened = name.startsWith('_root_.')
            ? []
            : resolved
                .filter(item => !item.aliases)
                .flatMap(item => openedNames(item, name))
                .filter(candidate => known.has(candidate));
          for (const namespace of new Set([...(nearest ? [nearest] : []), ...opened]))
            resolved.push({ namespace, excluded, aliases });
        }
        if (selected || restricted) {
          if (!restrictedOpens.has(declaration.file)) restrictedOpens.set(declaration.file, new Map());
          restrictedOpens.get(declaration.file)!.set(open.startOffset, {
            ...open,
            name: names[0]!,
            mode: selected ? 'selected' : restricted![2]!,
            namespaces: resolved.slice(start).map(item => item.namespace),
            excluded,
            aliases,
          });
        }
      }
      return [declaration, resolved] as const;
    }),
  );
  return { visible, openedBindings, restrictedOpens };
}
