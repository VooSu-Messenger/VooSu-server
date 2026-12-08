# VooSu server

```bash
docker compose up -d postgres redis nats

cargo run --bin voosu-server -- configs/config.toml
cargo run --bin voosu-push -- configs/config.toml

# или всё в docker
docker compose up -d
```
