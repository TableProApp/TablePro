---
paths:
  - "android/app/src/main/**/*"
  - "android/model/src/main/**/*"
---

# Views on Android

Use the Material 3 component as [Google documents it](https://m3.material.io/components). When you're not sure, open the closest screen in one of Google's own apps on the same Android and compare. Don't copy the iPhone screen: take what it's for, and build it the Android way.

## Layout

- **Follow the window's size class**, never the device, its orientation or "is tablet". Every size has the same functions.
- **One pane below 840 dp, two from there, three from 1600.** The Material scaffolds decide. Don't write a second layout by hand.
- **A connection has three places: Objects, Queries and History.** They're in the navigation bar, or in the rail on a wide window. The bar is on their list pages only. A page with a toolbar has a back arrow and no bar.
- **Draw to the edges.** Lists scroll under the system bars, and controls stay out of them. Anything above the keyboard uses `imePadding`.
- **Text grows to 200 percent.** Use the type scale, never a fixed height around text, and stack what sits side by side.
- **A control is 48 by 48 dp.** With a mouse attached, a grid row may be 44.
- **Use start and end**, not left and right.

## Controls

- **A decision is a dialog, options for the page behind it are a sheet, and a form is a page.** On a wide window a bottom sheet becomes a side sheet or a menu.
- **One floating button, for the main thing the page makes.** It never deletes. Hide it when it can't be used.
- **A long press is never the only way.** The same command is in a menu, on right-click and, where it's common, on a key.
- **Run stays in reach of the thumb**: above the keyboard while it's open, in the toolbar when it's not. Stop takes its place.
- **Back closes the top thing first.** Handle it with the back APIs, and only while there's something to close. Unsaved changes ask. A draft query is kept, so it doesn't.
- **A field asks for the keyboard that fits it.** Capitals and correction are off for hosts, SQL and names that come from the database.
- **Everything works with a keyboard and a mouse**: Tab order, arrows, Esc, a visible focus, a right-click menu. A new shortcut goes in the Keyboard Shortcuts Helper.

## The two controls of our own

Only the data grid and what's drawn around the SQL editor are ours, because Compose has nothing for them. Don't add a third without a decision record.

- **Rows are cards on a phone and a grid from a tablet up.** People can switch.
- **A grid row draws its cells.** Don't make a composable per cell. Read the sideways scroll only while drawing.
- **Cells exist for TalkBack only while a service is on**, for the rows on screen. A cell reads "Row N, column: value".
- **The editor is `BasicTextField`.** Never change its text or styles while the keyboard is composing a word.

## Color and motion

- **Use color roles, not values.** The system's colors come from the person's wallpaper.
- **Connection colors, Production and SQL colors are fixed.** Each has a word or an icon too.
- **Use the standard motion scheme** and Compose animation, so the system's setting to remove animations works.

## Messages

- **Say where people are**: the connection, the database and the schema are on the screen.
- **Empty, filtered, failed, not connected and blocked from the local network are five different states.** Each has its own next step.
- **Ask for a permission when it's needed**, with one sentence on why. After a second no, offer Settings.
- **Name what a destructive command deletes** in the dialog's title, and on its button.
- **An error stays until the person closes it.** A snackbar is only for something that went right or can be undone.
- **Say what's loading.** Show nothing for the first 200 ms.

## Before you open the pull request

Look at it on a phone in both orientations, at 840 dp and in a resized desktop window. Check light and dark, two wallpapers, and the largest text and display size. Go back with a slow gesture, so the preview shows. Go through it once with TalkBack and once with only a keyboard.
