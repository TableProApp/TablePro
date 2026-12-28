# 0009: The SQL editor is a Compose text field

- **Status**: Accepted. Not yet measured on a phone
- **Date**: 2026-12-28

## Context

People write SQL on a phone with a keyboard that composes: Vietnamese Telex, pinyin and Hangul rewrite the last word until it is done. An editor that touches the text or its styles in the middle of that loses or doubles letters. It also has to color the text, show which statement Run would send, and mark where the server found an error.

## Decision

- **The editor is a `BasicTextField` with a `TextFieldState`.** Selection, handles, the clipboard, undo and TalkBack stay Android's.
- **Colors are drawn over the text and never written into it.** The core's tokens become styles in an `OutputTransformation`. They are read off the main thread, not while the keyboard composes, and an edit moves the old ones until the new ones arrive. Above 10,000 characters there are none.
- **The core finds the statements.** The band behind one, the run and the place of an error use the same splitting.
- **The keyboard is the one for a web address.** It is asked not to capitalize, correct or suggest, and Gboard corrects anyway: it turned the column `cty` into `city`. In an address it leaves words alone, and languages that compose still do. The row of keys above it has the comma that this keyboard lacks.
- **A draft is written by the core's draft store**, after a short pause and when the screen goes. A statement never runs because a draft came back.

## Consequences

- Compose lays out the whole text again on each edit, so a long script costs more per key. `EditorTypingBenchmark` in `:benchmark` types at 2,000, 10,000 and 100,000 characters. An emulator's numbers don't count.
- `SqlInputTest` sends composing text through a real `InputConnection`. A change to the editor has to keep it green.
- Two windows with the same query each write their own text, and the last one wins.

## Alternatives considered

- **A code editor library in an `AndroidView`.** Its colors are fast on long files. It brings its own input connection, selection and accessibility, and those are what composing keyboards and TalkBack need most.
- **The type of a password field.** It stops every correction, and Gboard then types plain Latin letters only, so there is no Telex or pinyin.
- **Styles written into the text.** They become part of the undo history, and changing them while a word is composed ends the composition.
