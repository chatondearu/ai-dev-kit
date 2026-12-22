// Broken relative links in the Markdown of foam/ and doc/ (#766): the archive step moves
// plans and PRDs, their links must follow. Markdown links and [[wiki]] links with a path or
// a name; code spans and fences are ignored.
import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'

const root = process.argv[2] ?? '.'
const walk = dir => !existsSync(join(root, dir))
  ? []
  : readdirSync(join(root, dir), { withFileTypes: true }).flatMap(e =>
      e.isDirectory() ? walk(join(dir, e.name)) : e.name.endsWith('.md') ? [join(dir, e.name)] : [])

const files = [...walk('foam'), ...walk('doc')]
const names = new Set(files.map(f => basename(f, '.md')))
const found = p => existsSync(join(root, p))

let broken = 0
for (const file of files) {
  // Templates and scaffolds carry placeholder links.
  if (basename(file) === 'template.md') continue
  const text = readFileSync(join(root, file), 'utf8').replace(/```[\s\S]*?```|`[^`\n]*`/g, '')
  const links = [
    ...[...text.matchAll(/\[\[([^\]|#\\]+)/g)].map(m => [m[1], true]),
    ...[...text.matchAll(/\]\(([^)\s#]+)/g)].map(m => [m[1], false]),
  ]
  for (const [target, wiki] of links) {
    if (/^([a-z]+:|\/)|[<>{}*]|NNN|XXX|\.\.\./.test(target)) continue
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
