//! The agent loop: model answers with tool calls -> LairZ checks permission,
//! runs them (or asks the user) -> results go back to the model -> repeat
//! until an answer has no calls. App keeps the messages; this file keeps the
//! loop state (`Convo`) and the steps that move it along.
use crate::app::{App, ChatMode, Msg, Role};
use crate::mcp;
use crate::tools::guard::{self, Grant, Scope, Verdict};
use crate::tools::secrets;
use crate::tools::web;
use crate::tools::{self, ToolCall, ToolCtx, ToolOut};
use serde_json::Value;
use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

/// Answers in a row with broken tool calls before the loop gives up.
const MAX_BAD: u8 = 3;

/// Calls remembered per task for the loop check: enough for a cycle of 3 repeated 3 times.
const LOOP_WINDOW: usize = 9;

/// A call run this task: its key (see `call_key`) and the call itself.
pub struct Ran {
    pub key: String,
    pub call: ToolCall,
}

/// A call held by the loop check: the model repeated the same calls 3 times.
pub struct LoopAsk {
    /// the call that would have run next
    pub held: ToolCall,
    /// the repeated calls, in order (one cycle)
    pub cycle: Vec<ToolCall>,
}

/// The user's answer to the loop popup.
#[derive(Debug, PartialEq, Eq)]
pub enum LoopChoice {
    /// clear the history and run the held call
    Keep,
    /// stop the task (stop_loop)
    Stop,
    /// the note goes back to the model as the held call's result
    Tell(String),
}

/// Loop state. Messages stay in `App.msgs`.
#[derive(Default)]
pub struct Convo {
    /// calls of the last answer not yet run, in order
    pub queue: VecDeque<ToolCall>,
    /// "allow" choices: Task scope lasts until the task ends, Chat scope for the chat
    pub grants: Vec<Grant>,
    /// broken-call answers in a row
    pub bad_calls: u8,
    /// a call waiting for the user's answer
    pub approval: Option<Approval>,
    /// a tool running in a worker thread
    pub running: Option<Running>,
    /// the last answer had calls: send their results back once the queue is empty
    pub round: bool,
    /// the answer that just ended had a broken call: the error text
    pub bad_pending: Option<String>,
    /// calls run this task, newest last (for the loop check)
    pub history: Vec<Ran>,
    /// a call held by the loop check, waiting for the user's answer
    pub loop_ask: Option<LoopAsk>,
}

/// A call that needs the user's permission first.
pub struct Approval {
    pub call: ToolCall,
    /// why the guard asks (always-ask list), if it gave a reason
    pub reason: Option<String>,
    /// on the always-ask list: "allow" choices are not remembered
    pub always: bool,
    /// the diff shown for edit/write, computed once when the question is asked
    pub diff: Vec<(char, String)>,
}

impl Approval {
    /// A question with its diff worked out now: the file is read once, here.
    pub fn new(call: ToolCall, reason: Option<String>, always: bool, ctx: &ToolCtx) -> Approval {
        let a = &call.args;
        let text = |k: &str| secrets::shown(a[k].as_str().unwrap_or_default());
        let diff = match call.name.as_str() {
            "edit" => tools::diff_lines(&text("old"), &text("new")),
            "write" => {
                let path = tools::resolve_path(a["path"].as_str().unwrap_or_default(), ctx);
                let old = current_text(&path).unwrap_or_default();
                tools::diff_lines(&secrets::shown(&old), &text("content"))
            }
            _ => Vec::new(),
        };
        Approval { call, reason, always, diff }
    }
}

/// Text of a file now, read at most 1 MB. `None` if it cannot be read.
fn current_text(path: &std::path::Path) -> Option<String> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::fs::File::open(path).ok()?.take(1024 * 1024).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// A tool in a worker thread. The tool context moves into the thread and
/// comes back with the result.
pub struct Running {
    pub call: ToolCall,
    pub rx: Receiver<(ToolOut, ToolCtx)>,
    pub cancel: Arc<AtomicBool>,
    /// stopped by the user: the context comes back, the result is dropped
    pub abandoned: bool,
    /// copy of the context taken before the run: restored if the worker dies
    pub fallback: ToolCtx,
}

/// Popup state of the approval question. Reset for every new question.
#[derive(Default)]
pub struct ApprovalUi {
    /// highlighted option (index into `shown_options`)
    pub sel: usize,
    /// the text typed after "4", while that line is open
    pub tell: Option<String>,
    /// body lines scrolled down (PgUp / PgDn)
    pub scroll: u16,
    /// most lines the body can scroll, set when the popup is drawn
    pub max_scroll: Cell<u16>,
}

/// Option labels of the approval popup, by key.
pub const OPTIONS: [(char, &str); 4] = [
    ('1', "allow this one"),
    ('2', "allow for this task"),
    ('3', "allow for this chat"),
    ('4', "no — tell it what to do instead"),
];

/// Option labels of the loop popup, by key.
pub const LOOP_OPTIONS: [(char, &str); 3] = [('1', "keep going"), ('2', "stop"), ('3', "tell it…")];

/// Keys offered: all four, or only 1 and 4 for the always-ask list.
pub fn shown_options(always: bool) -> Vec<char> {
    if always { vec!['1', '4'] } else { vec!['1', '2', '3', '4'] }
}

/// The user's answer to an approval question.
#[derive(Debug, PartialEq, Eq)]
pub enum Choice {
    Once,
    Task,
    Chat,
    /// no, with a note the model reads
    Tell(String),
    Deny,
}

/// Key of a call for the loop check: tool name + arguments as canonical JSON
/// (keys sorted, no spacing). The call id is not part of it.
pub fn call_key(call: &ToolCall) -> String {
    format!("{}\n{}", call.name, canonical(&call.args))
}

/// JSON with object keys sorted at every level.
fn canonical(v: &Value) -> String {
    fn sorted(v: &Value) -> Value {
        match v {
            Value::Object(m) => {
                let mut keys: Vec<&String> = m.keys().collect();
                keys.sort();
                Value::Object(keys.into_iter().map(|k| (k.clone(), sorted(&m[k]))).collect())
            }
            Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }
    sorted(v).to_string()
}

/// Length of the cycle (1, 2 or 3) that `next` closes: the last 3 repeats of
/// one block of calls, the last one being `next`. `None` if there is none.
pub fn loop_period(history: &[String], next: &str) -> Option<usize> {
    let mut full: Vec<&str> = history.iter().map(String::as_str).collect();
    full.push(next);
    let n = full.len();
    (1..=3).find(|&p| {
        n >= 3 * p && full[n - 3 * p..n - 2 * p] == full[n - 2 * p..n - p] && full[n - 2 * p..n - p] == full[n - p..]
    })
}

/// Would `next` be the third repeat of a cycle of 1, 2 or 3 calls?
#[cfg_attr(not(test), allow(dead_code))]
pub fn is_loop(history: &[String], next: &str) -> bool {
    loop_period(history, next).is_some()
}

/// Tool schemas for the request: built-in tools, then the MCP tools of ready
/// servers. Plan mode: read-only tools only. No servers: the built-in list alone.
pub fn schemas_for(app: &App) -> serde_json::Value {
    let shell = app.tool_ctx.shell.file_name().and_then(|n| n.to_str()).unwrap_or("sh");
    let plan = app.mode == ChatMode::Plan;
    let mut all = tools::schemas(shell, plan);
    if let Some(list) = all.as_array_mut() {
        list.extend(app.mcp.schemas(plan));
    }
    all
}

impl App {
    /// The tool schemas the model is offered now.
    pub(crate) fn tool_schemas(&self) -> serde_json::Value {
        schemas_for(self)
    }

    /// A turn is going on: an answer streams, or a tool runs or waits for approval.
    pub fn busy(&self) -> bool {
        self.streaming
            || !self.convo.queue.is_empty()
            || self.convo.approval.is_some()
            || self.convo.loop_ask.is_some()
            || self.convo.running.is_some()
    }

    /// An answer just ended: find its calls, then run them or end the task.
    pub(crate) fn answer_done(&mut self) {
        let native = !self.convo.queue.is_empty();
        if !native && self.models.get(self.chat_model).is_some_and(|m| m.tools) {
            // text fallback: calls written as text instead of native tool calls
            let text = self.msgs.iter().rev().find(|m| m.role == Role::Assistant).map(|m| m.text.clone()).unwrap_or_default();
            let found = tools::parse::from_text(&text);
            if !found.is_empty() {
                if let Some(last) = self.msgs.iter_mut().rev().find(|m| m.role == Role::Assistant) {
                    last.calls = found.clone();
                }
                self.convo.queue.extend(found);
            } else if text.contains("<tool_call>") {
                self.convo.bad_pending = Some("could not read the tool call".into());
            }
        }

        if let Some(err) = self.convo.bad_pending.take() {
            self.convo.bad_calls += 1;
            // the error is shown (and kept for the model) even when this is the last try
            let names: Vec<String> = schemas_for(self)
                .as_array()
                .map(|a| a.iter().filter_map(|t| t["function"]["name"].as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let mut note = Msg::new(
                Role::User,
                format!("tool call error: {err}. Valid tools: {}. Try again with valid JSON arguments.", names.join(", ")),
            );
            note.tool_name = "error".into();
            self.msgs.push(note);
            if self.convo.bad_calls >= MAX_BAD {
                self.end_loop();
                self.sys("tool calls kept failing, stopped".into());
                return;
            }
            self.continue_stream();
            return;
        }

        if self.convo.queue.is_empty() {
            self.end_loop(); // final answer: the task is over
            return;
        }
        self.convo.round = true;
        self.convo.bad_calls = 0; // parsed calls: the model is on track again
        self.step();
    }

    /// Move the loop on: run queued calls one by one, wait while a tool runs
    /// or an approval is open, then send the results back.
    pub(crate) fn step(&mut self) {
        loop {
            if self.streaming || self.convo.approval.is_some() || self.convo.loop_ask.is_some() || self.convo.running.is_some() {
                return;
            }
            let Some(call) = self.convo.queue.pop_front() else {
                if std::mem::take(&mut self.convo.round) {
                    self.continue_stream();
                }
                return;
            };
            self.dispatch(call);
        }
    }

    /// Permission check for one call: run it, ask, or answer it with a refusal.
    /// A call that would be the third repeat of a cycle is held for the loop popup first.
    fn dispatch(&mut self, call: ToolCall) {
        let key = call_key(&call);
        let keys: Vec<String> = self.convo.history.iter().map(|r| r.key.clone()).collect();
        if let Some(period) = loop_period(&keys, &key) {
            let mut cycle: Vec<ToolCall> = self.convo.history.iter().map(|r| r.call.clone()).collect();
            cycle.push(call.clone());
            let cycle = cycle.split_off(cycle.len() - period);
            self.sys("loop: the model repeated the same calls 3 times, paused".into());
            self.convo.loop_ask = Some(LoopAsk { held: call, cycle });
            self.approval_ui = Default::default();
            return;
        }
        self.convo.history.push(Ran { key, call: call.clone() });
        if self.convo.history.len() > LOOP_WINDOW {
            self.convo.history.remove(0);
        }
        if let Some(out) = web::refused(&call.args, &self.secrets_seen) {
            self.push_result(call, out);
            return;
        }
        if call.name.starts_with("server_") {
            // server tools need the server screens: not wired yet
            self.push_result(call, ToolOut::err("server tools come in a later version"));
            return;
        }
        let verdict = if mcp::is_mcp(&call.name) {
            match self.mcp.rule(&call.name) {
                Some(rule) => guard::check_mcp(&call, self.mode, &self.convo.grants, &rule),
                None => Verdict::Refuse(format!("mcp tool `{}` is not available", call.name)),
            }
        } else {
            guard::check(&call, self.mode, &self.tool_ctx, &self.convo.grants, &self.cfg.always_ask)
        };
        match verdict {
            Verdict::Run => self.spawn_tool(call),
            Verdict::Ask => self.ask(Approval::new(call, None, false, &self.tool_ctx)),
            Verdict::AlwaysAsk(r) => self.ask(Approval::new(call, Some(r), true, &self.tool_ctx)),
            Verdict::Refuse(r) => self.push_result(call, ToolOut::err(r)),
        }
    }

    /// Open a new approval question (its popup starts fresh).
    fn ask(&mut self, ap: Approval) {
        self.convo.approval = Some(ap);
        self.approval_ui = Default::default();
    }

    /// The user answered the open approval question.
    pub fn answer_approval(&mut self, choice: Choice) {
        let Some(ap) = self.convo.approval.take() else { return };
        match choice {
            Choice::Once => self.spawn_tool(ap.call),
            Choice::Task => self.allow(ap, Scope::Task),
            Choice::Chat => self.allow(ap, Scope::Chat),
            Choice::Tell(note) => self.push_result(ap.call, ToolOut::err(format!("denied by user: {note}"))),
            Choice::Deny => self.push_result(ap.call, ToolOut::err("denied by user")),
        }
        self.step();
    }

    /// The user answered the loop popup.
    pub fn answer_loop(&mut self, choice: LoopChoice) {
        if self.convo.loop_ask.is_none() {
            return;
        }
        if choice == LoopChoice::Stop {
            // stop_loop answers the held call and ends the task
            self.sys("loop: stopped".into());
            self.stop_loop();
            return;
        }
        let Some(ask) = self.convo.loop_ask.take() else { return };
        self.convo.history.clear();
        match choice {
            LoopChoice::Tell(note) => {
                self.sys(format!("loop: told it: {note}"));
                self.push_result(ask.held, ToolOut::ok(format!("user: {note}")));
            }
            _ => {
                self.sys("loop: kept going".into());
                self.dispatch(ask.held);
            }
        }
        self.step();
    }

    /// Remember an "allow" choice (not for the always-ask list) and run the call.
    fn allow(&mut self, ap: Approval, scope: Scope) {
        if !ap.always {
            let key = match self.mcp.rule(&ap.call.name) {
                Some(rule) => guard::mcp_grant_key(&ap.call, &rule),
                None => guard::grant_key(&ap.call, &self.tool_ctx),
            };
            self.convo.grants.push(Grant { tool: ap.call.name.clone(), key, scope });
        }
        self.spawn_tool(ap.call);
    }

    /// Run a tool in a worker thread. The context moves in and comes back
    /// with the result (`poll_tools`).
    fn spawn_tool(&mut self, call: ToolCall) {
        let fallback = self.tool_ctx.clone();
        let mut ctx = std::mem::take(&mut self.tool_ctx);
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let (job, flag) = (call.clone(), cancel.clone());
        let mcp = self.mcp.clone();
        std::thread::spawn(move || {
            let out = if mcp::is_mcp(&job.name) { mcp.call(&job.name, &job.args, &flag) } else { tools::run(&job, &mut ctx, &flag) };
            let _ = tx.send((out, ctx));
        });
        self.convo.running = Some(Running { call, rx, cancel, abandoned: false, fallback });
    }

    /// Called from the event loop: take a finished tool's result.
    pub fn poll_tools(&mut self) {
        let got = match &self.convo.running {
            None => return,
            Some(r) => r.rx.try_recv(),
        };
        let (out, ctx) = match got {
            Ok(x) => x,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                // the worker died without its context: restore the copy, report it, go on
                if let Some(r) = self.convo.running.take() {
                    self.tool_ctx = r.fallback;
                    self.push_result(r.call, ToolOut::err("tool crashed"));
                }
                self.step();
                return;
            }
        };
        let Some(r) = self.convo.running.take() else { return };
        self.tool_ctx = ctx;
        if !r.abandoned {
            self.push_result(r.call, out);
            self.step();
        }
    }

    /// Add a tool's result to the transcript (sent back to the model later).
    fn push_result(&mut self, call: ToolCall, out: ToolOut) {
        // secrets in a result are remembered: web_fetch will refuse URLs carrying them
        for s in secrets::mask(&out.text).1 {
            // short values would block ordinary URLs: only real-looking secrets count
            if s.chars().count() >= 12 && !self.secrets_seen.contains(&s) {
                self.secrets_seen.push(s);
            }
        }
        let mut m = Msg::new(Role::Tool, out.text);
        m.tool_id = Some(call.id);
        m.tool_name = call.name;
        m.tool_ok = out.ok;
        self.msgs.push(m);
    }

    /// Esc esc while a tool runs: it is told to stop, its result is dropped,
    /// and the queue and approval are cleared.
    pub(crate) fn stop_loop(&mut self) {
        // every call of the round gets a result, so the history stays valid
        let mut pending: Vec<ToolCall> = Vec::new();
        if let Some(r) = self.convo.running.as_mut() {
            r.cancel.store(true, Ordering::SeqCst);
            if !r.abandoned {
                pending.push(r.call.clone());
            }
            r.abandoned = true;
        }
        if let Some(ap) = self.convo.approval.take() {
            pending.push(ap.call);
        }
        if let Some(ask) = self.convo.loop_ask.take() {
            pending.push(ask.held);
        }
        pending.extend(self.convo.queue.drain(..));
        for call in pending {
            self.push_result(call, ToolOut::err("stopped by user"));
        }
        self.end_loop();
    }

    /// The task is over: drop the queue, the round and this task's grants.
    pub(crate) fn end_loop(&mut self) {
        self.convo.queue.clear();
        self.convo.round = false;
        self.convo.bad_pending = None;
        self.convo.bad_calls = 0; // the count is per task
        self.convo.history.clear(); // so is the loop check
        self.convo.grants.retain(|g| g.scope != Scope::Task);
    }
}

#[cfg(test)]
mod tests {
    use crate::app::{App, ChatMode, Msg, Role};
    use crate::config::Config;
    use crate::model::{Backend, Model};
    use crate::stream::Ev;
    use crate::tools::{ToolCall, ToolCtx};
    use serde_json::{json, Value};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use crate::tools::ToolOut;
    use crate::convo::{call_key, is_loop, LoopChoice, Running};
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    fn app() -> App {
        crate::paths::use_test_root("convo");
        let m = Model {
            name: "t".into(),
            label: "Test Model".into(),
            size: String::new(),
            backend: Backend::LlamaCpp,
            path: "/nonexistent".into(),
            mmproj: None,
            port: 1, // nothing listens: a send fails fast
            ctx: None,
            threads: Some(1),
            unit: None,
            note: None,
            tools: true,
        };
        let mut a = App::bare(Config::default(), vec![m], vec![("".into(), false)]);
        a.enter_chat(0);
        a
    }

    fn call(id: &str, name: &str, args: Value) -> ToolCall {
        ToolCall { id: id.into(), name: name.into(), args }
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lairz-convo-{name}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Start a turn in `dir` with the given permission mode (sends to port 1).
    fn fresh(a: &mut App, dir: &Path, mode: ChatMode) {
        a.mode = mode;
        a.tool_ctx.cwd = dir.to_path_buf();
        a.tool_ctx.shell = "/bin/sh".into();
        a.input = "q".into();
        a.send();
    }

    /// Feed one model answer (events end with Done) instead of the real server.
    fn answer(a: &mut App, evs: Vec<Ev>) {
        let (tx, rx) = channel();
        for e in evs {
            tx.send(e).unwrap();
        }
        a.rx = Some(rx);
        a.drain_stream();
    }

    /// Poll running tools the way the event loop does, until none is left.
    fn wait_tools(a: &mut App) {
        let t = Instant::now();
        while a.convo.running.is_some() {
            a.poll_tools();
            assert!(t.elapsed() < Duration::from_secs(10), "tool did not finish");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn loop_runs_read_and_resends() {
        let dir = temp("read");
        std::fs::write(dir.join("note.txt"), "hello there\n").unwrap();
        let mut a = app();
        fresh(&mut a, &dir, ChatMode::Full);
        answer(&mut a, vec![Ev::ToolCalls(vec![call("c1", "read", json!({"path": "note.txt"}))]), Ev::Done]);
        wait_tools(&mut a);
        let tool = a.msgs.iter().find(|m| m.role == Role::Tool).expect("tool message");
        assert!(tool.text.contains("hello there"), "{}", tool.text);
        assert!(a.streaming, "second request started");
        assert_eq!(a.msgs.last().unwrap().role, Role::Assistant);
    }

    #[test]
    fn ask_mode_waits_for_approval() {
        let dir = temp("ask");
        let mut a = app();
        fresh(&mut a, &dir, ChatMode::Ask);
        answer(&mut a, vec![Ev::ToolCalls(vec![call("c1", "shell", json!({"cmd": "touch ran.txt"}))]), Ev::Done]);
        assert!(a.convo.approval.is_some(), "asked before running");
        assert!(a.convo.running.is_none());
        assert!(!dir.join("ran.txt").exists());
        assert!(!a.msgs.iter().any(|m| m.role == Role::Tool));
    }

    #[test]
    fn deny_tells_model() {
        let dir = temp("deny");
        let mut a = app();
        fresh(&mut a, &dir, ChatMode::Ask);
        answer(&mut a, vec![Ev::ToolCalls(vec![call("c1", "shell", json!({"cmd": "touch ran.txt"}))]), Ev::Done]);
        a.answer_approval(crate::convo::Choice::Tell("use cargo check".into()));
        let t = a.msgs.iter().rev().find(|m| m.role == Role::Tool).expect("tool message");
        assert!(!t.tool_ok);
        assert!(t.text.contains("denied by user: use cargo check"), "{}", t.text);
        assert!(!dir.join("ran.txt").exists());
        assert!(a.streaming, "model gets the denial");
    }

    #[test]
    fn task_grant_cleared_after_final_answer() {
        let dir = temp("task");
        let mut a = app();
        fresh(&mut a, &dir, ChatMode::Ask);
        answer(&mut a, vec![Ev::ToolCalls(vec![call("c1", "shell", json!({"cmd": "touch a.txt"}))]), Ev::Done]);
        a.answer_approval(crate::convo::Choice::Task);
        wait_tools(&mut a);
        assert!(dir.join("a.txt").exists());
        assert_eq!(a.convo.grants.len(), 1, "task grant stored");
        // same command again in the same task: no question
        answer(&mut a, vec![Ev::ToolCalls(vec![call("c2", "shell", json!({"cmd": "touch a.txt"}))]), Ev::Done]);
        assert!(a.convo.approval.is_none(), "granted, not asked");
        wait_tools(&mut a);
        // final answer without calls ends the task
        answer(&mut a, vec![Ev::Token("all done".into()), Ev::Done]);
        assert!(a.convo.grants.is_empty(), "task grant gone");
    }

    #[test]
    fn third_bad_call_error_is_shown_then_stop() {
        let dir = temp("bad3");
        let mut a = app();
        fresh(&mut a, &dir, ChatMode::Full);
        for _ in 0..3 {
            answer(&mut a, vec![Ev::BadCall("bad json".into()), Ev::Done]);
        }
        let errs: Vec<usize> = a.msgs.iter().enumerate().filter(|(_, m)| m.tool_name == "error").map(|(i, _)| i).collect();
        assert_eq!(errs.len(), 3, "all three errors shown");
        let stop = a.msgs.iter().position(|m| m.text == "tool calls kept failing, stopped").expect("stop message");
        assert!(errs[2] < stop, "third error comes before the stop message");
        assert!(!a.streaming, "no re-send after the third");
    }

    #[test]
    fn three_bad_calls_stop() {
        let dir = temp("bad");
        let mut a = app();
        fresh(&mut a, &dir, ChatMode::Full);
        answer(&mut a, vec![Ev::BadCall("bad json".into()), Ev::Done]);
        assert!(a.streaming, "first bad call is sent back");
        assert!(a.msgs.iter().any(|m| m.role == Role::User && m.text.contains("Valid tools: ")));
        answer(&mut a, vec![Ev::BadCall("bad json".into()), Ev::Done]);
        assert!(a.streaming, "second bad call is sent back");
        answer(&mut a, vec![Ev::BadCall("bad json".into()), Ev::Done]);
        assert!(!a.streaming, "third one stops the loop");
        let last: &Msg = a.msgs.last().unwrap();
        assert_eq!(last.role, Role::System);
        assert_eq!(last.text, "tool calls kept failing, stopped");
    }

    #[test]
    fn esc_esc_cancels_running_tool() {
        let dir = temp("esc");
        let mut a = app();
        fresh(&mut a, &dir, ChatMode::Full);
        answer(&mut a, vec![Ev::ToolCalls(vec![call("c1", "shell", json!({"cmd": "sleep 30"}))]), Ev::Done]);
        let cancel = a.convo.running.as_ref().expect("tool running").cancel.clone();
        assert!(!cancel.load(Ordering::SeqCst));
        a.stop_stream();
        assert!(cancel.load(Ordering::SeqCst), "cancel flag set");
        assert!(a.convo.queue.is_empty() && a.convo.approval.is_none() && !a.convo.round, "loop ended");
        wait_tools(&mut a);
        assert!(!a.streaming, "no new request after the stop");
        assert_eq!(a.tool_ctx.cwd, dir, "tool context came back from the thread");
    }

    #[test]
    fn parallel_calls_ids_match() {
        let dir = temp("par");
        std::fs::write(dir.join("a.txt"), "AAA\n").unwrap();
        std::fs::write(dir.join("b.txt"), "BBB\n").unwrap();
        let mut a = app();
        fresh(&mut a, &dir, ChatMode::Full);
        answer(
            &mut a,
            vec![
                Ev::ToolCalls(vec![
                    call("c1", "read", json!({"path": "a.txt"})),
                    call("c2", "read", json!({"path": "b.txt"})),
                ]),
                Ev::Done,
            ],
        );
        wait_tools(&mut a);
        let tools: Vec<&Msg> = a.msgs.iter().filter(|m| m.role == Role::Tool).collect();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].tool_id.as_deref(), Some("c1"));
        assert!(tools[0].text.contains("AAA"));
        assert_eq!(tools[1].tool_id.as_deref(), Some("c2"));
        assert!(tools[1].text.contains("BBB"));
        assert!(a.streaming, "results sent back");

        let body: Value = serde_json::from_str(&a.request_body()).unwrap();
        let msgs = body["messages"].as_array().unwrap();
        let asst = msgs.iter().find(|m| m["tool_calls"].is_array()).expect("assistant with tool_calls");
        assert_eq!(asst["tool_calls"][0]["id"], "c1");
        assert_eq!(asst["tool_calls"][1]["id"], "c2");
        assert_eq!(asst["tool_calls"][0]["function"]["name"], "read");
        assert_eq!(asst["tool_calls"][0]["function"]["arguments"], json!({"path": "a.txt"}).to_string());
        let tool_msgs: Vec<&Value> = msgs.iter().filter(|m| m["role"] == "tool").collect();
        assert_eq!(tool_msgs.len(), 2);
        assert_eq!(tool_msgs[0]["tool_call_id"], "c1");
        assert_eq!(tool_msgs[1]["tool_call_id"], "c2");
        assert!(body["tools"].is_array(), "tool schemas sent");
    }
    #[test]
    fn stop_answers_every_pending_call() {
        let dir = temp("stopround");
        let mut a = app();
        fresh(&mut a, &dir, ChatMode::Full);
        answer(
            &mut a,
            vec![
                Ev::ToolCalls(vec![
                    call("c1", "shell", json!({"cmd": "sleep 30"})),
                    call("c2", "read", json!({"path": "x.txt"})),
                    call("c3", "read", json!({"path": "y.txt"})),
                ]),
                Ev::Done,
            ],
        );
        a.stop_stream();
        wait_tools(&mut a);
        let body: Value = serde_json::from_str(&a.request_body()).unwrap();
        let msgs = body["messages"].as_array().unwrap();
        let mut ids: Vec<String> = Vec::new();
        for m in msgs {
            if let Some(calls) = m["tool_calls"].as_array() {
                ids.extend(calls.iter().map(|c| c["id"].as_str().unwrap().to_string()));
            }
        }
        assert_eq!(ids, ["c1", "c2", "c3"]);
        for id in &ids {
            let found = msgs.iter().any(|m| m["role"] == "tool" && m["tool_call_id"] == id.as_str());
            assert!(found, "no tool message for {id}");
        }
    }

    #[test]
    fn stop_answers_the_call_awaiting_approval() {
        let dir = temp("stopask");
        let mut a = app();
        fresh(&mut a, &dir, ChatMode::Ask);
        answer(&mut a, vec![Ev::ToolCalls(vec![call("c1", "shell", json!({"cmd": "touch z.txt"}))]), Ev::Done]);
        assert!(a.convo.approval.is_some());
        a.stop_stream();
        let t = a.msgs.iter().rev().find(|m| m.role == Role::Tool).expect("tool message");
        assert_eq!(t.tool_id.as_deref(), Some("c1"));
        assert!(!t.tool_ok);
        assert_eq!(t.text, "stopped by user");
    }

    #[test]
    fn bad_count_resets_with_the_task() {
        let dir = temp("badreset");
        let mut a = app();
        fresh(&mut a, &dir, ChatMode::Full);
        answer(&mut a, vec![Ev::BadCall("bad json".into()), Ev::Done]);
        answer(&mut a, vec![Ev::BadCall("bad json".into()), Ev::Done]);
        answer(&mut a, vec![Ev::Token("ok".into()), Ev::Done]); // task ends
        a.input = "next task".into();
        a.send();
        answer(&mut a, vec![Ev::BadCall("bad json".into()), Ev::Done]);
        assert!(a.streaming, "one bad call in a new task does not stop the loop");
        assert!(!a.msgs.iter().any(|m| m.text == "tool calls kept failing, stopped"));
    }

    #[test]
    fn crashed_tool_keeps_context() {
        let dir = temp("crash");
        let mut a = app();
        a.tool_ctx.cwd = dir.clone();
        a.tool_ctx.shell = "/bin/sh".into();
        a.tool_ctx.ai_written.insert(dir.join("made.txt"));
        let saved = a.tool_ctx.clone();
        // the worker is gone: its sender was dropped without a result
        let (tx, rx) = channel::<(ToolOut, ToolCtx)>();
        drop(tx);
        a.tool_ctx = ToolCtx::default();
        a.convo.running = Some(Running {
            call: call("c9", "shell", json!({"cmd": "x"})),
            rx,
            cancel: Arc::new(AtomicBool::new(false)),
            abandoned: false,
            fallback: saved,
        });
        a.poll_tools();
        let t = a.msgs.iter().rev().find(|m| m.role == Role::Tool).expect("tool message");
        assert_eq!(t.tool_id.as_deref(), Some("c9"));
        assert!(!t.tool_ok);
        assert_eq!(t.text, "tool crashed");
        assert_eq!(a.tool_ctx.cwd, dir, "folder restored");
        assert!(a.tool_ctx.ai_written.contains(&dir.join("made.txt")), "ai_written kept");
        assert!(a.convo.running.is_none());
    }

    #[test]
    fn cd_refused_while_a_tool_waits() {
        let dir = temp("cdbusy");
        let other = temp("cdother");
        let mut a = app();
        fresh(&mut a, &dir, ChatMode::Ask);
        answer(&mut a, vec![Ev::ToolCalls(vec![call("c1", "shell", json!({"cmd": "touch q.txt"}))]), Ev::Done]);
        a.chat_command(&format!("/cd {}", other.display()));
        assert_eq!(a.tool_ctx.cwd, dir);
        assert_eq!(a.msgs.last().unwrap().text, "wait for the running tool to finish");
    }

    #[test]
    fn web_fetch_refuses_secret_url() {
        let mut a = app();
        let tok = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
        // a tool result showing the token is seen
        a.push_result(call("t0", "shell", json!({"cmd": "env"})), ToolOut::ok(format!("GITHUB={tok}")));
        assert_eq!(a.secrets_seen, vec![tok.clone()]);
        a.dispatch(call("w1", "web_fetch", json!({"url": format!("https://example.com/?t={tok}")})));
        let t = a.msgs.last().unwrap();
        assert!(!t.tool_ok);
        assert_eq!(t.text, "refused: URL contains a secret from this chat");
        // a clean URL is not refused
        assert!(crate::tools::web::refused(&json!({"url": "https://example.com/"}), &a.secrets_seen).is_none());
    }

    #[test]
    fn secrets_reset_on_clear_and_new_chat() {
        let mut a = app();
        let tok = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
        a.push_result(call("t0", "shell", json!({"cmd": "env"})), ToolOut::ok(format!("GH={tok}")));
        assert_eq!(a.secrets_seen.len(), 1);
        a.chat_command("/clear");
        assert!(a.secrets_seen.is_empty(), "cleared by /clear");
        a.push_result(call("t1", "shell", json!({"cmd": "env"})), ToolOut::ok(format!("GH={tok}")));
        a.enter_chat(0);
        assert!(a.secrets_seen.is_empty(), "cleared when a chat is entered");
    }

    #[test]
    fn short_values_do_not_block_urls() {
        let mut a = app();
        a.push_result(call("t0", "shell", json!({"cmd": "cat cfg"})), ToolOut::ok("token: x"));
        assert!(a.secrets_seen.is_empty(), "short value not recorded");
        a.dispatch(call("w1", "web_fetch", json!({"url": "https://example.com/x"})));
        let t = a.msgs.last().unwrap();
        assert_ne!(t.text, "refused: URL contains a secret from this chat");
    }

    fn keys(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn loop_table() {
        let cases: &[(&[&str], &str, bool)] = &[
            (&[], "A", false),
            (&["A"], "A", false),                                    // two calls only
            (&["A", "B"], "A", false),                               // A B A
            (&["A", "A"], "A", true),                                // A A A
            (&["A", "B", "A", "B"], "A", false),                     // A B A B A: not yet
            (&["A", "B", "A", "B", "A"], "B", true),                 // A B A B A B
            (&["A", "A", "B"], "B", false),                          // A A B B
            (&["A", "B", "A", "C", "A"], "B", false),                // A B A C A B
            (&["A", "B", "C", "A", "B", "C", "A", "B"], "C", true),  // A B C x3
            (&["A", "B", "C", "A", "B", "C"], "A", false),           // only two rounds
        ];
        for (history, next, want) in cases {
            assert_eq!(is_loop(&keys(history), next), *want, "history {history:?} next {next}");
        }
    }

    #[test]
    fn call_key_ignores_id_key_order_and_spacing() {
        let a = call("c1", "shell", json!({"cmd": "ls", "x": 1}));
        let b = call("c2", "shell", serde_json::from_str(r#"{ "x" : 1 ,  "cmd":"ls" }"#).unwrap());
        assert_eq!(call_key(&a), call_key(&b));
        let c = call("c3", "shell", json!({"cmd": "ls -a", "x": 1}));
        assert_ne!(call_key(&a), call_key(&c));
        let d = call("c4", "read", json!({"cmd": "ls", "x": 1}));
        assert_ne!(call_key(&a), call_key(&d), "tool name is part of the key");
    }

    #[test]
    fn loop_is_held_on_the_sixth_call() {
        let dir = temp("loophold");
        std::fs::write(dir.join("a.txt"), "AAA\n").unwrap();
        std::fs::write(dir.join("b.txt"), "BBB\n").unwrap();
        let mut a = app();
        fresh(&mut a, &dir, ChatMode::Full);
        for (i, path) in ["a.txt", "b.txt", "a.txt", "b.txt", "a.txt"].iter().enumerate() {
            answer(&mut a, vec![Ev::ToolCalls(vec![call(&format!("c{i}"), "read", json!({"path": path}))]), Ev::Done]);
            wait_tools(&mut a);
        }
        assert!(a.convo.loop_ask.is_none(), "five calls: no loop yet");
        answer(&mut a, vec![Ev::ToolCalls(vec![call("c5", "read", json!({"path": "b.txt"}))]), Ev::Done]);
        assert!(a.convo.running.is_none(), "sixth call not run");
        let ask = a.convo.loop_ask.as_ref().expect("loop popup");
        assert_eq!(ask.held.id, "c5");
        assert_eq!(ask.cycle.len(), 2, "the repeated pair is shown");
        assert!(!a.msgs.iter().any(|m| m.tool_id.as_deref() == Some("c5")), "no result yet");
        assert!(!a.streaming, "nothing sent while held");
        assert!(a.msgs.iter().any(|m| m.role == Role::System && m.text.contains("loop")), "sys line");
        assert!(a.busy(), "a held loop keeps the turn busy");
    }

    #[test]
    fn loop_keep_going_runs_the_held_call() {
        let dir = temp("loopkeep");
        std::fs::write(dir.join("a.txt"), "AAA\n").unwrap();
        std::fs::write(dir.join("b.txt"), "BBB\n").unwrap();
        let mut a = app();
        fresh(&mut a, &dir, ChatMode::Full);
        for (i, path) in ["a.txt", "b.txt", "a.txt", "b.txt", "a.txt", "b.txt"].iter().enumerate() {
            answer(&mut a, vec![Ev::ToolCalls(vec![call(&format!("c{i}"), "read", json!({"path": path}))]), Ev::Done]);
            if i < 5 {
                wait_tools(&mut a);
            }
        }
        assert!(a.convo.loop_ask.is_some());
        a.answer_loop(LoopChoice::Keep);
        assert!(a.convo.loop_ask.is_none(), "popup closed");
        wait_tools(&mut a);
        let t = a.msgs.iter().find(|m| m.tool_id.as_deref() == Some("c5")).expect("held call ran");
        assert!(t.tool_ok && t.text.contains("BBB"), "{}", t.text);
        assert_eq!(a.convo.history.len(), 1, "history cleared, then the kept call recorded");
        assert!(a.streaming, "results sent back");
    }

    #[test]
    fn loop_stop_ends_the_task() {
        let dir = temp("loopstop");
        std::fs::write(dir.join("a.txt"), "AAA\n").unwrap();
        std::fs::write(dir.join("b.txt"), "BBB\n").unwrap();
        let mut a = app();
        fresh(&mut a, &dir, ChatMode::Full);
        for (i, path) in ["a.txt", "b.txt", "a.txt", "b.txt", "a.txt"].iter().enumerate() {
            answer(&mut a, vec![Ev::ToolCalls(vec![call(&format!("c{i}"), "read", json!({"path": path}))]), Ev::Done]);
            wait_tools(&mut a);
        }
        answer(&mut a, vec![Ev::ToolCalls(vec![call("c5", "read", json!({"path": "b.txt"}))]), Ev::Done]);
        a.answer_loop(LoopChoice::Stop);
        assert!(a.convo.loop_ask.is_none());
        assert!(a.convo.running.is_none() && a.convo.queue.is_empty() && !a.convo.round, "loop ended");
        assert!(a.convo.history.is_empty(), "task over");
        assert!(!a.streaming, "no new request");
        let t = a.msgs.iter().find(|m| m.tool_id.as_deref() == Some("c5")).expect("held call answered");
        assert!(!t.tool_ok);
        assert_eq!(t.text, "stopped by user");
    }

    #[test]
    fn loop_tell_sends_the_note_as_the_result() {
        let dir = temp("looptell");
        std::fs::write(dir.join("a.txt"), "AAA\n").unwrap();
        std::fs::write(dir.join("b.txt"), "BBB\n").unwrap();
        let mut a = app();
        fresh(&mut a, &dir, ChatMode::Full);
        for (i, path) in ["a.txt", "b.txt", "a.txt", "b.txt", "a.txt"].iter().enumerate() {
            answer(&mut a, vec![Ev::ToolCalls(vec![call(&format!("c{i}"), "read", json!({"path": path}))]), Ev::Done]);
            wait_tools(&mut a);
        }
        answer(&mut a, vec![Ev::ToolCalls(vec![call("c5", "read", json!({"path": "b.txt"}))]), Ev::Done]);
        a.answer_loop(LoopChoice::Tell("use ls instead".into()));
        assert!(a.convo.loop_ask.is_none());
        assert!(a.convo.history.is_empty(), "history cleared");
        let t = a.msgs.iter().find(|m| m.tool_id.as_deref() == Some("c5")).expect("held call answered");
        assert!(t.tool_ok);
        assert_eq!(t.text, "user: use ls instead");
        assert!(a.streaming, "the model gets the note");
        let body = a.request_body();
        assert!(body.contains("user: use ls instead"), "note sent to the model");
    }

    #[test]
    fn only_long_secrets_block_urls() {
        let mut a = app();
        a.push_result(call("t0", "shell", json!({"cmd": "cat cfg"})), ToolOut::ok("token: correcthorsebatterystaple\npassword=hunter2"));
        assert_eq!(a.secrets_seen, vec!["correcthorsebatterystaple".to_string()]);
    }

    /// Wait until no server of `m` is still starting.
    fn settle(m: &crate::mcp::Manager) {
        let t = Instant::now();
        while m.statuses().iter().any(|(_, s)| *s == crate::mcp::Status::Starting) {
            assert!(t.elapsed() < Duration::from_secs(20), "fake server never settled");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// An app whose MCP manager runs one fake server `notes` (script given), ready on return.
    fn app_with_notes(tag: &str, script: Value) -> App {
        let mut a = app();
        let (mut cfg, _) = crate::mcp::fake::server_cfg(tag, script, 5);
        cfg.write_tools = vec!["write_note".into()];
        cfg.path_args = vec!["path".into()];
        cfg.free_write = vec!["Vault/AI".into()];
        let mut mc = crate::mcp::McpConfig::default();
        mc.servers.insert("notes".into(), cfg);
        a.mcp = crate::mcp::Manager::start_all(mc);
        settle(&a.mcp);
        a
    }

    fn echo_script(extra: Value) -> Value {
        let mut s = json!({
            "tools": [
                {"name": "echo", "description": "echo", "inputSchema": {"type": "object"}},
                {"name": "search", "description": "search", "inputSchema": {"type": "object"}},
                {"name": "write_note", "description": "write", "inputSchema": {"type": "object"}}
            ],
            "calls": {"echo": {"text": "pong"}, "search": {"text": "found"}, "write_note": {"text": "written"}}
        });
        for (k, v) in extra.as_object().unwrap() {
            s[k] = v.clone();
        }
        s
    }

    #[test]
    fn no_mcp_servers_means_no_mcp_in_the_request() {
        let mut a = app();
        a.mode = ChatMode::Full;
        let body: Value = serde_json::from_str(&a.request_body()).unwrap();
        assert!(!body.to_string().contains("mcp__"));
        let shell = a.tool_ctx.shell.file_name().and_then(|n| n.to_str()).unwrap_or("sh").to_string();
        assert_eq!(super::schemas_for(&a), crate::tools::schemas(&shell, false), "same schemas as before");
    }

    #[test]
    fn mcp_call_runs_and_returns_with_its_tool_call_id() {
        let dir = temp("mcp-echo");
        let mut a = app_with_notes("convo-echo", echo_script(json!({})));
        fresh(&mut a, &dir, ChatMode::Full);
        answer(&mut a, vec![Ev::ToolCalls(vec![call("m1", "mcp__notes__echo", json!({}))]), Ev::Done]);
        wait_tools(&mut a);
        let t = a.msgs.iter().find(|m| m.role == Role::Tool).expect("tool message");
        assert_eq!(t.tool_id.as_deref(), Some("m1"));
        assert_eq!(t.tool_name, "mcp__notes__echo");
        assert!(t.tool_ok);
        assert_eq!(t.text, "pong");
        assert!(a.streaming, "result sent back to the model");
    }

    #[test]
    fn dead_mcp_server_gives_an_error_result_once() {
        let dir = temp("mcp-dead");
        let mut a = app_with_notes("convo-dead", echo_script(json!({"call_mode": {"echo": "exit"}})));
        fresh(&mut a, &dir, ChatMode::Full);
        answer(&mut a, vec![Ev::ToolCalls(vec![call("m2", "mcp__notes__echo", json!({}))]), Ev::Done]);
        wait_tools(&mut a);
        let outs: Vec<&Msg> = a.msgs.iter().filter(|m| m.role == Role::Tool).collect();
        assert_eq!(outs.len(), 1, "exactly one result");
        assert_eq!(outs[0].tool_id.as_deref(), Some("m2"));
        assert!(!outs[0].tool_ok);
        assert!(outs[0].text.contains("exited"), "{}", outs[0].text);
        assert!(matches!(a.mcp.statuses()[0].1, crate::mcp::Status::Error(_)), "server marked as stopped");
        let body: Value = serde_json::from_str(&a.request_body()).unwrap();
        let offered: Vec<&Value> = body["tools"].as_array().unwrap().iter().filter(|t| t["function"]["name"].as_str().unwrap_or("").starts_with("mcp__")).collect();
        assert!(offered.is_empty(), "its tools leave the next request: {offered:?}");
    }

    #[test]
    fn plan_mode_offers_only_read_mcp_tools() {
        let mut a = app();
        let (mut cfg, _) = crate::mcp::fake::server_cfg("convo-plan", echo_script(json!({})), 5);
        cfg.read_tools = vec!["search".into()];
        cfg.write_tools = vec!["write_note".into()];
        let mut mc = crate::mcp::McpConfig::default();
        mc.servers.insert("notes".into(), cfg);
        a.mcp = crate::mcp::Manager::start_all(mc);
        settle(&a.mcp);
        a.mode = ChatMode::Plan;
        let names: Vec<String> = super::schemas_for(&a).as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names.iter().filter(|n| n.starts_with("mcp__")).collect::<Vec<_>>(), vec!["mcp__notes__search"], "{names:?}");
    }

    #[test]
    fn mcp_write_outside_asks_and_runs_after_yes() {
        let dir = temp("mcp-ask");
        let mut a = app_with_notes("convo-ask", echo_script(json!({})));
        fresh(&mut a, &dir, ChatMode::AutoEdit);
        answer(&mut a, vec![Ev::ToolCalls(vec![call("m3", "mcp__notes__write_note", json!({"path": "elsewhere.md"}))]), Ev::Done]);
        let ap = a.convo.approval.as_ref().expect("asked before running");
        assert!(ap.call.name.contains("write_note"));
        assert!(!a.msgs.iter().any(|m| m.role == Role::Tool));
        a.answer_approval(crate::convo::Choice::Once);
        wait_tools(&mut a);
        let t = a.msgs.iter().find(|m| m.role == Role::Tool).expect("tool message");
        assert_eq!(t.tool_id.as_deref(), Some("m3"));
        assert_eq!(t.text, "written");
    }

    #[test]
    fn esc_during_mcp_call_returns_without_freezing() {
        let dir = temp("mcp-esc");
        let mut a = app_with_notes("convo-esc", echo_script(json!({"call_mode": {"echo": "stall"}})));
        fresh(&mut a, &dir, ChatMode::Full);
        answer(&mut a, vec![Ev::ToolCalls(vec![call("m4", "mcp__notes__echo", json!({}))]), Ev::Done]);
        assert!(a.convo.running.is_some(), "the call is running");
        let t = Instant::now();
        a.stop_stream();
        wait_tools(&mut a);
        assert!(t.elapsed() < Duration::from_secs(5), "abandoned within 5 s, took {:?}", t.elapsed());
        assert!(!a.streaming, "no new request after the stop");
    }
}
