.PHONY: run build check up down rebuild logs ps

run:
	cargo run -- configs/config.toml

build:
	cargo build --release

check:
	cargo check

up:
	docker compose up -d --build

rebuild:
	docker compose up -d --build --force-recreate voosu

down:
	docker compose down

logs:
	docker compose logs -f voosu

ps:
	docker compose ps
