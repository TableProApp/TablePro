---
paths:
  - "apple/TableProMobile/**/*.swift"
---

# Views on iPhone and iPad

Use the SwiftUI control as Apple documents it. When you're not sure, open the closest screen in an Apple app on the same iOS and compare.

## Layout

- **Follow the size class**, never the device model or its orientation. Every size has the same functions.
- **A wide iPad window shows more at once**: a row opens beside the grid, not over it. A narrow one opens it on its own screen.
- **Text grows to 200 percent.** Use text styles, stack what sits side by side at large sizes, and don't cut names off.
- **A control is 44 by 44 pt**, and never under 28. Text is 17 pt, and never under 11.
- **Run stays in the editor's own bar**, within reach of the thumb. The maintainer chose this over the toolbar.

## Controls

- **A swipe or a long press is never the only way.** The same command has a button, a menu item or an Edit mode.
- **A choice about something the person just asked for** is a `confirmationDialog`, with the destructive button first. An alert is for something they didn't expect.
- **A sheet with unsaved changes** asks before it closes, on a swipe too. It has Cancel, and a button that names what it does.
- **In a button's label and in a section's header, write `Color.secondary`**, not `.secondary`. The short form fades the color around it, which is already blue or gray.
- **A field asks for the keyboard that fits it.** Capitals and correction are off for hosts, SQL and names that come from the database. A name the person makes up, such as a connection, group or tag, starts each word with a capital.

## Messages

- **Say where people are**: the database and the schema are on the screen, not only the table.
- **Empty, filtered, failed and not connected are four different states.** Each says which it is and has its own next step. Only a table without rows is empty.
- **Name what a destructive command deletes** in its title, with the connection or table in curly quotes.
- **An error stays until the person closes it**, next to what it's about.
- Say what's loading, not only "Loading…".

## Before you open the pull request

Look at it on a small iPhone and on an iPad in a narrow and a wide window, in light and dark, and at the largest text size. Go through it once with VoiceOver.
