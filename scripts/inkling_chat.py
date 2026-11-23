#!/usr/bin/env python3
"""Zoko57 transformers chat backend (for custom-arch models like Inkling-2-Mini).

Runs an interactive terminal chat using transformers. The Inkling-2-Mini base
uses a custom architecture (inkling2_loop) and a custom quant (inkling2); stock
transformers does not ship that modeling code, so loading may fail. This script
tries, and reports clearly if the backend cannot load the model.
"""
import argparse
import sys


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("model", help="path to the model directory")
    ap.add_argument("--temp", type=float, default=0.7)
    ap.add_argument("--max-new", type=int, default=512)
    args = ap.parse_args()

    try:
        import torch
        from transformers import AutoTokenizer
    except Exception as e:  # noqa: BLE001
        print(f"\033[1;31mtransformers/torch not available: {e}\033[0m")
        sys.exit(1)

    print("\033[2mloading tokenizer…\033[0m")
    try:
        tok = AutoTokenizer.from_pretrained(args.model, trust_remote_code=True)
    except Exception as e:  # noqa: BLE001
        print(f"\033[1;31mtokenizer load failed: {e}\033[0m")
        sys.exit(1)

    print("\033[2mloading model (custom arch; this may fail)…\033[0m")
    model = None
    last_err = None
    from transformers import AutoModelForCausalLM, AutoModel
    for loader in (AutoModelForCausalLM, AutoModel):
        try:
            model = loader.from_pretrained(
                args.model,
                trust_remote_code=True,
                torch_dtype="auto",
                device_map="auto",
            )
            break
        except Exception as e:  # noqa: BLE001
            last_err = e
    if model is None:
        print(f"\033[1;31m✗ could not load this model with transformers.\033[0m")
        print(f"\033[2m  reason: {last_err}\033[0m")
        print("\033[2m  inkling2_loop is a custom Thinking Machines architecture; it")
        print("  needs the vendor's own inference package/modeling code, which is")
        print("  not present in the model folder. llama.cpp cannot load it either.\033[0m")
        sys.exit(2)

    dev = next(model.parameters()).device
    print(f"\033[1;32mloaded on {dev}. type your message, /exit to quit.\033[0m")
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
            inputs = tok.apply_chat_template(
                history, add_generation_prompt=True, return_tensors="pt"
            ).to(dev)
            out = model.generate(
                inputs,
                max_new_tokens=args.max_new,
                do_sample=args.temp > 0,
                temperature=max(args.temp, 1e-5),
            )
            text = tok.decode(out[0][inputs.shape[1]:], skip_special_tokens=True)
        except Exception as e:  # noqa: BLE001
            print(f"\033[1;31mgeneration error: {e}\033[0m")
            continue
        print(f"\033[1;32mzoko>\033[0m {text}")
        history.append({"role": "assistant", "content": text})


if __name__ == "__main__":
    main()
