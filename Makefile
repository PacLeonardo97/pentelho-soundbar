SHELL := /bin/bash
.DEFAULT_GOAL := dev
TOOLS := bash scripts/toolchain.sh

.PHONY: dev dev-backend dev-frontend test test-rust test-frontend test-e2e test-python test-containers check-env setup doctor versions help

dev:
	@set -e; \
	python="$$(bash scripts/toolchain.sh exec python python3 -B -c 'import sys; print(sys.executable)')"; \
	test -n "$$python"; \
	test -x "$$python"; \
	exec "$$python" -B packages/code-quality/scripts/shared/dev-supervisor.py

dev-backend:
	@$(TOOLS) exec node node_modules/.bin/turbo run dev --filter=@soundbot/server-rust --ui=tui

dev-frontend:
	@$(TOOLS) exec node node_modules/.bin/turbo run dev --filter=@soundbot/web --ui=tui

test:
	@bash scripts/run-tests.sh all

test-rust:
	@bash scripts/run-tests.sh rust

test-frontend:
	@bash scripts/run-tests.sh frontend

test-e2e:
	@bash scripts/run-tests.sh frontend-e2e

test-python:
	@bash scripts/run-tests.sh python

test-containers:
	@bash scripts/run-tests.sh containers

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

.PHONY: preview\:test preview\:report

preview\:test:
	@$(TOOLS) exec python python3 -B packages/code-quality/dashboard/preview.py

preview\:report:
	@$(TOOLS) exec python python3 -B packages/code-quality/dashboard/preview.py --serve-only
