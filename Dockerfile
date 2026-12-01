FROM node:24.14.0-bookworm-slim AS frontend
RUN --mount=type=bind,source=client,target=/src \
    --mount=type=tmpfs,target=/build \
    cp -r /src/. /build/ && cd /build && npm ci && npm run build && mv dist /dist

FROM rust:1.93.0-slim-bookworm AS backend
RUN --mount=type=bind,source=server,target=/src \
    --mount=type=tmpfs,target=/target \
    cargo build --manifest-path /src/Cargo.toml --target-dir /target --locked --release \
    && install -Dm755 /target/release/randomness-world-server /out/randomness-world-server

FROM debian:bookworm-slim
COPY --from=backend /out/randomness-world-server /usr/local/bin/
COPY --from=frontend /dist /app/client/dist
COPY content /app/content
WORKDIR /app
USER 10001:10001
ENV PORT=10000
EXPOSE 10000
CMD ["randomness-world-server"]
