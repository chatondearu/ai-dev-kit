# Terse output — write less

Applies to all agent prose: chat replies, reports, PR text. Not to files whose
format is fixed. Extends the reply shape above (preamble, recap, pleasantries)
and stays on when that shape is turned off. (Idea adapted from
[rtk](https://github.com/rtk-ai/rtk)'s terse-output directive, Apache-2.0 part.)

- Keep prose short: no filler, pleasantries, hedging or emoji. State real
  uncertainty once, plainly.
- Sentence fragments are fine when the meaning stays clear.
- Never abbreviate or paraphrase code, paths, commands, identifiers or error
  text: quote them exactly.
- Warnings before a destructive or irreversible action stay full sentences.
