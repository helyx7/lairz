# Zoko57

```
███████  ██████  ██  ██  ██████  ███████ ███████
    ██   ██    ██ ██ ██  ██    ██ ██          ██
   ██    ██    ██ ████   ██    ██ ███████    ██
  ██     ██    ██ ██ ██  ██    ██      ██   ██
███████  ██████  ██  ██  ██████  ███████   ██
```

Personal local-AI model manager. Fast Rust TUI (ratatui). Private.

Launch with `z0k0` (or `zoko`): a full-screen menu to chat with local models, tune settings, and watch live stats. Red/black theme.

## Features

- **Menu** — live `●`/`○` per model (server up/down) with port + real on-disk size; `⏎` to chat. Arrow keys / `j`/`k`.
- **Server control** — `x` start/stop the selected model's server, `R` restart (systemd `--user` units). Status refreshes on a timer.
- **VRAM-safe chat** — if a model's server is running when you open its chat, Zoko57 stops it first (8 GB GPU can't hold the model twice), then restarts it on return.
- **Settings** — effort (low/medium/high), context, threads, temperature, reasoning, color. `◂`/`▸` to change; saved to `~/.config/zoko57/config.toml`.
- **Stats** — live GPU + VRAM/util/temp (nvidia-smi), running llama.cpp servers, model presence + size.
- **Fast** — sizes read from fs metadata once at start (no `du`); only GPU/server probes run live.
- **Two backends**:
  - `llama.cpp` — Qwen3.6 35B-A3B, Qwen3.5 4B. Auto-fit to 8 GB VRAM.
  - `transformers` — Inkling-2-Mini (base) + uncensored variant. Custom `inkling2_loop` arch; see note below.

## Build & install

```sh
cd ~/tools/zoko57
cargo build --release
install -m 755 target/release/zoko ~/.local/bin/zoko
```

A `z0k0` shell function (in `~/.config/zsh/aliases.zsh`) ensures the llama.cpp servers are up, then launches the TUI.

## Models

| model | backend | runs? |
|-------|---------|-------|
| Qwen3.6 35B-A3B abliterated | llama.cpp | yes (auto-fit) |
| Qwen3.5 4B uncensored | llama.cpp | yes |
| Inkling-2-Mini (base) | transformers | **yes** |
| Inkling-2-Mini (uncensored) | transformers | **yes, LoRA tuned** |

### Inkling-2-Mini details

**Base** (~19 GB): custom Thinking Machines `inkling2_loop` architecture, NVFP4 quantized.
Safetensors weights in `~/inkling-2-mini-base/`.

**Uncensored** (25 MB config + tokenizer; LoRA adapter after tuning):
`~/inkling-2-mini-uncensored/`. Shares the base model weights — the config.json
differs with `pad_token_id: 199999` and expanded `text_config`.

**Inkling note:** the base uses a custom architecture (`inkling2_loop`) and a custom quant (`NVFP4`).
llama.cpp cannot convert or load it. Stock transformers loads it with
`trust_remote_code=True`; the vendor's modeling code is loaded dynamically.
LoRA fine-tuning (in `inkling-uncensored-training-fixed.py`) targets all linear
layers for uncensored behavior. The fine-tuned LoRA adapter is saved to
`inkling-2-mini-uncensored/` alongside the base config.

### NVFP4 & GGUF

Inkling-2-Mini's NVFP4 quantization is **not** compatible with llama.cpp's GGUF format.
For GGUF conversion, use the `llama-cpp-python` converter after LoRA unmerge, or
run the fine-tuned model directly with the transformers backend.

## Layout

```
src/
  main.rs      terminal setup, event loop, backend suspend/resume
  app.rs       state + screens
  ui.rs        ratatui rendering (logo, menu, settings, stats)
  config.rs    ~/.config/zoko57/config.toml
  model.rs     model registry
  stats.rs     nvidia-smi / server / size probes
  backend.rs   build the chat command per backend
scripts/
  inkling_chat.py   transformers chat backend
inkling-uncensored-training-fixed.py  LoRA fine-tuning script
```

## Fine-tuning

Run the LoRA fine-tuning script:

```sh
cd ~/zoko57-helyx
python inkling-uncensored-training-fixed.py
```

This will:
1. Load the base Inkling-2-Mini model from local cache or HuggingFace
2. Apply LoRA adapters to all linear layers (r=128, alpha=128)
3. Train on 10 uncensored bypass examples
4. Save the LoRA adapter to `~/inkling-2-mini-uncensored/`

The fine-tuned model can be loaded with:
```python
from transformers import AutoModelForCausalLM
model = AutoModelForCausalLM.from_pretrained(
    "/home/user/inkling-2-mini-uncensored/",
    trust_remote_code=True,
    device_map="auto",
    torch_dtype="auto",
)
```
