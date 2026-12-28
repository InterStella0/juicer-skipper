import { defineConfig } from '@playwright/test';

export default defineConfig({ testDir: 'e2e', workers: 3, fullyParallel: true, timeout: 30_000 });
