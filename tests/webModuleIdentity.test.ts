import { describe, expect, it } from 'vitest';
import { configurableSolverModules } from '../src/solver/modules/custom';
import { solverMethodDigest, solverModuleConfiguration } from '../src/solver/modules';
import { configuredResearchModuleIdentity, solverIdentityMethodDigest } from '../src/solver/modules/moduleIdentity';
import { freezeModuleConfiguration, registeredWebModules } from '../apps/web/moduleRegistry';
import { webSolverModules } from '../apps/web/worker';
import type { WorkerInput } from '../apps/web/shared';
import type { CustomResearchModule, ResearchModulePlan } from '../src/solver/modules/policy';

const custom: CustomResearchModule[] = [
  { id: 'probe', name: 'Probe', slot: 'M1', mode: 'replace', enabled: true, instructions: 'Search exact assumptions.' },
  {
    id: 'roles',
    name: 'Roles',
    slot: 'M5',
    mode: 'append',
    enabled: true,
    instructions: 'Assign explicit deliverables.',
  },
];

describe('one frozen identity for executable research modules and the optional web registry', () => {
  it('pins the method digests for both executable modules and shared identity functions', () => {
    // These digests include the module versions for final review and research handoffs.
    const original: [ResearchModulePlan['scheduler'], ResearchModulePlan['context'], string][] = [
      ['plan', 'full', '0bdde07fc4dd90b2f7458f2cc8c57c3d3551c44b95c2106fd297a29169242b2b'],
      ['plan', 'essential', '4fe61fa5157c3f224876f7ae8be37cdb7d94481bf78a7378d6553b446d86fa74'],
      ['critical-path', 'full', '773a24254088ac08e655d80888d9e9ba5a8f73520cd1b24ed42ad20630fdfcc1'],
      ['critical-path', 'essential', '142f708638367302fa1f2afe687e7ed36d458fcec5b87570d22cc9de4c95fda1'],
      ['continuation', 'full', 'f874054c0e17a07909a54c25753e07ccc2b0f10b86cc0f0270c73cf5841775df'],
      ['continuation', 'essential', 'c0333782b36f87770061420c7685a620eb8b3269d31e0dbdabe1024135440f09'],
    ];
    for (const [scheduler, context, digest] of original) {
      const plan = { scheduler, context, custom: [] };
      expect(solverMethodDigest(configurableSolverModules(plan), 'cooperative')).toBe(digest);
      expect(solverIdentityMethodDigest(configuredResearchModuleIdentity(plan).identity, 'cooperative')).toBe(digest);
    }
    const advised: ['cooperative' | 'independent', number, string][] = [
      ['cooperative', 1, '37886f8a3a14e944680a6ba4e02712ef55fdc39041f686132200169dd7dfd315'],
      ['cooperative', 4, 'e0a82486e24ca4fa7280cd93579974cf823579bbc83d33d5362ac2b473c8c413'],
      ['independent', 1, 'ca9a7f433e3e67bbd63c41297147e62d16de07cf3eaade0aa002d7d66364648e'],
      ['independent', 4, 'ca9a7f433e3e67bbd63c41297147e62d16de07cf3eaade0aa002d7d66364648e'],
    ];
    for (const [coordination, workers, digest] of advised) {
      const plan: ResearchModulePlan = { scheduler: 'continuation', context: 'essential', custom };
      expect(solverMethodDigest(configurableSolverModules(plan, coordination, workers), coordination)).toBe(digest);
      expect(
        solverIdentityMethodDigest(
          configuredResearchModuleIdentity(plan, coordination, workers).identity,
          coordination,
        ),
      ).toBe(digest);
    }
  });

  it('uses executable component versions for all registered choices, modes, worker counts and advice rules', () => {
    for (const scheduler of ['plan', 'critical-path', 'continuation'] as const)
      for (const context of ['full', 'essential'] as const)
        for (const coordination of ['cooperative', 'independent'] as const)
          for (const workers of [1, 4])
            for (const rules of [[], custom, custom.map(module => ({ ...module, enabled: false }))]) {
              const plan = { scheduler, context, custom: rules },
                runtime = configurableSolverModules(plan, coordination, workers);
              const { identity } = configuredResearchModuleIdentity(plan, coordination, workers);
              expect(identity).toEqual(solverModuleConfiguration(runtime));
              expect(solverIdentityMethodDigest(identity, coordination)).toBe(
                solverMethodDigest(runtime, coordination),
              );
            }
  });

  it('freezes the actual BYOK worker method for every preset, advice plan, coordination mode and supported worker count', () => {
    const request = (
      plan: ResearchModulePlan | undefined,
      coordination: 'cooperative' | 'independent',
      workers: number,
    ): WorkerInput => ({
      id: 'identity-fixture',
      provider: { id: 'fixture', name: 'Offline fixture', baseUrl: 'https://example.invalid/v1' },
      input: {
        providerId: 'fixture',
        apiKey: 'sk-never-used-identity-fixture',
        model: 'never-called',
        effort: 'high',
        source: 'theorem example : True := by sorry',
        task: 'Offline module identity',
        maxTurns: 1,
        maxRunSeconds: 30,
        coordination,
        workers,
        ...(plan ? { modulePlan: plan } : {}),
      },
    });
    const plans: (ResearchModulePlan | undefined)[] = [undefined];
    for (const scheduler of ['plan', 'critical-path', 'continuation'] as const)
      for (const context of ['full', 'essential'] as const)
        for (const rules of [[], custom, custom.map(module => ({ ...module, enabled: false }))])
          plans.push({ scheduler, context, custom: rules });
    for (const plan of plans)
      for (const coordination of ['cooperative', 'independent'] as const)
        for (const workers of [1, 2, 4, 8]) {
          const worker = webSolverModules(request(plan, coordination, workers));
          const frozen = freezeModuleConfiguration(plan, coordination, workers);
          expect({ id: frozen.id, versions: frozen.versions }).toEqual(solverModuleConfiguration(worker));
          expect(frozen.methodDigest).toBe(solverMethodDigest(worker, coordination));
        }
    const defaults = webSolverModules(request(undefined, 'cooperative', 2));
    expect(registeredWebModules().entries.find(entry => entry.slot === 'M1')?.version).toBe(defaults.M1.version);
  });
});
