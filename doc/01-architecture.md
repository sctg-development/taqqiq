# 1. Architecture

## Purpose

The Solune ERP stopped working after a crash and is no longer used, but its data
still answers useful questions: where was this component bought and whom to call,
what is this product made of, which NovaSulf analysers were sold and to whom.
The application answers them. It never modifies the ERP data.

## Overview

```
.nx1 files --(import, once)--> data/solune.db --(Turso, in process)--> REST API --> web page
                                data/auth.db  (accounts)              \__ one executable __/
```

| File | Role |
|---|---|
| `src/main.rs` | command line: `import`, `index`, `user`, `serve` |
| `src/nx1.rs` | decoder for the NexusDB files |
| `src/richtext.rs` | formatted notes to plain text |
| `src/import.rs` | conversion to Turso, classification of sales |
| `src/meaning.rs` | free-text search: embedding model, index, ranking |
| `src/describe.rs` | optional clearer texts about products (`descriptions.tsv`) |
| `src/gas.rs`, `assets/absorption-lines.csv` | gas deduced from a laser wavelength |
| `src/db.rs` | query helpers, text folding for searches |
| `src/auth.rs` | accounts, tokens |
| `src/api.rs` | REST routes, masking |
| `src/mcp.rs` | the same data for AI assistants, [section 11](11-mcp.md) |
| `src/web.rs` | embedded page, security headers |
| `web/` | React application |

## Decisions

**Convert once rather than read `.nx1` files live.** Queries need indexes and SQL,
and the converted file uses the SQLite format, readable by many other tools: the
data no longer depends on this program.

**Turso as the database engine.** Requested for being written in Rust. It is young,
so its version is pinned and it holds nothing irreplaceable: `solune.db` can be
rebuilt from the original files in seconds.

**Own `.nx1` decoder.** No Rust library exists. The starting point was the notes of
[blondak/nx1-reader](https://github.com/blondak/nx1-reader) (Apache-2.0), a PHP
project; section 2 lists what was added.

**Rocket 0.6.0-rc.1, pinned with `=`.** A release candidate may change before 0.6.0:
upgrading must be a deliberate step. Rocket handles TLS and HTTP/2 itself, so no
reverse proxy is needed.

**Not entirely pure Rust.** Rocket's TLS relies on `ring`, which contains C and
assembly, and `tract` has its own assembly routines. Turso itself is built without its
optional C components.

**`tract` runs the embedding model** rather than the official ONNX Runtime, which is a
C++ library to install next to the executable. The model file stays outside: section 9.
