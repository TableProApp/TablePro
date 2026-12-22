# Research sources: Apple

The method is in the research brief (`references/lanes.md`); this file is the sources.

## Apple platform

- **SDK interface, the API ground truth** for whether an API exists and what its signature is:
  `$(xcrun --sdk macosx --show-sdk-path)/System/Library/Frameworks/<Framework>.framework/Modules/<Framework>.swiftmodule/arm64e-apple-macos.swiftinterface`.
  For iOS, `--sdk iphoneos` and `arm64e-apple-ios.swiftinterface`. Grep it for the symbol and its `@available`. The compiler reads this file, so a web page gives the intent and this file settles the facts.
- **Human Interface Guidelines**: `https://developer.apple.com/design/human-interface-guidelines`. For a database client the macOS sections that matter most are windows, panels, sheets, toolbars, sidebars, menus, tables and lists, and selection. Quote the rule; "the HIG says so" without a quote is not evidence.
- **AppKit** (`https://developer.apple.com/documentation/appkit`) and **SwiftUI** (`https://developer.apple.com/documentation/swiftui`). Check whether a SwiftUI modifier already does the job before dropping to AppKit, and check the reverse too: a TablePro view that is AppKit on purpose says why in its type comment.
- Name the modern API, and when the only option is deprecated, name its replacement.
- **TablePro's own docs** in TableProApp/docs (`../tablepro-docs`): a fix must not contradict what users have been told.

## Dependencies

The source is the vendored header and the library we ship, not a web page.

- Headers live under `apple/Plugins/*/C*/include/` and `apple/Libs/`. State the version we link, since a build script has named a version we never shipped.
- Quote the header's doc comments for each symbol in play, above all deprecation notes and what a call returns when it cannot do the job.
- Where the header does not settle it, build a probe and report its output verbatim: C compiled against `apple/Libs/*.a`, a `swiftc` harness, or the vendored CLI.

## Comparable clients

A reporter describing how something "should" work is usually describing the client they came from.

- **TablePlus**: the closest comparison, and where most users arrive from. `tableplus.com/changelog`, `docs.tableplus.com`.
- **Postico**: strongly native, a good guide to the HIG-correct version of a surface. `eggerapps.at/postico`.
- **DataGrip**: the deepest SQL tooling; take the capability, not the interaction. `jetbrains.com/datagrip`.
- Open source, so behavior can be read rather than inferred: **Sequel Ace** (`github.com/Sequel-Ace/Sequel-Ace`), **Beekeeper Studio** (`github.com/beekeeper-studio/beekeeper-studio`) and **DBeaver**, the widest driver and dialect coverage (`github.com/dbeaver/dbeaver`).

A changelog says when and why a behavior changed. None of these apps can be run from here, so every claim about one is confirmed from a source you read or marked inferred.
