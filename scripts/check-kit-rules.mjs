#!/usr/bin/env node
// One rule, one place (factory slice 1.12): no kit text tells a worker to do what another
// text or its boundary refuses. Usage: check-kit-rules.mjs [repo]. Reads tracked files only.
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";

const root = resolve(process.argv[2] ?? join(import.meta.dirname, ".."));
const tracked = execFileSync("git", ["-C", root, "ls-files", "-z"], { encoding: "utf8" })
  .split("\0")
  .filter((f) => f && existsSync(join(root, f)));
const bad = [];
const read = (f) => readFileSync(join(root, f), "utf8");

// Each rule: the files it reads, the text it refuses, and the rule to follow instead.
const rules = [
  {
    files: /^skills\/.*\.md$/,
    // Within one sentence, across line breaks.
    refuse: /(missing|unreadable|no verdict)[^.;]{0,80}changes_requested/gi,
    why: "a missing review verdict is `error`, not `changes_requested`",
  },
  {
    files: /worker-settings\.json$/,
    refuse: /Bash\((git merge |git pull)[^"]*/g,
    why: "catching up with the default branch is a rebase, never a merge",
  },
  {
    files: /^skills\/.*\.md$/,
    refuse: /\$\(cat <<|git commit[^\n`]*<</g,
    why: "multi-line text goes in a file (`git commit -F`, `--body-file`), not a heredoc",
  },
  {
    // skills/README.md documents where install.sh links them.
    files: /^skills\/(?!README\.md$)/,
    refuse: /\.cursor\/skills/g,
    why: "skills are installed for several agents: write `<skills>/<name>/…`",
  },
  {
    files: /^skills\/.*\/prompts\/.*\.md$|^cdamux\/crates\/cdamux-core\/src\/preamble\.rs$/,
    refuse: /cargo test/g,
    why: "a generic prompt names the repo's own test command",
  },
  {
    files: /^(skills\/.*\.md|cdamux\/prompts\/.*\.md)$/,
    refuse: /re-?review(\s+it)?\s+until|review\s+until\s+clean/gi,
    why: "a writer reviews its own diff once",
  },
  {
    files: /^skills\/quality\/cda-retro\/SKILL\.md$/,
    refuse: /Skill tool|search(ing)? through session logs/gi,
    why: "the retro asks nothing a sandboxed worker cannot do",
  },
];

for (const file of tracked) {
  for (const { files, refuse, why } of rules) {
    if (!files.test(file)) continue;
    const text = read(file);
    for (const m of text.matchAll(refuse)) {
      const line = text.slice(0, m.index).split("\n").length;
      bad.push(`${file}:${line}: ${why}`);
    }
  }
}

if (bad.length) {
  console.error(`check-kit-rules:\n${bad.join("\n")}`);
  process.exit(1);
}
