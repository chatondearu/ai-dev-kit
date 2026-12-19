---
name: cda-design-principles
description: >-
  Book-grounded UI/UX critique: cite named principles (Norman, Krug, Refactoring
  UI, Laws of UX, About Face, Microcopy, Nielsen, Material 3, Apple HIG), run a
  per-element protocol, rate severity, emit findings in one template. Use for
  any design audit, "UX review", "why does this feel off", copy/label critique,
  or inside cda-design-loop when a finding needs a principle behind it.
---

# CDA design principles

Every finding names a principle and its source. No source, no finding: it is a taste note, label it so.

## Protocol

1. **Scope:** list the screens and states under review (default, empty, loading, error, success).
2. **Per element:** walk each element through its row in [Element protocol](#element-protocol). Law names (Hick, Fitts, Miller, Doherty) are in L. Load only the book sections the row points at from [references/books.md](references/books.md).
3. **Platform:** when the target is native or a known design system, apply Material 3 or Apple HIG rules from the same file before any generic rule.
4. **Rate** each finding with the [severity scale](#severity-scale).
5. **Emit** with the [findings template](#findings-template). Done when every in-scope element has a verdict (finding or "ok") and every finding carries a source.

## Element protocol

| Element | Ask (source keys in `references/books.md`) |
| ------- | ------------------------------------------ |
| Button | Looks pressable (signifier, N)? One clear primary per view (RUI hierarchy, K)? Label is a verb phrase naming the outcome (M)? Target size and spacing OK (Fitts, HIG, M3)? State feedback for hover, focus, pressed, busy, disabled (N feedback, NN1)? |
| Label / copy | Plain words, user vocabulary (NN2, M)? Scannable: front-loaded, short (K, M)? Same term for the same thing everywhere (NN4)? Tone fits the moment (M)? |
| Form | One column, label above field, visible label not placeholder-only (K, RUI)? Only fields that are needed (Hick, AF)? Inline validation with a fix hint, input kept on error (NN9, M)? Sensible defaults, correct input types (AF, HIG)? |
| Empty / loading / error | Empty: says why and offers the next action (NN1, M)? Loading: shows progress or skeleton within ~1 s, never a blank (NN1, Doherty)? Error: what happened, why, how to fix, no blame (NN9, M)? |
| Navigation | User always knows where they are and how to go back (NN1, NN3, K)? Few top-level items, grouped by user task (Miller, Hick, K)? Names match page titles (NN4)? Platform pattern respected (M3, HIG)? |
| Onboarding | Value before setup, skippable, learn by doing (AF, M, K)? Asks only what the first task needs (AF)? First-run empty states teach (M)? |
| Destructive action | Distinct from safe actions (position, colour, label) (N, RUI)? Names what is lost (M)? Undo preferred over confirm; confirm only if irreversible (NN3, NN5, AF)? Confirm button repeats the verb, not "OK" (M)? |

## Severity scale

| Level | Meaning | Loop mapping |
| ----- | ------- | ------------ |
| **Blocker** | User cannot complete the primary task, loses data, or is harmed (a11y wall, silent destructive action). | Blocker |
| **High** | Task completed with real failure risk or likely abandonment; violates a core principle on a primary path. | High |
| **Medium** | Friction or inconsistency on a secondary path; slows but does not stop. | Medium |
| **Low** | Polish, minor wording, rare path. | Nitpick |

Rate on user impact and frequency, not on how many books agree. Two Low findings never make a High.

## Findings template

One block per finding, ranked Blocker first:

```
### <n>. <short title> — <Severity>
- Screen: <route or screen name + state>
- Element: <the specific element>
- Principle: <name> (<source key>, <book + chapter/section>)
- Current: <what the UI does now>
- Proposed: <concrete change, with replacement copy when it is a copy issue>
```

Keep paraphrase, not quotation: name the idea and where it lives, in your own words.

## Sibling skills

- `cda-design-loop` consumes these findings for its triage; this skill supplies the "why".
- `cda-design` audit mode checks web interface rules; this skill checks design reasoning. Run both when both apply.
