import sitemap from '@astrojs/sitemap';
import { defineConfig } from 'astro/config';

export default defineConfig({
  site: process.env.SITE_URL ?? 'http://localhost:8090',
  integrations: [sitemap()],
  trailingSlash: 'always',
  // Separate script files, so the content security policy can forbid inline ones.
  vite: { build: { assetsInlineLimit: 0 } },
});
