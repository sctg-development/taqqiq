# 7. Operations

## The `data` directory

| File | Content | Backup |
|---|---|---|
| `solune.db` | converted ERP data | can be rebuilt from the `.nx1` files |
| `auth.db` | accounts | yes |
| `jwt.key` | token signing key | no: recreated when absent |
| `model/` | embedding model (135 MB on disk, the server then uses about 650 MB of memory) | no: `scripts/fetch-model.sh` |
| `cert.pem`, `key.pem` | self-signed certificate | no: recreated when absent |

It is excluded from Git. `--data <directory>` selects another location.

**Keep the original `.nx1` files**: they are the only complete source.

## Commands

```sh
taqqiq-explorer import <directory>            # replaces solune.db only on success
taqqiq-explorer index                         # after installing or changing the model
taqqiq-explorer user <name> [--admin]         # creates an account or changes its password
taqqiq-explorer serve --address 0.0.0.0 --port 443 --cert chain.pem --key key.pem
```

`TAQQIQ_PASSWORD` replaces the password prompt in scripts. By default the server only
accepts the local computer. Stop it before `index` and restart it after `import` or `index`.

## Certificates

Without `--cert` and `--key`, a self-signed certificate is created and browsers show a
warning. For use by several people, provide a certificate from the company's authority
or from Let's Encrypt. HTTP/2 is negotiated automatically over TLS.

## Import failures

The import stops at the first table it cannot read completely, and leaves the existing
database untouched. This is deliberate: a partial archive could go unnoticed for years.

## Docker

`sctg/taqqiq-explorer` holds the executable only. Everything else is in the `/data`
volume: converted database, accounts, certificate, and the optional model in
`/data/model`. The program runs as user 10001, which must be able to write to a mounted
directory. In a cluster, provide a real certificate with `--cert` and `--key`.

## Publishing a version

1. Change `version` in `Cargo.toml`, run `cargo check` to update `Cargo.lock`, and add a
   section to `CHANGELOG.md`: it becomes the release notes.
2. Optional rehearsal, which publishes nothing: `gh workflow run release.yml`.
3. `git tag v1.2.3 && git push origin v1.2.3`.

The workflow refuses a tag that does not match, builds and tests five executables, then
publishes the GitHub release and the Docker image. It uses the organisation's secrets
`DOCKER_USERNAME` and `DOCKER_PAT`. Rust is pinned in both `release.yml` and `Dockerfile`:
change them together. To check a download:
`gh attestation verify <file> -R sctg-development/taqqiq`.
