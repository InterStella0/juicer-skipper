import process from 'node:process';
import { defineConfig } from 'wxt';

/** Where the API lives. Set API_URL when building for release. */
const api = process.env.API_URL ?? 'http://localhost:8090';
const { protocol, hostname } = new URL(api);

export default defineConfig({
  vite: () => ({ define: { __API_URL__: JSON.stringify(api) } }),
  manifest: {
    name: 'Juicer Skipper',
    description: 'Skips the parts of xQc reaction videos where the video is paused and he talks.',
    permissions: ['storage'],
    // No port: Firefox ignores permissions that have one.
    host_permissions: ['https://www.youtube.com/*', `${protocol}//${hostname}/*`],
    browser_specific_settings: {
      gecko: {
        id: 'juicer-skipper@interstella0.github.io',
        strict_min_version: '142.0',
        // The video ID is always sent, for videos on supported channels only.
        // Reporting a problem sends that and the time, only when the viewer picks a problem.
        // Optional: sharing skips, and sharing when the picture was frozen.
        // @ts-ignore: newer than the bundled manifest types
        data_collection_permissions: {
          required: ['browsingActivity'],
          optional: ['websiteActivity', 'websiteContent'],
        },
      },
    },
  },
});
