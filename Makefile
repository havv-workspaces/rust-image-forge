# Housekeeping for build output. Only plain cargo and POSIX shell (Git Bash works on Windows).
# The build directory is $CARGO_TARGET_DIR when set, otherwise ./target.
TARGET_DIR := $(if $(CARGO_TARGET_DIR),$(CARGO_TARGET_DIR),target)

.PHONY: size clean clean-old

size: ## show how big the build directory is, per profile
	@if [ -d "$(TARGET_DIR)" ]; then du -sh "$(TARGET_DIR)"/* 2>/dev/null | sort -h; du -sh "$(TARGET_DIR)"; else echo "no build directory at $(TARGET_DIR)"; fi

clean-old: ## remove the cheap-to-rebuild parts: incremental caches and the wasm32 debug profile
	@$(MAKE) --no-print-directory _idle
	rm -rf "$(TARGET_DIR)/debug/incremental" "$(TARGET_DIR)/release/incremental" \
	       "$(TARGET_DIR)/wasm32-unknown-unknown/debug" "$(TARGET_DIR)/wasm32-unknown-unknown/release/incremental"

clean: ## remove the whole build directory (the next build compiles everything again)
	@$(MAKE) --no-print-directory _idle
	rm -rf "$(TARGET_DIR)"

# Refuse to delete while a build is running (best effort: needs pgrep or tasklist).
.PHONY: _idle
_idle:
	@if command -v pgrep >/dev/null 2>&1 && pgrep -x 'cargo|rustc|wasm-pack|worker-build' >/dev/null 2>&1; then echo "a cargo build is running; stop it first"; exit 1; fi
	@if command -v tasklist >/dev/null 2>&1 && tasklist 2>/dev/null | grep -i -E '^(cargo|rustc|wasm-pack|worker-build)\.exe' >/dev/null; then echo "a cargo build is running; stop it first"; exit 1; fi
