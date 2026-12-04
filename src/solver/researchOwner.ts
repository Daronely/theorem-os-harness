// Private channel between the Rust CLI and its verified solver bundle.
import fs from 'node:fs';
import type { ResearchDriver, ResearchStep, RunConclusion, SettlementReport } from './researchLoop';

export function openResearchOwner(argument?: string) {
  const match = /^--theoremos-research-owner=(\d+),(\d+)$/u.exec(argument ?? '');
  if (!match) return;
  const descriptor = Number(match[1]);
  const lockDescriptor = Number(match[2]);
  if (descriptor < 3 || lockDescriptor < 3 || descriptor === lockDescriptor)
    throw new Error('math_native_owner_descriptors');
  const send = (value: unknown) => fs.writeSync(descriptor, JSON.stringify(value) + '\n');
  // Each completed effect elicits exactly one short step name. No writer or
  // verifier is running while the effect host awaits the next instruction.
  const receive = <T>(): T => {
    const buffer = Buffer.alloc(64);
    for (let offset = 0; offset < buffer.length;) {
      const count = fs.readSync(descriptor, buffer, offset, buffer.length - offset, null);
      if (!count) throw new Error('math_native_owner_lost');
      offset += count;
      if (buffer[offset - 1] === 10) return JSON.parse(buffer.toString('utf8', 0, offset));
    }
    throw new Error('math_native_owner_protocol');
  };
  send({ event: 'connected', version: 1 });
  const drive: ResearchDriver = async execute => {
    send({ event: 'ready' });
    for (;;) {
      const step = receive<ResearchStep>();
      if (step === 'done') return;
      const observation = await execute(step);
      if (!observation || observation.after !== step) throw new Error('math_native_owner_protocol');
      send(observation);
    }
  };
  const conclude = (report: SettlementReport): RunConclusion => {
    send({ event: 'settled', report });
    return receive<RunConclusion>();
  };
  return { drive, conclude, lockDescriptor, close: () => fs.closeSync(descriptor) };
}
