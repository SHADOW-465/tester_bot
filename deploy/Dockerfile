# qa-server: `qa serve` with Node, the browser sidecar and Chromium. One service (docs/specs/release-pipeline.md 2.1).
FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p qa-server

FROM node:24-bookworm-slim
ENV PLAYWRIGHT_BROWSERS_PATH=/opt/ms-playwright
# qa finds the sidecar in app/ beside its own executable
WORKDIR /opt/qa
COPY --from=build /src/target/release/qa /opt/qa/qa
COPY package.json package-lock.json ./app/
COPY services/playwright-runner/main.ts ./app/services/playwright-runner/main.ts
RUN cd app && npm ci --omit=dev \
 && npx playwright-core install --with-deps chromium-headless-shell \
 && rm -rf /var/lib/apt/lists/* \
 && ln -s /opt/qa/qa /usr/local/bin/qa
RUN useradd --system --create-home --home-dir /var/lib/qa qa && mkdir -p /var/lib/qa/runs && chown -R qa /var/lib/qa
USER qa
EXPOSE 8080
# QA_API_TOKEN comes from the environment; it is never baked into the image.
CMD ["qa", "serve", "--addr", "0.0.0.0:8080", "--out", "/var/lib/qa/runs", "--config", "/etc/qa/qa.toml"]
