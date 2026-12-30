FROM docker.io/library/rust:1-trixie AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
# Builds the dependencies first to make use of the cache.
RUN mkdir src && echo 'fn main() {}' > src/main.rs && touch src/lib.rs && cargo build --release --locked && rm -r src
COPY src ./src
RUN touch src/main.rs src/lib.rs && cargo build --release --locked

FROM docker.io/library/debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/wattmarea-gateway /usr/local/bin/wattmarea-gateway
USER 65534:65534
ENV CONFIG=/gateway.toml
ENTRYPOINT ["wattmarea-gateway"]
