FROM alpine:3.25.0 AS builder

WORKDIR /app

RUN apk add --no-cache build-base cargo rust openssl-dev pkgconf

COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY migrations ./migrations

RUN cargo build --release --bins

FROM alpine:3.25.0

RUN apk add --no-cache ca-certificates libssl3 libgcc ffmpeg

COPY --from=builder /app/target/release/voosu-server /usr/local/bin/voosu-server
COPY --from=builder /app/target/release/voosu-push /usr/local/bin/voosu-push
COPY configs/config.docker.toml /etc/voosu/config.toml

EXPOSE 8000

CMD ["/usr/local/bin/voosu-server", "/etc/voosu/config.toml"]
