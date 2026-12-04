plugin-output := "target/zi-plugins"
grammar-output := "target/zi-grammars"

build-plugins:
    mkdir -p target
    nix build --out-link {{plugin-output}} .#plugins

install-plugins: build-plugins
    @set -eu; \
    plugin_dir="${ZI_PLUGIN_DIR:-}"; \
    if [ -z "$plugin_dir" ]; then \
        case "${XDG_DATA_HOME:-}" in \
            /*) plugin_dir="$XDG_DATA_HOME/zi/plugins" ;; \
            *) plugin_dir="$HOME/.local/share/zi/plugins" ;; \
        esac; \
    fi; \
    mkdir -p "$plugin_dir"; \
    install -m 0644 "{{plugin-output}}/plugin_lspinfo.wasm" "$plugin_dir/plugin_lspinfo.wasm"

build-grammars:
    mkdir -p target
    nix build --out-link {{grammar-output}} .#grammars

install-grammars: build-grammars
    @set -eu; \
    grammar_dir="${ZI_GRAMMAR_DIR:-}"; \
    if [ -z "$grammar_dir" ] || [ "$grammar_dir" = "${ZI_NIX_GRAMMAR_DIR:-}" ]; then \
        case "${XDG_DATA_HOME:-}" in \
            /*) grammar_dir="$XDG_DATA_HOME/zi/grammars" ;; \
            *) grammar_dir="$HOME/.local/share/zi/grammars" ;; \
        esac; \
    fi; \
    for source_dir in "{{grammar-output}}"/*/; do \
        language_dir="$grammar_dir/$(basename "$source_dir")"; \
        mkdir -p "$language_dir"; \
        install -m 0644 "$source_dir/language.wasm" "$language_dir/language.wasm"; \
        install -m 0644 "$source_dir/highlights.scm" "$language_dir/highlights.scm"; \
        if [ -f "$source_dir/indents.scm" ]; then \
            install -m 0644 "$source_dir/indents.scm" "$language_dir/indents.scm"; \
        else \
            rm -f "$language_dir/indents.scm"; \
        fi; \
    done; \
    install -m 0644 "{{grammar-output}}/NOTICE" "{{grammar-output}}/nvim-treesitter-LICENSE" "$grammar_dir/"

test *FLAGS:
    cargo nextest run --workspace --exclude 'plugin-*' {{FLAGS}}
    cargo test --workspace --exclude 'plugin-*' --doc

# Release-build `zi` and `zi-plugin` and install them into cargo's bin dir, e.g. `just install --root ~/.local`.
install *FLAGS:
    cargo install --locked --path zi-term {{FLAGS}}
    cargo install --locked --path zi-plugin {{FLAGS}}

install-all: install-plugins install-grammars install

# Test coverage, e.g. `just coverage -p zi-text --html --open`. Needs the dev shell.
coverage +FLAGS="--workspace --exclude plugin-*":
    cargo llvm-cov nextest {{FLAGS}}

run *FLAGS:
    @RUST_BACKTRACE=1 cargo run -p zi-term -- {{FLAGS}}

# Trying to build plugins with a standard cargo build results in linker issues hence the exclude
build *FLAGS: build-plugins
    @echo "building zi"
    @cargo build --workspace --exclude 'plugin-*' {{FLAGS}}

