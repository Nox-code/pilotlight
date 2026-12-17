import { describe, expect, it } from 'vitest';
import { splitSamples } from './monitorSplit';
import type { ServiceSample, ServiceState } from './types';

function sample(name: string, state: ServiceState): ServiceSample {
  return { name, state, pids: [], cpu: 0, memBytes: 0, uptimeSecs: null, ports: [] };
}

describe('splitSamples', () => {
  it('keeps everything but plain stopped in the main table, in order', () => {
    const { active, idle } = splitSamples([
      sample('apache', 'running'),
      sample('mailpit', 'stopped'),
      sample('mysql', 'crashed'),
      sample('redis', 'stopped'),
      sample('nginx', 'starting'),
      sample('php', 'external'),
      sample('pg', 'stopping'),
    ]);
    expect(active.map((s) => s.name)).toEqual(['apache', 'mysql', 'nginx', 'php', 'pg']);
    expect(idle.map((s) => s.name)).toEqual(['mailpit', 'redis']);
  });

  it('handles an empty tick', () => {
    expect(splitSamples([])).toEqual({ active: [], idle: [] });
  });
});
