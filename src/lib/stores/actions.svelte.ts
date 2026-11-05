import { api, errorMessage, isCmdError, on } from '../api';
import type { ActionOffer, ActionProgress, ActionRunReport, ActionTarget, StepStatus } from '../types';
import { toasts } from './toasts.svelte';

export interface RunStep {
  title: string;
  status: StepStatus;
  reason: string | null;
  lines: string[];
}

export interface Run {
  runId: string;
  offer: ActionOffer;
  target: ActionTarget;
  /** "ally.test", "MySQL" or "" for global actions. */
  where: string;
  phase: 'prepare' | 'running' | 'done';
  inputs: Record<string, string>;
  steps: RunStep[];
  report: ActionRunReport | null;
  error: string | null;
}

const MAX_LINES = 3000;

/** The action run dialog: one run at a time; closing it while running keeps it going. */
class ActionsStore {
  current = $state<Run | null>(null);
  open = $state(false);
  /** Bumped after every run and every edit, so panels can reload their offers. */
  version = $state(0);
  private listening: Promise<unknown> | null = null;

  get running(): boolean {
    return this.current?.phase === 'running';
  }

  private listen() {
    this.listening ??= on.actionProgress((p: ActionProgress) => {
      const run = this.current;
      if (!run || p.runId !== run.runId || p.step === null) return;
      const step = run.steps[p.step];
      if (!step) return;
      if (p.status) {
        step.status = p.status;
        step.reason = p.reason;
      }
      if (p.line !== null) {
        step.lines.push(p.line);
        if (step.lines.length > MAX_LINES) step.lines.splice(0, step.lines.length - MAX_LINES);
      }
    });
    return this.listening;
  }

  /** Opens an action: asks for inputs / confirmation first when it has any, else runs it. */
  request(offer: ActionOffer, target: ActionTarget = {}, where = ''): void {
    if (!offer.available) {
      toasts.push('info', `${offer.label}: ${offer.reason ?? 'not available here'}`);
      return;
    }
    if (this.running) {
      this.open = true;
      toasts.push('info', `${this.current?.offer.label} is still running`);
      return;
    }
    const inputs: Record<string, string> = {};
    for (const i of offer.inputs) inputs[i.id] = i.default ?? '';
    this.current = {
      runId: `${offer.id}-${Date.now().toString(36)}`,
      offer,
      target,
      where,
      phase: 'prepare',
      inputs,
      steps: offer.steps.map((title) => ({ title, status: 'pending', reason: null, lines: [] })),
      report: null,
      error: null,
    };
    this.open = true;
    if (!offer.inputs.length && !offer.confirm) void this.start();
  }

  async start(): Promise<void> {
    const run = this.current;
    if (!run || run.phase === 'running') return;
    run.phase = 'running';
    run.error = null;
    run.report = null;
    run.runId = `${run.offer.id}-${Date.now().toString(36)}`;
    for (const s of run.steps) Object.assign(s, { status: 'pending', reason: null, lines: [] });
    await this.listen();
    try {
      const report = await api.runAction(run.offer.id, run.target, run.inputs, run.runId);
      run.report = report;
      report.steps.forEach((s, i) => {
        const step = run.steps[i];
        if (step) Object.assign(step, { title: s.title, status: s.status, reason: s.reason });
      });
      if (!this.open) {
        const failed = report.steps.find((s) => s.status === 'failed');
        if (report.ok) toasts.push('success', `${report.label} finished`);
        else toasts.push('error', `${report.label}: ${failed ? `${failed.title}: ${failed.reason}` : 'cancelled'}`);
      }
    } catch (e) {
      run.error = errorMessage(e);
      if (!this.open || !(isCmdError(e) && e.kind === 'invalid')) toasts.push('error', `${run.offer.label}: ${run.error}`);
    } finally {
      run.phase = 'done';
      this.version++;
    }
  }

  cancel(): void {
    if (this.current && this.running) void api.cancelAction(this.current.runId);
  }

  close(): void {
    this.open = false;
    if (!this.running) this.current = null;
  }
}

export const actions = new ActionsStore();
