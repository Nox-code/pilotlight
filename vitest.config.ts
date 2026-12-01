import { defineConfig } from 'vitest/config';

// Unit tests for the frontend's pure logic (formatting, log parsing, the schedule form). They run in
// Node without Svelte or Tailwind; UI flows are covered by the e2e harness (`pnpm e2e`).
export default defineConfig({
  test: {
    include: ['src/**/*.test.ts'],
    environment: 'node',
  },
});
