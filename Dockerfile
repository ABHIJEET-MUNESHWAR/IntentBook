# ---- build stage ----
FROM rust:1-slim AS builder
WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*
COPY . .
RUN cargo build --release --bin intentbook-node

# ---- runtime stage ----
FROM debian:stable-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
RUN useradd -m -u 10001 app
USER app
WORKDIR /home/app
COPY --from=builder /app/target/release/intentbook-node /usr/local/bin/intentbook-node
EXPOSE 8080 9090
ENV INTENTBOOK_BIND=0.0.0.0:8080 INTENTBOOK_METRICS_BIND=0.0.0.0:9090
ENTRYPOINT ["intentbook-node"]
