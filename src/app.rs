use crate::config::Config;
use crate::model::Model;
use crate::stats;
use crate::stream;
use std::sync::mpsc::Receiver;

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum Screen {
    Menu,
    Settings,
    Stats,
    Chat,
    /// look editor / setup wizard (setup.rs)
    Wizard,
    /// profile manager (setup.rs)
    Profiles,
    /// skills page
    Skills,
}

/// State of the skills page.
pub struct SkillsPage {
    /// read when the page opens and after every change
    pub rows: Vec<crate::skills::Entry>,
    pub idx: usize,
    /// the git URL being typed (`a`)
    pub url: Option<String>,
    /// the delete question is open
    pub confirm: bool,
    /// a clone or pull running in the background
    pub job: Option<std::sync::mpsc::Receiver<crate::skills::AddReport>>,
    /// progress or result of add / update / import
    pub report: Vec<String>,
    /// where esc goes back to
    pub from: Screen,
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum Role {
    User,
    Assistant,
    System,
    /// result of a tool call (sent back to the model with its id)
    Tool,
}

pub struct Msg {
    pub role: Role,
    pub text: String,
    /// user message sent in plan mode
    pub plan: bool,
    /// assistant reasoning text (shown as a preview, then collapsed)
    pub thinking: String,
    /// when the reasoning phase ended, how long it took (ms)
    pub think_ms: Option<u128>,
    /// when this message started (assistant: request time)
    pub started: std::time::Instant,
    /// attached picture as a `data:` URL (user messages, /image)
    pub image: Option<String>,
    /// tool calls this assistant message made
    pub calls: Vec<crate::tools::ToolCall>,
    /// Tool messages: the id of the call this is the result of
    pub tool_id: Option<String>,
    /// Tool messages: the tool's name ("error" for a note about a bad call)
    pub tool_name: String,
    /// Tool messages: the tool finished without error
    pub tool_ok: bool,
    /// Tool messages: the shortened form sent to the model once this result
    /// aged out of the context budget; frozen, so the request prefix holds
    pub short: Option<String>,
}

impl Msg {
    pub fn new(role: Role, text: impl Into<String>) -> Msg {
        Msg {
            role,
            text: text.into(),
            plan: false,
            thinking: String::new(),
            think_ms: None,
            started: std::time::Instant::now(),
            image: None,
            calls: Vec::new(),
            tool_id: None,
            tool_name: String::new(),
            tool_ok: true,
            short: None,
        }
    }
}

/// A model whose server would not fit in free RAM + VRAM, and the running
/// servers that could be stopped to make room.
pub struct MemAsk {
    pub idx: usize,
    /// open the chat after starting (else only start the server)
    pub chat: bool,
    pub need: u64,
    pub free: u64,
    pub stop: Vec<usize>,
}

/// Head room kept free on top of the model files (KV cache, buffers).
const MEM_MARGIN: u64 = 1 << 30;

/// Startup messages in the order they are shown: config.toml first, then the
/// active profile.toml (`prof` is the error toast `load_profile` made). Each
/// one gets its own toast, one after another; nothing is overwritten.
pub fn start_toasts(cfg: Option<&str>, prof: Option<String>) -> Vec<String> {
    cfg.map(|c| format!("✗ config.toml: {c} (not saved)")).into_iter().chain(prof).collect()
}

/// Which running servers to stop (largest first) so `need` fits in `free`.
/// `running` is (model index, bytes it frees when stopped).
/// Empty when it already fits or when nothing would help.
pub fn plan_stops(need: u64, free: u64, running: &[(usize, u64)]) -> Vec<usize> {
    if need + MEM_MARGIN <= free {
        return Vec::new();
    }
    let mut r = running.to_vec();
    r.sort_by(|a, b| b.1.cmp(&a.1));
    let (mut have, mut out) = (free, Vec::new());
    for (i, sz) in r {
        if need + MEM_MARGIN <= have {
            break;
        }
        have += sz;
        out.push(i);
    }
    out
}

/// The server's context window from llama-server `GET /props` (quick, local).
pub fn server_ctx(port: u16) -> Option<u64> {
    if port == 0 || cfg!(test) {
        return None;
    }
    let v: serde_json::Value = ureq::get(&format!("http://127.0.0.1:{port}/props"))
        .timeout(std::time::Duration::from_millis(300))
        .call()
        .ok()?
        .into_string()
        .ok()
        .and_then(|b| serde_json::from_str(&b).ok())?;
    v["default_generation_settings"]["n_ctx"].as_u64().or_else(|| v["n_ctx"].as_u64()).filter(|n| *n > 0)
}

/// Tool results kept whole however long the chat gets (the newest ones).
const KEEP_RESULTS: usize = 3;

/// Start of the marker that a shortened tool result ends with.
const SHORT_MARK: &str = "… [older tool result shortened to save context";

/// The shortened form of a long tool result (None: short enough, or
/// already shortened). It keeps the first 300 bytes.
fn shorten_result(text: &str) -> Option<String> {
    if text.len() <= 400 || text.contains(SHORT_MARK) {
        return None;
    }
    let mut cut = 300;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    Some(format!("{}\n{SHORT_MARK} ({} chars); call the tool again if you need it]", &text[..cut], text.len()))
}

/// When the messages are over `budget` characters (about 2.5 per token,
/// leaving room for the answer), shorten every aged tool result at once.
/// `aged` holds (request index, message index) of each result older than
/// the newest `KEEP_RESULTS`. Returns the (message index, short text) pairs
/// it shortened, so the caller can freeze them. Shortening all of them,
/// not just enough to fit, keeps the request prefix from moving each turn.
fn trim_old_results(arr: &mut [serde_json::Value], aged: &[(usize, usize)], budget: usize) -> Vec<(usize, String)> {
    let len = |m: &serde_json::Value| m["content"].as_str().map_or_else(|| m["content"].to_string().len(), str::len);
    let total: usize = arr.iter().map(len).sum();
    if total <= budget {
        return Vec::new();
    }
    let mut frozen = Vec::new();
    for &(i, mi) in aged {
        let Some(short) = shorten_result(arr[i]["content"].as_str().unwrap_or_default()) else {
            continue;
        };
        arr[i]["content"] = serde_json::Value::String(short.clone());
        frozen.push((mi, short));
    }
    frozen
}

/// Bytes as "16.6 GB".
pub fn gb(b: u64) -> String {
    format!("{:.1} GB", b as f64 / 1e9)
}

/// Standard base64 (for image data URLs).
pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    s
}

/// Image MIME type from the file extension (None = not a picture we send).
pub fn image_mime(path: &str) -> Option<&'static str> {
    let ext = std::path::Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        _ => return None,
    })
}

pub struct App {
    pub cfg: Config,
    pub models: Vec<Model>,
    pub screen: Screen,
    pub menu_idx: usize,
    pub settings_idx: usize,
    /// latest system snapshot (stats screen)
    pub stats: Option<crate::sampler::Snapshot>,
    /// background sampler, alive only while the stats screen is open
    stats_rx: Option<std::sync::mpsc::Receiver<crate::sampler::Snapshot>>,
    /// this month's answers, for the servers' average speeds
    pub stats_recent: Vec<crate::usage::Entry>,
    /// this month's answers, for the menu's detail panel (loaded with the profile)
    pub menu_recent: Vec<crate::usage::Entry>,
    pub status: String,
    pub launch: Option<usize>,
    pub quit: bool,
    /// per-model size string, computed once (fast fs scan)
    pub sizes: Vec<(String, bool)>,
    /// per-model running flag, refreshed cheaply on a timer
    pub running: Vec<bool>,
    // --- chat screen ---
    pub chat_model: usize,
    pub msgs: Vec<Msg>,
    pub input: String,
    pub streaming: bool,
    pub rx: Option<Receiver<stream::Ev>>,
    /// rotating placeholder index (advances whenever input goes empty)
    pub ph_idx: usize,
    /// settings modal open over the chat screen
    pub chat_modal: bool,
    /// chat scroll: None = follow the bottom (auto-scroll while streaming),
    /// Some(top) = pinned to this first visible line (user scrolled up)
    pub scroll_top: Option<usize>,
    /// (total lines, visible height) from the last chat draw, used to clamp scrolling
    pub chat_view: std::cell::Cell<(usize, usize)>,
    /// keys/help popup open (any screen)
    pub help_open: bool,
    /// previously sent chat lines (Up/Down recall), oldest first
    pub history: Vec<String>,
    /// position while browsing history; None = editing a fresh line
    pub hist_idx: Option<usize>,
    // --- update check ---
    pub update_rx: Option<Receiver<String>>,
    /// newer version found on origin
    pub update_avail: Option<String>,
    pub update_popup: bool,
    /// user accepted: leave the TUI, run `lairz update`, restart
    pub do_update: bool,
    // --- mouse selection (transcript coords: line index, display column) ---
    pub sel: Option<Sel>,
    /// plain text of every transcript line from the last draw
    pub chat_plain: std::cell::RefCell<Vec<String>>,
    /// drawn lines of each transcript message, reused between frames
    pub chat_cache: std::cell::RefCell<crate::ui::ChatCache>,
    /// screen rect the transcript was drawn in + first visible line
    pub chat_rect: std::cell::Cell<ratatui::layout::Rect>,
    pub chat_top: std::cell::Cell<usize>,
    /// short popup message ("copied 42 chars") and when it was shown
    pub toast: Option<(String, std::time::Instant)>,
    /// messages waiting for the current toast to end (shown in order)
    pub toast_queue: std::collections::VecDeque<String>,
    /// highlighted row in the command popup
    pub cmd_idx: usize,
    /// input cursor, counted in chars from the END (0 = after the last char),
    /// so code that replaces the whole input leaves the cursor at the end
    pub cursor_back: usize,
    /// model is in its reasoning phase (reasoning tokens, no answer text yet)
    pub thinking: bool,
    /// recently deleted input text, drawn fading out at the cursor
    pub ghost: Option<Ghost>,
    /// active profile's look (title, logo, art, theme)
    pub look: Look,
    // --- wizard + profile manager ---
    pub wizard: Option<crate::setup::Wizard>,
    pub wizard_return: Screen,
    pub prof_list: Vec<(String, crate::profile::Profile)>,
    pub prof_idx: usize,
    pub prof_confirm: bool,
    pub prof_copy: Option<crate::setup::CopyPick>,
    /// file to open in $EDITOR (TUI suspended), then reload
    pub edit_file: Option<std::path::PathBuf>,
    /// cursor blink phase restarts here on every key (cursor solid while typing)
    pub blink_epoch: std::time::Instant,
    /// first Esc while the model answers; a second one within ESC_WINDOW_MS stops it
    pub esc_at: Option<std::time::Instant>,
    /// what the armed Esc is for: true = interrupt an answer, false = leave the chat
    pub esc_for_stream: bool,
    /// permission mode (saved per profile)
    pub mode: ChatMode,
    /// tools: the working folder and the shell they run in
    pub tool_ctx: crate::tools::ToolCtx,
    /// the agent loop: queued calls, approval, running tool, grants
    pub convo: crate::convo::Convo,
    /// MCP servers of this run (empty unless `mcp.toml` exists)
    pub mcp: crate::mcp::Manager,
    /// secrets seen in tool results this chat (web_fetch refuses URLs with them)
    pub secrets_seen: Vec<String>,
    /// popup state of the approval question
    pub approval_ui: crate::convo::ApprovalUi,
    /// centered picker over the chat (/model, /effort, /profile, /export)
    pub picker: Option<Picker>,
    /// Ctrl-O: show the full thinking of every answer
    pub show_thinking: bool,
    /// animation clock (spinner frames)
    pub anim_epoch: std::time::Instant,
    /// token counts of the answer being streamed (from the server)
    pub usage_now: Option<(u64, u64)>,
    /// speed of the last answer (tokens per second)
    pub last_tps: Option<f64>,
    /// prompt processing speed of the last answer (tokens/s)
    pub last_pp: Option<f64>,
    /// memory note taken at the chat's first request and kept for the whole
    /// chat, so the system message (the start of the prompt) never changes
    /// and llama-server can reuse its prompt cache. None = not taken yet.
    pub mem_note: Option<String>,
    /// the chat's server is still loading
    pub loading: Option<Loading>,
    /// a message waits for the server to be ready
    pub send_when_ready: bool,
    /// context used by the last turn (prompt + answer tokens)
    pub last_ctx: Option<u64>,
    /// the chat model's context window (from llama-server /props)
    pub ctx_size: Option<u64>,
    /// token counts of the last finished answer (prompt, completion)
    pub last_usage: Option<(u64, u64)>,
    /// picture waiting to go with the next message: (file name, data URL)
    pub pending_image: Option<(String, String)>,
    /// "not enough memory" popup before starting a server
    pub mem_ask: Option<MemAsk>,
    /// skill switched on for this chat (its instructions go to the model)
    pub active_skill: Option<crate::skills::Skill>,
    pub skills: SkillsPage,
    /// memory facts waiting for "forget?" confirmation: (file, fact)
    pub forget_ask: Option<Vec<(std::path::PathBuf, String)>>,
    /// facts the model wants saved, waiting for "remember?" (memory = ask): (file, fact)
    pub remember_ask: Option<Vec<(std::path::PathBuf, String)>>,
    /// the "memory is off" line was shown in this chat already
    pub memory_off_noted: bool,
    /// characters sent in the current request (for estimates)
    pub req_chars: usize,
    // --- stats: usage tab ---
    /// 0 = system, 1 = usage
    pub stats_tab: usize,
    pub usage_month: String,
    /// 0 = all models, i = i-th model of that month
    pub usage_model: usize,
    pub usage_cache: Vec<crate::usage::Entry>,
    /// selected day in the usage calendar (1-based)
    pub usage_day: u32,
    /// tokens of the selected month's year
    pub usage_year: u64,
    // --- stats: system chart (one sample per second while Stats is open) ---
    pub cpu_hist: std::collections::VecDeque<f64>,
    pub gpu_hist: std::collections::VecDeque<f64>,

}

/// What the active profile looks like: header title, generated block logo,
/// art piece and color theme.
#[derive(Clone, Debug)]
pub struct Look {
    pub title: String,
    /// how many trailing title chars are drawn in white
    pub title_white: usize,
    pub logo: Vec<String>,
    pub art: Vec<String>,
    pub theme: crate::theme::Theme,
}

impl Look {
    /// The original look: ZOKO57 logo, skull, blood red.
    pub fn classic() -> Look {
        Look {
            title: "Z0K057".into(),
            title_white: 2,
            logo: crate::font::render("ZOKO 57"),
            art: crate::art::sized("skull", crate::art::by_id("skull")),
            theme: crate::theme::Theme::blood(),
        }
    }
}

/// Trailing digits of a title (white part for generated titles).
pub fn trailing_digits(title: &str) -> usize {
    let d = title.chars().rev().take_while(|c| c.is_ascii_digit()).count();
    if d == title.chars().count() { 0 } else { d }
}

/// Permission mode (Shift+Tab cycles), like Claude Code / Codex.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatMode {
    /// read-only tools; the model is asked for a plan
    Plan,
    /// every tool that changes something asks first
    Ask,
    /// file edits run without asking; shell + server restarts ask
    AutoEdit,
    /// nothing asks except the always-ask list
    Full,
}

impl ChatMode {
    pub const ALL: [ChatMode; 4] = [ChatMode::Plan, ChatMode::Ask, ChatMode::AutoEdit, ChatMode::Full];

    pub fn next(self) -> ChatMode {
        match self {
            ChatMode::Plan => ChatMode::Ask,
            ChatMode::Ask => ChatMode::AutoEdit,
            ChatMode::AutoEdit => ChatMode::Full,
            ChatMode::Full => ChatMode::Plan,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            ChatMode::Plan => "plan",
            ChatMode::Ask => "ask",
            ChatMode::AutoEdit => "auto",
            ChatMode::Full => "full",
        }
    }
    pub fn parse(s: &str) -> Option<ChatMode> {
        ChatMode::ALL.into_iter().find(|m| m.name() == s.trim())
    }
}

/// Which centered picker is open (commands that take an argument open one
/// when used without it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickKind {
    Model,
    Effort,
    Profile,
    Export,
    Mode,
}

/// A model server that is still loading (chat screen).
pub struct Loading {
    pub rx: std::sync::mpsc::Receiver<crate::loader::LoadEv>,
    pub since: std::time::Instant,
    pub pct: u8,
    pub retries: u8,
    pub failed: bool,
}

/// Rows in the reasoning panel: effort, reasoning, low limit, medium limit.
pub const EFFORT_ROWS: usize = 4;

/// What the reasoning panel shows under its rows.
pub struct ReasoningStats {
    /// last answer: (thinking tokens ~, thinking ms, answer tokens)
    pub last: Option<(u64, u64, u64)>,
    pub budget: Option<u32>,
    pub tps: Option<f64>,
    /// (used, size)
    pub ctx: Option<(u64, u64)>,
    pub answers: usize,
    pub think_total: u64,
    pub think_ms_total: u64,
}

#[derive(Clone, Debug)]
pub struct Picker {
    pub kind: PickKind,
    pub idx: usize,
    /// text field (export path)
    pub input: String,
}

pub const EFFORTS: [&str; 3] = ["low", "medium", "high"];

/// Thinking-budget steps for the low / medium limits.
pub const BUDGET_STEPS: &[u32] = &[256, 512, 1024, 2048, 4096, 8192, 16384, 32768];

/// Next budget step up (dir > 0) or down from `cur`.
pub fn step_budget(cur: u32, dir: i32) -> u32 {
    if dir > 0 {
        BUDGET_STEPS.iter().copied().find(|&s| s > cur).unwrap_or(*BUDGET_STEPS.last().unwrap())
    } else {
        BUDGET_STEPS.iter().rev().copied().find(|&s| s < cur).unwrap_or(BUDGET_STEPS[0])
    }
}

/// Thinking-token budget for the current effort level (None = no limit).
pub fn thinking_budget(c: &Config) -> Option<u32> {
    match c.effort.as_str() {
        "low" => Some(c.budget_low),
        "medium" => Some(c.budget_medium),
        _ => None,
    }
}

/// "1024" → "1k", "8192" → "8k", "300" → "300".
pub fn short_tokens(n: u64) -> String {
    if n >= 1024 && n % 1024 == 0 {
        format!("{}k", n / 1024)
    } else if n >= 1000 {
        format!("{:.1}k", n as f64 / 1000.0)
    } else {
        n.to_string()
    }
}

/// What an effort level means with the current budgets.
pub fn effort_desc(c: &Config, effort: &str) -> String {
    match effort {
        "low" => format!("think up to {} tokens", short_tokens(c.budget_low as u64)),
        "medium" => format!("think up to {} tokens", short_tokens(c.budget_medium as u64)),
        _ => "no thinking limit".into(),
    }
}

/// Reasoning settings → llama-server request fields: `reasoning` on/off sets
/// the template's `enable_thinking` (auto = the server's default), `effort`
/// caps the thinking tokens (`reasoning_budget_tokens`).
pub fn add_reasoning(body: &mut serde_json::Value, c: &Config) {
    let reasoning = c.reasoning.as_str();
    match reasoning {
        "on" => body["chat_template_kwargs"] = serde_json::json!({"enable_thinking": true}),
        "off" => body["chat_template_kwargs"] = serde_json::json!({"enable_thinking": false}),
        _ => {}
    }
    if reasoning != "off" {
        if let Some(b) = thinking_budget(c) {
            body["reasoning_budget_tokens"] = serde_json::json!(b);
        }
    }
}

/// System note sent whenever the model has tools: how to work as an agent.
const AGENT_NOTE: &str = "You are an agent on the user's own computer, with tools. \
Use them instead of guessing: when the question is about files, the system, the web or the user's notes, \
call a tool first and answer from what it returns. Carry multi-step tasks through to the end (several tool \
calls in a row are fine), then give a short summary of what you did. Prefer small reads: search or list \
before reading, and read only the parts you need. If a tool fails, read the error and fix the call; never \
repeat the exact same call. Answer in the user's language; Markdown is rendered.";

/// Told to the model when the `skill` tool is offered.
/// Small models seldom load a skill that is only "available": the rule is
/// firm and names the skills (their descriptions are in the `skill` tool).
/// Idea from Hermes Agent's skills prompt (Nous Research, MIT).
const SKILL_NOTE: &str = "Skills hold the user's instructions for kinds of tasks. Before you start a task, \
check the `skill` tool's list: if a skill is even partly relevant, load it with `skill` first and follow it. \
You can also ask the user a multiple-choice question with `ask_user`. Skills:";

/// System note sent with every request made in plan mode.
pub const PLAN_NOTE: &str = "PLAN mode for this message: read-only tools only. Think the request through, then answer with a clear, \
numbered, step-by-step plan: the goal, the steps, the choices to make and the risks. Do not write the \
final code or the full final answer yet; the user will switch to build mode to carry the plan out.";

/// Deleted input text that fades out where it was (delete animation).
#[derive(Clone, Debug)]
pub struct Ghost {
    pub text: String,
    /// char index in `input` where the ghost sits (always the cursor)
    pub at: usize,
    pub born: std::time::Instant,
}

/// Delete fade-out length.
pub const FADE_MS: u128 = 220;
/// Cursor blink half-period.
pub const BLINK_MS: u128 = 530;
/// Two Esc presses within this window interrupt the answer.
pub const ESC_WINDOW_MS: u128 = 3000;

/// A mouse selection from `anchor` (press) to `head` (current drag point).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Sel {
    pub anchor: (usize, usize),
    pub head: (usize, usize),
}

impl Sel {
    /// (start, end) in reading order; end column is inclusive.
    pub fn ordered(&self) -> ((usize, usize), (usize, usize)) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }
}

/// Text of `line` between display columns [from, to) (wide chars count 2).
pub fn slice_cols(line: &str, from: usize, to: usize) -> String {
    use unicode_width::UnicodeWidthChar;
    let mut col = 0;
    let mut out = String::new();
    for c in line.chars() {
        let w = c.width().unwrap_or(0);
        if col >= from && col < to {
            out.push(c);
        }
        col += w;
        if col >= to {
            break;
        }
    }
    out
}

/// How long the toast stays up.
pub const TOAST_MS: u128 = 1300;
/// Toast slide-in and slide-out times (inside TOAST_MS).
pub const TOAST_IN_MS: u128 = 170;
pub const TOAST_OUT_MS: u128 = 150;

/// How far the toast is out of its place (0 = fully shown, 1 = hidden at
/// the right edge) after `ms`: eases in, holds, slides out faster.
pub fn toast_offset(ms: u128) -> f64 {
    let ease_out = |x: f64| 1.0 - (1.0 - x).powi(3);
    let ease_in = |x: f64| x * x;
    if ms < TOAST_IN_MS {
        1.0 - ease_out(ms as f64 / TOAST_IN_MS as f64)
    } else if ms + TOAST_OUT_MS > TOAST_MS {
        ease_in(((ms + TOAST_OUT_MS - TOAST_MS) as f64 / TOAST_OUT_MS as f64).min(1.0))
    } else {
        0.0
    }
}

pub const PLACEHOLDERS: &[&str] = &[
    "ask anything…",
    "type a message…",
    "/help for commands",
    "/model to switch model",
    "/effort to tune reasoning",
    "/clear to reset chat",
];

pub const SETTINGS_FIELDS: usize = 13;

/// A slash command: canonical name, aliases, argument hint, description.
pub struct Command {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub args: &'static str,
    pub desc: &'static str,
}

/// Every chat command, in popup order. Base set follows opencode / Claude
/// Code (/new, /clear, /undo, /copy, /export, /status, /model, /exit).
pub const COMMANDS: &[Command] = &[
    Command { name: "/help", aliases: &["/command", "/commands"], args: "", desc: "list commands" },
    Command { name: "/clear", aliases: &["/new"], args: "", desc: "clear the conversation" },
    Command { name: "/menu", aliases: &["/home", "/back"], args: "", desc: "back to the main menu" },
    Command { name: "/model", aliases: &["/models"], args: "[n|name]", desc: "switch model (no arg: list)" },
    Command { name: "/mode", aliases: &[], args: "[plan|ask|auto|full]", desc: "permission mode: plan | ask | auto | full" },
    Command { name: "/cd", aliases: &[], args: "<dir>", desc: "set the folder the tools work in" },
    Command { name: "/copy", aliases: &[], args: "", desc: "copy the last answer" },
    Command { name: "/retry", aliases: &[], args: "", desc: "ask the last question again" },
    Command { name: "/undo", aliases: &[], args: "", desc: "remove the last exchange" },
    Command { name: "/export", aliases: &["/save"], args: "[file]", desc: "save chat as Markdown" },
    Command { name: "/remember", aliases: &[], args: "[global] <fact>", desc: "save a fact to memory (profile, or global)" },
    Command { name: "/memory", aliases: &["/mem"], args: "", desc: "show what is remembered" },
    Command { name: "/forget", aliases: &[], args: "<words>", desc: "forget memories with these words (asks first)" },
    Command { name: "/image", aliases: &["/img"], args: "<file>", desc: "attach a picture to the next message" },
    Command { name: "/status", aliases: &[], args: "", desc: "model, server and settings" },
    Command { name: "/settings", aliases: &["/set", "/config"], args: "", desc: "settings popup" },
    Command { name: "/effort", aliases: &[], args: "[low|medium|high]", desc: "reasoning effort" },
    Command { name: "/profile", aliases: &["/profiles"], args: "[n|name]", desc: "profiles (no arg: manager)" },
    Command { name: "/keys", aliases: &["/shortcuts"], args: "", desc: "keyboard shortcuts" },
    Command { name: "/skills", aliases: &["/skill"], args: "[name|off|import]", desc: "use a skill in this chat (no arg: skills page)" },
    Command { name: "/mcp", aliases: &[], args: "[restart <name>]", desc: "MCP servers: status, restart" },
    Command { name: "/exit", aliases: &["/quit"], args: "", desc: "leave chat (back to menu)" },
];

/// Show a path with ~ for the home folder.
pub fn tilde(p: &std::path::Path) -> String {
    let s = p.display().to_string();
    match dirs::home_dir().map(|h| h.display().to_string()) {
        Some(h) if s.starts_with(&h) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}

/// Turn a raw HTTP error into something actionable.
pub fn friendly_err(e: &str, port: u16) -> String {
    let l = e.to_ascii_lowercase();
    if l.contains("503") {
        "error: the server is still loading the model — try again in a moment".into()
    } else if l.contains("connection refused") || l.contains("connect error") || l.contains("os error 111") {
        format!("error: no server on :{port} — start it from the menu (x) and try again")
    } else if l.contains("timed out") || l.contains("timeout") {
        "error: the server did not answer in time".into()
    } else {
        format!("error: {e}")
    }
}

/// The `/mcp` text: one line per server, its error under it, or where to add servers.
pub fn mcp_report(rows: &[crate::mcp::Row]) -> String {
    use crate::mcp::Status;
    if rows.is_empty() {
        return format!("no MCP servers · add them in {}", tilde(&crate::mcp::config_path()));
    }
    let mut t = String::from("MCP servers");
    for r in rows {
        let (state, err) = match &r.status {
            Status::Starting => ("starting", None),
            Status::Ready { .. } => ("ready", None),
            Status::Error(e) => ("error", Some(e.as_str())),
            Status::Disabled => ("disabled", None),
        };
        t.push_str(&format!("\n  {:<12} {:<9} tools: {} (allowed {})", r.name, state, r.tools, r.allowed));
        if let Some(e) = err {
            t.push_str(&format!("\n      {e}"));
        }
    }
    t.push_str("\n  /mcp restart <name> restarts one");
    t
}

/// Look a typed command (name or alias) up in `COMMANDS`.
pub fn find_command(typed: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.name == typed || c.aliases.contains(&typed))
}

/// "YYYYMMDD-HHMMSS" in UTC.
pub fn utc_stamp() -> String {
    let (y, m, d, hh, mm, ss) = crate::usage::civil(crate::usage::now() as i64);
    format!("{y:04}{m:02}{d:02}-{hh:02}{mm:02}{ss:02}")
}

impl App {
    pub fn new() -> Self {
        let mut cfg = Config::load();
        // first start with profiles: the old setup becomes the "zoko57" profile
        cfg.profile = crate::profile::ensure(&cfg);
        crate::profile::ensure_default(&cfg.profile);
        let mut app = App::bare(cfg, Vec::new(), Vec::new());
        app.load_profile();
        // both files may be broken: each gets its own toast, in turn
        let prof = app.toast.take().map(|(m, _)| m);
        for m in start_toasts(app.cfg.load_err.as_deref(), prof) {
            app.queue_toast(m);
        }
        // MCP servers start in the background; a broken mcp.toml is one more toast
        app.mcp = crate::mcp::Manager::from_disk();
        if let Some(e) = app.mcp.load_error() {
            app.queue_toast(e);
        }
        if app.cfg.update_check != "off" {
            app.update_rx = Some(crate::update::spawn_check());
        }
        // build the PC sheet now (it asks nvidia-smi), so the first message
        // doesn't wait for it
        if app.cfg.pc_info {
            std::thread::spawn(crate::sysinfo::spec_note);
        }
        app
    }

    /// (Re)load everything that belongs to the active profile: settings,
    /// models (+ sizes, running state) and look; applies the theme.
    pub fn load_profile(&mut self) {
        crate::art::set_compact(self.cfg.art_size != "large");
        let slug = self.cfg.profile.clone();
        // a profile.toml that does not parse: say so, keep the current
        // settings and look, and save nothing (never overwrite it)
        let (p, prof_err) = match crate::profile::read(&slug) {
            Ok(p) => (p.unwrap_or_default(), None),
            Err(e) => (crate::profile::Profile::default(), Some(e)),
        };
        if prof_err.is_none() {
            p.settings.apply(&mut self.cfg);
            self.mode = ChatMode::parse(&self.cfg.mode).unwrap_or(ChatMode::Plan);
        }
        self.models = crate::model::registry_at(&crate::profile::models_path(&slug));
        // sizes computed once per load (fast, no `du`)
        self.sizes = self
            .models
            .iter()
            .map(|m| {
                let exists = stats::path_exists(&m.path);
                let sz = if exists { stats::size_of(&m.path) } else { "missing".into() };
                (sz, exists)
            })
            .collect();
        self.running = vec![false; self.models.len()];
        self.menu_recent = crate::usage::load(&crate::usage::month_of(crate::usage::now()));
        if prof_err.is_none() {
            self.look = p.look();
        }
        crate::theme::set(self.look.theme);
        // preselect the last-used model
        self.menu_idx = 0;
        if !self.cfg.last_model.is_empty() {
            if let Some(i) = self.models.iter().position(|m| m.name == self.cfg.last_model) {
                self.menu_idx = i;
            }
        }
        self.chat_model = 0;
        self.msgs.clear();
        self.mem_note = None;
        self.refresh_running();
        match prof_err {
            Some(e) => self.toast(format!("✗ {e} (not saved)")),
            None => self.cfg.save(),
        }
    }

    /// Re-read the profile list for the manager (keeps the cursor in range).
    pub fn refresh_profiles(&mut self) {
        self.prof_list = crate::profile::list();
        let rows = self.prof_list.len() + usize::from(crate::profile::user_count(&self.prof_list) < crate::profile::MAX);
        self.prof_idx = self.prof_idx.min(rows.saturating_sub(1));
    }

    /// Open the profile manager on the active profile.
    pub fn open_profiles(&mut self) {
        self.refresh_profiles();
        self.prof_idx = self.prof_list.iter().position(|(s, _)| *s == self.cfg.profile).unwrap_or(0);
        self.prof_confirm = false;
        self.prof_copy = None;
        self.screen = Screen::Profiles;
    }

    /// Switch to another profile (saves the current one first).
    pub fn switch_profile(&mut self, slug: &str) {
        if crate::profile::load(slug).is_none() {
            self.toast("✗ profile not found");
            return;
        }
        self.cfg.save();
        self.cfg.profile = slug.to_string();
        self.load_profile();
        self.screen = Screen::Menu;
        let title = self.look.title.clone();
        self.toast(format!("✓ profile {title}"));
    }

    /// Plain state with no I/O (no config read, no probes). Used by `new`
    /// and by tests.
    pub fn bare(cfg: Config, models: Vec<Model>, sizes: Vec<(String, bool)>) -> Self {
        let running = vec![false; models.len()];
        let mode = ChatMode::parse(&cfg.mode).unwrap_or(ChatMode::Plan);
        let tool_ctx = crate::tools::ToolCtx {
            cwd: std::env::current_dir().unwrap_or_else(|_| dirs::home_dir().unwrap_or_default()),
            shell: crate::tools::resolve_shell(&cfg.shell),
            ..Default::default()
        };
        App {
            cfg,
            models,
            screen: Screen::Menu,
            menu_idx: 0,
            settings_idx: 0,
            stats: None,
            stats_rx: None,
            stats_recent: Vec::new(),
            menu_recent: Vec::new(),
            status: String::new(),
            launch: None,
            quit: false,
            sizes,
            running,
            chat_model: 0,
            msgs: Vec::new(),
            input: String::new(),
            streaming: false,
            rx: None,
            ph_idx: 0,
            chat_modal: false,
            scroll_top: None,
            chat_view: std::cell::Cell::new((0, 0)),
            help_open: false,
            history: Vec::new(),
            hist_idx: None,
            update_rx: None,
            update_avail: None,
            update_popup: false,
            do_update: false,
            sel: None,
            chat_plain: std::cell::RefCell::new(Vec::new()),
            chat_cache: Default::default(),
            chat_rect: std::cell::Cell::new(ratatui::layout::Rect::default()),
            chat_top: std::cell::Cell::new(0),
            toast: None,
            toast_queue: Default::default(),
            cmd_idx: 0,
            cursor_back: 0,
            thinking: false,
            ghost: None,
            look: Look::classic(),
            wizard: None,
            wizard_return: Screen::Menu,
            prof_list: Vec::new(),
            prof_idx: 0,
            prof_confirm: false,
            prof_copy: None,
            edit_file: None,
            blink_epoch: std::time::Instant::now(),
            esc_at: None,
            esc_for_stream: false,
            mode,
            tool_ctx,
            convo: Default::default(),
            mcp: Default::default(),
            secrets_seen: Vec::new(),
            approval_ui: Default::default(),
            picker: None,
            show_thinking: false,
            anim_epoch: std::time::Instant::now(),
            usage_now: None,
            last_tps: None,
            last_pp: None,
            mem_note: None,
            loading: None,
            send_when_ready: false,
            last_ctx: None,
            ctx_size: None,
            last_usage: None,
            pending_image: None,
            mem_ask: None,
            forget_ask: None,
            remember_ask: None,
            memory_off_noted: false,
            active_skill: None,
            skills: SkillsPage { rows: Vec::new(), idx: 0, url: None, confirm: false, job: None, report: Vec::new(), from: Screen::Menu },
            req_chars: 0,
            stats_tab: 0,
            usage_month: String::new(),
            usage_model: 0,
            usage_cache: Vec::new(),
            usage_day: 0,
            usage_year: 0,
            cpu_hist: std::collections::VecDeque::new(),
            gpu_hist: std::collections::VecDeque::new(),

        }
    }

    /// Launch a model by index (used by ⏎ and number keys).
    pub fn launch_model(&mut self, idx: usize) {
        use crate::model::Backend;
        if idx >= self.models.len() {
            return;
        }
        self.cfg.last_model = self.models[idx].name.clone();
        self.cfg.save();
        match self.models[idx].backend {
            Backend::LlamaCpp => {
                if !self.ask_memory(idx, true) {
                    self.enter_chat(idx);
                }
            }
            // Transformers backend runs its own process outside the TUI
            Backend::Transformers | Backend::Vllm => self.launch = Some(idx),
        }
    }

    /// Enter the in-TUI chat screen for a llama.cpp model (reuses its server).
    pub fn enter_chat(&mut self, idx: usize) {
        self.chat_model = idx;
        self.msgs.clear();
        self.memory_off_noted = false;
        self.secrets_seen.clear();
        self.input.clear();
        self.streaming = false;
        self.rx = None;
        self.chat_modal = false;
        self.scroll_top = None;
        self.last_tps = None;
        self.last_pp = None;
        self.mem_note = None;
        self.last_ctx = None;
        self.ctx_size = None;
        self.last_usage = None;
        self.pending_image = None;
        self.active_skill = None;
        // start the server if it is down (loads while the user reads the logo)
        if self.models[idx].unit.is_some() && !self.running.get(idx).copied().unwrap_or(false) {
            self.start_unit(idx, "start");
        }
        // not answering yet: watch it load, so the chat can show progress
        self.loading = None;
        self.send_when_ready = false;
        let m = &self.models[idx];
        // only a server with a unit we can start "loads"; without one a down
        // server stays an error on send ("no server on :port")
        if m.backend == crate::model::Backend::LlamaCpp && m.unit.is_some() && !crate::loader::ready(m.port) {
            let need = stats::file_bytes(&m.path) + m.mmproj.as_deref().map_or(0, stats::file_bytes);
            self.loading = Some(Loading {
                rx: crate::loader::spawn(m.port, need),
                since: std::time::Instant::now(),
                pct: 0,
                retries: 0,
                failed: false,
            });
        }
        self.msgs.push(Msg::new(Role::System, String::new())); // welcome marker; renderer shows the logo
        self.screen = Screen::Chat;
    }

    /// Take the loading watcher's news; send a held message once ready.
    pub fn poll_loading(&mut self) {
        use crate::loader::LoadEv;
        let Some(l) = &mut self.loading else { return };
        let mut ready = false;
        while let Ok(ev) = l.rx.try_recv() {
            match ev {
                LoadEv::Progress(p) => l.pct = p,
                LoadEv::Retry => {
                    l.retries += 1;
                    l.pct = 0;
                }
                LoadEv::Ready => ready = true,
                LoadEv::Failed => l.failed = true,
            }
        }
        if ready {
            let secs = l.since.elapsed().as_secs_f32();
            self.loading = None;
            self.refresh_running();
            self.toast(format!("✓ model ready ({secs:.0} s)"));
            if self.send_when_ready {
                self.send_when_ready = false;
                self.send();
            }
        }
    }

    /// Send the current input as a chat turn (starts streaming).
    pub fn send(&mut self) {
        if self.busy() {
            return;
        }
        if self.loading.as_ref().is_some_and(|l| !l.failed) {
            // keep the text; it goes out by itself once the model is ready
            if !self.input.trim().is_empty() {
                self.send_when_ready = true;
                self.toast("⏳ sends when the model is ready");
            }
            return;
        }
        let text = self.input.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.input.clear();
        self.scroll_top = None; // jump back to the bottom on send
        self.ph_idx = self.ph_idx.wrapping_add(1); // rotate placeholder for next empty input
        let mut um = Msg::new(Role::User, text.clone());
        um.plan = self.mode == ChatMode::Plan;
        um.image = self.pending_image.take().map(|(_, url)| url);
        self.msgs.push(um);
        self.continue_stream();
    }

    /// Ask the model for its next answer. After a tool round this sends no
    /// new user message: the tool results are already in `msgs`.
    pub fn continue_stream(&mut self) {
        self.msgs.push(Msg::new(Role::Assistant, String::new()));
        self.start_stream();
    }

    fn start_stream(&mut self) {
        if self.memory_mode() != "off" && self.mem_note.is_none() {
            self.mem_note = Some(self.memory_note());
        }
        let (body, chars, freeze) = self.build_request();
        for (mi, short) in freeze {
            self.msgs[mi].short = Some(short); // frozen: the next request sends the same text
        }
        self.req_chars = chars;
        let port = self.models[self.chat_model].port;
        let url = format!("http://127.0.0.1:{port}/v1/chat/completions");
        self.rx = Some(stream::spawn(url, body.to_string()));
        self.streaming = true;
    }

    /// The memory note from the memory files as they are now.
    fn memory_note(&self) -> String {
        crate::memory::system_note(
            &crate::memory::load(&crate::memory::global_path()),
            &crate::memory::load(&crate::memory::profile_path(&self.cfg.profile)),
        )
    }

    /// The request body the next answer is asked with.
    pub fn request_body(&self) -> String {
        self.build_request().0.to_string() // freezing happens when the request is sent
    }

    /// The chat request from `msgs` (system note, history, tool calls and
    /// results), the number of characters sent, and the tool results to
    /// freeze (message index, short text) once the request is sent.
    fn build_request(&self) -> (serde_json::Value, usize, Vec<(usize, String)>) {
        // build OpenAI messages from history (skip system markers)
        let mut arr: Vec<serde_json::Value> = Vec::new();
        // one system message only: some chat templates (Qwen) reject a
        // second one, so memory, skill and plan note are joined
        // memory off: no facts and no word about memory in the system message
        let mut sys = Vec::new();
        // the note taken at the chat's start (facts saved since are in the chat itself)
        if self.memory_mode() != "off" {
            sys.push(self.mem_note.clone().unwrap_or_else(|| self.memory_note()));
        }
        // the shared brain pointer: its own rule, not the memory setting
        if let Some(n) = self.mcp.brain_note() {
            sys.push(n);
        }
        if self.cfg.pc_info {
            sys.push(crate::sysinfo::spec_note()); // cached after the first build
        }
        if let Some(n) = self.active_skill.as_ref().and_then(crate::skills::note) {
            sys.push(n);
        }
        let tools = self.models[self.chat_model].tools.then(|| self.tool_schemas());
        if tools.is_some() {
            sys.push(format!("{AGENT_NOTE}\nWorking directory: {}", tilde(&self.tool_ctx.cwd)));
        }
        // `skill` is offered only with an auto skill; the line goes with it
        let skill_tool = tools.as_ref().and_then(|t| t.as_array()).and_then(|a| a.iter().find(|t| t["function"]["name"] == "skill"));
        if let Some(t) = skill_tool {
            let names: Vec<&str> = t["function"]["parameters"]["properties"]["name"]["enum"].as_array().map(|e| e.iter().filter_map(serde_json::Value::as_str).collect()).unwrap_or_default();
            sys.push(format!("{SKILL_NOTE} {}.", names.join(", ")));
        }
        // one system message, and only when it has something in it
        if !sys.is_empty() {
            arr.push(serde_json::json!({"role": "system", "content": sys.join("\n\n---\n\n")}));
        }
        // (request index, message index) of each tool result sent
        let mut tool_slots: Vec<(usize, usize)> = Vec::new();
        for (mi, m) in self.msgs.iter().enumerate() {
            match m.role {
                Role::System => continue,
                Role::Tool => {
                    if let Some(id) = &m.tool_id {
                        tool_slots.push((arr.len(), mi));
                        arr.push(serde_json::json!({"role": "tool", "tool_call_id": id, "content": m.short.as_deref().unwrap_or(&m.text)}));
                    }
                    continue;
                }
                Role::User | Role::Assistant => {}
            }
            if m.role == Role::Assistant && !m.calls.is_empty() {
                let calls: Vec<serde_json::Value> = m
                    .calls
                    .iter()
                    .map(|c| serde_json::json!({"id": c.id, "type": "function", "function": {"name": c.name, "arguments": c.args.to_string()}}))
                    .collect();
                arr.push(serde_json::json!({"role": "assistant", "content": m.text, "tool_calls": calls}));
                continue;
            }
            if m.text.is_empty() {
                continue;
            }
            let role = if m.role == Role::User { "user" } else { "assistant" };
            // plan mode rides on the message it was sent with, not on the system
            // message: switching modes then leaves the cached prompt start alone
            let text = if m.role == Role::User && m.plan { format!("{}\n\n[{PLAN_NOTE}]", m.text) } else { m.text.clone() };
            match &m.image {
                Some(url) => arr.push(serde_json::json!({"role": role, "content": [
                    {"type": "text", "text": text},
                    {"type": "image_url", "image_url": {"url": url}},
                ]})),
                None => arr.push(serde_json::json!({"role": role, "content": text})),
            }
        }
        // long agent runs: shorten old tool results before the server's context overflows
        let mut freeze = Vec::new();
        if let Some(n) = self.ctx_size {
            let tools_chars = tools.as_ref().map_or(0, |t| t.to_string().len());
            let aged = &tool_slots[..tool_slots.len().saturating_sub(KEEP_RESULTS)];
            freeze = trim_old_results(&mut arr, aged, (n as usize * 5 / 2).saturating_sub(tools_chars));
        }
        let chars = |c: &serde_json::Value| c.as_str().or_else(|| c[0]["text"].as_str()).map_or(0, |c| c.chars().count());
        let n_chars = arr.iter().map(|m| chars(&m["content"])).sum();
        let model = &self.models[self.chat_model];
        let mut body = serde_json::json!({
            "model": model.name,
            "messages": arr,
            "stream": true,
            "stream_options": {"include_usage": true},
            "temperature": self.cfg.temp,
        });
        add_reasoning(&mut body, &self.cfg);
        if model.backend == crate::model::Backend::LlamaCpp {
            // reuse the KV cache of the common prompt start (llama-server's
            // default, sent anyway so a server started with it off still reuses)
            body["cache_prompt"] = serde_json::json!(true);
        }
        if let Some(tools) = tools {
            body["tools"] = tools;
            // step budget spent: the same tool list (the prompt cache holds)
            // but the model may not call one
            if self.convo.wrap_up {
                body["tool_choice"] = "none".into();
            }
        }
        (body, n_chars, freeze)
    }

    /// Drain streaming tokens into the last assistant message.
    pub fn drain_stream(&mut self) {
        let mut done = false;
        let mut failed = false;
        if let Some(rx) = &self.rx {
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    stream::Ev::ToolCalls(calls) => {
                        if let Some(last) = self.msgs.last_mut() {
                            last.calls = calls.clone();
                        }
                        self.convo.queue.extend(calls);
                    }
                    stream::Ev::BadCall(e) => self.convo.bad_pending = Some(e),
                    stream::Ev::Token(t) => {
                        self.thinking = false;
                        if let Some(last) = self.msgs.last_mut() {
                            // first answer token ends the thinking phase
                            if !last.thinking.is_empty() && last.think_ms.is_none() {
                                last.think_ms = Some(last.started.elapsed().as_millis());
                            }
                            last.text.push_str(&t);
                        }
                    }
                    stream::Ev::Thinking(t) => {
                        if let Some(last) = self.msgs.last_mut() {
                            last.thinking.push_str(&t);
                            self.thinking = last.text.is_empty();
                        }
                    }
                    stream::Ev::Usage(p, c) => self.usage_now = Some((p, c)),
                    stream::Ev::Speed(t, pp) => {
                        self.last_tps = Some(t);
                        if pp > 0.0 {
                            self.last_pp = Some(pp);
                        }
                    }
                    stream::Ev::Done => {
                        done = true;
                        break;
                    }
                    stream::Ev::Err(e) => {
                        let port = self.models.get(self.chat_model).map_or(0, |m| m.port);
                        self.msgs.push(Msg::new(Role::System, friendly_err(&e, port)));
                        done = true;
                        failed = true;
                        break;
                    }
                }
            }
        }
        if done {
            self.finish_answer();
            if failed {
                self.end_loop(); // a broken connection ends the task
            } else {
                self.answer_done();
            }
        }
    }

    /// Handle a `/command` (aliases resolved through `COMMANDS`).
    pub fn chat_command(&mut self, raw: &str) {
        let mut parts = raw.trim().splitn(2, char::is_whitespace);
        let typed = parts.next().unwrap_or("");
        let arg = parts.next().unwrap_or("").trim();
        let cmd = find_command(typed).map(|c| c.name).unwrap_or(typed);
        match cmd {
            "/exit" | "/menu" => {
                self.screen = Screen::Menu;
            }
            "/clear" => {
                self.msgs.clear();
                self.mem_note = None;
                self.convo.history.clear(); // the loop check starts over
                self.memory_off_noted = false;
                self.secrets_seen.clear();
                self.msgs.push(Msg::new(Role::System, String::new()));
                self.scroll_top = None;
                self.sel = None;
                self.ph_idx = self.ph_idx.wrapping_add(1);
            }
            "/help" => {
                let mut t = String::from("commands:");
                for c in COMMANDS {
                    let name = if c.args.is_empty() { c.name.to_string() } else { format!("{} {}", c.name, c.args) };
                    t.push_str(&format!("\n  {:<26} {}", name, c.desc));
                }
                t.push_str("\n  type / for the command popup · F1 for keys");
                self.sys(t);
            }
            "/keys" => {
                self.help_open = true;
            }
            "/mcp" => {
                let (sub, name) = arg.split_once(char::is_whitespace).map_or((arg, ""), |(a, b)| (a, b.trim()));
                if sub == "restart" {
                    if name.is_empty() {
                        self.sys("usage: /mcp restart <name>".into());
                    } else if self.convo.running.is_some() {
                        self.sys("wait for the running tool to finish".into());
                    } else {
                        match self.mcp.restart(name) {
                            Ok(()) => self.sys(format!("restarting {name}…")),
                            Err(e) => self.sys(e),
                        }
                    }
                } else if arg.is_empty() {
                    self.sys(mcp_report(&self.mcp.rows()));
                } else {
                    self.sys("usage: /mcp  or  /mcp restart <name>".into());
                }
            }
            "/mode" => {
                if arg.is_empty() {
                    let idx = ChatMode::ALL.iter().position(|m| *m == self.mode).unwrap_or(0);
                    self.open_picker(PickKind::Mode, idx);
                } else {
                    match ChatMode::parse(arg) {
                        Some(m) => self.set_mode(m),
                        None => {
                            let names: Vec<&str> = ChatMode::ALL.iter().map(|m| m.name()).collect();
                            self.sys(format!("mode: {} (try: /mode {})", arg, names.join(" | ")));
                        }
                    }
                }
            }
            "/cd" => {
                if self.busy() {
                    self.sys("wait for the running tool to finish".into());
                } else if arg.is_empty() {
                    let cwd = tilde(&self.tool_ctx.cwd);
                    self.sys(format!("cwd: {cwd}"));
                } else {
                    let path = crate::tools::resolve_path(arg, &self.tool_ctx);
                    match path.canonicalize() {
                        Ok(dir) if dir.is_dir() => {
                            let shown = tilde(&dir);
                            self.tool_ctx.cwd = dir;
                            self.sys(format!("cwd: {shown}"));
                        }
                        _ => self.sys(format!("cd: {} is not a folder", arg)),
                    }
                }
            }
            "/profile" => {
                if arg.is_empty() {
                    let list = crate::profile::list();
                    let idx = list.iter().position(|(s, _)| *s == self.cfg.profile).unwrap_or(0);
                    self.prof_list = list;
                    self.open_picker(PickKind::Profile, idx);
                } else {
                    let list = crate::profile::list();
                    let hit = arg
                        .parse::<usize>()
                        .ok()
                        .and_then(|n| n.checked_sub(1))
                        .filter(|i| *i < list.len())
                        .or_else(|| list.iter().position(|(s, p)| s == arg || p.title.eq_ignore_ascii_case(arg) || p.name.eq_ignore_ascii_case(arg)));
                    match hit {
                        Some(i) => self.switch_profile(&list[i].0.clone()),
                        None => {
                            let names: Vec<String> = list.iter().enumerate().map(|(i, (_, p))| format!("{}:{}", i + 1, p.title)).collect();
                            self.sys(format!("profiles: {}", names.join("  ")));
                        }
                    }
                }
            }
            "/settings" => {
                self.chat_modal = true;
            }
            "/effort" => {
                if matches!(arg, "low" | "medium" | "high") {
                    self.cfg.effort = arg.to_string();
                    self.cfg.save();
                    self.sys(format!("effort → {arg}"));
                } else {
                    // no/invalid arg → effort picker
                    // no/invalid arg → reasoning panel (effort row selected)
                    self.open_picker(PickKind::Effort, 0);
                }
            }
            "/model" => {
                if let Some(i) = self.resolve_model(arg) {
                    if !self.ask_memory(i, true) {
                        self.enter_chat(i);
                    }
                } else if self.models.is_empty() {
                    self.sys("no models in this profile (profiles → m to edit)".into());
                } else {
                    self.refresh_running();
                    self.open_picker(PickKind::Model, self.chat_model);
                }
            }
            "/copy" => match self.last_answer() {
                Some(t) => self.copy_to_clipboard(&t),
                None => self.sys("nothing to copy yet".into()),
            },
            "/export" if arg.is_empty() => {
                if self.last_user_idx().is_none() {
                    self.sys("export failed: nothing to export yet".into());
                } else {
                    let path = tilde(&self.default_export_path());
                    self.open_picker(PickKind::Export, 0);
                    if let Some(p) = &mut self.picker {
                        p.input = path;
                    }
                }
            }
            "/export" => match self.export(arg) {
                Ok(p) => {
                    self.sys(format!("saved → {p}"));
                    self.toast("✓ chat exported");
                }
                Err(e) => self.sys(format!("export failed: {e}")),
            },
            "/undo" => {
                if self.streaming {
                    self.sys("wait for the answer to finish (esc stops it)".into());
                } else if let Some(i) = self.last_user_idx() {
                    self.msgs.truncate(i);
                    self.scroll_top = None;
                    self.toast("✓ removed last exchange");
                } else {
                    self.sys("nothing to undo".into());
                }
            }
            "/retry" => {
                if self.streaming {
                    self.sys("wait for the answer to finish (esc stops it)".into());
                } else if let Some(i) = self.last_user_idx() {
                    let prompt = self.msgs[i].text.clone();
                    // the picture sent with that question goes again too
                    if let Some(url) = self.msgs[i].image.take() {
                        self.pending_image = Some(("picture".into(), url));
                    }
                    self.msgs.truncate(i);
                    self.input = prompt;
                    self.send();
                } else {
                    self.sys("nothing to retry".into());
                }
            }
            "/image" => self.attach_image(arg),
            "/remember" => {
                use crate::memory::{self, Added};
                let (global, fact) = match arg.split_once(char::is_whitespace) {
                    Some((g, rest)) if g.eq_ignore_ascii_case("global") => (true, rest.trim()),
                    _ => (false, arg),
                };
                let p = if global { memory::global_path() } else { memory::profile_path(&self.cfg.profile) };
                let place = if global { "global memory".to_string() } else { format!("profile {}", self.cfg.profile) };
                match memory::add(&p, fact) {
                    Added::Yes(f) => self.sys(format!("✓ remembered in {place}: {f}")),
                    Added::Duplicate => self.sys(format!("already remembered in {place}")),
                    Added::Secret => self.sys("not saved: that looks like a password or key".into()),
                    Added::Empty => self.sys("usage: /remember [global] <fact>".into()),
                }
            }
            "/memory" => {
                use crate::memory;
                let g = memory::load(&memory::global_path());
                let pr = memory::load(&memory::profile_path(&self.cfg.profile));
                let mut t = String::new();
                if self.memory_mode() == "off" {
                    t.push_str("(memory is off: not sent to the model)\n");
                }
                t.push_str(&format!("memory · global {} · profile {} {}", g.len(), self.cfg.profile, pr.len()));
                for (name, list) in [("global", &g), ("profile", &pr)] {
                    t.push_str(&format!("\n  {name}:"));
                    if list.is_empty() {
                        t.push_str(" (empty)");
                    }
                    for f in list.iter() {
                        t.push_str(&format!("\n   - {f}"));
                    }
                }
                t.push_str("\n  /remember to add · /forget to remove · profiles → r / g to edit");
                self.sys(t);
            }
            "/forget" => {
                if arg.is_empty() {
                    self.sys("usage: /forget <words>".into());
                } else if !self.ask_forget(arg) {
                    self.sys(format!("no memory contains \"{arg}\""));
                }
            }
            "/status" => {
                self.refresh_running(); // live probe, not the menu's last tick
                let m = &self.models[self.chat_model];
                let up = self.running.get(self.chat_model).copied().unwrap_or(false);
                let turns = self.msgs.iter().filter(|x| x.role == Role::User).count();
                let t = format!(
                    "model: {} ({}, :{}, server {})\nchat: {} messages sent\nsettings: effort {} · reasoning {} · temp {:.2} · ctx {} · threads {}\nlairz v{}",
                    m.label,
                    m.backend.tag(),
                    m.port,
                    if up { "up" } else { "down" },
                    turns,
                    self.cfg.effort,
                    self.cfg.reasoning,
                    self.cfg.temp,
                    m.ctx.map_or("server".to_string(), |c| c.to_string()),
                    m.threads.map_or("server".to_string(), |t| t.to_string()),
                    crate::version()
                );
                self.sys(t);
            }
            "/skills" => {
                use crate::skills;
                match arg {
                    "" => self.open_skills(),
                    "off" | "none" => self.set_skill(None),
                    "import" => {
                        let msg = self.skills_import();
                        self.sys(msg);
                    }
                    name => {
                        let l = skills::list();
                        match l.iter().find(|s| s.name.eq_ignore_ascii_case(name)).or_else(|| l.iter().find(|s| s.name.to_lowercase().starts_with(&name.to_lowercase()))) {
                            Some(s) => self.set_skill(Some(s.clone())),
                            None => self.sys(format!("no skill \"{name}\" (/skills to list)")),
                        }
                    }
                }
            }
            other => {
                self.sys(format!("unknown command: {other}  (/help)"));
            }
        }
    }

    /// ◂ ▸ in the reasoning panel (`/effort`): change the selected row.
    pub fn effort_adjust(&mut self, dir: i32) {
        let row = self.picker.as_ref().map_or(0, |p| p.idx);
        let c = &mut self.cfg;
        match row {
            0 => cycle(&mut c.effort, &EFFORTS, dir),
            1 => cycle(&mut c.reasoning, &["on", "off", "auto"], dir),
            2 => {
                c.budget_low = step_budget(c.budget_low, dir);
                c.budget_medium = c.budget_medium.max(c.budget_low); // low never above medium
            }
            _ => {
                c.budget_medium = step_budget(c.budget_medium, dir);
                c.budget_low = c.budget_low.min(c.budget_medium);
            }
        }
        self.cfg.save();
    }

    /// 1 / 2 / 3 in the reasoning panel: pick the effort level directly.
    pub fn effort_pick(&mut self, n: usize) {
        if let Some(e) = n.checked_sub(1).and_then(|i| EFFORTS.get(i)) {
            self.cfg.effort = e.to_string();
            self.cfg.save();
        }
    }

    /// Numbers for the reasoning panel's stats, from the chat so far.
    pub fn reasoning_stats(&self) -> ReasoningStats {
        let answers: Vec<&Msg> = self.msgs.iter().filter(|m| m.role == Role::Assistant && (!m.text.is_empty() || !m.thinking.is_empty())).collect();
        let est = |s: &str| (s.chars().count() as u64).div_ceil(4);
        let last = answers.last().map(|m| {
            let think = est(&m.thinking);
            let answer = match self.last_usage {
                Some((_, c)) if !self.streaming => c.saturating_sub(think),
                _ => est(&m.text),
            };
            (think, m.think_ms.unwrap_or(0) as u64, answer)
        });
        ReasoningStats {
            last,
            budget: thinking_budget(&self.cfg),
            tps: self.last_tps,
            ctx: self.last_ctx.zip(self.ctx_size),
            answers: answers.len(),
            think_total: answers.iter().map(|m| est(&m.thinking)).sum(),
            think_ms_total: answers.iter().map(|m| m.think_ms.unwrap_or(0) as u64).sum(),
        }
    }

    pub fn open_picker(&mut self, kind: PickKind, idx: usize) {
        self.picker = Some(Picker { kind, idx, input: String::new() });
    }

    /// Rows in the open picker.
    pub fn picker_len(&self) -> usize {
        match self.picker.as_ref().map(|p| p.kind) {
            Some(PickKind::Model) => self.models.len(),
            Some(PickKind::Effort) => EFFORT_ROWS,
            Some(PickKind::Profile) => self.prof_list.len() + 1, // + "manage profiles…"
            Some(PickKind::Mode) => ChatMode::ALL.len(),
            _ => 0,
        }
    }

    /// Enter in the picker.
    pub fn picker_choose(&mut self) {
        let Some(p) = self.picker.take() else { return };
        match p.kind {
            PickKind::Model => {
                if p.idx < self.models.len() && p.idx != self.chat_model {
                    if !self.ask_memory(p.idx, true) {
                        self.enter_chat(p.idx);
                        let label = self.models[p.idx].label.clone();
                        self.toast(format!("✓ {label}"));
                    }
                }
            }
            PickKind::Effort => {
                // values are saved as they change; ⏎ just closes
                let e = self.cfg.effort.clone();
                self.toast(format!("✓ effort {e}"));
            }
            PickKind::Profile => {
                if p.idx >= self.prof_list.len() {
                    self.open_profiles();
                } else {
                    let slug = self.prof_list[p.idx].0.clone();
                    if slug != self.cfg.profile {
                        self.switch_profile(&slug);
                    }
                }
            }
            PickKind::Mode => {
                if let Some(m) = ChatMode::ALL.get(p.idx) {
                    self.set_mode(*m);
                }
            }
            PickKind::Export => match self.export(p.input.trim()) {
                Ok(path) => {
                    self.sys(format!("saved → {path}"));
                    self.toast("✓ chat exported");
                }
                Err(e) => {
                    self.toast(format!("✗ {e}"));
                    self.picker = Some(p); // keep it open to fix the path
                }
            },
        }
    }

    fn default_export_path(&self) -> std::path::PathBuf {
        crate::paths::data_dir().join("exports").join(format!("chat-{}.md", utc_stamp()))
    }

    /// Index of the last user message (start of the last exchange).
    fn last_user_idx(&self) -> Option<usize> {
        self.msgs.iter().rposition(|m| m.role == Role::User)
    }

    /// Text of the last non-empty assistant answer.
    pub fn last_answer(&self) -> Option<String> {
        self.msgs
            .iter()
            .rev()
            .find(|m| m.role == Role::Assistant && !m.text.is_empty())
            .map(|m| m.text.clone())
    }

    /// Chat as Markdown (user + assistant turns only).
    pub fn transcript_md(&self) -> String {
        let label = &self.models[self.chat_model].label;
        let mut out = format!("# LairZ chat — {label}\n");
        for m in &self.msgs {
            if m.text.is_empty() {
                continue;
            }
            match m.role {
                Role::User => out.push_str(&format!("\n## You\n\n{}\n", m.text)),
                Role::Assistant => out.push_str(&format!("\n## {label}\n\n{}\n", m.text)),
                Role::System | Role::Tool => {}
            }
        }
        out
    }

    /// Write the transcript to `arg` (or a timestamped file under
    /// ~/.local/share/lairz/exports). Returns the path written.
    fn export(&self, arg: &str) -> Result<String, String> {
        if self.last_user_idx().is_none() {
            return Err("nothing to export yet".into());
        }
        let home = dirs::home_dir().unwrap_or_else(|| ".".into());
        let path = if arg.is_empty() {
            self.default_export_path()
        } else if let Some(rest) = arg.strip_prefix("~/") {
            home.join(rest)
        } else {
            std::path::PathBuf::from(arg)
        };
        if let Some(d) = path.parent() {
            if !d.as_os_str().is_empty() {
                std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
            }
        }
        std::fs::write(&path, self.transcript_md()).map_err(|e| e.to_string())?;
        Ok(path.display().to_string())
    }

    // --- command popup (shown while typing "/xyz") ---

    /// Commands matching the typed prefix; empty when the popup is hidden.
    pub fn palette(&self) -> Vec<&'static Command> {
        let t = self.input.as_str();
        if self.streaming || !t.starts_with('/') || t.contains(char::is_whitespace) {
            return Vec::new();
        }
        // name matches first (so "/co" → /copy before /help's alias /commands)
        let by_name = COMMANDS.iter().filter(|c| c.name.starts_with(t));
        let by_alias = COMMANDS
            .iter()
            .filter(|c| !c.name.starts_with(t) && c.aliases.iter().any(|a| a.starts_with(t)));
        by_name.chain(by_alias).collect()
    }

    pub(crate) fn sys(&mut self, text: String) {
        self.msgs.push(Msg::new(Role::System, text));
        self.scroll_top = None; // show the new system line
    }

    /// Pick up the background update-check result (once).
    pub fn poll_update(&mut self) {
        let Some(rx) = &self.update_rx else { return };
        if let Ok(v) = rx.try_recv() {
            self.update_rx = None;
            // popup only if not skipped; the menu still shows a hint
            self.update_popup = self.cfg.skip_version != v;
            self.update_avail = Some(v);
        }
    }

    // --- selection / clipboard ---

    /// Screen cell → transcript (line, col), or None if outside the transcript.
    /// `clamp` pins points above/below the view to its edge (used while dragging).
    pub fn cell_to_pos(&self, x: u16, y: u16, clamp: bool) -> Option<(usize, usize)> {
        let r = self.chat_rect.get();
        if r.width == 0 || r.height == 0 {
            return None;
        }
        let inside = x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height;
        if !inside && !clamp {
            return None;
        }
        let row = y.clamp(r.y, r.y + r.height - 1) - r.y;
        let col = x.saturating_sub(r.x).min(r.width.saturating_sub(1));
        let n = self.chat_plain.borrow().len();
        let line = (self.chat_top.get() + row as usize).min(n.saturating_sub(1));
        Some((line, col as usize))
    }

    /// Selected text, trailing spaces trimmed per line.
    pub fn selected_text(&self) -> String {
        let Some(sel) = self.sel else { return String::new() };
        let (a, b) = sel.ordered();
        let plain = self.chat_plain.borrow();
        let mut out: Vec<String> = Vec::new();
        for i in a.0..=b.0.min(plain.len().saturating_sub(1)) {
            let from = if i == a.0 { a.1 } else { 0 };
            let to = if i == b.0 { b.1 + 1 } else { usize::MAX };
            out.push(slice_cols(&plain[i], from, to).trim_end().to_string());
        }
        // drop leading/trailing empty lines
        while out.last().is_some_and(|l| l.is_empty()) {
            out.pop();
        }
        while out.first().is_some_and(|l| l.is_empty()) {
            out.remove(0);
        }
        out.join("\n")
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), std::time::Instant::now()));
    }

    /// Copy text to the clipboard and say so in a toast.
    pub fn copy_to_clipboard(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let n = text.chars().count();
        if crate::clipboard::copy(text) {
            self.toast(format!("✓ copied {n} chars"));
        } else {
            self.toast("✗ copy failed (no clipboard)");
        }
    }

    /// Toast sliding in or out (needs smooth frames)?
    pub fn toast_moving(&self) -> bool {
        self.toast.as_ref().is_some_and(|(_, t)| {
            let ms = t.elapsed().as_millis();
            ms < TOAST_IN_MS || ms + TOAST_OUT_MS > TOAST_MS
        })
    }

    /// Drop the toast once it has been visible long enough.
    pub fn expire_toast(&mut self) {
        if self.toast.as_ref().is_some_and(|(_, t)| t.elapsed().as_millis() > TOAST_MS) {
            self.toast = None;
        }
        // the next waiting message takes the empty place
        if self.toast.is_none() {
            if let Some(next) = self.toast_queue.pop_front() {
                self.toast(next);
            }
        }
    }

    /// Show `msg` now, or once the toasts already waiting have been shown.
    pub fn queue_toast(&mut self, msg: impl Into<String>) {
        if self.toast.is_none() && self.toast_queue.is_empty() {
            self.toast(msg);
        } else {
            self.toast_queue.push_back(msg.into());
        }
    }

    // --- input line editing (cursor aware) ---

    /// Cursor position as a char index into `input`.
    pub fn cursor(&self) -> usize {
        let n = self.input.chars().count();
        n - self.cursor_back.min(n)
    }

    fn byte_at(&self, char_idx: usize) -> usize {
        self.input.char_indices().nth(char_idx).map_or(self.input.len(), |(b, _)| b)
    }

    pub fn insert_str(&mut self, t: &str) {
        self.ghost = None; // typing replaces the fading text
        let at = self.byte_at(self.cursor());
        self.input.insert_str(at, t);
    }

    pub fn backspace(&mut self) {
        let c = self.cursor();
        if c > 0 {
            let at = self.byte_at(c - 1);
            let ch = self.input.remove(at);
            self.ghost_add(c - 1, &ch.to_string(), true);
        }
    }

    pub fn delete_forward(&mut self) {
        let c = self.cursor();
        if c < self.input.chars().count() {
            let at = self.byte_at(c);
            let ch = self.input.remove(at);
            self.cursor_back = self.cursor_back.saturating_sub(1);
            self.ghost_add(c, &ch.to_string(), false);
        }
    }

    /// Ctrl-U: clear the line (with the fade-out).
    pub fn clear_input(&mut self) {
        if !self.input.is_empty() {
            let all = std::mem::take(&mut self.input);
            self.cursor_back = 0;
            self.ghost_add(0, &all, true);
        }
    }

    /// Record deleted text at char index `at`. Consecutive deletes at the
    /// same spot grow one ghost: backspaces prepend, forward-deletes append.
    fn ghost_add(&mut self, at: usize, text: &str, before: bool) {
        let live = self.ghost_alive();
        match &mut self.ghost {
            Some(g) if live && before && g.at == at + text.chars().count() => {
                g.text.insert_str(0, text);
                g.at = at;
                g.born = std::time::Instant::now();
            }
            Some(g) if live && !before && g.at == at => {
                g.text.push_str(text);
                g.born = std::time::Instant::now();
            }
            _ => {
                self.ghost = Some(Ghost { text: text.to_string(), at, born: std::time::Instant::now() });
            }
        }
    }

    pub fn ghost_alive(&self) -> bool {
        self.ghost.as_ref().is_some_and(|g| g.born.elapsed().as_millis() < FADE_MS)
    }

    /// Ghost to draw now: alive and still at the cursor.
    pub fn ghost_now(&self) -> Option<&Ghost> {
        self.ghost.as_ref().filter(|g| self.ghost_alive() && g.at == self.cursor())
    }

    /// Cursor drawn in this frame? Solid right after a key, then blinks.
    pub fn cursor_on(&self) -> bool {
        self.blink_epoch.elapsed().as_millis() % (2 * BLINK_MS) < BLINK_MS
    }

    pub fn cursor_left(&mut self) {
        if self.cursor() > 0 {
            self.cursor_back = self.cursor_back.min(self.input.chars().count()) + 1;
        }
    }

    pub fn cursor_right(&mut self) {
        self.cursor_back = self.cursor_back.min(self.input.chars().count()).saturating_sub(1);
    }

    pub fn cursor_home(&mut self) {
        self.cursor_back = self.input.chars().count();
    }

    pub fn cursor_end(&mut self) {
        self.cursor_back = 0;
    }

    /// Ctrl-W: delete the word before the cursor (and spaces before it).
    pub fn delete_word(&mut self) {
        let chars: Vec<char> = self.input.chars().collect();
        let c = self.cursor();
        let mut i = c;
        while i > 0 && chars[i - 1] == ' ' {
            i -= 1;
        }
        while i > 0 && chars[i - 1] != ' ' {
            i -= 1;
        }
        let (a, b) = (self.byte_at(i), self.byte_at(c));
        let gone: String = self.input[a..b].to_string();
        self.input.replace_range(a..b, "");
        if !gone.is_empty() {
            self.ghost_add(i, &gone, true);
        }
    }

    /// Shift+Tab: next chat mode.
    pub fn cycle_mode(&mut self) {
        let next = self.mode.next();
        self.set_mode(next);
    }

    /// Change the permission mode and remember it in the profile. Full is
    /// saved as auto, so a restart never starts in full.
    pub fn set_mode(&mut self, m: ChatMode) {
        self.mode = m;
        self.cfg.mode = if m == ChatMode::Full { "auto".into() } else { m.name().into() };
        self.cfg.save();
        self.toast(format!("✓ {} mode", m.name()));
    }

    /// The answer ended (done, error or interrupt): close the thinking
    /// phase and reset the stream state.
    pub(crate) fn finish_answer(&mut self) {
        let mut out_chars = None;
        let mut acts = Vec::new();
        if let Some(m) = self.msgs.iter_mut().rev().find(|m| m.role == Role::Assistant) {
            let (clean, a) = crate::memory::take_tags(&m.text);
            if !a.is_empty() {
                m.text = clean;
                acts = a;
            }
            if !m.thinking.is_empty() && m.think_ms.is_none() {
                m.think_ms = Some(m.started.elapsed().as_millis());
            }
            if !m.text.is_empty() || !m.thinking.is_empty() {
                out_chars = Some(m.text.chars().count() + m.thinking.chars().count());
            }
        }
        if let Some((p, c)) = self.usage_now {
            self.last_ctx = Some(p + c);
        }
        self.last_usage = self.usage_now;
        if self.ctx_size.is_none() {
            self.ctx_size = self.models.get(self.chat_model).and_then(|m| server_ctx(m.port));
        }
        // usage history: exact counts from the server, else an estimate
        if self.usage_now.is_some() || out_chars.is_some() {
            let (prompt, completion, est) = match self.usage_now {
                Some((p, c)) => (p, c, false),
                None => ((self.req_chars / 4) as u64, (out_chars.unwrap_or(0) / 4) as u64, true),
            };
            let model = self.models.get(self.chat_model).map(|m| m.label.clone()).unwrap_or_default();
            let _ = crate::usage::record(&crate::usage::Entry {
                ts: crate::usage::now(),
                profile: self.cfg.profile.clone(),
                model,
                prompt,
                completion,
                est,
                tps: self.last_tps.unwrap_or(0.0),
                pp: self.last_pp.unwrap_or(0.0),
                ctx: self.ctx_size.unwrap_or(0),
            });
        }
        self.streaming = false;
        self.thinking = false;
        self.rx = None;
        self.usage_now = None;
        self.apply_memory(acts);
    }

    /// The profile's memory setting: "off", "ask" or "auto" (unknown = off).
    pub fn memory_mode(&self) -> &'static str {
        match self.cfg.memory.as_str() {
            "ask" => "ask",
            "auto" => "auto",
            _ => "off",
        }
    }

    /// Run what the model asked for. off: nothing (one line per chat).
    /// ask: facts go to the "remember?" popup. auto: save now (toast).
    /// Forgetting always asks first.
    fn apply_memory(&mut self, acts: Vec<crate::memory::Action>) {
        use crate::memory::{self, Action, Added};
        let mode = self.memory_mode();
        if mode == "off" {
            if !acts.is_empty() && !self.memory_off_noted {
                self.memory_off_noted = true;
                self.sys("memory is off — not saved (/settings to turn on)".into());
            }
            return;
        }
        for a in acts {
            match a {
                Action::Remember { global, text } => {
                    let p = if global { memory::global_path() } else { memory::profile_path(&self.cfg.profile) };
                    if mode == "ask" {
                        if let Some(f) = memory::would_save(&p, &text) {
                            self.remember_ask.get_or_insert_with(Vec::new).push((p, f));
                        }
                    } else if let Added::Yes(f) = memory::add(&p, &text) {
                        let short: String = f.chars().take(40).collect();
                        let dots = if f.chars().count() > 40 { "…" } else { "" };
                        self.toast(format!("✓ remembered: {short}{dots}"));
                    }
                }
                Action::Forget(words) => {
                    self.ask_forget(&words);
                }
            }
        }
    }

    /// One popup at a time: the agent loop's question (approval, LOOP?,
    /// ask_user) first, then FORGET?, then REMEMBER?.
    /// The question that is not on top waits.
    pub fn forget_on_top(&self) -> bool {
        self.forget_ask.is_some() && !self.loop_asks()
    }

    pub fn remember_on_top(&self) -> bool {
        self.remember_ask.is_some() && !self.loop_asks() && self.forget_ask.is_none()
    }

    /// Is the agent loop waiting for an answer (approval, LOOP?, ask_user)?
    fn loop_asks(&self) -> bool {
        self.convo.approval.is_some() || self.convo.loop_ask.is_some() || self.convo.user_ask.is_some()
    }

    /// "remember?" popup answer: y = save the listed facts, n / esc = skip them.
    pub fn answer_remember(&mut self, yes: bool) {
        let Some(facts) = self.remember_ask.take() else { return };
        if !yes {
            return;
        }
        let n = facts.iter().filter(|(p, f)| matches!(crate::memory::add(p, f), crate::memory::Added::Yes(_))).count();
        if n > 0 {
            self.toast(format!("✓ remembered {n} fact{}", if n == 1 { "" } else { "s" }));
        }
    }

    /// Open the "forget?" popup for facts containing `words` (both files).
    /// Returns false when nothing matches.
    pub fn ask_forget(&mut self, words: &str) -> bool {
        use crate::memory;
        let mut hits = Vec::new();
        for p in [memory::global_path(), memory::profile_path(&self.cfg.profile)] {
            for f in memory::matching(&memory::load(&p), words) {
                hits.push((p.clone(), f));
            }
        }
        if hits.is_empty() {
            return false;
        }
        self.forget_ask = Some(hits);
        true
    }

    /// Forget popup answer.
    pub fn answer_forget(&mut self, yes: bool) {
        let Some(hits) = self.forget_ask.take() else { return };
        if !yes {
            return;
        }
        let mut n = 0;
        for (p, f) in &hits {
            n += crate::memory::remove(p, std::slice::from_ref(f));
        }
        self.toast(format!("✓ forgot {n} memor{}", if n == 1 { "y" } else { "ies" }));
    }

    /// Waiting for the second Esc (for what is happening now)?
    pub fn esc_armed(&self) -> bool {
        self.esc_at.is_some_and(|t| t.elapsed().as_millis() < ESC_WINDOW_MS) && self.esc_for_stream == self.busy()
    }

    /// Esc in chat. Always two presses within 3 s: while answering the
    /// second one interrupts, when idle it goes back to the menu. A press
    /// armed while answering never counts for leaving (an answer that ends
    /// between the two presses can't throw you out of the chat).
    /// Returns true if the second press acted.
    pub fn chat_esc(&mut self) -> bool {
        if self.esc_armed() {
            self.esc_at = None;
            if self.busy() {
                self.stop_stream();
            } else {
                self.screen = Screen::Menu;
            }
            true
        } else {
            self.esc_at = Some(std::time::Instant::now());
            self.esc_for_stream = self.busy();
            false
        }
    }

    /// Stop the answer being generated. Dropping the receiver ends the
    /// worker thread, which closes the HTTP stream so the server stops too.
    pub fn stop_stream(&mut self) {
        if !self.busy() {
            return;
        }
        if self.streaming {
            self.finish_answer();
        }
        self.stop_loop(); // also stops a running tool and forgets the queue
        self.sys("interrupted".into());
    }

    // --- input history ---

    /// Remember a sent line (skips repeats of the last entry).
    pub fn remember(&mut self, line: &str) {
        if !line.is_empty() && self.history.last().map(|s| s.as_str()) != Some(line) {
            self.history.push(line.to_string());
        }
        self.hist_idx = None;
    }

    pub fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let i = match self.hist_idx {
            None => self.history.len() - 1,
            Some(i) => i.saturating_sub(1),
        };
        self.hist_idx = Some(i);
        self.input = self.history[i].clone();
        self.cursor_back = 0;
    }

    pub fn history_next(&mut self) {
        match self.hist_idx {
            Some(i) if i + 1 < self.history.len() => {
                self.hist_idx = Some(i + 1);
                self.input = self.history[i + 1].clone();
                self.cursor_back = 0;
            }
            Some(_) => {
                self.hist_idx = None;
                self.input.clear();
            }
            None => {}
        }
    }

    // --- chat scrolling ---

    /// Highest valid first-visible-line index for the current transcript.
    fn scroll_max(&self) -> usize {
        let (total, h) = self.chat_view.get();
        total.saturating_sub(h)
    }

    pub fn scroll_up(&mut self, n: usize) {
        let max = self.scroll_max();
        if max == 0 {
            return;
        }
        let cur = self.scroll_top.unwrap_or(max).min(max);
        self.scroll_top = Some(cur.saturating_sub(n));
    }

    pub fn scroll_down(&mut self, n: usize) {
        if let Some(t) = self.scroll_top {
            let nt = t + n;
            // reaching the bottom re-enables follow mode
            self.scroll_top = if nt >= self.scroll_max() { None } else { Some(nt) };
        }
    }

    pub fn scroll_to_top(&mut self) {
        if self.scroll_max() > 0 {
            self.scroll_top = Some(0);
        }
    }

    pub fn scroll_to_bottom(&mut self) {
        self.scroll_top = None;
    }

    /// One page = visible height minus a little overlap for context.
    pub fn page(&self) -> usize {
        self.chat_view.get().1.saturating_sub(2).max(1)
    }

    /// Lines hidden below the view (0 when following the bottom).
    pub fn lines_below(&self) -> usize {
        match self.scroll_top {
            None => 0,
            Some(t) => {
                let (total, h) = self.chat_view.get();
                total.saturating_sub(t.min(self.scroll_max()) + h)
            }
        }
    }

    fn resolve_model(&self, arg: &str) -> Option<usize> {
        if arg.is_empty() {
            return None;
        }
        if let Ok(n) = arg.parse::<usize>() {
            if n >= 1 && n <= self.models.len() {
                return Some(n - 1);
            }
        }
        self.models
            .iter()
            .position(|m| m.name == arg || m.label.eq_ignore_ascii_case(arg))
    }

    /// Cheap probe (one pgrep): which models have a live server, matched by port.
    pub fn refresh_running(&mut self) {
        let servers = stats::servers();
        for (i, m) in self.models.iter().enumerate() {
            let p = m.port.to_string();
            self.running[i] = servers.iter().any(|(_, port)| *port == p);
        }
    }

    /// Start/stop/restart the selected model's systemd unit.
    pub fn server_action(&mut self, action: &str) {
        if self.menu_idx >= self.models.len() {
            return;
        }
        if action == "start" && self.ask_memory(self.menu_idx, false) {
            return;
        }
        let i = self.menu_idx;
        let label = self.models[i].label.clone();
        match self.models[i].unit.clone() {
            Some(u) => {
                let ok = if action == "stop" { stats::unit_ctl("stop", &u) } else { self.start_unit(i, action) };
                self.status = format!("{action} {label} {}", if ok { "✓" } else { "failed" });
                self.refresh_running();
            }
            None => {
                self.status = format!("{label}: no server unit");
            }
        }
    }

    /// Before starting a stopped server: if its files do not fit in free
    /// RAM + VRAM, open the memory popup and return true (caller waits).
    pub fn ask_memory(&mut self, idx: usize, chat: bool) -> bool {
        let Some(m) = self.models.get(idx) else { return false };
        if m.unit.is_none() || self.running.get(idx).copied().unwrap_or(false) {
            return false;
        }
        let size = |m: &Model| stats::file_bytes(&m.path) + m.mmproj.as_deref().map_or(0, stats::file_bytes);
        let need = size(m);
        // what each other running server really holds; its mmapped model file
        // still counts as "available" page cache for Linux, so take that out
        let mut file_pages = 0;
        let running: Vec<(usize, u64)> = (0..self.models.len())
            .filter(|&j| j != idx && self.running.get(j).copied().unwrap_or(false))
            .filter_map(|j| {
                let (file, ram, vram) = stats::unit_usage(self.models[j].unit.as_deref()?)?;
                file_pages += file;
                Some((j, ram + vram))
            })
            .collect();
        let free = (stats::mem_available() + stats::vram_free()).saturating_sub(file_pages);
        let stop = plan_stops(need, free, &running);
        if stop.is_empty() {
            return false;
        }
        self.mem_ask = Some(MemAsk { idx, chat, need, free, stop });
        true
    }

    /// Memory popup answer: y = stop the listed servers, then go on;
    /// s = go on without stopping; esc = cancel.
    pub fn answer_memory(&mut self, stop: bool) {
        let Some(a) = self.mem_ask.take() else { return };
        if stop {
            for &j in &a.stop {
                if let Some(u) = self.models[j].unit.clone() {
                    stats::unit_ctl("stop", &u);
                }
            }
            self.refresh_running();
        }
        if a.chat {
            self.enter_chat(a.idx);
        } else if self.models[a.idx].unit.is_some() {
            let label = self.models[a.idx].label.clone();
            self.status = if self.start_unit(a.idx, "start") { format!("start {label} ✓") } else { format!("start {label} failed") };
            self.refresh_running();
        }
    }

    /// Switch the chat's skill on (Some) or off (None).
    pub fn set_skill(&mut self, s: Option<crate::skills::Skill>) {
        match &s {
            Some(k) => {
                let big = crate::skills::note(k).map_or(0, |n| n.chars().count());
                let warn = if big >= crate::skills::MAX_CHARS { " (long: cut to fit)" } else { "" };
                self.sys(format!("✦ skill {} on for this chat{warn} · /skills off to stop", k.name));
                self.toast(format!("✦ {}", k.name));
            }
            None if self.active_skill.is_some() => self.sys("skill off".into()),
            None => {}
        }
        self.active_skill = s;
    }

    /// Open the skills page (from the menu or `/skills`).
    pub fn open_skills(&mut self) {
        // an answer may still raise a question that only the chat draws
        if self.streaming || self.convo.running.is_some() {
            self.toast("wait for the answer to finish");
            return;
        }
        self.skills.from = self.screen;
        self.skills.url = None;
        self.skills.confirm = false;
        self.skills.rows.clear(); // start at the top
        self.skills.idx = 0;
        if self.skills.job.is_none() {
            self.skills.report.clear();
        }
        self.reload_skills();
        self.screen = Screen::Skills;
    }

    /// Re-read the skills; the same one stays selected.
    fn reload_skills(&mut self) {
        let sel = self.skills.rows.get(self.skills.idx).map(|e| e.folder.clone());
        self.skills.rows = crate::skills::entries();
        let same = sel.and_then(|f| self.skills.rows.iter().position(|e| e.folder == f));
        self.skills.idx = same.unwrap_or(self.skills.idx).min(self.skills.rows.len().saturating_sub(1));
    }

    /// Take `folders` out of the auto list. A skill that is deleted or newly
    /// added must never be loadable by the model until the user says so.
    fn forget_auto(&mut self, folders: &[String]) {
        let before = self.cfg.skills_auto.len();
        self.cfg.skills_auto.retain(|n| !folders.contains(n));
        if self.cfg.skills_auto.len() != before {
            self.cfg.save();
        }
    }

    /// space: let the model load the selected skill by itself, or not.
    pub fn skills_toggle_auto(&mut self) {
        let Some(e) = self.skills.rows.get(self.skills.idx) else { return };
        let (folder, broken) = (e.folder.clone(), e.broken);
        if self.cfg.skills_auto.contains(&folder) {
            self.cfg.skills_auto.retain(|n| *n != folder);
        } else if broken {
            self.toast("✗ broken skill: no SKILL.md to load");
            return;
        } else {
            self.cfg.skills_auto.push(folder);
        }
        self.cfg.save();
        if self.cfg.load_err.is_some() {
            self.toast("✗ not saved: config.toml has an error");
        }
    }

    /// ⏎: switch the selected skill on in the chat the page was opened from.
    pub fn skills_use(&mut self) {
        let Some(e) = self.skills.rows.get(self.skills.idx) else { return };
        if e.broken {
            self.toast("✗ broken skill: no SKILL.md to load");
        } else if self.skills.from != Screen::Chat {
            self.toast("open a model first, then /skills");
        } else {
            let s = e.skill();
            self.screen = Screen::Chat;
            self.set_skill(Some(s));
        }
    }

    /// The delete question was answered with yes.
    pub fn skills_delete(&mut self) {
        let Some(e) = self.skills.rows.get(self.skills.idx).cloned() else { return };
        if let Err(err) = crate::skills::remove(&e.folder) {
            self.toast(format!("✗ {err}"));
            return;
        }
        if self.active_skill.as_ref().is_some_and(|a| a.path == e.path) {
            self.set_skill(None);
        }
        self.reload_skills();
        self.forget_auto(std::slice::from_ref(&e.folder));
        let how = if e.link.is_some() { "link removed" } else { "moved to the trash" };
        self.toast(format!("✓ {}: {how}", e.name));
    }

    /// `/skills import` and `i`: copy skills from Claude Code / OpenCode.
    pub fn skills_import(&mut self) -> String {
        use crate::skills;
        let before: Vec<String> = skills::entries().into_iter().map(|e| e.folder).collect();
        let added = skills::import(&skills::import_sources(), &skills::dir());
        let new: Vec<String> = skills::entries().into_iter().map(|e| e.folder).filter(|f| !before.contains(f)).collect();
        self.forget_auto(&new);
        self.reload_skills();
        if added.is_empty() {
            "import: nothing new (all skills already here)".to_string()
        } else {
            format!("imported {} skill{}: {}", added.len(), if added.len() == 1 { "" } else { "s" }, added.join(", "))
        }
    }

    /// Run a git job off the UI thread; `poll_skills` takes its report.
    fn skills_job(&mut self, what: String, job: impl FnOnce() -> crate::skills::AddReport + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(job());
        });
        self.skills.job = Some(rx);
        self.skills.report = vec![format!("◐ {what}…")];
    }

    /// `a` + ⏎: clone a skill repo.
    pub fn skills_add(&mut self, url: &str) {
        use crate::skills;
        if self.skills.job.is_some() {
            self.toast("git is still running");
            return;
        }
        match skills::repo_name(url) {
            Err(e) => self.toast(format!("✗ {e}")), // the input stays open
            Ok(name) => {
                self.skills.url = None;
                let (url, to, repos) = (url.to_string(), skills::dir(), skills::repos_dir());
                self.skills_job(format!("cloning {name}"), move || skills::add(&url, &to, &repos));
            }
        }
    }

    /// `u`: pull every cloned skill repo.
    pub fn skills_update(&mut self) {
        use crate::skills;
        if self.skills.job.is_some() {
            self.toast("git is still running");
            return;
        }
        let repos = skills::repos_dir();
        self.skills_job("updating repos".into(), move || {
            let mut lines = skills::update(&repos);
            if lines.is_empty() {
                lines.push("no repos to update (a adds one)".into());
            }
            skills::AddReport { added: Vec::new(), lines }
        });
    }

    /// Take the result of a finished git job.
    pub fn poll_skills(&mut self) {
        use std::sync::mpsc::TryRecvError;
        let Some(rx) = &self.skills.job else { return };
        let r = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => crate::skills::AddReport { added: Vec::new(), lines: vec!["✗ the git job stopped".into()] },
        };
        self.skills.job = None;
        self.forget_auto(&r.added);
        self.reload_skills();
        self.skills.report = r.lines;
        if self.screen != Screen::Skills {
            if let Some(first) = self.skills.report.first().cloned() {
                self.queue_toast(first);
            }
        }
    }

    /// `/image <file>`: read a picture and keep it for the next message.
    pub fn attach_image(&mut self, arg: &str) {
        if arg.is_empty() {
            self.sys(match &self.pending_image {
                Some((n, _)) => format!("📎 {n} goes with your next message (/image <file> to change)"),
                None => "usage: /image <file>  (png, jpg, webp, gif, bmp)".into(),
            });
            return;
        }
        if self.models.get(self.chat_model).is_none_or(|m| m.mmproj.is_none()) {
            self.sys("this model can't see pictures (no mmproj vision file in its models.toml entry)".into());
            return;
        }
        let path = match arg.strip_prefix("~/") {
            Some(r) => dirs::home_dir().map(|h| h.join(r)).unwrap_or_else(|| r.into()),
            None => std::path::PathBuf::from(arg),
        };
        let shown = tilde(&path);
        let Some(mime) = image_mime(&path.display().to_string()) else {
            self.sys(format!("not a picture: {shown}  (png, jpg, webp, gif, bmp)"));
            return;
        };
        match std::fs::read(&path) {
            Ok(b) if b.len() > 20 << 20 => self.sys(format!("picture too big: {shown} ({}, max 20 MB)", gb(b.len() as u64))),
            Ok(b) => {
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(shown);
                self.sys(format!("📎 {name} attached · it goes with your next message"));
                self.pending_image = Some((name, format!("data:{mime};base64,{}", base64(&b))));
            }
            Err(e) => self.sys(format!("can't read {shown}: {e}")),
        }
    }

    /// Total selectable rows in the main menu: models + Settings, Profiles, Skills, Stats, Quit.
    pub fn menu_len(&self) -> usize {
        self.models.len() + 5
    }

    pub fn menu_down(&mut self) {
        let n = self.menu_len();
        self.menu_idx = (self.menu_idx + 1) % n;
    }
    pub fn menu_up(&mut self) {
        let n = self.menu_len();
        self.menu_idx = (self.menu_idx + n - 1) % n;
    }

    /// Activate the current menu row.
    pub fn menu_activate(&mut self) {
        let m = self.models.len();
        if self.menu_idx < m {
            self.launch_model(self.menu_idx);
        } else if self.menu_idx == m {
            self.screen = Screen::Settings;
            self.settings_idx = 0;
        } else if self.menu_idx == m + 1 {
            self.open_profiles();
        } else if self.menu_idx == m + 2 {
            self.open_skills();
        } else if self.menu_idx == m + 3 {
            self.refresh_stats();
            self.screen = Screen::Stats;
        } else {
            self.quit = true;
        }
    }

    /// (Re)load the usage tab for `usage_month` (current month if empty).
    pub fn load_usage(&mut self) {
        use crate::usage;
        if self.usage_month.is_empty() {
            self.usage_month = usage::month_of(usage::now());
        }
        self.usage_cache = usage::load(&self.usage_month);
        let n = usage::by_model(&self.usage_cache).len();
        self.usage_model = self.usage_model.min(n);
        let days = usage::days_in(&self.usage_month);
        if self.usage_day == 0 {
            self.usage_day = if self.usage_month == usage::month_of(usage::now()) { usage::day_of(usage::now()) } else { 1 };
        }
        self.usage_day = self.usage_day.clamp(1, days);
        self.usage_year = usage::year_total(usage::ym(&self.usage_month).0);
    }

    /// Change month (dir = -1 older, +1 newer); never past the current month.
    pub fn usage_month_step(&mut self, dir: i32) {
        use crate::usage;
        let next = usage::step_month(&self.usage_month, dir);
        if next > usage::month_of(usage::now()) {
            return;
        }
        self.usage_month = next;
        self.usage_model = 0;
        self.load_usage();
    }

    /// Move the day cursor; walking off the month goes to the next/previous one.
    pub fn usage_move_day(&mut self, delta: i32) {
        use crate::usage;
        let mut d = self.usage_day as i32 + delta;
        if d < 1 {
            let before = self.usage_month.clone();
            self.usage_month_step(-1);
            if self.usage_month == before {
                return;
            }
            d += usage::days_in(&self.usage_month) as i32;
        } else if d > usage::days_in(&self.usage_month) as i32 {
            let overflow = d - usage::days_in(&self.usage_month) as i32;
            let before = self.usage_month.clone();
            self.usage_month_step(1);
            if self.usage_month == before {
                return;
            }
            d = overflow;
        }
        self.usage_day = d.max(1) as u32;
        self.load_usage();
    }

    /// Jump to today.
    pub fn usage_today(&mut self) {
        use crate::usage;
        self.usage_month = usage::month_of(usage::now());
        self.usage_day = usage::day_of(usage::now());
        self.load_usage();
    }

    /// Stats screen: start the background sampler if needed and take the
    /// snapshots it sent (one per second; the charts get one point each).
    pub fn refresh_stats(&mut self) {
        if self.stats_rx.is_none() {
            self.stats_recent = crate::usage::load(&crate::usage::month_of(crate::usage::now()));
            self.stats_rx = Some(crate::sampler::spawn());
        }
        let mut got = false;
        while let Some(snap) = self.stats_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            if self.stats.is_some() {
                // the first snapshot has no rates yet
                push_capped(&mut self.cpu_hist, snap.cpu.total);
                if let Some(g) = snap.gpus.first() {
                    push_capped(&mut self.gpu_hist, g.util);
                }
            }
            self.stats = Some(snap);
            got = true;
        }
        if got {
            if let Some(s) = &self.stats {
                for (i, m) in self.models.iter().enumerate() {
                    self.running[i] = s.servers.contains_key(&m.port);
                }
            }
        }
    }

    /// Leaving the stats screen: stop the sampler (its thread ends).
    pub fn stop_stats(&mut self) {
        self.stats_rx = None;
    }

    /// The model whose server settings (context, threads) the settings page
    /// shows: the chat's model, else the highlighted menu row, else the last
    /// one launched.
    pub fn settings_model(&self) -> Option<usize> {
        if self.models.is_empty() {
            return None;
        }
        if self.screen == Screen::Chat {
            return Some(self.chat_model.min(self.models.len() - 1));
        }
        if self.menu_idx < self.models.len() {
            return Some(self.menu_idx);
        }
        Some(self.models.iter().position(|m| m.name == self.cfg.last_model).unwrap_or(0))
    }

    /// Save a server setting (`ctx` or `threads`) for model `i` in the
    /// profile's models.toml and refresh its systemd drop-in.
    fn set_server_value(&mut self, i: usize, key: &str, v: u32) {
        let path = crate::profile::models_path(&self.cfg.profile);
        if let Err(e) = crate::model::set_field(&path, &self.models[i].name, key, Some(v)) {
            self.toast(format!("✗ not saved: {e}"));
            return;
        }
        match key {
            "ctx" => self.models[i].ctx = Some(v),
            _ => self.models[i].threads = Some(v),
        }
        let running = self.running.get(i).copied().unwrap_or(false);
        match crate::server::sync(&self.models[i]) {
            Ok(true) if running => self.toast("✓ saved · restart the server to use it (R in the menu)"),
            Ok(_) => {}
            Err(e) => self.toast(format!("✗ server not updated: {e}")),
        }
    }

    /// Start (or restart) model `i`'s unit with its current settings.
    pub fn start_unit(&mut self, i: usize, action: &str) -> bool {
        let Some(u) = self.models.get(i).and_then(|m| m.unit.clone()) else { return false };
        // settings that can't reach the server: don't start it with old ones
        if let Err(e) = crate::server::sync(&self.models[i]) {
            self.status = format!("{action} {u} stopped: {e}");
            self.toast(format!("✗ {e}"));
            return false;
        }
        stats::unit_ctl(action, &u)
    }

    pub fn settings_down(&mut self) {
        self.settings_idx = (self.settings_idx + 1) % SETTINGS_FIELDS;
    }
    pub fn settings_up(&mut self) {
        self.settings_idx = (self.settings_idx + SETTINGS_FIELDS - 1) % SETTINGS_FIELDS;
    }

    /// Adjust the selected setting. dir = +1 / -1.
    pub fn settings_adjust(&mut self, dir: i32) {
        match self.settings_idx {
            0 => cycle(&mut self.cfg.effort, &EFFORTS, dir),
            1 => {
                self.cfg.budget_low = step_budget(self.cfg.budget_low, dir);
                self.cfg.budget_medium = self.cfg.budget_medium.max(self.cfg.budget_low);
            }
            2 => {
                self.cfg.budget_medium = step_budget(self.cfg.budget_medium, dir);
                self.cfg.budget_low = self.cfg.budget_low.min(self.cfg.budget_medium);
            }
            3 => {
                let Some(i) = self.settings_model() else { return };
                let m = &self.models[i];
                let base = m.ctx.or_else(|| server_ctx(m.port).map(|c| c as u32)).unwrap_or(16384);
                self.set_server_value(i, "ctx", crate::server::step_ctx(base, dir));
            }
            4 => {
                let Some(i) = self.settings_model() else { return };
                let cores = std::thread::available_parallelism().map_or(32, |n| n.get()) as i64;
                let v = (self.models[i].threads.unwrap_or(8) as i64 + dir as i64).clamp(1, cores);
                self.set_server_value(i, "threads", v as u32);
            }
            5 => {
                let v = (self.cfg.temp + dir as f32 * 0.05).clamp(0.0, 2.0);
                self.cfg.temp = (v * 100.0).round() / 100.0;
            }
            6 => cycle(&mut self.cfg.reasoning, &["on", "off", "auto"], dir),
            7 => {
                let v = self.cfg.scroll_lines as i64 + dir as i64;
                self.cfg.scroll_lines = v.clamp(1, 10) as u32;
            }
            8 => cycle(&mut self.cfg.update_check, &["on", "off"], dir),
            9 => cycle(&mut self.cfg.think_preview, &["mini", "medium", "off"], dir),
            10 => {
                cycle(&mut self.cfg.art_size, &["compact", "large"], dir);
                crate::art::set_compact(self.cfg.art_size != "large");
                if let Some(p) = crate::profile::load(&self.cfg.profile) {
                    self.look = p.look();
                }
            }
            11 => self.cfg.pc_info = !self.cfg.pc_info,
            12 => cycle(&mut self.cfg.memory, &["off", "ask", "auto"], dir),
            _ => {}
        }
        self.cfg.save();
    }
}

/// Chart history length (samples ≈ seconds).
pub const CHART_SAMPLES: usize = 120;

fn push_capped(q: &mut std::collections::VecDeque<f64>, v: f64) {
    q.push_back(v);
    while q.len() > CHART_SAMPLES {
        q.pop_front();
    }
}

fn cycle(cur: &mut String, opts: &[&str], dir: i32) {
    let i = opts.iter().position(|o| o == cur).unwrap_or(0) as i32;
    let n = opts.len() as i32;
    let ni = ((i + dir) % n + n) % n;
    *cur = opts[ni as usize].to_string();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Backend, Model};

    #[test]
    fn startup_errors_show_one_after_another() {
        let mut a = app();
        a.toast = None;
        for m in start_toasts(Some("bad key"), Some("profile.toml: oops".into())) {
            a.queue_toast(m);
        }
        let shown = |a: &App| a.toast.as_ref().map(|(m, _)| m.clone()).unwrap_or_default();
        assert!(shown(&a).contains("config.toml: bad key"));
        // the first one expires: the profile error takes its place
        let long_ago =
            std::time::Instant::now() - std::time::Duration::from_millis(TOAST_MS as u64 + 5);
        a.toast.as_mut().unwrap().1 = long_ago;
        a.expire_toast();
        assert!(shown(&a).contains("profile.toml: oops"));
        // and when that one expires, nothing is left
        a.toast.as_mut().unwrap().1 = long_ago;
        a.expire_toast();
        assert!(a.toast.is_none());
        assert!(start_toasts(None, None).is_empty());
    }

    fn app() -> App {
        // keep any config writes (/effort etc.) away from the real ~/.config
        crate::paths::use_test_root("app");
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

    /// The system message and tool list of the next request.
    fn prompt_start(a: &App) -> (serde_json::Value, serde_json::Value) {
        let b: serde_json::Value = serde_json::from_str(&a.request_body()).unwrap();
        let first = b["messages"][0].clone();
        assert_eq!(first["role"], "system");
        (first, b["tools"].clone())
    }

    #[test]
    fn prompt_start_survives_mode_switch_and_memory_saves() {
        let mut a = app();
        a.cfg.memory = "auto".into();
        a.mode = ChatMode::Ask;
        a.input = "hi".into();
        a.send(); // takes the memory note for this chat
        a.stop_stream();
        let before = prompt_start(&a);
        a.mode = ChatMode::Plan;
        assert_eq!(prompt_start(&a), before, "mode switch keeps the cached prompt start");
        crate::memory::add(&crate::memory::global_path(), "the user likes short answers");
        assert_eq!(prompt_start(&a), before, "a fact saved mid-chat waits for the next chat");
        a.chat_command("/clear");
        a.input = "again".into();
        a.send();
        a.stop_stream();
        assert!(prompt_start(&a).0["content"].as_str().unwrap().contains("short answers"), "a new chat sees it");
    }

    #[test]
    fn plan_note_rides_on_plan_messages_only() {
        let mut a = app();
        a.mode = ChatMode::Plan;
        a.input = "how?".into();
        a.send();
        a.stop_stream();
        a.mode = ChatMode::Ask;
        a.input = "go".into();
        a.send();
        a.stop_stream();
        let b: serde_json::Value = serde_json::from_str(&a.request_body()).unwrap();
        let users: Vec<&str> = b["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "user").map(|m| m["content"].as_str().unwrap()).collect();
        assert_eq!(users.len(), 2);
        assert!(users[0].starts_with("how?") && users[0].contains(PLAN_NOTE));
        assert_eq!(users[1], "go");
        assert!(!b["messages"][0]["content"].as_str().unwrap_or("").contains("PLAN mode"));
        assert_eq!(b["cache_prompt"], true);
        a.models[0].backend = Backend::Vllm;
        let b: serde_json::Value = serde_json::from_str(&a.request_body()).unwrap();
        assert!(b.get("cache_prompt").is_none(), "only llama-server gets the field");
    }

    #[test]
    fn clear_resets_the_loop_history() {
        let mut a = app();
        let call = crate::tools::ToolCall { id: "c1".into(), name: "shell".into(), args: serde_json::json!({"cmd": "ls"}) };
        a.convo.history.push(crate::convo::Ran { key: "k".into(), call });
        a.chat_command("/clear");
        assert!(a.convo.history.is_empty(), "/clear resets the loop check");
    }

    #[test]
    fn start_unit_stops_when_settings_cant_be_written() {
        let mut a = app();
        // a bad unit name makes server::sync fail before any systemctl call
        a.models[0].unit = Some("../bad".into());
        assert!(!a.start_unit(0, "start"));
        assert!(a.toast.as_ref().is_some_and(|(m, _)| m.starts_with('✗')));
    }

    #[test]
    fn reasoning_and_effort_reach_the_request() {
        let c = |r: &str, e: &str| Config { reasoning: r.into(), effort: e.into(), ..Config::default() };
        let mut b = serde_json::json!({});
        add_reasoning(&mut b, &c("auto", "low"));
        assert!(b.get("chat_template_kwargs").is_none());
        assert_eq!(b["reasoning_budget_tokens"], 1024);

        let mut b = serde_json::json!({});
        add_reasoning(&mut b, &c("on", "high"));
        assert_eq!(b["chat_template_kwargs"]["enable_thinking"], true);
        assert!(b.get("reasoning_budget_tokens").is_none()); // high = no limit

        let mut b = serde_json::json!({});
        add_reasoning(&mut b, &c("off", "medium"));
        assert_eq!(b["chat_template_kwargs"]["enable_thinking"], false);
        assert!(b.get("reasoning_budget_tokens").is_none()); // no thinking, no budget
    }

    #[test]
    fn reasoning_panel_rows_change_values() {
        let mut a = app();
        a.chat_command("/effort");
        a.effort_adjust(1); // effort row: low? → next
        let e = a.cfg.effort.clone();
        a.effort_adjust(-1);
        assert_ne!(a.cfg.effort, e);
        a.picker.as_mut().unwrap().idx = 1;
        a.cfg.reasoning = "auto".into();
        a.effort_adjust(-1);
        assert_eq!(a.cfg.reasoning, "off");
        // low limit can't pass medium; medium can't drop under low
        a.cfg.budget_low = 8192;
        a.cfg.budget_medium = 8192;
        a.picker.as_mut().unwrap().idx = 2;
        a.effort_adjust(1);
        assert_eq!((a.cfg.budget_low, a.cfg.budget_medium), (16384, 16384));
        a.picker.as_mut().unwrap().idx = 3;
        a.effort_adjust(-1);
        assert_eq!((a.cfg.budget_low, a.cfg.budget_medium), (8192, 8192));
        // budgets reach the request
        a.cfg.reasoning = "auto".into();
        a.cfg.effort = "low".into();
        a.cfg.budget_low = 2048;
        let mut b = serde_json::json!({});
        add_reasoning(&mut b, &a.cfg);
        assert_eq!(b["reasoning_budget_tokens"], 2048);
    }

    #[test]
    fn reasoning_stats_from_the_chat() {
        let mut a = app();
        assert!(a.reasoning_stats().last.is_none());
        let mut m = Msg::new(Role::Assistant, "x".repeat(40));
        m.thinking = "y".repeat(400);
        m.think_ms = Some(2500);
        a.msgs.push(m);
        a.last_usage = Some((100, 150));
        let st = a.reasoning_stats();
        assert_eq!(st.last, Some((100, 2500, 50)));
        assert_eq!((st.answers, st.think_total, st.think_ms_total), (1, 100, 2500));
        assert_eq!(short_tokens(1024), "1k");
        assert_eq!(short_tokens(1500), "1.5k");
        assert_eq!(short_tokens(300), "300");
    }

    #[test]
    fn settings_model_follows_chat_and_menu() {
        let mut a = app();
        assert_eq!(a.settings_model(), Some(0)); // in chat
        a.screen = Screen::Menu;
        a.menu_idx = 5; // the Settings row, not a model
        assert_eq!(a.settings_model(), Some(0));
        a.models.clear();
        assert_eq!(a.settings_model(), None);
    }

    fn turn(a: &mut App, q: &str, ans: &str) {
        a.msgs.push(Msg::new(Role::User, q));
        a.msgs.push(Msg::new(Role::Assistant, ans));
    }

    #[test]
    fn aliases_resolve() {
        assert_eq!(find_command("/new").unwrap().name, "/clear");
        assert_eq!(find_command("/home").unwrap().name, "/menu");
        assert_eq!(find_command("/quit").unwrap().name, "/exit");
        assert!(find_command("/nope").is_none());
    }

    #[test]
    fn palette_filters_by_prefix() {
        let mut a = app();
        a.input = "/".into();
        assert_eq!(a.palette().len(), COMMANDS.len());
        a.input = "/co".into();
        let names: Vec<_> = a.palette().iter().map(|c| c.name).collect();
        assert_eq!(names[0], "/copy"); // name match ranks before aliases
        assert!(names.contains(&"/help") && names.contains(&"/settings"));
        a.input = "/model 2".into(); // args typed → popup hidden
        assert!(a.palette().is_empty());
        a.input = "hello".into();
        assert!(a.palette().is_empty());
    }

    #[test]
    fn clear_keeps_welcome_marker() {
        let mut a = app();
        turn(&mut a, "q", "a");
        a.chat_command("/new");
        assert_eq!(a.msgs.len(), 1);
        assert!(a.msgs[0].text.is_empty());
    }

    #[test]
    fn menu_and_exit_go_to_menu() {
        for c in ["/menu", "/home", "/exit", "/quit"] {
            let mut a = app();
            a.chat_command(c);
            assert!(a.screen == Screen::Menu, "{c}");
        }
    }

    #[test]
    fn undo_removes_last_exchange() {
        let mut a = app();
        turn(&mut a, "q1", "a1");
        turn(&mut a, "q2", "a2");
        a.chat_command("/undo");
        assert_eq!(a.msgs.last().unwrap().text, "a1");
        a.chat_command("/undo");
        a.chat_command("/undo"); // nothing left: says so, no panic
        assert_eq!(a.msgs.last().unwrap().role, Role::System);
    }

    #[test]
    fn retry_resends_last_prompt() {
        let mut a = app();
        turn(&mut a, "q1", "a1");
        a.chat_command("/retry");
        let n = a.msgs.len();
        assert_eq!(a.msgs[n - 2].text, "q1");
        assert_eq!(a.msgs[n - 1].role, Role::Assistant);
        assert!(a.streaming);
    }

    #[test]
    fn retry_keeps_picture() {
        let mut a = app();
        turn(&mut a, "q1", "a1");
        let i = a.last_user_idx().unwrap();
        a.msgs[i].image = Some("data:image/png;base64,AAAA".into());
        a.chat_command("/retry");
        let u = a.msgs.iter().rev().find(|m| m.role == Role::User).unwrap();
        assert_eq!(u.image.as_deref(), Some("data:image/png;base64,AAAA"));
    }

    #[test]
    fn broken_profile_is_not_overwritten() {
        let mut a = app();
        a.cfg.profile = "broken".into();
        let f = crate::profile::dir("broken").join("profile.toml");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, "name = [oops").unwrap();
        a.cfg.effort = "low".into();
        a.load_profile();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "name = [oops");
        assert_eq!(a.cfg.effort, "low", "old settings kept");
        assert!(a.toast.as_ref().is_some_and(|(m, _)| m.contains("profile.toml")));
    }

    #[test]
    fn last_answer_and_export() {
        let mut a = app();
        assert!(a.last_answer().is_none());
        turn(&mut a, "hello", "world");
        assert_eq!(a.last_answer().as_deref(), Some("world"));
        let p = std::env::temp_dir().join(format!("lairz-export-{}.md", std::process::id()));
        a.chat_command(&format!("/export {}", p.display()));
        let md = std::fs::read_to_string(&p).unwrap();
        assert!(md.contains("## You\n\nhello") && md.contains("## Test Model\n\nworld"));
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn utc_stamp_shape() {
        let s = utc_stamp();
        assert_eq!(s.len(), 15);
        assert!(s.starts_with("20") && s.as_bytes()[8] == b'-');
    }

    #[test]
    fn scrolling_pins_and_follows() {
        let mut a = app();
        a.chat_view.set((100, 20)); // 100 lines, 20 visible
        a.scroll_up(5);
        assert_eq!(a.scroll_top, Some(75));
        assert_eq!(a.lines_below(), 5);
        a.scroll_down(3);
        assert_eq!(a.scroll_top, Some(78));
        a.scroll_down(10); // reaching the bottom → follow again
        assert_eq!(a.scroll_top, None);
        a.scroll_to_top();
        assert_eq!(a.scroll_top, Some(0));
        a.scroll_to_bottom();
        assert_eq!(a.lines_below(), 0);
    }

    #[test]
    fn selection_text() {
        let a = &mut app();
        *a.chat_plain.borrow_mut() = vec!["hello world".into(), "second line   ".into(), "third".into()];
        a.sel = Some(Sel { anchor: (0, 6), head: (2, 2) });
        assert_eq!(a.selected_text(), "world\nsecond line\nthi");
        a.sel = Some(Sel { anchor: (1, 3), head: (1, 0) }); // backwards drag
        assert_eq!(a.selected_text(), "seco");
        assert_eq!(slice_cols("日本語", 2, 4), "本");
    }

    #[test]
    fn cursor_editing() {
        let mut a = app();
        a.insert_str("hllo");
        a.cursor_home();
        a.cursor_right();
        a.insert_str("e");
        assert_eq!(a.input, "hello");
        a.cursor_end();
        a.insert_str(" wörld");
        a.cursor_left();
        a.backspace(); // removes 'l'
        assert_eq!(a.input, "hello wörd");
        a.delete_forward(); // removes 'd'
        assert_eq!(a.input, "hello wör");
        a.cursor_end();
        a.delete_word();
        assert_eq!(a.input, "hello ");
        a.delete_word();
        assert_eq!(a.input, "");
        a.cursor_left(); // no panic on empty
        a.backspace();
    }

    #[test]
    fn delete_leaves_fading_ghost() {
        let mut a = app();
        a.insert_str("hello");
        a.backspace();
        a.backspace();
        let g = a.ghost_now().expect("ghost");
        assert_eq!((g.text.as_str(), g.at), ("lo", 3));
        a.cursor_home();
        a.delete_forward();
        a.delete_forward();
        assert_eq!(a.ghost_now().unwrap().text, "he");
        a.insert_str("x"); // typing drops it
        assert!(a.ghost_now().is_none());
        a.clear_input();
        assert_eq!(a.ghost_now().unwrap().text, "xl");
        assert!(a.input.is_empty());
    }

    #[test]
    fn errors_are_friendly() {
        assert!(friendly_err("http://x: status code 503", 8080).contains("loading"));
        assert!(friendly_err("Connection Failed: Connect error: Connection refused (os error 111)", 8080).contains(":8080"));
        assert_eq!(friendly_err("weird", 1), "error: weird");
    }

    #[test]
    fn toast_slides_in_and_out() {
        assert_eq!(toast_offset(0), 1.0);
        assert!(toast_offset(TOAST_IN_MS / 2) < 0.5);
        assert_eq!(toast_offset(TOAST_IN_MS + 10), 0.0);
        assert_eq!(toast_offset(TOAST_MS - TOAST_OUT_MS - 1), 0.0);
        assert!(toast_offset(TOAST_MS - TOAST_OUT_MS / 2) > 0.0);
        assert!((toast_offset(TOAST_MS) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn usage_calendar_navigation() {
        let mut a = app();
        a.usage_month = "2026-10".into();
        a.usage_day = 31;
        a.load_usage();
        a.usage_move_day(1); // off the end → next month, day 1
        assert_eq!((a.usage_month.as_str(), a.usage_day), ("2026-11", 1));
        a.usage_move_day(-7); // back a week → October 25
        assert_eq!((a.usage_month.as_str(), a.usage_day), ("2026-10", 25));
        a.usage_month_step(-1);
        assert_eq!(a.usage_month, "2026-09");
        assert!(a.usage_day <= 30);
        // never past the current month
        a.usage_today();
        let cur = a.usage_month.clone();
        a.usage_month_step(1);
        assert_eq!(a.usage_month, cur);
    }

    #[test]
    fn thinking_is_kept_and_timed() {
        let mut a = app();
        a.input = "q".into();
        a.send();
        a.rx = None; // feed events by hand
        let (tx, rx) = std::sync::mpsc::channel();
        a.rx = Some(rx);
        tx.send(stream::Ev::Thinking("hmm ".into())).unwrap();
        tx.send(stream::Ev::Thinking("ok".into())).unwrap();
        a.drain_stream();
        assert!(a.thinking);
        tx.send(stream::Ev::Token("Hi".into())).unwrap();
        tx.send(stream::Ev::Usage(19, 4)).unwrap();
        a.drain_stream();
        assert!(!a.thinking);
        assert_eq!(a.usage_now, Some((19, 4)));
        tx.send(stream::Ev::Done).unwrap();
        a.drain_stream();
        let m = a.msgs.last().unwrap();
        assert_eq!((m.thinking.as_str(), m.text.as_str()), ("hmm ok", "Hi"));
        assert!(m.think_ms.is_some() && !a.streaming);
        // the answer was recorded with the server's exact counts
        let rec = crate::usage::load(&crate::usage::month_of(crate::usage::now()));
        assert_eq!((rec.len(), rec[0].prompt, rec[0].completion, rec[0].est), (1, 19, 4, false));
        assert_eq!(rec[0].model, "Test Model");
    }

    #[test]
    fn pickers_open_without_args() {
        let mut a = app();
        a.chat_command("/effort");
        assert_eq!(a.picker.as_ref().unwrap().kind, PickKind::Effort);
        a.effort_pick(3);
        assert_eq!(a.cfg.effort, "high");
        a.picker_choose(); // ⏎ closes, keeps the value
        assert!(a.picker.is_none());
        assert_eq!(a.cfg.effort, "high");
        a.chat_command("/effort low"); // args still work
        assert_eq!(a.cfg.effort, "low");
        assert!(a.picker.is_none());
        a.chat_command("/model");
        assert_eq!(a.picker.as_ref().unwrap().kind, PickKind::Model);
        a.picker = None;
        a.chat_command("/export"); // nothing to export: no picker
        assert!(a.picker.is_none());
        turn(&mut a, "q", "a");
        a.chat_command("/export");
        assert!(a.picker.as_ref().unwrap().input.ends_with(".md"));
    }

    #[test]
    fn mode_saved_per_profile() {
        use crate::profile::{self, Profile};
        let mut a = app();
        profile::save("work", &Profile::fresh()).unwrap();
        profile::save("home", &Profile::fresh()).unwrap();
        // reopen a profile the way the app does: fresh config + load_profile
        fn reopen(slug: &str) -> App {
            let mut c = Config::load();
            c.profile = slug.into();
            let mut app = App::bare(c, Vec::new(), Vec::new());
            app.load_profile();
            app
        }
        let stored = |slug: &str| profile::read(slug).unwrap().unwrap().settings.mode;

        a.cfg.profile = "work".into();
        assert_eq!(reopen("work").mode, ChatMode::Plan, "fresh profile starts in plan");
        a.set_mode(ChatMode::Ask);
        assert_eq!(stored("work"), "ask");
        assert_eq!(reopen("home").mode, ChatMode::Plan, "other profile keeps its own mode");
        assert_eq!(reopen("work").mode, ChatMode::Ask);
        a.set_mode(ChatMode::Full);
        assert_eq!(a.mode, ChatMode::Full, "full stays in this session");
        assert_eq!(stored("work"), "auto", "full is never remembered");
        assert_eq!(reopen("work").mode, ChatMode::AutoEdit);
        a.chat_command("/mode plan");
        assert_eq!(a.mode, ChatMode::Plan);
        a.chat_command("/mode");
        assert_eq!(a.picker.as_ref().unwrap().kind, PickKind::Mode);
    }

    #[test]
    fn cd_changes_tool_cwd() {
        let mut a = app();
        // /cd stores the canonical path; macOS temp dir is /var -> /private/var
        let dir = std::env::temp_dir().canonicalize().unwrap();
        a.chat_command(&format!("/cd {}", dir.display()));
        assert_eq!(a.tool_ctx.cwd, dir);
        a.chat_command("/cd /definitely/not/here");
        assert_eq!(a.tool_ctx.cwd, dir);
        assert!(a.msgs.last().unwrap().text.contains("not a folder"));
    }

    #[test]
    fn cd_through_symlink_stores_real_path() {
        let mut a = app();
        let root = crate::paths::use_test_root("cd-symlink");
        let real = root.join("real");
        std::fs::create_dir_all(&real).unwrap();
        let link = root.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        a.chat_command(&format!("/cd {}", link.display()));
        assert_eq!(a.tool_ctx.cwd, real.canonicalize().unwrap());
    }

    #[test]
    fn plan_mode_tags_and_cycles() {
        let mut a = app();
        a.mode = ChatMode::Full;
        a.cycle_mode();
        assert_eq!(a.mode, ChatMode::Plan);
        a.input = "how?".into();
        a.send();
        let n = a.msgs.len();
        assert!(a.msgs[n - 2].plan);
        a.stop_stream();
        a.chat_command("/mode auto");
        assert_eq!(a.mode, ChatMode::AutoEdit);
        for want in [ChatMode::Full, ChatMode::Plan, ChatMode::Ask, ChatMode::AutoEdit] {
            a.cycle_mode();
            assert_eq!(a.mode, want);
        }
        assert_eq!(ChatMode::parse("ask"), Some(ChatMode::Ask));
        assert_eq!(ChatMode::parse("build"), None);
    }

    #[test]
    fn double_esc_interrupts() {
        let mut a = app();
        a.input = "q".into();
        a.send();
        assert!(!a.chat_esc()); // first press only arms
        assert!(a.streaming && a.esc_armed());
        assert!(a.chat_esc()); // second press stops
        assert!(!a.streaming && a.screen == Screen::Chat);
        // an old first press (> window) does not count
        a.input = "q".into();
        a.send();
        a.esc_at = Some(std::time::Instant::now() - std::time::Duration::from_millis(3500));
        assert!(!a.chat_esc());
        assert!(a.streaming);
        // armed while answering, answer ends, next Esc only re-arms (no surprise exit)
        a.stop_stream();
        assert!(!a.chat_esc());
        assert_eq!(a.screen, Screen::Chat);
        // idle: two presses leave
        assert!(a.chat_esc());
        assert_eq!(a.screen, Screen::Menu);
    }

    #[test]
    fn stop_stream_ends_generation() {
        let mut a = app();
        a.input = "q".into();
        a.send();
        assert!(a.streaming);
        a.stop_stream();
        assert!(!a.streaming && a.rx.is_none());
        assert_eq!(a.msgs.last().unwrap().text, "interrupted");
    }

    #[test]
    fn history_recall() {
        let mut a = app();
        a.remember("one");
        a.remember("two");
        a.remember("two"); // no duplicate
        a.history_prev();
        assert_eq!(a.input, "two");
        a.history_prev();
        assert_eq!(a.input, "one");
        a.history_next();
        assert_eq!(a.input, "two");
        a.history_next();
        assert_eq!(a.input, "");
    }

    #[test]
    fn plan_stops_picks_largest_first() {
        const G: u64 = 1_000_000_000;
        // fits already: nothing to stop
        assert!(plan_stops(10 * G, 20 * G, &[(0, 20 * G)]).is_empty());
        // Inkling 17 GB with 12.8 GB free, 35B (22 GB) and 4B (3 GB) running: stop only the 35B
        assert_eq!(plan_stops(17 * G, 12 * G + 800_000_000, &[(1, 3 * G), (0, 22 * G)]), vec![0]);
        // nothing running: nothing to offer
        assert!(plan_stops(17 * G, 5 * G, &[]).is_empty());
    }

    #[test]
    fn base64_and_mime() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(image_mime("a/B.JPG"), Some("image/jpeg"));
        assert_eq!(image_mime("x.png"), Some("image/png"));
        assert_eq!(image_mime("notes.txt"), None);
    }

    #[test]
    fn image_needs_vision_model_and_goes_with_next_message() {
        let mut a = app();
        let dir = crate::paths::config_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let pic = dir.join("dot.png");
        std::fs::write(&pic, b"\x89PNG fake").unwrap();
        a.chat_command(&format!("/image {}", pic.display()));
        assert!(a.pending_image.is_none(), "no mmproj: refused");
        a.models[0].mmproj = Some("/x/mmproj.gguf".into());
        a.chat_command(&format!("/image {}", pic.display()));
        let (name, url) = a.pending_image.clone().unwrap();
        assert_eq!(name, "dot.png");
        assert!(url.starts_with("data:image/png;base64,"));
        a.chat_command("/image notes.txt");
        assert!(a.pending_image.is_some(), "a bad file keeps the old picture");
        a.input = "what is this?".into();
        a.send();
        assert!(a.pending_image.is_none());
        let u = a.msgs.iter().rev().find(|m| m.role == Role::User).unwrap();
        assert_eq!(u.image.as_deref(), Some(url.as_str()));
    }

    #[test]
    fn speed_shown_after_answer() {
        let mut a = app();
        a.input = "q".into();
        a.send();
        let (tx, rx) = std::sync::mpsc::channel();
        a.rx = Some(rx);
        tx.send(stream::Ev::Token("Hi".into())).unwrap();
        tx.send(stream::Ev::Speed(10.25, 300.0)).unwrap();
        tx.send(stream::Ev::Done).unwrap();
        a.drain_stream();
        assert_eq!(a.last_tps, Some(10.25));
    }

    #[test]
    fn memory_from_user_and_model() {
        use crate::memory;
        let mut a = app();
        a.cfg.memory = "auto".into();
        let (g, pr) = (memory::global_path(), memory::profile_path(&a.cfg.profile));
        let _ = std::fs::remove_file(&g);
        let _ = std::fs::remove_file(&pr);
        a.chat_command("/remember Prefers short answers");
        a.chat_command("/remember global Runs CachyOS");
        assert_eq!(memory::load(&pr), vec!["Prefers short answers"]);
        assert_eq!(memory::load(&g), vec!["Runs CachyOS"]);
        // the model saves a fact: tag removed from the answer, fact stored
        a.input = "I'm Zoko".into();
        a.send();
        let (tx, rx) = std::sync::mpsc::channel();
        a.rx = Some(rx);
        tx.send(stream::Ev::Token("Hi Zoko!\n<remember>The user is called Zoko</remember>".into())).unwrap();
        tx.send(stream::Ev::Done).unwrap();
        a.drain_stream();
        assert_eq!(a.last_answer().as_deref(), Some("Hi Zoko!"));
        assert!(memory::load(&pr).contains(&"The user is called Zoko".to_string()));
        // the model wants to forget: asks first
        a.input = "I moved to Arch".into();
        a.send();
        let (tx, rx) = std::sync::mpsc::channel();
        a.rx = Some(rx);
        tx.send(stream::Ev::Token("Noted.<forget>CachyOS</forget>".into())).unwrap();
        tx.send(stream::Ev::Done).unwrap();
        a.drain_stream();
        assert_eq!(a.forget_ask.as_ref().map(|h| h.len()), Some(1));
        assert_eq!(memory::load(&g).len(), 1, "nothing removed before yes");
        a.answer_forget(true);
        assert!(memory::load(&g).is_empty());
        // /forget with no match says so, no popup
        a.chat_command("/forget nothing-like-this");
        assert!(a.forget_ask.is_none());
    }

    #[test]
    fn memory_off_keeps_facts_out_and_saves_nothing() {
        use crate::memory;
        let mut a = app();
        assert_eq!(a.cfg.memory, "off", "off is the default");
        let (g, pr) = (memory::global_path(), memory::profile_path(&a.cfg.profile));
        let _ = std::fs::remove_file(&g);
        let _ = std::fs::remove_file(&pr);
        memory::add(&g, "Runs CachyOS");
        memory::add(&pr, "Prefers short answers");
        let body = a.request_body();
        assert!(!body.contains("Runs CachyOS") && !body.contains("Prefers short answers"));
        assert!(!body.contains("You have a memory") && !body.contains("<remember>"));
        // the model's tag is stripped from the answer but saves nothing
        a.input = "I'm Zoko".into();
        a.send();
        let (tx, rx) = std::sync::mpsc::channel();
        a.rx = Some(rx);
        tx.send(stream::Ev::Token("Hi Zoko!\n<remember>The user is called Zoko</remember>".into())).unwrap();
        tx.send(stream::Ev::Done).unwrap();
        a.drain_stream();
        assert_eq!(a.last_answer().as_deref(), Some("Hi Zoko!"));
        assert_eq!(memory::load(&pr), vec!["Prefers short answers"]);
        assert!(a.remember_ask.is_none());
        let notes = |a: &App| a.msgs.iter().filter(|m| m.text.starts_with("memory is off")).count();
        assert_eq!(notes(&a), 1, "one line the first time");
        a.input = "Again".into();
        a.send();
        let (tx, rx) = std::sync::mpsc::channel();
        a.rx = Some(rx);
        tx.send(stream::Ev::Token("ok<remember>Second fact</remember>".into())).unwrap();
        tx.send(stream::Ev::Done).unwrap();
        a.drain_stream();
        assert_eq!(notes(&a), 1, "not again in the same chat");
        // /memory says it is off, and /remember still works by hand
        a.chat_command("/memory");
        assert!(a.msgs.last().unwrap().text.starts_with("(memory is off: not sent to the model)"));
        a.chat_command("/remember Manual fact");
        assert!(memory::load(&pr).contains(&"Manual fact".to_string()));
    }

    #[test]
    fn memory_ask_waits_for_yes_or_no() {
        use crate::memory;
        let mut a = app();
        a.cfg.memory = "ask".into();
        let pr = memory::profile_path(&a.cfg.profile);
        let _ = std::fs::remove_file(&pr);
        a.input = "I like tea".into();
        a.send();
        let (tx, rx) = std::sync::mpsc::channel();
        a.rx = Some(rx);
        tx.send(stream::Ev::Token("Good.<remember>Likes green tea</remember>".into())).unwrap();
        tx.send(stream::Ev::Done).unwrap();
        a.drain_stream();
        assert_eq!(a.remember_ask.as_ref().map(|h| h.len()), Some(1), "popup opens");
        assert!(memory::load(&pr).is_empty(), "nothing saved before yes");
        a.answer_remember(true);
        assert_eq!(memory::load(&pr), vec!["Likes green tea"]);
        assert!(a.remember_ask.is_none());
        // no: the fact is skipped
        a.input = "I also drink coffee".into();
        a.send();
        let (tx, rx) = std::sync::mpsc::channel();
        a.rx = Some(rx);
        tx.send(stream::Ev::Token("Noted.<remember>Drinks black coffee</remember>".into())).unwrap();
        tx.send(stream::Ev::Done).unwrap();
        a.drain_stream();
        assert_eq!(a.remember_ask.as_ref().map(|h| h.len()), Some(1));
        a.answer_remember(false);
        assert!(a.remember_ask.is_none());
        assert_eq!(memory::load(&pr), vec!["Likes green tea"], "nothing saved after no");
    }

    #[test]
    fn memory_auto_saves_at_once() {
        use crate::memory;
        let mut a = app();
        a.cfg.memory = "auto".into();
        let pr = memory::profile_path(&a.cfg.profile);
        let _ = std::fs::remove_file(&pr);
        a.input = "I'm Zoko".into();
        a.send();
        let (tx, rx) = std::sync::mpsc::channel();
        a.rx = Some(rx);
        tx.send(stream::Ev::Token("Hi!<remember>The user is called Zoko</remember>".into())).unwrap();
        tx.send(stream::Ev::Done).unwrap();
        a.drain_stream();
        assert_eq!(memory::load(&pr), vec!["The user is called Zoko"]);
        assert!(a.remember_ask.is_none());
    }

    #[test]
    fn memory_setting_cycles_and_is_kept_per_profile() {
        use crate::profile::{self, Profile};
        let mut a = app();
        let slug = "memtest".to_string();
        profile::save(&slug, &Profile::fresh()).unwrap();
        a.cfg.profile = slug.clone();
        assert_eq!(profile::load(&slug).unwrap().settings.memory, "off", "fresh profile is off");
        a.settings_idx = 12;
        a.settings_adjust(1);
        assert_eq!(a.cfg.memory, "ask");
        assert_eq!(profile::load(&slug).unwrap().settings.memory, "ask");
        a.settings_adjust(1);
        assert_eq!(a.cfg.memory, "auto");
        a.settings_adjust(1);
        assert_eq!(a.cfg.memory, "off", "wraps around");
        a.settings_adjust(-1);
        assert_eq!(a.cfg.memory, "auto");
        assert_eq!(profile::load(&slug).unwrap().settings.memory, "auto");
    }

    #[test]
    fn no_empty_system_message() {
        let mut a = app();
        a.cfg.pc_info = false;
        a.cfg.memory = "off".into();
        a.mode = ChatMode::Ask;
        let body: serde_json::Value = serde_json::from_str(&a.request_body()).unwrap();
        let msgs = body["messages"].as_array().unwrap();
        assert!(msgs.iter().all(|m| !(m["role"] == "system" && m["content"] == "")), "{body}");
        // with something to say: exactly one system message
        a.cfg.memory = "ask".into();
        let body: serde_json::Value = serde_json::from_str(&a.request_body()).unwrap();
        let n = body["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "system").count();
        assert_eq!(n, 1);
    }

    #[test]
    fn skill_note_goes_to_the_model() {
        let mut a = app();
        let d = crate::skills::dir().join("tiny");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("SKILL.md"), "---\nname: tiny\ndescription: be tiny\n---\nAnswer in 3 words.").unwrap();
        a.chat_command("/skills tiny");
        assert_eq!(a.active_skill.as_ref().map(|s| s.name.as_str()), Some("tiny"));
        a.chat_command("/skills off");
        assert!(a.active_skill.is_none());
        a.chat_command("/skills");
        assert_eq!(a.screen, Screen::Skills);
        a.skills.idx = a.skills.rows.iter().position(|s| s.name == "tiny").unwrap();
        a.skills_use();
        assert_eq!(a.active_skill.as_ref().map(|s| s.name.as_str()), Some("tiny"));
    }

    use serde_json::{json, Value};
    use std::time::{Duration, Instant};

    /// An app whose MCP manager runs the given servers; returns once none is starting.
    fn app_with_mcp(servers: Vec<(&str, crate::mcp::ServerCfg)>, memory: &str) -> App {
        let mut a = app();
        a.cfg.memory = memory.into();
        let mut mc = crate::mcp::McpConfig::default();
        for (n, c) in servers {
            mc.servers.insert(n.into(), c);
        }
        a.mcp = crate::mcp::Manager::start_all(mc);
        let t = Instant::now();
        while a.mcp.statuses().iter().any(|(_, s)| *s == crate::mcp::Status::Starting) {
            assert!(t.elapsed() < Duration::from_secs(20), "fake server never settled");
            std::thread::sleep(Duration::from_millis(10));
        }
        a
    }

    fn mcp_tool(name: &str) -> Value {
        json!({"name": name, "description": name, "inputSchema": {"type": "object"}})
    }

    #[test]
    fn mcp_command_lists_servers_with_state_and_tools() {
        let (mut notes, _) = crate::mcp::fake::server_cfg("app-mcp-list", json!({"tools": [mcp_tool("search"), mcp_tool("write_note"), mcp_tool("delete")]}), 5);
        notes.allowed_tools = vec!["search".into(), "write_note".into()];
        let off = crate::mcp::ServerCfg { command: "x".into(), enabled: false, ..Default::default() };
        let broken = crate::mcp::ServerCfg { command: "/nonexistent/lairz-mcp".into(), ..Default::default() };
        let mut a = app_with_mcp(vec![("notes", notes), ("off", off), ("broken", broken)], "off");
        a.chat_command("/mcp");
        let t = &a.msgs.last().unwrap().text;
        assert!(t.contains("notes") && t.contains("ready") && t.contains("tools: 3 (allowed 2)"), "{t}");
        assert!(t.contains("off") && t.contains("disabled"), "{t}");
        assert!(t.contains("broken") && t.contains("error") && t.contains("cannot start"), "{t}");
    }

    #[test]
    fn mcp_command_without_servers_says_where_the_config_is() {
        let mut a = app();
        a.chat_command("/mcp");
        let t = &a.msgs.last().unwrap().text;
        assert!(t.starts_with("no MCP servers · add them in ") && t.ends_with("mcp.toml"), "{t}");
    }

    #[test]
    fn mcp_restart_of_unknown_server_says_so() {
        let mut a = app();
        a.chat_command("/mcp restart nope");
        assert!(a.msgs.last().unwrap().text.contains("no MCP server \"nope\""), "{}", a.msgs.last().unwrap().text);
    }

    /// The one system message of a request, if any.
    fn system_text(a: &App) -> Option<String> {
        let body: Value = serde_json::from_str(&a.request_body()).unwrap();
        let sys: Vec<&Value> = body["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "system").collect();
        assert!(sys.len() <= 1, "one system message at most");
        sys.first().map(|m| m["content"].as_str().unwrap_or("").to_string())
    }

    #[test]
    fn brain_line_is_in_the_system_message_whatever_memory_is() {
        for memory in ["off", "auto"] {
            let (mut cfg, _) = crate::mcp::fake::server_cfg("app-brain", json!({"tools": [mcp_tool("read_note")]}), 5);
            cfg.hub = Some("Agents/_index.md".into());
            cfg.read_tools = vec!["read_note".into()];
            let a = app_with_mcp(vec![("notes", cfg)], memory);
            let sys = system_text(&a).unwrap_or_else(|| panic!("memory {memory}: no system message"));
            assert!(sys.contains("first read \"Agents/_index.md\" with mcp__notes__read_note"), "memory {memory}: {sys}");
        }
    }

    #[test]
    fn no_brain_line_while_the_server_is_not_ready() {
        let cfg = crate::mcp::ServerCfg { command: "/nonexistent/lairz-mcp".into(), hub: Some("_index.md".into()), ..Default::default() };
        let a = app_with_mcp(vec![("notes", cfg)], "off");
        assert!(!system_text(&a).unwrap_or_default().contains("Shared second brain"), "no hub line for a server that is not ready");
    }

    #[test]
    fn no_mcp_config_adds_no_system_line() {
        let mut a = app();
        a.cfg.memory = "off".into();
        a.cfg.pc_info = false;
        a.mode = ChatMode::Full; // plan mode has its own system note
        // with tools: only the agent note
        let sys = system_text(&a).unwrap();
        assert!(sys.starts_with("You are an agent on the user's own computer") && !sys.contains("---"), "{sys}");
        assert!(!a.request_body().contains("Shared second brain"));
        // a model without tools: no system message at all
        let i = a.chat_model;
        a.models[i].tools = false;
        assert_eq!(system_text(&a), None, "no tools: no system message");
    }

    #[test]
    fn old_tool_results_shrink_to_fit() {
        let big = "x".repeat(5000);
        let mut arr: Vec<serde_json::Value> = vec![serde_json::json!({"role": "user", "content": "hi"})];
        for _ in 0..6 {
            arr.push(serde_json::json!({"role": "tool", "content": big}));
        }
        // the first 3 tool results (request index 1..=3) are the aged ones
        let aged: Vec<(usize, usize)> = (1..=3).map(|i| (i, i)).collect();
        // fits: nothing changes
        let mut same = arr.clone();
        assert!(super::trim_old_results(&mut same, &aged, 1_000_000).is_empty());
        assert_eq!(same, arr);
        // too big: every aged result shrinks, the newest 3 stay whole
        let frozen = super::trim_old_results(&mut arr, &aged, 20_000);
        let lens: Vec<usize> = arr[1..].iter().map(|m| m["content"].as_str().unwrap().len()).collect();
        assert!(lens[..3].iter().all(|&l| l < 500), "{lens:?}");
        assert!(lens[3..].iter().all(|&l| l == 5000), "{lens:?}");
        assert!(arr[1]["content"].as_str().unwrap().contains("shortened to save context"));
        assert_eq!(frozen.iter().map(|f| f.0).collect::<Vec<_>>(), vec![1, 2, 3]);
        // shortened ones are not shortened again
        assert!(super::trim_old_results(&mut arr, &aged, 20_000).is_empty());
    }

    #[test]
    fn trimmed_results_stay_put_between_turns() {
        let mut a = app();
        a.cfg.memory = "off".into();
        a.cfg.pc_info = false;
        let i = a.chat_model;
        a.models[i].tools = false;
        a.ctx_size = Some(8_000); // budget 20_000 characters
        a.msgs.push(Msg::new(Role::User, "hi"));
        let mut prev: Option<serde_json::Value> = None;
        // over budget from turn 4 (5 results): the first freeze is one
        // break, then every later request must keep the earlier ones
        for turn in 0..8 {
            if turn > 0 {
                a.msgs.push(Msg::new(Role::Assistant, "ok"));
            }
            let mut t = Msg::new(Role::Tool, format!("{turn}:{}", "x".repeat(5000)));
            t.tool_id = Some(format!("c{turn}"));
            a.msgs.push(t);
            // what start_stream does: build, then freeze what was shortened
            let (body, _, freeze) = a.build_request();
            for (mi, short) in freeze {
                a.msgs[mi].short = Some(short);
            }
            if let (Some(p), true) = (&prev, turn > 4) {
                let (old, new) = (p["messages"].as_array().unwrap(), body["messages"].as_array().unwrap());
                // only the results that just aged out may change: nothing
                // before the 3rd newest tool result of the last request
                let newest3 = old.iter().enumerate().filter(|(_, m)| m["role"] == "tool").map(|(i, _)| i).rev().nth(2).unwrap();
                let same = old.iter().zip(new.iter()).take_while(|(x, y)| x == y).count();
                assert!(same >= newest3, "turn {turn}: prefix broke at {same}, newest 3 start at {newest3}");
            }
            prev = Some(body);
        }
        // the first results were shortened, and stay shortened
        let body = prev.unwrap();
        assert!(body["messages"][1]["content"].as_str().unwrap().contains("shortened to save context"));
    }

}
