SHELL := /bin/bash
.DEFAULT_GOAL := dev
TOOLS := bash scripts/toolchain.sh

.PHONY: dev dev-backend dev-frontend check-env setup doctor versions help

dev:
	@cleanup() { \
		if command -v docker >/dev/null 2>&1 && \
			docker info >/dev/null 2>&1; then \
			echo ""; \
			echo "[Code Quality] Cleaning up development containers..."; \
			if (cd packages/code-quality && docker compose down --timeout 15); then \
				echo "[Code Quality] Cleanup completed. Persistent data preserved."; \
			else \
				echo "[Code Quality] Container cleanup failed."; \
			fi; \
		fi; \
	}; \
	trap cleanup EXIT; \
	trap 'exit 130' INT; \
	trap 'exit 143' TERM; \
	$(TOOLS) exec node node_modules/.bin/turbo run dev --ui=tui

dev-backend:
	@$(TOOLS) exec node node_modules/.bin/turbo run dev --filter=@soundbot/server-rust --ui=tui

dev-frontend:
	@$(TOOLS) exec node node_modules/.bin/turbo run dev --filter=@soundbot/web --ui=tui

check-env:
	@$(TOOLS) check all

setup:
	@$(TOOLS) exec node npm ci
	@$(TOOLS) exec rust cargo fetch --locked --manifest-path apps/server-rust/Cargo.toml

doctor versions:
	@$(TOOLS) $@

help:
	@echo "make / make dev    Start frontend and backend (Turbo TUI)"
	@echo "make dev-backend   Start Rust backend with hot reload"
	@echo "make dev-frontend  Start React frontend with hot reload"
	@echo "make setup         Install project dependencies (tools must be installed)"
	@echo "make check-env     Validate required development tools"
	@echo "make doctor        Diagnose tools and executable paths"
	@echo "make versions      Compare required and available versions"
	@echo "make help          Show available commands"
