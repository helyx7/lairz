# v1.23 Skills section — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Steps use checkbox (`- [ ]`) syntax.

**Goal:** a Skills page in LairZ to see, add, remove and switch skills, and let the model load a skill by itself and ask the user multiple-choice questions, like Claude Code.

**Architecture:** builds on `src/skills.rs` (folders with `SKILL.md` in `~/.config/lairz/skills/`, `/skills` picker, `active_skill` note in the system message). New: a `Screen::Skills` page from the menu, per-skill "auto" flag in config, git-backed skill sources, and two model tools: `skill` (load one) and `ask_user` (multiple choice popup).

**Tech Stack:** Rust, ratatui, existing tool/guard/convo machinery; `git` binary for adding from a URL. No new crates.

**Spec:** owner requests 2026-12-09 ("make a section skills for lairz"; earlier: "make the ai ask like claude do like multiple choice", "a settings for skills", "the model loads skills itself").

## Global Constraints
- Nothing user-specific in the repo. Defaults: no skills, `skills_auto = []`.
- A skill's text reaches the model only when (a) the user picks it (`/skills <name>`, existing) or (b) it is marked auto and the model calls `skill`.
- Deleting a skill always asks (y/n popup) and moves it to `~/.local/share/lairz/skills-trash/<name>-<timestamp>/` (never `rm`). A symlinked skill: only the link is removed.
- Adding from git: `git clone --depth 1 <url>` into `~/.local/share/lairz/skill-repos/<repo-name>/` (refuse non-https/ssh URLs, refuse existing name), then link every folder containing `SKILL.md` (searched max 4 levels deep, skipping dot-folders except `.claude/skills`? no — skip ALL dot-folders and `node_modules`) into the skills dir as a symlink; name clash → skip with a note. Runs on a background thread; the UI shows progress/result.
- Update: `git pull --ff-only` in each repo under skill-repos (background), report per repo.
- Exactly one system message stays the rule.
- The `skill` and `ask_user` tools never need approval (Kind::Read-like) and work in every mode incl. plan; loop detection applies.

## Review Focus
1. Malicious/odd git URL (`--upload-pack=...`, `file://`, spaces) → refused, no shell interpolation (use Command args, `--` before the URL).
2. Skill folder that is a symlink to a missing target → listed as broken, deletable, no crash.
3. Huge SKILL.md (>200 KB) → `skill` tool result capped like other tools.
4. `ask_user` while another popup (approval/LOOP?) is pending → one popup at a time, keys go to the drawn one.
5. Model calls `skill` with a name not marked auto → error result listing the auto skills, not the text.

---

### Task 1: Skills page
**Files:** `src/skills.rs` (add/remove/update/trash, auto flags, git), `src/app.rs` (Screen::Skills, keys, config `skills_auto`), `src/ui.rs` (draw page), `src/config.rs`, menu entry.
- Page: list rows `name · words · auto ✓/· · source (folder | link → repo)`; right panel (wide terminals) shows the description and first lines; help line with keys.
- Keys: ↑/↓ move; `space` toggle auto; `enter` use in the current chat (same as `/skills <name>`) and go to chat; `a` add from git URL (text input); `u` update all repos; `i` import from Claude Code / OpenCode (existing import); `d` delete (y/n popup, trash); `esc` back.
- `/skills` with no arg opens this page (keep `/skills <name|off|import>`).
- [ ] Tests first: list incl. broken link; toggle auto persists in config; delete → moved to trash (folder) / link removed (symlink); git URL validation table (Review Focus 1); add from a local bare test repo via `git clone` with an https-looking check bypass for tests only (test helper), links created, clash skipped; update reports per repo.
- [ ] Commit `wip: skills page`.

### Task 2: `skill` and `ask_user` tools
- `skill {name}`: schema lists the auto skills as an enum with one-line descriptions (cap 60 skills, description ≤ 120 chars each); result = the SKILL.md body (frontmatter stripped) + a note of other files in the folder (relative paths, max 30) the model can `read`; capped with `tools::cap`. Only when ≥1 auto skill exists is the tool offered.
- `ask_user {question, options: [string] (2-4), multi: bool?}`: shows a popup like the approval popup (draw_choice_popup): numbered options + "other…" (free text via note line); the tool result is the chosen option text(s) or `other: <text>`; Esc → result `user skipped the question`.
- System message: one short line when the tools are offered: "You can load a skill with the `skill` tool and ask the user a multiple-choice question with `ask_user`."
- [ ] Tests first: schema present/absent; skill result; non-auto name → error listing auto skills (Review Focus 5); cap (Review Focus 3); ask_user popup state + keys + result text; Esc; one-popup-at-a-time with approval/LOOP? (Review Focus 4); plan mode allows both.
- [ ] README (Skills section rewritten), MAP.md, VERSION 1.23.0.0 / Cargo 1.23.0. Commit `wip: skill + ask_user tools, docs, 1.23.0.0`.
