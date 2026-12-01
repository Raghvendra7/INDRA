//! Debug Adapter Protocol (DAP) stdio server with live MIR stepping and variable inspection.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use ind_interp::{DebugControl, DebugFrame};
use ind_syntax::ast::Item;

pub fn run_stdio() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let _ = serve(&mut reader, &mut writer);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResumeMode {
    None,
    StepIn,
    StepOver,
    StepOut,
    Continue,
    Stop,
}

struct SyncState {
    paused: bool,
    finished: bool,
    exit_code: i64,
    error_output: Option<String>,
    stop_reason: String,
    resume: ResumeMode,
    step_once: bool,
    step_target_depth: Option<usize>,
    step_from_line: usize,
    live_frame: Option<DebugFrame>,
    pending_sets: Vec<(String, String)>,
    watch_vars: Vec<String>,
    exception_filters: Vec<String>,
    last_exception: Option<(String, String)>,
}

impl Default for SyncState {
    fn default() -> Self {
        Self {
            paused: false,
            finished: false,
            exit_code: 0,
            error_output: None,
            stop_reason: "breakpoint".to_string(),
            resume: ResumeMode::None,
            step_once: false,
            step_target_depth: None,
            step_from_line: 0,
            live_frame: None,
            pending_sets: Vec::new(),
            watch_vars: Vec::new(),
            exception_filters: Vec::new(),
            last_exception: None,
        }
    }
}

#[derive(Debug, Clone)]
struct LineBreakpoint {
    line: usize,
    condition: Option<String>,
    hit_count: usize,
    target_hits: Option<usize>,
}

#[derive(Default)]
struct DebugSession {
    seq: usize,
    program_path: Option<String>,
    program_src: Option<String>,
    program_args: Vec<String>,
    stop_on_entry: bool,
    breakpoints: HashMap<String, Vec<LineBreakpoint>>,
    watch_vars: Vec<String>,
    exception_filters: Vec<String>,
    current_line: usize,
    terminated: bool,
    sync: Option<Arc<(Mutex<SyncState>, Condvar)>>,
    worker: Option<JoinHandle<()>>,
}

impl DebugSession {
    fn next_seq(&mut self) -> usize {
        self.seq += 1;
        self.seq
    }

    fn send_response<W: Write>(
        &mut self,
        writer: &mut W,
        req_seq: usize,
        command: &str,
        success: bool,
        body: &str,
    ) -> io::Result<()> {
        let seq = self.next_seq();
        let msg = format!(
            "{{\"seq\":{seq},\"type\":\"response\",\"request_seq\":{req_seq},\"command\":\"{}\",\"success\":{success},\"body\":{body}}}",
            escape_json(command)
        );
        write_message(writer, &msg)
    }

    fn send_error<W: Write>(
        &mut self,
        writer: &mut W,
        req_seq: usize,
        command: &str,
        message: &str,
    ) -> io::Result<()> {
        let seq = self.next_seq();
        let msg = format!(
            "{{\"seq\":{seq},\"type\":\"response\",\"request_seq\":{req_seq},\"command\":\"{}\",\"success\":false,\"message\":\"{}\"}}",
            escape_json(command),
            escape_json(message)
        );
        write_message(writer, &msg)
    }

    fn send_event<W: Write>(&mut self, writer: &mut W, event: &str, body: &str) -> io::Result<()> {
        let seq = self.next_seq();
        let msg = format!(
            "{{\"seq\":{seq},\"type\":\"event\",\"event\":\"{}\",\"body\":{body}}}",
            escape_json(event)
        );
        write_message(writer, &msg)
    }
}

pub fn serve<R: BufRead, W: Write>(reader: &mut R, writer: &mut W) -> io::Result<()> {
    let mut sess = DebugSession::default();
    while let Some(body) = read_message(reader)? {
        let cmd = extract_json_str(&body, "command").unwrap_or_default();
        let req_seq = extract_json_usize(&body, "seq").unwrap_or(0);
        match cmd.as_str() {
            "initialize" => {
                sess.send_response(
                    writer,
                    req_seq,
                    "initialize",
                    true,
                    "{\"supportsConfigurationDoneRequest\":true,\"supportsEvaluateForHovers\":true,\"supportsConditionalBreakpoints\":true,\"supportsHitConditionalBreakpoints\":true,\"supportsSetVariable\":true,\"supportsDataBreakpoints\":true,\"supportsExceptionInfoRequest\":true,\"supportsRestartRequest\":true,\"supportsLoadedSourcesRequest\":true,\"supportsTerminateThreadsRequest\":true,\"supportsCompletionsRequest\":true,\"supportsBreakpointLocationsRequest\":true,\"exceptionBreakpointFilters\":[{\"filter\":\"panic\",\"label\":\"Panics & assert failures\",\"default\":true},{\"filter\":\"err\",\"label\":\"Result::Err values\",\"default\":false}],\"supportsFunctionBreakpoints\":false,\"supportsStepBack\":false}",
                )?;
                sess.send_event(writer, "initialized", "{}")?;
            }
            "launch" => {
                let Some(prog_path) = extract_json_str(&body, "program") else {
                    sess.send_error(
                        writer,
                        req_seq,
                        "launch",
                        "missing `program` in launch arguments",
                    )?;
                    continue;
                };
                match std::fs::read_to_string(&prog_path) {
                    Ok(src) => {
                        if let Err(e) = ind_syntax::parse(&src) {
                            sess.send_error(writer, req_seq, "launch", &e.message)?;
                            continue;
                        }
                        sess.program_path = Some(prog_path);
                        sess.program_src = Some(src);
                        sess.stop_on_entry =
                            extract_json_bool(&body, "stopOnEntry").unwrap_or(false);
                        sess.current_line =
                            find_main_line(sess.program_src.as_deref().unwrap_or(""));
                        sess.terminated = false;
                        sess.send_response(writer, req_seq, "launch", true, "{}")?;
                    }
                    Err(e) => {
                        sess.send_error(
                            writer,
                            req_seq,
                            "launch",
                            &format!("failed to read `{prog_path}`: {e}"),
                        )?;
                    }
                }
            }
            "setBreakpoints" => {
                let path = extract_json_str(&body, "path").unwrap_or_default();
                let mut parsed_bps = parse_source_breakpoints(&body);
                if parsed_bps.is_empty() {
                    parsed_bps = extract_json_usize_array(&body, "lines")
                        .into_iter()
                        .map(|line| LineBreakpoint {
                            line,
                            condition: None,
                            hit_count: 0,
                            target_hits: None,
                        })
                        .collect();
                }
                let bp_json: Vec<String> = parsed_bps
                    .iter()
                    .map(|bp| format!("{{\"verified\":true,\"line\":{}}}", bp.line))
                    .collect();
                sess.breakpoints.insert(path, parsed_bps);
                sess.send_response(
                    writer,
                    req_seq,
                    "setBreakpoints",
                    true,
                    &format!("{{\"breakpoints\":[{}]}}", bp_json.join(",")),
                )?;
            }
            "configurationDone" => {
                sess.send_response(writer, req_seq, "configurationDone", true, "{}")?;
                start_debug_worker(&mut sess);
                let reason = if sess.stop_on_entry {
                    "entry"
                } else {
                    "breakpoint"
                };
                wait_for_pause_or_exit(&mut sess, writer, reason)?;
            }
            "threads" => {
                sess.send_response(
                    writer,
                    req_seq,
                    "threads",
                    true,
                    "{\"threads\":[{\"id\":1,\"name\":\"main\"}]}",
                )?;
            }
            "stackTrace" => {
                let path = sess.program_path.as_deref().unwrap_or("main.ind");
                let file_name = std::path::Path::new(path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("main.ind");
                let stack_frames: Vec<(String, usize)> = sess
                    .sync
                    .as_ref()
                    .and_then(|s| {
                        s.0.lock().unwrap().live_frame.as_ref().map(|f| {
                            if f.stack.is_empty() {
                                vec![(f.fn_name.clone(), f.line)]
                            } else {
                                f.stack
                                    .iter()
                                    .map(|cf| (cf.fn_name.clone(), cf.line))
                                    .collect()
                            }
                        })
                    })
                    .unwrap_or_else(|| vec![("main".to_string(), sess.current_line)]);
                let total = stack_frames.len();
                let frames_json: Vec<String> = stack_frames
                    .into_iter()
                    .enumerate()
                    .map(|(idx, (fn_name, fline))| {
                        let id = idx + 1;
                        let line = if fline > 0 { fline } else { sess.current_line.max(1) };
                        format!(
                            "{{\"id\":{id},\"name\":\"{}\",\"source\":{{\"name\":\"{}\",\"path\":\"{}\"}},\"line\":{line},\"column\":1}}",
                            escape_json(&fn_name),
                            escape_json(file_name),
                            escape_json(path)
                        )
                    })
                    .collect();
                let body_str = format!(
                    "{{\"stackFrames\":[{}],\"totalFrames\":{total}}}",
                    frames_json.join(",")
                );
                sess.send_response(writer, req_seq, "stackTrace", true, &body_str)?;
            }
            "scopes" => {
                let frame_id = extract_json_usize(&body, "frameId").unwrap_or(1).max(1);
                sess.send_response(
                    writer,
                    req_seq,
                    "scopes",
                    true,
                    &format!(
                        "{{\"scopes\":[{{\"name\":\"Locals\",\"variablesReference\":{frame_id},\"expensive\":false}}]}}"
                    ),
                )?;
            }
            "variables" => {
                let frame_id = extract_json_usize(&body, "variablesReference")
                    .unwrap_or(1)
                    .max(1);
                let vars = collect_live_variables(&sess, frame_id);
                sess.send_response(
                    writer,
                    req_seq,
                    "variables",
                    true,
                    &format!("{{\"variables\":[{vars}]}}"),
                )?;
            }
            "evaluate" => {
                let expr = extract_json_str(&body, "expression").unwrap_or_default();
                let frame_id = extract_json_usize(&body, "frameId").unwrap_or(1).max(1);
                let result = evaluate_live_expr(&sess, frame_id, &expr);
                sess.send_response(
                    writer,
                    req_seq,
                    "evaluate",
                    true,
                    &format!(
                        "{{\"result\":\"{}\",\"variablesReference\":0}}",
                        escape_json(&result)
                    ),
                )?;
            }
            "setVariable" => {
                let name = extract_json_str(&body, "name").unwrap_or_default();
                let value = extract_json_str(&body, "value").unwrap_or_default();
                if let Some(sync) = &sess.sync {
                    let mut st = sync.0.lock().unwrap();
                    st.pending_sets.push((name.clone(), value.clone()));
                    if let Some(frame) = &mut st.live_frame {
                        for (ln, lv) in &mut frame.locals {
                            if ln == &name {
                                *lv = value.clone();
                            }
                        }
                        for cf in &mut frame.stack {
                            for (ln, lv) in &mut cf.locals {
                                if ln == &name {
                                    *lv = value.clone();
                                }
                            }
                        }
                    }
                }
                sess.send_response(
                    writer,
                    req_seq,
                    "setVariable",
                    true,
                    &format!(
                        "{{\"value\":\"{}\",\"variablesReference\":0}}",
                        escape_json(&value)
                    ),
                )?;
            }
            "dataBreakpointInfo" => {
                let name = extract_json_str(&body, "name").unwrap_or_default();
                sess.send_response(
                    writer,
                    req_seq,
                    "dataBreakpointInfo",
                    true,
                    &format!(
                        "{{\"dataId\":\"{}\",\"description\":\"Watch `{}`\",\"accessTypes\":[\"write\"]}}",
                        escape_json(&name),
                        escape_json(&name)
                    ),
                )?;
            }
            "setDataBreakpoints" => {
                let watch_ids = parse_data_breakpoints(&body);
                let resp_bps: Vec<String> = watch_ids
                    .iter()
                    .map(|_| "{\"verified\":true}".to_string())
                    .collect();
                sess.watch_vars = watch_ids.clone();
                if let Some(sync) = &sess.sync {
                    sync.0.lock().unwrap().watch_vars = watch_ids;
                }
                sess.send_response(
                    writer,
                    req_seq,
                    "setDataBreakpoints",
                    true,
                    &format!("{{\"breakpoints\":[{}]}}", resp_bps.join(",")),
                )?;
            }
            "setExceptionBreakpoints" => {
                let filters = extract_json_str_array(&body, "filters");
                sess.exception_filters = filters.clone();
                if let Some(sync) = &sess.sync {
                    sync.0.lock().unwrap().exception_filters = filters;
                }
                sess.send_response(
                    writer,
                    req_seq,
                    "setExceptionBreakpoints",
                    true,
                    "{\"breakpoints\":[]}",
                )?;
            }
            "exceptionInfo" => {
                let (eid, msg) = sess
                    .sync
                    .as_ref()
                    .and_then(|s| s.0.lock().unwrap().last_exception.clone())
                    .unwrap_or_else(|| ("panic".to_string(), "unknown exception".to_string()));
                sess.send_response(
                    writer,
                    req_seq,
                    "exceptionInfo",
                    true,
                    &format!(
                        "{{\"exceptionId\":\"{}\",\"description\":\"{}\",\"breakMode\":\"always\",\"details\":{{\"message\":\"{}\",\"typeName\":\"{}\"}}}}",
                        escape_json(&eid),
                        escape_json(&msg),
                        escape_json(&msg),
                        escape_json(&eid)
                    ),
                )?;
            }
            "loadedSources" => {
                let sources = collect_loaded_sources(&sess);
                sess.send_response(
                    writer,
                    req_seq,
                    "loadedSources",
                    true,
                    &format!("{{\"sources\":[{sources}]}}"),
                )?;
            }
            "restart" => {
                resume_worker(&sess, ResumeMode::Stop);
                if let Some(handle) = sess.worker.take() {
                    let _ = handle.join();
                }
                if let Some(path) = sess.program_path.clone() {
                    if let Ok(src) = std::fs::read_to_string(&path) {
                        sess.program_src = Some(src);
                    }
                }
                sess.terminated = false;
                sess.current_line = find_main_line(sess.program_src.as_deref().unwrap_or(""));
                sess.send_response(writer, req_seq, "restart", true, "{}")?;
                start_debug_worker(&mut sess);
                let reason = if sess.stop_on_entry {
                    "entry"
                } else {
                    "breakpoint"
                };
                wait_for_pause_or_exit(&mut sess, writer, reason)?;
            }
            "terminateThreads" => {
                resume_worker(&sess, ResumeMode::Stop);
                if let Some(handle) = sess.worker.take() {
                    let _ = handle.join();
                }
                sess.send_response(writer, req_seq, "terminateThreads", true, "{}")?;
                if !sess.terminated {
                    sess.terminated = true;
                    sess.send_event(writer, "terminated", "{}")?;
                }
            }
            "source" => {
                let path = extract_json_str(&body, "path")
                    .or_else(|| sess.program_path.clone())
                    .unwrap_or_default();
                let content = std::fs::read_to_string(&path)
                    .ok()
                    .or_else(|| sess.program_src.clone())
                    .unwrap_or_default();
                sess.send_response(
                    writer,
                    req_seq,
                    "source",
                    true,
                    &format!(
                        "{{\"content\":\"{}\",\"mimeType\":\"text/x-indra\"}}",
                        escape_json(&content)
                    ),
                )?;
            }
            "completions" => {
                let text = extract_json_str(&body, "text").unwrap_or_default();
                let frame_id = extract_json_usize(&body, "frameId").unwrap_or(1).max(1);
                let targets = collect_dap_completions(&sess, frame_id, &text);
                sess.send_response(
                    writer,
                    req_seq,
                    "completions",
                    true,
                    &format!("{{\"targets\":[{targets}]}}"),
                )?;
            }
            "breakpointLocations" => {
                let path = extract_json_str(&body, "path")
                    .or_else(|| sess.program_path.clone())
                    .unwrap_or_default();
                let start_line = extract_json_usize(&body, "line").unwrap_or(1);
                let end_line = extract_json_usize(&body, "endLine").unwrap_or(usize::MAX);
                let locs = collect_breakpoint_locations(
                    &path,
                    sess.program_src.as_deref(),
                    start_line,
                    end_line,
                );
                sess.send_response(
                    writer,
                    req_seq,
                    "breakpointLocations",
                    true,
                    &format!("{{\"breakpoints\":[{locs}]}}"),
                )?;
            }
            "next" => {
                sess.current_line += 1;
                sess.send_response(writer, req_seq, &cmd, true, "{}")?;
                resume_worker(&sess, ResumeMode::StepOver);
                wait_for_pause_or_exit(&mut sess, writer, "step")?;
            }
            "stepIn" => {
                sess.current_line += 1;
                sess.send_response(writer, req_seq, &cmd, true, "{}")?;
                resume_worker(&sess, ResumeMode::StepIn);
                wait_for_pause_or_exit(&mut sess, writer, "step")?;
            }
            "stepOut" => {
                sess.send_response(writer, req_seq, &cmd, true, "{}")?;
                resume_worker(&sess, ResumeMode::StepOut);
                wait_for_pause_or_exit(&mut sess, writer, "step")?;
            }
            "continue" => {
                sess.send_response(
                    writer,
                    req_seq,
                    "continue",
                    true,
                    "{\"allThreadsContinued\":true}",
                )?;
                resume_worker(&sess, ResumeMode::Continue);
                wait_for_pause_or_exit(&mut sess, writer, "breakpoint")?;
            }
            "disconnect" | "terminate" => {
                resume_worker(&sess, ResumeMode::Stop);
                if let Some(handle) = sess.worker.take() {
                    let _ = handle.join();
                }
                sess.send_response(writer, req_seq, &cmd, true, "{}")?;
                if !sess.terminated {
                    sess.terminated = true;
                    sess.send_event(writer, "terminated", "{}")?;
                }
                break;
            }
            _ => {
                sess.send_response(writer, req_seq, &cmd, true, "{}")?;
            }
        }
    }
    if let Some(handle) = sess.worker.take() {
        resume_worker(&sess, ResumeMode::Stop);
        let _ = handle.join();
    }
    Ok(())
}

fn start_debug_worker(sess: &mut DebugSession) {
    let Some(src) = sess.program_src.clone() else {
        return;
    };
    let args = sess.program_args.clone();
    let stop_on_entry = sess.stop_on_entry;
    let watch_vars = sess.watch_vars.clone();
    let exception_filters = sess.exception_filters.clone();
    let mut bp_list: Vec<LineBreakpoint> = sess
        .program_path
        .as_deref()
        .and_then(|p| sess.breakpoints.get(p))
        .cloned()
        .unwrap_or_default();
    let sync = Arc::new((
        Mutex::new(SyncState {
            step_once: stop_on_entry,
            watch_vars,
            exception_filters,
            ..SyncState::default()
        }),
        Condvar::new(),
    ));
    sess.sync = Some(sync.clone());
    let handle = std::thread::spawn(move || {
        let (lock, cv) = &*sync;
        let ast = match ind_syntax::parse(&src) {
            Ok(p) => p,
            Err(e) => {
                let mut st = lock.lock().unwrap();
                st.exit_code = 1;
                st.error_output = Some(e.message);
                st.finished = true;
                cv.notify_all();
                return;
            }
        };
        let diags = ind_types::check(&ast);
        if !diags.is_empty() {
            let msg = diags
                .into_iter()
                .map(|d| {
                    format!(
                        "{}:{}: {}: {}",
                        d.span.start.line, d.span.start.col, d.code, d.message
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            let mut st = lock.lock().unwrap();
            st.exit_code = 1;
            st.error_output = Some(msg);
            st.finished = true;
            cv.notify_all();
            return;
        }
        let mir = match ind_mir::lower(&ast) {
            Ok(m) => m,
            Err(e) => {
                let mut st = lock.lock().unwrap();
                st.exit_code = 1;
                st.error_output = Some(e);
                st.finished = true;
                cv.notify_all();
                return;
            }
        };
        let mut last_bp_line: Option<usize> = None;
        let mut prev_locals: HashMap<String, String> = HashMap::new();
        let res = ind_interp::run_mir_debug(&mir, &args, |frame, mutations| {
            let mut st = lock.lock().unwrap();
            let depth = frame.stack.len().max(1);
            if frame.line > 0 && last_bp_line.is_some_and(|l| l != frame.line) {
                last_bp_line = None;
            }
            let mut hit_bp = false;
            if frame.line > 0 && last_bp_line != Some(frame.line) {
                for bp in &mut bp_list {
                    if bp.line == frame.line {
                        bp.hit_count += 1;
                        let hit_ok = bp.target_hits.is_none_or(|t| bp.hit_count >= t);
                        let cond_ok = bp
                            .condition
                            .as_deref()
                            .is_none_or(|c| eval_bp_condition(c, &frame.locals));
                        if hit_ok && cond_ok {
                            hit_bp = true;
                            break;
                        }
                    }
                }
            }
            let mut hit_watch = false;
            for (ln, lv) in &frame.locals {
                if st.watch_vars.iter().any(|w| w == ln)
                    && prev_locals
                        .get(ln)
                        .is_some_and(|old| old != "()" && old != lv)
                {
                    hit_watch = true;
                }
                prev_locals.insert(ln.clone(), lv.clone());
            }
            let hit_exc = frame
                .exception
                .as_ref()
                .filter(|(eid, _)| st.exception_filters.iter().any(|f| f == eid))
                .cloned();
            let hit_step = if st.step_once {
                match st.step_target_depth {
                    None => true,
                    Some(target) => {
                        frame.line > 0
                            && (depth < target
                                || (depth == target && frame.line != st.step_from_line))
                    }
                }
            } else {
                false
            };
            if hit_step || hit_bp || hit_watch || hit_exc.is_some() {
                if hit_bp {
                    last_bp_line = Some(frame.line);
                }
                if let Some(exc) = hit_exc.clone() {
                    st.last_exception = Some(exc);
                }
                st.stop_reason = if hit_exc.is_some() {
                    "exception".to_string()
                } else if hit_watch {
                    "data breakpoint".to_string()
                } else if hit_bp {
                    "breakpoint".to_string()
                } else {
                    "step".to_string()
                };
                st.paused = true;
                st.resume = ResumeMode::None;
                st.live_frame = Some(frame.clone());
                cv.notify_all();
                while st.resume == ResumeMode::None {
                    st = cv.wait(st).unwrap();
                }
                st.paused = false;
                st.step_from_line = frame.line;
                if !st.pending_sets.is_empty() {
                    for (mn, mv) in st.pending_sets.drain(..) {
                        prev_locals.insert(mn.clone(), mv.clone());
                        mutations.push((mn, mv));
                    }
                }
                match st.resume {
                    ResumeMode::StepIn => {
                        st.step_once = true;
                        st.step_target_depth = None;
                        DebugControl::Continue
                    }
                    ResumeMode::StepOver => {
                        st.step_once = true;
                        st.step_target_depth = Some(depth);
                        DebugControl::Continue
                    }
                    ResumeMode::StepOut => {
                        st.step_once = true;
                        st.step_target_depth = Some(depth.saturating_sub(1));
                        DebugControl::Continue
                    }
                    ResumeMode::Continue => {
                        st.step_once = false;
                        st.step_target_depth = None;
                        DebugControl::Continue
                    }
                    ResumeMode::Stop | ResumeMode::None => DebugControl::Stop,
                }
            } else {
                DebugControl::Continue
            }
        });
        let mut st = lock.lock().unwrap();
        match res {
            Ok(()) => st.exit_code = 0,
            Err(e) => {
                st.exit_code = if e.is_panic { 101 } else { 1 };
                st.error_output = Some(e.message);
            }
        }
        st.finished = true;
        cv.notify_all();
    });
    sess.worker = Some(handle);
}

fn resume_worker(sess: &DebugSession, mode: ResumeMode) {
    if let Some(sync) = &sess.sync {
        let (lock, cv) = &**sync;
        let mut st = lock.lock().unwrap();
        st.paused = false;
        st.resume = mode;
        cv.notify_all();
    }
}

fn wait_for_pause_or_exit<W: Write>(
    sess: &mut DebugSession,
    writer: &mut W,
    stop_reason: &str,
) -> io::Result<()> {
    let Some(sync) = sess.sync.clone() else {
        return Ok(());
    };
    let (lock, cv) = &*sync;
    let mut st = lock.lock().unwrap();
    while !st.paused && !st.finished {
        st = cv.wait(st).unwrap();
    }
    let paused = st.paused;
    let finished = st.finished;
    let exit_code = st.exit_code;
    let reason = if stop_reason == "entry" || st.stop_reason.is_empty() {
        stop_reason.to_string()
    } else {
        st.stop_reason.clone()
    };
    let err_out = st.error_output.take();
    drop(st);

    if paused && !finished {
        sess.send_event(
            writer,
            "stopped",
            &format!("{{\"reason\":\"{reason}\",\"threadId\":1,\"allThreadsStopped\":true}}"),
        )?;
    } else if finished && !sess.terminated {
        if let Some(msg) = err_out {
            sess.send_event(
                writer,
                "output",
                &format!(
                    "{{\"category\":\"stderr\",\"output\":\"{}\"}}",
                    escape_json(&format!("{msg}\n"))
                ),
            )?;
        }
        sess.terminated = true;
        sess.send_event(writer, "exited", &format!("{{\"exitCode\":{exit_code}}}"))?;
        sess.send_event(writer, "terminated", "{}")?;
    }
    Ok(())
}

fn find_main_line(src: &str) -> usize {
    if let Ok(prog) = ind_syntax::parse(src) {
        for item in &prog.items {
            if let Item::Fn(f) = item {
                if f.name == "main" {
                    return f.name_span.start.line;
                }
            }
        }
    }
    1
}

fn collect_loaded_sources(sess: &DebugSession) -> String {
    let mut paths: Vec<String> = Vec::new();
    if let Some(prog_path) = &sess.program_path {
        paths.push(prog_path.clone());
        let p = std::path::Path::new(prog_path);
        if let (Some(dir), Some(src)) = (p.parent(), sess.program_src.as_deref()) {
            let manifest_info = ind_syntax::manifest::Manifest::find_for_file(p);
            if let Ok(prog) = ind_syntax::parse(src) {
                for item in &prog.items {
                    if let Item::Import(imp) = item {
                        let rel_name = if imp.path.ends_with(".ind") {
                            imp.path.clone()
                        } else {
                            format!("{}.ind", imp.path)
                        };
                        let rel_path = dir.join(&rel_name);
                        let target = if rel_path.is_file() {
                            Some(rel_path)
                        } else if let Some((m_dir, m)) = &manifest_info {
                            m.resolve_import(m_dir, &imp.path).ok().flatten()
                        } else {
                            None
                        };
                        if let Some(tp) = target {
                            let s = tp.to_string_lossy().to_string();
                            if !paths.contains(&s) {
                                paths.push(s);
                            }
                        }
                    }
                }
            }
        }
    }
    paths
        .into_iter()
        .map(|p| {
            let name = std::path::Path::new(&p)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("main.ind");
            format!(
                "{{\"name\":\"{}\",\"path\":\"{}\"}}",
                escape_json(name),
                escape_json(&p)
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn collect_dap_completions(sess: &DebugSession, frame_id: usize, text: &str) -> String {
    let prefix: String = text
        .chars()
        .rev()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let mut items: Vec<(String, &str)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    if let Some(sync) = &sess.sync {
        let st = sync.0.lock().unwrap();
        if let Some(frame) = &st.live_frame {
            let locals = frame
                .stack
                .get(frame_id.saturating_sub(1))
                .map(|cf| &cf.locals)
                .unwrap_or(&frame.locals);
            for (name, _) in locals {
                if name.starts_with(&prefix) && seen.insert(name.clone()) {
                    items.push((name.clone(), "variable"));
                }
            }
        }
    }
    if let Some(src) = &sess.program_src {
        if let Ok(prog) = ind_syntax::parse(src) {
            for item in &prog.items {
                if let Item::Fn(f) = item {
                    if f.name.starts_with(&prefix) && seen.insert(f.name.clone()) {
                        items.push((f.name.clone(), "function"));
                    }
                }
            }
        }
    }
    for b in ["print", "len", "assert", "parse_int", "read_file"] {
        if b.starts_with(&prefix) && seen.insert(b.to_string()) {
            items.push((b.to_string(), "function"));
        }
    }
    items
        .into_iter()
        .map(|(label, kind)| {
            format!(
                "{{\"label\":\"{}\",\"type\":\"{kind}\"}}",
                escape_json(&label)
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn collect_stmt_lines_in_block(block: &ind_syntax::ast::Block, out: &mut Vec<usize>) {
    use ind_syntax::ast::Stmt;
    for stmt in &block.stmts {
        match stmt {
            Stmt::Let { span, .. }
            | Stmt::LetStruct { span, .. }
            | Stmt::Assign { span, .. }
            | Stmt::Return { span, .. } => out.push(span.start.line),
            Stmt::While { span, body, .. }
            | Stmt::For { span, body, .. }
            | Stmt::Loop { span, body, .. } => {
                out.push(span.start.line);
                collect_stmt_lines_in_block(body, out);
            }
            _ => {}
        }
    }
}

fn collect_breakpoint_locations(
    path: &str,
    fallback_src: Option<&str>,
    start_line: usize,
    end_line: usize,
) -> String {
    let src = std::fs::read_to_string(path)
        .ok()
        .or_else(|| fallback_src.map(str::to_string))
        .unwrap_or_default();
    let Ok(prog) = ind_syntax::parse(&src) else {
        return String::new();
    };
    let mut lines = Vec::new();
    for item in &prog.items {
        match item {
            Item::Fn(f) => collect_stmt_lines_in_block(&f.body, &mut lines),
            Item::Impl(imp) => {
                for m in &imp.methods {
                    collect_stmt_lines_in_block(&m.body, &mut lines);
                }
            }
            _ => {}
        }
    }
    lines.sort_unstable();
    lines.dedup();
    lines
        .into_iter()
        .filter(|&l| l >= start_line && l <= end_line)
        .map(|l| format!("{{\"line\":{l}}}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn collect_live_variables(sess: &DebugSession, frame_id: usize) -> String {
    if let Some(sync) = &sess.sync {
        let st = sync.0.lock().unwrap();
        if let Some(frame) = &st.live_frame {
            let locals = frame
                .stack
                .get(frame_id.saturating_sub(1))
                .map(|cf| &cf.locals)
                .unwrap_or(&frame.locals);
            return locals
                .iter()
                .map(|(name, val)| {
                    format!(
                        "{{\"name\":\"{}\",\"value\":\"{}\",\"variablesReference\":0}}",
                        escape_json(name),
                        escape_json(val)
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
        }
    }
    String::new()
}

fn evaluate_live_expr(sess: &DebugSession, frame_id: usize, expr: &str) -> String {
    let trimmed = expr.trim();
    if let Some(sync) = &sess.sync {
        let st = sync.0.lock().unwrap();
        if let Some(frame) = &st.live_frame {
            let locals = frame
                .stack
                .get(frame_id.saturating_sub(1))
                .map(|cf| &cf.locals)
                .unwrap_or(&frame.locals);
            if let Some((_, val)) = locals.iter().find(|(n, _)| n == trimmed) {
                return val.clone();
            }
        }
    }
    format!("<expr {trimmed}>")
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

fn extract_json_bool(json: &str, key: &str) -> Option<bool> {
    let needle = format!("\"{key}\"");
    let idx = json.find(&needle)?;
    let after_key = &json[idx + needle.len()..];
    let colon = after_key.find(':')?;
    let rest = after_key[colon + 1..].trim_start();
    if rest.starts_with("true") {
        Some(true)
    } else if rest.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

fn extract_json_usize_array(json: &str, key: &str) -> Vec<usize> {
    let needle = format!("\"{key}\"");
    let Some(idx) = json.find(&needle) else {
        return Vec::new();
    };
    let after_key = &json[idx + needle.len()..];
    let Some(colon) = after_key.find(':') else {
        return Vec::new();
    };
    let rest = after_key[colon + 1..].trim_start();
    let Some(open) = rest.strip_prefix('[') else {
        return Vec::new();
    };
    let Some(close) = open.find(']') else {
        return Vec::new();
    };
    open[..close]
        .split(',')
        .filter_map(|s| s.trim().parse::<usize>().ok())
        .collect()
}

fn extract_json_str_array(json: &str, key: &str) -> Vec<String> {
    let needle = format!("\"{key}\"");
    let Some(idx) = json.find(&needle) else {
        return Vec::new();
    };
    let after_key = &json[idx + needle.len()..];
    let Some(colon) = after_key.find(':') else {
        return Vec::new();
    };
    let rest = after_key[colon + 1..].trim_start();
    let Some(open) = rest.strip_prefix('[') else {
        return Vec::new();
    };
    let Some(close) = open.find(']') else {
        return Vec::new();
    };
    open[..close]
        .split(',')
        .filter_map(|s| {
            let t = s.trim();
            t.strip_prefix('"')
                .and_then(|u| u.strip_suffix('"'))
                .map(str::to_string)
        })
        .collect()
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

fn parse_source_breakpoints(json: &str) -> Vec<LineBreakpoint> {
    let needle = "\"breakpoints\"";
    let Some(idx) = json.find(needle) else {
        return Vec::new();
    };
    let rest = &json[idx + needle.len()..];
    let Some(open) = rest.find('[') else {
        return Vec::new();
    };
    let Some(close) = rest[open..].find(']') else {
        return Vec::new();
    };
    let arr = &rest[open + 1..open + close];
    let mut out = Vec::new();
    let mut cur = arr;
    while let Some(obj_start) = cur.find('{') {
        let Some(obj_end) = cur[obj_start..].find('}') else {
            break;
        };
        let obj = &cur[obj_start..=obj_start + obj_end];
        if let Some(line) = extract_json_usize(obj, "line") {
            let condition = extract_json_str(obj, "condition").filter(|s| !s.trim().is_empty());
            let target_hits =
                extract_json_str(obj, "hitCondition").and_then(|s| s.trim().parse::<usize>().ok());
            out.push(LineBreakpoint {
                line,
                condition,
                hit_count: 0,
                target_hits,
            });
        }
        cur = &cur[obj_start + obj_end + 1..];
    }
    out
}

fn parse_data_breakpoints(json: &str) -> Vec<String> {
    let needle = "\"breakpoints\"";
    let Some(idx) = json.find(needle) else {
        return Vec::new();
    };
    let rest = &json[idx + needle.len()..];
    let Some(open) = rest.find('[') else {
        return Vec::new();
    };
    let Some(close) = rest[open..].find(']') else {
        return Vec::new();
    };
    let arr = &rest[open + 1..open + close];
    let mut out = Vec::new();
    let mut cur = arr;
    while let Some(obj_start) = cur.find('{') {
        let Some(obj_end) = cur[obj_start..].find('}') else {
            break;
        };
        let obj = &cur[obj_start..=obj_start + obj_end];
        if let Some(id) = extract_json_str(obj, "dataId") {
            out.push(id);
        }
        cur = &cur[obj_start + obj_end + 1..];
    }
    out
}

fn resolve_cond_atom<'a>(tok: &'a str, locals: &'a [(String, String)]) -> &'a str {
    let t = tok.trim();
    if let Some((_, val)) = locals.iter().find(|(n, _)| n == t) {
        return val.as_str();
    }
    t.trim_matches('"')
}

fn eval_bp_condition(cond: &str, locals: &[(String, String)]) -> bool {
    let c = cond.trim();
    for (op, cmp) in [
        ("==", 0i8),
        ("!=", 1),
        ("<=", 2),
        (">=", 3),
        ("<", 4),
        (">", 5),
    ] {
        if let Some((lhs, rhs)) = c.split_once(op) {
            let lv = resolve_cond_atom(lhs, locals);
            let rv = resolve_cond_atom(rhs, locals);
            if let (Ok(li), Ok(ri)) = (lv.parse::<i64>(), rv.parse::<i64>()) {
                return match cmp {
                    0 => li == ri,
                    1 => li != ri,
                    2 => li <= ri,
                    3 => li >= ri,
                    4 => li < ri,
                    _ => li > ri,
                };
            }
            return match cmp {
                0 => lv == rv,
                1 => lv != rv,
                _ => false,
            };
        }
    }
    resolve_cond_atom(c, locals) == "true"
}

#[cfg(test)]
mod tests {
    use super::serve;
    use std::io::Cursor;

    fn frame(body: &str) -> String {
        format!("Content-Length: {}\r\n\r\n{}", body.len(), body)
    }

    #[test]
    fn dap_initialize_launch_breakpoints_continue_and_exit() {
        let dir = std::env::temp_dir().join(format!("indra_dap_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let prog = dir.join("app.ind");
        std::fs::write(
            &prog,
            "fn main() {\n    let ans = 42\n    let y = ans + 1\n}\n",
        )
        .expect("write prog");
        let prog_str = prog.to_string_lossy();

        let init = r#"{"seq":1,"type":"request","command":"initialize","arguments":{"adapterID":"indra"}}"#;
        let launch = format!(
            "{{\"seq\":2,\"type\":\"request\",\"command\":\"launch\",\"arguments\":{{\"program\":\"{}\",\"stopOnEntry\":true}}}}",
            prog_str
        );
        let bps = format!(
            "{{\"seq\":3,\"type\":\"request\",\"command\":\"setBreakpoints\",\"arguments\":{{\"source\":{{\"path\":\"{}\"}},\"lines\":[2]}}}}",
            prog_str
        );
        let cfg = r#"{"seq":4,"type":"request","command":"configurationDone"}"#;
        let next1 = r#"{"seq":5,"type":"request","command":"next","arguments":{"threadId":1}}"#;
        let next2 = r#"{"seq":6,"type":"request","command":"next","arguments":{"threadId":1}}"#;
        let threads = r#"{"seq":7,"type":"request","command":"threads"}"#;
        let stack =
            r#"{"seq":8,"type":"request","command":"stackTrace","arguments":{"threadId":1}}"#;
        let scopes = r#"{"seq":9,"type":"request","command":"scopes","arguments":{"frameId":1}}"#;
        let vars = r#"{"seq":10,"type":"request","command":"variables","arguments":{"variablesReference":1}}"#;
        let eval = r#"{"seq":11,"type":"request","command":"evaluate","arguments":{"expression":"ans","frameId":1}}"#;
        let cont = r#"{"seq":12,"type":"request","command":"continue","arguments":{"threadId":1}}"#;
        let disc = r#"{"seq":13,"type":"request","command":"disconnect"}"#;

        let input = format!(
            "{}{}{}{}{}{}{}{}{}{}{}{}{}",
            frame(init),
            frame(&launch),
            frame(&bps),
            frame(cfg),
            frame(next1),
            frame(next2),
            frame(threads),
            frame(stack),
            frame(scopes),
            frame(vars),
            frame(eval),
            frame(cont),
            frame(disc)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("dap serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("\"event\":\"initialized\""));
        assert!(text.contains("\"verified\":true,\"line\":2"));
        assert!(text.contains("\"reason\":\"entry\""));
        assert!(text.contains("\"reason\":\"step\""));
        assert!(text.contains("\"name\":\"main\""));
        assert!(text.contains("\"name\":\"ans\",\"value\":\"42\""));
        assert!(text.contains("\"result\":\"42\""));
        assert!(text.contains("\"event\":\"exited\",\"body\":{\"exitCode\":0}"));
        assert!(text.contains("\"event\":\"terminated\""));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dap_hits_line_breakpoint_without_stop_on_entry() {
        let dir = std::env::temp_dir().join(format!("indra_dap_bp_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let prog = dir.join("bp.ind");
        std::fs::write(
            &prog,
            "fn main() {\n    let ans = 42\n    let y = ans + 1\n}\n",
        )
        .expect("write prog");
        let prog_str = prog.to_string_lossy();

        let init = r#"{"seq":1,"type":"request","command":"initialize","arguments":{"adapterID":"indra"}}"#;
        let launch = format!(
            "{{\"seq\":2,\"type\":\"request\",\"command\":\"launch\",\"arguments\":{{\"program\":\"{}\",\"stopOnEntry\":false}}}}",
            prog_str
        );
        let bps = format!(
            "{{\"seq\":3,\"type\":\"request\",\"command\":\"setBreakpoints\",\"arguments\":{{\"source\":{{\"path\":\"{}\"}},\"lines\":[3]}}}}",
            prog_str
        );
        let cfg = r#"{"seq":4,"type":"request","command":"configurationDone"}"#;
        let stack =
            r#"{"seq":5,"type":"request","command":"stackTrace","arguments":{"threadId":1}}"#;
        let eval = r#"{"seq":6,"type":"request","command":"evaluate","arguments":{"expression":"ans","frameId":1}}"#;
        let cont = r#"{"seq":7,"type":"request","command":"continue","arguments":{"threadId":1}}"#;
        let disc = r#"{"seq":8,"type":"request","command":"disconnect"}"#;

        let input = format!(
            "{}{}{}{}{}{}{}{}",
            frame(init),
            frame(&launch),
            frame(&bps),
            frame(cfg),
            frame(stack),
            frame(eval),
            frame(cont),
            frame(disc)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("dap serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("\"reason\":\"breakpoint\""));
        assert!(text.contains("\"line\":3"));
        assert!(text.contains("\"result\":\"42\""));
        assert!(text.contains("\"event\":\"exited\",\"body\":{\"exitCode\":0}"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dap_multiframe_stack_and_step_out() {
        let dir = std::env::temp_dir().join(format!("indra_dap_mf_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let prog = dir.join("mf.ind");
        std::fs::write(
            &prog,
            "fn helper(x: Int): Int {\n    let doubled = x * 2\n    doubled\n}\nfn main() {\n    let res = helper(21)\n    let done = res + 1\n}\n",
        )
        .expect("write prog");
        let prog_str = prog.to_string_lossy();

        let init = r#"{"seq":1,"type":"request","command":"initialize","arguments":{"adapterID":"indra"}}"#;
        let launch = format!(
            "{{\"seq\":2,\"type\":\"request\",\"command\":\"launch\",\"arguments\":{{\"program\":\"{}\",\"stopOnEntry\":false}}}}",
            prog_str
        );
        let bps = format!(
            "{{\"seq\":3,\"type\":\"request\",\"command\":\"setBreakpoints\",\"arguments\":{{\"source\":{{\"path\":\"{}\"}},\"lines\":[2]}}}}",
            prog_str
        );
        let cfg = r#"{"seq":4,"type":"request","command":"configurationDone"}"#;
        let stack1 =
            r#"{"seq":5,"type":"request","command":"stackTrace","arguments":{"threadId":1}}"#;
        let vars1 = r#"{"seq":6,"type":"request","command":"variables","arguments":{"variablesReference":1}}"#;
        let step_out =
            r#"{"seq":7,"type":"request","command":"stepOut","arguments":{"threadId":1}}"#;
        let stack2 =
            r#"{"seq":8,"type":"request","command":"stackTrace","arguments":{"threadId":1}}"#;
        let cont = r#"{"seq":9,"type":"request","command":"continue","arguments":{"threadId":1}}"#;
        let disc = r#"{"seq":10,"type":"request","command":"disconnect"}"#;

        let input = format!(
            "{}{}{}{}{}{}{}{}{}{}",
            frame(init),
            frame(&launch),
            frame(&bps),
            frame(cfg),
            frame(stack1),
            frame(vars1),
            frame(step_out),
            frame(stack2),
            frame(cont),
            frame(disc)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("dap serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("\"totalFrames\":2"));
        assert!(text.contains("\"name\":\"helper\""));
        assert!(text.contains("\"name\":\"x\",\"value\":\"21\""));
        assert!(text.contains("\"totalFrames\":1"));
        assert!(text.contains("\"event\":\"exited\",\"body\":{\"exitCode\":0}"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dap_conditional_breakpoint() {
        let dir = std::env::temp_dir().join(format!("indra_dap_cond_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let prog = dir.join("cond.ind");
        std::fs::write(
            &prog,
            "fn main() {\n    let mut i = 0\n    while i < 5 {\n        let cur = i\n        i = i + 1\n    }\n}\n",
        )
        .expect("write prog");
        let prog_str = prog.to_string_lossy();

        let init = r#"{"seq":1,"type":"request","command":"initialize","arguments":{"adapterID":"indra"}}"#;
        let launch = format!(
            "{{\"seq\":2,\"type\":\"request\",\"command\":\"launch\",\"arguments\":{{\"program\":\"{}\",\"stopOnEntry\":false}}}}",
            prog_str
        );
        let bps = format!(
            "{{\"seq\":3,\"type\":\"request\",\"command\":\"setBreakpoints\",\"arguments\":{{\"source\":{{\"path\":\"{}\"}},\"breakpoints\":[{{\"line\":4,\"condition\":\"i == 3\"}}]}}}}",
            prog_str
        );
        let cfg = r#"{"seq":4,"type":"request","command":"configurationDone"}"#;
        let eval = r#"{"seq":5,"type":"request","command":"evaluate","arguments":{"expression":"i","frameId":1}}"#;
        let cont = r#"{"seq":6,"type":"request","command":"continue","arguments":{"threadId":1}}"#;
        let disc = r#"{"seq":7,"type":"request","command":"disconnect"}"#;

        let input = format!(
            "{}{}{}{}{}{}{}",
            frame(init),
            frame(&launch),
            frame(&bps),
            frame(cfg),
            frame(eval),
            frame(cont),
            frame(disc)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("dap serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("\"reason\":\"breakpoint\""));
        assert!(text.contains("\"result\":\"3\""));
        assert!(text.contains("\"event\":\"exited\",\"body\":{\"exitCode\":0}"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dap_set_variable_and_data_watchpoint() {
        let dir = std::env::temp_dir().join(format!("indra_dap_watch_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let prog = dir.join("watch.ind");
        std::fs::write(
            &prog,
            "fn main() {\n    let mut x = 10\n    let mut y = 1\n    y = x + 5\n    let z = y * 2\n}\n",
        )
        .expect("write prog");
        let prog_str = prog.to_string_lossy();

        let init = r#"{"seq":1,"type":"request","command":"initialize","arguments":{"adapterID":"indra"}}"#;
        let launch = format!(
            "{{\"seq\":2,\"type\":\"request\",\"command\":\"launch\",\"arguments\":{{\"program\":\"{}\",\"stopOnEntry\":false}}}}",
            prog_str
        );
        let bps = format!(
            "{{\"seq\":3,\"type\":\"request\",\"command\":\"setBreakpoints\",\"arguments\":{{\"source\":{{\"path\":\"{}\"}},\"lines\":[4]}}}}",
            prog_str
        );
        let db_info = r#"{"seq":4,"type":"request","command":"dataBreakpointInfo","arguments":{"variablesReference":1,"name":"y"}}"#;
        let db_set = r#"{"seq":5,"type":"request","command":"setDataBreakpoints","arguments":{"breakpoints":[{"dataId":"y","accessType":"write"}]}}"#;
        let cfg = r#"{"seq":6,"type":"request","command":"configurationDone"}"#;
        let set_var = r#"{"seq":7,"type":"request","command":"setVariable","arguments":{"variablesReference":1,"name":"x","value":"100"}}"#;
        let cont1 = r#"{"seq":8,"type":"request","command":"continue","arguments":{"threadId":1}}"#;
        let eval_y = r#"{"seq":9,"type":"request","command":"evaluate","arguments":{"expression":"y","frameId":1}}"#;
        let cont2 =
            r#"{"seq":10,"type":"request","command":"continue","arguments":{"threadId":1}}"#;
        let disc = r#"{"seq":11,"type":"request","command":"disconnect"}"#;

        let input = format!(
            "{}{}{}{}{}{}{}{}{}{}{}",
            frame(init),
            frame(&launch),
            frame(&bps),
            frame(db_info),
            frame(db_set),
            frame(cfg),
            frame(set_var),
            frame(cont1),
            frame(eval_y),
            frame(cont2),
            frame(disc)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("dap serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("\"dataId\":\"y\""));
        assert!(text.contains("\"value\":\"100\""));
        assert!(text.contains("\"reason\":\"data breakpoint\""));
        assert!(text.contains("\"result\":\"105\""));
        assert!(text.contains("\"event\":\"exited\",\"body\":{\"exitCode\":0}"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dap_exception_breakpoint_on_panic() {
        let dir = std::env::temp_dir().join(format!("indra_dap_exc_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let prog = dir.join("exc.ind");
        std::fs::write(
            &prog,
            "fn main() {\n    let x = 7\n    assert(false, \"boom\")\n}\n",
        )
        .expect("write prog");
        let prog_str = prog.to_string_lossy();

        let init = r#"{"seq":1,"type":"request","command":"initialize","arguments":{"adapterID":"indra"}}"#;
        let launch = format!(
            "{{\"seq\":2,\"type\":\"request\",\"command\":\"launch\",\"arguments\":{{\"program\":\"{}\",\"stopOnEntry\":false}}}}",
            prog_str
        );
        let exc_bps = r#"{"seq":3,"type":"request","command":"setExceptionBreakpoints","arguments":{"filters":["panic"]}}"#;
        let cfg = r#"{"seq":4,"type":"request","command":"configurationDone"}"#;
        let exc_info =
            r#"{"seq":5,"type":"request","command":"exceptionInfo","arguments":{"threadId":1}}"#;
        let eval_x = r#"{"seq":6,"type":"request","command":"evaluate","arguments":{"expression":"x","frameId":1}}"#;
        let cont = r#"{"seq":7,"type":"request","command":"continue","arguments":{"threadId":1}}"#;
        let disc = r#"{"seq":8,"type":"request","command":"disconnect"}"#;

        let input = format!(
            "{}{}{}{}{}{}{}{}",
            frame(init),
            frame(&launch),
            frame(exc_bps),
            frame(cfg),
            frame(exc_info),
            frame(eval_x),
            frame(cont),
            frame(disc)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("dap serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("\"reason\":\"exception\""));
        assert!(text.contains("\"exceptionId\":\"panic\""));
        assert!(text.contains("boom"));
        assert!(text.contains("\"result\":\"7\""));
        assert!(text.contains("\"event\":\"exited\",\"body\":{\"exitCode\":101}"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dap_restart_loaded_sources_and_terminate_threads() {
        let dir = std::env::temp_dir().join(format!("indra_dap_rst_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let helper = dir.join("helper.ind");
        let prog = dir.join("main.ind");
        std::fs::write(&helper, "fn ok(): Int { 1 }\n").expect("write helper");
        std::fs::write(&prog, "import \"helper\"\nfn main() {\n    let a = 5\n}\n")
            .expect("write prog");
        let prog_str = prog.to_string_lossy();

        let init = r#"{"seq":1,"type":"request","command":"initialize","arguments":{"adapterID":"indra"}}"#;
        let launch = format!(
            "{{\"seq\":2,\"type\":\"request\",\"command\":\"launch\",\"arguments\":{{\"program\":\"{}\",\"stopOnEntry\":true}}}}",
            prog_str
        );
        let cfg = r#"{"seq":3,"type":"request","command":"configurationDone"}"#;
        let loaded = r#"{"seq":4,"type":"request","command":"loadedSources"}"#;
        let restart = r#"{"seq":5,"type":"request","command":"restart"}"#;
        let term = r#"{"seq":6,"type":"request","command":"terminateThreads","arguments":{"threadIds":[1]}}"#;
        let disc = r#"{"seq":7,"type":"request","command":"disconnect"}"#;

        let input = format!(
            "{}{}{}{}{}{}{}",
            frame(init),
            frame(&launch),
            frame(cfg),
            frame(loaded),
            frame(restart),
            frame(term),
            frame(disc)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("dap serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("\"name\":\"helper.ind\""));
        assert!(text.contains("\"command\":\"restart\",\"success\":true"));
        assert!(text.contains("\"command\":\"terminateThreads\",\"success\":true"));
        assert!(text.contains("\"event\":\"terminated\""));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dap_source_completions_and_breakpoint_locations() {
        let dir = std::env::temp_dir().join(format!("indra_dap_src_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let prog = dir.join("app.ind");
        std::fs::write(&prog, "fn helper(): Int { 1 }\nfn main() {\n    let counter = 9\n    let next_val = counter + 1\n}\n")
            .expect("write prog");
        let prog_str = prog.to_string_lossy();

        let init = r#"{"seq":1,"type":"request","command":"initialize","arguments":{"adapterID":"indra"}}"#;
        let launch = format!(
            "{{\"seq\":2,\"type\":\"request\",\"command\":\"launch\",\"arguments\":{{\"program\":\"{}\",\"stopOnEntry\":true}}}}",
            prog_str
        );
        let cfg = r#"{"seq":3,"type":"request","command":"configurationDone"}"#;
        let src_req = format!(
            "{{\"seq\":4,\"type\":\"request\",\"command\":\"source\",\"arguments\":{{\"source\":{{\"path\":\"{}\"}}}}}}",
            prog_str
        );
        let comp_req = r#"{"seq":5,"type":"request","command":"completions","arguments":{"frameId":1,"text":"cou","column":4}}"#;
        let bp_locs = format!(
            "{{\"seq\":6,\"type\":\"request\",\"command\":\"breakpointLocations\",\"arguments\":{{\"source\":{{\"path\":\"{}\"}},\"line\":1,\"endLine\":5}}}}",
            prog_str
        );
        let disc = r#"{"seq":7,"type":"request","command":"disconnect"}"#;

        let input = format!(
            "{}{}{}{}{}{}{}",
            frame(init),
            frame(&launch),
            frame(cfg),
            frame(&src_req),
            frame(comp_req),
            frame(&bp_locs),
            frame(disc)
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        serve(&mut reader, &mut out).expect("dap serve");
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("\"mimeType\":\"text/x-indra\""));
        assert!(text.contains("\"label\":\"counter\",\"type\":\"variable\""));
        assert!(text.contains("{\"line\":3},{\"line\":4}"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
