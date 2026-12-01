//! Minimal JSON-RPC Language Server Protocol (LSP) server for IND-RA.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};

use ind_syntax::ast::Item;
use ind_syntax::Span;

pub fn run_stdio() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let _ = serve(&mut reader, &mut writer);
}

pub fn serve<R: BufRead, W: Write>(reader: &mut R, writer: &mut W) -> io::Result<()> {
    let mut docs: HashMap<String, String> = HashMap::new();
    let mut workspace_root: Option<std::path::PathBuf> = None;
    while let Some(body) = read_message(reader)? {
        let method = extract_json_str(&body, "method");
        let id = extract_json_id(&body);
        match method.as_deref() {
            Some("initialize") => {
                if let Some(root_uri) = extract_json_str(&body, "rootUri") {
                    if let Some(path) = uri_to_path(&root_uri) {
                        workspace_root = Some(path);
                    }
                } else if let Some(root_path) = extract_json_str(&body, "rootPath") {
                    workspace_root = Some(std::path::PathBuf::from(root_path));
                }
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let resp = format!(
                    "{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{{\"capabilities\":{{\"textDocumentSync\":1,\"documentFormattingProvider\":true,\"definitionProvider\":true,\"referencesProvider\":true,\"renameProvider\":{{\"prepareProvider\":true}},\"codeActionProvider\":true,\"documentSymbolProvider\":true,\"workspaceSymbolProvider\":true,\"hoverProvider\":true,\"completionProvider\":{{\"triggerCharacters\":[\".\"]}},\"signatureHelpProvider\":{{\"triggerCharacters\":[\"(\",\",\"]}},\"semanticTokensProvider\":{{\"legend\":{{\"tokenTypes\":[\"keyword\",\"type\",\"function\",\"variable\",\"number\",\"string\",\"comment\",\"operator\"],\"tokenModifiers\":[]}},\"full\":true}},\"inlayHintProvider\":true,\"foldingRangeProvider\":true,\"documentHighlightProvider\":true,\"callHierarchyProvider\":true,\"selectionRangeProvider\":true,\"codeLensProvider\":{{\"resolveProvider\":false}},\"typeDefinitionProvider\":true,\"implementationProvider\":true,\"documentLinkProvider\":{{\"resolveProvider\":false}}}}}}}}"
                );
                write_message(writer, &resp)?;
            }
            Some("shutdown") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":null}}");
                write_message(writer, &resp)?;
            }
            Some("exit") => break,
            Some("textDocument/didOpen") | Some("textDocument/didChange") => {
                if let (Some(uri), Some(text)) = (
                    extract_json_str(&body, "uri"),
                    extract_json_str(&body, "text"),
                ) {
                    docs.insert(uri.clone(), text.clone());
                    let diags = collect_lsp_diagnostics(&text);
                    let notif = format!(
                        "{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{{\"uri\":\"{}\",\"diagnostics\":[{}]}}}}",
                        escape_json(&uri),
                        diags.join(",")
                    );
                    write_message(writer, &notif)?;
                }
            }
            Some("textDocument/formatting") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = extract_json_str(&body, "uri")
                    .and_then(|uri| docs.get(&uri))
                    .and_then(|src| format_document_edits(src))
                    .unwrap_or_else(|| "[]".to_string());
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/definition") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = match (
                    extract_json_str(&body, "uri"),
                    extract_json_usize(&body, "line"),
                    extract_json_usize(&body, "character"),
                ) {
                    (Some(uri), Some(line), Some(ch)) => docs
                        .get(&uri)
                        .and_then(|src| {
                            find_definition_across_workspace(
                                &docs,
                                workspace_root.as_deref(),
                                &uri,
                                src,
                                line,
                                ch,
                            )
                        })
                        .unwrap_or_else(|| "null".to_string()),
                    _ => "null".to_string(),
                };
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/references") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = match (
                    extract_json_str(&body, "uri"),
                    extract_json_usize(&body, "line"),
                    extract_json_usize(&body, "character"),
                ) {
                    (Some(uri), Some(line), Some(ch)) => docs
                        .get(&uri)
                        .map(|src| find_references(&docs, workspace_root.as_deref(), src, line, ch))
                        .unwrap_or_else(|| "[]".to_string()),
                    _ => "[]".to_string(),
                };
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/documentSymbol") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = extract_json_str(&body, "uri")
                    .and_then(|uri| {
                        docs.get(&uri)
                            .map(|src| collect_document_symbols(&uri, src))
                    })
                    .unwrap_or_else(|| "[]".to_string());
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("workspace/symbol") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let query = extract_json_str(&body, "query").unwrap_or_default();
                let result = collect_workspace_symbols(&docs, workspace_root.as_deref(), &query);
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/hover") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = match (
                    extract_json_str(&body, "uri"),
                    extract_json_usize(&body, "line"),
                    extract_json_usize(&body, "character"),
                ) {
                    (Some(uri), Some(line), Some(ch)) => docs
                        .get(&uri)
                        .and_then(|src| hover_at(&docs, src, line, ch))
                        .unwrap_or_else(|| "null".to_string()),
                    _ => "null".to_string(),
                };
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/completion") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = match (
                    extract_json_str(&body, "uri"),
                    extract_json_usize(&body, "line"),
                    extract_json_usize(&body, "character"),
                ) {
                    (Some(uri), Some(line), Some(ch)) => docs
                        .get(&uri)
                        .map(|src| complete_at(&docs, src, line, ch))
                        .unwrap_or_else(|| "[]".to_string()),
                    _ => "[]".to_string(),
                };
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/prepareRename") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = match (
                    extract_json_str(&body, "uri"),
                    extract_json_usize(&body, "line"),
                    extract_json_usize(&body, "character"),
                ) {
                    (Some(uri), Some(line), Some(ch)) => docs
                        .get(&uri)
                        .and_then(|src| prepare_rename(src, line, ch))
                        .unwrap_or_else(|| "null".to_string()),
                    _ => "null".to_string(),
                };
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/rename") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = match (
                    extract_json_str(&body, "uri"),
                    extract_json_usize(&body, "line"),
                    extract_json_usize(&body, "character"),
                    extract_json_str(&body, "newName"),
                ) {
                    (Some(uri), Some(line), Some(ch), Some(new_name)) => docs
                        .get(&uri)
                        .and_then(|src| {
                            rename_across_workspace(
                                &docs,
                                workspace_root.as_deref(),
                                src,
                                line,
                                ch,
                                &new_name,
                            )
                        })
                        .unwrap_or_else(|| "null".to_string()),
                    _ => "null".to_string(),
                };
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/codeAction") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = extract_json_str(&body, "uri")
                    .and_then(|uri| {
                        docs.get(&uri)
                            .map(|src| code_actions_for_doc(&docs, &uri, src))
                    })
                    .unwrap_or_else(|| "[]".to_string());
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/signatureHelp") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = match (
                    extract_json_str(&body, "uri"),
                    extract_json_usize(&body, "line"),
                    extract_json_usize(&body, "character"),
                ) {
                    (Some(uri), Some(line), Some(ch)) => docs
                        .get(&uri)
                        .and_then(|src| signature_help_at(&docs, src, line, ch))
                        .unwrap_or_else(|| "null".to_string()),
                    _ => "null".to_string(),
                };
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/semanticTokens/full") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = extract_json_str(&body, "uri")
                    .and_then(|uri| docs.get(&uri).map(|src| semantic_tokens_full(src)))
                    .unwrap_or_else(|| "{\"data\":[]}".to_string());
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/inlayHint") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = extract_json_str(&body, "uri")
                    .and_then(|uri| docs.get(&uri).map(|src| inlay_hints_for_doc(&docs, src)))
                    .unwrap_or_else(|| "[]".to_string());
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/foldingRange") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = extract_json_str(&body, "uri")
                    .and_then(|uri| docs.get(&uri).map(|src| folding_ranges_for_doc(src)))
                    .unwrap_or_else(|| "[]".to_string());
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/documentHighlight") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = match (
                    extract_json_str(&body, "uri"),
                    extract_json_usize(&body, "line"),
                    extract_json_usize(&body, "character"),
                ) {
                    (Some(uri), Some(line), Some(ch)) => docs
                        .get(&uri)
                        .map(|src| document_highlights_at(src, line, ch))
                        .unwrap_or_else(|| "[]".to_string()),
                    _ => "[]".to_string(),
                };
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/prepareCallHierarchy") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = match (
                    extract_json_str(&body, "uri"),
                    extract_json_usize(&body, "line"),
                    extract_json_usize(&body, "character"),
                ) {
                    (Some(uri), Some(line), Some(ch)) => docs
                        .get(&uri)
                        .and_then(|src| {
                            prepare_call_hierarchy(
                                &docs,
                                workspace_root.as_deref(),
                                &uri,
                                src,
                                line,
                                ch,
                            )
                        })
                        .unwrap_or_else(|| "[]".to_string()),
                    _ => "[]".to_string(),
                };
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("callHierarchy/incomingCalls") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = extract_json_str(&body, "name")
                    .map(|name| incoming_calls(&docs, workspace_root.as_deref(), &name))
                    .unwrap_or_else(|| "[]".to_string());
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("callHierarchy/outgoingCalls") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = extract_json_str(&body, "name")
                    .map(|name| outgoing_calls(&docs, workspace_root.as_deref(), &name))
                    .unwrap_or_else(|| "[]".to_string());
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/selectionRange") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = match (
                    extract_json_str(&body, "uri"),
                    extract_json_usize(&body, "line"),
                    extract_json_usize(&body, "character"),
                ) {
                    (Some(uri), Some(line), Some(ch)) => docs
                        .get(&uri)
                        .map(|src| selection_ranges_at(src, line, ch))
                        .unwrap_or_else(|| "[]".to_string()),
                    _ => "[]".to_string(),
                };
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/codeLens") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = extract_json_str(&body, "uri")
                    .and_then(|uri| docs.get(&uri).map(|src| code_lenses_for_doc(&uri, src)))
                    .unwrap_or_else(|| "[]".to_string());
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/typeDefinition") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = match (
                    extract_json_str(&body, "uri"),
                    extract_json_usize(&body, "line"),
                    extract_json_usize(&body, "character"),
                ) {
                    (Some(uri), Some(line), Some(ch)) => docs
                        .get(&uri)
                        .and_then(|src| {
                            type_definition_at(&docs, workspace_root.as_deref(), src, line, ch)
                        })
                        .unwrap_or_else(|| "null".to_string()),
                    _ => "null".to_string(),
                };
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/implementation") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = match (
                    extract_json_str(&body, "uri"),
                    extract_json_usize(&body, "line"),
                    extract_json_usize(&body, "character"),
                ) {
                    (Some(uri), Some(line), Some(ch)) => docs
                        .get(&uri)
                        .map(|src| {
                            implementations_at(&docs, workspace_root.as_deref(), src, line, ch)
                        })
                        .unwrap_or_else(|| "[]".to_string()),
                    _ => "[]".to_string(),
                };
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/didSave") => {
                if let Some(uri) = extract_json_str(&body, "uri") {
                    let text = extract_json_str(&body, "text").or_else(|| {
                        uri_to_path(&uri).and_then(|p| std::fs::read_to_string(p).ok())
                    });
                    if let Some(src) = text {
                        docs.insert(uri.clone(), src.clone());
                        let diags = collect_lsp_diagnostics(&src);
                        let notif = format!(
                            "{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{{\"uri\":\"{}\",\"diagnostics\":[{}]}}}}",
                            escape_json(&uri),
                            diags.join(",")
                        );
                        write_message(writer, &notif)?;
                    }
                }
            }
            Some("textDocument/didClose") => {
                if let Some(uri) = extract_json_str(&body, "uri") {
                    docs.remove(&uri);
                    let notif = format!(
                        "{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{{\"uri\":\"{}\",\"diagnostics\":[]}}}}",
                        escape_json(&uri)
                    );
                    write_message(writer, &notif)?;
                }
            }
            Some("workspace/didChangeWatchedFiles") => {
                for (uri, src) in &docs {
                    let diags = collect_lsp_diagnostics(src);
                    let notif = format!(
                        "{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{{\"uri\":\"{}\",\"diagnostics\":[{}]}}}}",
                        escape_json(uri),
                        diags.join(",")
                    );
                    write_message(writer, &notif)?;
                }
            }
            Some("textDocument/documentLink") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = extract_json_str(&body, "uri")
                    .and_then(|uri| docs.get(&uri).map(|src| document_links_for_doc(&uri, src)))
                    .unwrap_or_else(|| "[]".to_string());
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            Some("textDocument/didSave") => {
                if let Some(uri) = extract_json_str(&body, "uri") {
                    let text = extract_json_str(&body, "text").or_else(|| {
                        uri_to_path(&uri).and_then(|p| std::fs::read_to_string(p).ok())
                    });
                    if let Some(src) = text {
                        docs.insert(uri.clone(), src.clone());
                        let diags = collect_lsp_diagnostics(&src);
                        let notif = format!(
                            "{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{{\"uri\":\"{}\",\"diagnostics\":[{}]}}}}",
                            escape_json(&uri),
                            diags.join(",")
                        );
                        write_message(writer, &notif)?;
                    }
                }
            }
            Some("textDocument/didClose") => {
                if let Some(uri) = extract_json_str(&body, "uri") {
                    docs.remove(&uri);
                    let notif = format!(
                        "{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{{\"uri\":\"{}\",\"diagnostics\":[]}}}}",
                        escape_json(&uri)
                    );
                    write_message(writer, &notif)?;
                }
            }
            Some("workspace/didChangeWatchedFiles") => {
                for (uri, src) in &docs {
                    let diags = collect_lsp_diagnostics(src);
                    let notif = format!(
                        "{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{{\"uri\":\"{}\",\"diagnostics\":[{}]}}}}",
                        escape_json(uri),
                        diags.join(",")
                    );
                    write_message(writer, &notif)?;
                }
            }
            Some("textDocument/documentLink") => {
                let id_str = id.unwrap_or_else(|| "null".to_string());
                let result = extract_json_str(&body, "uri")
                    .and_then(|uri| {
                        docs.get(&uri)
                            .map(|src| document_links_for_doc(&uri, src))
                    })
                    .unwrap_or_else(|| "[]".to_string());
                let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":{result}}}");
                write_message(writer, &resp)?;
            }
            _ => {
                if let Some(id_str) = id {
                    let resp = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_str},\"result\":null}}");
                    write_message(writer, &resp)?;
                }
            }
        }
    }
    Ok(())
}

fn format_document_edits(src: &str) -> Option<String> {
    let prog = ind_syntax::parse(src).ok()?;
    let formatted = ind_syntax::format_program(&prog);
    let end_line = src.lines().count();
    let end_char = src.lines().last().map(|l| l.chars().count()).unwrap_or(0);
    Some(format!(
        "[{{\"range\":{{\"start\":{{\"line\":0,\"character\":0}},\"end\":{{\"line\":{end_line},\"character\":{end_char}}}}},\"newText\":\"{}\"}}]",
        escape_json(&formatted)
    ))
}

fn find_definition_in_src(uri: &str, src: &str, ident: &str) -> Option<String> {
    let prog = ind_syntax::parse(src).ok()?;
    for item in &prog.items {
        let span = match item {
            Item::Fn(f) if f.name == ident => Some(f.name_span),
            Item::Struct(s) if s.name == ident => Some(s.span),
            Item::Enum(e) if e.name == ident => Some(e.span),
            Item::Trait(t) if t.name == ident => Some(t.span),
            Item::Impl(imp) => imp
                .methods
                .iter()
                .find(|m| m.name == ident)
                .map(|m| m.name_span),
            _ => None,
        };
        if let Some(sp) = span {
            return Some(format!(
                "{{\"uri\":\"{}\",\"range\":{}}}",
                escape_json(uri),
                format_lsp_range(sp)
            ));
        }
    }
    None
}

fn resolve_import_uris(current_uri: &str, src: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Some(cur_path) = uri_to_path(current_uri) else {
        return out;
    };
    let Some(cur_dir) = cur_path.parent() else {
        return out;
    };
    let Ok(prog) = ind_syntax::parse(src) else {
        return out;
    };
    let manifest_info = ind_syntax::manifest::Manifest::find_for_file(&cur_path);
    for item in &prog.items {
        if let Item::Import(imp) = item {
            let rel_name = if imp.path.ends_with(".ind") {
                imp.path.clone()
            } else {
                format!("{}.ind", imp.path)
            };
            let rel_path = cur_dir.join(&rel_name);
            let target = if rel_path.is_file() {
                Some(rel_path)
            } else if let Some((m_dir, m)) = &manifest_info {
                m.resolve_import(m_dir, &imp.path).ok().flatten()
            } else {
                None
            };
            if let Some(path) = target {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    out.push((format!("file://{}", path.display()), text));
                }
            }
        }
    }
    out
}

fn find_definition_across_workspace(
    docs: &HashMap<String, String>,
    workspace_root: Option<&std::path::Path>,
    uri: &str,
    src: &str,
    line0: usize,
    char0: usize,
) -> Option<String> {
    let ident = word_at(src, line0, char0)?;
    if let Some(loc) = find_definition_in_src(uri, src, &ident) {
        return Some(loc);
    }
    for (imp_uri, imp_src) in resolve_import_uris(uri, src) {
        if let Some(loc) = find_definition_in_src(&imp_uri, &imp_src, &ident) {
            return Some(loc);
        }
    }
    for (other_uri, other_src) in docs {
        if other_uri != uri {
            if let Some(loc) = find_definition_in_src(other_uri, other_src, &ident) {
                return Some(loc);
            }
        }
    }
    if let Some(root) = workspace_root {
        let mut files = Vec::new();
        collect_ind_files(root, &mut files);
        for file in files {
            let f_uri = format!("file://{}", file.display());
            if f_uri == uri || docs.contains_key(&f_uri) {
                continue;
            }
            if let Ok(f_src) = std::fs::read_to_string(&file) {
                if let Some(loc) = find_definition_in_src(&f_uri, &f_src, &ident) {
                    return Some(loc);
                }
            }
        }
    }
    None
}

fn collect_ident_references(uri: &str, src: &str, ident: &str, out: &mut Vec<String>) {
    if let Ok(tokens) = ind_syntax::lexer::lex(src) {
        for tok in tokens {
            if let ind_syntax::lexer::TokenKind::Ident(name) = tok.kind {
                if name == ident {
                    out.push(format!(
                        "{{\"uri\":\"{}\",\"range\":{}}}",
                        escape_json(uri),
                        format_lsp_range(tok.span)
                    ));
                }
            }
        }
    }
}

fn find_references(
    docs: &HashMap<String, String>,
    workspace_root: Option<&std::path::Path>,
    src: &str,
    line0: usize,
    char0: usize,
) -> String {
    let Some(ident) = word_at(src, line0, char0) else {
        return "[]".to_string();
    };
    let mut locs = Vec::new();
    let mut seen_uris = std::collections::HashSet::new();
    for (uri, doc_src) in docs {
        seen_uris.insert(uri.clone());
        collect_ident_references(uri, doc_src, &ident, &mut locs);
    }
    if let Some(root) = workspace_root {
        let mut files = Vec::new();
        collect_ind_files(root, &mut files);
        for file in files {
            let f_uri = format!("file://{}", file.display());
            if seen_uris.contains(&f_uri) {
                continue;
            }
            if let Ok(f_src) = std::fs::read_to_string(&file) {
                collect_ident_references(&f_uri, &f_src, &ident, &mut locs);
            }
        }
    }
    format!("[{}]", locs.join(","))
}

fn is_keyword(s: &str) -> bool {
    matches!(
        s,
        "fn" | "let"
            | "mut"
            | "if"
            | "else"
            | "match"
            | "while"
            | "for"
            | "loop"
            | "break"
            | "continue"
            | "return"
            | "struct"
            | "enum"
            | "trait"
            | "impl"
            | "import"
            | "defer"
            | "true"
            | "false"
    )
}

fn is_valid_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_alphabetic() || first == '_') && chars.all(is_ident_char) && !is_keyword(s)
}

fn word_range_at(src: &str, line0: usize, char0: usize) -> Option<(String, usize, usize)> {
    let target_line = src.lines().nth(line0)?;
    let chars: Vec<char> = target_line.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let idx = char0.min(chars.len().saturating_sub(1));
    let mut start = idx;
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx;
    while end < chars.len() && is_ident_char(chars[end]) {
        end += 1;
    }
    if start == end {
        None
    } else {
        Some((chars[start..end].iter().collect(), start, end))
    }
}

fn prepare_rename(src: &str, line0: usize, char0: usize) -> Option<String> {
    let (ident, start, end) = word_range_at(src, line0, char0)?;
    if is_keyword(&ident) {
        return None;
    }
    Some(format!(
        "{{\"range\":{{\"start\":{{\"line\":{line0},\"character\":{start}}},\"end\":{{\"line\":{line0},\"character\":{end}}}}},\"placeholder\":\"{}\"}}",
        escape_json(&ident)
    ))
}

fn collect_ident_edits(src: &str, ident: &str, new_name: &str) -> Vec<String> {
    let mut edits = Vec::new();
    if let Ok(tokens) = ind_syntax::lexer::lex(src) {
        for tok in tokens {
            if let ind_syntax::lexer::TokenKind::Ident(name) = tok.kind {
                if name == ident {
                    edits.push(format!(
                        "{{\"range\":{},\"newText\":\"{}\"}}",
                        format_lsp_range(tok.span),
                        escape_json(new_name)
                    ));
                }
            }
        }
    }
    edits
}

fn rename_across_workspace(
    docs: &HashMap<String, String>,
    workspace_root: Option<&std::path::Path>,
    src: &str,
    line0: usize,
    char0: usize,
    new_name: &str,
) -> Option<String> {
    if !is_valid_ident(new_name) {
        return None;
    }
    let ident = word_at(src, line0, char0)?;
    if is_keyword(&ident) {
        return None;
    }
    let mut changes: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for (uri, doc_src) in docs {
        let edits = collect_ident_edits(doc_src, &ident, new_name);
        if !edits.is_empty() {
            changes.insert(uri.clone(), edits);
        }
    }
    if let Some(root) = workspace_root {
        let mut files = Vec::new();
        collect_ind_files(root, &mut files);
        for file in files {
            let f_uri = format!("file://{}", file.display());
            if docs.contains_key(&f_uri) {
                continue;
            }
            if let Ok(f_src) = std::fs::read_to_string(&file) {
                let edits = collect_ident_edits(&f_src, &ident, new_name);
                if !edits.is_empty() {
                    changes.insert(f_uri, edits);
                }
            }
        }
    }
    let entries: Vec<String> = changes
        .into_iter()
        .map(|(uri, edits)| format!("\"{}\":[{}]", escape_json(&uri), edits.join(",")))
        .collect();
    Some(format!("{{\"changes\":{{{}}}}}", entries.join(",")))
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b_chars.len()).collect();
    let mut curr = vec![0; b_chars.len() + 1];
    for (i, ca) in a_chars.iter().enumerate() {
        curr[0] = i + 1;
        for (j, cb) in b_chars.iter().enumerate() {
            let cost = if ca == cb { 0 } else { 1 };
            curr[j + 1] = (curr[j] + 1).min(prev[j + 1] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b_chars.len()]
}

fn code_actions_for_doc(docs: &HashMap<String, String>, uri: &str, src: &str) -> String {
    let mut actions = Vec::new();
    if let Ok(prog) = ind_syntax::parse(src) {
        let formatted = ind_syntax::format_program(&prog);
        if formatted != src {
            let end_line = src.lines().count();
            let end_char = src.lines().last().map(|l| l.chars().count()).unwrap_or(0);
            actions.push(format!(
                "{{\"title\":\"Format document\",\"kind\":\"source.fixAll\",\"edit\":{{\"changes\":{{\"{}\":[{{\"range\":{{\"start\":{{\"line\":0,\"character\":0}},\"end\":{{\"line\":{end_line},\"character\":{end_char}}}}},\"newText\":\"{}\"}}]}}}}}}",
                escape_json(uri),
                escape_json(&formatted)
            ));
        }

        let mut candidates: Vec<String> = [
            "print",
            "len",
            "assert",
            "read_stdin",
            "read_file",
            "write_file",
            "append_file",
            "remove_file",
            "create_dir",
            "file_exists",
            "list_dir",
            "exec",
            "exit",
            "now_ms",
            "sleep_ms",
            "abs",
            "min",
            "max",
            "parse_int",
            "parse_float",
            "int_to_float",
            "float_to_int",
            "env_var",
            "json_get",
            "tcp_listen",
            "tcp_connect",
            "spawn",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        for doc_src in std::iter::once(src).chain(docs.values().map(String::as_str)) {
            if let Ok(p) = ind_syntax::parse(doc_src) {
                for item in &p.items {
                    match item {
                        Item::Fn(f) => candidates.push(f.name.clone()),
                        Item::Struct(s) => candidates.push(s.name.clone()),
                        Item::Enum(e) => candidates.push(e.name.clone()),
                        Item::Trait(t) => candidates.push(t.name.clone()),
                        _ => {}
                    }
                }
            }
        }

        for diag in ind_types::check(&prog) {
            if diag.code == "E0001" {
                if let Some(unknown) = diag.message.split('`').nth(1) {
                    if let Some(best) = candidates
                        .iter()
                        .filter(|c| *c != unknown)
                        .min_by_key(|c| levenshtein(unknown, c))
                        .filter(|c| levenshtein(unknown, c) <= 2)
                    {
                        actions.push(format!(
                            "{{\"title\":\"Replace `{}` with `{}`\",\"kind\":\"quickfix\",\"edit\":{{\"changes\":{{\"{}\":[{{\"range\":{},\"newText\":\"{}\"}}]}}}}}}",
                            escape_json(unknown),
                            escape_json(best),
                            escape_json(uri),
                            format_lsp_range(diag.span),
                            escape_json(best)
                        ));
                    }
                }
            }
        }
    }
    format!("[{}]", actions.join(","))
}

fn find_fn_signature_params(
    docs: &HashMap<String, String>,
    src: &str,
    callee: &str,
) -> Option<(String, Vec<String>)> {
    for doc_src in std::iter::once(src).chain(docs.values().map(String::as_str)) {
        if let Ok(prog) = ind_syntax::parse(doc_src) {
            for item in &prog.items {
                let f = match item {
                    Item::Fn(f) if f.name == callee => Some(f),
                    Item::Impl(imp) => imp.methods.iter().find(|m| m.name == callee),
                    _ => None,
                };
                if let Some(f) = f {
                    let params: Vec<String> = f
                        .params
                        .iter()
                        .map(|p| format!("{}: {}", p.name, format_type_expr(&p.ty)))
                        .collect();
                    let ret = f
                        .ret_type
                        .as_ref()
                        .map(|r| format!(": {}", format_type_expr(r)))
                        .unwrap_or_default();
                    let label = format!("fn {}({}){ret}", f.name, params.join(", "));
                    return Some((label, params));
                }
            }
        } else {
            for line in doc_src.lines() {
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix("fn ") {
                    let name: String = rest.chars().take_while(|c| is_ident_char(*c)).collect();
                    if name == callee {
                        if let Some(open) = rest.find('(') {
                            if let Some(close) = rest[open + 1..].find(')') {
                                let raw_params = &rest[open + 1..open + 1 + close];
                                let params: Vec<String> = raw_params
                                    .split(',')
                                    .map(|p| p.trim().to_string())
                                    .filter(|p| !p.is_empty())
                                    .collect();
                                let sig = trimmed.split('{').next().unwrap_or(trimmed).trim();
                                return Some((sig.to_string(), params));
                            }
                        }
                    }
                }
            }
        }
    }
    match callee {
        "print" => Some((
            "fn print(value: T)".to_string(),
            vec!["value: T".to_string()],
        )),
        "len" => Some((
            "fn len(x: Collection): Int".to_string(),
            vec!["x: Collection".to_string()],
        )),
        "assert" => Some((
            "fn assert(cond: Bool, msg?: String)".to_string(),
            vec!["cond: Bool".to_string(), "msg?: String".to_string()],
        )),
        "read_file" => Some((
            "fn read_file(path: String): Result<String, String>".to_string(),
            vec!["path: String".to_string()],
        )),
        "write_file" => Some((
            "fn write_file(path: String, content: String): Result<Unit, String>".to_string(),
            vec!["path: String".to_string(), "content: String".to_string()],
        )),
        "tcp_listen" => Some((
            "fn tcp_listen(addr: String): Result<TcpListener, String>".to_string(),
            vec!["addr: String".to_string()],
        )),
        "tcp_connect" => Some((
            "fn tcp_connect(addr: String): Result<TcpStream, String>".to_string(),
            vec!["addr: String".to_string()],
        )),
        "parse_int" => Some((
            "fn parse_int(s: String): Result<Int, String>".to_string(),
            vec!["s: String".to_string()],
        )),
        "json_get" => Some((
            "fn json_get(json: String, key: String): Result<String, String>".to_string(),
            vec!["json: String".to_string(), "key: String".to_string()],
        )),
        _ => None,
    }
}

fn signature_help_at(
    docs: &HashMap<String, String>,
    src: &str,
    line0: usize,
    char0: usize,
) -> Option<String> {
    let line_str = src.lines().nth(line0)?;
    let chars: Vec<char> = line_str.chars().collect();
    let mut i = char0.min(chars.len());
    let mut depth = 0usize;
    let mut commas = 0usize;
    let mut open_idx = None;
    while i > 0 {
        i -= 1;
        match chars[i] {
            ')' => depth += 1,
            '(' => {
                if depth == 0 {
                    open_idx = Some(i);
                    break;
                }
                depth -= 1;
            }
            ',' if depth == 0 => commas += 1,
            _ => {}
        }
    }
    let open = open_idx?;
    let mut end = open;
    while end > 0 && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    if start == end {
        return None;
    }
    let callee: String = chars[start..end].iter().collect();
    let (label, params) = find_fn_signature_params(docs, src, &callee)?;
    let active_param = if params.is_empty() {
        0
    } else {
        commas.min(params.len() - 1)
    };
    let param_json: Vec<String> = params
        .iter()
        .map(|p| format!("{{\"label\":\"{}\"}}", escape_json(p)))
        .collect();
    Some(format!(
        "{{\"signatures\":[{{\"label\":\"{}\",\"parameters\":[{}]}}],\"activeSignature\":0,\"activeParameter\":{active_param}}}",
        escape_json(&label),
        param_json.join(",")
    ))
}

fn semantic_tokens_full(src: &str) -> String {
    use ind_syntax::lexer::TokenKind;
    let Ok(tokens) = ind_syntax::lexer::lex(src) else {
        return "{\"data\":[]}".to_string();
    };
    let mut data: Vec<usize> = Vec::new();
    let mut prev_line = 0usize;
    let mut prev_col = 0usize;
    for (idx, tok) in tokens.iter().enumerate() {
        let tok_type = match &tok.kind {
            TokenKind::Fn
            | TokenKind::Let
            | TokenKind::Mut
            | TokenKind::If
            | TokenKind::Else
            | TokenKind::While
            | TokenKind::For
            | TokenKind::Loop
            | TokenKind::Break
            | TokenKind::Continue
            | TokenKind::Return
            | TokenKind::Defer
            | TokenKind::Import
            | TokenKind::Impl
            | TokenKind::Trait
            | TokenKind::Struct
            | TokenKind::Enum
            | TokenKind::Match
            | TokenKind::True
            | TokenKind::False
            | TokenKind::Of
            | TokenKind::In => Some(0usize),
            TokenKind::Ident(name) => {
                let next_is_lparen = tokens
                    .get(idx + 1)
                    .is_some_and(|t| matches!(t.kind, TokenKind::LParen));
                let prev_is_fn = idx > 0 && matches!(tokens[idx - 1].kind, TokenKind::Fn);
                if prev_is_fn || next_is_lparen {
                    Some(2)
                } else if name.chars().next().is_some_and(|c| c.is_uppercase()) {
                    Some(1)
                } else {
                    Some(3)
                }
            }
            TokenKind::Int(_) | TokenKind::Float(_) => Some(4),
            TokenKind::String(_) => Some(5),
            TokenKind::Eq
            | TokenKind::EqEq
            | TokenKind::BangEq
            | TokenKind::Lt
            | TokenKind::LtEq
            | TokenKind::Gt
            | TokenKind::GtEq
            | TokenKind::Plus
            | TokenKind::Minus
            | TokenKind::Star
            | TokenKind::Slash
            | TokenKind::Percent
            | TokenKind::Bang
            | TokenKind::AndAnd
            | TokenKind::OrOr
            | TokenKind::PipeGt
            | TokenKind::FatArrow => Some(7),
            _ => None,
        };
        let Some(tt) = tok_type else {
            continue;
        };
        if tok.span.start.line != tok.span.end.line {
            continue;
        }
        let line0 = tok.span.start.line.saturating_sub(1);
        let col0 = tok.span.start.col.saturating_sub(1);
        let len = tok.span.end.col.saturating_sub(tok.span.start.col);
        if len == 0 {
            continue;
        }
        let delta_line = line0.saturating_sub(prev_line);
        let delta_start = if delta_line == 0 {
            col0.saturating_sub(prev_col)
        } else {
            col0
        };
        data.extend([delta_line, delta_start, len, tt, 0]);
        prev_line = line0;
        prev_col = col0;
    }
    let nums: Vec<String> = data.into_iter().map(|n| n.to_string()).collect();
    format!("{{\"data\":[{}]}}", nums.join(","))
}

fn infer_hint_type(
    expr: &ind_syntax::ast::Expr,
    fn_rets: &HashMap<String, String>,
) -> Option<String> {
    use ind_syntax::ast::Expr;
    match expr {
        Expr::Int(_, _) => Some("Int".to_string()),
        Expr::Float(_, _) => Some("Float".to_string()),
        Expr::Bool(_, _) => Some("Bool".to_string()),
        Expr::String(_, _) => Some("String".to_string()),
        Expr::List(items, _) => {
            let elem = items
                .first()
                .and_then(|e| infer_hint_type(e, fn_rets))
                .unwrap_or_else(|| "_".to_string());
            Some(format!("List<{elem}>"))
        }
        Expr::StructLit { name, .. } => Some(name.clone()),
        Expr::Call { callee, .. } => {
            if let Expr::Ident(name, _) = callee.as_ref() {
                if let Some(r) = fn_rets.get(name) {
                    return Some(r.clone());
                }
                return match name.as_str() {
                    "read_file" | "read_stdin" | "json_get" => {
                        Some("Result<String, String>".to_string())
                    }
                    "parse_int" => Some("Result<Int, String>".to_string()),
                    "parse_float" => Some("Result<Float, String>".to_string()),
                    "tcp_listen" => Some("Result<TcpListener, String>".to_string()),
                    "tcp_connect" => Some("Result<TcpStream, String>".to_string()),
                    "env_var" => Some("Option<String>".to_string()),
                    "len" | "now_ms" | "abs" | "min" | "max" | "float_to_int" => {
                        Some("Int".to_string())
                    }
                    "int_to_float" => Some("Float".to_string()),
                    "file_exists" => Some("Bool".to_string()),
                    _ => None,
                };
            }
            None
        }
        _ => None,
    }
}

fn expr_start_pos(expr: &ind_syntax::ast::Expr) -> Option<(usize, usize)> {
    use ind_syntax::ast::Expr;
    let sp = match expr {
        Expr::Int(_, sp)
        | Expr::Float(_, sp)
        | Expr::Bool(_, sp)
        | Expr::String(_, sp)
        | Expr::Ident(_, sp)
        | Expr::List(_, sp) => *sp,
        Expr::Block(b) => b.span,
        Expr::StructLit { span, .. }
        | Expr::Call { span, .. }
        | Expr::Binary { span, .. }
        | Expr::Unary { span, .. }
        | Expr::Field { span, .. }
        | Expr::Index { span, .. }
        | Expr::Lambda { span, .. }
        | Expr::Try { span, .. }
        | Expr::If { span, .. }
        | Expr::Match { span, .. } => *span,
    };
    Some((
        sp.start.line.saturating_sub(1),
        sp.start.col.saturating_sub(1),
    ))
}

fn collect_stmt_hints(
    stmt: &ind_syntax::ast::Stmt,
    fn_rets: &HashMap<String, String>,
    fn_params: &HashMap<String, Vec<String>>,
    hints: &mut Vec<String>,
) {
    use ind_syntax::ast::Stmt;
    match stmt {
        Stmt::Let {
            name_span,
            ty: None,
            value,
            ..
        } => {
            if let Some(inferred) = infer_hint_type(value, fn_rets) {
                let line0 = name_span.end.line.saturating_sub(1);
                let col0 = name_span.end.col.saturating_sub(1);
                hints.push(format!(
                    "{{\"position\":{{\"line\":{line0},\"character\":{col0}}},\"label\":\": {}\",\"kind\":1}}",
                    escape_json(&inferred)
                ));
            }
            collect_expr_hints(value, fn_params, hints);
        }
        Stmt::Let { value, .. }
        | Stmt::LetStruct { value, .. }
        | Stmt::Assign { value, .. }
        | Stmt::Expr(value)
        | Stmt::Defer(value) => collect_expr_hints(value, fn_params, hints),
        Stmt::Return {
            value: Some(value), ..
        } => collect_expr_hints(value, fn_params, hints),
        Stmt::While { cond, body, .. } => {
            collect_expr_hints(cond, fn_params, hints);
            for s in &body.stmts {
                collect_stmt_hints(s, fn_rets, fn_params, hints);
            }
        }
        Stmt::For { body, .. } | Stmt::Loop { body, .. } => {
            for s in &body.stmts {
                collect_stmt_hints(s, fn_rets, fn_params, hints);
            }
        }
        _ => {}
    }
}

fn collect_expr_hints(
    expr: &ind_syntax::ast::Expr,
    fn_params: &HashMap<String, Vec<String>>,
    hints: &mut Vec<String>,
) {
    use ind_syntax::ast::Expr;
    if let Expr::Call { callee, args, .. } = expr {
        if let Expr::Ident(name, _) = callee.as_ref() {
            if args.len() >= 2 {
                if let Some(pnames) = fn_params.get(name) {
                    for (arg, pname) in args.iter().zip(pnames.iter()) {
                        if let Some((l0, c0)) = expr_start_pos(arg) {
                            hints.push(format!(
                                "{{\"position\":{{\"line\":{l0},\"character\":{c0}}},\"label\":\"{}: \",\"kind\":2}}",
                                escape_json(pname)
                            ));
                        }
                    }
                }
            }
        }
        for arg in args {
            collect_expr_hints(arg, fn_params, hints);
        }
    }
}

fn inlay_hints_for_doc(docs: &HashMap<String, String>, src: &str) -> String {
    let Ok(prog) = ind_syntax::parse(src) else {
        return "[]".to_string();
    };
    let mut fn_rets = HashMap::new();
    let mut fn_params: HashMap<String, Vec<String>> = HashMap::new();
    for doc_src in std::iter::once(src).chain(docs.values().map(String::as_str)) {
        if let Ok(p) = ind_syntax::parse(doc_src) {
            for item in &p.items {
                if let Item::Fn(f) = item {
                    if let Some(ret) = &f.ret_type {
                        fn_rets.insert(f.name.clone(), format_type_expr(ret));
                    }
                    fn_params.insert(
                        f.name.clone(),
                        f.params.iter().map(|pm| pm.name.clone()).collect(),
                    );
                }
            }
        }
    }
    let mut hints = Vec::new();
    for item in &prog.items {
        match item {
            Item::Fn(f) => {
                for stmt in &f.body.stmts {
                    collect_stmt_hints(stmt, &fn_rets, &fn_params, &mut hints);
                }
                if let Some(tail) = &f.body.tail {
                    collect_expr_hints(tail, &fn_params, &mut hints);
                }
            }
            Item::Impl(imp) => {
                for m in &imp.methods {
                    for stmt in &m.body.stmts {
                        collect_stmt_hints(stmt, &fn_rets, &fn_params, &mut hints);
                    }
                }
            }
            _ => {}
        }
    }
    format!("[{}]", hints.join(","))
}

fn folding_ranges_for_doc(src: &str) -> String {
    use ind_syntax::lexer::TokenKind;
    let mut ranges = Vec::new();
    if let Ok(tokens) = ind_syntax::lexer::lex(src) {
        let mut stack: Vec<usize> = Vec::new();
        for tok in tokens {
            match tok.kind {
                TokenKind::LBrace => stack.push(tok.span.start.line.saturating_sub(1)),
                TokenKind::RBrace => {
                    if let Some(start_line) = stack.pop() {
                        let end_line = tok.span.start.line.saturating_sub(1);
                        if end_line > start_line {
                            ranges.push(format!(
                                "{{\"startLine\":{start_line},\"endLine\":{end_line},\"kind\":\"region\"}}"
                            ));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut comment_start: Option<usize> = None;
    let mut last_comment = 0usize;
    for (idx, line) in src.lines().enumerate() {
        if line.trim_start().starts_with("//") {
            if comment_start.is_none() {
                comment_start = Some(idx);
            }
            last_comment = idx;
        } else if let Some(cs) = comment_start.take() {
            if last_comment > cs {
                ranges.push(format!(
                    "{{\"startLine\":{cs},\"endLine\":{last_comment},\"kind\":\"comment\"}}"
                ));
            }
        }
    }
    if let Some(cs) = comment_start {
        if last_comment > cs {
            ranges.push(format!(
                "{{\"startLine\":{cs},\"endLine\":{last_comment},\"kind\":\"comment\"}}"
            ));
        }
    }
    format!("[{}]", ranges.join(","))
}

fn document_highlights_at(src: &str, line0: usize, char0: usize) -> String {
    let Some(ident) = word_at(src, line0, char0) else {
        return "[]".to_string();
    };
    let mut highlights = Vec::new();
    if let Ok(tokens) = ind_syntax::lexer::lex(src) {
        for tok in tokens {
            if let ind_syntax::lexer::TokenKind::Ident(name) = tok.kind {
                if name == ident {
                    highlights.push(format!(
                        "{{\"range\":{},\"kind\":1}}",
                        format_lsp_range(tok.span)
                    ));
                }
            }
        }
    }
    format!("[{}]", highlights.join(","))
}

fn all_workspace_sources(
    docs: &HashMap<String, String>,
    workspace_root: Option<&std::path::Path>,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (uri, src) in docs {
        seen.insert(uri.clone());
        out.push((uri.clone(), src.clone()));
    }
    if let Some(root) = workspace_root {
        let mut files = Vec::new();
        collect_ind_files(root, &mut files);
        for file in files {
            let uri = format!("file://{}", file.display());
            if seen.contains(&uri) {
                continue;
            }
            if let Ok(src) = std::fs::read_to_string(&file) {
                out.push((uri, src));
            }
        }
    }
    out
}

fn format_call_hierarchy_item(uri: &str, f: &ind_syntax::ast::FnDef) -> String {
    format!(
        "{{\"name\":\"{}\",\"kind\":12,\"uri\":\"{}\",\"range\":{},\"selectionRange\":{}}}",
        escape_json(&f.name),
        escape_json(uri),
        format_lsp_range(f.span),
        format_lsp_range(f.name_span)
    )
}

fn prepare_call_hierarchy(
    docs: &HashMap<String, String>,
    workspace_root: Option<&std::path::Path>,
    _uri: &str,
    src: &str,
    line0: usize,
    char0: usize,
) -> Option<String> {
    let ident = word_at(src, line0, char0)?;
    for (u, s) in all_workspace_sources(docs, workspace_root) {
        if let Ok(prog) = ind_syntax::parse(&s) {
            for item in &prog.items {
                let found = match item {
                    Item::Fn(f) if f.name == ident => Some(f),
                    Item::Impl(imp) => imp.methods.iter().find(|m| m.name == ident),
                    _ => None,
                };
                if let Some(f) = found {
                    return Some(format!("[{}]", format_call_hierarchy_item(&u, f)));
                }
            }
        }
    }
    None
}

fn collect_calls_in_block(block: &ind_syntax::ast::Block, out: &mut Vec<(String, Span)>) {
    for stmt in &block.stmts {
        collect_calls_in_stmt(stmt, out);
    }
    if let Some(tail) = &block.tail {
        collect_calls_in_expr(tail, out);
    }
}

fn collect_calls_in_stmt(stmt: &ind_syntax::ast::Stmt, out: &mut Vec<(String, Span)>) {
    use ind_syntax::ast::Stmt;
    match stmt {
        Stmt::Let { value, .. }
        | Stmt::LetStruct { value, .. }
        | Stmt::Assign { value, .. }
        | Stmt::Expr(value)
        | Stmt::Defer(value) => collect_calls_in_expr(value, out),
        Stmt::Return {
            value: Some(value), ..
        } => collect_calls_in_expr(value, out),
        Stmt::While { cond, body, .. } => {
            collect_calls_in_expr(cond, out);
            collect_calls_in_block(body, out);
        }
        Stmt::For { body, .. } | Stmt::Loop { body, .. } => collect_calls_in_block(body, out),
        _ => {}
    }
}

fn collect_calls_in_expr(expr: &ind_syntax::ast::Expr, out: &mut Vec<(String, Span)>) {
    use ind_syntax::ast::Expr;
    match expr {
        Expr::Call { callee, args, .. } => {
            if let Expr::Ident(name, sp) = callee.as_ref() {
                out.push((name.clone(), *sp));
            } else {
                collect_calls_in_expr(callee, out);
            }
            for arg in args {
                collect_calls_in_expr(arg, out);
            }
        }
        Expr::Binary { left, right, .. } => {
            collect_calls_in_expr(left, out);
            collect_calls_in_expr(right, out);
        }
        Expr::Unary { expr: inner, .. }
        | Expr::Try { expr: inner, .. }
        | Expr::Field { base: inner, .. } => collect_calls_in_expr(inner, out),
        Expr::Index { base, index, .. } => {
            collect_calls_in_expr(base, out);
            collect_calls_in_expr(index, out);
        }
        Expr::Block(b) => collect_calls_in_block(b, out),
        Expr::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            collect_calls_in_expr(cond, out);
            collect_calls_in_block(then_branch, out);
            if let Some(eb) = else_branch {
                collect_calls_in_expr(eb, out);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            collect_calls_in_expr(scrutinee, out);
            for arm in arms {
                collect_calls_in_expr(&arm.body, out);
            }
        }
        Expr::List(items, _) => {
            for it in items {
                collect_calls_in_expr(it, out);
            }
        }
        Expr::Lambda { body, .. } => collect_calls_in_expr(body, out),
        _ => {}
    }
}

fn incoming_calls(
    docs: &HashMap<String, String>,
    workspace_root: Option<&std::path::Path>,
    target: &str,
) -> String {
    let mut entries = Vec::new();
    for (uri, src) in all_workspace_sources(docs, workspace_root) {
        if let Ok(prog) = ind_syntax::parse(&src) {
            for item in &prog.items {
                let fns: Vec<&ind_syntax::ast::FnDef> = match item {
                    Item::Fn(f) => vec![f],
                    Item::Impl(imp) => imp.methods.iter().collect(),
                    _ => Vec::new(),
                };
                for f in fns {
                    let mut calls = Vec::new();
                    collect_calls_in_block(&f.body, &mut calls);
                    let matching: Vec<String> = calls
                        .into_iter()
                        .filter(|(n, _)| n == target)
                        .map(|(_, sp)| format_lsp_range(sp))
                        .collect();
                    if !matching.is_empty() {
                        entries.push(format!(
                            "{{\"from\":{},\"fromRanges\":[{}]}}",
                            format_call_hierarchy_item(&uri, f),
                            matching.join(",")
                        ));
                    }
                }
            }
        }
    }
    format!("[{}]", entries.join(","))
}

fn outgoing_calls(
    docs: &HashMap<String, String>,
    workspace_root: Option<&std::path::Path>,
    caller: &str,
) -> String {
    let sources = all_workspace_sources(docs, workspace_root);
    let mut fn_defs: HashMap<String, (String, ind_syntax::ast::FnDef)> = HashMap::new();
    for (uri, src) in &sources {
        if let Ok(prog) = ind_syntax::parse(src) {
            for item in prog.items {
                match item {
                    Item::Fn(f) => {
                        fn_defs.insert(f.name.clone(), (uri.clone(), f));
                    }
                    Item::Impl(imp) => {
                        for m in imp.methods {
                            fn_defs.insert(m.name.clone(), (uri.clone(), m));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let Some((_, caller_fn)) = fn_defs.get(caller) else {
        return "[]".to_string();
    };
    let mut calls = Vec::new();
    collect_calls_in_block(&caller_fn.body, &mut calls);
    let mut grouped: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for (callee, sp) in calls {
        if fn_defs.contains_key(&callee) {
            grouped
                .entry(callee)
                .or_default()
                .push(format_lsp_range(sp));
        }
    }
    let entries: Vec<String> = grouped
        .into_iter()
        .filter_map(|(callee, ranges)| {
            fn_defs.get(&callee).map(|(uri, f)| {
                format!(
                    "{{\"to\":{},\"fromRanges\":[{}]}}",
                    format_call_hierarchy_item(uri, f),
                    ranges.join(",")
                )
            })
        })
        .collect();
    format!("[{}]", entries.join(","))
}

fn span_contains(sp: Span, line1: usize, col1: usize) -> bool {
    let after_start = line1 > sp.start.line || (line1 == sp.start.line && col1 >= sp.start.col);
    let before_end = line1 < sp.end.line || (line1 == sp.end.line && col1 <= sp.end.col);
    after_start && before_end
}

fn selection_ranges_at(src: &str, line0: usize, char0: usize) -> String {
    use ind_syntax::lexer::TokenKind;
    let line1 = line0 + 1;
    let col1 = char0 + 1;
    let mut candidates: Vec<(usize, usize, usize, usize)> = Vec::new();

    if let Some((_, start, end)) = word_range_at(src, line0, char0) {
        candidates.push((line0, start, line0, end));
    }
    if let Some(line_str) = src.lines().nth(line0) {
        let len = line_str.chars().count();
        if len > 0 {
            candidates.push((line0, 0, line0, len));
        }
    }
    if let Ok(tokens) = ind_syntax::lexer::lex(src) {
        let mut stack: Vec<Span> = Vec::new();
        for tok in tokens {
            match tok.kind {
                TokenKind::LBrace => stack.push(tok.span),
                TokenKind::RBrace => {
                    if let Some(open_sp) = stack.pop() {
                        let block_sp = Span::new(open_sp.start, tok.span.end);
                        if span_contains(block_sp, line1, col1) {
                            candidates.push((
                                block_sp.start.line.saturating_sub(1),
                                block_sp.start.col.saturating_sub(1),
                                block_sp.end.line.saturating_sub(1),
                                block_sp.end.col.saturating_sub(1),
                            ));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if let Ok(prog) = ind_syntax::parse(src) {
        for item in &prog.items {
            let sp = match item {
                Item::Fn(f) => f.span,
                Item::Struct(s) => s.span,
                Item::Enum(e) => e.span,
                Item::Trait(t) => t.span,
                Item::Impl(i) => i.span,
                Item::Import(i) => i.span,
            };
            if span_contains(sp, line1, col1) {
                candidates.push((
                    sp.start.line.saturating_sub(1),
                    sp.start.col.saturating_sub(1),
                    sp.end.line.saturating_sub(1),
                    sp.end.col.saturating_sub(1),
                ));
            }
        }
    }
    let last_line = src.lines().count().saturating_sub(1);
    let last_col = src.lines().last().map(|l| l.chars().count()).unwrap_or(0);
    candidates.push((0, 0, last_line, last_col));

    candidates.sort_by_key(|&(sl, sc, el, ec)| (el.saturating_sub(sl), ec.saturating_sub(sc)));
    candidates.dedup();

    let mut current: Option<String> = None;
    for (sl, sc, el, ec) in candidates.into_iter().rev() {
        let range = format!(
            "{{\"start\":{{\"line\":{sl},\"character\":{sc}}},\"end\":{{\"line\":{el},\"character\":{ec}}}}}"
        );
        current = Some(match current {
            Some(parent) => format!("{{\"range\":{range},\"parent\":{parent}}}"),
            None => format!("{{\"range\":{range}}}"),
        });
    }
    match current {
        Some(node) => format!("[{node}]"),
        None => "[]".to_string(),
    }
}

fn code_lenses_for_doc(uri: &str, src: &str) -> String {
    let Ok(prog) = ind_syntax::parse(src) else {
        return "[]".to_string();
    };
    let mut lenses = Vec::new();
    for item in &prog.items {
        if let Item::Fn(f) = item {
            if f.is_test {
                lenses.push(format!(
                    "{{\"range\":{},\"command\":{{\"title\":\"▶ Run test\",\"command\":\"indra.runTest\",\"arguments\":[\"{}\",\"{}\"]}}}}",
                    format_lsp_range(f.name_span),
                    escape_json(uri),
                    escape_json(&f.name)
                ));
            } else if f.name == "main" {
                lenses.push(format!(
                    "{{\"range\":{},\"command\":{{\"title\":\"▶ Run\",\"command\":\"indra.runMain\",\"arguments\":[\"{}\"]}}}}",
                    format_lsp_range(f.name_span),
                    escape_json(uri)
                ));
            }
        }
    }
    format!("[{}]", lenses.join(","))
}

fn named_type_from_expr(ty: &ind_syntax::ast::TypeExpr) -> Option<String> {
    match ty {
        ind_syntax::ast::TypeExpr::Named { name, args, .. } => {
            if matches!(
                name.as_str(),
                "Option" | "Result" | "List" | "Task" | "Channel"
            ) {
                args.first().and_then(named_type_from_expr)
            } else {
                Some(name.clone())
            }
        }
        _ => None,
    }
}

fn infer_var_type_in_block(
    block: &ind_syntax::ast::Block,
    ident: &str,
    fn_rets: &HashMap<String, String>,
) -> Option<String> {
    use ind_syntax::ast::{Expr, Stmt};
    for stmt in &block.stmts {
        if let Stmt::Let {
            name, ty, value, ..
        } = stmt
        {
            if name == ident {
                if let Some(texpr) = ty {
                    if let Some(tname) = named_type_from_expr(texpr) {
                        return Some(tname);
                    }
                }
                match value {
                    Expr::StructLit { name: sname, .. } => return Some(sname.clone()),
                    Expr::Call { callee, .. } => {
                        if let Expr::Ident(cname, _) = callee.as_ref() {
                            if let Some(ret) = fn_rets.get(cname) {
                                return Some(ret.clone());
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    None
}

fn type_definition_at(
    docs: &HashMap<String, String>,
    workspace_root: Option<&std::path::Path>,
    src: &str,
    line0: usize,
    char0: usize,
) -> Option<String> {
    let ident = word_at(src, line0, char0)?;
    let sources = all_workspace_sources(docs, workspace_root);
    let mut fn_rets = HashMap::new();
    for (_, s) in &sources {
        if let Ok(prog) = ind_syntax::parse(s) {
            for item in &prog.items {
                if let Item::Fn(f) = item {
                    if let Some(ret) = &f.ret_type {
                        if let Some(tname) = named_type_from_expr(ret) {
                            fn_rets.insert(f.name.clone(), tname);
                        }
                    }
                }
            }
        }
    }

    let mut target_type = None;
    if let Ok(prog) = ind_syntax::parse(src) {
        for item in &prog.items {
            match item {
                Item::Fn(f) => {
                    for p in &f.params {
                        if p.name == ident {
                            target_type = named_type_from_expr(&p.ty);
                        }
                    }
                    if target_type.is_none() {
                        target_type = infer_var_type_in_block(&f.body, &ident, &fn_rets);
                    }
                }
                Item::Struct(s) => {
                    for field in &s.fields {
                        if field.name == ident {
                            target_type = named_type_from_expr(&field.ty);
                        }
                    }
                }
                Item::Impl(imp) => {
                    for m in &imp.methods {
                        for p in &m.params {
                            if p.name == ident {
                                target_type = named_type_from_expr(&p.ty);
                            }
                        }
                        if target_type.is_none() {
                            target_type = infer_var_type_in_block(&m.body, &ident, &fn_rets);
                        }
                    }
                }
                _ => {}
            }
            if target_type.is_some() {
                break;
            }
        }
    }
    let type_name = target_type.unwrap_or(ident);
    for (u, s) in sources {
        if let Ok(prog) = ind_syntax::parse(&s) {
            for item in &prog.items {
                let sp = match item {
                    Item::Struct(st) if st.name == type_name => Some(st.span),
                    Item::Enum(en) if en.name == type_name => Some(en.span),
                    Item::Trait(tr) if tr.name == type_name => Some(tr.span),
                    _ => None,
                };
                if let Some(span) = sp {
                    return Some(format!(
                        "{{\"uri\":\"{}\",\"range\":{}}}",
                        escape_json(&u),
                        format_lsp_range(span)
                    ));
                }
            }
        }
    }
    None
}

fn implementations_at(
    docs: &HashMap<String, String>,
    workspace_root: Option<&std::path::Path>,
    src: &str,
    line0: usize,
    char0: usize,
) -> String {
    let Some(ident) = word_at(src, line0, char0) else {
        return "[]".to_string();
    };
    let mut locs = Vec::new();
    for (u, s) in all_workspace_sources(docs, workspace_root) {
        if let Ok(prog) = ind_syntax::parse(&s) {
            for item in &prog.items {
                if let Item::Impl(imp) = item {
                    if imp.trait_name.as_deref() == Some(ident.as_str()) || imp.target == ident {
                        locs.push(format!(
                            "{{\"uri\":\"{}\",\"range\":{}}}",
                            escape_json(&u),
                            format_lsp_range(imp.span)
                        ));
                    } else {
                        for m in &imp.methods {
                            if m.name == ident {
                                locs.push(format!(
                                    "{{\"uri\":\"{}\",\"range\":{}}}",
                                    escape_json(&u),
                                    format_lsp_range(m.name_span)
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    format!("[{}]", locs.join(","))
}

fn document_links_for_doc(uri: &str, src: &str) -> String {
    let Some(cur_path) = uri_to_path(uri) else {
        return "[]".to_string();
    };
    let Some(cur_dir) = cur_path.parent() else {
        return "[]".to_string();
    };
    let Ok(prog) = ind_syntax::parse(src) else {
        return "[]".to_string();
    };
    let manifest_info = ind_syntax::manifest::Manifest::find_for_file(&cur_path);
    let mut links = Vec::new();
    for item in &prog.items {
        if let Item::Import(imp) = item {
            let rel_name = if imp.path.ends_with(".ind") {
                imp.path.clone()
            } else {
                format!("{}.ind", imp.path)
            };
            let rel_path = cur_dir.join(&rel_name);
            let target = if rel_path.is_file() {
                Some(rel_path)
            } else if let Some((m_dir, m)) = &manifest_info {
                m.resolve_import(m_dir, &imp.path).ok().flatten()
            } else {
                None
            };
            if let Some(path) = target {
                let target_uri = format!("file://{}", path.display());
                links.push(format!(
                    "{{\"range\":{},\"target\":\"{}\",\"tooltip\":\"Open {}\"}}",
                    format_lsp_range(imp.span),
                    escape_json(&target_uri),
                    escape_json(&imp.path)
                ));
            }
        }
    }
    format!("[{}]", links.join(","))
}

fn uri_to_path(uri: &str) -> Option<std::path::PathBuf> {
    uri.strip_prefix("file://").map(std::path::PathBuf::from)
}

fn format_lsp_range(sp: Span) -> String {
    let sl = sp.start.line.saturating_sub(1);
    let sc = sp.start.col.saturating_sub(1);
    let el = sp.end.line.saturating_sub(1);
    let ec = sp.end.col.saturating_sub(1);
    format!(
        "{{\"start\":{{\"line\":{sl},\"character\":{sc}}},\"end\":{{\"line\":{el},\"character\":{ec}}}}}"
    )
}

fn symbol_entries_for_src(uri: &str, src: &str, query_lower: &str) -> Vec<String> {
    let Ok(prog) = ind_syntax::parse(src) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in &prog.items {
        let mut push_sym = |name: &str, kind: u32, sp: Span| {
            if query_lower.is_empty() || name.to_lowercase().contains(query_lower) {
                out.push(format!(
                    "{{\"name\":\"{}\",\"kind\":{kind},\"location\":{{\"uri\":\"{}\",\"range\":{}}}}}",
                    escape_json(name),
                    escape_json(uri),
                    format_lsp_range(sp)
                ));
            }
        };
        match item {
            Item::Fn(f) => push_sym(&f.name, 12, f.name_span),
            Item::Struct(s) => push_sym(&s.name, 23, s.span),
            Item::Enum(e) => push_sym(&e.name, 10, e.span),
            Item::Trait(t) => push_sym(&t.name, 11, t.span),
            Item::Impl(imp) => {
                for m in &imp.methods {
                    let full = format!("{}.{}", imp.target, m.name);
                    push_sym(&full, 6, m.name_span);
                }
            }
            Item::Import(_) => {}
        }
    }
    out
}

fn collect_document_symbols(uri: &str, src: &str) -> String {
    format!("[{}]", symbol_entries_for_src(uri, src, "").join(","))
}

fn collect_ind_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if name.starts_with('.') || name == "target" {
            continue;
        }
        if path.is_dir() {
            collect_ind_files(&path, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("ind") {
            out.push(path);
        }
    }
}

fn collect_workspace_symbols(
    docs: &HashMap<String, String>,
    workspace_root: Option<&std::path::Path>,
    query: &str,
) -> String {
    let q = query.to_lowercase();
    let mut entries = Vec::new();
    let mut seen_uris = std::collections::HashSet::new();
    for (uri, src) in docs {
        seen_uris.insert(uri.clone());
        entries.extend(symbol_entries_for_src(uri, src, &q));
    }
    if let Some(root) = workspace_root {
        let mut files = Vec::new();
        collect_ind_files(root, &mut files);
        for file in files {
            let uri = format!("file://{}", file.display());
            if seen_uris.contains(&uri) {
                continue;
            }
            if let Ok(src) = std::fs::read_to_string(&file) {
                entries.extend(symbol_entries_for_src(&uri, &src, &q));
            }
        }
    }
    format!("[{}]", entries.join(","))
}

fn word_at(src: &str, line0: usize, char0: usize) -> Option<String> {
    let target_line = src.lines().nth(line0)?;
    let chars: Vec<char> = target_line.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let idx = char0.min(chars.len().saturating_sub(1));
    let mut start = idx;
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx;
    while end < chars.len() && is_ident_char(chars[end]) {
        end += 1;
    }
    if start == end {
        None
    } else {
        Some(chars[start..end].iter().collect())
    }
}

fn format_type_expr(ty: &ind_syntax::ast::TypeExpr) -> String {
    match ty {
        ind_syntax::ast::TypeExpr::Named {
            name: n,
            args,
            span: _,
        } => {
            if args.is_empty() {
                n.clone()
            } else {
                let inner: Vec<String> = args.iter().map(format_type_expr).collect();
                format!("{n}<{}>", inner.join(", "))
            }
        }
        ind_syntax::ast::TypeExpr::Fn {
            params,
            ret,
            span: _,
        } => {
            let ps: Vec<String> = params.iter().map(format_type_expr).collect();
            format!("fn({}): {}", ps.join(", "), format_type_expr(ret))
        }
        ind_syntax::ast::TypeExpr::Unit(_) => "()".to_string(),
    }
}

fn leading_doc_comments(src: &str, line1: usize) -> String {
    let lines: Vec<&str> = src.lines().collect();
    let mut idx = line1.saturating_sub(1);
    let mut docs = Vec::new();
    while idx > 0 {
        idx -= 1;
        let trimmed = lines[idx].trim();
        if let Some(doc) = trimmed.strip_prefix("///") {
            docs.push(doc.trim().to_string());
        } else if let Some(ann) = trimmed.strip_prefix("//@") {
            docs.push(format!("`@{}`", ann.trim()));
        } else {
            break;
        }
    }
    docs.reverse();
    docs.join("\n")
}

fn item_signature_in_src(src: &str, ident: &str) -> Option<String> {
    let prog = ind_syntax::parse(src).ok()?;
    for item in &prog.items {
        match item {
            Item::Fn(f) if f.name == ident => {
                let params: Vec<String> = f
                    .params
                    .iter()
                    .map(|p| format!("{}: {}", p.name, format_type_expr(&p.ty)))
                    .collect();
                let ret = f
                    .ret_type
                    .as_ref()
                    .map(|r| format!(": {}", format_type_expr(r)))
                    .unwrap_or_default();
                let sig = format!("fn {}({}){ret}", f.name, params.join(", "));
                let doc = leading_doc_comments(src, f.span.start.line);
                return Some(if doc.is_empty() {
                    format!("```indra\n{sig}\n```")
                } else {
                    format!("```indra\n{sig}\n```\n\n{doc}")
                });
            }
            Item::Struct(s) if s.name == ident => {
                let fields: Vec<String> = s
                    .fields
                    .iter()
                    .map(|f| format!("{}: {}", f.name, format_type_expr(&f.ty)))
                    .collect();
                let sig = format!("struct {} {{ {} }}", s.name, fields.join(", "));
                let doc = leading_doc_comments(src, s.span.start.line);
                return Some(if doc.is_empty() {
                    format!("```indra\n{sig}\n```")
                } else {
                    format!("```indra\n{sig}\n```\n\n{doc}")
                });
            }
            Item::Enum(e) if e.name == ident => {
                let vars: Vec<String> = e.variants.iter().map(|v| v.name.clone()).collect();
                return Some(format!(
                    "```indra\nenum {} {{ {} }}\n```",
                    e.name,
                    vars.join(", ")
                ));
            }
            Item::Trait(t) if t.name == ident => {
                return Some(format!("```indra\ntrait {}\n```", t.name));
            }
            _ => {}
        }
    }
    None
}

fn builtin_hover(ident: &str) -> Option<&'static str> {
    match ident {
        "print" => Some("```indra\nfn print(value: T)\n```\nPrint a value followed by a newline."),
        "len" => Some("```indra\nfn len(x: String | List<T> | Map<K, V> | Set<T>): Int\n```"),
        "assert" => Some("```indra\nfn assert(cond: Bool, msg?: String)\n```"),
        "read_file" => Some("```indra\nfn read_file(path: String): Result<String, String>\n```"),
        "write_file" => Some(
            "```indra\nfn write_file(path: String, content: String): Result<Unit, String>\n```",
        ),
        "tcp_listen" => {
            Some("```indra\nfn tcp_listen(addr: String): Result<TcpListener, String>\n```")
        }
        "tcp_connect" => {
            Some("```indra\nfn tcp_connect(addr: String): Result<TcpStream, String>\n```")
        }
        "spawn" => Some("```indra\nfn spawn(f: fn(): T): Task<T>\n```"),
        "parse_int" => Some("```indra\nfn parse_int(s: String): Result<Int, String>\n```"),
        "parse_float" => Some("```indra\nfn parse_float(s: String): Result<Float, String>\n```"),
        "env_var" => Some("```indra\nfn env_var(name: String): Option<String>\n```"),
        "json_get" => {
            Some("```indra\nfn json_get(json: String, key: String): Result<String, String>\n```")
        }
        _ => None,
    }
}

fn hover_at(
    docs: &HashMap<String, String>,
    src: &str,
    line0: usize,
    char0: usize,
) -> Option<String> {
    let ident = word_at(src, line0, char0)?;
    let markdown = item_signature_in_src(src, &ident)
        .or_else(|| docs.values().find_map(|d| item_signature_in_src(d, &ident)))
        .or_else(|| line_fallback_signature(src, &ident))
        .or_else(|| builtin_hover(&ident).map(str::to_string))?;
    Some(format!(
        "{{\"contents\":{{\"kind\":\"markdown\",\"value\":\"{}\"}}}}",
        escape_json(&markdown)
    ))
}

fn line_fallback_signature(src: &str, ident: &str) -> Option<String> {
    for (idx, line) in src.lines().enumerate() {
        let trimmed = line.trim();
        for kw in ["fn ", "struct ", "enum ", "trait "] {
            if let Some(rest) = trimmed.strip_prefix(kw) {
                let name: String = rest.chars().take_while(|c| is_ident_char(*c)).collect();
                if name == ident {
                    let sig = trimmed.split('{').next().unwrap_or(trimmed).trim();
                    let doc = leading_doc_comments(src, idx + 1);
                    return Some(if doc.is_empty() {
                        format!("```indra\n{sig}\n```")
                    } else {
                        format!("```indra\n{sig}\n```\n\n{doc}")
                    });
                }
            }
        }
    }
    None
}

fn complete_at(docs: &HashMap<String, String>, src: &str, line0: usize, char0: usize) -> String {
    let line_str = src.lines().nth(line0).unwrap_or("");
    let chars: Vec<char> = line_str.chars().collect();
    let cursor = char0.min(chars.len());
    let mut start = cursor;
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    let prefix: String = chars[start..cursor].iter().collect();
    let is_dot = start > 0 && chars[start - 1] == '.';

    let mut items: Vec<(String, u32, String)> = Vec::new();
    let mut seen = std::collections::HashSet::new();

    if is_dot {
        for m in [
            "len",
            "push",
            "map",
            "filter",
            "fold",
            "any",
            "all",
            "find",
            "join",
            "reverse",
            "sort",
            "slice",
            "trim",
            "split",
            "lines",
            "contains",
            "starts_with",
            "ends_with",
            "replace",
            "to_upper",
            "to_lower",
            "chars",
            "substring",
            "index_of",
            "repeat",
            "is_some",
            "is_none",
            "is_ok",
            "is_err",
            "unwrap_or",
            "and_then",
            "set",
            "get",
            "keys",
            "insert",
            "remove",
            "to_list",
            "send",
            "recv",
            "accept",
            "port",
            "read",
            "write",
            "close",
            "new",
        ] {
            if m.starts_with(&prefix) && seen.insert(m.to_string()) {
                items.push((m.to_string(), 2, "method".to_string()));
            }
        }
    } else {
        for doc_src in std::iter::once(src).chain(docs.values().map(String::as_str)) {
            if let Ok(prog) = ind_syntax::parse(doc_src) {
                for item in &prog.items {
                    let entry = match item {
                        Item::Fn(f) => Some((f.name.clone(), 3, "fn".to_string())),
                        Item::Struct(s) => Some((s.name.clone(), 22, "struct".to_string())),
                        Item::Enum(e) => Some((e.name.clone(), 13, "enum".to_string())),
                        Item::Trait(t) => Some((t.name.clone(), 8, "trait".to_string())),
                        _ => None,
                    };
                    if let Some((name, kind, detail)) = entry {
                        if name.starts_with(&prefix) && seen.insert(name.clone()) {
                            items.push((name, kind, detail));
                        }
                    }
                }
            } else {
                for line in doc_src.lines() {
                    let trimmed = line.trim();
                    for (kw, kind, detail) in [
                        ("fn ", 3u32, "fn"),
                        ("struct ", 22, "struct"),
                        ("enum ", 13, "enum"),
                        ("trait ", 8, "trait"),
                    ] {
                        if let Some(rest) = trimmed.strip_prefix(kw) {
                            let name: String =
                                rest.chars().take_while(|c| is_ident_char(*c)).collect();
                            if !name.is_empty()
                                && name.starts_with(&prefix)
                                && seen.insert(name.clone())
                            {
                                items.push((name, kind, detail.to_string()));
                            }
                        }
                    }
                }
            }
        }
        for b in [
            "print",
            "len",
            "assert",
            "read_stdin",
            "read_file",
            "write_file",
            "append_file",
            "remove_file",
            "create_dir",
            "file_exists",
            "list_dir",
            "exec",
            "exit",
            "now_ms",
            "sleep_ms",
            "abs",
            "min",
            "max",
            "parse_int",
            "parse_float",
            "int_to_float",
            "float_to_int",
            "env_var",
            "json_get",
            "tcp_listen",
            "tcp_connect",
            "spawn",
            "Map",
            "Set",
            "Channel",
            "Option",
            "Result",
            "Some",
            "None",
            "Ok",
            "Err",
        ] {
            if b.starts_with(&prefix) && seen.insert(b.to_string()) {
                items.push((b.to_string(), 3, "builtin".to_string()));
            }
        }
        for kw in [
            "fn", "let", "mut", "if", "else", "match", "while", "for", "loop", "break", "continue",
            "return", "struct", "enum", "trait", "impl", "import", "defer",
        ] {
            if kw.starts_with(&prefix) && seen.insert(kw.to_string()) {
                items.push((kw.to_string(), 14, "keyword".to_string()));
            }
        }
    }

    let json_items: Vec<String> = items
        .into_iter()
        .map(|(label, kind, detail)| {
            format!(
                "{{\"label\":\"{}\",\"kind\":{kind},\"detail\":\"{}\"}}",
                escape_json(&label),
                escape_json(&detail)
            )
        })
        .collect();
    format!("[{}]", json_items.join(","))
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn collect_lsp_diagnostics(src: &str) -> Vec<String> {
    match ind_syntax::parse(src) {
        Ok(prog) => ind_types::check(&prog)
            .into_iter()
            .map(|d| format_lsp_diag(&d.code, &d.message, d.span))
            .collect(),
        Err(e) => vec![format_lsp_diag("E0000", &e.message, e.span)],
    }
}

fn format_lsp_diag(code: &str, message: &str, span: Span) -> String {
    let sl = span.start.line.saturating_sub(1);
    let sc = span.start.col.saturating_sub(1);
    let el = span.end.line.saturating_sub(1);
    let ec = span.end.col.saturating_sub(1);
    format!(
        "{{\"range\":{{\"start\":{{\"line\":{sl},\"character\":{sc}}},\"end\":{{\"line\":{el},\"character\":{ec}}}}},\"severity\":1,\"code\":\"{}\",\"source\":\"indra\",\"message\":\"{}\"}}",
        escape_json(code),
        escape_json(message)
    )
}

fn read_message<R: BufRead>(reader: &mut R) -> io::Result<Option<String>> {
    let mut content_len: Option<usize> = None;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
            content_len = rest.trim().parse::<usize>().ok();
        }
    }
    let Some(len) = content_len else {
        return Ok(None);
    };
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

fn write_message<W: Write>(writer: &mut W, body: &str) -> io::Result<()> {
    write!(writer, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
    writer.flush()
}

fn extract_json_usize(json: &str, key: &str) -> Option<usize> {
    let needle = format!("\"{key}\"");
    let idx = json.find(&needle)?;
    let after_key = &json[idx + needle.len()..];
    let colon = after_key.find(':')?;
    let rest = after_key[colon + 1..].trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<usize>().ok()
}

fn extract_json_str(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let idx = json.find(&needle)?;
    let after_key = &json[idx + needle.len()..];
    let colon = after_key.find(':')?;
    let after_colon = after_key[colon + 1..].trim_start();
    if !after_colon.starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut chars = after_colon[1..].chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                other => out.push(other),
            },
            other => out.push(other),
        }
    }
    None
}

fn extract_json_id(json: &str) -> Option<String> {
    let needle = "\"id\"";
    let idx = json.find(needle)?;
    let after_key = &json[idx + needle.len()..];
    let colon = after_key.find(':')?;
    let rest = after_key[colon + 1..].trim_start();
    if let Some(after_quote) = rest.strip_prefix('"') {
        let mut s = String::from("\"");
        for c in after_quote.chars() {
            s.push(c);
            if c == '"' {
                return Some(s);
            }
        }
        None
    } else {
        let num: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '-')
            .collect();
        if num.is_empty() {
            None
        } else {
            Some(num)
        }
    }
}

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::serve;
    use std::io::Cursor;

    fn frame(body: &str) -> String {
        format!("Content-Length: {}\r\n\r\n{}", body.len(), body)
    }

    #[test]
    fn lsp_initialize_and_publish_diagnostics() {
        let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
        let open = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///bad.ind","text":"fn main() { print(unknown_var) }"}}}"#;
        let shutdown = r#"{"jsonrpc":"2.0","id":2,"method":"shutdown"}"#;
        let exit = r#"{"jsonrpc":"2.0","method":"exit"}"#;
        let input = format!(
            "{}{}{}{}",
            frame(init),
            frame(open),
            frame(shutdown),
            frame(exit)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("\"textDocumentSync\":1"));
        assert!(text.contains("textDocument/publishDiagnostics"));
        assert!(text.contains("E0001"));
    }

    #[test]
    fn lsp_formatting_and_definition() {
        let open = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///ok.ind","text":"fn helper(): Int { 1 }\nfn main() { print(helper()) }"}}}"#;
        let fmt_req = r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/formatting","params":{"textDocument":{"uri":"file:///ok.ind"}}}"#;
        let def_req = r#"{"jsonrpc":"2.0","id":3,"method":"textDocument/definition","params":{"textDocument":{"uri":"file:///ok.ind"},"position":{"line":1,"character":19}}}"#;
        let exit = r#"{"jsonrpc":"2.0","method":"exit"}"#;
        let input = format!(
            "{}{}{}{}",
            frame(open),
            frame(fmt_req),
            frame(def_req),
            frame(exit)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("\"newText\""));
        assert!(text.contains("\"line\":0,\"character\":3"));
    }

    #[test]
    fn lsp_document_and_workspace_symbols() {
        let open = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///app.ind","text":"struct User { name: String }\nfn greet(u: User): String { u.name }"}}}"#;
        let doc_sym = r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/documentSymbol","params":{"textDocument":{"uri":"file:///app.ind"}}}"#;
        let ws_sym =
            r#"{"jsonrpc":"2.0","id":3,"method":"workspace/symbol","params":{"query":"gre"}}"#;
        let exit = r#"{"jsonrpc":"2.0","method":"exit"}"#;
        let input = format!(
            "{}{}{}{}",
            frame(open),
            frame(doc_sym),
            frame(ws_sym),
            frame(exit)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("\"name\":\"User\",\"kind\":23"));
        assert!(text.contains("\"name\":\"greet\",\"kind\":12"));
    }

    #[test]
    fn lsp_hover_and_completion() {
        let open = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///hover.ind","text":"/// Add one.\nfn inc(x: Int): Int { x + 1 }\nfn main() {\n    let s = \"hi\"\n    s.tr\n    in\n}"}}}"#;
        let hover_req = r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{"textDocument":{"uri":"file:///hover.ind"},"position":{"line":1,"character":4}}}"#;
        let dot_comp = r#"{"jsonrpc":"2.0","id":3,"method":"textDocument/completion","params":{"textDocument":{"uri":"file:///hover.ind"},"position":{"line":4,"character":8}}}"#;
        let id_comp = r#"{"jsonrpc":"2.0","id":4,"method":"textDocument/completion","params":{"textDocument":{"uri":"file:///hover.ind"},"position":{"line":5,"character":6}}}"#;
        let exit = r#"{"jsonrpc":"2.0","method":"exit"}"#;
        let input = format!(
            "{}{}{}{}{}",
            frame(open),
            frame(hover_req),
            frame(dot_comp),
            frame(id_comp),
            frame(exit)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("fn inc(x: Int): Int"));
        assert!(text.contains("Add one."));
        assert!(text.contains("\"label\":\"trim\""));
        assert!(text.contains("\"label\":\"inc\""));
    }

    #[test]
    fn lsp_cross_file_definition_and_references() {
        let open_lib = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///ws/lib.ind","text":"fn shared_fn(x: Int): Int { x + 1 }"}}}"#;
        let open_main = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///ws/main.ind","text":"fn main() {\n    print(shared_fn(41))\n}"}}}"#;
        let def_req = r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/definition","params":{"textDocument":{"uri":"file:///ws/main.ind"},"position":{"line":1,"character":12}}}"#;
        let refs_req = r#"{"jsonrpc":"2.0","id":3,"method":"textDocument/references","params":{"textDocument":{"uri":"file:///ws/main.ind"},"position":{"line":1,"character":12}}}"#;
        let exit = r#"{"jsonrpc":"2.0","method":"exit"}"#;
        let input = format!(
            "{}{}{}{}{}",
            frame(open_lib),
            frame(open_main),
            frame(def_req),
            frame(refs_req),
            frame(exit)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains(
            "\"uri\":\"file:///ws/lib.ind\",\"range\":{\"start\":{\"line\":0,\"character\":3}"
        ));
        assert!(text.contains(
            "\"uri\":\"file:///ws/main.ind\",\"range\":{\"start\":{\"line\":1,\"character\":10}"
        ));
    }

    #[test]
    fn lsp_rename_and_prepare_rename() {
        let open_lib = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///ws/lib.ind","text":"fn old_name(x: Int): Int { x + 1 }"}}}"#;
        let open_main = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///ws/main.ind","text":"fn main() {\n    print(old_name(5))\n}"}}}"#;
        let prep_req = r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/prepareRename","params":{"textDocument":{"uri":"file:///ws/main.ind"},"position":{"line":1,"character":12}}}"#;
        let ren_req = r#"{"jsonrpc":"2.0","id":3,"method":"textDocument/rename","params":{"textDocument":{"uri":"file:///ws/main.ind"},"position":{"line":1,"character":12},"newName":"new_name"}}"#;
        let exit = r#"{"jsonrpc":"2.0","method":"exit"}"#;
        let input = format!(
            "{}{}{}{}{}",
            frame(open_lib),
            frame(open_main),
            frame(prep_req),
            frame(ren_req),
            frame(exit)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("\"placeholder\":\"old_name\""));
        assert!(text.contains("\"file:///ws/lib.ind\":[{\"range\":"));
        assert!(text.contains("\"file:///ws/main.ind\":[{\"range\":"));
        assert!(text.contains("\"newText\":\"new_name\""));
    }

    #[test]
    fn lsp_code_action_quickfix_and_format() {
        let open = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///typo.ind","text":"fn main() { prnit(1) }"}}}"#;
        let act_req = r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/codeAction","params":{"textDocument":{"uri":"file:///typo.ind"},"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":22}},"context":{"diagnostics":[]}}}"#;
        let exit = r#"{"jsonrpc":"2.0","method":"exit"}"#;
        let input = format!("{}{}{}", frame(open), frame(act_req), frame(exit));
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("Replace `prnit` with `print`"));
        assert!(text.contains("Format document"));
    }

    #[test]
    fn lsp_signature_help_and_semantic_tokens() {
        let open = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///sig.ind","text":"fn add(a: Int, b: Int): Int { a + b }\nfn main() {\n    let x = add(1, )\n}"}}}"#;
        let sig_req = r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/signatureHelp","params":{"textDocument":{"uri":"file:///sig.ind"},"position":{"line":2,"character":19}}}"#;
        let sem_req = r#"{"jsonrpc":"2.0","id":3,"method":"textDocument/semanticTokens/full","params":{"textDocument":{"uri":"file:///sig.ind"}}}"#;
        let exit = r#"{"jsonrpc":"2.0","method":"exit"}"#;
        let input = format!(
            "{}{}{}{}",
            frame(open),
            frame(sig_req),
            frame(sem_req),
            frame(exit)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("fn add(a: Int, b: Int): Int"));
        assert!(text.contains("\"activeParameter\":1"));
        assert!(text.contains("\"data\":["));
    }

    #[test]
    fn lsp_inlay_hints_and_folding_ranges() {
        let open = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///hints.ind","text":"// line 1\n// line 2\nfn sum(a: Int, b: Int): Int {\n    a + b\n}\nfn main() {\n    let x = sum(1, 2)\n}"}}}"#;
        let hint_req = r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/inlayHint","params":{"textDocument":{"uri":"file:///hints.ind"},"range":{"start":{"line":0,"character":0},"end":{"line":7,"character":1}}}}"#;
        let fold_req = r#"{"jsonrpc":"2.0","id":3,"method":"textDocument/foldingRange","params":{"textDocument":{"uri":"file:///hints.ind"}}}"#;
        let exit = r#"{"jsonrpc":"2.0","method":"exit"}"#;
        let input = format!(
            "{}{}{}{}",
            frame(open),
            frame(hint_req),
            frame(fold_req),
            frame(exit)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("\"label\":\": Int\""));
        assert!(text.contains("\"label\":\"a: \""));
        assert!(text.contains("\"kind\":\"region\""));
        assert!(text.contains("\"kind\":\"comment\""));
    }

    #[test]
    fn lsp_document_highlight_and_call_hierarchy() {
        let open = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///ch.ind","text":"fn leaf(): Int { 1 }\nfn mid(): Int { leaf() + leaf() }\nfn main() { print(mid()) }"}}}"#;
        let hl_req = r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/documentHighlight","params":{"textDocument":{"uri":"file:///ch.ind"},"position":{"line":1,"character":16}}}"#;
        let prep_ch = r#"{"jsonrpc":"2.0","id":3,"method":"textDocument/prepareCallHierarchy","params":{"textDocument":{"uri":"file:///ch.ind"},"position":{"line":1,"character":4}}}"#;
        let in_ch = r#"{"jsonrpc":"2.0","id":4,"method":"callHierarchy/incomingCalls","params":{"item":{"name":"mid","kind":12,"uri":"file:///ch.ind","range":{"start":{"line":1,"character":0},"end":{"line":1,"character":33}},"selectionRange":{"start":{"line":1,"character":3},"end":{"line":1,"character":6}}}}}"#;
        let out_ch = r#"{"jsonrpc":"2.0","id":5,"method":"callHierarchy/outgoingCalls","params":{"item":{"name":"mid","kind":12,"uri":"file:///ch.ind","range":{"start":{"line":1,"character":0},"end":{"line":1,"character":33}},"selectionRange":{"start":{"line":1,"character":3},"end":{"line":1,"character":6}}}}}"#;
        let exit = r#"{"jsonrpc":"2.0","method":"exit"}"#;
        let input = format!(
            "{}{}{}{}{}{}",
            frame(open),
            frame(hl_req),
            frame(prep_ch),
            frame(in_ch),
            frame(out_ch),
            frame(exit)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("\"kind\":1"));
        assert!(text.contains("\"from\":{\"name\":\"main\""));
        assert!(text.contains("\"to\":{\"name\":\"leaf\""));
    }

    #[test]
    fn lsp_selection_range_and_code_lens() {
        let open = r##"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///lens.ind","text":"#[test]\nfn test_one() {\n    let x = 1\n}\nfn main() {\n    print(1)\n}"}}}"##;
        let sel_req = r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/selectionRange","params":{"textDocument":{"uri":"file:///lens.ind"},"positions":[{"line":2,"character":8}]}}"#;
        let lens_req = r#"{"jsonrpc":"2.0","id":3,"method":"textDocument/codeLens","params":{"textDocument":{"uri":"file:///lens.ind"}}}"#;
        let exit = r#"{"jsonrpc":"2.0","method":"exit"}"#;
        let input = format!(
            "{}{}{}{}",
            frame(open),
            frame(sel_req),
            frame(lens_req),
            frame(exit)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("\"parent\":"));
        assert!(text.contains("Run test"));
        assert!(text.contains("indra.runTest"));
        assert!(text.contains("indra.runMain"));
    }

    #[test]
    fn lsp_type_definition_and_implementation() {
        let open = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///td.ind","text":"trait Show { fn show(self): String }\nstruct Boxed { val: Int }\nimpl Show for Boxed {\n    fn show(self): String { \"boxed\" }\n}\nfn main() {\n    let b = Boxed { val: 1 }\n    print(b.show())\n}"}}}"#;
        let td_req = r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/typeDefinition","params":{"textDocument":{"uri":"file:///td.ind"},"position":{"line":7,"character":10}}}"#;
        let impl_req = r#"{"jsonrpc":"2.0","id":3,"method":"textDocument/implementation","params":{"textDocument":{"uri":"file:///td.ind"},"position":{"line":0,"character":6}}}"#;
        let exit = r#"{"jsonrpc":"2.0","method":"exit"}"#;
        let input = format!(
            "{}{}{}{}",
            frame(open),
            frame(td_req),
            frame(impl_req),
            frame(exit)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains(
            "\"uri\":\"file:///td.ind\",\"range\":{\"start\":{\"line\":1,\"character\":0}"
        ));
        assert!(text.contains(
            "\"uri\":\"file:///td.ind\",\"range\":{\"start\":{\"line\":2,\"character\":0}"
        ));
    }

    #[test]
    fn lsp_document_links_and_file_lifecycle() {
        let dir = std::env::temp_dir().join(format!("indra_lsp_link_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let helper = dir.join("helper.ind");
        let main_file = dir.join("main.ind");
        std::fs::write(&helper, "fn ok(): Int { 1 }\n").expect("write helper");
        let main_src = "import \"helper\"\nfn main() { print(ok()) }\n";
        std::fs::write(&main_file, main_src).expect("write main");

        let uri = format!("file://{}", main_file.display());
        let open = format!(
            "{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/didOpen\",\"params\":{{\"textDocument\":{{\"uri\":\"{}\",\"text\":\"import \\\"helper\\\"\\nfn main() {{ print(ok()) }}\"}}}}}}",
            uri
        );
        let link_req = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"textDocument/documentLink\",\"params\":{{\"textDocument\":{{\"uri\":\"{}\"}}}}}}",
            uri
        );
        let save_notif = format!(
            "{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/didSave\",\"params\":{{\"textDocument\":{{\"uri\":\"{}\"}}}}}}",
            uri
        );
        let close_notif = format!(
            "{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/didClose\",\"params\":{{\"textDocument\":{{\"uri\":\"{}\"}}}}}}",
            uri
        );
        let exit = r#"{"jsonrpc":"2.0","method":"exit"}"#;
        let input = format!(
            "{}{}{}{}{}",
            frame(&open),
            frame(&link_req),
            frame(&save_notif),
            frame(&close_notif),
            frame(exit)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains(&format!("file://{}", helper.display())));
        assert!(text.contains("\"diagnostics\":[]"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
