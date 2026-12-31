# Secrets are stopped before publication

Decision D6 ([ADR-028](../../foam/decisions/ADR-028-effect-based-worker-boundary.md), amendment
2026-12-31): a private key or a token of a known form blocks publication and merge. Only the
maintainer waives one.

**It is a net, not a guarantee.** An unknown form, an encoded, split, compressed or encrypted
secret goes through. The rule "no secret in a worktree" stays.

## Where it is checked

| Route | What is read |
| ----- | ------------ |
| `cdamux worker push` (also the pr-fix run) | Every commit no `origin` branch holds yet: file contents, file names, commit messages. The commit that was checked is the one sent. |
| `cdamux worker pr-create` | Title and body. |
| `cdamux worker note` | The arguments and the note text. |
| `cdamux merge` | Every commit of the PR that the base branch lacks, in every mode, `--no-verdict` included. |

A secret that one commit adds and a later one removes still refuses: both would be published.
A secret a file already held before the commit is not counted again. Content that cannot be read
refuses.

**Not checked before publication:** a plain `git push` (workers under `--guard=text`, run agents
outside the sandbox, a human). `cdamux merge` then keeps it off the default branch, but the branch
is already public: replace the secret. The network a sandboxed worker reaches through the proxy is
not read either.

## Forms

| Form | Matches |
| ---- | ------- |
| `private-key` | A PEM, OpenSSH or PGP `PRIVATE KEY` header followed by a line of base64. The header alone is not a key. |
| `github-token` | `ghp_`, `gho_`, `ghu_`, `ghs_`, `ghr_` + 36; `github_pat_` + 60 |
| `anthropic-key` | `sk-ant-` + 80 |
| `openai-key` | `sk-proj-` + 40 |
| `aws-access-key-id` | `AKIA` + exactly 16 capitals or digits |
| `slack-token` | `xoxa-`, `xoxb-`, `xoxp-`, `xoxs-` + 20 |
| `google-api-key` | `AIza` + 35 |
| `gitlab-token` | `glpat-` + 20 |
| `npm-token` | `npm_` + 36 |
| `stripe-key` | `sk_live_`, `rk_live_` + 24 |

A token must start a word, and a run of fewer than five distinct characters is a placeholder.
The list is in `crates/cdamux-core/src/secrets.rs`; a test runs it on the history of this
repository.

## A refusal

```text
secrets: refused, 1 finding(s):
  deploy/id.pem:1: private-key (commit 0123456789, fingerprint 89abcdef01234567)
```

It names the file, the line (`0`: the file name) and the form, never the value. Remove the secret
from **every** commit that holds it (rewrite them) and replace it.

The broker journals a `tool.call` `{tool, decision: deny, rule: secret, findings}` and
`cdamux merge` a `pr` `{action: secrets, ok: false, findings, number, head}`. A finding is
`{path, line, form, fingerprint, commit?}`: no value.

## Waiver and switch

In the **host** config only (`~/.config/cdamux/config.toml`, or `$CDAMUX_CONFIG`); no file of a
repository is read for it:

```toml
[secrets]
# Fingerprints as the refusal prints them.
waive = ["89abcdef01234567"]
# `false` turns the whole check off.
scan = true
```

A fingerprint covers one value, in one form, at one path: the same secret in another file is a new
finding. A config that cannot be read waives nothing and leaves the check on.
