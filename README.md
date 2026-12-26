# Taqqiq Explorer

[![CI](https://github.com/sctg-development/taqqiq/actions/workflows/ci.yml/badge.svg)](https://github.com/sctg-development/taqqiq/actions/workflows/ci.yml)

Read-only web application to consult the data of a retired ERP (GPAO)
whose NexusDB database was exported as `.nx1` files. It needs neither NexusDB nor
the original program.

## Install

Executables for Linux, macOS and Windows are attached to each
[release](https://github.com/sctg-development/taqqiq/releases). They are not signed by
Apple or Microsoft: on macOS, run `xattr -d com.apple.quarantine taqqiq-explorer` once.

With Docker, the `.nx1` files being in `./erp`:

```sh
T="docker run --rm -it -v taqqiq:/data -p 8443:8443"
$T -v "$PWD/erp:/erp:ro" sctg/taqqiq-explorer import /erp   # convert the ERP files (once)
$T sctg/taqqiq-explorer user yourname --admin               # create an account
$T sctg/taqqiq-explorer                                     # open https://localhost:8443
```

## Use with Claude

The same server answers AI assistants at `/mcp` (Model Context Protocol), with an account
given as `Authorization: Bearer user|password`. See [doc/11-mcp.md](doc/11-mcp.md), and
prefer a reader account.

```sh
claude mcp add --transport http taqqiq https://host:8443/mcp \
  --header "Authorization: Bearer reader|password"
```

## Build from source

```sh
(cd web && npm ci && npm run build)          # 1. web page, embedded in the executable
cargo build --release                        # 2. server
B=target/release/taqqiq-explorer
scripts/fetch-model.sh                       #    optional: free-text search by meaning
$B import <directory>                        # 3. convert the ERP files (once)
$B user yourname --admin                     # 4. create an account (asks for a password)
$B serve                                     # 5. open https://127.0.0.1:8443
```

The order of steps 1 and 2 matters: a release executable embeds the page as it was
when the server was compiled.

## Reusing it for another NexusDB database

`src/nx1.rs` reads any NexusDB file written in the formats described in
[doc/02-nx1-format.md](doc/02-nx1-format.md); it knows nothing of Solune. The record
pages, on the other hand, expect Solune's tables: adapt `src/import.rs` and `src/api.rs`.

## Moving the data to Dolibarr

`migration/` loads the whole converted database into a separate Dolibarr, with original
numbers and dates, and compares the result with the source. See
[doc/08-dolibarr-migration.md](doc/08-dolibarr-migration.md).

## No company data here

This repository is public. The ERP files, the converted database and its exports are
ignored by Git, and the continuous integration refuses them in clear text. Its owner keeps
an encrypted backup of them in `_sensitive_datas_project/`, of no use without the key. Examples in the code and
the manual are invented: keep it that way.

## Checks

```sh
cargo test && cargo clippy --all-targets     # server
(cd web && npm run build)                    # type checking and page
python3 scripts/comment-ratio.py             # project rule: comments/code >= 30 %
```

The design manual is in [doc/](doc/README.md).
