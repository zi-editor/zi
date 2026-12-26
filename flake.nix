{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    nvim-treesitter = {
      url = "github:nvim-treesitter/nvim-treesitter/main";
      flake = false;
    };
    moonbit-overlay = {
      url = "github:moonbit-community/moonbit-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      nixpkgs,
      flake-utils,
      rust-overlay,
      nvim-treesitter,
      moonbit-overlay,
      ...
    }:
    flake-utils.lib.eachDefaultSystem (
      system:
      let
        pkgs = import nixpkgs {
          inherit system;
          overlays = [
            (import rust-overlay)
            moonbit-overlay.overlays.default
          ];
        };

        rust = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;

        grammar =
          {
            name,
            owner ? "tree-sitter",
            version,
            wasmHash,
            highlightsHash,
            highlightsPath ? "queries/highlights.scm",
            # The source of the release, for the native parser the nvim tests load.
            srcHash,
            location ? null,
          }:
          {
            inherit name;
            native = pkgs.tree-sitter.buildGrammar {
              language = name;
              inherit version location;
              src = pkgs.fetchFromGitHub {
                inherit owner;
                repo = "tree-sitter-${name}";
                rev = version;
                hash = srcHash;
              };
            };
            wasm = pkgs.fetchurl {
              url = "https://github.com/${owner}/tree-sitter-${name}/releases/download/${version}/tree-sitter-${name}.wasm";
              hash = wasmHash;
            };
            highlights = [
              (pkgs.fetchurl {
                url = "https://raw.githubusercontent.com/${owner}/tree-sitter-${name}/${version}/${highlightsPath}";
                hash = highlightsHash;
              })
            ];
          };

        wasmTreeSitter = pkgs.pkgsCross.wasm32-wasip1.tree-sitter;
        # The cross package set's build tools come from a separate bootstrap that the binary
        # cache doesn't have, so grammars that run `tree-sitter generate` would build nodejs
        # from source. They only run at build time: use the host's.
        wasmBuildGrammar = wasmTreeSitter.buildGrammar.override {
          inherit (pkgs) nodejs tree-sitter jq;
        };

        nixGrammarArgs = {
          language = "nix";
          version = "0.3.0";
          src = pkgs.fetchFromGitHub {
            owner = "nix-community";
            repo = "tree-sitter-nix";
            rev = "v0.3.0";
            hash = "sha256:1aaq5yv1s8qq3abm0jm884hi4k6n2w0nzd1j3wizv1x1xk6qzlsl";
          };
        };
        nixGrammar = wasmBuildGrammar nixGrammarArgs;

        parserFor =
          name: pkgs.lib.makeOverridable wasmBuildGrammar wasmTreeSitter.grammars."tree-sitter-${name}";

        compiledGrammar =
          {
            name,
            parserName ? name,
            parser ? parserFor parserName,
            # The same grammar built for the host, for the nvim tests.
            native ? pkgs.tree-sitter.builtGrammars."tree-sitter-${parserName}",
            highlights ? [ "${parser.src}/queries/highlights.scm" ],
          }:
          {
            inherit name highlights native;
            wasm = "${parser}/parser.wasm";
          };

        javascript = parserFor "javascript";
        javascriptHighlights = [
          "${javascript.src}/queries/highlights.scm"
          "${javascript.src}/queries/highlights-jsx.scm"
        ];

        perlArgs = {
          language = "perl";
          version = "2.1.2";
          generate = true;
          src = pkgs.fetchFromGitHub {
            owner = "tree-sitter-perl";
            repo = "tree-sitter-perl";
            rev = "v2.1.2";
            hash = "sha256-Ll923NtSul0fG0z80RmceL52fHVI9fG3YeOp9BPw9XI=";
          };
        };
        perl = wasmBuildGrammar perlArgs;

        perlHighlights = pkgs.runCommand "zi-perl-highlights.scm" { } ''
          substitute ${perl.src}/queries/highlights.scm "$out" --replace-fail '#lua-match?' '#match?'
        '';

        nvimQueries = "${nvim-treesitter}/runtime/queries";

        # tree-sitter has no #lua-match?. These Lua patterns mean the same as regexes.
        luaMatchAsRegex =
          name: query:
          pkgs.runCommand "zi-${name}-highlights.scm" { } ''
            if grep 'lua-match?' ${query} | grep '%'; then
              echo "Lua pattern in ${name}/highlights.scm is not a regex" >&2
              exit 1
            fi
            sed -e 's/#lua-match?/#match?/' -e 's/#not-lua-match?/#not-match?/' ${query} > "$out"
          '';

        # zi and nvim let the last matching pattern win. The queries that these grammars come
        # with have general patterns after specific ones, so use nvim-treesitter's.
        nvimHighlights = pkgs.lib.genAttrs [ "css" "go" "haskell" "nix" "ruby" ] (
          name: [ (luaMatchAsRegex name "${nvimQueries}/${name}/highlights.scm") ]
        );

        # nvim-treesitter's indent query for `lang`: the files of the languages its
        # `; inherits:` line names, then its own, as nvim concatenates them.
        nvimIndents =
          lang:
          let
            path = "${nvimQueries}/${lang}/indents.scm";
            firstLine = builtins.head (pkgs.lib.splitString "\n" (builtins.readFile path));
            inherits = builtins.match "; inherits: ([a-z_,]+)" firstLine;
          in
          pkgs.lib.optionals (inherits != null) (
            pkgs.lib.concatMap nvimIndents (pkgs.lib.splitString "," (builtins.head inherits))
          )
          ++ [ path ];

        # tree-sitter has no #lua-match?, so rewrite python's Lua patterns as regexes.
        pythonIndents = pkgs.runCommand "zi-python-indents.scm" { } ''
          substitute ${nvimQueries}/python/indents.scm "$out" \
            --replace-fail '"^%([^\n]"' '"^\\([^\n]"' \
            --replace-fail '"[^\n ]%)$"' '"[^\n ]\\)$"' \
            --replace-fail '#lua-match?' '#match?'
          if grep -n '%' "$out"; then
            echo "unrewritten Lua pattern in python/indents.scm" >&2
            exit 1
          fi
        '';

        indentsFor =
          name:
          if name == "python" then
            [ pythonIndents ]
          # nixpkgs' svelte grammar (v0.11.0, from Himujjal/tree-sitter-svelte) is not the
          # tree-sitter-grammars one nvim-treesitter's query is for: it has none of its
          # `if_end`, `else_block`, `snippet_statement`, ... nodes.
          else if name == "svelte" then
            [ ]
          else if builtins.pathExists "${nvimQueries}/${name}/indents.scm" then
            nvimIndents name
          else
            [ ];

        swift = (parserFor "swift").override {
          # Use the Wasm host's abort on allocation failure.
          postPatch = ''
            substituteInPlace src/scanner.c \
              --replace-fail 'fprintf(stderr, "tree-sitter-swift: out of memory allocating scanner state\n");' "" \
              --replace-fail 'exit(1);' 'abort();'
          '';
        };

        cGrammar = grammar {
          name = "c";
          version = "v0.24.2";
          wasmHash = "sha256-g+jXkCudf4x8XNS9mstcfrX69CwJ+FVGsYOWTTtfSPk=";
          highlightsHash = "sha256-M3jYVN2mlbKygrlGgkdSTtQnHvdK9pEDPS42iDN5QJw=";
          srcHash = "sha256-Juuf57GQI7OAP6O03KtSzyKJAoXtGKjyYJ+sTM1A4mU=";
        };

        commonGrammars = [
          (compiledGrammar {
            name = "c_sharp";
            parserName = "c-sharp";
          })
          (compiledGrammar {
            name = "cpp";
            highlights = cGrammar.highlights ++ [ "${(parserFor "cpp").src}/queries/highlights.scm" ];
          })
          (compiledGrammar {
            name = "objc";
            highlights = cGrammar.highlights ++ [ "${(parserFor "objc").src}/queries/highlights.scm" ];
          })
          (compiledGrammar {
            name = "graphql";
            highlights = [ "${(parserFor "graphql").src}/queries/graphql/highlights.scm" ];
          })
          (compiledGrammar {
            name = "javascript";
            highlights = javascriptHighlights;
          })
          (compiledGrammar {
            name = "perl";
            parser = perl;
            native = pkgs.tree-sitter.buildGrammar perlArgs;
            highlights = [ perlHighlights ];
          })
          (compiledGrammar {
            name = "swift";
            parser = swift;
          })
          (compiledGrammar {
            name = "tsx";
            highlights = javascriptHighlights ++ [ "${(parserFor "tsx").src}/queries/highlights.scm" ];
          })
          (compiledGrammar {
            name = "vue";
            highlights = [
              "${(parserFor "vue").src}/queries/html_tags/highlights.scm"
              "${(parserFor "vue").src}/queries/vue/highlights.scm"
            ];
          })
          (compiledGrammar {
            name = "zig";
            highlights = [ (luaMatchAsRegex "zig" "${(parserFor "zig").src}/queries/highlights.scm") ];
          })
          (compiledGrammar {
            name = "xml";
            highlights = [ "${(parserFor "xml").src}/queries/xml/highlights.scm" ];
          })
        ]
        ++ map (name: compiledGrammar { inherit name; }) [
          "cmake"
          "dart"
          "diff"
          "dockerfile"
          "elixir"
          "fsharp"
          "groovy"
          "haskell"
          "ini"
          "java"
          "kotlin"
          "lua"
          "make"
          "ocaml"
          "php"
          "powershell"
          "proto"
          "r"
          "ruby"
          "scala"
          "sql"
          "svelte"
        ];

        allGrammars = [
          (grammar {
            name = "rust";
            version = "v0.24.2";
            wasmHash = "sha256-JMib2SUiVeSuu8vX0tMIvZLIbdlaEw/cgO+klXe41zg=";
            highlightsHash = "sha256-DwNDEH8Up2kBV/UQkKl564+L/k6tp8YXY920xUsTEdE=";
            srcHash = "sha256-Ls6tB6IxXDQDWwx0BJ7RgbheelC4MH8z97E7wwhkDcY=";
          })
          (grammar {
            name = "go";
            version = "v0.25.0";
            wasmHash = "sha256-lQRXPzUrIL5/LxkRdU1xBiKu3BWv/xbV7Y+1ZFaBruc=";
            highlightsHash = "sha256-gRgsmGVH66f6YxboLf1iH7E7j8ie+shUMq7lGkjtCJY=";
            srcHash = "sha256-y7bTET8ypPczPnMVlCaiZuswcA7vFrDOc2jlbfVk5Sk=";
          })
          (grammar {
            name = "json";
            version = "v0.24.8";
            wasmHash = "sha256-0hGfuY1ZEnGbE/lFhXT4YI0tKd++Rfa+H4YOof4qJAU=";
            highlightsHash = "sha256-BRFSRGW1au0SJYB5IlTmi2q7v95xGfHQKxNay+J4Iz8=";
            srcHash = "sha256-DNZC2cTy1C8OaMOpEHM6NoRtOIbLaBf0CLXXWCKODlw=";
          })
          cGrammar
          (grammar {
            name = "python";
            version = "v0.25.0";
            wasmHash = "sha256-FhCLUN9O6aMBaHlCUqtV58k7/Fdl1/oKo+M1dSxRX0c=";
            highlightsHash = "sha256-pnCPIJOBYY4rOYlyyPHM2JLwwGTqs1oqP5EcPiLnmn4=";
            srcHash = "sha256-F5XH21PjPpbwYylgKdwD3MZ5o0amDt4xf/e5UikPcxY=";
          })
          (grammar {
            name = "bash";
            version = "v0.25.1";
            wasmHash = "sha256-gpKRnIig99P7MdDNAlPKWpUxvB7egrBTfyxj3Yq+ano=";
            highlightsHash = "sha256-t0Ig2VT0hbdibSsrYfN7Ui4S6xgwgD44jlfdeX3JnxE=";
            srcHash = "sha256-ONQ1Ljk3aRWjElSWD2crCFZraZoRj3b3/VELz1789GE=";
          })
          (grammar {
            name = "css";
            version = "v0.25.0";
            wasmHash = "sha256-iiOXf+JxNXzObyVO+Iyb6/OFRgLYBGYFrvakXAITXFk=";
            highlightsHash = "sha256-I/eUijgXoNBtcSAVjDvuTsW1jap35SSYWkc4s2TbF7I=";
            srcHash = "sha256-jFsnEyS+FThk7L48FzAdSp5fNPSLvM8hTL/VC5FMlOE=";
          })
          (grammar {
            name = "html";
            version = "v0.23.2";
            wasmHash = "sha256-xI/Ngsfqi/lDGACIun8oxIsrtSh4dBeRaL+dMeOUz4U=";
            highlightsHash = "sha256-Hrs4EajNwFQ4W4R6Oqxvv3B5+u/Vs9+rW7rSVs1a/c8=";
            srcHash = "sha256-Pd5Me1twLGOrRB3pSMVX9M8VKenTK0896aoLznjNkGo=";
          })
          (grammar {
            name = "yaml";
            owner = "tree-sitter-grammars";
            version = "v0.7.2";
            wasmHash = "sha256-Cg5evP6wsr8nLQcTlu7tEHssSyYXtp1ZWbE/eLNXpNY=";
            highlightsHash = "sha256-L7+71coJKNCn4J5Z+PKWSxSjKKfuDOeZJw2QE9zOSaA=";
            srcHash = "sha256-BX6TOfAZLW+0h2TNsgsLC9K2lfirraCWlBN2vCKiXQ4=";
          })
          (grammar {
            name = "toml";
            owner = "tree-sitter-grammars";
            version = "v0.7.0";
            wasmHash = "sha256-GsaoOCbDWmiFf4Ml4Ax49ry+9Otts5MabPMEH3bl4J8=";
            highlightsHash = "sha256-L7XGHTOnA4kxIlTJw5Lixd1jE9lY1uX490yt1eCBFwc=";
            srcHash = "sha256-m9RlGkHiOL/PNENrdEPqtPlahSqGymsx7gZrCoN/Lsk=";
          })
          (grammar {
            name = "typescript";
            version = "v0.23.2";
            wasmHash = "sha256-d4Al21qL4OcPjMw2ceSG3+3dBIwl2einDCbeLhv2+X0=";
            highlightsHash = "sha256-4MNa24GRJ7/U+FP6xUGefYukR2AkYgHQSkpc4CKKEMU=";
            srcHash = "sha256-CU55+YoFJb6zWbJnbd38B7iEGkhukSVpBN7sli6GkGY=";
            location = "typescript";
          })
          (grammar {
            name = "markdown";
            owner = "tree-sitter-grammars";
            version = "v0.5.4";
            wasmHash = "sha256-FhgNu2b0DctUD8dgdfNfUotmhrfI2wqqyztV0aEJjyY=";
            highlightsHash = "sha256-LrBudmzNZy1JWZ0U85jwf09ffyIIJimT082SB8EHji8=";
            srcHash = "sha256-8T5EiN8t6nMaKndAxff1hl2DIAhTQY/58oavD9ZrJ5c=";
            location = "tree-sitter-markdown";
            highlightsPath = "tree-sitter-markdown/queries/highlights.scm";
          })
          (compiledGrammar {
            name = "nix";
            parser = nixGrammar;
            native = pkgs.tree-sitter.buildGrammar nixGrammarArgs;
          })
        ] ++ commonGrammars;

        grammars = pkgs.runCommand "zi-grammars" { } (
          ''
            mkdir -p "$out"
            cp ${nvim-treesitter}/LICENSE "$out/nvim-treesitter-LICENSE"
            cat > "$out/NOTICE" <<EOF
            Each language's indents.scm is assembled from the indents.scm queries in
            nvim-treesitter (https://github.com/nvim-treesitter/nvim-treesitter, revision
            ${nvim-treesitter.rev}), licensed under the Apache License 2.0 in
            nvim-treesitter-LICENSE. A language's file is its own query preceded by those its
            "; inherits:" line names. python/indents.scm has its #lua-match? predicates rewritten
            as #match? regexes. The highlights.scm of css, go, haskell, nix and ruby are
            nvim-treesitter's too, with the same rewrite.
            EOF
          ''
          + pkgs.lib.concatMapStrings
            (
              g:
              let
                highlights = nvimHighlights.${g.name} or g.highlights;
                indents = indentsFor g.name;
              in
              ''
                mkdir -p "$out/${g.name}"
                cp ${g.wasm} "$out/${g.name}/language.wasm"
                cat ${pkgs.lib.escapeShellArgs highlights} > "$out/${g.name}/highlights.scm"
              ''
              + pkgs.lib.optionalString (indents != [ ]) ''
                cat ${pkgs.lib.escapeShellArgs indents} > "$out/${g.name}/indents.scm"
              ''
            )
            allGrammars
        );

        # The bundle's grammars built for the host, `<name>.so` each, for the nvim the nvim tests
        # compare zi with: nixpkgs' nvim can't load Wasm parsers.
        nvimParsers = pkgs.runCommand "zi-nvim-parsers" { } (
          ''
            mkdir -p "$out"
          ''
          + pkgs.lib.concatMapStrings (g: ''
            ln -s ${g.native}/parser "$out/${g.name}.so"
          '') allGrammars
        );

        plugins =
          (pkgs.makeRustPlatform {
            cargo = rust;
            rustc = rust;
          }).buildRustPackage
            {
              pname = "zi-plugins";
              version = "0.1.0";
              src = source;
              cargoLock = {
                lockFile = ./Cargo.lock;
                outputHashes."crop-0.4.2" = "0mfs49xy1b2dg4kahw0j9lyp9ac6b969faa4r630ljvgl9p3k29h";
              };
              nativeBuildInputs = [ pkgs.cargo-component ];
              outputs = [
                "out"
                "testPlugins"
              ];
              doCheck = false;
              dontStrip = true;

              buildPhase = ''
                runHook preBuild
                export CARGO_COMPONENT_CACHE_DIR="$TMPDIR/cargo-component-cache"
                cargo component build --locked --offline --release --target wasm32-unknown-unknown \
                  --target-dir target -p plugin-example -p plugin-lspinfo -p plugin-test
                runHook postBuild
              '';

              installPhase = ''
                runHook preInstall
                mkdir -p "$out" "$testPlugins"
                cp target/wasm32-unknown-unknown/release/plugin_example.wasm "$out/"
                cp target/wasm32-unknown-unknown/release/plugin_lspinfo.wasm "$out/"
                cp target/wasm32-unknown-unknown/release/plugin_test.wasm "$testPlugins/"
                runHook postInstall
              '';
            };

        # The TypeScript plugin toolchain (jco, componentize-js, tsc) zi-plugin's template pins.
        pluginTsNodeModules =
          let
            dir = ./zi-plugin/template/common;
          in
          pkgs.buildNpmPackage {
            pname = "zi-plugin-ts-toolchain";
            version = "0.1.0";
            src = fs.toSource {
              root = dir;
              fileset = fs.unions [
                (dir + "/package.json")
                (dir + "/package-lock.json")
              ];
            };
            npmDepsHash = "sha256-47dwgIbHdkJT7qrs51wlqI1WcovdJqmAqbBdAnuQkLA=";
            dontNpmBuild = true;
            installPhase = ''
              runHook preInstall
              mkdir -p "$out"
              cp -r node_modules "$out/node_modules"
              runHook postInstall
            '';
          };

        # What builds, lints and tests need. CI runs in this shell; the dev shell adds to it.
        shell =
          { rust, extraPackages }:
          pkgs.mkShell {
            packages = [
              rust
              pkgs.cargo-nextest
              pkgs.cargo-component
              pkgs.neovim
              pkgs.gopls
              pkgs.go
              pkgs.tree-sitter
              pkgs.nodejs
              pkgs.gnumake
              # wasmtime-c-api's build script runs cmake.
              pkgs.cmake
            ]
            # The overlay has MoonBit for x86_64-linux and aarch64-darwin only.
            ++ pkgs.lib.optional (pkgs.moonbit-bin ? latest) pkgs.moonbit-bin.latest
            ++ extraPackages;

            ZI_NIX_GRAMMAR_DIR = grammars;
            ZI_PLUGIN_TS_NODE_MODULES = "${pluginTsNodeModules}/node_modules";
            # Plugins the nvim tests load into the nvim they compare against.
            ZI_NVIM_PLUGIN_PATH = pkgs.lib.concatStringsSep ":" [
              "${pkgs.vimPlugins.vim-wordmotion}"
              # The revision the bundled indent queries come from, for its indentexpr.
              "${nvim-treesitter}"
            ];
            # The parsers those tests load into nvim, the bundle's grammars built for the host.
            ZI_NVIM_PARSER_DIR = nvimParsers;
            shellHook = ''
              export ZI_GRAMMAR_DIR="''${ZI_GRAMMAR_DIR:-$ZI_NIX_GRAMMAR_DIR}"
            '';
          };

        ciShell = shell {
          inherit rust;
          extraPackages = [ ];
        };

        devShell = shell {
          # llvm-tools from the toolchain itself, so they match rustc's LLVM for coverage.
          rust = rust.override { extensions = [ "llvm-tools-preview" ]; };
          extraPackages = [
            pkgs.just
            pkgs.cargo-llvm-cov
          ];
        };

        fs = pkgs.lib.fileset;
        # What CI's jobs read: the tracked files but Markdown, which nothing builds from
        source = fs.toSource {
          root = ./.;
          fileset = fs.difference ./. (fs.fileFilter (f: f.hasExt "md") ./.);
        };

        # CI's jobs, by their ids in ci.yml
        ciJobs = [
          "test"
          "clippy"
        ];
      in
      {
        packages = {
          inherit grammars plugins;
          plugin-test = plugins.testPlugins;
        };

        devShells = {
          default = devShell;
          ci = ciShell;
        };

        # A store path per CI job, named for the source and the CI shell it runs in. The job
        # pushes it to the Nix cache once it passes, and is skipped when it's there.
        ci = pkgs.lib.genAttrs ciJobs (
          job:
          builtins.toFile "zi-ci-${job}" (
            builtins.unsafeDiscardStringContext "${source}\n${ciShell.drvPath}\n"
          )
        );
      }
    );
}
