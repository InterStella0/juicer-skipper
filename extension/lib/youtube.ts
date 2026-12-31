/** Every assumption about YouTube's page is in this file. */

export const videoIdFromUrl = (url = location.href): string | null => {
  const { pathname, searchParams } = new URL(url);
  return pathname === '/watch' ? searchParams.get('v') : null;
};

export const player = () => document.querySelector<HTMLElement>('#movie_player');
export const videoElement = () =>
  document.querySelector<HTMLVideoElement>('#movie_player video.html5-main-video');
/** The whole bar. `.ytp-progress-list` is only one chapter of it. */
export const progressBar = () => document.querySelector<HTMLElement>('.ytp-progress-bar');
/** The row under the video with Like and Share. */
export const actions = () => document.querySelector<HTMLElement>('ytd-watch-metadata #actions');
export const actionButtons = () => actions()?.querySelector<HTMLElement>('ytd-menu-renderer') ?? null;
export const adShowing = () => player()?.classList.contains('ad-showing') ?? false;

/**
 * The channel of the video on the page: "@handle" in lowercase, or an ID.
 * Null while the page still shows the previous video's details.
 */
export function channelOf(videoId: string): string | null {
  const page = document.querySelector('ytd-watch-flexy');
  if (page?.getAttribute('video-id') !== videoId) return null;
  const details = document.querySelector('ytd-watch-metadata');
  if (details?.hasAttribute('video-id') && details.getAttribute('video-id') !== videoId) return null;
  const href = details?.querySelector<HTMLAnchorElement>('#owner a[href]')?.getAttribute('href');
  const match = href && /^\/(?:channel\/(UC[\w-]{22})|(@[^/?]+))/.exec(href);
  return match ? (match[1] ?? decodeURIComponent(match[2]!).toLowerCase()) : null;
}

/** Whether the title on the page says this is a reaction, by the worker's rule. */
export function isReaction(): boolean {
  const title = document.querySelector('ytd-watch-metadata h1')?.textContent ?? '';
  return /(?<![\p{L}\p{N}])react(s|ing|ions?)?(?![\p{L}\p{N}])/iu.test(title);
}
