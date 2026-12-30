# Words the app uses

Every word the app shows is in `src/TablePro.App/Strings/en-US/Resources.resw`. They follow the [Microsoft Writing Style Guide](https://learn.microsoft.com/style-guide/welcome/). This page holds what the guide leaves open, and the forms that kept coming back.

`LocalizationTests` reads the two lists below. Add a form or a name here and it's checked.

## Rules

- **Sentence case everywhere**, buttons, menus and titles too: "New table...", not "New Table...".
- **Use contractions**: "The file can't be opened."
- **One thing has one name.** A pane, its menu item, its shortcut and its setting say the same word.

## Write this, not that

| Write | Not |
| --- | --- |
| `Try again` | `retry` |
| `canceled`, `canceling` | `cancelled`, `cancelling` |
| `this computer` | `this PC` |
| `can't`, `couldn't` | `cannot`, `could not` |
| `isn't`, `aren't`, `wasn't`, `weren't` | `is not`, `are not`, `was not`, `were not` |
| `don't`, `doesn't`, `didn't` | `do not`, `does not`, `did not` |
| `hasn't`, `haven't`, `hadn't` | `has not`, `have not`, `had not` |
| `won't`, `wouldn't`, `shouldn't` | `will not`, `would not`, `should not` |
| three periods | `…` |
| `Objects` | `object tree`, `object pane` |
| `Assistant` | `AI assistant`, `AI policy`, `agent mode` |
| `Safe Mode` | `safe mode` |

A form is found as written here or with a capital first letter, and only as whole words. SQL keeps its own words, so "is not NULL" stays.

## Names that keep their capitals

Our own names, and the products and formats a short label names:

- `TablePro Sync`
- `TablePro`
- `Team Library`
- `My Queries`
- `Safe Mode`
- `Settings`
- `Favorites`
- `Objects`
- `Assistant`
- `Credential Manager`
- `AWS SSM Session`
- `GitHub`
- `Microsoft Entra ID`
- `Microsoft Store`
- `Google`
- `Slack`
- `Stripe`
- `JSON Lines`
- `JSON Web Token`
- `ISO Latin 1`
- `Cascadia Mono`

`Settings`, `Favorites`, `Objects` and `Assistant` have a capital when they name the place. "The assistant asks before a change" doesn't.
