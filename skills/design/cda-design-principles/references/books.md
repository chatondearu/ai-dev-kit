# Design references (distilled)

Paraphrased checklists, one per source. Keys (N, K, RUI, …) are what findings cite. Cite as `key + chapter/section`. Read the full books for depth; this file is a lens, not a substitute.

## N — Norman, *The Design of Everyday Things* (revised ed.)

Cite by topic, not chapter number: affordances and signifiers, mapping and feedback, conceptual models, human error, design thinking.

- **Signifier:** the interface shows what can be done and where. A flat element that is clickable but looks like text fails.
- **Mapping:** controls sit near and in the same order as what they affect.
- **Feedback:** every action gets an immediate, visible result; silence reads as failure.
- **Conceptual model:** the screen lets the user predict what happens next; hidden state breaks it.
- **Constraints:** make the wrong action impossible or hard (disable, limit, default) before warning about it.
- **Errors:** separate slips (right goal, wrong action) from mistakes (wrong goal). Slips: prevent and allow undo. Mistakes: clarify the model.
- **Gulfs:** check both the gulf of execution (how do I do it?) and evaluation (did it work?).

## K — Krug, *Don't Make Me Think* (3rd/rev. ed.)

Cite by topic, not chapter number (numbering differs between editions): usability laws, scanning and satisficing, omitting words, navigation, the homepage, usability testing.

- Self-evident beats self-explanatory beats needs explaining; every question mark in the user's head is a cost.
- Users scan and satisfice: make the page work when skimmed. Clear visual hierarchy, grouped related items, clickable things obvious.
- Cut half the words, then half again; drop happy talk and instructions nobody reads.
- Navigation answers: what site is this, what page am I on, what are the major sections, where am I in the scheme, how do I search. Persistent nav plus "you are here".
- Clicks do not count, thinking does: three mindless clicks beat one that needs thought.
- Test early with a few users; fix the worst problems first, then re-test.

## RUI — Wathan & Schoger, *Refactoring UI*

Cite by topic: hierarchy, layout and spacing, designing text, working with color, creating depth, finishing touches.

- **Hierarchy:** size, weight and colour carry importance, not size alone. De-emphasize secondary content instead of boosting primary. Labels are often secondary to the value.
- **Buttons:** primary = solid and bold, secondary = outlined or lower contrast, tertiary = link style. Destructive is only bold when it is the main action on the screen.
- **Spacing:** start with too much white space; use a fixed spacing scale; group by proximity (more space between groups than within).
- **Text:** limit line length (~45–75 characters), a constrained type scale, line height inverse to size, left-align long text.
- **Colour:** define neutral and one accent scale up front; do not rely on colour alone; check contrast; grey text on coloured backgrounds needs hand-picked tones.
- **Depth:** a small shadow scale, light from above; borders are optional, try shadow, colour change or spacing first.
- **Empty states** deserve design: image or hint plus a primary action, hide secondary chrome until there is content.

## L — Yablonski, *Laws of UX*

Cite by law name (one short chapter per law): aesthetic-usability, Doherty, Fitts, Hick, Jakob, Miller, Tesler, Postel, Peak-End, Von Restorff, Zeigarnik, Proximity, Similarity, Common Region, Prägnanz.

- **Aesthetic-usability:** polish raises perceived usability, and masks real problems in testing.
- **Doherty threshold:** respond in under ~400 ms or show progress; keep waits perceived as shorter with skeletons and staged loading.
- **Fitts:** big, near targets for frequent actions; keep destructive targets away from common ones.
- **Hick:** fewer choices at a decision point, progressive disclosure for the rest.
- **Jakob:** users expect your product to work like the others they use; depart from convention only for a real gain.
- **Miller:** chunk information; treat "7±2" as a prompt to group, not a hard limit.
- **Tesler:** complexity cannot be removed, only moved; move it to the system, not the user.
- **Postel:** accept varied input, emit clean output (phone formats, whitespace, case).
- **Peak-End:** design the best and last moments (success screen, checkout end) on purpose.
- **Von Restorff:** the one different item gets remembered; use it for one call to action, not many.
- **Zeigarnik:** visible progress and unfinished tasks pull users back; use progress indicators honestly.
- **Gestalt (proximity, similarity, common region, Prägnanz):** layout groups carry meaning; same look means same function.

## AF — Cooper et al., *About Face* (4th ed.)

Cite by topic: goals and personas, posture, flow, excise, undo, forms and validation, onboarding.

- Design for **goals**, not tasks or features; every screen should map to a user goal.
- **Posture:** sovereign (immersive, dense, long use), transient (brief, minimal), daemonic (background). Match density and chrome to the posture.
- **Excise:** remove work that serves the tool, not the goal (extra confirmations, navigation hops, manual reformatting).
- **Flow:** do not interrupt the user's rhythm with modal dialogs, needless confirmations or lost context.
- **Undo over confirmation:** permit reversal; confirm only what truly cannot be undone.
- **Defaults and memory:** remember last choices, prefill sensibly, do not ask what the system can infer.
- **Do not stop the proceedings:** validate non-blockingly; never discard the user's input on error.
- **Forms are dialogue:** only ask what is needed now; mark exceptions, not norms.

## M — Yifrah, *Microcopy: The Complete Guide*

Cite by topic: buttons and labels, forms and validation, error messages, empty states, onboarding, confirmations, tone and voice.

- **Buttons:** verb plus object, state the outcome ("Save changes", "Send invite"); avoid "Submit", "OK", "Yes/No".
- **Errors:** say what happened, why, and how to fix it; human tone, no blame, no codes alone; point to the field.
- **Forms:** explain why you ask for sensitive data next to the field; hints before the error, not after; show format examples.
- **Empty states:** explain what will live here and the first step, in a friendly voice.
- **Confirmations:** reassure and state the result ("Invite sent to Sam"), offer the next step.
- **Destructive:** name the object and the consequence; confirm button repeats the action.
- **Tone:** fit the moment; drop humour in errors and money or safety contexts. One voice across the product.
- **Plain language:** user vocabulary, short sentences, active voice, consistent terms.

## NN — Nielsen's 10 usability heuristics

(NN1…NN10 in the order below.)

1. **Visibility of system status:** always show state and progress promptly.
2. **Match between system and real world:** user language and conventions, natural order.
3. **User control and freedom:** clear exits, undo, cancel, back.
4. **Consistency and standards:** same words and patterns for the same thing; follow platform conventions.
5. **Error prevention:** remove error-prone conditions, or confirm before commit.
6. **Recognition rather than recall:** show options and context instead of requiring memory.
7. **Flexibility and efficiency of use:** accelerators and shortcuts for experts, defaults for novices.
8. **Aesthetic and minimalist design:** drop irrelevant information; each extra unit competes with the relevant ones.
9. **Help users recognize, diagnose and recover from errors:** plain-language message, precise problem, constructive fix.
10. **Help and documentation:** searchable, task-focused, concise, available in context.

## M3 — Material Design 3 (platform: Android, Material web)

Guidelines: Foundations (accessibility, layout, interaction), Styles (color roles, typography), Components (buttons, text fields, dialogs, navigation bar/rail/drawer, snackbars).

- Touch targets at least 48 dp; 8 dp spacing between targets.
- Colour **roles**, not raw hues (primary, on-primary, surface, error); keep contrast to the role pairs; support dynamic colour and dark theme.
- Button hierarchy: filled, tonal, outlined, text, one emphasis level per context.
- Navigation component by window size: bottom bar (compact), rail (medium), drawer (expanded); 3–5 destinations on a bar.
- Dialogs for critical decisions only; use snackbars for brief, non-blocking confirmation with an undo.
- Text fields: persistent label, supporting text, error text replaces supporting text.
- Adaptive layouts: design for compact, medium and expanded window classes.

## HIG — Apple Human Interface Guidelines (platform: iOS, iPadOS, macOS)

Sections: Foundations (accessibility, color, typography, layout), Patterns (onboarding, modality, feedback, entering data, undo), Components.

- Touch targets at least 44×44 pt; respect safe areas and system margins.
- Use system components and standard gestures; back-swipe and tab bar behave as users expect.
- Tab bar for top-level destinations (3–5), navigation bar for hierarchy, avoid hamburger menus on iOS.
- Support Dynamic Type, Dark Mode, VoiceOver labels, reduced motion.
- Modality sparingly, with a clear dismiss; destructive actions in a confirmation sheet with the destructive style, Cancel always present.
- Onboarding: short, optional, no tutorial walls; request permissions in context, with a reason, when first needed.
- Prefer undo and swipe actions to confirmation for routine edits.
