# Third-party notices

## Hermes Agent (Nous Research)

Some LairZ features follow ideas from [Hermes Agent](https://github.com/NousResearch/hermes-agent):

- forgiving `edit` matching (`src/tools/fuzzy.rs`), after its fuzzy-match chain
- argument repair from the tool schema (`src/tools/coerce.rs`), after its argument coercion
- the step budget with a final summary without tools (`max_steps`), after its max-iterations handling
- a stable prompt start for the server's prompt cache
- the firmer "load a skill when it is even partly relevant" rule

The LairZ code was written from scratch in Rust; no Hermes source code was copied.
Its license is reproduced below as credit, and so that it is in place should any
part of it ever be included.

```
MIT License

Copyright (c) 2025 Nous Research

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
