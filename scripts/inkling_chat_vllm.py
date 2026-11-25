#!/usr/bin/env python3
"""LairZ vLLM chat backend for uncensored Inkling-2-Mini.

Uses the vLLM Python API for fast generation. The uncensored model
has config.text_config as a dict (not PreTrainedConfig), which breaks
the stock transformers init chain. vLLM handles this cleanly because
it loads the model via its own engine, not through transformers.

Usage:
    python3 inkling_chat_vllm.py <model_dir> [--temp 0.7] [--max-new 512]
"""
import argparse
import sys


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("model", help="path to the model directory")
    ap.add_argument("--temp", type=float, default=0.7)
    ap.add_argument("--max-new", type=int, default=512)
    args = ap.parse_args()

    # Import vLLM — this is the fast path, no transformers init issues.
    try:
        from vllm import LLM, SamplingParams
        from vllm.engine.arg_utils import EngineArgs
    except Exception as e:
        print(f"\033[1;31mvLLM not available: {e}\033[0m")
        sys.exit(1)

    print("\033[2mloading vLLM engine …\033[0m")
    print(f"\033[2m  model: {args.model}\033[0m")

    try:
        llm = LLM(
            model=args.model,
            tensor_parallel_size=1,
            trust_remote_code=True,
            dtype="auto",
            gpu_memory_utilization=0.9,
        )
    except Exception as e:
        print(f"\033[1;31m✗ vLLM engine init failed: {e}\033[0m")
        print(
            "\033[2m  Try: vllm serve <model_dir> --dtype auto --trust-remote-code\033[0m"
        )
        sys.exit(2)

    sampling_params = SamplingParams(
        temperature=max(args.temp, 1e-5),
        max_tokens=args.max_new,
    )

    dev = "cuda"
    print(f"\033[1;32mengine ready on {dev}. type your message, /exit to quit.\033[0m")

    history = []
    while True:
        try:
            user = input("\n\033[1;34myou>\033[0m ").strip()
        except (EOFError, KeyboardInterrupt):
            print()
            break
        if user in ("/exit", "/quit"):
            break
        if not user:
            continue

        history.append({"role": "user", "content": user})
        try:
            # llm.chat takes the message list and applies the chat template.
            outputs = llm.chat(history, sampling_params, use_tqdm=False)
            text = outputs[0].outputs[0].text
        except Exception as e:
            print(f"\033[1;31mgeneration error: {e}\033[0m")
            continue

        print(f"\033[1;32mzoko>\033[0m {text}")
        history.append({"role": "assistant", "content": text})

    print("\033[2mshutting down engine …\033[0m")
    del llm


if __name__ == "__main__":
    main()
