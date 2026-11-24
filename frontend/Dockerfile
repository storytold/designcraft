# syntax=docker/dockerfile:1
FROM node:24-bookworm-slim AS build
WORKDIR /app/frontend
COPY frontend/package.json frontend/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci
COPY frontend/ ./
RUN npm test && npm run build

FROM caddy:2.11.9-alpine
COPY deploy/Caddyfile /etc/caddy/Caddyfile
COPY --from=build /app/tmp/web-dist /srv
COPY LICENSE-APACHE LICENSE-MIT NOTICE /usr/share/licenses/designcraft/
