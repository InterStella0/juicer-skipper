# Chromium with Playwright, for the extension's end-to-end tests.
FROM node:24-slim
RUN npx -y playwright@1.66.1 install --with-deps chromium && chmod -R a+rX /root && mv /root/.cache/ms-playwright /browsers
ENV PLAYWRIGHT_BROWSERS_PATH=/browsers
WORKDIR /app
