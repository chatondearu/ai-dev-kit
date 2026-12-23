// Broken relative links in tracked Markdown (#766). The archive step moves plans and PRDs and
// rewrites links anywhere: every link is checked in foam/, doc/ and docs/, plan and PRD links
// everywhere else. Code spans and fences are ignored.
import { execFileSync } from 'node:child_process'
import { existsSync, lstatSync, readFileSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'

const root = process.argv[2] ?? '.'
const files = execFileSync('git', ['ls-files', '-z', '*.md'], { cwd: root, encoding: 'utf8' })
  .split('\0')
  .filter(f => f && existsSync(join(root, f)) && !lstatSync(join(root, f)).isSymbolicLink())
const names = new Set(files.map(f => basename(f, '.md')))
const found = p => existsSync(join(root, p))

let broken = 0
for (const file of files) {
  // Templates and scaffolds carry placeholder links.
  if (basename(file) === 'template.md' || file.includes('/templates/')) continue
  const all = /^(foam|docs?)\//.test(file)
  const text = readFileSync(join(root, file), 'utf8').replace(/```[\s\S]*?```|`[^`\n]*`/g, '')
  const links = [
    ...[...text.matchAll(/\[\[([^\]|#\\]+)/g)].map(m => [m[1], true]),
    ...[...text.matchAll(/\]\(([^)\s#]+)/g)].map(m => [m[1], false]),
  ]
  for (const [target, wiki] of links) {
    if (/^([a-z]+:|\/)|[<>{}*]|NNN|XXX|\.\.\./.test(target)) continue
    if (!all && !/(PLAN|PRD)-/.test(target)) continue
    if (wiki && !target.includes('/') && names.has(basename(target, '.md'))) continue
    const bases = wiki ? [dirname(file), 'foam', '.'] : [dirname(file)]
    if (bases.some(b => found(join(b, target)) || found(join(b, `${target}.md`)))) continue
    console.error(`broken link in ${file}: ${target}`)
    broken++
  }
}
if (broken) {
  console.error(`check-links: ${broken} broken link(s)`)
  process.exit(1)
}
