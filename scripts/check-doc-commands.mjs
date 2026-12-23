// Every `cdamux` command fenced in the operator docs must exist (#768): each subcommand and
// long flag is looked up in the `--help` of the binary. Nothing else is run.
import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'

const bin = process.env.CDAMUX_BIN ?? 'cdamux'
const files = process.argv.length > 2
  ? process.argv.slice(2)
  : execFileSync('git', ['ls-files', '-z', 'doc/*.md', 'docs/*.md'], { encoding: 'utf8' })
      .split('\0').filter(Boolean)

const cache = new Map()
function help(path) {
  const key = path.join(' ')
  if (!cache.has(key)) {
    const text = execFileSync(bin, [...path, '--help'], { encoding: 'utf8' })
    const section = name => text.split(new RegExp(`^${name}:$`, 'm'))[1]?.split(/^\S/m)[0] ?? ''
    cache.set(key, {
      commands: new Set([...section('Commands').matchAll(/^ {2}([a-z][\w-]*)/gm)].map(m => m[1])),
      args: section('Arguments') !== '',
      // flag → takes a value
      flags: new Map([...section('Options').matchAll(/^ +(?:-\w, )?(--[\w-]+)( <| \[<)?/gm)]
        .map(m => [m[1], Boolean(m[2])])),
    })
  }
  return cache.get(key)
}

function problem(words) {
  const path = []
  let spec = help(path)
  for (let i = 0; i < words.length; i++) {
    const word = words[i]
    if (word === '--') return
    if (word.startsWith('--')) {
      const [flag, value] = word.split('=')
      if (!spec.flags.has(flag)) return `unknown flag ${flag}`
      if (spec.flags.get(flag) && value === undefined) i++
    }
    else if (spec.commands.has(word)) {
      path.push(word)
      spec = help(path)
    }
    else if (!spec.args) {
      return `unknown subcommand ${word}`
    }
  }
}

let checked = 0
let bad = 0
for (const file of files) {
  for (const [, block] of readFileSync(file, 'utf8').matchAll(/^ *```(?:bash|sh)\n([\s\S]*?)^ *```/gm)) {
    for (const line of block.replace(/\\\n/g, ' ').split('\n')) {
      const command = line.replace(/"[^"]*"|'[^']*'/g, 'x').replace(/(^|\s)#.*/, '')
        .match(/^\s*(?:[A-Z_]+=\S+\s+)*cdamux\s+([^|;&>]*)/)
      if (!command) continue
      checked++
      const why = problem(command[1].trim().split(/\s+/))
      if (why) {
        console.error(`${file}: ${why}: ${line.trim()}`)
        bad++
      }
    }
  }
}
if (bad || !checked) {
  console.error(`check-doc-commands: ${bad} bad command(s) out of ${checked}`)
  process.exit(1)
}
