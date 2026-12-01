# Progress log (agents update this at every checkpoint)

## Summary
All Core 0 (Levels 0-7) + M3 + M4 + M5 stdlib/DX milestones complete and merged into `main`!
- Conformance + diagnostics: 21/21 passing (`indra run` via MIR interpreter + `indra check --format=json` covering E0001, E0002, E0004, E0005).
- Native C11 backend (`--mode build`): 17/17 conformance + all 28 proposed tests (`18`–`45`) passing with refcounted `IndStr`/`IndList`/`IndMap`/`IndClosure`/`IndTask`/`IndChan`/`IndSocket` and checked `i64` arithmetic.
- Stdlib v0 (`spec/03-stdlib-v0.md` DRAFT) & M5–M14 builtins: `args`, `read_stdin`, `read_file`, `write_file`, `append_file`, `remove_file`, `create_dir`, `file_exists`, `list_dir`, `exec`, `exit`, `now_ms`, `sleep_ms`, `abs`, `min`, `max`, `parse_int`, `parse_float`, `int_to_float`, `float_to_int`, `env_var`, `json_get`, `tcp_listen`/`TcpListener` (`port`, `accept`, `close`), `tcp_connect`/`TcpStream` (`read`, `write`, `close`), `Map<K, V>`, `Set<T>`, `Option` combinators (`is_some`, `is_none`, `unwrap_or`, `map`, `and_then`), `Result` combinators (`is_ok`, `is_err`, `unwrap_or`, `map`, `and_then`), `Task<T>` (`spawn`, `.join()`), `Channel<T>` (`channel_new`/`Channel.new`, `.send()`, `.recv()`), `List.map`/`filter`/`fold`/`any`/`all`/`find`/`join`/`reverse`/`sort`/`slice`, `String.lines`/`contains`/`trim`/`split`/`starts_with`/`ends_with`/`replace`/`to_upper`/`to_lower`/`chars`/`substring`/`index_of`/`repeat` + `examples/log_filter.ind`, `examples/task_runner.ind`, `examples/tcp_echo.ind`, & `examples/http_server.ind`.
- Tooling & DX: `indra fmt` (file, directory, or project `src/`), `indra test` (file or project `src/` + `tests/`), `indra init`, `indra add` (path, `--git --version`, or registry `@ver`), `indra fetch`, `indra update`, `indra publish`, `indra clean`, `indra doc` (`///` + `//@`), `indra repl`, `indra lsp` (diagnostics, formatting, cross-file go-to-definition, typeDefinition, implementation, find-references, workspace rename, code actions, document/workspace symbols, hover, dot/prefix completion, signatureHelp, semanticTokens, inlayHints, foldingRanges, documentHighlight, callHierarchy, selectionRange, codeLens, documentLink, didSave/didClose/didChangeWatchedFiles), `indra dap` (Debug Adapter Protocol stdio server), `indra --help` / `--version`.
- Language features: `|>` pipe operator, `defer`, multi-file & package `import` (`indra.toml` + `indra.lock` + semver `^`/`~`/`>=`/`=` + registry index), `Float` ops, generic `struct`/`enum`/`fn`, `impl` methods, named/default args, multi-line `"""..."""` strings, `trait` + `impl Trait for Type`, struct destructuring `let`, `match` guards (`if cond =>`), first-class closures with captures (`fn(T): R`, `|x: T| expr`, `|| expr`), and concurrency (`spawn`, `Task<T>`, `Channel<T>`).

## Current level / pass count
- Level: 7 + M3–M36 (DAP `source`, `completions`, & `breakpointLocations`)
- Conformance: 21/21 (run + diagnostics), 17/17 (native C11 build), 28/28 proposed tests (`18`–`45` in both run and build modes)

## Next step
M37+ next options: Cranelift/LLVM native backend or `indra` WebAssembly (`--target wasm32`) codegen target.

## Log
- 2026-12-01: Added DAP `source` (`text/x-indra`), `completions` (debug console autocomplete for live frame locals, program functions, and stdlib builtins), and `breakpointLocations` (valid AST statement lines) with `dap::tests::dap_source_completions_and_breakpoint_locations`.
- 2026-12-01: Added DAP `restart`, `terminateThreads`, and `loadedSources` (resolving main + imported `.ind` files via relative paths and `Manifest::find_for_file`) with `dap::tests::dap_restart_loaded_sources_and_terminate_threads`.
- 2026-12-01: Added `exception` metadata to `ind_interp::DebugFrame` for `MirStmt::Panic` and `Rvalue::ResultErr`, plus `setExceptionBreakpoints` (`"panic"` / `"err"` filters) and `exceptionInfo` in `indra dap` (`dap::tests::dap_exception_breakpoint_on_panic`).
- 2026-12-01: Added live `setVariable` local mutation (`parse_debug_value` in `ind-interp`) and `dataBreakpointInfo` / `setDataBreakpoints` write watchpoints (`"reason": "data breakpoint"`) in `indra dap` (`dap::tests::dap_set_variable_and_data_watchpoint`).
- 2026-12-01: Added `supportsConditionalBreakpoints` + `supportsHitConditionalBreakpoints` in `indra dap` (`eval_bp_condition`, `parse_source_breakpoints`, `dap::tests::dap_conditional_breakpoint`) and registered the `"indra"` DAP debugger in `editors/vscode/package.json` and `editors/vscode/extension.js`.
- 2026-12-01: Added `DebugCallFrame` call-stack tracking in `ind-interp` (`call_fn_inner`), multi-frame `stackTrace` + per-frame `scopes`/`variables`/`evaluate` in `indra dap`, and depth-aware source-line `next` (`StepOver`), `stepIn`, and `stepOut` (`dap::tests::dap_multiframe_stack_and_step_out`).
- 2026-12-01: Added `stmt_lines` source-line tracking to `ind-mir::BasicBlock` (`lower_stmt`), propagated `line` into `ind_interp::DebugFrame`, and implemented exact line breakpoint pausing + live `stackTrace` line reporting in `indra dap` (`dap::tests::dap_hits_line_breakpoint_without_stop_on_entry`).
- 2026-12-01: Added `ind_interp::run_mir_debug` (`DebugFrame`, `DebugControl`) with per-statement live local variable inspection and wired it into `indra dap` via `Arc<(Mutex<SyncState>, Condvar)>` for real `next`/stepping, `variables`, and `evaluate` (verified with `ans = 42` runtime inspection).
- 2026-12-01: Added `indra dap` Debug Adapter Protocol stdio server (`initialize`, `launch`, `setBreakpoints`, `configurationDone`, `threads`, `stackTrace`, `scopes`, `variables`, `evaluate`, `next`/`stepIn`/`stepOut`, `continue`, `disconnect`) with `dap::tests::dap_initialize_launch_breakpoints_continue_and_exit`.
- 2026-12-01: Added `editors/vscode` extension (`package.json`, `language-configuration.json`, `syntaxes/indra.tmLanguage.json`, `extension.js`, `README.md`) with TextMate grammar, `indra lsp` integration, `indra.runTest` / `indra.runMain` commands, and `tests::vscode_extension_files_are_valid`.
- 2026-12-01: Added LSP `textDocument/documentLink` (clickable `import` path/package links), `textDocument/didSave`, `textDocument/didClose` (clearing stale diagnostics), and `workspace/didChangeWatchedFiles`.
- 2026-12-01: Added LSP `textDocument/typeDefinition` (resolving variable/parameter/field/return types to `struct`/`enum`/`trait` declarations) and `textDocument/implementation` (resolving `trait`/`struct`/method implementations across workspace `.ind` files).
- 2026-12-01: Added LSP `textDocument/selectionRange` (nested identifier -> line -> brace block -> item -> document ranges) and `textDocument/codeLens` (`▶ Run test` on `#[test]` functions and `▶ Run` on `fn main()`).
- 2026-12-01: Added LSP `textDocument/documentHighlight` and `textDocument/prepareCallHierarchy` + `callHierarchy/incomingCalls` + `callHierarchy/outgoingCalls` across workspace `.ind` files.
- 2026-12-01: Added LSP `textDocument/inlayHint` (inferred `let` type hints + parameter name hints for multi-arg calls) and `textDocument/foldingRange` (brace regions + consecutive comment blocks).
- 2026-12-01: Added LSP `textDocument/signatureHelp` (active parameter tracking across user functions, `impl` methods, and stdlib builtins with mid-edit fallback) and `textDocument/semanticTokens/full` (delta-encoded lexer token classification).
- 2026-12-01: Added LSP `textDocument/prepareRename`, cross-file `textDocument/rename` (`WorkspaceEdit` across open docs and workspace `.ind` files with identifier/keyword validation), and `textDocument/codeAction` (`E0001` Levenshtein typo quickfixes + format document action).
- 2026-12-01: Added LSP cross-file `textDocument/definition` (current file, `impl` methods, relative/manifest `import`s, open docs, and workspace `.ind` files) and `textDocument/references` (lexer-tokenized identifier references across open docs and workspace `.ind` files).
- 2026-12-01: Added LSP `textDocument/documentSymbol`, `workspace/symbol`, `textDocument/hover` (signatures + `///`/`//@` docs + builtins), and `textDocument/completion` (`.` method completions + prefix-filtered symbols/builtins/keywords with partial-edit fallback).
- 2026-12-01: Added pure-IND-RA `packages/http` HTTP/1.1 client/server library (`HttpRequest`, `HttpResponse`, `parse_request`, `parse_response`, `http_get`, `http_post`, `http_serve_one`, `http_serve` + `#[test]` suite + `examples/loopback.ind`), self-package `import` resolution in `Manifest::resolve_import`, and fixed C11 atomic refcounting, container/struct/enum retains, and MIR `lower_match` refcount retention (verified with ASan + `indra run` + `indra build` + `publish_and_use_http_package`).
- 2026-11-30: Added local/shared package registry index (`RegistryIndex`, `DepSpec::Registry`), `indra publish`, and `indra add <pkg>@<ver>`.
- 2026-11-30: Added semver version constraint parsing/validation (`^`, `~`, `>=`, `=`) in `indra.toml`, `indra update`, `indra clean`, and project-wide `indra test` discovery.
- 2026-11-30: Added pure-INDRA HTTP/1.1 server example (`examples/http_server.ind` with `#[test]` unit tests) and recursive directory/project support in `indra fmt`.
- 2026-11-30: Added `tcp_listen`/`TcpListener` and `tcp_connect`/`TcpStream` across typechecker, MIR, interpreter, and POSIX sockets C11 runtime (test 45 + `examples/tcp_echo.ind`).
- 2026-11-30: Added `append_file`, `remove_file`, `create_dir`, `String.index_of`, and `String.repeat` (test 44) and synced `README.md`.
- 2026-11-30: Added `parse_float`, `int_to_float`, `float_to_int`, `List.reverse`/`sort`/`slice` (test 43), and `examples/task_runner.ind`.
- 2026-11-30: Added `now_ms`, `sleep_ms`, `abs`/`min`/`max`, `String.chars`/`substring` (test 42), and `indra --help`/`--version`.
- 2026-11-30: Added `file_exists`, `list_dir`, `exec`, and `exit` across typechecker, MIR, interpreter, and C11 runtime (test 41).
- 2026-11-30: Added `List.any`/`all`/`find`/`join` and `String.to_upper`/`to_lower` across typechecker, MIR, interpreter, and C11 runtime (test 40).
- 2026-11-30: Added `match` guards (`pattern if cond =>`) and `Result.map`/`and_then` + `Option.and_then` (test 39).
- 2026-11-30: Added interactive `indra repl` with persistent definitions, `let` bindings, and multi-line blocks.
- 2026-11-30: Added `Set<T>` (`Set.new`, `insert`, `contains`, `remove`, `len`, `to_list`), `Option` (`is_some`, `is_none`, `unwrap_or`, `map`), and `Result` (`is_ok`, `is_err`, `unwrap_or`) combinators across typechecker, MIR, interpreter, and C11 runtime (test 38).
- 2026-11-30: Added `spawn(|| ...)`, `Task<T>.join()`, and `Channel<T>` (`Channel.new`, `send`, `recv`) across typechecker, MIR, thread-safe `Arc<Mutex<...>>` interpreter, and POSIX `pthread.h` C11 runtime (test 37).
- 2026-11-30: Added git dependencies in `indra.toml`, `indra.lock` lockfile generation/pinning, `indra add --git`, and `indra fetch`.
- 2026-11-30: Added first-class closures with captures (`fn(T): R` type syntax, `||` zero-arg lambdas, closure lifting, MIR `MakeClosure`/`CallClosure`, interpreter + refcounted `IndClosure` in C11, and closure-valued `List.map`/`filter`/`fold`; test 36).
- 2026-11-30: Added `indra.toml` `[dependencies]` path resolution (`import "pkg"`, `import "pkg/sub"`) and `indra add <name> <path>` CLI command.
- 2026-11-30: Added `Map<K, V>` (`map_new`/`Map.new`, `set`, `get`, `contains`, `len`, `keys`) across typechecker, MIR, interpreter, and refcounted C11 runtime (test 35).
- 2026-11-30: Added `parse_int`, `String.ends_with`, `String.replace` (test 34), `String.trim`/`split`/`starts_with` (test 33), `json_get`/`env_var` (test 32), and `List.fold` (test 31).
- 2026-11-29: Added `E0005` diagnostic test (21/21 conformance + diagnostics).
- 2026-11-29: Completed `indra lsp` (diagnostics, formatting, definition), automated proposed test suite, struct destructuring `let`, lambdas, and `List.map`/`List.filter` (tests 29–30).
- 2026-11-29: Completed named/default args, multi-line strings, `indra doc`, and `trait` + `impl Trait for Type` (tests 26–28).
- 2026-11-29: Completed M3 generics (`struct`/`enum`/`fn`) and `impl` methods (tests 23–25).
- 2026-11-29: Completed `ind-mir` + refcounted MIR-to-C11, `|>`, `assert()`, `indra test`, `defer`, `import`, `indra init`, `Float` ops.
- 2026-11-28: Reached Level 6 (`indra fmt` idempotent over all 17 conformance files + `ind-types` unit tests).
- 2026-11-28: Reached Level 5 (17/17 native `--mode build` passing): `ind-cg-c` C11 codegen + `indra build` via `clang -std=c11 -O1`.
- 2026-11-28: Reached Level 4 (20/20 passing): `ind-types` type checker, exhaustiveness check, JSON diagnostics (E0001, E0002, E0004, E0005), and `indra check --format=json`.
- 2026-11-28: Reached Level 3 (17/20 passing): structs, enums, match, Option, Result + ?, List, index panic (exit 101).
- 2026-11-28: Reached Level 2 (10/20 passing) with `ind-syntax` lexer/Pratt parser and `ind-interp` tree-walker.
(append newest entries first)
