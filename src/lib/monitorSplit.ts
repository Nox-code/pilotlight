import type { ServiceSample } from './types';

/**
 * Splits the Monitor's samples: services that are doing something (running, starting, stopping,
 * crashed, external) get the full table; plain stopped ones go in the collapsed "Not running" list.
 */
export function splitSamples(samples: readonly ServiceSample[]): {
  active: ServiceSample[];
  idle: ServiceSample[];
} {
  const active: ServiceSample[] = [];
  const idle: ServiceSample[] = [];
  for (const s of samples) (s.state === 'stopped' ? idle : active).push(s);
  return { active, idle };
}
